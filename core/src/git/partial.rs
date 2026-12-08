//! Staging parziale: il frontend calcola il nuovo contenuto dell'index (index + solo i hunk scelti)
//! e qui lo si scrive senza toccare il working tree.

use std::path::Path;

use super::runner::{repo_relative, Git};
use crate::text::{encode, TextFile};

const DEFAULT_MODE: &str = "100644";

impl Git {
    /// Contenuto del file nell'index (`None` se il file non è tracciato).
    pub fn index_content(&self, root: &str, path: &str) -> Result<Option<TextFile>, String> {
        self.show(root, &format!(":{}", repo_relative(Path::new(root), path)?))
    }

    /// Scrive `file` come versione in stage di `path`, nella sua codifica. `--path` applica i filtri (autocrlf, attributes).
    pub fn stage_content(&self, root: &str, path: &str, file: &TextFile) -> Result<(), String> {
        let cwd = Path::new(root);
        let relative = repo_relative(cwd, path)?;
        let path_arg = format!("--path={relative}");
        let bytes = encode(&file.content, &file.encoding, file.bom)?;
        let hashed = self.run_with_input(cwd, &["hash-object", "-w", &path_arg, "--stdin"], Some(&bytes), false)?;
        if !hashed.success {
            return Err(hashed.stderr.trim().to_owned());
        }
        let hash = hashed.text().trim().to_owned();

        let listed = self.text(cwd, &["ls-files", "-s", "--", &relative], true)?;
        let mode = listed.split_whitespace().next().unwrap_or(DEFAULT_MODE).to_owned();
        let cacheinfo = format!("{mode},{hash},{relative}");
        self.text(cwd, &["update-index", "--add", "--cacheinfo", &cacheinfo], false).map(drop)
    }
}

#[cfg(test)]
mod tests {
    use super::super::parse::FileStatus;
    use super::super::testing::{commit_file, git, status_of, write, Sandbox};
    use super::*;

    fn utf8(content: &str) -> TextFile {
        TextFile { content: content.into(), encoding: "UTF-8".into(), bom: false }
    }

    fn index_text(git: &Git, root: &str, file: &str) -> Option<String> {
        git.index_content(root, file).unwrap().map(|file| file.content)
    }

    #[test]
    fn stages_only_the_given_content_leaving_the_working_tree_alone() {
        let sandbox = Sandbox::new("partial");
        let root = sandbox.repo("repo");
        let git = git();
        let file = commit_file(&git, &root, "a.txt", "uno\ndue\ntre\n", "base");
        write(&root, "a.txt", "UNO\ndue\nTRE\n");

        git.stage_content(&root, &file, &utf8("UNO\ndue\ntre\n")).unwrap();

        assert_eq!(index_text(&git, &root, &file).as_deref(), Some("UNO\ndue\ntre\n"));
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "UNO\ndue\nTRE\n");
        assert_eq!(status_of(&git, &root, &file), Some((FileStatus::Modified, true, true)));
    }

    #[test]
    fn keeps_the_bom_and_the_legacy_encoding_of_the_index() {
        let sandbox = Sandbox::new("partial-encoding");
        let root = sandbox.repo("repo");
        let git = git();
        let file = std::path::Path::new(&root).join("a.txt").to_string_lossy().into_owned();
        std::fs::write(&file, b"\xEF\xBB\xBFperch\xC3\xA9\n").unwrap();
        git.stage(&root, std::slice::from_ref(&file)).unwrap();
        git.commit(&root, "base").unwrap();

        let mut index = git.index_content(&root, &file).unwrap().unwrap();
        index.content = "perché no\n".into();
        git.stage_content(&root, &file, &index).unwrap();

        let staged = git.run(Path::new(&root), &["cat-file", "-p", ":a.txt"], false).unwrap().stdout;
        assert_eq!(staged, "\u{feff}perché no\n".as_bytes());
    }

    #[test]
    fn applies_autocrlf_when_staging_content() {
        let sandbox = Sandbox::new("partial-crlf");
        let root = sandbox.repo("repo");
        let git = git();
        git.text(Path::new(&root), &["config", "core.autocrlf", "true"], false).unwrap();
        let file = commit_file(&git, &root, "a.txt", "a\r\nb\r\n", "base");

        git.stage_content(&root, &file, &utf8("A\r\nb\r\n")).unwrap();
        let staged = git.text(Path::new(&root), &["cat-file", "-p", ":a.txt"], false).unwrap();
        assert_eq!(staged, "A\nb\n", "l'index riceve LF come con git add");
    }

    #[test]
    fn stages_a_new_file_and_reports_untracked_as_missing_from_index() {
        let sandbox = Sandbox::new("partial-new");
        let root = sandbox.repo("repo");
        let git = git();
        let file = write(&root, "nuovo.txt", "x\ny\n");
        assert_eq!(index_text(&git, &root, &file), None);

        git.stage_content(&root, &file, &utf8("x\n")).unwrap();
        assert_eq!(index_text(&git, &root, &file).as_deref(), Some("x\n"));
        assert_eq!(status_of(&git, &root, &file), Some((FileStatus::Added, true, true)));
    }
}
