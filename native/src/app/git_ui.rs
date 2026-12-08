//! Git nell'interfaccia: eventi del worker, marker nel gutter, menu VCS, tab Git e Commit.
use super::*;

impl App {
    pub(super) fn active_path(&self) -> Option<PathBuf> {
        self.docs.borrow().get(self.active.get()).and_then(|doc| doc.path.clone())
    }

    /// Repository del file attivo, altrimenti il primo della cartella.
    pub(super) fn active_repo_root(&self) -> Option<PathBuf> {
        let repos = self.repos.borrow();
        let of_file = self.active_path().and_then(|path| repo_of(&repos, &path).map(|repo| repo.root.clone()));
        of_file.or_else(|| repos.first().map(|repo| repo.root.clone()))
    }

    /// Marker nel gutter: righe aggiunte, modificate o tolte rispetto a HEAD. Il contenuto di HEAD si chiede una volta e resta in cache.
    pub(super) fn update_markers(&self) {
        self.with_plugins(|plugins, sci, settings, path| plugins.highlight(sci, settings, path));
        self.sci.call(SCI_MARKERDELETEALL, usize::MAX, 0);
        self.ruler.borrow_mut().clear();
        // SAFETY: finestra valida; la striscia si ridisegna con i marker.
        unsafe { InvalidateRect(self.hwnd, &self.ruler_rect(), 0) };
        let Some(path) = self.active_path() else { return };
        let root = repo_of(&self.repos.borrow(), &path).map(|repo| repo.root.clone());
        let Some(root) = root else { return };
        let key = crate::git::key(&path);
        let head = self.heads.borrow().get(&key).cloned();
        let Some(head) = head else {
            if self.head_requests.borrow_mut().insert(key) {
                self.worker.head(&root, &path, self.head_generation.get());
            }
            return;
        };
        let Some(head) = head else { return };
        let changes = line_changes(&head, &self.sci.text());
        let palette = &self.palette;
        let mut ruler = self.ruler.borrow_mut();
        for (lines, marker, color) in [(changes.added, MARKER_ADDED, palette.git_added), (changes.modified, MARKER_MODIFIED, palette.git_modified), (changes.deleted, MARKER_DELETED, palette.danger)] {
            for line in lines {
                self.sci.call(SCI_MARKERADD, line, marker as isize);
                ruler.push((line, color));
            }
        }
    }

    pub(super) fn on_git_events(&self) {
        for event in self.worker.take() {
            match event {
                Event::Status(root, Ok(status)) => {
                    let changes = status.files.iter().filter(|file| file.status != FileStatus::Ignored).count();
                    if let Some(tab) = self.panel.repos.borrow_mut().iter_mut().find(|tab| tab.root == root) {
                        tab.changes = changes;
                    }
                    let head_moved = {
                        let mut repos = self.repos.borrow_mut();
                        let Some(repo) = repos.iter_mut().find(|repo| repo.root == root) else { continue };
                        let moved = repo.status.as_ref().map(|old| old.branch.oid.clone()) != Some(status.branch.oid.clone());
                        repo.status = Some(status);
                        moved
                    };
                    *self.colors.borrow_mut() = FileColors::build(&self.repos.borrow());
                    if self.panel.root.borrow().as_deref() == Some(root.as_path()) {
                        if let Some(status) = self.repos.borrow().iter().find(|repo| repo.root == root).and_then(|repo| repo.status.as_ref()) {
                            self.panel.set_changes(&root, status);
                        }
                        if head_moved && self.panel.visible.get() {
                            self.load_log(&root);
                        }
                    }
                    if head_moved {
                        // Commit, checkout, reset: il contenuto in HEAD dei file di questo repository va riletto.
                        self.heads.borrow_mut().retain(|key, _| !crate::git::is_within(Path::new(key), &root));
                        // Le letture di HEAD ancora in corso riporterebbero il contenuto di prima.
                        self.head_generation.set(self.head_generation.get() + 1);
                        self.update_markers();
                    }
                    // SAFETY: controllo valido; ridisegno per i nuovi colori.
                    unsafe { InvalidateRect(self.explorer.hwnd(), std::ptr::null(), 0) };
                }
                Event::Status(_, Err(_)) => {}
                Event::Log(root, Ok(commits)) => {
                    if self.panel.root.borrow().as_deref() == Some(root.as_path()) {
                        self.panel.set_commits(commits);
                    }
                }
                Event::Log(_, Err(error)) => {
                    message_box(self.hwnd, &error, MB_ICONERROR);
                }
                Event::Crlf(root, files, request) => {
                    let list = files.iter().take(10).map(|file| format!("  {file}")).collect::<Vec<_>>().join("\n");
                    let question = format!("Questi file in stage hanno fine riga CRLF:\n{list}\n\nCommittarli così?");
                    if message_box(self.hwnd, &question, MB_YESNO | MB_ICONWARNING) == IDYES {
                        self.worker.commit(&root, request, false);
                    } else {
                        self.worker.refresh(&root);
                    }
                }
                Event::Blame(file, result) => match result {
                    Ok(lines) => self.set_blame(&file, lines),
                    Err(error) => {
                        message_box(self.hwnd, &error, MB_ICONERROR);
                    }
                },
                Event::Cloned(target, result) => match result {
                    Ok(()) => self.open_project(target),
                    Err(error) => {
                        message_box(self.hwnd, &error, MB_ICONERROR);
                    }
                },
                Event::Committed(root, result) => {
                    match result {
                        Ok(()) => {
                            self.panel.amend.set(false);
                            let empty = wide("");
                            // SAFETY: controllo valido, stringa terminata da zero.
                            unsafe { SetWindowTextW(self.panel.message, empty.as_ptr()) };
                        }
                        Err(error) => {
                            message_box(self.hwnd, &error, MB_ICONERROR);
                        }
                    }
                    self.worker.refresh(&root);
                    if self.panel.visible.get() {
                        self.load_log(&root);
                    }
                }
                Event::Branches(root, branches) => {
                    if let Some(repo) = self.repos.borrow_mut().iter_mut().find(|repo| repo.root == root) {
                        repo.branches = branches;
                    }
                    if self.panel.root.borrow().as_deref() == Some(root.as_path()) {
                        self.panel.set_branches(&root, self.branch_entries(&root));
                    }
                }
                Event::CommitFiles(root, hash, Ok(files)) => self.panel.set_commit_files(&root, &hash, files),
                Event::CommitFiles(_, _, Err(_)) => {}
                Event::Head(file, content, generation) => {
                    let key = crate::git::key(&file);
                    self.head_requests.borrow_mut().remove(&key);
                    if generation == self.head_generation.get() {
                        self.heads.borrow_mut().insert(key, content);
                    }
                    if self.active_path().as_deref() == Some(file.as_path()) {
                        self.update_markers();
                    }
                }
                Event::Compare(loaded) => self.compare.on_loaded(loaded),
                Event::Finished(root, result) => {
                    if let Err(error) = result {
                        message_box(self.hwnd, &error, MB_ICONERROR);
                    }
                    self.worker.refresh(&root);
                    if self.panel.visible.get() {
                        self.load_log(&root);
                    }
                }
            }
        }
        self.invalidate();
    }

    /// Nome della tab coi colori del diff della tab Commit: verde se il file è nuovo (mai salvato, aggiunto o non
    /// tracciato), blu se è cambiato (rispetto a HEAD o non salvato), rosso se è in conflitto; None se è com'era.
    pub(super) fn tab_color(&self, doc: &Doc) -> Option<u32> {
        let palette = &self.palette;
        let Some(path) = &doc.path else { return Some(palette.git_added) };
        let colors = self.colors.borrow();
        // Un file in una cartella non tracciata non compare da solo in `git status`: conta la cartella.
        let status = colors.of(path).or_else(|| path.ancestors().skip(1).find_map(|dir| colors.of(dir).filter(|status| *status == FileStatus::Untracked)));
        match status {
            Some(FileStatus::Added | FileStatus::Untracked) => Some(palette.git_added),
            Some(FileStatus::Modified | FileStatus::Deleted) => Some(palette.git_modified),
            Some(FileStatus::Conflict) => Some(palette.danger),
            _ => doc.dirty.then_some(palette.git_modified),
        }
    }

    pub(super) fn git_color(&self, param: LPARAM) -> Option<u32> {
        let path = self.explorer.path_of_param(param)?;
        let palette = &self.palette;
        if self.active_path().as_deref() == Some(path.as_path()) {
            return Some(palette.accent);
        }
        Some(match self.colors.borrow().of(&path)? {
            FileStatus::Added => palette.git_added,
            FileStatus::Modified | FileStatus::Deleted => palette.git_modified,
            FileStatus::Untracked => palette.git_untracked,
            FileStatus::Ignored => palette.git_ignored,
            FileStatus::Conflict => palette.danger,
        })
    }

    pub(super) fn push(&self) {
        if let Some(root) = self.active_repo_root() {
            self.worker.run(&root, |git, root| git.push(root));
        }
    }

    /// Menu VCS (clic sul branch nella status bar o Alt+`): operazione in corso, pull, push, fetch, stash, branch, checkout, merge, rebase.
    pub(super) fn vcs_menu(&self) {
        if let Some(root) = self.active_repo_root() {
            self.vcs_menu_for(root);
        }
    }

    /// Righe (da 1) della selezione nell'editor, se c'è.
    pub(super) fn selected_lines(&self) -> Option<(u32, u32)> {
        let (start, end) = (self.sci.call(SCI_GETSELECTIONSTART, 0, 0), self.sci.call(SCI_GETSELECTIONEND, 0, 0));
        if end <= start {
            return None;
        }
        let first = self.sci.call(SCI_LINEFROMPOSITION, start as usize, 0) + 1;
        let last = self.sci.call(SCI_LINEFROMPOSITION, (end - 1) as usize, 0) + 1;
        Some((first as u32, last as u32))
    }

    /// History del file (o delle righe) nella finestra di confronto.
    pub(super) fn show_file_history(&self, path: &Path, lines: Option<(u32, u32)>) {
        let Some(root) = repo_of(&self.repos.borrow(), path).map(|repo| repo.root.clone()) else { return };
        self.compare.show_history(&root, path, lines, self.font.get());
    }

    /// Menu VCS come nella 1.x: operazione in corso, update, commit, push, fetch, history, branch, stash, metodo di update, branch locali e remoti.
    pub(super) fn vcs_menu_for(&self, root: PathBuf) {
        let (branches, operation, current) = {
            let repos = self.repos.borrow();
            let repo = repos.iter().find(|repo| repo.root == root);
            let branches: Vec<(String, bool, bool)> = repo.map(|repo| repo.branches.iter().map(|branch| (branch.name.clone(), branch.remote, branch.current)).collect()).unwrap_or_default();
            let status = repo.and_then(|repo| repo.status.as_ref());
            let operation = status.and_then(|status| status.operation.as_ref().map(|operation| (operation_name(operation), status.files.iter().filter(|file| file.status == FileStatus::Conflict).count())));
            let current = status.and_then(|status| status.branch.head.clone()).unwrap_or_else(|| "HEAD".into());
            (branches, operation, current)
        };
        let path_text = root.to_string_lossy().into_owned();
        let stashes = self.worker.now(|git| git.stashes(&path_text)).unwrap_or_default();
        let rebase = self.settings.borrow().pull_rebase();
        let several = self.repos.borrow().len() > 1;
        let file = self.active_path().filter(|path| repo_of(&self.repos.borrow(), path).is_some_and(|repo| repo.root == root));
        let selection = file.as_ref().and_then(|_| self.selected_lines());
        let locals: Vec<String> = branches.iter().filter(|(_, remote, _)| !remote).map(|(name, _, _)| name.clone()).collect();
        // Le voci della 1.x (vcsMenu.ts); stash e branch sostituiscono il menu con le loro voci.
        let command = {
            use crate::menu::Entry;
            let mut entries = Vec::new();
            if let Some((name, conflicts)) = operation {
                entries.push(Entry::Section(format!("{}{} in corso · {conflicts} conflitti", name[..1].to_uppercase(), &name[1..])));
                entries.push(Entry::item(VCS_CONTINUE, format!("Continua {name}")));
                entries.push(Entry::danger(VCS_ABORT, format!("Annulla {name}…")));
                entries.push(Entry::Separator);
            }
            entries.push(Entry::hinted(VCS_PULL, "Update", format!("Ctrl+T · {}", if rebase { "Rebase" } else { "Merge" })));
            entries.push(Entry::hinted(VCS_COMMIT, "Commit…", "Ctrl+K"));
            entries.push(Entry::hinted(VCS_PUSH, "Push…", "Ctrl+Shift+K"));
            entries.push(Entry::item(VCS_FETCH, "Fetch"));
            if several {
                entries.push(Entry::item(VCS_FETCH_ALL, "Fetch di tutti i repository"));
            }
            if let Some(file) = &file {
                entries.push(Entry::Separator);
                entries.push(Entry::item(VCS_HISTORY, format!("History di {}", folder_name(Some(file)))));
                if let Some((first, last)) = selection {
                    entries.push(Entry::item(VCS_HISTORY_SELECTION, format!("History della selezione (righe {first}–{last})")));
                }
            }
            entries.push(Entry::Separator);
            entries.push(Entry::item(VCS_NEW_BRANCH, "Nuovo branch…"));
            entries.push(Entry::item(VCS_STASH_PUSH, "Stash modifiche…"));
            let mut stash_entries = Vec::new();
            if stashes.is_empty() {
                stash_entries.push(Entry::Section("Nessuno stash".into()));
            }
            for (index, stash) in stashes.iter().enumerate() {
                if index > 0 {
                    stash_entries.push(Entry::Separator);
                }
                stash_entries.push(Entry::Section(stash.message.clone()));
                stash_entries.push(Entry::item(VCS_STASH_POP + index, "Pop (applica e rimuovi)"));
                stash_entries.push(Entry::danger(VCS_STASH_DROP + index, "Elimina…"));
            }
            entries.push(Entry::Sub(format!("Stash salvati ({})", stashes.len()), stash_entries));
            entries.push(Entry::Separator);
            entries.push(Entry::item(VCS_METHOD_MERGE, if rebase { "Update con Merge" } else { "● Update con Merge" }));
            entries.push(Entry::item(VCS_METHOD_REBASE, if rebase { "● Update con Rebase" } else { "Update con Rebase" }));
            for (title, remote) in [("Branch locali", false), ("Branch remoti", true)] {
                let indices: Vec<usize> = branches
                    .iter()
                    .enumerate()
                    .filter(|(_, (name, is_remote, _))| *is_remote == remote && (!remote || !locals.iter().any(|local| name.split_once('/').is_some_and(|(_, rest)| rest == local))))
                    .map(|(index, _)| index)
                    .collect();
                if indices.is_empty() {
                    continue;
                }
                entries.push(Entry::Separator);
                entries.push(Entry::Section(title.into()));
                for index in indices {
                    let (name, _, is_current) = &branches[index];
                    if *is_current {
                        entries.push(Entry::hinted(0, format!("● {name}"), "corrente"));
                        continue;
                    }
                    entries.push(Entry::Sub(
                        name.clone(),
                        vec![
                            Entry::Section(name.clone()),
                            Entry::item(VCS_CHECKOUT + index, "Checkout"),
                            Entry::item(VCS_MERGE + index, format!("Merge in {current}")),
                            Entry::item(VCS_REBASE + index, format!("Rebase {current} su {name}")),
                            Entry::item(VCS_BRANCH_FROM + index, "Nuovo branch da qui…"),
                        ],
                    ));
                }
            }
            crate::menu::show(self.hwnd, entries, true)
        };
        let branch = |offset: usize| branches.get(command.wrapping_sub(offset)).map(|(name, remote, _)| (name.clone(), *remote));
        let stash = |offset: usize| stashes.get(command.wrapping_sub(offset)).map(|stash| stash.name.clone());
        match command {
            VCS_CONTINUE => self.worker.run(&root, |git, root| git.continue_operation(root)),
            VCS_ABORT => {
                if message_box(self.hwnd, "Annullare l'operazione in corso? Si torna allo stato di prima.", MB_YESNO | MB_ICONWARNING) == IDYES {
                    self.worker.run(&root, |git, root| git.abort_operation(root));
                }
            }
            VCS_PULL => self.worker.run(&root, move |git, root| git.pull(root, rebase)),
            VCS_COMMIT => {
                self.select_repo(root);
                self.show_panel(Tab::Commit);
            }
            VCS_PUSH => self.worker.run(&root, |git, root| git.push(root)),
            VCS_FETCH => self.worker.run(&root, |git, root| git.fetch(root)),
            VCS_FETCH_ALL => {
                let roots: Vec<PathBuf> = self.repos.borrow().iter().map(|repo| repo.root.clone()).collect();
                for root in roots {
                    self.worker.run(&root, |git, root| git.fetch(root));
                }
            }
            VCS_HISTORY => {
                if let Some(file) = &file {
                    self.show_file_history(file, None);
                }
            }
            VCS_HISTORY_SELECTION => {
                if let Some(file) = &file {
                    self.show_file_history(file, selection);
                }
            }
            VCS_STASH_PUSH => {
                if let Some(message) = prompt(self.hwnd, &self.palette, self.font.get(), "Stash modifiche", "Descrizione delle modifiche accantonate:", "WIP") {
                    self.worker.run(&root, move |git, root| git.stash_push(root, &message));
                }
            }
            VCS_NEW_BRANCH => {
                if let Some(name) = prompt(self.hwnd, &self.palette, self.font.get(), "Nuovo branch", "Nome del nuovo branch (parte da HEAD e diventa quello corrente):", "") {
                    self.worker.run(&root, move |git, root| git.create_branch(root, &name, None));
                }
            }
            VCS_METHOD_MERGE | VCS_METHOD_REBASE => {
                let mut settings = self.settings.borrow().clone();
                settings.update_method = (if command == VCS_METHOD_REBASE { "rebase" } else { "merge" }).into();
                settings.save();
                *self.settings.borrow_mut() = settings;
            }
            id if (VCS_CHECKOUT..VCS_MERGE).contains(&id) => {
                if let Some((name, remote)) = branch(VCS_CHECKOUT) {
                    self.worker.run(&root, move |git, root| git.switch(root, &name, remote));
                }
            }
            id if (VCS_MERGE..VCS_REBASE).contains(&id) => {
                if let Some((name, _)) = branch(VCS_MERGE) {
                    self.worker.run(&root, move |git, root| git.merge(root, &name));
                }
            }
            id if (VCS_REBASE..VCS_STASH_POP).contains(&id) => {
                if let Some((name, _)) = branch(VCS_REBASE) {
                    self.worker.run(&root, move |git, root| git.rebase(root, &name));
                }
            }
            id if (VCS_STASH_POP..VCS_STASH_DROP).contains(&id) => {
                if let Some(name) = stash(VCS_STASH_POP) {
                    self.worker.run(&root, move |git, root| git.stash_pop(root, &name));
                }
            }
            id if (VCS_STASH_DROP..VCS_BRANCH_FROM).contains(&id) => {
                if let Some(name) = stash(VCS_STASH_DROP) {
                    if message_box(self.hwnd, &format!("Eliminare {name}? Le modifiche accantonate andranno perse."), MB_YESNO | MB_ICONWARNING) == IDYES {
                        self.worker.run(&root, move |git, root| git.stash_drop(root, &name));
                    }
                }
            }
            id if id >= VCS_BRANCH_FROM => {
                if let Some((name, _)) = branch(VCS_BRANCH_FROM) {
                    if let Some(new) = prompt(self.hwnd, &self.palette, self.font.get(), "Nuovo branch", &format!("Nome del branch che parte da {name}:"), "") {
                        self.worker.run(&root, move |git, root| git.create_branch(root, &new, Some(&name)));
                    }
                }
            }
            _ => {}
        }
    }

    pub(super) fn branch_entries(&self, root: &Path) -> Vec<BranchEntry> {
        let repos = self.repos.borrow();
        let branches = repos.iter().find(|repo| repo.root == root).map(|repo| repo.branches.as_slice()).unwrap_or_default();
        branches.iter().map(|branch| BranchEntry { name: branch.name.clone(), remote: branch.remote, current: branch.current }).collect()
    }

    /// Tab di un repository nel pannello: Git e Commit mostrano quello.
    pub(super) fn select_repo(&self, root: PathBuf) {
        if self.panel.root.borrow().as_deref() == Some(root.as_path()) {
            return;
        }
        *self.panel.root.borrow_mut() = Some(root);
        *self.panel.reference.borrow_mut() = None;
        self.panel.clear_details();
        self.panel.set_preview(None, "", "", &self.palette, self.settings.borrow().editor.font_size_fraction());
        self.sync_panel();
        self.layout();
    }

    pub(super) fn sync_panel(&self) {
        let Some(root) = self.panel.root.borrow().clone() else { return };
        if let Some(status) = self.repos.borrow().iter().find(|repo| repo.root == root).and_then(|repo| repo.status.as_ref()) {
            self.panel.set_changes(&root, status);
        }
        self.panel.set_branches(&root, self.branch_entries(&root));
        if self.panel.tab.get() == Tab::Git {
            self.load_log(&root);
        }
    }

    pub(super) fn commit(&self, push: bool) {
        let Some(root) = self.panel.root.borrow().clone().or_else(|| self.active_repo_root()) else { return };
        let message = window_text(self.panel.message).trim().to_string();
        if message.is_empty() {
            self.show_panel(Tab::Commit);
            message_box(self.hwnd, "Scrivi il messaggio di commit.", MB_ICONINFORMATION);
            return;
        }
        let amend = self.panel.amend.get();
        let staged = self.panel.changes.borrow().iter().filter(|file| file.staged).count();
        if staged == 0 && !amend {
            message_box(self.hwnd, "Nessun file in stage: spunta i file da committare.", MB_ICONINFORMATION);
            return;
        }
        let detached = self.repos.borrow().iter().find(|repo| repo.root == root).and_then(|repo| repo.status.as_ref()).is_some_and(|status| status.branch.head.is_none());
        if detached && message_box(self.hwnd, "HEAD è staccato: il commit non starà su nessun branch e potresti perderlo cambiando branch. Committare comunque?", MB_YESNO | MB_ICONWARNING) != IDYES {
            return;
        }
        let path = root.to_string_lossy().into_owned();
        if amend && self.worker.now(|git| git.head_is_pushed(&path)).unwrap_or(false) && message_box(self.hwnd, "L'ultimo commit è già sul remote: dopo l'amend servirà un push forzato, da terminale. Continuare?", MB_YESNO | MB_ICONWARNING) != IDYES {
            return;
        }
        let warn_crlf = self.settings.borrow().warn_crlf.unwrap_or(true);
        self.worker.commit(&root, CommitRequest { files: Vec::new(), unstage: Vec::new(), message, push, amend }, warn_crlf);
    }

    /// Casella "Modifica l'ultimo commit": accesa con il messaggio vuoto, propone quello dell'ultimo commit.
    pub(super) fn toggle_amend(&self) {
        let amend = !self.panel.amend.get();
        self.panel.amend.set(amend);
        let Some(root) = self.panel.root.borrow().clone() else { return };
        if amend && window_text(self.panel.message).trim().is_empty() {
            let path = root.to_string_lossy().into_owned();
            if let Ok(message) = self.worker.now(|git| git.last_commit_message(&path)) {
                let text = wide(&message.trim_end().replace("\r\n", "\n").replace('\n', "\r\n"));
                // SAFETY: controllo valido, stringa terminata da zero.
                unsafe { SetWindowTextW(self.panel.message, text.as_ptr()) };
            }
        }
    }

    pub(super) fn pull(&self) {
        if let Some(root) = self.active_repo_root() {
            let rebase = self.settings.borrow().pull_rebase();
            self.worker.run(&root, move |git, root| git.pull(root, rebase));
        }
    }

    /// Menu contestuale di un commit nel log.
    pub(super) fn log_menu(&self, index: usize) {
        let Some(root) = self.panel.root.borrow().clone() else { return };
        let Some(hash) = self.panel.commits.borrow().get(index).map(|commit| commit.hash.clone()) else { return };
        let head = self.repos.borrow().iter().find(|repo| repo.root == root).and_then(|repo| repo.status.as_ref()).and_then(|status| status.branch.head.clone());
        let reset = format!("Reset {} qui", head.map_or_else(|| "HEAD".to_string(), |head| format!("\"{head}\"")));
        let entries = [
            (LOG_COPY_HASH, "Copia commit ID"),
            (LOG_SHOW_CHANGES, "Mostra modifiche\tCtrl+D"),
            (0, ""),
            (LOG_CHECKOUT, "Checkout (detached)"),
            (LOG_BRANCH, "Nuovo branch da qui…"),
            (LOG_TAG, "Crea tag…"),
            (LOG_REWORD, "Modifica messaggio…"),
            (0, ""),
            (LOG_CHERRY_PICK, "Cherry-pick"),
            (LOG_REVERT, "Revert"),
            (0, ""),
            (usize::MAX, reset.as_str()),
            (LOG_RESET_SOFT, "Soft (tiene le modifiche in stage)"),
            (LOG_RESET_MIXED, "Mixed (tiene le modifiche, fuori stage)"),
            (LOG_RESET_HARD | crate::menu::DANGER, "Hard (scarta tutto)…"),
        ];
        let short = hash.get(..7).unwrap_or(&hash).to_string();
        match popup_menu(self.hwnd, &entries) {
            LOG_CHECKOUT => self.worker.run(&root, move |git, root| git.checkout_commit(root, &hash)),
            LOG_BRANCH => {
                if let Some(name) = prompt(self.hwnd, &self.palette, self.font.get(), "Nuovo branch", &format!("Nome del branch che parte da {short}:"), "") {
                    self.worker.run(&root, move |git, root| git.create_branch(root, &name, Some(&hash)));
                }
            }
            LOG_TAG => {
                if let Some(name) = prompt(self.hwnd, &self.palette, self.font.get(), "Crea tag", &format!("Nome del tag su {short}:"), "") {
                    self.worker.run(&root, move |git, root| git.create_tag(root, &name, &hash));
                }
            }
            LOG_CHERRY_PICK => self.worker.run(&root, move |git, root| git.cherry_pick(root, &hash)),
            LOG_REVERT => self.worker.run(&root, move |git, root| git.revert(root, &hash)),
            LOG_RESET_SOFT => self.worker.run(&root, move |git, root| git.reset(root, &hash, ResetMode::Soft)),
            LOG_RESET_MIXED => self.worker.run(&root, move |git, root| git.reset(root, &hash, ResetMode::Mixed)),
            LOG_RESET_HARD => {
                let question = format!("Reset hard a {short}? Le modifiche non committate andranno perse.");
                if message_box(self.hwnd, &question, MB_YESNO | MB_ICONWARNING) == IDYES {
                    self.worker.run(&root, move |git, root| git.reset(root, &hash, ResetMode::Hard));
                }
            }
            LOG_COPY_HASH => copy_to_clipboard(self.hwnd, &hash),
            LOG_REWORD => {
                let path = root.to_string_lossy().into_owned();
                let current = match self.worker.now(|git| git.commit_message(&path, &hash)) {
                    Ok(message) => message,
                    Err(error) => {
                        message_box(self.hwnd, &error, MB_ICONERROR);
                        return;
                    }
                };
                let label = format!("Nuovo messaggio di {short} (solo commit non ancora pushati):");
                if let Some(message) = prompt_text(self.hwnd, &self.palette, self.font.get(), "Modifica messaggio", &label, current.trim_end()) {
                    self.worker.run(&root, move |git, root| git.reword(root, &hash, &message));
                }
            }
            LOG_SHOW_CHANGES => self.show_commit_changes(index),
            _ => {}
        }
    }

    pub(super) fn on_list_event(&self, list: HWND, event: ListEvent, index: usize) {
        if list == self.panel.branches.hwnd {
            return self.on_branch_event(event, index);
        }
        if list == self.panel.log.hwnd {
            match event {
                ListEvent::Select => self.select_commit(index),
                ListEvent::Activate => self.show_commit_changes(index),
                ListEvent::Menu => self.log_menu(index),
                ListEvent::Toggle => {}
            }
            return;
        }
        if list == self.panel.details.hwnd {
            let file = matches!(self.panel.detail_rows.borrow().get(index), Some(DetailRow::File(_)));
            if file && event == ListEvent::Activate {
                if let Some(commit) = self.panel.log.selected() {
                    self.show_commit_changes(commit);
                }
            }
            return;
        }
        if list != self.panel.files.hwnd {
            return;
        }
        match event {
            ListEvent::Toggle => self.toggle_stage(index),
            ListEvent::Select if self.panel.on_checkbox(|value| self.scale(value)) => {
                self.toggle_stage(index);
                self.preview_file(index);
            }
            ListEvent::Select => self.preview_file(index),
            ListEvent::Activate => self.show_file_diff(index),
            ListEvent::Menu => self.file_menu(index),
        }
        // SAFETY: area del pannello nella finestra principale (contatore dei file selezionati).
        unsafe { InvalidateRect(self.hwnd, &self.panel_rect(), 0) };
    }

    /// Log del repository con il branch scelto e i filtri sopra il log.
    pub(super) fn load_log(&self, root: &Path) {
        let field = |hwnd: HWND| Some(window_text(hwnd).trim().to_string()).filter(|text| !text.is_empty());
        let (text, author, path) = (field(self.panel.filter_text), field(self.panel.filter_author), field(self.panel.filter_path));
        self.panel.graph_hidden.set(text.is_some() || author.is_some() || path.is_some());
        let reference = self.panel.reference.borrow().clone();
        self.worker.log(root, LogFilter { reference, author, text, path });
    }

    /// Clic su una riga dei branch: tutti, un branch (filtra il log) o una cartella (si apre o si chiude).
    pub(super) fn on_branch_event(&self, event: ListEvent, index: usize) {
        let Some(row) = self.panel.branch_rows.borrow().get(index).cloned() else { return };
        let Some(root) = self.panel.root.borrow().clone() else { return };
        let branch = |index: usize| self.panel.branch_list.borrow().get(index).map(|branch| (branch.name.clone(), branch.remote, branch.current));
        match (event, row) {
            (ListEvent::Select, BranchRow::All) => {
                *self.panel.reference.borrow_mut() = None;
                self.load_log(&root);
            }
            (ListEvent::Select, BranchRow::Branch { index, .. }) => {
                *self.panel.reference.borrow_mut() = branch(index).map(|(name, _, _)| name);
                self.load_log(&root);
            }
            (ListEvent::Select | ListEvent::Activate, BranchRow::Folder { key, .. }) => self.panel.toggle_folder(&key),
            (ListEvent::Menu, BranchRow::Branch { index, .. }) => {
                if let Some(branch) = branch(index) {
                    self.branch_menu(&root, branch);
                }
            }
            _ => {}
        }
        self.panel.branches.redraw();
    }

    /// Menu di un branch, come nella 1.x.
    pub(super) fn branch_menu(&self, root: &Path, (name, remote, current): (String, bool, bool)) {
        let head = self.repos.borrow().iter().find(|repo| repo.root == root).and_then(|repo| repo.status.as_ref()).and_then(|status| status.branch.head.clone()).unwrap_or_else(|| "HEAD".into());
        let (merge, rebase) = (format!("Merge in {head}"), format!("Rebase {head} su {name}"));
        let mut entries = vec![(BRANCH_LOG, "Mostra log")];
        if !current {
            entries.extend([(0, ""), (BRANCH_CHECKOUT, "Checkout"), (BRANCH_MERGE, merge.as_str()), (BRANCH_REBASE, rebase.as_str())]);
        }
        entries.extend([(0, ""), (BRANCH_NEW, "Nuovo branch da qui…")]);
        match popup_menu(self.hwnd, &entries) {
            BRANCH_LOG => {
                *self.panel.reference.borrow_mut() = Some(name);
                self.load_log(root);
            }
            BRANCH_CHECKOUT => self.worker.run(root, move |git, root| git.switch(root, &name, remote)),
            BRANCH_MERGE => self.worker.run(root, move |git, root| git.merge(root, &name)),
            BRANCH_REBASE => self.worker.run(root, move |git, root| git.rebase(root, &name)),
            BRANCH_NEW => {
                if let Some(branch) = prompt(self.hwnd, &self.palette, self.font.get(), "Nuovo branch", &format!("Nome del branch che parte da {name}:"), "") {
                    self.worker.run(root, move |git, root| git.create_branch(root, &branch, Some(&name)));
                }
            }
            _ => {}
        }
    }

    /// Commit selezionato nel log: i suoi dettagli a destra, con i file cambiati.
    pub(super) fn select_commit(&self, index: usize) {
        let Some(root) = self.panel.root.borrow().clone() else { return };
        let had_details = self.panel.selected_commit.borrow().is_some();
        let hash = {
            let commits = self.panel.commits.borrow();
            let Some(commit) = commits.get(index) else { return };
            self.panel.show_details(commit);
            commit.hash.clone()
        };
        self.worker.commit_files(&root, hash);
        if !had_details {
            self.layout();
        }
    }

    /// Casella di un file: lo mette in stage, o lo toglie se è tutto in stage.
    pub(super) fn toggle_stage(&self, index: usize) {
        let Some(root) = self.panel.root.borrow().clone() else { return };
        let Some((paths, unstage)) = self.panel.changes.borrow().get(index).map(|file| (file.paths.clone(), file.staged && !file.unstaged)) else { return };
        if unstage {
            self.worker.run(&root, move |git, root| git.unstage(root, &paths));
        } else {
            self.worker.run(&root, move |git, root| git.stage(root, &paths));
        }
    }

    /// Casella in testa alla lista: tutto in stage, o tutto fuori se lo era già.
    pub(super) fn toggle_stage_all(&self) {
        let Some(root) = self.panel.root.borrow().clone() else { return };
        let (paths, unstage): (Vec<String>, bool) = {
            let changes = self.panel.changes.borrow();
            (changes.iter().flat_map(|file| file.paths.iter().cloned()).collect(), !changes.is_empty() && changes.iter().all(|file| file.staged && !file.unstaged))
        };
        if paths.is_empty() {
            return;
        }
        if unstage {
            self.worker.run(&root, move |git, root| git.unstage(root, &paths));
        } else {
            self.worker.run(&root, move |git, root| git.stage(root, &paths));
        }
    }

    /// Anteprima nella tab Commit: il file in HEAD e la copia di lavoro, affiancati.
    pub(super) fn preview_file(&self, index: usize) {
        let Some(root) = self.panel.root.borrow().clone() else { return };
        let Some((path, relative)) = self.panel.changes.borrow().get(index).map(|file| (file.path.clone(), file.relative.replace('\\', "/"))) else { return };
        let root_text = root.to_string_lossy().into_owned();
        let head = self.worker.now(|git| git.head_content(&root_text, &path)).ok().flatten().map(|file| file.content).unwrap_or_default();
        let current = std::fs::read(&path).map(|bytes| decode(&bytes).content).unwrap_or_default();
        let binary = |text: &str| text.contains('\0');
        let (head, current) = if binary(&head) || binary(&current) { (String::new(), "(file binario)".to_string()) } else { (head, current) };
        self.panel.set_preview(Some(relative), &head, &current, &self.palette, self.settings.borrow().editor.font_size_fraction());
        self.invalidate();
    }

    /// Clic sul marker Git nel gutter: azioni sul blocco cambiato (se c'è) e annotazioni.
    pub(super) fn gutter_menu(&self, line: usize) {
        let Some(path) = self.active_path() else { return };
        let Some(root) = repo_of(&self.repos.borrow(), &path).map(|repo| repo.root.clone()) else { return };
        let head = self.heads.borrow().get(&crate::git::key(&path)).cloned().flatten();
        let text = self.sci.text();
        let hunk = head.as_deref().and_then(|head| hunks::hunk_at(head, &text, line));
        let blame_on = self.docs.borrow().get(self.active.get()).is_some_and(|doc| !doc.blame.is_empty());
        let mut entries = Vec::new();
        if hunk.is_some() {
            entries.extend([(GUTTER_ROLLBACK, "Annulla le modifiche del blocco"), (GUTTER_STAGE, "Metti in stage il blocco"), (GUTTER_DIFF, "Mostra diff"), (0, "")]);
        }
        entries.push((GUTTER_BLAME, if blame_on { "Nascondi annotazioni" } else { "Annota (blame)" }));
        match popup_menu(self.hwnd, &entries) {
            GUTTER_ROLLBACK => {
                let (Some(head), Some(hunk)) = (head, hunk) else { return };
                self.rollback_hunk(&head, &text, &hunk);
            }
            GUTTER_STAGE => self.stage_hunk(&root, &path, &text, line),
            GUTTER_DIFF => self.compare.show_file(&root, &path, self.font.get()),
            GUTTER_BLAME if blame_on => self.set_blame(&path, Vec::new()),
            GUTTER_BLAME => self.worker.blame(&root, &path),
            _ => {}
        }
    }

    /// Riporta il blocco com'era in HEAD, con una modifica sola (annullabile con Ctrl+Z).
    pub(super) fn rollback_hunk(&self, head: &str, text: &str, hunk: &hunks::Hunk) {
        let restored = hunks::rollback(head, text, hunk);
        let line_start = self.sci.call(SCI_POSITIONFROMLINE, hunk.new.start, 0);
        let start = if line_start < 0 { text.len() } else { (line_start as usize).min(text.len()) };
        let common = text.as_bytes().iter().zip(restored.as_bytes()).take(start).take_while(|(a, b)| a == b).count();
        let replacement = &restored.as_bytes()[common..];
        self.sci.call(SCI_SETTARGETRANGE, common, text.len() as isize);
        self.sci.call(SCI_REPLACETARGET, replacement.len(), replacement.as_ptr() as isize);
        self.update_markers();
    }

    /// Mette in stage solo il blocco sotto la riga: l'index prende quel blocco dal testo dell'editor, il file non cambia.
    pub(super) fn stage_hunk(&self, root: &Path, path: &Path, text: &str, line: usize) {
        let (root_text, path_text) = (root.to_string_lossy().into_owned(), path.to_string_lossy().into_owned());
        let index = match self.worker.now(|git| git.index_content(&root_text, &path_text)) {
            Ok(Some(index)) => index,
            Ok(None) => {
                let docs = self.docs.borrow();
                let doc = &docs[self.active.get()];
                TextFile { content: String::new(), encoding: doc.encoding.clone(), bom: doc.bom }
            }
            Err(error) => {
                message_box(self.hwnd, &error, MB_ICONERROR);
                return;
            }
        };
        let Some(hunk) = hunks::hunk_at(&index.content, text, line) else {
            message_box(self.hwnd, "Il blocco è già in stage.", MB_ICONINFORMATION);
            return;
        };
        let staged = TextFile { content: hunks::apply(&index.content, text, &hunk), ..index };
        self.worker.run(root, move |git, root| git.stage_content(root, &path_text, &staged));
    }

    /// Annotazioni del file nel margine; con un elenco vuoto le toglie.
    pub(super) fn set_blame(&self, file: &Path, lines: Vec<BlameLine>) {
        let Some(index) = self.docs.borrow().iter().position(|doc| doc.path.as_deref() == Some(file)) else { return };
        let empty = lines.is_empty();
        self.docs.borrow_mut()[index].blame = lines;
        if index != self.active.get() {
            return;
        }
        self.sci.call(SCI_MARGINTEXTCLEARALL, 0, 0);
        if !empty {
            let docs = self.docs.borrow();
            for (line, entry) in docs[index].blame.iter().enumerate() {
                self.sci.call_str(SCI_MARGINSETTEXT, line, &blame_label(entry));
                self.sci.call(SCI_MARGINSETSTYLE, line, STYLE_LINENUMBER as isize);
            }
        }
        self.show_blame_margin();
    }

    /// Larghezza del margine delle annotazioni per la tab attiva: zero se spente.
    pub(super) fn show_blame_margin(&self) {
        let width = {
            let docs = self.docs.borrow();
            let longest = docs.get(self.active.get()).and_then(|doc| doc.blame.iter().map(blame_label).max_by_key(|label| label.chars().count()));
            longest.map_or(0, |label| self.sci.call_str(SCI_TEXTWIDTH, STYLE_LINENUMBER, &label) + self.scale(12) as isize)
        };
        self.sci.call(SCI_SETMARGINWIDTHN, BLAME_MARGIN, width);
    }

    /// Clic su un'annotazione: le modifiche del commit di quella riga.
    pub(super) fn open_blame_commit(&self, line: usize) {
        let Some(path) = self.active_path() else { return };
        let Some(root) = repo_of(&self.repos.borrow(), &path).map(|repo| repo.root.clone()) else { return };
        let entry = self.docs.borrow().get(self.active.get()).and_then(|doc| doc.blame.get(line).cloned());
        if let Some(entry) = entry.filter(|entry| entry.hash.bytes().any(|byte| byte != b'0')) {
            self.compare.show_commit(&root, &entry.hash, &entry.summary, self.font.get());
        }
    }

    pub(super) fn conflicted(&self, index: usize) -> bool {
        self.panel.changes.borrow().get(index).is_some_and(|file| file.status == FileStatus::Conflict)
    }

    pub(super) fn open_change(&self, index: usize) {
        let path = self.panel.changes.borrow().get(index).map(|file| PathBuf::from(&file.path));
        if let Some(path) = path.filter(|path| path.is_file()) {
            self.open(&path);
        }
    }

    /// Diff del file rispetto a HEAD, o merge a 3 vie se è in conflitto.
    pub(super) fn show_file_diff(&self, index: usize) {
        let Some(root) = self.panel.root.borrow().clone() else { return };
        let Some(path) = self.panel.changes.borrow().get(index).map(|file| PathBuf::from(&file.path)) else { return };
        if self.conflicted(index) {
            self.compare.show_merge(&root, &path, self.font.get());
        } else {
            self.compare.show_file(&root, &path, self.font.get());
        }
    }

    pub(super) fn show_commit_changes(&self, index: usize) {
        let Some(root) = self.panel.root.borrow().clone() else { return };
        let Some((hash, subject)) = self.panel.commits.borrow().get(index).map(|commit| (commit.hash.clone(), commit.subject.clone())) else { return };
        self.compare.show_commit(&root, &hash, &subject, self.font.get());
    }

    /// Ctrl+D col focus nel log (modifiche del commit) o nella lista del Commit (diff del file).
    pub(super) fn show_diff(&self, focus: HWND) {
        if focus == self.panel.log.hwnd {
            if let Some(index) = self.panel.log.selected() {
                self.show_commit_changes(index);
            }
        } else if let Some(index) = self.panel.files.selected() {
            self.show_file_diff(index);
        }
    }

    pub(super) fn file_menu(&self, index: usize) {
        let diff = if self.conflicted(index) { "Risolvi conflitti…" } else { "Mostra diff\tCtrl+D" };
        let mut items = vec![(FILE_DIFF, diff), (FILE_OPEN, "Apri nell'editor")];
        if self.can_rollback(index) {
            items.push((FILE_ROLLBACK, "Rollback…	Ctrl+Alt+Z"));
        }
        match popup_menu(self.hwnd, &items) {
            FILE_DIFF => self.show_file_diff(index),
            FILE_OPEN => self.open_change(index),
            FILE_ROLLBACK => self.rollback_file(index),
            _ => {}
        }
    }

    /// I file non tracciati non hanno niente da ripristinare; quelli in conflitto si risolvono.
    pub(super) fn can_rollback(&self, index: usize) -> bool {
        self.panel.changes.borrow().get(index).is_some_and(|file| !matches!(file.status, FileStatus::Untracked | FileStatus::Conflict))
    }

    /// Rollback di un file della tab Commit, come in IntelliJ: torna come in HEAD; uno solo aggiunto esce da Git e resta su disco.
    pub(super) fn rollback_file(&self, index: usize) {
        if !self.can_rollback(index) {
            return;
        }
        let Some(root) = self.panel.root.borrow().clone() else { return };
        let Some((paths, relative, added)) = self.panel.changes.borrow().get(index).map(|file| (file.paths.clone(), file.relative.clone(), file.status == FileStatus::Added)) else { return };
        let question = if added { format!("Togliere \"{relative}\" da Git? Il file resta su disco, non tracciato.") } else { format!("Annullare tutte le modifiche a \"{relative}\", anche quelle in stage? Non si possono recuperare.") };
        if message_box(self.hwnd, &question, MB_YESNO | MB_ICONWARNING) != IDYES {
            return;
        }
        self.worker.run(&root, move |git, root| git.rollback(root, &paths));
    }
}
