use super::*;
use crate::lean::core::session_branch::{
    MERGES, RECORDS, SessionBranch, WORKTREES, append_session_started, has_session_resources,
    is_legacy_session_branch, latest_session_started, read_record, session_name,
};
use crate::lean::names;
use crate::lean::paths::{sync_directory, write_synced};
use crate::lean::store::runtime_names::{Owner, session_branch_identity};

mod adopt;
mod checks;
mod moves;

struct Place {
    from: PathBuf,
    to: PathBuf,
}

impl Place {
    fn moving(&self) -> bool {
        self.from != self.to
    }

    fn moved(&self) -> Result<bool> {
        Ok(self.moving() && !present(&self.from)? && present(&self.to)?)
    }

    fn existing(&self) -> Result<Option<&Path>> {
        Ok(if present(&self.from)? {
            Some(&self.from)
        } else if present(&self.to)? {
            Some(&self.to)
        } else {
            None
        })
    }
}

struct Rows {
    directories: Owner,
    branch: Option<Owner>,
}

impl Rows {
    fn pending(&self) -> Vec<PendingName> {
        [Some(&self.directories), self.branch.as_ref()]
            .into_iter()
            .flatten()
            .filter_map(PendingName::of)
            .collect()
    }
}

struct Rename {
    old: String,
    new: String,
    due: bool,
}

struct SessionMove {
    rows: Rows,
    repository: Option<Rc<Repository>>,
    worktree: Place,
    merge: Place,
    record: Place,
    recorded: Option<SessionBranch>,
    written: Option<SessionBranch>,
    rename: Option<Rename>,
    kept: Option<(String, String)>,
}

#[derive(Clone, Copy)]
enum Step {
    Worktree,
    Merge,
    Branch,
    Record,
}

impl SessionMove {
    fn root(&self) -> Result<&Path> {
        self.repository
            .as_deref()
            .ok_or_else(|| Error::Invalid("the session's repository is unknown".into()))?
            .root()
    }

    fn expected_record(&self) -> Option<SessionBranch> {
        let recorded = self.recorded.as_ref()?;
        Some(SessionBranch {
            project: recorded.project.clone(),
            branch: self
                .rename
                .as_ref()
                .filter(|rename| rename.old == recorded.branch)
                .map_or_else(|| recorded.branch.clone(), |rename| rename.new.clone()),
            worktree: self.worktree.to.clone(),
        })
    }

    fn rewritten_to(&self, branch: &str) -> bool {
        let written = if self.record.moving() {
            self.written.as_ref()
        } else {
            self.recorded.as_ref()
        };
        written.is_some_and(|record| record.branch == branch)
    }
}

impl Migration<'_> {
    pub(super) fn migrate_session(
        &mut self,
        conversation: &str,
    ) -> std::result::Result<Option<(PendingName, String)>, Failure> {
        let session = self.check_session(conversation)?;
        let mut done = session.earlier_steps()?;
        match self.move_session(conversation, &session, &mut done) {
            Err(Failure::Refused(error)) => {
                return Err(taken_back(done, error, |step| session.undo(step)).into());
            }
            result => result?,
        }
        Ok(session.kept.and_then(|(_, reason)| {
            let pending = PendingName::of(&session.rows.branch?)?;
            Some((pending, reason))
        }))
    }
}
