//! Stash: lista, push (con i file non tracciati), pop e drop.

use std::path::Path;

use super::parse::{parse_stashes, Stash, STASH_FORMAT};
use super::runner::Git;

impl Git {
    pub fn stashes(&self, root: &str) -> Result<Vec<Stash>, String> {
        let raw = self.text(Path::new(root), &["stash", "list", STASH_FORMAT], true)?;
        Ok(parse_stashes(&raw))
    }

    pub fn stash_push(&self, root: &str, message: &str) -> Result<(), String> {
        let mut args = vec!["stash", "push", "--include-untracked"];
        if !message.trim().is_empty() {
            args.extend(["-m", message]);
        }
        // Lo stash usa internamente il pathspec magico `:/`, che con i pathspec letterali non trova niente.
        let output = self.run_full(Path::new(root), &args, None, &[("GIT_LITERAL_PATHSPECS", "0")], false)?;
        if !output.success {
            return Err(output.stderr.trim().to_owned());
        }
        Ok(())
    }

    pub fn stash_pop(&self, root: &str, name: &str) -> Result<(), String> {
        self.text(Path::new(root), &["stash", "pop", name], false).map(drop)
    }

    pub fn stash_drop(&self, root: &str, name: &str) -> Result<(), String> {
        self.text(Path::new(root), &["stash", "drop", name], false).map(drop)
    }
}

#[cfg(test)]
mod tests {
    use super::super::parse::FileStatus;
    use super::super::testing::{commit_file, git, status_of, write, Sandbox};

    #[test]
    fn stash_push_list_pop_and_drop() {
        let sandbox = Sandbox::new("stash");
        let root = sandbox.repo("repo");
        let git = git();
        let file = commit_file(&git, &root, "a.txt", "a\n", "base");
        write(&root, "a.txt", "modificato\n");
        let untracked = write(&root, "nuovo.txt", "x\n");

        git.stash_push(&root, "lavoro a metà").unwrap();
        assert!(git.status(&root).unwrap().files.is_empty(), "include anche gli untracked");
        let stashes = git.stashes(&root).unwrap();
        assert_eq!(stashes.len(), 1);
        assert!(stashes[0].message.ends_with("lavoro a metà"));

        git.stash_pop(&root, &stashes[0].name).unwrap();
        assert_eq!(status_of(&git, &root, &file).map(|s| s.0), Some(FileStatus::Modified));
        assert_eq!(status_of(&git, &root, &untracked).map(|s| s.0), Some(FileStatus::Untracked));

        git.stash_push(&root, "").unwrap();
        git.stash_drop(&root, "stash@{0}").unwrap();
        assert!(git.stashes(&root).unwrap().is_empty());
    }
}
