//! Documenti e progetti: tab aperte, apertura e salvataggio, progetti nella barra laterale, sessione.
use super::*;

impl App {
    /// Crea il documento Scintilla, lo rende attivo e lo aggiunge come nuova tab.
    pub(super) fn add_document(&self, path: Option<PathBuf>, text: &str, encoding: String, bom: bool) {
        let replaces_placeholder = self.is_empty_state();
        self.remember_view();
        let pointer = self.sci.call(SCI_CREATEDOCUMENT, 0, 0);
        self.sci.call(SCI_SETDOCPOINTER, 0, pointer);
        let language = path.as_deref().map_or(&lang::PLAIN, lang::detect);
        let eol = eol_of(text);
        let untitled = if path.is_none() { self.next_untitled.replace(self.next_untitled.get() + 1) } else { 0 };
        let modified = path.as_deref().and_then(modified_time);
        // In lista prima di caricare il testo: le notifiche di modifica devono arrivare a questa tab, non alla precedente.
        let index = {
            let mut docs = self.docs.borrow_mut();
            docs.push(Doc { pointer, path, untitled, encoding, bom, eol, language, dirty: false, modified, stale: false, anchor: 0, caret: 0, first_line: 0, blame: Vec::new(), placeholder: false });
            docs.len() - 1
        };
        self.active.set(index);
        self.sci.call(SCI_SETCODEPAGE, SC_CP_UTF8, 0);
        self.sci.call(SCI_SETEOLMODE, eol, 0);
        self.apply_indentation();
        self.set_language(language);
        self.apply_styles(language);
        self.sci.set_text(text.as_bytes());
        self.refresh();
        self.update_markers();
        self.with_plugins(|plugins, sci, settings, path| plugins.on_activate(sci, settings, path));
        if replaces_placeholder {
            self.remove(0);
            self.layout();
        }
    }

    pub fn new_document(&self) {
        if self.is_empty_state() {
            self.docs.borrow_mut()[0].placeholder = false;
            self.layout();
            self.refresh();
            return self.focus_editor();
        }
        self.add_document(None, "", "UTF-8".into(), false);
    }

    /// Nessun file aperto: resta solo la tab segnaposto, nascosta.
    pub(super) fn is_empty_state(&self) -> bool {
        let docs = self.docs.borrow();
        docs.len() == 1 && docs[0].placeholder
    }

    pub(super) fn show_empty_state(&self) {
        self.add_document(None, "", "UTF-8".into(), false);
        if let Some(doc) = self.docs.borrow_mut().last_mut() {
            doc.placeholder = true;
        }
        self.layout();
        self.refresh();
    }

    pub(super) fn read(&self, path: &Path) -> Option<steroitor_core::text::TextFile> {
        match std::fs::read(path) {
            Ok(bytes) => Some(decode(&bytes)),
            Err(error) => {
                message_box(self.hwnd, &format!("Impossibile aprire {}:\n{error}", path.display()), MB_ICONERROR);
                None
            }
        }
    }

    pub fn open(&self, path: &Path) {
        let existing = self.docs.borrow().iter().position(|doc| doc.path.as_deref() == Some(path));
        if let Some(index) = existing {
            return self.activate(index);
        }
        let Some(file) = self.read(path) else { return };
        // Un'unica tab vuota e intatta (quella di avvio) lascia il posto al file aperto.
        let replace = {
            let docs = self.docs.borrow();
            docs.len() == 1 && docs[0].path.is_none() && !docs[0].dirty && !docs[0].placeholder && self.sci.call(SCI_GETLENGTH, 0, 0) == 0
        };
        self.add_document(Some(path.to_path_buf()), &file.content, file.encoding, file.bom);
        if replace {
            self.remove(0);
        }
    }

    /// Ricarica la tab attiva dal disco, tenendo il cursore e lo scroll.
    pub(super) fn reload_active(&self) {
        let Some(path) = self.docs.borrow()[self.active.get()].path.clone() else { return };
        let Ok(bytes) = std::fs::read(&path) else { return };
        let file = decode(&bytes);
        let (anchor, caret, first_line) = (self.sci.call(SCI_GETANCHOR, 0, 0), self.sci.call(SCI_GETCURRENTPOS, 0, 0), self.sci.call(SCI_GETFIRSTVISIBLELINE, 0, 0));
        {
            let mut docs = self.docs.borrow_mut();
            let doc = &mut docs[self.active.get()];
            (doc.encoding, doc.bom, doc.stale, doc.modified) = (file.encoding, file.bom, false, modified_time(&path));
        }
        self.sci.set_text(file.content.as_bytes());
        let length = self.sci.call(SCI_GETLENGTH, 0, 0);
        self.sci.call(SCI_SETSEL, anchor.min(length) as usize, caret.min(length));
        self.sci.call(SCI_SETFIRSTVISIBLELINE, first_line as usize, 0);
        self.refresh();
        self.with_plugins(|plugins, sci, settings, path| plugins.on_activate(sci, settings, path));
    }

    pub(super) fn remember_view(&self) {
        let (anchor, caret, first_line) = (
            self.sci.call(SCI_GETANCHOR, 0, 0),
            self.sci.call(SCI_GETCURRENTPOS, 0, 0),
            self.sci.call(SCI_GETFIRSTVISIBLELINE, 0, 0),
        );
        if let Some(doc) = self.docs.borrow_mut().get_mut(self.active.get()) {
            (doc.anchor, doc.caret, doc.first_line) = (anchor, caret, first_line);
        }
    }

    pub fn activate(&self, index: usize) {
        if index == self.active.get() || index >= self.docs.borrow().len() {
            return;
        }
        self.remember_view();
        let (pointer, language, anchor, caret, first_line, stale) = {
            let doc = &self.docs.borrow()[index];
            (doc.pointer, doc.language, doc.anchor, doc.caret, doc.first_line, doc.stale)
        };
        self.active.set(index);
        self.sci.call(SCI_SETDOCPOINTER, 0, pointer);
        self.apply_styles(language);
        self.sci.call(SCI_SETSEL, anchor as usize, caret);
        self.sci.call(SCI_SETFIRSTVISIBLELINE, first_line as usize, 0);
        if stale {
            self.reload_active();
        }
        if self.find.is_open() {
            self.find.highlight(&self.sci);
        }
        self.update_markers();
        self.show_blame_margin();
        if !stale {
            self.with_plugins(|plugins, sci, settings, path| plugins.on_activate(sci, settings, path));
        }
        self.refresh();
        self.focus_editor();
    }

    /// Toglie la tab senza chiedere nulla; se era l'ultima resta "Nessun file aperto".
    pub(super) fn remove(&self, index: usize) {
        if self.docs.borrow().len() == 1 {
            if self.is_empty_state() {
                return;
            }
            self.show_empty_state();
        }
        if index == self.active.get() {
            let next = if index + 1 < self.docs.borrow().len() { index + 1 } else { index - 1 };
            self.activate(next);
        }
        let removed = self.docs.borrow_mut().remove(index);
        if let Some(path) = &removed.path {
            self.plugins.close(path);
        }
        let pointer = removed.pointer;
        self.sci.call(SCI_RELEASEDOCUMENT, 0, pointer);
        if self.active.get() > index {
            self.active.set(self.active.get() - 1);
        }
        self.refresh();
    }

    /// false se l'utente annulla, o se il salvataggio richiesto fallisce.
    pub(super) fn confirm_discard(&self, index: usize) -> bool {
        let (dirty, name) = {
            let doc = &self.docs.borrow()[index];
            (doc.dirty, doc.name())
        };
        if !dirty {
            return true;
        }
        match message_box(self.hwnd, &format!("Salvare le modifiche a {name}?"), MB_YESNOCANCEL | MB_ICONWARNING) {
            IDYES => {
                self.activate(index);
                self.save(false)
            }
            IDNO => true,
            _ => false,
        }
    }

    pub fn close(&self, index: usize) {
        if self.confirm_discard(index) {
            self.remove(index);
        }
    }

    /// Chiede per le tab modificate del progetto attivo; true se si può procedere.
    pub(super) fn confirm_project(&self) -> bool {
        let count = self.docs.borrow().len();
        (0..count).all(|index| self.confirm_discard(index))
    }

    /// Salva la tab attiva; con `ask` (o se non ha un percorso) chiede dove.
    pub fn save(&self, ask: bool) -> bool {
        if self.is_empty_state() {
            return false;
        }
        let index = self.active.get();
        // Il testo si legge prima del dialogo: mentre è aperto un'altra istanza può far cambiare la tab attiva.
        let text = self.sci.text();
        let (current, name, mut encoding, mut bom, modified) = {
            let doc = &self.docs.borrow()[index];
            (doc.path.clone(), doc.name(), doc.encoding.clone(), doc.bom, doc.modified)
        };
        let path = match current.clone().filter(|_| !ask) {
            Some(path) => path,
            None => match save_file(self.hwnd, &name) {
                Some(path) => path,
                None => return false,
            },
        };
        if self.active.get() != index {
            self.activate(index);
        }
        let changed_path = current.as_deref() != Some(path.as_path());
        let on_disk = modified_time(&path);
        if !changed_path && on_disk.is_some() && on_disk != modified && message_box(self.hwnd, &format!("{} è cambiato sul disco dopo l'apertura. Sovrascriverlo?", path.display()), MB_YESNO | MB_ICONWARNING) != IDYES {
            return false;
        }
        let bytes = match encode(&text, &encoding, bom) {
            Ok(bytes) => bytes,
            Err(error) => {
                if message_box(self.hwnd, &format!("{error}\n\nSalvare il file in UTF-8?"), MB_YESNO | MB_ICONWARNING) != IDYES {
                    return false;
                }
                (encoding, bom) = ("UTF-8".to_string(), false);
                text.clone().into_bytes()
            }
        };
        if let Err(error) = steroitor_core::fs::write_atomic(&path, &bytes) {
            message_box(self.hwnd, &format!("Impossibile salvare {}:\n{error}", path.display()), MB_ICONERROR);
            return false;
        }
        let language = lang::detect(&path);
        {
            let mut docs = self.docs.borrow_mut();
            docs[index].modified = modified_time(&path);
            docs[index].encoding = encoding;
            docs[index].bom = bom;
            if changed_path {
                docs[index].path = Some(path);
                docs[index].language = language;
            }
        }
        if changed_path {
            self.set_language(language);
            self.apply_styles(language);
        }
        self.sci.call(SCI_SETSAVEPOINT, 0, 0);
        self.refresh();
        true
    }

    pub(super) fn cycle(&self, step: isize) {
        let count = self.docs.borrow().len() as isize;
        self.activate((self.active.get() as isize + step).rem_euclid(count) as usize);
    }

    pub(super) fn focus_editor(&self) {
        self.sci.call(SCI_GRABFOCUS, 0, 0);
        // SAFETY: finestra figlia valida.
        unsafe {
            SetFocus(self.sci.hwnd);
        }
    }

    pub(super) fn set_folder(&self, folder: Option<PathBuf>) {
        self.watcher.borrow_mut().take();
        self.explorer.set_root(folder.as_deref());
        let roots = folder.as_deref().map(steroitor_core::repos::find_repos).unwrap_or_default();
        *self.repos.borrow_mut() = roots.iter().map(|root| Repo { root: root.clone(), status: None, branches: Vec::new() }).collect();
        *self.panel.repos.borrow_mut() = roots.iter().map(|root| RepoTab { root: root.clone(), name: folder_name(Some(root)), changes: 0 }).collect();
        self.panel.has_folder.set(folder.is_some());
        // Il primo repository della cartella: con il pannello già aperto le viste Git e Commit non restano vuote.
        *self.panel.root.borrow_mut() = roots.first().cloned();
        self.sync_panel();
        *self.colors.borrow_mut() = FileColors::default();
        self.heads.borrow_mut().clear();
        for root in &roots {
            self.worker.refresh(root);
        }
        if let Some(folder) = &folder {
            let changes = Arc::clone(&self.changes.borrow());
            let target = self.hwnd as usize;
            let watcher = steroitor_core::watch::watch(folder, move |repos, dirs| {
                if let Ok(mut pending) = changes.lock() {
                    pending.0.extend(dirs);
                    pending.1.extend(repos);
                }
                // SAFETY: PostMessageW è sicura da qualsiasi thread; se la finestra non esiste più non fa nulla.
                unsafe { PostMessageW(target as HWND, WM_FILES_CHANGED, 0, 0) };
            });
            *self.watcher.borrow_mut() = watcher.ok();
            self.explorer_visible.set(true);
        }
        self.layout();
        self.refresh();
    }

    pub(super) fn open_folder(&self) {
        if let Some(folder) = pick_folder(self.hwnd) {
            self.set_folder(Some(folder));
        }
    }

    /// Un progetto parcheggiato nuovo, con explorer (nascosto) e Console suoi; con `pending` si carica alla prima apertura.
    pub(super) fn park(&self, pending: Option<ProjectSession>) -> Parked {
        // SAFETY: modulo dell'eseguibile; l'explorer nasce nascosto finché il progetto non diventa attivo.
        let explorer = unsafe { Explorer::create(self.hwnd, GetModuleHandleW(std::ptr::null()), &self.palette) };
        explorer.set_font(self.font.get(), self.scale(TREE_ITEM_HEIGHT), self.scale(TREE_INDENT));
        explorer.set_image_list(self.explorer_icons.get());
        // SAFETY: controllo appena creato.
        unsafe { ShowWindow(explorer.hwnd(), SW_HIDE) };
        Parked { explorer, docs: Vec::new(), active: 0, repos: Vec::new(), colors: FileColors::default(), heads: HashMap::new(), watcher: None, changes: Changes::default(), panel: self.panel.new_state(), pending }
    }

    /// Carica nel progetto attivo, vuoto, cartella e file salvati.
    pub(super) fn load_project(&self, project: ProjectSession) {
        self.set_folder(project.folder.filter(|folder| folder.is_dir()));
        for file in project.files.iter().filter(|file| file.is_file()) {
            self.open(file);
        }
        for tab in &project.unsaved {
            self.restore_unsaved(tab);
        }
        let count = self.docs.borrow().len();
        if count == 0 {
            self.show_empty_state();
        } else {
            self.activate(project.active.min(count - 1));
        }
    }

    /// Rimette il testo di una tab modificata: sostituito al contenuto del file (o in una tab nuova), così risulta modificata e Ctrl+Z torna al file.
    pub(super) fn restore_unsaved(&self, tab: &UnsavedTab) {
        let existing = tab.path.as_ref().and_then(|path| self.docs.borrow().iter().position(|doc| doc.path.as_ref() == Some(path)));
        match existing {
            Some(index) => self.activate(index),
            None => self.add_document(tab.path.clone(), "", tab.encoding.clone(), tab.bom),
        }
        let length = self.sci.call(SCI_GETLENGTH, 0, 0);
        self.sci.call(SCI_SETTARGETRANGE, 0, length);
        self.sci.call(SCI_REPLACETARGET, tab.content.len(), tab.content.as_ptr() as isize);
        let eol = eol_of(&tab.content);
        self.sci.call(SCI_SETEOLMODE, eol, 0);
        if let Some(doc) = self.docs.borrow_mut().get_mut(self.active.get()) {
            doc.eol = eol;
        }
    }

    /// Testo di un documento anche se non è quello mostrato.
    pub(super) fn doc_text(&self, pointer: isize) -> String {
        if pointer == self.sci.call(SCI_GETDOCPOINTER, 0, 0) {
            return self.sci.text();
        }
        self.scratch.call(SCI_SETDOCPOINTER, 0, pointer);
        let text = self.scratch.text();
        self.scratch.call(SCI_SETDOCPOINTER, 0, 0);
        text
    }

    /// File e cartelle arrivati da un secondo avvio dell'app.
    pub(super) fn open_paths(&self, paths: Vec<PathBuf>) {
        for path in paths {
            if path.is_dir() {
                self.open_project(path);
            } else if path.is_file() {
                self.open(&path);
            }
        }
    }

    pub(super) fn is_empty_project(&self) -> bool {
        self.explorer.root().is_none() && self.docs.borrow().iter().all(|doc| doc.path.is_none() && !doc.dirty)
    }

    /// La cartella va nel progetto che la ha già, in quello attivo se è vuoto, altrimenti in uno nuovo.
    pub(super) fn open_project(&self, folder: PathBuf) {
        let key = crate::git::key(&folder);
        let same = |candidate: Option<PathBuf>| candidate.is_some_and(|candidate| crate::git::key(&candidate) == key);
        if same(self.explorer.root()) {
            return;
        }
        let existing = self.projects.borrow().iter().position(|parked| parked.as_ref().is_some_and(|parked| same(parked.folder())));
        if let Some(index) = existing {
            return self.switch_project(index);
        }
        if self.is_empty_project() {
            return self.set_folder(Some(folder));
        }
        let parked = self.park(Some(ProjectSession { folder: Some(folder), ..ProjectSession::default() }));
        let index = {
            let mut projects = self.projects.borrow_mut();
            projects.push(Some(parked));
            projects.len() - 1
        };
        self.switch_project(index);
    }

    /// Scambia i campi del progetto attivo con quelli del progetto `index`, che diventa attivo.
    pub(super) fn switch_project(&self, index: usize) {
        if index == self.current.get() {
            return;
        }
        self.remember_view();
        let Some(mut parked) = self.projects.borrow_mut().get_mut(index).and_then(Option::take) else { return };
        self.explorer.swap(&parked.explorer);
        std::mem::swap(&mut *self.docs.borrow_mut(), &mut parked.docs);
        parked.active = self.active.replace(parked.active);
        std::mem::swap(&mut *self.repos.borrow_mut(), &mut parked.repos);
        std::mem::swap(&mut *self.colors.borrow_mut(), &mut parked.colors);
        std::mem::swap(&mut *self.heads.borrow_mut(), &mut parked.heads);
        std::mem::swap(&mut *self.watcher.borrow_mut(), &mut parked.watcher);
        std::mem::swap(&mut *self.changes.borrow_mut(), &mut parked.changes);
        self.panel.swap_state(&mut parked.panel);
        self.head_requests.borrow_mut().clear();
        let pending = parked.pending.take();
        // SAFETY: explorer del progetto uscente, ora parcheggiato.
        unsafe { ShowWindow(parked.explorer.hwnd(), SW_HIDE) };
        let previous = self.current.replace(index);
        self.projects.borrow_mut()[previous] = Some(parked);
        match pending {
            Some(project) => self.load_project(project),
            None => self.resume_project(),
        }
        self.layout();
        self.refresh();
    }

    /// Ritorno a un progetto già caricato: impostazioni dell'editor, tab attiva, stato Git e file cambiati nel frattempo.
    pub(super) fn resume_project(&self) {
        self.apply_indentation_all();
        let active = self.active.replace(usize::MAX);
        self.activate(active);
        let roots: Vec<PathBuf> = self.repos.borrow().iter().map(|repo| repo.root.clone()).collect();
        for root in &roots {
            self.worker.refresh(root);
        }
        self.on_files_changed();
        self.sync_panel();
    }

    /// Chiude il progetto dopo aver chiesto per le tab modificate; l'ultimo progetto resta.
    pub(super) fn close_project(&self, index: usize) {
        let count = self.projects.borrow().len();
        if count < 2 || index >= count {
            return;
        }
        self.switch_project(index);
        if !self.confirm_project() {
            return;
        }
        self.switch_project(if index + 1 < count { index + 1 } else { index - 1 });
        let Some(closed) = self.projects.borrow_mut().remove(index) else { return };
        if self.current.get() > index {
            self.current.set(self.current.get() - 1);
        }
        for doc in &closed.docs {
            if let Some(path) = &doc.path {
                self.plugins.close(path);
            }
            self.sci.call(SCI_RELEASEDOCUMENT, 0, doc.pointer);
        }
        self.panel.discard_state(closed.panel);
        // SAFETY: explorer del progetto chiuso, non più usato.
        unsafe { DestroyWindow(closed.explorer.hwnd()) };
        self.invalidate();
    }

    /// Il `+` della barra: sceglie una cartella e la apre in un progetto nuovo.
    pub(super) fn new_project(&self) {
        if let Some(folder) = pick_folder(self.hwnd) {
            self.open_project(folder);
        }
    }

    pub(super) fn on_files_changed(&self) {
        let (dirs, git_dirs) = self.changes.borrow().lock().map(|mut pending| std::mem::take(&mut *pending)).unwrap_or_default();
        let touched: Vec<PathBuf> = {
            let repos = self.repos.borrow();
            let changed = dirs.iter().map(PathBuf::from).chain(git_dirs);
            let mut roots: Vec<PathBuf> = changed.filter_map(|path| repo_of(&repos, &path).map(|repo| repo.root.clone())).collect();
            roots.sort();
            roots.dedup();
            roots
        };
        for root in touched {
            self.worker.refresh(&root);
        }
        for dir in &dirs {
            self.explorer.refresh_dir(Path::new(dir));
        }
        let changed: Vec<usize> = self
            .docs
            .borrow()
            .iter()
            .enumerate()
            .filter(|(_, doc)| !doc.dirty)
            .filter(|(_, doc)| doc.path.as_deref().is_some_and(|path| dirs.iter().any(|dir| path.parent() == Some(Path::new(dir))) && modified_time(path).is_some_and(|time| Some(time) != doc.modified)))
            .map(|(index, _)| index)
            .collect();
        for index in changed {
            if index == self.active.get() {
                self.reload_active();
            } else {
                self.docs.borrow_mut()[index].stale = true;
            }
        }
    }

    pub(super) fn save_session(&self) {
        let projects: Vec<ProjectSession> = self
            .projects
            .borrow()
            .iter()
            .map(|parked| match parked {
                Some(parked) => parked.session(|pointer| self.doc_text(pointer)),
                None => session_of(self.explorer.root(), &self.docs.borrow(), self.active.get(), |pointer| self.doc_text(pointer)),
            })
            .collect();
        // SAFETY: lettura della posizione della finestra.
        let (window, maximized) = unsafe {
            let mut placement: WINDOWPLACEMENT = std::mem::zeroed();
            placement.length = std::mem::size_of::<WINDOWPLACEMENT>() as u32;
            GetWindowPlacement(self.hwnd, &mut placement);
            let normal = placement.rcNormalPosition;
            (Some([normal.left, normal.top, normal.right, normal.bottom]), IsZoomed(self.hwnd) != 0)
        };
        Session {
            projects,
            active_project: self.current.get(),
            explorer_width: Some(self.explorer_width.get()),
            explorer_visible: Some(self.explorer_visible.get()),
            panel_visible: Some(self.panel.visible.get()),
            panel_height: Some(self.panel.height.get()),
            details_width: Some(self.panel.details_width.get()),
            preview_split: Some(self.panel.preview_split.get()),
            panel_tab: Some(match self.panel.tab.get() {
                Tab::Console => "console",
                Tab::Git => "git",
                Tab::Commit => "commit",
            }.into()),
            window,
            maximized,
            wrap: self.wrap.get(),
            minimap: self.minimap_on.get(),
            ..Session::default()
        }
        .save();
    }
}
