use std::path::Path;

use super::parse::{parse_branches, parse_status, Branch, RepoStatus, BRANCH_FORMAT};
use super::runner::{repo_relative, Git};
use crate::text::{decode, TextFile};

const DEFAULT_REMOTE: &str = "origin";

impl Git {
    pub fn version(&self) -> Result<String, String> {
        self.text(&std::env::temp_dir(), &["--version"], true).map(|v| v.trim().to_owned())
    }

    pub fn status(&self, root: &str) -> Result<RepoStatus, String> {
        let raw = self.text(Path::new(root), &["status", "--porcelain=v2", "--branch", "-z", "--untracked-files=all", "--ignored=matching"], true)?;
        let mut status = parse_status(Path::new(root), &raw);
        status.operation = self.operation(root)?;
        Ok(status)
    }

    pub fn branches(&self, root: &str) -> Result<Vec<Branch>, String> {
        let raw = self.text(Path::new(root), &["for-each-ref", BRANCH_FORMAT, "refs/heads", "refs/remotes"], true)?;
        Ok(parse_branches(&raw))
    }

    pub fn head_content(&self, root: &str, path: &str) -> Result<Option<TextFile>, String> {
        self.show(root, &format!("HEAD:{}", repo_relative(Path::new(root), path)?))
    }

    /// Contenuto di un oggetto (`HEAD:file`, `:file`, `:2:file`); `None` se non esiste.
    pub(crate) fn show(&self, root: &str, spec: &str) -> Result<Option<TextFile>, String> {
        let output = self.run(Path::new(root), &["show", spec], true)?;
        Ok(output.success.then(|| decode(&output.stdout)))
    }


    pub fn stage(&self, root: &str, paths: &[String]) -> Result<(), String> {
        self.on_paths(root, &["add", "-A"], &relative_paths(root, paths)?)
    }

    pub fn unstage(&self, root: &str, paths: &[String]) -> Result<(), String> {
        let relative = relative_paths(root, paths)?;
        if self.has_head(root)? {
            return self.on_paths(root, &["restore", "--staged"], &relative);
        }
        self.on_paths(root, &["rm", "--cached", "-r", "--quiet"], &relative)
    }

    /// Rollback come in IntelliJ: i file presenti in HEAD tornano come in HEAD, nell'index e su disco; quelli solo
    /// aggiunti escono dall'index e restano su disco, non tracciati.
    pub fn rollback(&self, root: &str, paths: &[String]) -> Result<(), String> {
        let relative = relative_paths(root, paths)?;
        let in_head = self.files_in_head(root)?;
        let (tracked, added): (Vec<String>, Vec<String>) = relative.into_iter().partition(|path| in_head.contains(path));
        self.on_paths(root, &["restore", "--source=HEAD", "--staged", "--worktree"], &tracked)?;
        self.on_paths(root, &["rm", "--cached", "--quiet", "--ignore-unmatch"], &added)
    }

    pub fn commit(&self, root: &str, message: &str) -> Result<(), String> {
        let message = require_message(message)?;
        self.text(Path::new(root), &["commit", "-m", message], false).map(drop)
    }

    pub(crate) fn has_head(&self, root: &str) -> Result<bool, String> {
        Ok(self.run(Path::new(root), &["rev-parse", "--verify", "--quiet", "HEAD"], true)?.success)
    }

    /// I percorsi passano sullo stdin: sulla riga di comando Windows si ferma a 32k caratteri.
    fn on_paths(&self, root: &str, command: &[&str], paths: &[String]) -> Result<(), String> {
        if paths.is_empty() {
            return Ok(());
        }
        let mut args = command.to_vec();
        args.extend(["--pathspec-from-file=-", "--pathspec-file-nul"]);
        let input = paths.join("\0");
        let output = self.run_with_input(Path::new(root), &args, Some(input.as_bytes()), false)?;
        if !output.success {
            return Err(output.stderr.trim().to_owned());
        }
        Ok(())
    }

    fn files_in_head(&self, root: &str) -> Result<std::collections::HashSet<String>, String> {
        if !self.has_head(root)? {
            return Ok(Default::default());
        }
        let listed = self.text(Path::new(root), &["ls-tree", "-r", "-z", "--name-only", "HEAD"], true)?;
        Ok(listed.split('\0').filter(|path| !path.is_empty()).map(str::to_owned).collect())
    }

    /// Push del branch corrente; se manca l'upstream lo imposta sul remote predefinito.
    pub fn push(&self, root: &str) -> Result<(), String> {
        let cwd = Path::new(root);
        let has_upstream = self.run(cwd, &["rev-parse", "--abbrev-ref", "--symbolic-full-name", "@{u}"], true)?.success;
        if has_upstream {
            return self.text(cwd, &["push"], false).map(drop);
        }
        let remote = self.default_remote(root)?;
        self.text(cwd, &["push", "--set-upstream", &remote, "HEAD"], false).map(drop)
    }

    pub fn pull(&self, root: &str, rebase: bool) -> Result<(), String> {
        let mode = if rebase { "--rebase" } else { "--no-rebase" };
        self.text(Path::new(root), &["pull", mode], false).map(drop)
    }

    pub fn fetch(&self, root: &str) -> Result<(), String> {
        self.text(Path::new(root), &["fetch", "--all", "--prune"], false).map(drop)
    }

    /// Checkout di un branch locale, o di un remoto creando il branch locale che lo traccia.
    pub fn switch(&self, root: &str, branch: &str, remote: bool) -> Result<(), String> {
        let args: &[&str] = if remote { &["switch", "--track", branch] } else { &["switch", branch] };
        self.text(Path::new(root), args, false).map(drop)
    }

    /// Crea il branch e ci passa sopra.
    pub fn create_branch(&self, root: &str, name: &str, start: Option<&str>) -> Result<(), String> {
        let mut args = vec!["switch", "-c", ref_name(name)?];
        args.extend(start);
        self.text(Path::new(root), &args, false).map(drop)
    }

    /// File in stage con terminazioni CRLF quando core.autocrlf non le converte.
    pub fn staged_crlf_files(&self, root: &str) -> Result<Vec<String>, String> {
        let cwd = Path::new(root);
        let autocrlf = self.run(cwd, &["config", "--get", "core.autocrlf"], true)?.text();
        if matches!(autocrlf.trim(), "true" | "input") {
            return Ok(vec![]);
        }
        let staged = self.text(cwd, &["diff", "--cached", "--name-only", "-z", "--diff-filter=ACMR"], true)?;
        let staged: std::collections::HashSet<&str> = staged.split('\0').filter(|file| !file.is_empty()).collect();
        if staged.is_empty() {
            return Ok(vec![]);
        }
        let eol = self.text(cwd, &["ls-files", "--eol", "-z"], true)?;
        Ok(eol
            .split('\0')
            .filter_map(|record| record.split_once('\t'))
            .filter(|(info, path)| (info.starts_with("i/crlf") || info.starts_with("i/mixed")) && staged.contains(path))
            .map(|(_, path)| path.to_owned())
            .collect())
    }

    fn default_remote(&self, root: &str) -> Result<String, String> {
        let remotes = self.text(Path::new(root), &["remote"], true)?;
        let remotes: Vec<&str> = remotes.lines().filter(|line| !line.is_empty()).collect();
        remotes
            .iter()
            .find(|remote| **remote == DEFAULT_REMOTE)
            .or(remotes.first())
            .map(|remote| remote.to_string())
            .ok_or_else(|| "Nessun remote configurato".into())
    }
}

/// Un nome scritto dall'utente che inizia con `-` git lo leggerebbe come opzione (`-D` cancella un branch).
pub(crate) fn ref_name(name: &str) -> Result<&str, String> {
    if name.starts_with('-') {
        return Err(format!("Nome non valido: \"{name}\" non può iniziare con -"));
    }
    Ok(name)
}

pub(crate) fn require_message(message: &str) -> Result<&str, String> {
    if message.trim().is_empty() {
        return Err("Il messaggio di commit è vuoto".into());
    }
    Ok(message)
}

fn relative_paths(root: &str, paths: &[String]) -> Result<Vec<String>, String> {
    paths.iter().map(|path| repo_relative(Path::new(root), path)).collect()
}

#[cfg(test)]
mod tests {
    use super::super::parse::FileStatus;
    use super::super::history::LogFilter;
    use super::super::testing::{git, status_of, write, Sandbox};
    use super::*;
    use std::fs;

    #[test]
    fn stage_commit_and_unstage_round_trip() {
        let sandbox = Sandbox::new("commit");
        let root = sandbox.repo("repo");
        let git = git();
        let file = write(&root, "a.txt", "uno\n");

        assert_eq!(status_of(&git, &root, &file), Some((FileStatus::Untracked, false, true)));

        git.stage(&root, std::slice::from_ref(&file)).unwrap();
        assert_eq!(status_of(&git, &root, &file), Some((FileStatus::Added, true, false)));

        git.unstage(&root, std::slice::from_ref(&file)).unwrap();
        assert_eq!(status_of(&git, &root, &file), Some((FileStatus::Untracked, false, true)), "unstage senza HEAD");

        git.stage(&root, std::slice::from_ref(&file)).unwrap();
        git.commit(&root, "primo commit").unwrap();
        assert_eq!(status_of(&git, &root, &file), None);

        let log = git.log_filtered(&root, &LogFilter::default(), 10).unwrap();
        assert_eq!(log.len(), 1);
        assert_eq!(log[0].subject, "primo commit");
        assert_eq!(git.head_content(&root, &file).unwrap().map(|f| f.content), Some("uno\n".into()));

        write(&root, "a.txt", "due\n");
        git.stage(&root, std::slice::from_ref(&file)).unwrap();
        git.unstage(&root, std::slice::from_ref(&file)).unwrap();
        assert_eq!(status_of(&git, &root, &file), Some((FileStatus::Modified, false, true)), "unstage con HEAD");

        assert!(git.commit(&root, "   ").is_err());
    }

    #[test]
    fn rolls_back_modified_deleted_and_added_files() {
        let sandbox = Sandbox::new("rollback");
        let root = sandbox.repo("repo");
        let git = git();
        let changed = write(&root, "a.txt", "uno
");
        let gone = write(&root, "b.txt", "due
");
        git.stage(&root, &[changed.clone(), gone.clone()]).unwrap();
        git.commit(&root, "init").unwrap();

        write(&root, "a.txt", "UNO
");
        git.stage(&root, std::slice::from_ref(&changed)).unwrap();
        write(&root, "a.txt", "UNO di nuovo
");
        fs::remove_file(&gone).unwrap();
        let added = write(&root, "c.txt", "tre
");
        git.stage(&root, std::slice::from_ref(&added)).unwrap();

        git.rollback(&root, &[changed.clone(), gone.clone(), added.clone()]).unwrap();
        assert_eq!(fs::read_to_string(&changed).unwrap(), "uno
");
        assert_eq!(status_of(&git, &root, &changed), None);
        assert_eq!(status_of(&git, &root, &gone), None);
        assert_eq!(status_of(&git, &root, &added), Some((FileStatus::Untracked, false, true)), "l'aggiunto resta su disco");
    }

    #[test]
    fn rollback_of_a_name_with_brackets_leaves_the_similar_name_alone() {
        let sandbox = Sandbox::new("rollback-glob");
        let root = sandbox.repo("repo");
        let git = git();
        let bracket = write(&root, "a[1].txt", "uno\n");
        let plain = write(&root, "a1.txt", "uno\n");
        git.stage(&root, &[bracket.clone(), plain.clone()]).unwrap();
        git.commit(&root, "init").unwrap();
        write(&root, "a[1].txt", "due\n");
        write(&root, "a1.txt", "due\n");

        git.rollback(&root, std::slice::from_ref(&bracket)).unwrap();

        assert_eq!(fs::read_to_string(&bracket).unwrap(), "uno\n");
        assert_eq!(fs::read_to_string(&plain).unwrap(), "due\n");
    }

    #[test]
    fn stages_and_unstages_more_files_than_fit_on_a_command_line() {
        let sandbox = Sandbox::new("many");
        let root = sandbox.repo("repo");
        let git = git();
        let files: Vec<String> = (0..700).map(|n| write(&root, &format!("un-nome-di-file-abbastanza-lungo-da-riempire-la-riga-{n:04}.txt"), "x\n")).collect();

        git.stage(&root, &files).unwrap();
        assert_eq!(git.status(&root).unwrap().files.iter().filter(|file| file.staged).count(), 700);
        assert_eq!(git.staged_crlf_files(&root).unwrap(), Vec::<String>::new());

        git.unstage(&root, &files).unwrap();
        assert_eq!(git.status(&root).unwrap().files.iter().filter(|file| file.staged).count(), 0);
    }

    #[test]
    fn unstaging_a_rename_leaves_nothing_in_stage() {
        let sandbox = Sandbox::new("rename");
        let root = sandbox.repo("repo");
        let git = git();
        let old = write(&root, "a.txt", "uno\n");
        git.stage(&root, std::slice::from_ref(&old)).unwrap();
        git.commit(&root, "init").unwrap();
        git.text(Path::new(&root), &["mv", "a.txt", "b.txt"], false).unwrap();

        let status = git.status(&root).unwrap();
        let renamed = status.files.iter().find(|file| file.original.is_some()).unwrap();
        assert_eq!(renamed.original.as_deref(), Some(old.as_str()));
        git.unstage(&root, &renamed.paths()).unwrap();

        assert!(git.status(&root).unwrap().files.iter().all(|file| !file.staged));
    }

    #[test]
    fn refuses_branch_and_tag_names_that_look_like_options() {
        let sandbox = Sandbox::new("dash-names");
        let root = sandbox.repo("repo");
        let git = git();
        git.stage(&root, &[write(&root, "a.txt", "a\n")]).unwrap();
        git.commit(&root, "init").unwrap();

        assert!(git.create_branch(&root, "-D", Some("main")).is_err());
        assert!(git.create_tag(&root, "-d", "HEAD").is_err());
        assert!(git.branches(&root).unwrap().iter().any(|branch| branch.name == "main"));
    }

    #[test]
    fn lists_files_inside_untracked_directories() {
        let sandbox = Sandbox::new("untracked-dir");
        let root = sandbox.repo("repo");
        fs::create_dir_all(Path::new(&root).join("nuova")).unwrap();
        let file = write(&root, "nuova/file.txt", "x\n");
        assert_eq!(status_of(&git(), &root, &file.replace('/', std::path::MAIN_SEPARATOR_STR)), Some((FileStatus::Untracked, false, true)));
    }

    #[test]
    fn stages_deletions() {
        let sandbox = Sandbox::new("delete");
        let root = sandbox.repo("repo");
        let git = git();
        let file = write(&root, "gone.txt", "x\n");
        git.stage(&root, std::slice::from_ref(&file)).unwrap();
        git.commit(&root, "init").unwrap();

        fs::remove_file(&file).unwrap();
        git.stage(&root, std::slice::from_ref(&file)).unwrap();
        assert_eq!(status_of(&git, &root, &file), Some((FileStatus::Deleted, true, false)));
    }

    #[test]
    fn creates_and_switches_branches() {
        let sandbox = Sandbox::new("branches");
        let root = sandbox.repo("repo");
        let git = git();
        git.stage(&root, &[write(&root, "a.txt", "a\n")]).unwrap();
        git.commit(&root, "init").unwrap();

        git.create_branch(&root, "feature", None).unwrap();
        let current: Vec<String> = git.branches(&root).unwrap().into_iter().filter(|b| b.current).map(|b| b.name).collect();
        assert_eq!(current, vec!["feature"]);

        git.switch(&root, "main", false).unwrap();
        assert_eq!(git.status(&root).unwrap().branch.head.as_deref(), Some("main"));
        assert!(git.switch(&root, "missing", false).is_err());
    }

    #[test]
    fn push_sets_upstream_then_pull_brings_remote_commits() {
        let sandbox = Sandbox::new("remote");
        let remote = sandbox.bare("remote.git");
        let first = sandbox.repo("first");
        let git = git();
        git.text(Path::new(&first), &["remote", "add", "origin", &remote], false).unwrap();
        git.stage(&first, &[write(&first, "a.txt", "a\n")]).unwrap();
        git.commit(&first, "init").unwrap();

        git.push(&first).unwrap();
        assert_eq!(git.status(&first).unwrap().branch.upstream.as_deref(), Some("origin/main"));

        let second = sandbox.clone(&remote, "second");
        git.stage(&second, &[write(&second, "b.txt", "b\n")]).unwrap();
        git.commit(&second, "dal secondo clone").unwrap();
        git.push(&second).unwrap();

        git.fetch(&first).unwrap();
        assert_eq!(git.status(&first).unwrap().branch.behind, 1);
        git.pull(&first, false).unwrap();
        assert_eq!(git.log_filtered(&first, &LogFilter { reference: Some("main".into()), ..Default::default() }, 1).unwrap()[0].subject, "dal secondo clone");
    }

    #[test]
    fn reports_staged_files_with_crlf_only_without_autocrlf() {
        let sandbox = Sandbox::new("crlf");
        let root = sandbox.repo("repo");
        let git = git();
        git.stage(&root, &[write(&root, "win.txt", "a\r\nb\r\n"), write(&root, "unix.txt", "a\nb\n")]).unwrap();
        assert_eq!(git.staged_crlf_files(&root).unwrap(), vec!["win.txt"]);

        git.text(Path::new(&root), &["config", "core.autocrlf", "true"], false).unwrap();
        assert!(git.staged_crlf_files(&root).unwrap().is_empty());
    }

    #[test]
    fn push_without_remote_explains_the_problem() {
        let sandbox = Sandbox::new("noremote");
        let root = sandbox.repo("repo");
        let git = git();
        git.stage(&root, &[write(&root, "a.txt", "a\n")]).unwrap();
        git.commit(&root, "init").unwrap();
        assert_eq!(git.push(&root).unwrap_err(), "Nessun remote configurato");
    }
}
