//! Il lato editor dei plugin: avvia e chiude i server, gira loro testo e richieste, mostra suggerimenti,
//! documentazione, sottolineature e colori dell'HTML inline.
use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use steroitor_core::git::runner::CommandLog;
use windows_sys::Win32::Foundation::HWND;
use windows_sys::Win32::Graphics::Gdi::HFONT;
use windows_sys::Win32::UI::WindowsAndMessaging::{KillTimer, PostMessageW, SetTimer};

use super::doc_popup::DocPopup;
use super::process::{Incoming, Process, Queue, WM_PLUGIN_EVENT};
use super::protocol::{Diagnostic, Item, Origin, Reply, Server};
use super::registry::*;
use super::{android, annotations, cobol, extension, inline_html, key, navigation, offset_of, position_of, realign_closer, script_names};
use crate::lang::Role;
use crate::sci::*;
use crate::session::Settings;
use crate::theme::Palette;

/// Dove porta Vai alla dichiarazione: file e posizione (riga, colonna).
type Target = (PathBuf, (usize, usize));

pub const COMPLETION_TIMER: usize = 20;
pub const CHECK_TIMER: usize = 21;
const COMPLETION_DELAY_MS: u32 = 120;
const CHECK_DELAY_MS: u32 = 600;
const DWELL_MS: usize = 600;
const ERROR_INDICATOR: usize = 9;
const WARNING_INDICATOR: usize = 10;
const MAX_ITEMS: usize = 300;
const MAX_TIP_LINES: usize = 25;
const MAX_TIP_CHARS: usize = 1500;
const SHUTDOWN_WAIT: std::time::Duration = std::time::Duration::from_secs(2);
/// Indicatori che colorano il testo dell'HTML inline, uno per ruolo.
const HTML_INDICATORS: [(usize, inline_html::Role); 13] = [
    (11, inline_html::Role::Tag),
    (12, inline_html::Role::Attribute),
    (13, inline_html::Role::Value),
    (14, inline_html::Role::Punctuation),
    (15, inline_html::Role::Text),
    (16, inline_html::Role::Keyword),
    (17, inline_html::Role::Comment),
    (18, inline_html::Role::AngleBracket),
    (19, inline_html::Role::Event),
    (20, inline_html::Role::Number),
    (FUNCTION_INDICATOR, inline_html::Role::Function),
    (PROPERTY_INDICATOR, inline_html::Role::Property),
    (TYPE_INDICATOR, inline_html::Role::Type),
];
const FUNCTION_INDICATOR: usize = 21;
const PROPERTY_INDICATOR: usize = 22;
const TYPE_INDICATOR: usize = 23;
const INDIC_TEXTFORE: isize = 17;

/// Parole del documento che iniziano con il prefisso: il completamento quando il server non c'è o non risponde.
fn document_words(text: &str, prefix: &str) -> Vec<String> {
    let lower = prefix.to_lowercase();
    let mut seen = HashSet::new();
    let mut words: Vec<String> = text
        .split(|ch: char| !(ch.is_alphanumeric() || ch == '_' || ch == '$'))
        .filter(|word| word.len() > prefix.len() && !word.starts_with(|ch: char| ch.is_ascii_digit()) && word.to_lowercase().starts_with(&lower))
        .filter(|word| seen.insert(*word))
        .map(str::to_string)
        .collect();
    words.sort_by_key(|word| word.to_lowercase());
    words
}

fn trim_tip(text: &str) -> String {
    let mut tip: String = text.lines().take(MAX_TIP_LINES).collect::<Vec<_>>().join("\n");
    if tip.len() > MAX_TIP_CHARS {
        let cut = (0..=MAX_TIP_CHARS).rev().find(|index| tip.is_char_boundary(*index)).unwrap_or(0);
        tip.truncate(cut);
        tip.push('…');
    }
    tip
}

struct Running {
    key: String,
    plugin: usize,
    server: Server,
    /// Gli è stato chiesto di chiudersi: non riceve altri file e la sua uscita non è un problema.
    stopping: bool,
}

impl Running {
    fn stop(&mut self) {
        self.server.stop();
        self.stopping = true;
    }
}

struct Pending {
    ticket: u64,
    server: u32,
    origin: Origin,
    document: isize,
    start: usize,
    items: Vec<Item>,
    incomplete: bool,
    /// Voci senza server (Spring, Lombok) da mostrare con quelle del server.
    extra: Vec<String>,
}

pub struct Host {
    hwnd: HWND,
    data_dir: Option<PathBuf>,
    queue: Queue,
    servers: RefCell<HashMap<u32, Running>>,
    next_server: Cell<u32>,
    /// Server che non sono partiti o si sono chiusi: non si riprovano finché non si cambiano le impostazioni.
    failed: RefCell<HashSet<String>>,
    problems: RefCell<Vec<CommandLog>>,
    ticket: Cell<u64>,
    trigger: Cell<Option<char>>,
    completion: RefCell<Option<Pending>>,
    /// Richiesta di documentazione in corso: ticket e posizione del calltip; senza posizione va accanto alla lista.
    tip: Cell<Option<(u64, Option<usize>)>>,
    popup: DocPopup,
    palette: Palette,
    font: Cell<HFONT>,
    diagnostics: RefCell<HashMap<String, [Vec<Diagnostic>; 3]>>,
    definition: Cell<Option<u64>>,
    /// Risposta a Vai alla dichiarazione, per l'app: Some(None) se il server non ha trovato nulla.
    navigation: RefCell<Option<Option<Target>>>,
}

impl Host {
    pub fn new(hwnd: HWND, data_dir: Option<PathBuf>, palette: Palette) -> Host {
        Host {
            hwnd,
            data_dir,
            queue: Arc::default(),
            servers: RefCell::default(),
            next_server: Cell::new(1),
            failed: RefCell::default(),
            problems: RefCell::default(),
            ticket: Cell::new(0),
            trigger: Cell::new(None),
            completion: RefCell::new(None),
            tip: Cell::new(None),
            popup: DocPopup::new(hwnd),
            palette,
            font: Cell::new(std::ptr::null_mut()),
            diagnostics: RefCell::default(),
            definition: Cell::new(None),
            navigation: RefCell::new(None),
        }
    }

    /// Lista dei suggerimenti, riquadri e sottolineature dell'editor: una volta, sono della vista.
    pub fn configure(sci: &Sci, palette: &Palette) {
        sci.call(SCI_AUTOCSETSEPARATOR, b'\n' as usize, 0);
        sci.call(SCI_AUTOCSETORDER, SC_ORDER_CUSTOM, 0);
        sci.call(SCI_AUTOCSETIGNORECASE, 1, 0);
        sci.call(SCI_AUTOCSETMAXHEIGHT, 10, 0);
        sci.call(SCI_SETMOUSEDWELLTIME, DWELL_MS, 0);
        sci.call(SCI_CALLTIPSETBACK, palette.panel as usize, 0);
        sci.call(SCI_CALLTIPSETFORE, palette.fg as usize, 0);
        let opaque = |color: u32| (color | 0xFF00_0000) as isize;
        sci.call(SCI_SETELEMENTCOLOUR, SC_ELEMENT_LIST, opaque(palette.fg));
        sci.call(SCI_SETELEMENTCOLOUR, SC_ELEMENT_LIST_BACK, opaque(palette.panel));
        sci.call(SCI_SETELEMENTCOLOUR, SC_ELEMENT_LIST_SELECTED, opaque(palette.fg));
        sci.call(SCI_SETELEMENTCOLOUR, SC_ELEMENT_LIST_SELECTED_BACK, opaque(palette.selection));
        for (indicator, role) in HTML_INDICATORS {
            let color = match role {
                inline_html::Role::Tag | inline_html::Role::AngleBracket => palette.tag,
                inline_html::Role::Attribute => palette.attribute,
                inline_html::Role::Event | inline_html::Role::Property => palette.property,
                inline_html::Role::Value => palette.string,
                inline_html::Role::Punctuation | inline_html::Role::Text => palette.fg,
                inline_html::Role::Keyword => palette.keyword,
                inline_html::Role::Number => palette.number,
                inline_html::Role::Function => palette.function,
                inline_html::Role::Comment => palette.comment,
                inline_html::Role::Type => palette.kind,
            };
            sci.call(SCI_INDICSETSTYLE, indicator, INDIC_TEXTFORE);
            sci.call(SCI_INDICSETFORE, indicator, color as isize);
        }
        for (indicator, color) in [(ERROR_INDICATOR, palette.danger), (WARNING_INDICATOR, palette.number)] {
            sci.call(SCI_INDICSETSTYLE, indicator, INDIC_SQUIGGLEPIXMAP);
            sci.call(SCI_INDICSETFORE, indicator, color as isize);
        }
    }

    /// Font dell'interfaccia, per il riquadro della documentazione.
    pub fn set_font(&self, font: HFONT) {
        self.font.set(font);
    }

    fn show_doc(&self, text: &str) {
        self.popup.show(&trim_tip(text), self.font.get(), &self.palette);
    }

    fn post(&self) {
        // SAFETY: messaggio alla propria finestra.
        unsafe { PostMessageW(self.hwnd, WM_PLUGIN_EVENT, 0, 0) };
    }

    fn problem(&self, command: String, cwd: &Path, message: String) {
        self.problems.borrow_mut().push(CommandLog { id: 0, command, cwd: cwd.display().to_string(), code: None, duration_ms: 0, started_at: 0, stdout: String::new(), stderr: message, background: false });
        self.post();
    }

    /// Il server del plugin per il progetto del file: lo avvia se manca. None se non parte.
    fn server_for(&self, plugin: usize, path: &Path) -> Option<u32> {
        let definition = &PLUGINS[plugin];
        let spec = definition.server.as_ref()?;
        let root = (spec.root)(path);
        let server_key = format!("{}:{}", definition.id, key(&root));
        if let Some((id, _)) = self.servers.borrow().iter().find(|(_, running)| running.key == server_key && !running.stopping) {
            return Some(*id);
        }
        if self.failed.borrow().contains(&server_key) {
            return None;
        }
        let id = self.next_server.get();
        let process = (spec.command)(&root, self.data_dir.as_deref()).and_then(|command| Process::spawn(command, id, Arc::clone(&self.queue), self.hwnd));
        match process {
            Ok(process) => {
                self.next_server.set(id + 1);
                let server = Server::new(spec.protocol, process, &root, definition.language_id);
                self.servers.borrow_mut().insert(id, Running { key: server_key, plugin, server, stopping: false });
                Some(id)
            }
            Err(error) => {
                self.failed.borrow_mut().insert(server_key);
                let name = spec.name;
                self.problem(format!("{name} ({})", definition.name), &root, format!("{name} non è partito: {error}"));
                None
            }
        }
    }

    fn with_server<T>(&self, id: u32, action: impl FnOnce(&mut Server) -> T) -> Option<T> {
        self.servers.borrow_mut().get_mut(&id).map(|running| action(&mut running.server))
    }

    /// Carattere digitato: programma il completamento (subito dopo il punto e, con Spring, Lombok o le risorse Android,
    /// dopo `@`, `{` e `/`; altrimenti dopo una breve pausa).
    pub fn on_char(&self, sci: &Sci, settings: &Settings, path: Option<&Path>, ch: i32) {
        if option(settings, path, INDENT).is_some() {
            realign_closer(sci);
        }
        let Some(file) = path else { return };
        let local = java_frameworks(settings, file).is_some() || android_project(settings, file).is_some();
        if option(settings, path, COMPLETION).is_none() && !local {
            return;
        }
        let Some(ch) = u32::try_from(ch).ok().and_then(char::from_u32) else { return };
        let word = ch.is_alphanumeric() || ch == '_' || ch == '$';
        // Con la lista aperta filtra Scintilla, a meno che il server non l'abbia tagliata.
        let incomplete = self.completion.borrow().as_ref().is_some_and(|pending| pending.incomplete);
        let instant = ch == '.' || (local && matches!(ch, '@' | '{' | '/'));
        if instant {
            sci.call(SCI_AUTOCCANCEL, 0, 0);
        } else if !word || (sci.call(SCI_AUTOCACTIVE, 0, 0) != 0 && !incomplete) {
            return;
        }
        self.trigger.set((ch == '.').then_some('.'));
        // SAFETY: timer della finestra principale; se esiste già viene riavviato.
        unsafe { SetTimer(self.hwnd, COMPLETION_TIMER, if instant { 1 } else { COMPLETION_DELAY_MS }, None) };
    }

    /// Ctrl+Spazio (`explicit`) o il timer dopo la digitazione.
    pub fn complete(&self, sci: &Sci, settings: &Settings, path: Option<&Path>, explicit: bool) {
        // SAFETY: timer della finestra principale.
        unsafe { KillTimer(self.hwnd, COMPLETION_TIMER) };
        let trigger = self.trigger.take();
        let Some(path) = path else { return };
        let caret = sci.call(SCI_GETCURRENTPOS, 0, 0) as usize;
        let text = sci.text();
        // Le voci senza server bastano da sole, tranne i nomi delle annotazioni, che si uniscono a quelle del server.
        let mut extra = Vec::new();
        if let Some(local) = local_completions(settings, path, &text, caret) {
            if local.merge {
                extra = local.labels;
            } else if show_list(sci, local.start, local.labels) {
                return;
            }
        }
        let start = sci.call(SCI_WORDSTARTPOSITION, caret, 1) as usize;
        let Some(plugin) = option(settings, Some(path), COMPLETION) else {
            show_list(sci, start, extra);
            return;
        };
        let prefix = text.get(start..caret).unwrap_or("");
        let after_dot = start > 0 && text.as_bytes().get(start - 1) == Some(&b'.');
        if (!explicit && prefix.is_empty() && !after_dot && extra.is_empty()) || prefix.starts_with(|ch: char| ch.is_ascii_digit()) {
            return;
        }
        let Some(server) = self.server_for(plugin, path) else {
            extra.extend(document_words(&text, prefix));
            show_list(sci, start, extra);
            return;
        };
        let ticket = self.ticket.get() + 1;
        self.ticket.set(ticket);
        let origin = Origin { path: path.to_path_buf(), position: position_of(&text, caret) };
        self.with_server(server, |server| {
            server.sync(path, &text);
            server.completion(ticket, &origin, trigger);
        });
        *self.completion.borrow_mut() = Some(Pending { ticket, server, origin, document: sci.call(SCI_GETDOCPOINTER, 0, 0), start, items: Vec::new(), incomplete: false, extra });
    }

    /// Voce selezionata nella lista: firma e documentazione accanto, se l'opzione è attiva.
    pub fn on_selection(&self, settings: &Settings, path: Option<&Path>, selected: &str) {
        if option(settings, path, DOCS).is_none() {
            return;
        }
        let completion = self.completion.borrow();
        let Some(pending) = completion.as_ref() else { return };
        let Some(item) = pending.items.iter().find(|item| item.insert == selected) else {
            return self.popup.hide();
        };
        if let Some(doc) = &item.doc {
            self.tip.set(None);
            return self.show_doc(doc);
        }
        let ticket = self.ticket.get() + 1;
        self.ticket.set(ticket);
        self.tip.set(Some((ticket, None)));
        let (server, origin, item) = (pending.server, pending.origin.clone(), item.clone());
        drop(completion);
        self.with_server(server, |server| server.item_doc(ticket, &origin, &item));
    }

    /// Vai alla dichiarazione dal server del plugin; false se il plugin o il server non c'è (l'app cerca nel file).
    pub fn definition(&self, sci: &Sci, settings: &Settings, path: Option<&Path>) -> bool {
        let Some((plugin, path)) = path.and_then(|path| plugin_for(path).map(|plugin| (plugin, path))) else { return false };
        if !wants_server(settings, plugin) {
            return false;
        }
        let Some(server) = self.server_for(plugin, path) else { return false };
        let text = sci.text();
        let caret = sci.call(SCI_GETCURRENTPOS, 0, 0) as usize;
        let ticket = self.ticket.get() + 1;
        self.ticket.set(ticket);
        self.definition.set(Some(ticket));
        let origin = Origin { path: path.to_path_buf(), position: position_of(&text, caret) };
        self.with_server(server, |server| {
            server.sync(path, &text);
            server.definition(ticket, &origin);
        });
        true
    }

    pub fn take_navigation(&self) -> Option<Option<(PathBuf, (usize, usize))>> {
        self.navigation.borrow_mut().take()
    }

    pub fn on_list_closed(&self, sci: &Sci) {
        self.tip.set(None);
        self.popup.hide();
        sci.call(SCI_CALLTIPCANCEL, 0, 0);
    }

    /// Mouse fermo sul testo: il problema in quel punto, altrimenti la documentazione del simbolo.
    pub fn on_dwell(&self, sci: &Sci, settings: &Settings, path: Option<&Path>, position: isize) {
        if position < 0 || sci.call(SCI_AUTOCACTIVE, 0, 0) != 0 {
            return;
        }
        let position = position as usize;
        let text = sci.text();
        let point = position_of(&text, position);
        {
            let found = path.and_then(|path| {
                let visible = visible_slots(settings, path);
                let diagnostics = self.diagnostics.borrow();
                let slots = diagnostics.get(&key(path))?;
                slots.iter().zip(visible).filter(|(_, visible)| *visible).flat_map(|(list, _)| list).find(|diagnostic| diagnostic.start <= point && (point < diagnostic.end || diagnostic.start == diagnostic.end && point == diagnostic.start)).map(|diagnostic| diagnostic.message.clone())
            });
            if let Some(message) = found {
                return show_tip(sci, position, &message);
            }
        }
        let (Some(plugin), Some(path)) = (option(settings, path, DOCS), path) else { return };
        let Some(server) = self.server_for(plugin, path) else { return };
        let ticket = self.ticket.get() + 1;
        self.ticket.set(ticket);
        self.tip.set(Some((ticket, Some(position))));
        let origin = Origin { path: path.to_path_buf(), position: point };
        self.with_server(server, |server| {
            server.sync(path, &text);
            server.hover(ticket, &origin);
        });
    }

    pub fn on_dwell_end(&self, sci: &Sci) {
        if sci.call(SCI_AUTOCACTIVE, 0, 0) == 0 {
            self.on_list_closed(sci);
        }
    }

    pub fn on_modified(&self, settings: &Settings, path: Option<&Path>) {
        if path.is_some_and(|path| option(settings, Some(path), TYPE_CHECK).is_some() || local_checks(settings, path)) {
            // SAFETY: timer della finestra principale; se esiste già viene riavviato.
            unsafe { SetTimer(self.hwnd, CHECK_TIMER, CHECK_DELAY_MS, None) };
        }
    }

    /// Manda il testo al server e chiede il controllo; la diagnostica arriva dopo, con WM_PLUGIN_EVENT.
    pub fn check(&self, sci: &Sci, settings: &Settings, path: Option<&Path>) {
        // SAFETY: timer della finestra principale.
        unsafe { KillTimer(self.hwnd, CHECK_TIMER) };
        let Some(path) = path else { return };
        let text = sci.text();
        if let Some(list) = local_diagnostics(settings, path, &text) {
            self.diagnostics.borrow_mut().entry(key(path)).or_default()[LOCAL_SLOT] = list;
            self.apply_diagnostics(sci, settings, Some(path));
        }
        let Some(plugin) = option(settings, Some(path), TYPE_CHECK).filter(|&plugin| PLUGINS[plugin].server.is_some()) else { return };
        let Some(server) = self.server_for(plugin, path) else { return };
        self.with_server(server, |server| {
            server.sync(path, &text);
            server.check(path);
        });
    }

    /// Nei file JavaScript/TypeScript colora funzioni, tipi e proprietà come la 1.x (sempre) e, secondo le
    /// opzioni del plugin, il JSX e i template Angular come HTML, gli `styles` Angular come CSS.
    pub fn highlight(&self, sci: &Sci, settings: &Settings, path: Option<&Path>) {
        let length = sci.call(SCI_GETLENGTH, 0, 0);
        for indicator in HTML_INDICATORS.iter().map(|(indicator, _)| *indicator) {
            sci.call(SCI_SETINDICATORCURRENT, indicator, 0);
            sci.call(SCI_INDICATORCLEARRANGE, 0, length);
        }
        let extension = path.map(extension).unwrap_or_default();
        if !PLUGINS[SCRIPT_PLUGIN].handles(&extension) {
            return;
        }
        let fill = |indicator: usize, range: &std::ops::Range<usize>| {
            sci.call(SCI_SETINDICATORCURRENT, indicator, 0);
            sci.call(SCI_INDICATORFILLRANGE, range.start, range.len() as isize);
        };
        let text = sci.text();
        let react = ["jsx", "tsx", "js", "mjs", "cjs"].contains(&extension.as_str()) && option(settings, path, REACT).is_some();
        let angular = option(settings, path, ANGULAR).is_some();
        let html = if react || angular { inline_html::spans(&text, react, angular) } else { Vec::new() };
        for (range, role) in &html {
            let Some(&(indicator, _)) = HTML_INDICATORS.iter().find(|(_, candidate)| candidate == role) else { continue };
            fill(indicator, range);
        }
        let taken = merged(html.into_iter().map(|(range, _)| range).collect());
        for (range, role) in script_names::spans(&text) {
            let at = taken.partition_point(|taken| taken.end <= range.start);
            if taken.get(at).is_some_and(|taken| taken.start < range.end) {
                continue;
            }
            let indicator = match role {
                Role::Function => FUNCTION_INDICATOR,
                Role::Property => PROPERTY_INDICATOR,
                _ => TYPE_INDICATOR,
            };
            fill(indicator, &range);
        }
    }

    /// Tab diventata attiva: le sue sottolineature e un controllo aggiornato.
    pub fn on_activate(&self, sci: &Sci, settings: &Settings, path: Option<&Path>) {
        self.on_list_closed(sci);
        self.highlight(sci, settings, path);
        self.apply_diagnostics(sci, settings, path);
        self.check(sci, settings, path);
    }

    /// Tab chiusa: il server che resta senza file aperti si chiude.
    pub fn close(&self, path: &Path) {
        self.diagnostics.borrow_mut().remove(&key(path));
        for running in self.servers.borrow_mut().values_mut().filter(|running| !running.stopping) {
            running.server.close(path);
            if running.server.idle() {
                running.stop();
            }
        }
    }

    /// File cambiati su disco: risorse Android, proprietà di Spring, copybook e selettori Angular si rileggono.
    pub fn files_changed(&self) {
        android::forget();
        annotations::forget();
        cobol::forget();
        navigation::forget();
    }

    /// Impostazioni cambiate: si chiudono i server che non servono più e si riprovano quelli falliti.
    /// Sottolineature e controllo si aggiornano con la riattivazione della tab.
    pub fn apply_settings(&self, settings: &Settings) {
        self.failed.borrow_mut().clear();
        for running in self.servers.borrow_mut().values_mut().filter(|running| !running.stopping && !wants_server(settings, running.plugin)) {
            running.stop();
        }
    }

    /// Uscita dall'app: i server si chiudono da soli, tutti insieme, per al più SHUTDOWN_WAIT; poi si terminano.
    pub fn shutdown(&self) {
        let mut servers = self.servers.borrow_mut();
        for running in servers.values_mut().filter(|running| !running.stopping) {
            running.stop();
        }
        let deadline = std::time::Instant::now() + SHUTDOWN_WAIT;
        while std::time::Instant::now() < deadline && servers.values_mut().any(|running| !running.server.exited()) {
            let incoming = self.queue.lock().map(|mut queue| std::mem::take(&mut *queue)).unwrap_or_default();
            for message in incoming {
                let Incoming::Message(id, value) = message else { continue };
                if let Some(running) = servers.get_mut(&id) {
                    running.server.receive(&value);
                }
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        for running in servers.values_mut() {
            running.server.kill();
        }
    }

    /// Messaggi arrivati dai server; restituisce i problemi da mostrare nella Console.
    pub fn on_event(&self, sci: &Sci, settings: &Settings, path: Option<&Path>) -> Vec<CommandLog> {
        let incoming = self.queue.lock().map(|mut queue| std::mem::take(&mut *queue)).unwrap_or_default();
        for message in incoming {
            match message {
                Incoming::Message(id, value) => {
                    let Some(reply) = self.with_server(id, |server| server.receive(&value)).flatten() else { continue };
                    self.on_reply(sci, settings, path, reply);
                }
                Incoming::Exited(id, error) => {
                    let Some(running) = self.servers.borrow_mut().remove(&id) else { continue };
                    if running.stopping {
                        continue;
                    }
                    let definition = &PLUGINS[running.plugin];
                    self.failed.borrow_mut().insert(running.key);
                    let detail = if error.trim().is_empty() { "nessun messaggio di errore".into() } else { error };
                    self.problem(format!("server di {}", definition.name), Path::new(""), format!("Il server si è chiuso; si riprova cambiando le impostazioni dei plugin.\n{detail}"));
                }
            }
        }
        std::mem::take(&mut *self.problems.borrow_mut())
    }

    fn on_reply(&self, sci: &Sci, settings: &Settings, path: Option<&Path>, reply: Reply) {
        match reply {
            Reply::Completions { ticket, mut items, incomplete } => {
                let mut completion = self.completion.borrow_mut();
                let Some(pending) = completion.as_mut().filter(|pending| pending.ticket == ticket) else { return };
                if pending.document != sci.call(SCI_GETDOCPOINTER, 0, 0) {
                    return;
                }
                items.sort_by(|a, b| a.sort.cmp(&b.sort));
                let start = pending.start;
                let mut labels: Vec<String> = items.iter().map(|item| item.insert.clone()).collect();
                labels.extend(pending.extra.iter().cloned());
                pending.items = items;
                pending.incomplete = incomplete;
                drop(completion);
                // Senza risposta utile, le parole del documento; non dopo un punto, dove servono i membri.
                let caret = sci.call(SCI_GETCURRENTPOS, 0, 0) as usize;
                if labels.is_empty() && caret > start {
                    let text = sci.text();
                    labels = document_words(&text, text.get(start..caret).unwrap_or(""));
                }
                show_list(sci, start, labels);
            }
            Reply::Doc(ticket, text) => {
                let Some((_, position)) = self.tip.get().filter(|(expected, _)| *expected == ticket) else { return };
                if text.trim().is_empty() {
                    return;
                }
                match position {
                    Some(position) => show_tip(sci, position, &text),
                    None if sci.call(SCI_AUTOCACTIVE, 0, 0) != 0 => self.show_doc(&text),
                    None => {}
                }
            }
            Reply::Definition(ticket, found) => {
                if self.definition.get() == Some(ticket) {
                    self.definition.set(None);
                    *self.navigation.borrow_mut() = Some(found);
                }
            }
            Reply::Diagnostics { path: file, slot, list } => {
                let file_key = key(&file);
                self.diagnostics.borrow_mut().entry(file_key.clone()).or_default()[slot] = list;
                if path.is_some_and(|path| key(path) == file_key) {
                    self.apply_diagnostics(sci, settings, path);
                }
            }
        }
    }

    fn apply_diagnostics(&self, sci: &Sci, settings: &Settings, path: Option<&Path>) {
        let length = sci.call(SCI_GETLENGTH, 0, 0);
        for indicator in [ERROR_INDICATOR, WARNING_INDICATOR] {
            sci.call(SCI_SETINDICATORCURRENT, indicator, 0);
            sci.call(SCI_INDICATORCLEARRANGE, 0, length);
        }
        let Some(path) = path else { return };
        let visible = visible_slots(settings, path);
        let diagnostics = self.diagnostics.borrow();
        let Some(slots) = diagnostics.get(&key(path)) else { return };
        let text = sci.text();
        for diagnostic in slots.iter().zip(visible).filter(|(_, visible)| *visible).flat_map(|(list, _)| list) {
            let start = offset_of(&text, diagnostic.start);
            let end = offset_of(&text, diagnostic.end).max(start + 1).min(text.len());
            if end <= start {
                continue;
            }
            sci.call(SCI_SETINDICATORCURRENT, if diagnostic.error { ERROR_INDICATOR } else { WARNING_INDICATOR }, 0);
            sci.call(SCI_INDICATORFILLRANGE, start, (end - start) as isize);
        }
    }
}

/// Intervalli ordinati e senza sovrapposizioni.
fn merged(mut ranges: Vec<std::ops::Range<usize>>) -> Vec<std::ops::Range<usize>> {
    ranges.sort_by_key(|range| range.start);
    let mut out: Vec<std::ops::Range<usize>> = Vec::new();
    for range in ranges {
        match out.last_mut() {
            Some(last) if range.start <= last.end => last.end = last.end.max(range.end),
            _ => out.push(range),
        }
    }
    out
}

/// Mostra i suggerimenti che iniziano con quanto scritto da `start` al cursore; false se non ce n'è nessuno.
fn show_list(sci: &Sci, start: usize, labels: Vec<String>) -> bool {
    let caret = sci.call(SCI_GETCURRENTPOS, 0, 0) as usize;
    if caret < start {
        return false;
    }
    let text = sci.text();
    let prefix = text.get(start..caret).unwrap_or("").to_lowercase();
    let mut seen = HashSet::new();
    let shown: Vec<String> = labels.into_iter().filter(|label| !label.is_empty() && !label.contains('\n') && label.to_lowercase().starts_with(&prefix) && seen.insert(label.clone())).take(MAX_ITEMS).collect();
    if shown.is_empty() || (shown.len() == 1 && shown[0].to_lowercase() == prefix) {
        return false;
    }
    sci.call_str(SCI_AUTOCSHOW, caret - start, &shown.join("\n"));
    true
}

fn show_tip(sci: &Sci, position: usize, text: &str) {
    sci.call_str(SCI_CALLTIPSHOW, position, &trim_tip(text));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn suggests_document_words_by_prefix() {
        let words = document_words("let counter = 1; Count(counter); cont 9x", "co");
        assert_eq!(words, vec!["cont", "Count", "counter"]);
        assert!(document_words("abc", "abc").is_empty());
    }

    #[test]
    fn trims_long_tips() {
        let long = "x\n".repeat(100);
        assert_eq!(trim_tip(&long).lines().count(), MAX_TIP_LINES);
        assert!(trim_tip(&"è".repeat(2000)).ends_with('…'));
    }
}
