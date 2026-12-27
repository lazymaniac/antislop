//! The private repository of the reviews of one session whose project is in no
//! Git repository: one below `<state>/code-reviews/` with the project directory
//! as its work tree, so that nothing in the project changes. It holds a
//! compressed copy of the project's files in the state directory until the
//! session is deleted, or until a start finds that the session holds no review.

use super::pin::DIRECTORY;
use crate::lean::git::{self, CommitPurpose};
use crate::{Result, require};
use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};

/// No review can be named so, which keeps the two apart in one directory.
const SUFFIX: &str = "git";

pub struct Private {
    path: PathBuf,
}

impl Private {
    pub fn of(state: &Path, conversation: &str) -> Self {
        let name = format!("{}.{SUFFIX}", crate::hash(conversation.as_bytes()));
        Self {
            path: state.join(DIRECTORY).join(name),
        }
    }

    /// Whether the Git directory `repository` is, or was, that of a private
    /// repository below `state`.
    pub fn is_of(state: &Path, repository: &Path) -> bool {
        let home = repository.parent().filter(|home| is_named_private(home));
        home.and_then(Path::parent) == Some(&state.join(DIRECTORY))
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn exists(&self) -> bool {
        self.path.exists()
    }

    pub fn holds(&self, commit: &str) -> bool {
        self.exists() && git::require_commit(&self.path, commit).is_ok()
    }

    /// Makes the repository for `work_tree`; a whole one is kept as it is.
    pub fn create(&self, work_tree: &Path) -> Result<()> {
        self.require_outside(work_tree)?;
        if self.whole() {
            return Ok(());
        }
        fs::create_dir_all(&self.path)?;
        // Git refuses a bare repository under `safe.bareRepository=explicit`,
        // one whose files are in `.git` it does not.
        git::ok(&self.path, &["init", "--quiet"])?;
        self.configure(&work_tree.to_string_lossy())?;
        self.commit_root()
    }

    /// Git reads a repository inside its own work tree as that directory of
    /// the project, not as the whole.
    fn require_outside(&self, work_tree: &Path) -> Result<()> {
        let state = self.path.ancestors().nth(2).unwrap_or(&self.path);
        let refusal = format!(
            "a project with no Git repository cannot be reviewed while it holds the state \
             directory {}; open a directory without it or choose another with --state",
            state.display()
        );
        require(!state.starts_with(work_tree), &refusal)
    }

    fn whole(&self) -> bool {
        // Without `--git-dir`, Git would answer for a repository further up.
        let head = ["--git-dir=.git", "rev-parse", "--verify", "--quiet", "HEAD"];
        self.exists() && git::ok(&self.path, &head).is_ok()
    }

    fn configure(&self, work_tree: &str) -> Result<()> {
        let settings = [
            ("core.worktree", work_tree),
            // A user without Git projects may have named no identity.
            ("user.name", "antislop"),
            ("user.email", "antislop@localhost"),
        ];
        for (key, value) in settings {
            git::ok(&self.path, &["config", key, value])?;
        }
        Ok(())
    }

    /// A snapshot is a commit on top of `HEAD`. It is made last, so that it
    /// marks a whole repository.
    fn commit_root(&self) -> Result<()> {
        let empty = ["hash-object", "-w", "-t", "tree", "/dev/null"];
        let tree = git::ok(&self.path, &empty)?;
        let subject = git::commit_subject(CommitPurpose::ReviewSnapshot);
        let root = git::ok(&self.path, &["commit-tree", &tree, "-m", subject])?;
        git::ok(&self.path, &["update-ref", "HEAD", &root]).map(drop)
    }

    pub fn discard(&self) -> Result<()> {
        if self.exists() {
            fs::remove_dir_all(&self.path)?;
        }
        Ok(())
    }

    /// Removes the private repositories of all sessions but `kept`.
    pub fn remove_all_but(state: &Path, kept: &[String]) -> Result<()> {
        let directory = state.join(DIRECTORY);
        if !directory.exists() {
            return Ok(());
        }
        let kept = kept.iter().map(|one| Self::of(state, one).path);
        let kept: HashSet<PathBuf> = kept.collect();
        for entry in fs::read_dir(directory)? {
            let path = entry?.path();
            if is_named_private(&path) && !kept.contains(&path) {
                fs::remove_dir_all(path)?;
            }
        }
        Ok(())
    }
}

fn is_named_private(home: &Path) -> bool {
    home.extension().is_some_and(|end| end == SUFFIX)
}
