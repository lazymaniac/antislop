use crate::lean::*;

pub(in crate::lean) mod conflicts;
pub(in crate::lean) mod land;
pub(in crate::lean) mod writer_base;
pub(in crate::lean) use conflicts::RepairContext;

/// The writer checkout and task held for landing or conflict repair.
pub(super) struct WriterIntegration<'a> {
    pub(super) core: &'a Arc<Core>,
    pub(super) conversation: &'a str,
    pub(super) task: &'a mut Task,
    pub(super) spec: &'a TaskContract,
    pub(super) project: &'a Path,
    pub(super) worktree: &'a Path,
    pub(super) local_commits: bool,
    pub(super) cancel: &'a AtomicBool,
}
