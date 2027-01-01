//! Where a command runs on a result, and with what its failure is compared.
//!
//! It runs in the checkout of the baselines. The libraries are built there
//! already, so only what the tasks changed is built, and what one check builds
//! the next one finds. The worker's own checkout is asked only about a command
//! that fails in the other one on the code before the change too: it may need
//! what Git ignores and only the worker has, such as installed packages.

use super::{Check, Step, Subject};
use crate::lean::*;

/// The checks of one result while they run. Each method fails with
/// [`Error::Cancelled`] once `cancel` is set.
pub(super) struct Checking<'a> {
    pub core: &'a Core,
    pub subject: Subject<'a>,
    pub tree: String,
    pub base_tree: String,
    pub cancel: &'a AtomicBool,
    pub observe: &'a dyn Fn(Step<'_>),
}

/// A command and its place among those to run.
#[derive(Clone, Copy)]
pub(super) struct Listed<'a> {
    pub command: &'a str,
    pub position: usize,
    pub total: usize,
}

impl Checking<'_> {
    /// Checks the result, unless the same code passed before.
    pub fn check(&self, listed: Listed<'_>) -> Result<Check> {
        let recorded = |tree| self.core.recorded_check(tree, listed.command);
        if let Some(passed) = recorded(&self.tree)?.filter(Check::passed) {
            return Ok(passed);
        }
        let fails_at_base = recorded(&self.base_tree)?.is_some_and(|base| !base.passed());
        if let (true, Some(own)) = (fails_at_base, self.subject.worktree) {
            return self.check_in(own, listed);
        }
        let check = self.compared(self.run_shared(listed)?, listed)?;
        match (&check.base_failure, self.subject.worktree) {
            (Some(_), Some(own)) => self.check_in(own, listed),
            _ => Ok(check),
        }
    }

    fn check_in(&self, own: &Path, listed: Listed<'_>) -> Result<Check> {
        self.announce(listed, false);
        self.compared(self.run(&self.tree, listed, own)?, listed)
    }

    /// Runs the command on the result in the checkout of the baselines. One that
    /// cannot be used keeps no good result back.
    fn run_shared(&self, listed: Listed<'_>) -> Result<Check> {
        self.announce(listed, false);
        let Subject {
            project,
            worktree,
            result,
            ..
        } = self.subject;
        match (self.core.baseline_checkout(project, result), worktree) {
            (Ok(shared), _) => self.run(&self.tree, listed, &shared),
            (Err(Error::Cancelled), _) => Err(Error::Cancelled),
            (Err(error), Some(own)) => {
                eprintln!("antislop: a check runs in the checkout of its task: {error}");
                self.run(&self.tree, listed, own)
            }
            (Err(error), None) => Err(error),
        }
    }

    /// Notes for a failure whether the code before the change fails as well.
    fn compared(&self, mut check: Check, listed: Listed<'_>) -> Result<Check> {
        if !check.passed() {
            let at_base = self.at_base(listed)?;
            check.base_failure = (!at_base.passed()).then_some(at_base.log);
        }
        Ok(check)
    }

    fn at_base(&self, listed: Listed<'_>) -> Result<Check> {
        let recorded = self.core.recorded_check(&self.base_tree, listed.command)?;
        if let Some(check) = recorded {
            return Ok(check);
        }
        self.announce(listed, true);
        let Subject { project, base, .. } = self.subject;
        let shared = self.core.baseline_checkout(project, base)?;
        self.run(&self.base_tree, listed, &shared)
    }

    fn run(&self, tree: &str, listed: Listed<'_>, place: &Path) -> Result<Check> {
        let ran = self
            .core
            .run_check(tree, listed.command, place, self.cancel)?;
        ran.ok_or(Error::Cancelled)
    }

    fn announce(&self, listed: Listed<'_>, at_base: bool) {
        let Listed {
            command,
            position,
            total,
        } = listed;
        let tree = if at_base { &self.base_tree } else { &self.tree };
        (self.observe)(Step::Running {
            command,
            position,
            total,
            at_base,
            log: &self.core.check_log(tree, command),
        });
    }
}
