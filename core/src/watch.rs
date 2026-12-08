use crate::repos::find_repos;
use ignore::gitignore::{Gitignore, GitignoreBuilder};
use notify_debouncer_mini::notify::{RecommendedWatcher, RecursiveMode};
use notify_debouncer_mini::{new_debouncer, DebounceEventResult, Debouncer};
use std::cell::RefCell;
use std::collections::{BTreeSet, HashMap, HashSet};
use std::path::{Component, Path, PathBuf};
use std::sync::{Arc, Mutex, Weak};
use std::time::Duration;

const DEBOUNCE: Duration = Duration::from_millis(200);
const ALWAYS_SKIPPED: &[&str] = &[".git", "node_modules"];

pub struct ChangeFilter {
    pub root: PathBuf,
    /// Il .gitignore di ogni cartella già incontrata (None se non ne ha), letto la prima volta che serve.
    gitignores: RefCell<HashMap<PathBuf, Option<Gitignore>>>,
    /// Metadati dei submodule e dei worktree (il loro `.git` è un file che punta altrove) → repository.
    linked: Vec<(PathBuf, PathBuf)>,
}

fn gitignore_in(dir: &Path) -> Option<Gitignore> {
    let file = dir.join(".gitignore");
    if !file.is_file() {
        return None;
    }
    let mut builder = GitignoreBuilder::new(dir);
    builder.add(file);
    builder.build().ok()
}

/// La cartella dei metadati di un submodule o di un worktree: il loro `.git` è un file `gitdir: <percorso>`.
pub fn linked_git_dir(repo: &Path) -> Option<PathBuf> {
    let text = std::fs::read_to_string(repo.join(".git")).ok()?;
    let target = text.trim().strip_prefix("gitdir:")?.trim();
    Some(normalize(&repo.join(target)))
}

/// Toglie `.` e `..` senza toccare il disco: i percorsi degli eventi del watcher non sono canonici.
fn normalize(path: &Path) -> PathBuf {
    path.components().fold(PathBuf::new(), |mut normal, part| {
        match part {
            Component::CurDir => {}
            Component::ParentDir => {
                normal.pop();
            }
            part => normal.push(part),
        }
        normal
    })
}

/// Un cambio dentro i metadati Git che tocca branch, index o refs (non oggetti, log, lock o submodule).
fn is_relevant_metadata(inside: &Path, path: &Path) -> bool {
    let is_lock = path.extension().is_some_and(|extension| extension == "lock");
    !is_lock && !["objects", "logs", "modules"].iter().any(|skip| inside.starts_with(skip))
}

impl ChangeFilter {
    pub fn new(root: &Path) -> Self {
        let linked = find_repos(root).into_iter().filter_map(|repo| linked_git_dir(&repo).map(|dir| (dir, repo))).collect();
        Self { root: root.to_path_buf(), gitignores: RefCell::default(), linked }
    }

    pub fn is_relevant(&self, path: &Path) -> bool {
        let Ok(relative) = path.strip_prefix(&self.root) else { return false };
        if relative.as_os_str().is_empty() {
            return false;
        }
        if relative.components().any(|part| ALWAYS_SKIPPED.iter().any(|skip| part.as_os_str() == *skip)) {
            return false;
        }
        let is_dir = path.is_dir();
        let mut gitignores = self.gitignores.borrow_mut();
        let mut dirs = path.ancestors().skip(1).take_while(|dir| dir.starts_with(&self.root));
        !dirs.any(|dir| {
            let gitignore = gitignores.entry(dir.to_path_buf()).or_insert_with(|| gitignore_in(dir));
            gitignore.as_ref().is_some_and(|gitignore| gitignore.matched_path_or_any_parents(path, is_dir).is_ignore())
        })
    }

    /// Un .gitignore cambiato si rilegge al prossimo uso.
    pub fn forget(&self, gitignore: &Path) {
        if let Some(dir) = gitignore.parent() {
            self.gitignores.borrow_mut().remove(dir);
        }
    }

    /// Repository i cui metadati Git sono cambiati: anche submodule e worktree, che li tengono altrove.
    pub fn changed_repo(&self, path: &Path) -> Option<PathBuf> {
        let linked = self.linked.iter().find_map(|(dir, repo)| path.strip_prefix(dir).ok().map(|inside| (inside, repo)));
        if let Some((inside, repo)) = linked {
            return is_relevant_metadata(inside, path).then(|| repo.clone());
        }
        changed_repo(&self.root, path)
    }

    /// Cartelle dei metadati collegati fuori da `root`, da osservare a parte.
    fn outside_dirs(&self) -> Vec<PathBuf> {
        self.linked.iter().map(|(dir, _)| dir.clone()).filter(|dir| !dir.starts_with(&self.root)).collect()
    }
}

/// Repository di `path` se il cambio è dentro un suo .git e altera branch, index o refs (esclusi oggetti, log e lock).
/// Il .git può stare a qualsiasi livello: una cartella può contenere più repository.
pub fn changed_repo(root: &Path, path: &Path) -> Option<PathBuf> {
    let relative = path.strip_prefix(root).ok()?;
    let parts: Vec<_> = relative.components().collect();
    let git_at = parts.iter().position(|part| part.as_os_str() == ".git")?;
    let inside: PathBuf = parts[git_at + 1..].iter().collect();
    is_relevant_metadata(&inside, path).then(|| parts[..git_at].iter().fold(root.to_path_buf(), |repo, part| repo.join(part)))
}

/// Directory il cui contenuto è cambiato: il frontend ricarica solo quelle già aperte.
pub fn changed_dirs(filter: &ChangeFilter, paths: impl Iterator<Item = PathBuf>) -> Vec<String> {
    paths
        .filter(|path| filter.is_relevant(path))
        .filter_map(|path| path.parent().map(Path::to_path_buf))
        .collect::<BTreeSet<_>>()
        .into_iter()
        .map(|dir| dir.to_string_lossy().into_owned())
        .collect()
}

/// Un .gitignore cambiato o un repository nuovo (clonato o inizializzato dopo l'apertura) cambiano cosa ignorare.
fn changes_the_filter(path: &Path) -> bool {
    path.file_name().is_some_and(|name| name == ".gitignore" || name == ".git")
}

type Shared = Arc<Mutex<Option<Debouncer<RecommendedWatcher>>>>;

/// Osservazione attiva di una cartella: finché esiste, i cambi arrivano a `on_change`.
pub struct Watch {
    _debouncer: Shared,
}

/// Osserva anche le cartelle dei metadati fuori da `root` (worktree), quelle già note e quelle nate dopo.
/// Un worktree con i metadati spariti non deve impedire di osservare il resto.
fn watch_outside(slot: &Weak<Mutex<Option<Debouncer<RecommendedWatcher>>>>, dirs: Vec<PathBuf>) {
    let Some(slot) = slot.upgrade() else { return };
    let Ok(mut debouncer) = slot.lock() else { return };
    let Some(debouncer) = debouncer.as_mut() else { return };
    for dir in dirs {
        let _ = debouncer.watcher().watch(&dir, RecursiveMode::Recursive);
    }
}

/// Cambi sotto `root`, a gruppi: i repository con metadati Git cambiati e le directory il cui contenuto è cambiato.
pub fn watch(root: &Path, on_change: impl Fn(Vec<PathBuf>, Vec<String>) + Send + 'static) -> Result<Watch, String> {
    let mut filter = ChangeFilter::new(root);
    let mut watched: HashSet<PathBuf> = filter.outside_dirs().into_iter().collect();
    let initial: Vec<PathBuf> = watched.iter().cloned().collect();
    let shared: Shared = Arc::default();
    // Debole: il debouncer possiede questa closure, un riferimento forte non lo lascerebbe mai chiudere.
    let slot = Arc::downgrade(&shared);
    let mut debouncer = new_debouncer(DEBOUNCE, move |result: DebounceEventResult| {
        let Ok(events) = result else { return };
        if events.iter().any(|event| event.path.file_name().is_some_and(|name| name == ".git")) {
            filter = ChangeFilter::new(&filter.root);
            watch_outside(&slot, filter.outside_dirs().into_iter().filter(|dir| watched.insert(dir.clone())).collect());
        }
        events.iter().filter(|event| changes_the_filter(&event.path)).for_each(|event| filter.forget(&event.path));
        let repos: BTreeSet<PathBuf> = events.iter().filter_map(|event| filter.changed_repo(&event.path)).collect();
        let dirs = changed_dirs(&filter, events.into_iter().map(|event| event.path));
        if !repos.is_empty() || !dirs.is_empty() {
            on_change(repos.into_iter().collect(), dirs);
        }
    })
    .map_err(|e| e.to_string())?;
    debouncer.watcher().watch(root, RecursiveMode::Recursive).map_err(|e| e.to_string())?;
    *shared.lock().map_err(|e| e.to_string())? = Some(debouncer);
    watch_outside(&Arc::downgrade(&shared), initial);
    Ok(Watch { _debouncer: shared })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn skips_git_internals_dependencies_and_ignored_paths() {
        let root = std::env::temp_dir().join("steroitor-watcher-test");
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(root.join(".gitignore"), "target/\n*.log\n").unwrap();
        let filter = ChangeFilter::new(&root);

        assert!(filter.is_relevant(&root.join("src").join("main.rs")));
        assert!(!filter.is_relevant(&root.join(".git").join("index")));
        assert!(!filter.is_relevant(&root.join("web").join("node_modules").join("x.js")));
        assert!(!filter.is_relevant(&root.join("target").join("debug").join("app.exe")));
        assert!(!filter.is_relevant(&root.join("build.log")));
        assert!(!filter.is_relevant(Path::new("C:\\elsewhere\\file.txt")));
    }

    #[test]
    fn applies_the_gitignore_of_each_nested_repository_only_inside_it() {
        let root = std::env::temp_dir().join("steroitor-watcher-nested");
        let fe = root.join("gipso-fe");
        std::fs::create_dir_all(fe.join(".git")).unwrap();
        std::fs::write(fe.join(".gitignore"), "dist/
").unwrap();
        let filter = ChangeFilter::new(&root);

        assert!(!filter.is_relevant(&fe.join("dist").join("main.js")));
        assert!(filter.is_relevant(&fe.join("src").join("main.ts")));
        assert!(filter.is_relevant(&root.join("dist").join("notes.txt")));
    }

    fn sandbox(name: &str) -> PathBuf {
        let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
        let dir = std::env::temp_dir().join(format!("steroitor-watcher-{name}-{nanos}"));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn applies_the_gitignore_of_a_subfolder_below_it() {
        let root = sandbox("subfolder");
        std::fs::create_dir_all(root.join("web")).unwrap();
        std::fs::write(root.join("web").join(".gitignore"), "dist/\n").unwrap();
        let filter = ChangeFilter::new(&root);

        assert!(!filter.is_relevant(&root.join("web").join("dist").join("main.js")));
        assert!(filter.is_relevant(&root.join("dist").join("notes.txt")));
    }

    #[test]
    fn a_gitignore_written_after_opening_applies_once_reported() {
        let root = sandbox("late-gitignore");
        let filter = ChangeFilter::new(&root);
        let built = root.join("out").join("a.js");
        assert!(filter.is_relevant(&built));

        std::fs::write(root.join(".gitignore"), "out/\n").unwrap();
        filter.forget(&root.join(".gitignore"));

        assert!(!filter.is_relevant(&built));
    }

    #[test]
    fn follows_the_gitdir_of_submodules_and_worktrees() {
        let root = sandbox("linked");
        let sub = root.join("lib");
        std::fs::create_dir_all(root.join(".git").join("modules").join("lib")).unwrap();
        std::fs::create_dir_all(&sub).unwrap();
        std::fs::write(sub.join(".git"), "gitdir: ../.git/modules/lib\n").unwrap();
        let filter = ChangeFilter::new(&root);

        let index = root.join(".git").join("modules").join("lib").join("index");
        assert_eq!(filter.changed_repo(&index), Some(sub.clone()));
        assert_eq!(filter.changed_repo(&root.join(".git").join("modules").join("lib").join("objects").join("ab")), None);
        assert_eq!(filter.changed_repo(&root.join(".git").join("HEAD")), Some(root.clone()));
        assert_eq!(linked_git_dir(&root), None, "una .git cartella non è un collegamento");
    }

    #[test]
    fn a_new_gitignore_or_repository_rebuilds_the_filter() {
        assert!(changes_the_filter(Path::new(r"C:\p\web\.gitignore")));
        assert!(changes_the_filter(Path::new(r"C:\p\nuovo\.git")));
        assert!(!changes_the_filter(Path::new(r"C:\p\src\main.rs")));
    }

    #[test]
    fn detects_relevant_git_metadata_changes() {
        let root = Path::new("C:\\repo");
        let git = root.join(".git");
        assert_eq!(changed_repo(root, &git.join("HEAD")), Some(root.to_path_buf()));
        assert_eq!(changed_repo(root, &git.join("index")), Some(root.to_path_buf()));
        assert_eq!(changed_repo(root, &git.join("refs").join("heads").join("main")), Some(root.to_path_buf()));
        assert_eq!(changed_repo(root, &git.join("index.lock")), None);
        assert_eq!(changed_repo(root, &git.join("objects").join("ab").join("cdef")), None);
        assert_eq!(changed_repo(root, &root.join("src").join("HEAD")), None);
    }

    #[test]
    fn tells_apart_nested_repositories() {
        let root = Path::new("C:\\gipso");
        let fe = root.join("gipso-fe");
        let be = root.join("gipso-be");
        assert_eq!(changed_repo(root, &fe.join(".git").join("HEAD")), Some(fe));
        assert_eq!(changed_repo(root, &be.join(".git").join("refs").join("heads").join("dev")), Some(be.clone()));
        assert_eq!(changed_repo(root, &be.join("src").join("main.ts")), None);
    }

    #[test]
    fn reports_each_parent_directory_once() {
        let root = std::env::temp_dir().join("steroitor-watcher-dedupe");
        let filter = ChangeFilter::new(&root);
        let src = root.join("src");
        let dirs = changed_dirs(&filter, [src.join("a.rs"), src.join("b.rs"), root.join("README.md")].into_iter());
        assert_eq!(dirs, vec![root.to_string_lossy().into_owned(), src.to_string_lossy().into_owned()]);
    }

    #[test]
    fn a_worktree_created_after_opening_reports_its_commits() {
        let git = |dir: &Path, args: &[&str]| {
            let output = std::process::Command::new("git").args(["-c", "user.name=T", "-c", "user.email=t@t", "-c", "commit.gpgsign=false"]).args(args).current_dir(dir).output().unwrap();
            assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
        };
        let base = sandbox("worktree");
        let (main, root) = (base.join("main"), base.join("aperta"));
        std::fs::create_dir_all(&main).unwrap();
        std::fs::create_dir_all(&root).unwrap();
        git(&main, &["init", "-q", "-b", "main"]);
        git(&main, &["commit", "-q", "--allow-empty", "-m", "init"]);
        let (sender, receiver) = std::sync::mpsc::channel();
        let _watch = watch(&root, move |repos, _| repos.into_iter().for_each(|repo| sender.send(repo).unwrap())).unwrap();

        let worktree = root.join("wt");
        git(&main, &["worktree", "add", "-q", "-b", "wt", &worktree.to_string_lossy()]);
        std::thread::sleep(Duration::from_millis(600));
        while receiver.try_recv().is_ok() {}
        git(&worktree, &["commit", "-q", "--allow-empty", "-m", "dal worktree"]);

        let reported = std::iter::from_fn(|| receiver.recv_timeout(Duration::from_secs(5)).ok()).find(|repo| *repo == worktree);
        assert_eq!(reported, Some(worktree));
    }
}
