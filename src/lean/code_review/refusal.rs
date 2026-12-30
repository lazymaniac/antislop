//! The reasons for refusing a start that a frontend acts on.

pub const CHECK_SCOPE_AGAIN: &str = "check the scope again";
pub const HOLDS_REVIEW: &str = "this session already holds a code review";
pub const PLAN_RUNNING: &str = "a plan is running in this session";
pub const REVIEW_RUNNING: &str = "a review is running in this session";
pub const AGENT_ANSWERING: &str =
    "an agent is still answering in this session; wait for it or cancel it";
pub const FIX_OPEN: &str = "an earlier fix in this session is not finished";
pub const CODE_REVIEW_RUNNING: &str = "a code review is already running";
pub const PAUSED: &str = "the session is paused; continue it before starting a code review";

/// Whether another session of the project can start what this one refused.
pub fn another_session_can(reason: &str) -> bool {
    [
        HOLDS_REVIEW,
        PLAN_RUNNING,
        REVIEW_RUNNING,
        CODE_REVIEW_RUNNING,
        PAUSED,
    ]
    .contains(&reason)
}
