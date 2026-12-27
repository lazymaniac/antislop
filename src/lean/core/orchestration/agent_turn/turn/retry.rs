//! Whether a CLI run that failed is started again, or its session given up.
use super::*;
use crate::lean::launch::providers::pi;

pub(super) fn is_rejected_session(error: &Error, resumed: Option<&str>) -> bool {
    if resumed.is_none() {
        return false;
    }
    let diagnostic = error.to_string().to_ascii_lowercase();
    (diagnostic.contains("session ") && diagnostic.contains(" was not found"))
        || [
            "session not found",
            "thread not found",
            "unknown session",
            "invalid session id",
            "session has expired",
            "cannot resume session",
            "unable to resume thread",
            "no conversation found",
        ]
        .iter()
        .any(|marker| diagnostic.contains(marker))
}

pub(super) fn should_retry(
    native: &native::Session,
    result: &Result<agent::Outcome>,
    cancel: &AtomicBool,
) -> bool {
    result.as_ref().is_err_and(|error| {
        !tasks::needs_user_action(&error.to_string())
            && ![
                "[unexpected_dialog]",
                pi::CONFIGURATION_ERROR,
                "unknown option",
                "unknown flag",
                "unrecognized option",
                "unexpected argument",
                "unrecognized arguments",
            ]
            .iter()
            .any(|marker| error.to_string().to_ascii_lowercase().contains(marker))
    }) && native.failed_before_start()
        && !cancel.load(Ordering::SeqCst)
}

pub(super) fn announce_startup_retry(events: &TurnEvents<'_>, attempts: u32) {
    events.announce("planning_progress", json!({"text":format!("The agent CLI failed while starting; starting it again (attempt {attempts})")}));
}
