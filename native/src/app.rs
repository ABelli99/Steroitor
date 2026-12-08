//! Finestra principale: explorer a sinistra, tab, barra di ricerca ed editor Scintilla a destra, status bar in basso.
//! Tab, intestazioni e status bar sono disegnate a mano; c'è un documento Scintilla per tab.
use std::cell::{Cell, OnceCell, RefCell};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::SystemTime;

use notify_debouncer_mini::notify::RecommendedWatcher;
use notify_debouncer_mini::Debouncer;
use windows_sys::Win32::Foundation::{HINSTANCE, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows_sys::Win32::Graphics::Dwm::{DwmSetWindowAttribute, DWMWA_USE_IMMERSIVE_DARK_MODE};
use windows_sys::Win32::Graphics::Gdi::*;
use windows_sys::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress, LoadLibraryW};
use windows_sys::Win32::UI::Controls::{SetWindowTheme, WM_MOUSELEAVE, TTTOOLINFOW, TTF_SUBCLASS, TTM_ADDTOOLW, TTM_NEWTOOLRECTW, TTM_POP, TTM_UPDATETIPTEXTW, TTS_ALWAYSTIP, TTS_NOPREFIX, CDDS_ITEMPREPAINT, CDDS_PREPAINT, CDIS_FOCUS, CDIS_SELECTED, CDRF_DODEFAULT, CDRF_NOTIFYITEMDRAW, NMHDR, NMTVCUSTOMDRAW, NM_CUSTOMDRAW};
use windows_sys::Win32::UI::HiDpi::GetDpiForWindow;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::*;
use windows_sys::Win32::UI::Shell::{DragAcceptFiles, DragFinish, DragQueryFileW, HDROP};
use windows_sys::Win32::UI::WindowsAndMessaging::*;

use steroitor_core::git::history::ResetMode;
use steroitor_core::git::history::LogFilter;
use steroitor_core::git::parse::{BlameLine, FileStatus, Operation};
use steroitor_core::text::{decode, encode, TextFile};

use crate::clone_dialog;
use crate::compare::Compare;
use crate::dialogs::{copy_to_clipboard, message_box, open_files, pick_folder, save_file, wide};
use crate::explorer::{popup_menu, Action, Explorer};
use crate::find::{self, window_text, FindBar};
use crate::hunks;
use crate::indent;
use crate::git::{line_changes, repo_of, CommitRequest, Event, FileColors, Repo, Worker, WM_COMMAND_LOGGED, WM_GIT_EVENT};
use crate::lang::{self, Language};
use crate::minimap::{self, Minimap, WM_MINIMAP_LINE};
use crate::list::{decode_event, ListEvent, RowPaint, WM_LIST_EVENT, WM_LIST_PAINT};
use crate::paint::{fill, frame, round_rect, text, text_width};
use crate::panel::{self, BranchEntry, BranchRow, ConsoleTarget, DetailRow, Panel, RepoTab, Tab};
use crate::plugins::{self, Host};
use crate::prompt::{prompt, prompt_selected, prompt_text};
use crate::quick_open;
use crate::run;
use crate::sci::*;
use crate::session::{ProjectSession, Session, Settings, UnsavedTab};
use crate::settings_page;
use crate::terminal::{Terminal, WM_TERMINAL_EXIT, WM_TERMINAL_OUTPUT};
use crate::theme::{system_palette, Palette};

mod documents;
mod git_ui;
mod layout;
mod terminals;
mod window;

use window::window_proc;


const CLASS_NAME: &str = "SteroitorMain";
const TAB_HEIGHT: i32 = 34;
/// Barra in alto (Nuovo, Apri, …) e intestazione dell'explorer, come nella 1.x.
const TOP_BAR: i32 = 32;
const EXPLORER_HEADER: i32 = 30;
const BADGE_FONT_PX: i32 = 10;
const STATUS_HEIGHT: i32 = 24;
const SPLITTER: i32 = 4;
const TAB_MAX_WIDTH: i32 = 220;
const CLOSE_SIZE: i32 = 16;
const UI_FONT_PX: i32 = 13;
const TREE_ITEM_HEIGHT: i32 = 22;
const EXPLORER_WIDTH: i32 = 240;
const EXPLORER_MIN: i32 = 120;
const EDITOR_MIN: i32 = 200;
const PROJECT_BAR: i32 = 36;
const PROJECT_BUTTON: i32 = 28;
/// Striscia delle modifiche accanto all'editor: un segno per ogni riga cambiata, in proporzione al file.
const RULER: i32 = 10;
/// Il watcher (altro thread) avvisa la finestra con questo messaggio; le cartelle cambiate aspettano in `changes`.
const WM_FILES_CHANGED: u32 = WM_APP + 1;
/// Apre i file in `pending_open`, arrivati da un'altra istanza.
const WM_OPEN_PENDING: u32 = WM_APP + 4;
/// Timer che salva la sessione mentre ci sono modifiche non salvate: un crash o un riavvio non le perdono.
const SESSION_TIMER: usize = 5;
const SESSION_DELAY_MS: u32 = 30_000;
const VCS_COMMIT: usize = 8;
const VCS_FETCH_ALL: usize = 9;
const VCS_HISTORY: usize = 10;
const VCS_HISTORY_SELECTION: usize = 11;
const VCS_METHOD_MERGE: usize = 12;
const VCS_METHOD_REBASE: usize = 13;
const VCS_BRANCH_FROM: usize = 9000;
const SHELL_NEW: usize = 100;
const SHELL_DEFAULT: usize = 200;
const RUN_ADD: usize = 1;
const RUN_EDIT: usize = 2;
const RUN_REMOVE: usize = 3;
const RUN_CONFIG: usize = 100;
const EDIT_DECLARATION: usize = 1;
const LINK_INDICATOR: usize = 24;
const EDIT_CUT: usize = 2;
const EDIT_COPY: usize = 3;
const EDIT_PASTE: usize = 4;
const EDIT_SELECT_ALL: usize = 5;
const EDIT_BLAME: usize = 6;
const EDIT_HISTORY: usize = 7;
const EDIT_HISTORY_SELECTION: usize = 8;
const TREE_INDENT: i32 = 14;
const HEADER_FONT_PX: i32 = 11;
const MARKER_TIMER: usize = 1;
const MARKER_DELAY_MS: u32 = 300;
const GIT_MARGIN: usize = 1;
const BLAME_MARGIN: usize = 2;
const LOG_FILTER_TIMER: usize = 4;
const LOG_FILTER_DELAY_MS: u32 = 400;
const GUTTER_ROLLBACK: usize = 1;
const GUTTER_STAGE: usize = 2;
const GUTTER_DIFF: usize = 3;
const GUTTER_BLAME: usize = 4;
const BRANCH_LOG: usize = 1;
const BRANCH_CHECKOUT: usize = 2;
const BRANCH_MERGE: usize = 3;
const BRANCH_REBASE: usize = 4;
const BRANCH_NEW: usize = 5;
const MARKER_ADDED: usize = 0;
const MARKER_MODIFIED: usize = 1;
const MARKER_DELETED: usize = 2;
const LOG_CHECKOUT: usize = 1;
const LOG_BRANCH: usize = 2;
const LOG_TAG: usize = 3;
const LOG_CHERRY_PICK: usize = 4;
const LOG_REVERT: usize = 5;
const LOG_RESET_SOFT: usize = 6;
const LOG_RESET_MIXED: usize = 7;
const LOG_RESET_HARD: usize = 8;
const LOG_COPY_HASH: usize = 9;
const LOG_SHOW_CHANGES: usize = 10;
const LOG_REWORD: usize = 11;
const FILE_DIFF: usize = 1;
const FILE_OPEN: usize = 2;
const FILE_ROLLBACK: usize = 3;
const VCS_PULL: usize = 1;
const VCS_PUSH: usize = 2;
const VCS_FETCH: usize = 3;
const VCS_NEW_BRANCH: usize = 4;
const VCS_CHECKOUT: usize = 1000;
const VCS_MERGE: usize = 3000;
const VCS_REBASE: usize = 5000;
const VCS_STASH_POP: usize = 7000;
const VCS_STASH_DROP: usize = 8000;
const VCS_CONTINUE: usize = 5;
const VCS_ABORT: usize = 6;
const VCS_STASH_PUSH: usize = 7;

struct Doc {
    pointer: isize,
    path: Option<PathBuf>,
    untitled: u32,
    encoding: String,
    bom: bool,
    eol: usize,
    language: &'static Language,
    dirty: bool,
    /// Data di modifica del file quando è stato letto o salvato: dice se è cambiato su disco.
    modified: Option<SystemTime>,
    /// Cambiato su disco mentre non era la tab attiva: si ricarica quando la si apre.
    stale: bool,
    /// Selezione e scroll: in Scintilla appartengono alla vista, non al documento.
    anchor: isize,
    caret: isize,
    first_line: isize,
    /// Annotazioni (blame) mostrate nel margine, una per riga; vuoto se spente.
    blame: Vec<BlameLine>,
    /// Tab vuota nascosta che tiene il posto quando non c'è nessun file aperto (si vede "Nessun file aperto").
    placeholder: bool,
}

impl Doc {
    fn name(&self) -> String {
        match &self.path {
            Some(path) => path.file_name().map_or_else(|| path.display().to_string(), |name| name.to_string_lossy().into_owned()),
            None => format!("Senza titolo {}", self.untitled),
        }
    }

    /// Il file sta in una delle cartelle cambiate e su disco è diverso da come l'abbiamo letto o salvato.
    /// Una tab con modifiche non si tocca: si ricaricherebbe perdendole.
    fn changed_on_disk(&self, dirs: &[String]) -> bool {
        let Some(path) = self.path.as_deref().filter(|_| !self.dirty) else { return false };
        let in_changed_dir = dirs.iter().any(|dir| path.parent() == Some(Path::new(dir)));
        in_changed_dir && modified_time(path).is_some_and(|time| Some(time) != self.modified)
    }
}

/// Annotazione di una riga: hash breve, data, autore.
fn blame_label(entry: &BlameLine) -> String {
    if entry.hash.bytes().all(|byte| byte == b'0') {
        return format!(" {}", entry.author);
    }
    let date = crate::time::local_time(entry.timestamp);
    format!(" {} {} {}", entry.hash.get(..7).unwrap_or(&entry.hash), date.get(..10).unwrap_or(&date), entry.author)
}

/// Pulsanti dell'intestazione dell'explorer e del suo stato vuoto.
#[derive(Clone, Copy, PartialEq)]
enum HeaderButton {
    NewFile,
    Refresh,
    Collapse,
    OpenFolder,
    Clone,
}

/// Pulsanti della barra in alto, nell'ordine della 1.x.
#[derive(Clone, Copy, PartialEq)]
enum TopButton {
    New,
    Open,
    OpenFolder,
    Clone,
    NewProject,
    Run,
    Settings,
    Explorer,
    Panel,
}

/// Icona da un PNG (CreateIconFromResourceEx accetta il formato PNG delle icone).
fn png_icon(png: &[u8], size: i32) -> HICON {
    // SAFETY: dati del PNG validi per la chiamata; l'icona creata vive quanto l'app.
    unsafe { CreateIconFromResourceEx(png.as_ptr(), png.len() as u32, 1, 0x0003_0000, size, size, LR_DEFAULTCOLOR) }
}

fn operation_name(operation: &Operation) -> &'static str {
    match operation {
        Operation::Merge => "merge",
        Operation::Rebase => "rebase",
        Operation::CherryPick => "cherry-pick",
        Operation::Revert => "revert",
    }
}

fn modified_time(path: &Path) -> Option<SystemTime> {
    std::fs::metadata(path).and_then(|meta| meta.modified()).ok()
}

pub struct App {
    hwnd: HWND,
    sci: Sci,
    /// Vista nascosta per leggere il testo dei documenti non mostrati (le tab modificate da salvare nella sessione).
    scratch: Sci,
    /// Tab che si sta trascinando per riordinarla.
    tab_drag: Cell<Option<usize>>,
    minimap: Minimap,
    minimap_on: Cell<bool>,
    minimap_rect: Cell<RECT>,
    /// Righe cambiate rispetto a HEAD e colore, per la striscia delle modifiche.
    ruler: RefCell<Vec<(usize, u32)>>,
    explorer: Explorer,
    panel: Panel,
    dragging_panel: Cell<bool>,
    dragging_split: Cell<Option<panel::Split>>,
    find: FindBar,
    palette: Palette,
    settings: RefCell<Settings>,
    worker: Worker,
    compare: &'static Compare,
    plugins: Host,
    /// File da aprire mandati da un'altra istanza mentre era aperto un modale.
    pending_open: RefCell<Vec<PathBuf>>,
    session_pending: Cell<bool>,
    /// Simbolo sottolineato con Ctrl premuto (inizio, fine).
    link: Cell<Option<(usize, usize)>>,
    repos: RefCell<Vec<Repo>>,
    colors: RefCell<FileColors>,
    /// Contenuto in HEAD dei file aperti (None = non tracciato), per i marker nel gutter.
    heads: RefCell<HashMap<String, Option<String>>>,
    head_requests: RefCell<std::collections::HashSet<String>>,
    /// Cresce a ogni spostamento di HEAD: le risposte con un numero vecchio si scartano.
    head_generation: Cell<u64>,
    docs: RefCell<Vec<Doc>>,
    active: Cell<usize>,
    next_untitled: Cell<u32>,
    font: Cell<HFONT>,
    edit_brush: HBRUSH,
    tabs: RefCell<Vec<(RECT, RECT)>>,
    top_buttons: RefCell<Vec<(RECT, TopButton)>>,
    explorer_icons: Cell<windows_sys::Win32::UI::Controls::HIMAGELIST>,
    header_font: Cell<HFONT>,
    header_buttons: RefCell<Vec<(RECT, HeaderButton)>>,
    /// Ultima posizione del mouse nella finestra, per gli effetti al passaggio; None quando esce.
    pointer: Cell<Option<(i32, i32)>>,
    tracking: Cell<bool>,
    /// Elementi della status bar cliccabili: un branch per repository, l'interruttore dell'a capo.
    vcs_rects: RefCell<Vec<(RECT, PathBuf)>>,
    wrap_rect: Cell<RECT>,
    app_icon: HICON,
    badge_font: Cell<HFONT>,
    /// Font da 12 px del pannello inferiore e della status bar, come nella 1.x.
    fonts: Cell<crate::fonts::Fonts>,
    eol_rect: Cell<RECT>,
    explorer_width: Cell<i32>,
    explorer_visible: Cell<bool>,
    dragging: Cell<bool>,
    wrap: Cell<bool>,
    watcher: RefCell<Option<Debouncer<RecommendedWatcher>>>,
    /// Dal watcher: cartelle cambiate e repository con metadati Git cambiati.
    changes: RefCell<Changes>,
    /// I progetti della finestra, nell'ordine della barra: quello attivo vive nei campi qui sopra e ha il posto vuoto.
    projects: RefCell<Vec<Option<Parked>>>,
    current: Cell<usize>,
    /// Pulsanti della barra dei progetti; l'ultimo è il `+`.
    project_rects: RefCell<Vec<RECT>>,
    tooltip: HWND,
    hovered: Cell<Option<usize>>,
}

type Changes = Arc<Mutex<(Vec<String>, Vec<PathBuf>)>>;

/// Un progetto non attivo: gli stessi campi che `App` ha per quello attivo, scambiati al cambio di progetto.
struct Parked {
    explorer: Explorer,
    docs: Vec<Doc>,
    active: usize,
    repos: Vec<Repo>,
    colors: FileColors,
    heads: HashMap<String, Option<String>>,
    watcher: Option<Debouncer<RecommendedWatcher>>,
    /// Le modifiche viste dal watcher mentre il progetto non è attivo aspettano qui.
    changes: Changes,
    panel: panel::ProjectState,
    /// Ripristinato e mai aperto: cosa caricare alla prima attivazione.
    pending: Option<ProjectSession>,
}

impl Parked {
    fn folder(&self) -> Option<PathBuf> {
        self.pending.as_ref().map_or_else(|| self.explorer.root(), |pending| pending.folder.clone())
    }

    fn session(&self, text_of: impl Fn(isize) -> String) -> ProjectSession {
        if let Some(pending) = &self.pending {
            return pending.clone();
        }
        session_of(self.explorer.root(), &self.docs, self.active, text_of)
    }
}

/// Cartella, file con un percorso, tab attiva (contata tra quei file) e testo delle tab modificate o senza titolo.
fn session_of(folder: Option<PathBuf>, docs: &[Doc], active: usize, text_of: impl Fn(isize) -> String) -> ProjectSession {
    let saved: Vec<(usize, PathBuf)> = docs.iter().enumerate().filter_map(|(index, doc)| doc.path.clone().map(|path| (index, path))).collect();
    let active = saved.iter().position(|(index, _)| *index == active).unwrap_or(0);
    let unsaved = docs
        .iter()
        .filter(|doc| doc.dirty)
        .map(|doc| UnsavedTab { path: doc.path.clone(), content: text_of(doc.pointer), encoding: doc.encoding.clone(), bom: doc.bom })
        .collect();
    ProjectSession { folder, files: saved.into_iter().map(|(_, path)| path).collect(), active, unsaved }
}

/// Invia file e cartelle alla finestra già aperta (se c'è) e la porta in primo piano; true se l'ha trovata.
pub fn forward_to_running(paths: &[PathBuf]) -> bool {
    use windows_sys::Win32::System::DataExchange::COPYDATASTRUCT;
    let class = wide(CLASS_NAME);
    // SAFETY: la struttura e il testo vivono per tutta la SendMessageW, che è sincrona.
    unsafe {
        let existing = FindWindowW(class.as_ptr(), std::ptr::null());
        if existing.is_null() {
            return false;
        }
        let joined = paths.iter().map(|path| std::path::absolute(path).unwrap_or_else(|_| path.clone()).to_string_lossy().into_owned()).collect::<Vec<_>>().join("\n");
        let text: Vec<u16> = joined.encode_utf16().collect();
        let data = COPYDATASTRUCT { dwData: COPYDATA_OPEN, cbData: (text.len() * 2) as u32, lpData: text.as_ptr() as *mut _ };
        SendMessageW(existing, WM_COPYDATA, 0, &data as *const COPYDATASTRUCT as isize);
        if IsIconic(existing) != 0 {
            ShowWindow(existing, SW_RESTORE);
        }
        SetForegroundWindow(existing);
        true
    }
}

const COPYDATA_OPEN: usize = 0x5354_4f50;

fn folder_name(folder: Option<&Path>) -> String {
    folder.map_or_else(|| "Senza cartella".into(), |folder| folder.file_name().map_or_else(|| folder.display().to_string(), |name| name.to_string_lossy().into_owned()))
}

/// Iniziale mostrata nella barra dei progetti.
fn folder_initial(folder: Option<&Path>) -> String {
    folder.and_then(|folder| folder.file_name()).and_then(|name| name.to_string_lossy().chars().find(|ch| ch.is_alphanumeric())).map_or_else(|| "?".into(), |ch| ch.to_uppercase().collect())
}

/// Tooltip con il nome del progetto sotto il mouse, sulla barra dei progetti.
fn create_tooltip(owner: HWND) -> HWND {
    let class = wide("tooltips_class32");
    // SAFETY: finestra di tooltip posseduta dalla finestra principale; la struttura vive per la chiamata.
    unsafe {
        let tooltip = CreateWindowExW(WS_EX_TOPMOST, class.as_ptr(), std::ptr::null(), WS_POPUP | TTS_NOPREFIX | TTS_ALWAYSTIP, 0, 0, 0, 0, owner, std::ptr::null_mut(), std::ptr::null_mut(), std::ptr::null());
        let mut empty = [0u16];
        let mut tool: TTTOOLINFOW = std::mem::zeroed();
        tool.cbSize = std::mem::size_of::<TTTOOLINFOW>() as u32;
        tool.uFlags = TTF_SUBCLASS;
        tool.hwnd = owner;
        tool.lpszText = empty.as_mut_ptr();
        SendMessageW(tooltip, TTM_ADDTOOLW, 0, &tool as *const _ as isize);
        tooltip
    }
}

thread_local! {
    static APP: OnceCell<&'static App> = const { OnceCell::new() };
}

fn app() -> Option<&'static App> {
    APP.with(|cell| cell.get().copied())
}

fn eol_of(text: &str) -> usize {
    if text.contains("\r\n") {
        SC_EOL_CRLF
    } else if text.contains('\n') {
        SC_EOL_LF
    } else if text.contains('\r') {
        SC_EOL_CR
    } else {
        SC_EOL_CRLF
    }
}

fn eol_label(eol: usize) -> &'static str {
    match eol {
        SC_EOL_LF => "LF",
        SC_EOL_CR => "CR",
        _ => "CRLF",
    }
}

fn contains(rect: &RECT, x: i32, y: i32) -> bool {
    x >= rect.left && x < rect.right && y >= rect.top && y < rect.bottom
}

/// Menu contestuali scuri come il resto dell'app: API non documentata di uxtheme (ordinali 135 e 136), la usa anche Notepad++.
fn dark_menus() {
    // SAFETY: se gli ordinali non esistono GetProcAddress restituisce None e non si chiama nulla.
    unsafe {
        let name = wide("uxtheme.dll");
        let module = LoadLibraryW(name.as_ptr());
        if module.is_null() {
            return;
        }
        if let Some(set_mode) = GetProcAddress(module, 135 as *const u8) {
            let set_mode: unsafe extern "system" fn(i32) -> i32 = std::mem::transmute(set_mode);
            set_mode(2);
        }
        if let Some(flush) = GetProcAddress(module, 136 as *const u8) {
            let flush: unsafe extern "system" fn() = std::mem::transmute(flush);
            flush();
        }
    }
}

impl App {
    pub fn create(instance: HINSTANCE, arguments: Vec<PathBuf>) -> &'static App {
        let palette = system_palette();
        let session = Session::load();
        if palette.dark {
            dark_menus();
        }
        let class_name = wide(CLASS_NAME);
        // SAFETY: chiamate Win32 con strutture inizializzate e stringhe terminate da zero.
        let (hwnd, editor) = unsafe {
            let class = WNDCLASSEXW {
                cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
                lpfnWndProc: Some(window_proc),
                hInstance: instance,
                hCursor: LoadCursorW(std::ptr::null_mut(), IDC_ARROW),
                lpszClassName: class_name.as_ptr(),
                style: CS_DBLCLKS,
                ..std::mem::zeroed()
            };
            RegisterClassExW(&class);
            let title = wide("Steroitor");
            let [left, top, right, bottom] = session.window.unwrap_or([CW_USEDEFAULT, CW_USEDEFAULT, CW_USEDEFAULT + 1200, CW_USEDEFAULT + 800]);
            let hwnd = CreateWindowExW(
                WS_EX_ACCEPTFILES,
                class_name.as_ptr(),
                title.as_ptr(),
                WS_OVERLAPPEDWINDOW | WS_CLIPCHILDREN,
                left,
                top,
                if session.window.is_some() { right - left } else { 1200 },
                if session.window.is_some() { bottom - top } else { 800 },
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                instance,
                std::ptr::null(),
            );
            let dark: i32 = palette.dark.into();
            DwmSetWindowAttribute(hwnd, DWMWA_USE_IMMERSIVE_DARK_MODE as u32, (&dark as *const i32).cast(), 4);
            DragAcceptFiles(hwnd, 1);
            let scintilla = wide("Scintilla");
            let editor = CreateWindowExW(0, scintilla.as_ptr(), std::ptr::null(), WS_CHILD | WS_VISIBLE, 0, 0, 0, 0, hwnd, std::ptr::null_mut(), instance, std::ptr::null());
            if palette.dark {
                let theme = wide("DarkMode_Explorer");
                SetWindowTheme(editor, theme.as_ptr(), std::ptr::null());
            }
            (hwnd, editor)
        };

        let settings = Settings::load();
        let worker = Worker::new(hwnd);
        let app: &'static App = Box::leak(Box::new(App {
            hwnd,
            sci: Sci::new(editor),
            // SAFETY: controllo figlio nascosto della finestra principale.
            scratch: Sci::new(unsafe { CreateWindowExW(0, wide("Scintilla").as_ptr(), std::ptr::null(), WS_CHILD, 0, 0, 0, 0, hwnd, std::ptr::null_mut(), instance, std::ptr::null()) }),
            tab_drag: Cell::new(None),
            minimap: Minimap::create(hwnd, instance, editor, &palette),
            minimap_on: Cell::new(session.minimap),
            minimap_rect: Cell::new(RECT { left: 0, top: 0, right: 0, bottom: 0 }),
            ruler: RefCell::new(Vec::new()),
            explorer: Explorer::create(hwnd, instance, &palette),
            panel: Panel::create(hwnd, instance, &palette),
            dragging_panel: Cell::new(false),
            dragging_split: Cell::new(None),
            find: FindBar::create(hwnd, instance),
            palette,
            compare: Compare::create(hwnd, instance, &palette, settings.editor.font_size_fraction(), worker.clone()),
            settings: RefCell::new(settings),
            worker,
            plugins: Host::new(hwnd, crate::session::data_dir(), palette),
            pending_open: RefCell::new(Vec::new()),
            session_pending: Cell::new(false),
            link: Cell::new(None),
            repos: RefCell::new(Vec::new()),
            colors: RefCell::new(FileColors::default()),
            heads: RefCell::new(HashMap::new()),
            head_requests: RefCell::default(),
            head_generation: Cell::new(0),
            docs: RefCell::new(Vec::new()),
            active: Cell::new(0),
            next_untitled: Cell::new(1),
            font: Cell::new(std::ptr::null_mut()),
            // SAFETY: pennello creato una volta e usato per tutta la vita dell'app.
            edit_brush: unsafe { CreateSolidBrush(palette.editor) },
            tabs: RefCell::new(Vec::new()),
            top_buttons: RefCell::new(Vec::new()),
            explorer_icons: Cell::new(0),
            header_font: Cell::new(std::ptr::null_mut()),
            header_buttons: RefCell::new(Vec::new()),
            pointer: Cell::new(None),
            tracking: Cell::new(false),
            vcs_rects: RefCell::new(Vec::new()),
            wrap_rect: Cell::new(RECT { left: 0, top: 0, right: 0, bottom: 0 }),
            app_icon: png_icon(include_bytes!("../icons/32x32.png"), 32),
            badge_font: Cell::new(std::ptr::null_mut()),
            fonts: Cell::new(crate::fonts::Fonts::NONE),
            eol_rect: Cell::new(RECT { left: 0, top: 0, right: 0, bottom: 0 }),
            explorer_width: Cell::new(session.explorer_width.unwrap_or(EXPLORER_WIDTH)),
            explorer_visible: Cell::new(session.explorer_visible.unwrap_or(true)),
            dragging: Cell::new(false),
            wrap: Cell::new(session.wrap),
            watcher: RefCell::new(None),
            changes: RefCell::default(),
            projects: RefCell::new(Vec::new()),
            current: Cell::new(0),
            project_rects: RefCell::new(Vec::new()),
            tooltip: create_tooltip(hwnd),
            hovered: Cell::new(None),
        }));
        APP.with(|cell| cell.set(app).ok());
        // SAFETY: icone della finestra create qui e tenute per tutta la vita dell'app.
        unsafe {
            SendMessageW(hwnd, WM_SETICON, ICON_SMALL as usize, app.app_icon as isize);
            SendMessageW(hwnd, WM_SETICON, ICON_BIG as usize, png_icon(include_bytes!("../icons/128x128.png"), 128) as isize);
        }
        app.panel.visible.set(session.panel_visible.unwrap_or(true));
        app.panel.height.set(session.panel_height.unwrap_or(200));
        app.panel.details_width.set(session.details_width.unwrap_or(panel::DETAILS_WIDTH));
        app.panel.preview_split.set(session.preview_split.unwrap_or(0.5).clamp(0.0, 1.0));
        app.panel.tab.set(match session.panel_tab.as_deref() {
            Some("git") => Tab::Git,
            Some("commit") => Tab::Commit,
            _ => Tab::Console,
        });
        app.panel.attach();
        app.configure_editor();
        app.update_font();

        // Il progetto attivo si carica subito, gli altri quando li si apre.
        let saved = session.project_list();
        let active = session.active_project.min(saved.len() - 1);
        for (index, project) in saved.iter().enumerate() {
            let parked = (index != active).then(|| app.park(Some(project.clone())));
            app.projects.borrow_mut().push(parked);
        }
        app.current.set(active);
        app.load_project(saved[active].clone());

        // Da riga di comando: una cartella apre (o porta in primo piano) il suo progetto, i file vanno in quello attivo.
        let (folders, files): (Vec<PathBuf>, Vec<PathBuf>) = arguments.into_iter().partition(|path| path.is_dir());
        if let Some(folder) = folders.into_iter().next() {
            app.open_project(folder);
        }
        for file in files.iter().filter(|file| file.is_file()) {
            app.open(file);
        }
        app.layout();
        // SAFETY: finestra appena creata da questo thread.
        unsafe {
            ShowWindow(hwnd, if session.maximized { SW_SHOWMAXIMIZED } else { SW_SHOW });
        }
        app.focus_editor();
        app
    }

    fn dpi(&self) -> i32 {
        // SAFETY: finestra valida.
        unsafe { GetDpiForWindow(self.hwnd) as i32 }
    }

    fn scale(&self, value: i32) -> i32 {
        crate::paint::scale(self.hwnd, value)
    }

    fn update_font(&self) {
        let face = wide("Segoe UI");
        // SAFETY: il font precedente non è più selezionato in nessun DC quando lo si elimina.
        unsafe {
            let font = CreateFontW(-self.scale(UI_FONT_PX), 0, 0, 0, 400, 0, 0, 0, DEFAULT_CHARSET as u32, 0, 0, CLEARTYPE_QUALITY as u32, 0, face.as_ptr());
            for control in [self.find.find, self.find.replace] {
                SendMessageW(control, WM_SETFONT, font as usize, 1);
            }
            let icons = crate::icons::image_list(&self.palette, self.scale(16));
            self.explorer.set_font(font, self.scale(TREE_ITEM_HEIGHT), self.scale(TREE_INDENT));
            self.explorer.set_image_list(icons);
            for parked in self.projects.borrow().iter().flatten() {
                parked.explorer.set_font(font, self.scale(TREE_ITEM_HEIGHT), self.scale(TREE_INDENT));
                parked.explorer.set_image_list(icons);
            }
            let old_icons = self.explorer_icons.replace(icons);
            if old_icons != 0 {
                windows_sys::Win32::UI::Controls::ImageList_Destroy(old_icons);
            }
            let header = CreateFontW(-self.scale(HEADER_FONT_PX), 0, 0, 0, 600, 0, 0, 0, DEFAULT_CHARSET as u32, 0, 0, CLEARTYPE_QUALITY as u32, 0, face.as_ptr());
            let old_header = self.header_font.replace(header);
            if !old_header.is_null() {
                DeleteObject(old_header);
            }
            self.plugins.set_font(font);
            let fonts = crate::fonts::Fonts::create(|value| self.scale(value));
            self.fonts.replace(fonts).delete();
            SendMessageW(self.panel.message, WM_SETFONT, fonts.mono as usize, 1);
            for control in [self.panel.filter_text, self.panel.filter_author, self.panel.filter_path] {
                SendMessageW(control, WM_SETFONT, fonts.text as usize, 1);
            }
            // Altezze delle righe della 1.x: 22 px nel log, 20 nei branch, 18 nei dettagli e nei file da committare.
            for (list, height) in [(&self.panel.log, 22), (&self.panel.branches, 20), (&self.panel.details, 18), (&self.panel.files, 18)] {
                list.set_row_height(self.scale(height));
            }
            let badge = CreateFontW(-self.scale(BADGE_FONT_PX), 0, 0, 0, 600, 0, 0, 0, DEFAULT_CHARSET as u32, 0, 0, CLEARTYPE_QUALITY as u32, 0, face.as_ptr());
            let old_badge = self.badge_font.replace(badge);
            if !old_badge.is_null() {
                DeleteObject(old_badge);
            }
            crate::menu::set_style(&self.palette, font);
            let old = self.font.replace(font);
            if !old.is_null() {
                DeleteObject(old);
            }
        }
    }

    fn configure_editor(&self) {
        let sci = &self.sci;
        sci.call(SCI_SETMULTIPLESELECTION, 1, 0);
        sci.call(SCI_USEPOPUP, 0, 0);
        sci.call(SCI_SETADDITIONALSELECTIONTYPING, 1, 0);
        sci.call(SCI_SETMULTIPASTE, 1, 0);
        sci.call(SCI_SETSCROLLWIDTH, 1, 0);
        sci.call(SCI_SETSCROLLWIDTHTRACKING, 1, 0);
        sci.call(SCI_SETCARETLINEVISIBLE, 1, 0);
        sci.call(SCI_SETCARETLINEVISIBLEALWAYS, 1, 0);
        sci.call(SCI_SETCARETWIDTH, 2, 0);
        sci.call(SCI_SETINDENTATIONGUIDES, SC_IV_LOOKBOTH, 0);
        sci.call(SCI_SETMARGINTYPEN, 0, SC_MARGIN_NUMBER);
        sci.call(SCI_SETMARGINLEFT, 0, 4);
        sci.call(SCI_SETMODEVENTMASK, (SC_MOD_INSERTTEXT | SC_MOD_DELETETEXT) as usize, 0);
        sci.call(SCI_SETMARGINTYPEN, GIT_MARGIN, SC_MARGIN_SYMBOL);
        sci.call(SCI_SETMARGINMASKN, GIT_MARGIN, 0b111);
        sci.call(SCI_SETMARGINWIDTHN, GIT_MARGIN, self.scale(6) as isize);
        sci.call(SCI_SETMARGINSENSITIVEN, GIT_MARGIN, 1);
        sci.call(SCI_SETMARGINTYPEN, BLAME_MARGIN, SC_MARGIN_TEXT);
        sci.call(SCI_SETMARGINWIDTHN, BLAME_MARGIN, 0);
        sci.call(SCI_SETMARGINSENSITIVEN, BLAME_MARGIN, 1);
        sci.call(SCI_SETMARGINMASKN, BLAME_MARGIN, 0);
        for (marker, color) in [(MARKER_ADDED, self.palette.git_added), (MARKER_MODIFIED, self.palette.git_modified), (MARKER_DELETED, self.palette.danger)] {
            sci.call(SCI_MARKERDEFINE, marker, SC_MARK_LEFTRECT);
            sci.call(SCI_MARKERSETBACK, marker, color as isize);
            self.minimap.define_marker(marker, SC_MARK_LEFTRECT, color);
        }
        sci.call(SCI_SETWRAPMODE, if self.wrap.get() { SC_WRAP_WORD } else { 0 }, 0);
        let opaque = |color: u32| (color | 0xFF00_0000) as isize;
        let palette = &self.palette;
        sci.call(SCI_SETELEMENTCOLOUR, SC_ELEMENT_CARET, opaque(palette.accent));
        sci.call(SCI_SETELEMENTCOLOUR, SC_ELEMENT_CARET_LINE_BACK, opaque(palette.active_line));
        sci.call(SCI_SETELEMENTCOLOUR, SC_ELEMENT_SELECTION_BACK, opaque(palette.selection));
        sci.call(SCI_SETELEMENTCOLOUR, SC_ELEMENT_SELECTION_ADDITIONAL_BACK, opaque(palette.selection));
        sci.call(SCI_SETELEMENTCOLOUR, SC_ELEMENT_SELECTION_INACTIVE_BACK, opaque(palette.selection));
        sci.call(SCI_SETMARGINBACKN, 0, palette.editor as isize);
        sci.call(SCI_SETMARGINBACKN, GIT_MARGIN, palette.editor as isize);
        sci.call(SCI_SETMARGINBACKN, BLAME_MARGIN, palette.panel as isize);
        sci.call(SCI_INDICSETSTYLE, find::INDICATOR, INDIC_ROUNDBOX);
        sci.call(SCI_INDICSETFORE, find::INDICATOR, palette.accent as isize);
        sci.call(SCI_INDICSETALPHA, find::INDICATOR, 60);
        sci.call(SCI_INDICSETOUTLINEALPHA, find::INDICATOR, 160);
        sci.call(SCI_INDICSETUNDER, find::INDICATOR, 1);
        Host::configure(sci, palette);
        sci.call(SCI_INDICSETSTYLE, LINK_INDICATOR, INDIC_PLAIN);
        sci.call(SCI_INDICSETFORE, LINK_INDICATOR, palette.accent as isize);
        crate::definition_link::attach(sci.hwnd, self.hwnd);
    }

    /// Le funzioni dei plugin vogliono editor, impostazioni e percorso della tab attiva.
    fn with_plugins(&self, action: impl FnOnce(&Host, &Sci, &Settings, Option<&Path>)) {
        let path = self.active_path();
        action(&self.plugins, &self.sci, &self.settings.borrow(), path.as_deref());
    }

    /// Stili e interlinea sono della vista: si riapplicano a ogni cambio di tab.
    fn apply_styles(&self, language: &Language) {
        let style = self.settings.borrow().editor;
        lang::apply_styles(&self.sci, language, &self.palette, style.font_size_fraction());
        self.minimap.show_document(self.sci.call(SCI_GETDOCPOINTER, 0, 0), language, &self.palette, self.wrap.get());
        self.sci.call(SCI_SETEXTRAASCENT, 0, 0);
        self.sci.call(SCI_SETEXTRADESCENT, 0, 0);
        let natural = self.sci.call(SCI_TEXTHEIGHT, 0, 0) as i32;
        let (ascent, descent) = style.line_spacing(self.dpi(), natural);
        self.sci.call(SCI_SETEXTRAASCENT, ascent as usize, 0);
        self.sci.call(SCI_SETEXTRADESCENT, descent as usize, 0);
    }

    /// Invio: la riga nuova indentata come in CodeMirror (vedi `indent`), con un solo cursore.
    fn indent_new_line(&self, ch: i32) {
        let sci = &self.sci;
        let mode = sci.call(SCI_GETEOLMODE, 0, 0) as usize;
        let enter = if mode == SC_EOL_CR { b'\r' } else { b'\n' };
        if ch != i32::from(enter) || sci.call(SCI_GETSELECTIONS, 0, 0) > 1 {
            return;
        }
        let line = sci.call(SCI_LINEFROMPOSITION, sci.call(SCI_GETCURRENTPOS, 0, 0) as usize, 0).max(0) as usize;
        if line == 0 {
            return;
        }
        let unit = match sci.call(SCI_GETINDENT, 0, 0) {
            0 => sci.call(SCI_GETTABWIDTH, 0, 0),
            unit => unit,
        } as usize;
        let path = self.active_path();
        let plugin_column = plugins::new_line_column(sci, &self.settings.borrow(), path.as_deref(), line, unit);
        let next = plugin_column.map_or_else(
            || indent::after_enter(&sci.line(line - 1), sci.call(SCI_GETLINEINDENTATION, line - 1, 0).max(0) as usize, &sci.line(line), unit),
            |columns| indent::NewLine { columns, closer: None },
        );
        let tabs = sci.call(SCI_GETUSETABS, 0, 0) as usize;
        if plugin_column.is_some() {
            // COBOL va a colonne: solo spazi.
            sci.call(SCI_SETUSETABS, 0, 0);
        }
        sci.call(SCI_BEGINUNDOACTION, 0, 0);
        sci.call(SCI_SETLINEINDENTATION, line, next.columns as isize);
        sci.call(SCI_SETUSETABS, tabs, 0);
        if let Some(columns) = next.closer {
            let eol = match mode {
                SC_EOL_CRLF => "\r\n",
                SC_EOL_CR => "\r",
                _ => "\n",
            };
            sci.call_str(SCI_INSERTTEXT, sci.call(SCI_GETLINEINDENTPOSITION, line, 0) as usize, eol);
            sci.call(SCI_SETLINEINDENTATION, line + 1, columns as isize);
        }
        sci.call(SCI_GOTOPOS, sci.call(SCI_GETLINEINDENTPOSITION, line, 0) as usize, 0);
        sci.call(SCI_ENDUNDOACTION, 0, 0);
    }

    /// Tab e indentazione sono del documento attivo.
    fn apply_indentation(&self) {
        let style = self.settings.borrow().editor;
        self.sci.call(SCI_SETTABWIDTH, style.tab_size, 0);
        self.sci.call(SCI_SETINDENT, style.indent_size, 0);
        self.sci.call(SCI_SETUSETABS, style.use_tabs.into(), 0);
    }

    /// Ctrl+Alt+S: pagina impostazioni; salvando si applicano subito a tutte le tab.
    fn open_settings(&self) {
        let current = self.settings.borrow().clone();
        let Some(changed) = settings_page::edit(self.hwnd, &self.palette, self.font.get(), &current, steroitor_core::shells::detect()) else { return };
        if changed == current {
            return;
        }
        changed.save();
        self.compare.set_font_fraction(changed.editor.font_size_fraction());
        *self.settings.borrow_mut() = changed;
        self.with_plugins(|plugins, _, settings, _| plugins.apply_settings(settings));
        self.remember_view();
        self.apply_indentation_all();
        // Riattiva la tab corrente (forzando il cambio) per ridare documento, stili e posizione alla vista.
        let active = self.active.replace(usize::MAX);
        self.activate(active);
    }

    /// Tab e indentazione su ogni documento del progetto attivo; poi va riattivata la tab corrente.
    fn apply_indentation_all(&self) {
        let pointers: Vec<isize> = self.docs.borrow().iter().map(|doc| doc.pointer).collect();
        for pointer in pointers {
            self.sci.call(SCI_SETDOCPOINTER, 0, pointer);
            self.apply_indentation();
        }
    }

    fn set_language(&self, language: &'static Language) {
        lang::set_lexer(&self.sci, language);
    }

    /// Ctrl+B (come IntelliJ): dichiarazione del simbolo sotto il cursore. Prima come la 1.x (nel file,
    /// nel modulo importato, nel componente del tag), poi dal server del plugin o cercandola nel file.
    fn go_to_declaration(&self) {
        let caret = self.sci.call(SCI_GETCURRENTPOS, 0, 0) as usize;
        let jump = plugins::jump(&self.settings.borrow(), self.active_path().as_deref(), &self.sci.text(), caret);
        match jump {
            Some(plugins::Jump::Here(offset)) => {
                self.sci.call(SCI_GOTOPOS, offset, 0);
                self.center_line(self.sci.call(SCI_LINEFROMPOSITION, offset, 0).max(0) as usize);
                return;
            }
            Some(plugins::Jump::File(path, position)) => return self.navigate(&path, position),
            None => {}
        }
        let mut asked = false;
        self.with_plugins(|plugins, sci, settings, path| asked = plugins.definition(sci, settings, path));
        if !asked {
            self.local_declaration();
        }
    }

    fn local_declaration(&self) {
        let caret = self.sci.call(SCI_GETCURRENTPOS, 0, 0) as usize;
        let start = self.sci.call(SCI_WORDSTARTPOSITION, caret, 1) as usize;
        let end = self.sci.call(SCI_WORDENDPOSITION, caret, 1) as usize;
        let text = self.sci.text();
        let Some(word) = text.get(start..end).filter(|word| !word.is_empty()) else { return };
        if let Some(found) = plugins::local_declaration(&text, word) {
            self.sci.call(SCI_SETSEL, found, (found + word.len()) as isize);
            self.center_line(self.sci.call(SCI_LINEFROMPOSITION, found, 0).max(0) as usize);
        }
    }

    /// Ctrl+mouse sull'editor (vedi `definition_link`): restituisce 1 se il clic va alla dichiarazione.
    fn on_editor_link(&self, action: usize, lparam: LPARAM) -> LRESULT {
        use crate::definition_link::{ACTIVE, CLICK, HOVER};
        if action == ACTIVE {
            return LRESULT::from(self.link.get().is_some());
        }
        let (x, y) = ((lparam & 0xFFFF) as i16 as isize, ((lparam >> 16) & 0xFFFF) as i16 as isize);
        let position = self.sci.call(SCI_POSITIONFROMPOINTCLOSE, x as usize, y);
        let range = if action == HOVER || action == CLICK {
            let text = self.sci.text();
            (position >= 0).then(|| plugins::link_at(&self.settings.borrow(), self.active_path().as_deref(), &text, position as usize)).flatten()
        } else {
            None
        };
        let range = range.map(|range| (range.start, range.end));
        if action == CLICK {
            self.set_link(None);
            let Some((start, _)) = range else { return 0 };
            self.sci.call(SCI_SETEMPTYSELECTION, start, 0);
            self.go_to_declaration();
            self.focus_editor();
            return 1;
        }
        self.set_link(range);
        0
    }

    fn set_link(&self, range: Option<(usize, usize)>) {
        if self.link.get() == range {
            return;
        }
        if let Some((start, end)) = self.link.replace(range) {
            self.sci.call(SCI_SETINDICATORCURRENT, LINK_INDICATOR, 0);
            self.sci.call(SCI_INDICATORCLEARRANGE, start, (end - start) as isize);
        }
        if let Some((start, end)) = range {
            self.sci.call(SCI_SETINDICATORCURRENT, LINK_INDICATOR, 0);
            self.sci.call(SCI_INDICATORFILLRANGE, start, (end - start) as isize);
        }
    }

    /// Apre il file e porta il cursore a (riga, colonna UTF-16), come le danno i server.
    fn navigate(&self, path: &Path, position: (usize, usize)) {
        self.open(path);
        if self.active_path().as_deref() != Some(path) {
            return;
        }
        let offset = plugins::offset_of(&self.sci.text(), position);
        self.sci.call(SCI_GOTOPOS, offset, 0);
        self.center_line(position.0);
        self.focus_editor();
    }

    /// Ctrl+P: un file del progetto per nome.
    fn quick_open(&self) {
        let Some(root) = self.explorer.root() else { return };
        let files = steroitor_core::fs::list_files(root.to_string_lossy().into_owned());
        if let Some(path) = quick_open::pick(self.hwnd, &self.palette, self.font.get(), &root, files) {
            self.open(&path);
        }
    }

    /// Sposta la tab trascinata sulla posizione sotto il mouse; la tab trascinata resta quella attiva.
    fn drag_tab(&self, x: i32) {
        let Some(from) = self.tab_drag.get() else { return };
        let Some(to) = self.tabs.borrow().iter().position(|(tab, _)| x >= tab.left && x < tab.right) else { return };
        if to == from {
            return;
        }
        {
            let mut docs = self.docs.borrow_mut();
            let doc = docs.remove(from);
            docs.insert(to, doc);
        }
        self.active.set(to);
        self.tab_drag.set(Some(to));
        self.invalidate();
    }

    fn on_explorer_action(&self, action: Action) {
        match action {
            Action::Open(path) => self.open(&path),
            Action::Create { dir, folder } => {
                let title = if folder { "Nuova cartella" } else { "Nuovo file" };
                let Some(name) = prompt(self.hwnd, &self.palette, self.font.get(), title, "Nome:", "") else { return };
                let created = if folder { steroitor_core::fs::create_dir(dir.to_string_lossy().into_owned(), name) } else { steroitor_core::fs::create_file(dir.to_string_lossy().into_owned(), name) };
                match created {
                    Ok(path) => {
                        let path = PathBuf::from(path);
                        self.explorer.refresh_dir(&dir);
                        self.explorer.reveal(&path);
                        if !folder {
                            self.open(&path);
                        }
                    }
                    Err(error) => {
                        message_box(self.hwnd, &error, MB_ICONERROR);
                    }
                }
            }
            Action::Rename(from) => {
                let name = folder_name(Some(&from));
                // Selezionato il nome fino all'estensione, come nella 1.x (tutto, per le cartelle).
                let selected = if from.is_dir() { name.encode_utf16().count() } else { name.rfind('.').filter(|&dot| dot > 0).map_or(name.encode_utf16().count(), |dot| name[..dot].encode_utf16().count()) };
                let Some(new) = prompt_selected(self.hwnd, &self.palette, self.font.get(), "Rinomina", "Nuovo nome:", &name, selected) else { return };
                if new == name {
                    return;
                }
                match steroitor_core::fs::rename_path(from.to_string_lossy().into_owned(), new) {
                    Ok(to) => {
                        let to = PathBuf::from(to);
                        if let Some(parent) = from.parent() {
                            self.explorer.refresh_dir(parent);
                        }
                        self.explorer.reveal(&to);
                        self.on_explorer_action(Action::Renamed { from, to });
                    }
                    Err(error) => {
                        message_box(self.hwnd, &error, MB_ICONERROR);
                    }
                }
            }
            Action::Blame(path) => {
                self.open(&path);
                if let Some(root) = repo_of(&self.repos.borrow(), &path).map(|repo| repo.root.clone()) {
                    self.worker.blame(&root, &path);
                }
            }
            Action::History(path) => self.show_file_history(&path, None),
            Action::Renamed { from, to } => {
                let renamed: Vec<(usize, PathBuf)> = self
                    .docs
                    .borrow()
                    .iter()
                    .enumerate()
                    .filter_map(|(index, doc)| doc.path.as_ref()?.strip_prefix(&from).ok().map(|rest| (index, if rest.as_os_str().is_empty() { to.clone() } else { to.join(rest) })))
                    .collect();
                for (index, path) in renamed {
                    let language = lang::detect(&path);
                    {
                        let mut docs = self.docs.borrow_mut();
                        docs[index].path = Some(path);
                        docs[index].language = language;
                    }
                    if index == self.active.get() {
                        self.set_language(language);
                        self.apply_styles(language);
                    }
                }
                self.refresh();
            }
            Action::Deleted(path) => {
                // Le tab dei file eliminati si chiudono, tranne quelle con modifiche: si possono ancora salvare.
                loop {
                    let deleted = self.docs.borrow().iter().position(|doc| !doc.dirty && doc.path.as_deref().is_some_and(|file| file.starts_with(&path)));
                    let Some(index) = deleted else { break };
                    self.remove(index);
                }
            }
        }
    }

    fn toggle_eol(&self) {
        let eol = if self.docs.borrow()[self.active.get()].eol == SC_EOL_CRLF { SC_EOL_LF } else { SC_EOL_CRLF };
        self.docs.borrow_mut()[self.active.get()].eol = eol;
        self.sci.call(SCI_SETEOLMODE, eol, 0);
        self.sci.call(SCI_CONVERTEOLS, eol, 0);
        self.refresh();
    }

    fn toggle_explorer(&self) {
        self.explorer_visible.set(!self.explorer_visible.get());
        self.layout();
        if self.explorer_visible.get() {
            // SAFETY: controllo valido.
            unsafe { SetFocus(self.explorer.hwnd()) };
        } else {
            self.focus_editor();
        }
    }

    fn toggle_wrap(&self) {
        self.wrap.set(!self.wrap.get());
        self.sci.call(SCI_SETWRAPMODE, if self.wrap.get() { SC_WRAP_WORD } else { 0 }, 0);
        self.minimap.sci.call(SCI_SETWRAPMODE, if self.wrap.get() { SC_WRAP_WORD } else { 0 }, 0);
    }

    fn toggle_minimap(&self) {
        self.minimap_on.set(!self.minimap_on.get());
        self.layout();
        self.minimap.sync(&self.sci);
    }

    /// Larghezza a destra dell'editor: striscia delle modifiche e minimap.
    fn right_strip(&self) -> i32 {
        self.scale(RULER) + if self.minimap_on.get() { self.scale(minimap::WIDTH) } else { 0 }
    }

    fn ruler_rect(&self) -> RECT {
        let client = self.client_rect();
        let top = self.tabs_bottom() + self.scale(self.find.height());
        let right = client.right - if self.minimap_on.get() { self.scale(minimap::WIDTH) } else { 0 };
        RECT { left: right - self.scale(RULER), top, right, bottom: self.panel_rect().top }
    }

    /// Porta la riga del documento al centro dell'editor, senza spostare il cursore.
    fn center_line(&self, line: usize) {
        let visible = self.sci.call(SCI_VISIBLEFROMDOCLINE, line, 0);
        let half = self.sci.call(SCI_LINESONSCREEN, 0, 0) / 2;
        self.sci.call(SCI_SETFIRSTVISIBLELINE, (visible - half).max(0) as usize, 0);
    }

    unsafe fn paint_ruler(&self, dc: HDC) {
        let rect = self.ruler_rect();
        fill(dc, &rect, self.palette.editor);
        fill(dc, &RECT { right: rect.left + 1, ..rect }, self.palette.border);
        let total = self.sci.call(SCI_GETLINECOUNT, 0, 0).max(1) as i32;
        let height = rect.bottom - rect.top;
        let mark = self.scale(3).max(2);
        for &(line, color) in self.ruler.borrow().iter() {
            let top = rect.top + (line as i32 * height / total).min(height - mark);
            fill(dc, &RECT { left: rect.left + self.scale(3), top, right: rect.right - self.scale(2), bottom: top + mark }, color);
        }
    }

    fn open_find(&self, replacing: bool) {
        let selection = {
            let length = self.sci.call(SCI_GETSELECTIONEND, 0, 0) - self.sci.call(SCI_GETSELECTIONSTART, 0, 0);
            let mut buffer = vec![0u8; length.max(0) as usize + 1];
            self.sci.call(SCI_GETSELTEXT, 0, buffer.as_mut_ptr() as isize);
            buffer.truncate(length.max(0) as usize);
            String::from_utf8_lossy(&buffer).into_owned()
        };
        self.find.show(replacing, Some(selection));
        self.find.highlight(&self.sci);
        self.layout();
    }

    fn close_find(&self) {
        self.find.hide(&self.sci);
        self.layout();
        self.focus_editor();
    }

    fn on_find_button(&self, button: find::Button) {
        match button {
            find::Button::Previous => self.find.search(&self.sci, false, false),
            find::Button::Next => self.find.search(&self.sci, true, false),
            find::Button::MatchCase => self.find.toggle_match_case(&self.sci),
            find::Button::ReplaceOne => self.find.replace_one(&self.sci),
            find::Button::ReplaceAll => self.find.replace_all(&self.sci),
            find::Button::Close => return self.close_find(),
        }
        self.invalidate();
    }

    /// Scorciatoie dell'app, prima che il tasto arrivi al controllo con il focus. true se il tasto è stato usato.
    pub fn shortcut(&self, msg: &MSG) -> bool {
        // SAFETY: lettura dello stato della tastiera e del focus del thread.
        let (ctrl, shift, focus) = unsafe { (GetKeyState(VK_CONTROL as i32) < 0, GetKeyState(VK_SHIFT as i32) < 0, GetFocus()) };
        if self.compare.owns(focus) {
            return self.compare.key(msg);
        }
        let key = msg.wParam as u16;
        if let Some(handled) = self.terminal_key(focus, msg, ctrl, shift) {
            return handled;
        }
        if msg.message == WM_SYSKEYDOWN {
            match key {
                0x31 => self.toggle_explorer(),
                0x5A => self.toggle_wrap(),
                0xC0 => self.vcs_menu(),
                0x39 => self.toggle_panel(Tab::Git),
                _ => return false,
            }
            return true;
        }
        if msg.message != WM_KEYDOWN {
            return false;
        }
        // SAFETY: lettura dello stato della tastiera del thread.
        let alt = unsafe { GetKeyState(VK_MENU as i32) < 0 };
        if ctrl && alt && key == 0x53 {
            self.open_settings();
            return true;
        }
        if ctrl && alt && key == 0x4B {
            self.commit(true);
            return true;
        }
        if focus == self.panel.message && ctrl && key == VK_RETURN {
            self.commit(false);
            return true;
        }
        if ctrl && alt && key == 0x5A && focus == self.panel.files.hwnd {
            if let Some(index) = self.panel.files.selected() {
                self.rollback_file(index);
            }
            return true;
        }
        if ctrl && !shift && key == 0x44 && (focus == self.panel.log.hwnd || focus == self.panel.files.hwnd) {
            self.show_diff(focus);
            return true;
        }
        if ctrl && !shift && key == 0x54 && self.panel.owns(focus) {
            self.pull();
            return true;
        }
        if ctrl && !shift && key == 0x4B {
            self.show_panel(Tab::Commit);
            return true;
        }
        if self.find.owns(focus) && !ctrl {
            match key {
                VK_RETURN if focus == self.find.replace => self.find.replace_one(&self.sci),
                VK_RETURN => self.find.search(&self.sci, !shift, false),
                VK_ESCAPE => self.close_find(),
                VK_TAB => {
                    let other = if focus == self.find.find { self.find.replace } else { self.find.find };
                    // SAFETY: controllo valido.
                    unsafe { SetFocus(other) };
                }
                _ => return false,
            }
            self.invalidate();
            return true;
        }
        if focus == self.explorer.hwnd() && !ctrl {
            match key {
                VK_F2 => {
                    if let Some(action) = self.explorer.rename_selected() {
                        self.on_explorer_action(action);
                    }
                }
                VK_DELETE => {
                    if let Some(action) = self.explorer.delete_selected(self.hwnd) {
                        self.on_explorer_action(action);
                    }
                }
                _ => return false,
            }
            return true;
        }
        if key == VK_TAB && !ctrl && focus == self.sci.hwnd && self.sci.call(SCI_AUTOCACTIVE, 0, 0) == 0 {
            let path = self.active_path();
            if plugins::tab(&self.sci, &self.settings.borrow(), path.as_deref(), shift) {
                return true;
            }
        }
        if key == VK_F3 && !ctrl {
            self.find.search(&self.sci, !shift, false);
            self.invalidate();
            return true;
        }
        if !ctrl {
            return false;
        }
        if key == VK_SPACE && !shift && focus == self.sci.hwnd {
            self.with_plugins(|plugins, sci, settings, path| plugins.complete(sci, settings, path, true));
            return true;
        }
        match (key, shift) {
            (0x4E, false) => self.new_document(),
            (0x4F, false) => open_files(self.hwnd).iter().for_each(|path| self.open(path)),
            (0x53, false) => drop(self.save(false)),
            (0x53, true) => drop(self.save(true)),
            (0x57, false) | (VK_F4, false) => self.close(self.active.get()),
            (VK_TAB, false) => self.cycle(1),
            (VK_TAB, true) => self.cycle(-1),
            (0x46, false) => self.open_find(false),
            (0x50, false) => self.quick_open(),
            (0x42, false) if focus == self.sci.hwnd => self.go_to_declaration(),
            (0x48, false) => self.open_find(true),
            (0x4B, true) => self.push(),
            (0x54, false) => self.new_terminal(),
            _ => return false,
        }
        true
    }

    /// Col focus in un terminale i tasti vanno alla shell, tranne le scorciatoie dell'app che lì servono:
    /// Alt+1/Z/`/9, Alt+F4, Ctrl+K (commit, con Shift push, con Alt commit e push), Ctrl+T, Ctrl+Tab. None le lascia all'app.
    fn terminal_key(&self, focus: HWND, msg: &MSG, ctrl: bool, shift: bool) -> Option<bool> {
        let index = self.panel.terminal_at(focus)?;
        let terminals = self.panel.terminals.borrow();
        let terminal = &terminals[index];
        let key = msg.wParam as u16;
        match msg.message {
            WM_CHAR => terminal.char(key, false),
            WM_SYSCHAR => terminal.char(key, true),
            WM_SYSKEYDOWN if matches!(key, 0x31 | 0x5A | 0xC0 | 0x39 | VK_F4) => return None,
            WM_SYSKEYDOWN => return Some(terminal.key_down(self.hwnd, key, ctrl, shift, true)),
            WM_KEYDOWN if ctrl && matches!(key, 0x4B | 0x54 | VK_TAB) => return None,
            WM_KEYDOWN => {
                // SAFETY: lettura dello stato della tastiera del thread.
                let alt = unsafe { GetKeyState(VK_MENU as i32) < 0 };
                return Some(terminal.key_down(self.hwnd, key, ctrl, shift, alt));
            }
            _ => return None,
        }
        Some(true)
    }

    fn on_notify(&self, notification: &Notification) {
        match notification.code {
            SCN_SAVEPOINTREACHED | SCN_SAVEPOINTLEFT => {
                if let Some(doc) = self.docs.borrow_mut().get_mut(self.active.get()) {
                    doc.dirty = notification.code == SCN_SAVEPOINTLEFT;
                }
                self.refresh();
            }
            SCN_MODIFIED => {
                // SAFETY: timer della finestra principale; se esiste già viene solo riavviato.
                unsafe { SetTimer(self.hwnd, MARKER_TIMER, MARKER_DELAY_MS, None) };
                // Il salvataggio della sessione non si riavvia a ogni tasto, o scrivendo di continuo non partirebbe mai.
                if !self.session_pending.replace(true) {
                    // SAFETY: timer della finestra principale.
                    unsafe { SetTimer(self.hwnd, SESSION_TIMER, SESSION_DELAY_MS, None) };
                }
                self.with_plugins(|plugins, _, settings, path| plugins.on_modified(settings, path));
            }
            SCN_CHARADDED => {
                self.indent_new_line(notification.ch);
                self.with_plugins(|plugins, sci, settings, path| plugins.on_char(sci, settings, path, notification.ch));
            }
            SCN_AUTOCSELECTIONCHANGE => self.with_plugins(|plugins, _, settings, path| plugins.on_selection(settings, path, &notification.text())),
            SCN_AUTOCCANCELLED | SCN_AUTOCCOMPLETED => self.plugins.on_list_closed(&self.sci),
            SCN_DWELLSTART => self.with_plugins(|plugins, sci, settings, path| plugins.on_dwell(sci, settings, path, notification.position)),
            SCN_DWELLEND => self.plugins.on_dwell_end(&self.sci),
            SCN_MARGINRIGHTCLICK => {
                let mut point = POINT { x: 0, y: 0 };
                // SAFETY: posizione del cursore per il menu.
                unsafe { GetCursorPos(&mut point) };
                let line = self.sci.call(SCI_LINEFROMPOSITION, notification.position.max(0) as usize, 0);
                self.sci.call(SCI_GOTOLINE, line.max(0) as usize, 0);
                self.editor_menu(point, true);
            }
            SCN_MARGINCLICK => {
                let line = self.sci.call(SCI_LINEFROMPOSITION, notification.position.max(0) as usize, 0).max(0) as usize;
                match notification.margin as usize {
                    GIT_MARGIN => self.gutter_menu(line),
                    BLAME_MARGIN => self.open_blame_commit(line),
                    _ => {}
                }
            }
            SCN_UPDATEUI => {
                self.match_braces();
                if self.minimap_on.get() {
                    self.minimap.sync(&self.sci);
                }
                // SAFETY: finestra valida.
                unsafe { InvalidateRect(self.hwnd, &self.status_rect(), 0) };
            }
            _ => {}
        }
    }

    fn match_braces(&self) {
        let caret = self.sci.call(SCI_GETCURRENTPOS, 0, 0);
        let is_brace = |pos: isize| pos >= 0 && b"()[]{}".contains(&(self.sci.call(SCI_GETCHARAT, pos as usize, 0) as u8));
        let brace = if is_brace(caret - 1) { caret - 1 } else if is_brace(caret) { caret } else { -1 };
        if brace < 0 {
            self.sci.call(SCI_BRACEHIGHLIGHT, usize::MAX, -1);
            return;
        }
        let other = self.sci.call(SCI_BRACEMATCH, brace as usize, 0);
        if other < 0 {
            self.sci.call(SCI_BRACEBADLIGHT, brace as usize, 0);
        } else {
            self.sci.call(SCI_BRACEHIGHLIGHT, brace as usize, other);
        }
    }

    fn top_button_at(&self, x: i32, y: i32) -> Option<TopButton> {
        self.top_buttons.borrow().iter().find(|(rect, _)| contains(rect, x, y)).map(|(_, button)| *button)
    }

    fn on_top_button(&self, button: TopButton) {
        match button {
            TopButton::New => self.new_document(),
            TopButton::Open => open_files(self.hwnd).iter().for_each(|path| self.open(path)),
            TopButton::OpenFolder => self.open_folder(),
            TopButton::Clone => self.clone_repository(),
            TopButton::NewProject => self.new_project(),
            TopButton::Run => self.run_menu(),
            TopButton::Settings => self.open_settings(),
            TopButton::Explorer => self.toggle_explorer(),
            TopButton::Panel => {
                if self.panel.visible.get() {
                    self.panel.visible.set(false);
                    self.layout();
                    self.focus_editor();
                } else {
                    self.show_panel(self.panel.tab.get());
                }
            }
        }
        self.invalidate();
    }

    /// Intestazione dell'explorer: nome della cartella in maiuscolo e i pulsanti +, ⟳, ⊟, …; senza cartella il messaggio e due pulsanti.
    unsafe fn paint_header(&self, dc: HDC) {
        let palette = &self.palette;
        let rect = self.header_rect();
        let root = self.explorer.root();
        let pointer = self.pointer.get();
        let mut buttons = Vec::new();
        let mut entries = Vec::new();
        if root.is_some() {
            entries.extend([("+", HeaderButton::NewFile), ("⟳", HeaderButton::Refresh), ("⊟", HeaderButton::Collapse)]);
        }
        entries.push(("…", HeaderButton::OpenFolder));
        let mut right = rect.right - self.scale(4);
        for (label, button) in entries.iter().rev() {
            let area = RECT { left: right - text_width(dc, label) - self.scale(12), top: rect.top + self.scale(4), right, bottom: rect.bottom - self.scale(4) };
            if pointer.is_some_and(|(x, y)| contains(&area, x, y)) {
                fill(dc, &area, palette.hover);
            }
            text(dc, label, &area, palette.muted, DT_CENTER);
            buttons.push((area, *button));
            right = area.left;
        }
        let title = root.as_deref().map_or_else(|| "EXPLORER".to_string(), |root| folder_name(Some(root)).to_uppercase());
        let previous = SelectObject(dc, self.header_font.get());
        // letter-spacing: 0.05em della 1.x.
        SetTextCharacterExtra(dc, (self.scale(HEADER_FONT_PX) * 5 + 50) / 100);
        text(dc, &title, &RECT { left: rect.left + self.scale(12), right: right - self.scale(4), ..rect }, palette.muted, DT_LEFT | DT_END_ELLIPSIS);
        SetTextCharacterExtra(dc, 0);
        SelectObject(dc, previous);
        if root.is_none() {
            let body = RECT { top: rect.bottom, bottom: self.panel_rect().top, ..rect };
            text(dc, "Nessuna cartella aperta.", &RECT { left: body.left + self.scale(12), top: body.top + self.scale(4), right: body.right - self.scale(12), bottom: body.top + self.scale(28) }, palette.muted, DT_LEFT);
            let mut top = body.top + self.scale(34);
            for (label, button) in [("Apri cartella", HeaderButton::OpenFolder), ("Clona repository…", HeaderButton::Clone)] {
                let area = RECT { left: body.left + self.scale(12), top, right: body.left + self.scale(12) + text_width(dc, label) + self.scale(24), bottom: top + self.scale(26) };
                if pointer.is_some_and(|(x, y)| contains(&area, x, y)) {
                    fill(dc, &area, palette.hover);
                }
                frame(dc, &area, palette.border);
                text(dc, label, &area, palette.fg, DT_CENTER);
                buttons.push((area, button));
                top = area.bottom + self.scale(6);
            }
        }
        *self.header_buttons.borrow_mut() = buttons;
    }

    fn header_button_at(&self, x: i32, y: i32) -> Option<HeaderButton> {
        if !self.explorer_visible.get() {
            return None;
        }
        self.header_buttons.borrow().iter().find(|(rect, _)| contains(rect, x, y)).map(|(_, button)| *button)
    }

    fn on_header_button(&self, button: HeaderButton) {
        match button {
            HeaderButton::NewFile => {
                if let Some(dir) = self.explorer.create_target() {
                    self.on_explorer_action(Action::Create { dir, folder: false });
                }
            }
            HeaderButton::Refresh => self.explorer.refresh_all(),
            HeaderButton::Collapse => self.explorer.collapse_all(),
            HeaderButton::OpenFolder => self.open_folder(),
            HeaderButton::Clone => self.clone_repository(),
        }
    }

    unsafe fn paint_tabs(&self, dc: HDC, client: &RECT) {
        let palette = &self.palette;
        let top = self.main_top();
        let bottom = self.tabs_bottom();
        let start = self.editor_left();
        Self::strip(dc, RECT { left: start, top, bottom, ..*client }, palette);
        let docs = self.docs.borrow();
        let mut rects = Vec::with_capacity(docs.len());
        let close = self.scale(CLOSE_SIZE);
        let pointer = self.pointer.get();
        let mut left = start;
        for (index, doc) in docs.iter().enumerate().filter(|(_, doc)| !doc.placeholder) {
            let name = doc.name();
            // Padding 0 6px 0 12px, 6px tra nome e ×, come nella 1.x.
            let width = (self.scale(12) + text_width(dc, &name) + self.scale(6) + close + self.scale(6)).min(self.scale(TAB_MAX_WIDTH));
            let tab = RECT { left, top, right: left + width, bottom };
            let active = index == self.active.get();
            let hovered = pointer.is_some_and(|(x, y)| contains(&tab, x, y));
            if active {
                fill(dc, &tab, palette.editor);
                fill(dc, &RECT { top: bottom - self.scale(2), ..tab }, palette.accent);
            }
            fill(dc, &RECT { left: tab.right - 1, top, right: tab.right, bottom: bottom - 1 }, palette.border);
            let close_rect = RECT { left: tab.right - self.scale(6) - close, top: (top + bottom - close) / 2, right: tab.right - self.scale(6), bottom: (top + bottom + close) / 2 };
            let label = RECT { left: tab.left + self.scale(12), right: close_rect.left - self.scale(6), ..tab };
            let color = self.tab_color(doc).unwrap_or(if active { palette.fg } else { palette.muted });
            text(dc, &name, &label, color, DT_LEFT | DT_END_ELLIPSIS);
            let over_close = pointer.is_some_and(|(x, y)| contains(&close_rect, x, y));
            if over_close {
                round_rect(dc, &close_rect, Some(palette.hover), None, self.scale(4));
            }
            // La × e il ● hanno il colore del nome, come nella 1.x.
            let color = if active { palette.fg } else { palette.muted };
            if doc.dirty && !over_close {
                text(dc, "●", &close_rect, color, DT_CENTER);
            } else if hovered || active || doc.dirty {
                text(dc, "×", &close_rect, color, DT_CENTER);
            }
            rects.push((tab, close_rect));
            left += width;
        }
        *self.tabs.borrow_mut() = rects;
    }

    /// "Nessun file aperto" con Nuovo file e Apri file, come nella 1.x; i pulsanti vanno con quelli della barra.
    unsafe fn paint_empty_state(&self, dc: HDC) {
        let palette = &self.palette;
        let area = RECT { left: self.editor_left(), top: self.tabs_bottom(), right: self.client_rect().right, bottom: self.panel_rect().top.min(self.status_rect().top) };
        fill(dc, &area, palette.editor);
        // Come nella 1.x: titolo da 15 px e due pulsanti senza bordo larghi 200 px, scorciatoia in monospazio a destra.
        let fonts = self.fonts.get();
        let (width, height, gap) = (self.scale(200), self.scale(21), self.scale(8));
        let title = self.scale(20);
        let total = title + self.scale(4) + 2 * (gap + height);
        let left = (area.left + area.right - width) / 2;
        let mut top = (area.top + area.bottom - total) / 2;
        let previous = SelectObject(dc, fonts.title);
        text(dc, "Nessun file aperto", &RECT { left: area.left, top, right: area.right, bottom: top + title }, palette.muted, DT_CENTER);
        top += title + self.scale(4) + gap;
        let pointer = self.pointer.get();
        for (label, key, button) in [("Nuovo file", "Ctrl+N", TopButton::New), ("Apri file", "Ctrl+O", TopButton::Open)] {
            let rect = RECT { left, top, right: left + width, bottom: top + height };
            if pointer.is_some_and(|(x, y)| contains(&rect, x, y)) {
                round_rect(dc, &rect, Some(palette.hover), None, self.scale(4));
            }
            SelectObject(dc, self.font.get());
            text(dc, label, &RECT { left: rect.left + self.scale(8), ..rect }, palette.muted, DT_LEFT);
            SelectObject(dc, fonts.kbd);
            text(dc, key, &RECT { right: rect.right - self.scale(8), ..rect }, palette.muted, DT_RIGHT);
            self.top_buttons.borrow_mut().push((rect, button));
            top += height + gap;
        }
        SelectObject(dc, previous);
    }

    unsafe fn strip(dc: HDC, rect: RECT, palette: &Palette) {
        fill(dc, &rect, palette.panel);
        fill(dc, &RECT { top: rect.bottom - 1, ..rect }, palette.border);
    }

    unsafe fn paint_status(&self, dc: HDC) {
        let palette = &self.palette;
        let rect = self.status_rect();
        SelectObject(dc, self.fonts.get().text);
        fill(dc, &rect, palette.panel);
        fill(dc, &RECT { bottom: rect.top + 1, ..rect }, palette.border);
        let padding = self.scale(8);
        // A sinistra, come nella 1.x: un branch per repository (col nome se sono più d'uno), poi l'operazione in corso.
        let mut vcs = Vec::new();
        let mut left = rect.left + self.scale(8);
        {
            let repos = self.repos.borrow();
            let selected = self.panel.root.borrow().clone().or_else(|| self.active_repo_root());
            let several = repos.len() > 1;
            for repo in repos.iter() {
                let Some(status) = repo.status.as_ref() else { continue };
                let branch = &status.branch;
                let name = branch.head.clone().unwrap_or_else(|| format!("HEAD staccato ({})", branch.oid.as_deref().and_then(|oid| oid.get(..7)).unwrap_or("?")));
                let ahead = if branch.ahead > 0 { format!(" ↑{}", branch.ahead) } else { String::new() };
                let behind = if branch.behind > 0 { format!(" ↓{}", branch.behind) } else { String::new() };
                let label = format!("⎇ {name}{ahead}{behind}");
                let prefix = if several { format!("{} ", folder_name(Some(&repo.root))) } else { String::new() };
                let width = text_width(dc, &prefix) + text_width(dc, &label);
                let area = RECT { left, right: left + width + padding * 2, ..rect };
                text(dc, &prefix, &RECT { left: area.left + padding, ..area }, palette.muted, DT_LEFT);
                text(dc, &label, &RECT { left: area.left + padding + text_width(dc, &prefix), ..area }, palette.fg, DT_LEFT);
                if several && selected.as_deref() == Some(repo.root.as_path()) {
                    fill(dc, &RECT { top: area.bottom - self.scale(2), ..area }, palette.accent);
                }
                vcs.push((area, repo.root.clone()));
                left = area.right + self.scale(4);
            }
            let operation = selected.as_deref().and_then(|root| repos.iter().find(|repo| repo.root == root)).and_then(|repo| repo.status.as_ref()).and_then(|status| {
                let conflicts = status.files.iter().filter(|file| file.status == FileStatus::Conflict).count();
                status.operation.as_ref().map(|operation| format!("{}{}", operation_name(operation).to_uppercase(), if conflicts > 0 { format!(" · {conflicts} conflitti") } else { String::new() }))
            });
            if let Some(operation) = operation {
                text(dc, &operation, &RECT { left: left + padding, ..rect }, palette.danger, DT_LEFT);
            }
        }
        *self.vcs_rects.borrow_mut() = vcs;
        // A destra: posizione, fine riga, encoding, linguaggio (con una tab aperta), Minimap, A capo.
        let docs = self.docs.borrow();
        let mut segments: Vec<(String, u32, u8)> = Vec::new();
        if let Some(doc) = docs.get(self.active.get()).filter(|doc| !doc.placeholder) {
            let caret = self.sci.call(SCI_GETCURRENTPOS, 0, 0);
            let line = self.sci.call(SCI_LINEFROMPOSITION, caret as usize, 0) + 1;
            let column = self.sci.call(SCI_GETCOLUMN, caret as usize, 0) + 1;
            let selected = (self.sci.call(SCI_GETSELECTIONEND, 0, 0) - self.sci.call(SCI_GETSELECTIONSTART, 0, 0)).max(0);
            let position = if selected > 0 { format!("Ln {line}, Col {column} ({selected} selezionati)") } else { format!("Ln {line}, Col {column}") };
            segments.push((position, palette.muted, 0));
            segments.push((eol_label(doc.eol).to_string(), palette.muted, 1));
            segments.push((format!("{}{}", doc.encoding, if doc.bom { " BOM" } else { "" }), palette.muted, 0));
            segments.push((doc.language.name.to_string(), palette.muted, 0));
        }
        segments.push(("Minimap".into(), if self.minimap_on.get() { palette.accent } else { palette.muted }, 2));
        segments.push(("A capo".into(), if self.wrap.get() { palette.accent } else { palette.muted }, 3));
        let mut right = rect.right - self.scale(8);
        for (label, color, kind) in segments.iter().rev() {
            let width = text_width(dc, label) + padding * 2;
            let area = RECT { left: right - width, right, ..rect };
            text(dc, label, &area, *color, DT_CENTER);
            match kind {
                1 => self.eol_rect.set(area),
                2 => self.minimap_rect.set(area),
                3 => self.wrap_rect.set(area),
                _ => {}
            }
            right = area.left - self.scale(4);
        }
        if docs.get(self.active.get()).is_none_or(|doc| doc.placeholder) {
            self.eol_rect.set(RECT { left: 0, top: 0, right: 0, bottom: 0 });
        }
    }

    /// Menu dell'editor come nella 1.x; sul margine solo le voci Git.
    fn editor_menu(&self, screen: POINT, margin: bool) {
        let mut point = screen;
        // SAFETY: conversione nelle coordinate dell'editor.
        unsafe { ScreenToClient(self.sci.hwnd, &mut point) };
        let position = if screen.x == -1 && screen.y == -1 { self.sci.call(SCI_GETCURRENTPOS, 0, 0) } else { self.sci.call(SCI_POSITIONFROMPOINT, point.x as usize, point.y as isize) };
        let (start, end) = (self.sci.call(SCI_GETSELECTIONSTART, 0, 0), self.sci.call(SCI_GETSELECTIONEND, 0, 0));
        if !margin && (position < start || position > end) {
            self.sci.call(SCI_GOTOPOS, position.max(0) as usize, 0);
        }
        let has_selection = self.sci.call(SCI_GETSELECTIONEND, 0, 0) > self.sci.call(SCI_GETSELECTIONSTART, 0, 0);
        let caret = self.sci.call(SCI_GETCURRENTPOS, 0, 0) as usize;
        let (word_start, word_end) = (self.sci.call(SCI_WORDSTARTPOSITION, caret, 1) as usize, self.sci.call(SCI_WORDENDPOSITION, caret, 1) as usize);
        let word = self.sci.text().get(word_start..word_end).unwrap_or("").to_string();
        let file = self.active_path().filter(|path| repo_of(&self.repos.borrow(), path).is_some());
        let blame_on = self.docs.borrow().get(self.active.get()).is_some_and(|doc| !doc.blame.is_empty());
        let selection = self.selected_lines();
        let declaration = format!("Vai alla dichiarazione di {word}\tCtrl+B");
        let history_selection = selection.map(|(first, last)| format!("Mostra history della selezione (righe {first}–{last})"));
        let disabled = |enabled: bool, id: usize| if enabled { id } else { usize::MAX };
        let mut entries: Vec<(usize, &str)> = Vec::new();
        if !margin {
            entries.push(if word.is_empty() { (usize::MAX, "Vai alla dichiarazione") } else { (EDIT_DECLARATION, declaration.as_str()) });
            entries.extend([
                (0, ""),
                (disabled(has_selection, EDIT_CUT), "Taglia\tCtrl+X"),
                (disabled(has_selection, EDIT_COPY), "Copia\tCtrl+C"),
                (EDIT_PASTE, "Incolla\tCtrl+V"),
                (EDIT_SELECT_ALL, "Seleziona tutto\tCtrl+A"),
            ]);
        }
        if file.is_some() {
            if !margin {
                entries.push((0, ""));
            }
            entries.push((EDIT_BLAME, if blame_on { "Chiudi annotazioni" } else { "Annotate con Git Blame" }));
            entries.push((EDIT_HISTORY, "Mostra history del file"));
            entries.push(match &history_selection {
                Some(label) => (EDIT_HISTORY_SELECTION, label.as_str()),
                None => (usize::MAX, "Mostra history della selezione"),
            });
        }
        if entries.is_empty() {
            return;
        }
        match popup_menu(self.hwnd, &entries) {
            EDIT_DECLARATION => self.go_to_declaration(),
            EDIT_CUT => drop(self.sci.call(SCI_CUT, 0, 0)),
            EDIT_COPY => drop(self.sci.call(SCI_COPY, 0, 0)),
            EDIT_PASTE => drop(self.sci.call(SCI_PASTE, 0, 0)),
            EDIT_SELECT_ALL => drop(self.sci.call(SCI_SELECTALL, 0, 0)),
            EDIT_BLAME => {
                let Some(path) = file else { return };
                if blame_on {
                    self.set_blame(&path, Vec::new());
                } else if let Some(root) = repo_of(&self.repos.borrow(), &path).map(|repo| repo.root.clone()) {
                    self.worker.blame(&root, &path);
                }
            }
            EDIT_HISTORY => {
                if let Some(path) = file {
                    self.show_file_history(&path, None);
                }
            }
            EDIT_HISTORY_SELECTION => {
                if let Some(path) = file {
                    self.show_file_history(&path, selection);
                }
            }
            _ => {}
        }
    }

    /// Mostra il pannello sulla tab indicata, per il repository del file attivo.
    fn show_panel(&self, tab: Tab) {
        self.panel.visible.set(true);
        self.panel.tab.set(tab);
        let chosen = self.panel.root.borrow().clone().filter(|root| self.repos.borrow().iter().any(|repo| &repo.root == root));
        *self.panel.root.borrow_mut() = chosen.or_else(|| self.active_repo_root());
        self.sync_panel();
        self.layout();
        let focus = match tab {
            Tab::Console => self.panel.console_focus(),
            Tab::Git => self.panel.log.hwnd,
            Tab::Commit => self.panel.message,
        };
        // SAFETY: controllo valido.
        unsafe { SetFocus(focus) };
    }

    /// Alt+9 e simili: apre la tab, o chiude il pannello se è già quella mostrata.
    fn toggle_panel(&self, tab: Tab) {
        if self.panel.visible.get() && self.panel.tab.get() == tab {
            self.panel.visible.set(false);
            self.layout();
            self.focus_editor();
        } else {
            self.show_panel(tab);
        }
    }

    fn on_click(&self, x: i32, y: i32) {
        if self.over_panel_splitter(y) {
            self.dragging_panel.set(true);
            // SAFETY: cattura del mouse sulla finestra principale fino al rilascio.
            unsafe { SetCapture(self.hwnd) };
            return;
        }
        if let Some(split) = self.panel_splitter_at(x, y) {
            self.dragging_split.set(Some(split));
            // SAFETY: vedi sopra.
            unsafe { SetCapture(self.hwnd) };
            return;
        }
        if contains(&self.panel_rect(), x, y) {
            if let Some(tab) = self.panel.tab_at(x, y) {
                return self.show_panel(tab);
            }
            if let Some(root) = self.panel.repo_at(x, y) {
                return self.select_repo(root);
            }
            if let Some(target) = self.panel.console_target_at(x, y) {
                return self.on_console_target(target);
            }
            match self.panel.button_at(x, y) {
                Some(panel::Button::Commit) => self.commit(false),
                Some(panel::Button::CommitAndPush) => self.commit(true),
                Some(panel::Button::Amend) => {
                    self.toggle_amend();
                    self.invalidate();
                }
                Some(panel::Button::StageAll) => self.toggle_stage_all(),
                Some(panel::Button::Background) => {
                    self.panel.show_background.set(!self.panel.show_background.get());
                    self.panel.render_log();
                    self.invalidate();
                }
                Some(panel::Button::CopyLog) => copy_to_clipboard(self.hwnd, &self.panel.log_text()),
                Some(panel::Button::ClearLog) => {
                    self.panel.command_log.borrow_mut().clear();
                    self.panel.render_log();
                    self.invalidate();
                }
                Some(panel::Button::OpenInEditor) => {
                    let path = self.panel.changes.borrow().iter().find(|file| Some(file.relative.replace('\\', "/")) == *self.panel.preview_path.borrow()).map(|file| PathBuf::from(&file.path));
                    if let Some(path) = path.filter(|path| path.is_file()) {
                        self.open(&path);
                    }
                }
                Some(panel::Button::Continue) => {
                    if let Some(root) = self.panel.root.borrow().clone() {
                        self.worker.run(&root, |git, root| git.continue_operation(root));
                    }
                }
                Some(panel::Button::Abort) => {
                    let root = self.panel.root.borrow().clone();
                    if let Some(root) = root.filter(|_| message_box(self.hwnd, "Annullare l'operazione in corso? Si torna allo stato di prima.", MB_YESNO | MB_ICONWARNING) == IDYES) {
                        self.worker.run(&root, |git, root| git.abort_operation(root));
                    }
                }
                Some(panel::Button::Init) => self.init_repository(),
                Some(panel::Button::Clone) => self.clone_repository(),
                None => {}
            }
            return;
        }
        if self.splitter_rect().is_some_and(|splitter| contains(&splitter, x, y)) {
            self.dragging.set(true);
            // SAFETY: cattura del mouse sulla finestra principale fino al rilascio.
            unsafe { SetCapture(self.hwnd) };
            return;
        }
        if let Some(index) = self.project_at(x, y) {
            return self.switch_project(index);
        }
        if let Some(button) = self.header_button_at(x, y) {
            return self.on_header_button(button);
        }
        if let Some(button) = self.top_button_at(x, y) {
            return self.on_top_button(button);
        }
        if contains(&self.wrap_rect.get(), x, y) {
            self.toggle_wrap();
            return self.invalidate();
        }
        if self.find.is_open() && contains(&self.find_rect(), x, y) {
            if let Some(button) = self.find.button_at(x, y) {
                self.on_find_button(button);
            }
            return;
        }
        if contains(&self.eol_rect.get(), x, y) {
            return self.toggle_eol();
        }
        if contains(&self.minimap_rect.get(), x, y) {
            return self.toggle_minimap();
        }
        let ruler = self.ruler_rect();
        if contains(&ruler, x, y) {
            let total = self.sci.call(SCI_GETLINECOUNT, 0, 0).max(1);
            let line = (y - ruler.top) as isize * total / (ruler.bottom - ruler.top).max(1) as isize;
            return self.center_line(line.clamp(0, total - 1) as usize);
        }
        let vcs = self.vcs_rects.borrow().iter().find(|(rect, _)| contains(rect, x, y)).map(|(_, root)| root.clone());
        if let Some(root) = vcs {
            return self.vcs_menu_for(root);
        }
        match self.tab_at(x, y) {
            Some((index, true)) => self.close(index),
            Some((index, false)) => {
                self.activate(index);
                self.tab_drag.set(Some(index));
                // SAFETY: cattura del mouse sulla finestra principale fino al rilascio.
                unsafe { SetCapture(self.hwnd) };
            }
            None => {}
        }
    }

    /// Chiede URL e cartella di destinazione; a clone finito la cartella si apre come progetto.
    fn clone_repository(&self) {
        let parent = self.settings.borrow().clone_parent.clone().map(PathBuf::from).or_else(|| std::env::var_os("USERPROFILE").map(PathBuf::from)).unwrap_or_default();
        let Some((url, target)) = clone_dialog::ask(self.hwnd, &self.palette, self.font.get(), parent) else { return };
        if let Some(parent) = target.parent() {
            let mut settings = self.settings.borrow_mut();
            settings.clone_parent = Some(parent.display().to_string());
            settings.save();
        }
        self.worker.clone_repo(url, target);
        self.show_panel(Tab::Console);
        self.panel.view.set(None);
    }

    /// `git init` nella cartella del progetto, poi la si rilegge per trovare il repository.
    fn init_repository(&self) {
        let Some(folder) = self.explorer.root() else { return };
        let path = folder.to_string_lossy().into_owned();
        match self.worker.now(|git| git.init_repo(&path)) {
            Ok(()) => self.set_folder(Some(folder)),
            Err(error) => {
                message_box(self.hwnd, &error, MB_ICONERROR);
            }
        }
    }

    /// Barra dei progetti: un quadrato con l'iniziale per progetto, quello attivo pieno, poi il `+`.
    unsafe fn paint_projects(&self, dc: HDC) {
        let palette = &self.palette;
        let bar = self.bar_rect();
        if bar.right == 0 {
            self.project_rects.borrow_mut().clear();
            return;
        }
        fill(dc, &bar, palette.panel);
        fill(dc, &RECT { left: bar.right - 1, ..bar }, palette.border);
        let size = self.scale(PROJECT_BUTTON);
        let left = (bar.right - size) / 2;
        let current = self.current.get();
        let folders: Vec<Option<PathBuf>> = self
            .projects
            .borrow()
            .iter()
            .enumerate()
            .map(|(index, parked)| if index == current { self.explorer.root() } else { parked.as_ref().and_then(Parked::folder) })
            .collect();
        let mut rects = Vec::with_capacity(folders.len());
        let pointer = self.pointer.get();
        for (index, folder) in folders.iter().enumerate() {
            let top = self.scale(6) + index as i32 * (size + self.scale(4));
            let rect = RECT { left, top, right: left + size, bottom: top + size };
            if index == current || pointer.is_some_and(|(x, y)| contains(&rect, x, y)) {
                fill(dc, &rect, palette.hover);
            }
            if index == current {
                fill(dc, &RECT { left: rect.left, right: rect.left + self.scale(2), ..rect }, palette.accent);
            }
            let icon = self.scale(20);
            DrawIconEx(dc, rect.left + (size - icon) / 2, rect.top + (size - icon) / 2, self.app_icon, icon, icon, 0, std::ptr::null_mut(), DI_NORMAL);
            let initial = folder_initial(folder.as_deref());
            let previous = SelectObject(dc, self.badge_font.get());
            let badge_width = (text_width(dc, &initial) + self.scale(4)).max(self.scale(13));
            let badge = RECT { left: rect.right - badge_width, top: rect.bottom - self.scale(13), right: rect.right, bottom: rect.bottom };
            fill(dc, &badge, palette.accent);
            text(dc, &initial, &badge, 0xFFFFFF, DT_CENTER);
            SelectObject(dc, previous);
            rects.push(rect);
        }
        *self.project_rects.borrow_mut() = rects;
    }

    fn project_at(&self, x: i32, y: i32) -> Option<usize> {
        self.project_rects.borrow().iter().position(|rect| contains(rect, x, y))
    }

    fn on_mouse_move(&self, x: i32, y: i32) {
        if self.dragging_panel.get() {
            let height = self.status_rect().top - y;
            self.panel.height.set(height * 96 / self.dpi().max(1));
            return self.layout_now();
        }
        if let Some(split) = self.dragging_split.get() {
            self.panel.drag(split, self.panel_rect(), x, |value| self.scale(value));
            return self.layout_now();
        }
        if self.tab_drag.get().is_some() {
            return self.drag_tab(x);
        }
        if !self.dragging.get() {
            self.track_pointer(x, y);
            return self.hover_project(x, y);
        }
        let client = self.client_rect();
        let max = (client.right - self.bar_width() - self.scale(EDITOR_MIN)).max(self.scale(EXPLORER_MIN));
        let width = (x - self.bar_width()).clamp(self.scale(EXPLORER_MIN), max);
        self.explorer_width.set(width * 96 / self.dpi().max(1));
        self.layout_now();
    }

    /// Durante il trascinamento di un divisore: la finestra e i controlli si ridisegnano subito, non quando la coda dei
    /// messaggi si svuota, altrimenti restano pezzi della posizione precedente finché non si rilascia.
    fn layout_now(&self) {
        self.layout();
        // SAFETY: finestra valida.
        unsafe { RedrawWindow(self.hwnd, std::ptr::null(), std::ptr::null_mut(), RDW_INVALIDATE | RDW_ALLCHILDREN | RDW_UPDATENOW) };
    }

    /// Effetti al passaggio del mouse: si ridisegnano le barre quando cambia l'elemento sotto il puntatore.
    fn track_pointer(&self, x: i32, y: i32) {
        let target = |point: Option<(i32, i32)>| point.map(|(x, y)| (self.top_button_at(x, y).map(|button| button as usize), self.tab_at(x, y), self.project_at(x, y), self.header_button_at(x, y).map(|button| button as usize)));
        let before = target(self.pointer.replace(Some((x, y))));
        if !self.tracking.replace(true) {
            let mut track = TRACKMOUSEEVENT { cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: self.hwnd, dwHoverTime: 0 };
            // SAFETY: struttura locale valida per la chiamata.
            unsafe { TrackMouseEvent(&mut track) };
        }
        if before != target(Some((x, y))) {
            self.invalidate();
        }
    }

    /// Il tooltip della barra mostra il nome del progetto sotto il mouse.
    fn hover_project(&self, x: i32, y: i32) {
        let hovered = self.project_rects.borrow().iter().position(|rect| contains(rect, x, y));
        if hovered == self.hovered.replace(hovered) {
            return;
        }
        let label = match hovered {
            None => String::new(),
            Some(index) => {
                let folder = if index == self.current.get() { self.explorer.root() } else { self.projects.borrow()[index].as_ref().and_then(Parked::folder) };
                folder.map_or_else(|| folder_name(None), |folder| folder.display().to_string())
            }
        };
        let mut text = wide(&label);
        // SAFETY: struttura e testo locali, validi per la chiamata.
        unsafe {
            let mut tool: TTTOOLINFOW = std::mem::zeroed();
            tool.cbSize = std::mem::size_of::<TTTOOLINFOW>() as u32;
            tool.hwnd = self.hwnd;
            tool.lpszText = text.as_mut_ptr();
            SendMessageW(self.tooltip, TTM_POP, 0, 0);
            SendMessageW(self.tooltip, TTM_UPDATETIPTEXTW, 0, &tool as *const _ as isize);
        }
    }

    fn on_drop(&self, drop: HDROP) {
        // SAFETY: HDROP valido fino a DragFinish; il buffer ha la lunghezza richiesta più il terminatore.
        let paths: Vec<PathBuf> = unsafe {
            let count = DragQueryFileW(drop, u32::MAX, std::ptr::null_mut(), 0);
            let paths = (0..count)
                .map(|index| {
                    let length = DragQueryFileW(drop, index, std::ptr::null_mut(), 0);
                    let mut buffer = vec![0u16; length as usize + 1];
                    DragQueryFileW(drop, index, buffer.as_mut_ptr(), buffer.len() as u32);
                    PathBuf::from(String::from_utf16_lossy(&buffer[..length as usize]))
                })
                .collect();
            DragFinish(drop);
            paths
        };
        for path in paths {
            if path.is_dir() {
                self.open_project(path);
            } else {
                self.open(&path);
            }
        }
    }

    fn set_cursor(&self) -> bool {
        let mut point = POINT { x: 0, y: 0 };
        // SAFETY: posizione del cursore convertita in coordinate client della finestra principale.
        unsafe {
            GetCursorPos(&mut point);
            ScreenToClient(self.hwnd, &mut point);
        }
        let over_splitter = self.splitter_rect().is_some_and(|splitter| contains(&splitter, point.x, point.y));
        let clickable = contains(&self.eol_rect.get(), point.x, point.y) || contains(&self.minimap_rect.get(), point.x, point.y) || contains(&self.wrap_rect.get(), point.x, point.y) || self.vcs_rects.borrow().iter().any(|(rect, _)| contains(rect, point.x, point.y)) || self.project_at(point.x, point.y).is_some() || self.header_button_at(point.x, point.y).is_some() || self.top_button_at(point.x, point.y).is_some();
        let over_panel = self.over_panel_splitter(point.y) || self.dragging_panel.get();
        let over_details = self.panel_splitter_at(point.x, point.y).is_some() || self.dragging_split.get().is_some();
        let cursor = match (over_splitter || over_details || self.dragging.get(), clickable) {
            _ if over_panel => IDC_SIZENS,
            (true, _) => IDC_SIZEWE,
            (false, true) => IDC_HAND,
            _ => return false,
        };
        // SAFETY: cursore di sistema.
        unsafe { SetCursor(LoadCursorW(std::ptr::null_mut(), cursor)) };
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn doc(path: Option<&Path>, dirty: bool) -> Doc {
        Doc {
            pointer: 0,
            path: path.map(Path::to_path_buf),
            untitled: 1,
            encoding: "UTF-8".into(),
            bom: false,
            eol: 0,
            language: lang::detect(Path::new("a.txt")),
            dirty,
            modified: path.and_then(modified_time),
            stale: false,
            anchor: 0,
            caret: 0,
            first_line: 0,
            blame: Vec::new(),
            placeholder: false,
        }
    }

    #[test]
    fn the_session_keeps_the_text_of_dirty_and_untitled_tabs_only() {
        let (saved, edited) = (Path::new(r"C:\p\a.rs"), Path::new(r"C:\p\b.rs"));
        let docs = [doc(Some(saved), false), doc(Some(edited), true), doc(None, true)];

        let session = session_of(Some(PathBuf::from(r"C:\p")), &docs, 1, |_| "testo".into());

        assert_eq!(session.files, vec![saved.to_path_buf(), edited.to_path_buf()]);
        assert_eq!(session.active, 1);
        let unsaved: Vec<Option<PathBuf>> = session.unsaved.iter().map(|tab| tab.path.clone()).collect();
        assert_eq!(unsaved, vec![Some(edited.to_path_buf()), None]);
        assert!(session.unsaved.iter().all(|tab| tab.content == "testo"));
    }

    #[test]
    fn a_file_rewritten_on_disk_is_reloaded_only_without_local_edits() {
        let dir = std::env::temp_dir().join(format!("steroitor-disk-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("a.txt");
        std::fs::write(&file, "uno").unwrap();
        let (mut clean, mut edited) = (doc(Some(&file), false), doc(Some(&file), true));
        let dirs = [dir.to_string_lossy().into_owned()];
        assert!(!clean.changed_on_disk(&dirs), "appena letto");

        clean.modified = Some(SystemTime::UNIX_EPOCH);
        edited.modified = Some(SystemTime::UNIX_EPOCH);

        assert!(clean.changed_on_disk(&dirs));
        assert!(!edited.changed_on_disk(&dirs));
        assert!(!clean.changed_on_disk(&[r"C:\altrove".to_string()]));
        let _ = std::fs::remove_dir_all(dir);
    }
}
