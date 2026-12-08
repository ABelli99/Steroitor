use std::fs::{self, OpenOptions};
use std::path::{Path, PathBuf};

const MAX_INDEXED_FILES: usize = 100_000;
const MAX_SEARCH_MATCHES: usize = 200;
const MAX_SEARCHED_FILE_BYTES: u64 = 2 * 1024 * 1024;
const FORBIDDEN_NAME_CHARS: &[char] = &['/', '\\', ':', '*', '?', '"', '<', '>', '|'];

pub struct Entry {
    pub name: String,
    pub path: String,
    pub is_dir: bool,
}

fn is_dir_entry(entry: &fs::DirEntry) -> bool {
    entry
        .file_type()
        .map(|kind| kind.is_dir() || (kind.is_symlink() && entry.path().is_dir()))
        .unwrap_or(false)
}

fn validate_name(name: &str) -> Result<&str, String> {
    let name = name.trim();
    if name.is_empty() || name == "." || name == ".." || name.contains(FORBIDDEN_NAME_CHARS) {
        return Err(format!("Nome non valido: \"{name}\""));
    }
    Ok(name)
}

fn child_path(parent: &str, name: &str) -> Result<PathBuf, String> {
    let path = Path::new(parent).join(validate_name(name)?);
    if path.exists() {
        return Err(format!("Esiste già: {}", path.display()));
    }
    Ok(path)
}

fn display(path: PathBuf) -> String {
    path.to_string_lossy().into_owned()
}

pub fn list_dir(path: String) -> Result<Vec<Entry>, String> {
    let mut entries: Vec<Entry> = fs::read_dir(&path)
        .map_err(|e| format!("Impossibile leggere {path}: {e}"))?
        .filter_map(Result::ok)
        .filter(|entry| entry.file_name() != ".git")
        .map(|entry| Entry {
            is_dir: is_dir_entry(&entry),
            name: entry.file_name().to_string_lossy().into_owned(),
            path: display(entry.path()),
        })
        .collect();
    entries.sort_by(|a, b| b.is_dir.cmp(&a.is_dir).then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase())));
    Ok(entries)
}

/// Tutti i file del progetto rispettando .gitignore, per Quick Open.
pub fn list_files(root: String) -> Vec<String> {
    walk_files(&root).take(MAX_INDEXED_FILES).map(display).collect()
}

#[derive(Debug, PartialEq)]
pub struct LineMatch {
    pub path: String,
    pub line: usize,
    pub text: String,
}

fn walk_files(root: &str) -> impl Iterator<Item = PathBuf> {
    ignore::WalkBuilder::new(root)
        .hidden(false)
        .require_git(false)
        .filter_entry(|entry| entry.file_name() != ".git")
        .build()
        .filter_map(Result::ok)
        .filter(|entry| entry.file_type().is_some_and(|kind| kind.is_file()))
        .map(|entry| entry.into_path())
}

fn search_in(root: &str, needle: &str, extensions: &[String]) -> Vec<LineMatch> {
    let wanted = |path: &Path| {
        let extension = path.extension().and_then(|ext| ext.to_str()).unwrap_or_default();
        extensions.iter().any(|wanted| wanted.eq_ignore_ascii_case(extension))
    };
    let mut matches = Vec::new();
    for path in walk_files(root).take(MAX_INDEXED_FILES).filter(|path| wanted(path)) {
        if fs::metadata(&path).map_or(true, |meta| meta.len() > MAX_SEARCHED_FILE_BYTES) {
            continue;
        }
        let Ok(bytes) = fs::read(&path) else { continue };
        let content = String::from_utf8_lossy(&bytes);
        for (index, text) in content.lines().enumerate().filter(|(_, text)| text.contains(needle)) {
            matches.push(LineMatch { path: display(path.clone()), line: index + 1, text: text.to_string() });
            if matches.len() == MAX_SEARCH_MATCHES {
                return matches;
            }
        }
    }
    matches
}

/// Righe che contengono `needle` nei file del progetto con le estensioni date (per il "vai alla dichiarazione").
pub fn search_files(root: String, needle: String, extensions: Vec<String>) -> Vec<LineMatch> {
    search_in(&root, &needle, &extensions)
}

pub fn create_file(parent: String, name: String) -> Result<String, String> {
    let path = child_path(&parent, &name)?;
    OpenOptions::new().write(true).create_new(true).open(&path).map_err(|e| e.to_string())?;
    Ok(display(path))
}

pub fn create_dir(parent: String, name: String) -> Result<String, String> {
    let path = child_path(&parent, &name)?;
    fs::create_dir(&path).map_err(|e| e.to_string())?;
    Ok(display(path))
}

pub fn rename_path(path: String, new_name: String) -> Result<String, String> {
    let source = PathBuf::from(&path);
    let parent = source.parent().ok_or("Impossibile rinominare la radice")?;
    let target = parent.join(validate_name(&new_name)?);
    let only_case_changes = target.to_string_lossy().to_lowercase() == path.to_lowercase();
    if target.exists() && !only_case_changes {
        return Err(format!("Esiste già: {}", target.display()));
    }
    fs::rename(&source, &target).map_err(|e| e.to_string())?;
    Ok(display(target))
}

/// Scrive in un file temporaneo accanto e lo rinomina sopra `file`: un'interruzione non lascia il file a metà.
/// shortcut: un symlink viene sostituito da un file normale; se servisse, risolverlo prima con `canonicalize`.
pub fn write_atomic(file: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let mut name = file.file_name().unwrap_or_default().to_os_string();
    name.push(".steroitor-tmp");
    let temporary = file.with_file_name(name);
    fs::write(&temporary, bytes)?;
    fs::rename(&temporary, file).inspect_err(|_| {
        let _ = fs::remove_file(&temporary);
    })
}

pub fn delete_to_trash(path: String) -> Result<(), String> {
    trash::delete(&path).map_err(|e| format!("Impossibile eliminare {path}: {e}"))
}

pub fn reveal_in_os(path: String) -> Result<(), String> {
    use std::os::windows::process::CommandExt;
    let mut command = std::process::Command::new("explorer");
    command.raw_arg(format!("/select,\"{path}\""));
    command.spawn().map(|_| ()).map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn creates_and_renames_without_overwriting() {
        let base = std::env::temp_dir().join(format!("steroitor-fs-{}", std::process::id()));
        fs::create_dir_all(&base).unwrap();
        let parent = base.to_string_lossy().into_owned();

        let file = create_file(parent.clone(), "a.txt".into()).unwrap();
        assert!(create_file(parent.clone(), "a.txt".into()).is_err(), "un file esistente non si ricrea vuoto");
        let dir = create_dir(parent.clone(), "cartella".into()).unwrap();
        assert!(Path::new(&dir).is_dir());

        assert!(rename_path(file.clone(), "cartella".into()).is_err(), "non si rinomina sopra un'altra voce");
        let renamed = rename_path(file, "A.txt".into()).unwrap();
        assert!(renamed.ends_with("A.txt"), "il solo cambio di maiuscole è ammesso");
        let _ = fs::remove_dir_all(base);
    }

    #[test]
    fn rejects_names_that_escape_the_parent() {
        for name in ["", " ", ".", "..", "a/b", "..\\x", "c:x", "a?b"] {
            assert!(validate_name(name).is_err(), "{name:?} dovrebbe essere rifiutato");
        }
        assert_eq!(validate_name("  note.txt ").unwrap(), "note.txt");
    }

    #[test]
    fn atomic_write_replaces_the_file_and_leaves_no_temporary_behind() {
        let base = std::env::temp_dir().join(format!("steroitor-atomic-{}", std::process::id()));
        fs::create_dir_all(&base).unwrap();
        let file = base.join("a.txt");
        fs::write(&file, "vecchio").unwrap();

        write_atomic(&file, b"nuovo").unwrap();

        assert_eq!(fs::read_to_string(&file).unwrap(), "nuovo");
        assert_eq!(fs::read_dir(&base).unwrap().count(), 1);
        let _ = fs::remove_dir_all(base);
    }

    #[test]
    fn searches_only_the_requested_extensions() {
        let base = std::env::temp_dir().join(format!("steroitor-search-{}", std::process::id()));
        fs::create_dir_all(base.join("app")).unwrap();
        fs::write(base.join("app").join("foo.component.ts"), "@Component({
  selector: 'app-foo',
})").unwrap();
        fs::write(base.join("note.md"), "selector: 'app-foo'").unwrap();

        let matches = search_in(base.to_str().unwrap(), "app-foo", &["ts".to_string()]);
        assert_eq!(matches.len(), 1);
        assert_eq!(matches[0].line, 2);
        assert!(matches[0].path.ends_with("foo.component.ts"));
        let _ = fs::remove_dir_all(base);
    }
}
