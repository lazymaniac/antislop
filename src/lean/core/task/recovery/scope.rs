//! The locks a recovery action holds: the conversation's source scope, then
//! the project's primary tree.
use super::*;
use std::sync::{Mutex, MutexGuard};

pub(super) type Held<'a> = (MutexGuard<'a, ()>, Option<MutexGuard<'a, ()>>);

pub(super) fn hold<'a>(lock: &'a Mutex<()>, cancel: &AtomicBool) -> Result<MutexGuard<'a, ()>> {
    mail::lock_cancellable(lock, cancel).ok_or_else(|| Error::Invalid("recovery cancelled".into()))
}

/// Both scopes a review's outcome is stored under, taken in their order.
pub(super) fn both<'a>(
    source: &'a Mutex<()>,
    primary: &'a Mutex<()>,
    cancel: &AtomicBool,
) -> Result<(MutexGuard<'a, ()>, MutexGuard<'a, ()>)> {
    Ok((hold(source, cancel)?, hold(primary, cancel)?))
}

/// The primary tree's lock, for the actions that read or write it.
pub(super) fn primary(core: &Core, work: &RecoveryWork) -> Result<Option<Arc<Mutex<()>>>> {
    let consented = work.req.action == RecoveryAction::IntegrateWithConsent
        && work.task.feedback.as_ref().is_some_and(|feedback| {
            feedback["manual_snapshot"]["result"] == work.task.result.as_deref().unwrap_or("")
                && feedback["manual_snapshot"]["round"] == work.task.round
        });
    (consented || work.req.action == RecoveryAction::ReviewManualSnapshot)
        .then(|| core.locks.primary(&work.project))
        .transpose()
}
