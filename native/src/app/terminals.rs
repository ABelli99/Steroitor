//! Terminali del pannello inferiore e configurazioni di avvio.
use super::*;

impl App {
    /// Ctrl+T fuori dai pannelli Git: un nuovo terminale nella cartella del progetto, con il focus.
    pub(super) fn new_terminal(&self) {
        let shell = self.settings.borrow().terminal_shell.clone();
        self.new_terminal_with(&shell);
    }

    /// Menu della freccia accanto a "+ Terminale", come nella 1.x: una shell nuova o quella predefinita.
    pub(super) fn shell_menu(&self) {
        let shells = steroitor_core::shells::detect();
        let current = self.settings.borrow().terminal_shell.clone();
        let mark = |on: bool| if on { "● " } else { "   " };
        let news: Vec<String> = shells.iter().map(|shell| format!("Nuovo {}", shell.name)).collect();
        let defaults: Vec<String> = std::iter::once(format!("{}Predefinita: Automatica", mark(current.is_empty()))).chain(shells.iter().map(|shell| format!("{}Predefinita: {}", mark(shell.id == current), shell.name))).collect();
        let mut entries: Vec<(usize, &str)> = news.iter().enumerate().map(|(index, label)| (SHELL_NEW + index, label.as_str())).collect();
        entries.push((0, ""));
        entries.extend(defaults.iter().enumerate().map(|(index, label)| (SHELL_DEFAULT + index, label.as_str())));
        match popup_menu(self.hwnd, &entries) {
            id if (SHELL_NEW..SHELL_DEFAULT).contains(&id) => {
                if let Some(shell) = shells.get(id - SHELL_NEW) {
                    self.new_terminal_with(&shell.id);
                }
            }
            id if id >= SHELL_DEFAULT => {
                let mut settings = self.settings.borrow().clone();
                settings.terminal_shell = if id == SHELL_DEFAULT { String::new() } else { shells.get(id - SHELL_DEFAULT - 1).map_or_else(String::new, |shell| shell.id.clone()) };
                settings.save();
                *self.settings.borrow_mut() = settings;
            }
            _ => {}
        }
    }

    pub(super) fn new_terminal_with(&self, shell: &str) {
        let cwd = self.explorer.root().or_else(|| self.active_repo_root());
        self.open_terminal(shell, cwd.as_deref(), None);
    }

    /// Un terminale nuovo, in primo piano; con `run` (titolo, comando) porta il nome della configurazione e la esegue.
    pub(super) fn open_terminal(&self, shell: &str, cwd: Option<&Path>, run: Option<(&str, &str)>) {
        let shell = match steroitor_core::shells::resolve(Some(shell.to_string()).filter(|id| !id.is_empty()).as_deref()) {
            Ok(shell) => shell,
            Err(error) => {
                message_box(self.hwnd, &error, MB_ICONERROR);
                return;
            }
        };
        let id = self.panel.next_terminal.get();
        self.panel.next_terminal.set(id + 1);
        // SAFETY: istanza del modulo che ha creato la finestra principale.
        let instance = unsafe { GetWindowLongPtrW(self.hwnd, GWLP_HINSTANCE) } as HINSTANCE;
        match Terminal::open(self.hwnd, instance, &self.palette, id, &shell, cwd) {
            Ok(mut terminal) => {
                if let Some((title, command)) = run {
                    terminal.title = title.to_string();
                    terminal.type_command(command);
                }
                self.panel.terminals.borrow_mut().push(terminal);
            }
            Err(error) => {
                message_box(self.hwnd, &error, MB_ICONERROR);
                return;
            }
        }
        self.panel.view.set(Some(id));
        self.show_panel(Tab::Console);
    }

    /// Menu del pulsante "▶ Esegui": le configurazioni del progetto, poi aggiungi, modifica e rimuovi.
    pub(super) fn run_menu(&self) {
        let Some(root) = self.explorer.root() else {
            message_box(self.hwnd, "Apri una cartella per configurare i comandi da eseguire.", MB_ICONINFORMATION);
            return;
        };
        let mut configs = run::load(&root);
        let labels: Vec<String> = configs.iter().map(|config| format!("▶  {}", config.name)).collect();
        let mut entries: Vec<(usize, &str)> = labels.iter().enumerate().map(|(index, label)| (RUN_CONFIG + index, label.as_str())).collect();
        if !entries.is_empty() {
            entries.push((0, ""));
        }
        entries.push((RUN_ADD, "Aggiungi configurazione…"));
        if !configs.is_empty() {
            entries.extend([(RUN_EDIT, "Modifica configurazione…"), (RUN_REMOVE, "Rimuovi configurazione…")]);
        }
        match popup_menu(self.hwnd, &entries) {
            RUN_ADD => {
                if let Some(config) = self.ask_run_config(&root, None) {
                    configs.push(config);
                    run::save(&root, &configs);
                }
            }
            RUN_EDIT => {
                let Some(index) = self.pick_run_config(&configs) else { return };
                if let Some(config) = self.ask_run_config(&root, Some(&configs[index])) {
                    configs[index] = config;
                    run::save(&root, &configs);
                }
            }
            RUN_REMOVE => {
                let Some(index) = self.pick_run_config(&configs) else { return };
                configs.remove(index);
                run::save(&root, &configs);
            }
            id if id >= RUN_CONFIG => {
                if let Some(config) = configs.get(id - RUN_CONFIG) {
                    self.start_run_config(&root, config);
                }
            }
            _ => {}
        }
    }

    pub(super) fn pick_run_config(&self, configs: &[run::RunConfig]) -> Option<usize> {
        let entries: Vec<(usize, &str)> = configs.iter().enumerate().map(|(index, config)| (index + 1, config.name.as_str())).collect();
        popup_menu(self.hwnd, &entries).checked_sub(1)
    }

    /// Cartella, comando e nome, partendo da `current` o da quello che suggerisce la cartella.
    pub(super) fn ask_run_config(&self, root: &Path, current: Option<&run::RunConfig>) -> Option<run::RunConfig> {
        let ask = |title: &str, label: &str, initial: &str| prompt(self.hwnd, &self.palette, self.font.get(), title, label, initial);
        let folder = ask("Cartella", "Relativa al progetto, es. .\\progetto-fe", current.map_or(".", |config| config.folder.as_str()))?;
        let dir = root.join(&folder);
        if !dir.is_dir() {
            message_box(self.hwnd, &format!("La cartella {} non esiste.", dir.display()), MB_ICONWARNING);
            return None;
        }
        let command = ask("Comando", &format!("Eseguito in un terminale nella cartella {folder}"), current.map_or_else(|| run::suggested_command(&dir), |config| config.command.as_str()))?;
        let name = ask("Nome", "Come compare nel menu ▶ Esegui e nella tab del terminale", &current.map_or_else(|| run::suggested_name(&folder, &command), |config| config.name.clone()))?;
        Some(run::RunConfig { name, folder, command })
    }

    /// Come il Rerun di IntelliJ: il terminale della stessa configurazione si chiude (e con lui il processo) e se ne apre uno nuovo.
    pub(super) fn start_run_config(&self, root: &Path, config: &run::RunConfig) {
        let previous = self.panel.terminals.borrow().iter().find(|terminal| terminal.title == config.name).map(|terminal| terminal.id);
        if let Some(id) = previous {
            self.close_terminal(id);
        }
        let dir = run::folder_of(root, config);
        if !dir.is_dir() {
            message_box(self.hwnd, &format!("La cartella {} non esiste più.", dir.display()), MB_ICONWARNING);
            return;
        }
        // Sempre cmd, come le configurazioni di IntelliJ: Windows PowerShell con la policy predefinita rifiuta npm.ps1 e simili.
        self.open_terminal("cmd", Some(&dir), Some((&config.name, &config.command)));
    }

    pub(super) fn close_terminal(&self, id: u32) {
        let mut terminals = self.panel.terminals.borrow_mut();
        let Some(index) = terminals.iter().position(|terminal| terminal.id == id) else { return };
        terminals.remove(index).close();
        if self.panel.view.get() == Some(id) {
            self.panel.view.set(terminals.get(index.min(terminals.len().saturating_sub(1))).map(|terminal| terminal.id));
        }
        drop(terminals);
        self.show_panel(Tab::Console);
    }

    pub(super) fn on_console_target(&self, target: ConsoleTarget) {
        match target {
            ConsoleTarget::Log => {
                self.panel.view.set(None);
                self.show_panel(Tab::Console);
            }
            ConsoleTarget::Terminal(id) => {
                self.panel.view.set(Some(id));
                self.show_panel(Tab::Console);
            }
            ConsoleTarget::Close(id) => self.close_terminal(id),
            ConsoleTarget::New => self.new_terminal(),
            ConsoleTarget::Shells => self.shell_menu(),
        }
    }

    /// Anche i terminali dei progetti non attivi ricevono output e uscita.
    pub(super) fn with_terminal(&self, id: u32, action: impl FnOnce(&Terminal)) {
        let current = self.panel.terminals.borrow();
        let projects = self.projects.borrow();
        let parked = projects.iter().flatten().flat_map(|parked| parked.panel.terminals.iter());
        if let Some(terminal) = current.iter().chain(parked).find(|terminal| terminal.id == id) {
            action(terminal);
        }
    }
}
