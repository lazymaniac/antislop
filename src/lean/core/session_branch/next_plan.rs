//! Where the next plan of a session starts: its own branch while that holds work
//! that is not on `main`, else `main`.

use crate::lean::*;

const MAIN: &str = "main";

pub(in crate::lean::core) struct PlanStart {
    pub commit: String,
    /// `main` or the session branch.
    pub branch: String,
    /// The commit of `main`.
    pub main: String,
}

/// The branch of a session and its commit.
struct Line {
    branch: String,
    tip: String,
}

impl Core {
    pub(in crate::lean::core) fn next_plan_start(
        &self,
        conversation: &str,
        project: &Path,
    ) -> Result<PlanStart> {
        let main = Self::validate_session_project(project)?;
        let own = self.session_line(conversation, project)?;
        let own = match own {
            Some(line) if !self.can_catch_up(conversation, project, &line, &main)? => Some(line),
            _ => None,
        };
        Ok(match own {
            Some(line) => PlanStart {
                commit: line.tip,
                branch: line.branch,
                main,
            },
            None => PlanStart {
                commit: main.clone(),
                branch: MAIN.into(),
                main,
            },
        })
    }

    /// Lets a session branch whose work is all on `main` go on from `start`,
    /// the commit of `main`. A session without a branch gets one there later.
    pub(in crate::lean::core) fn catch_up_with_main(
        &self,
        conversation: &str,
        project: &Path,
        start: &PlanStart,
    ) -> Result<()> {
        if start.branch != MAIN {
            return Ok(());
        }
        match self.session_line(conversation, project)? {
            Some(line) if line.tip != start.commit => {
                git::advance_branch(project, &line.branch, &line.tip, &start.commit)
            }
            _ => Ok(()),
        }
    }

    fn session_line(&self, conversation: &str, project: &Path) -> Result<Option<Line>> {
        let Some(branch) = self.persisted_session_branch(conversation)? else {
            return Ok(None);
        };
        let reference = format!("refs/heads/{branch}^{{commit}}");
        let tip = git::ok(project, &["rev-parse", "--verify", &reference])?;
        Ok(Some(Line { branch, tip }))
    }

    /// Whether the session branch can move forward to `main`: all its work is
    /// there, and no checkout of the user would change under them.
    fn can_catch_up(
        &self,
        conversation: &str,
        project: &Path,
        line: &Line,
        main: &str,
    ) -> Result<bool> {
        if !git::is_ancestor(project, &line.tip, main)? {
            return Ok(false);
        }
        let reference = format!("refs/heads/{}", line.branch);
        let Some(checkout) = git::checked_out_branches(project)?.remove(&reference) else {
            return Ok(true);
        };
        let own = self.session_worktree_path(conversation)?.canonicalize();
        Ok(own.is_ok_and(|own| checkout.canonicalize().is_ok_and(|found| found == own)))
    }
}

#[cfg(test)]
mod tests;
