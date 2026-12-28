//! What the agents of a code review take up.

use super::*;
use crate::lean::code_review::{AgentWork, PART_ROLES};

/// Notes what an agent works on; it stays shown until the agent takes up
/// something else.
pub(super) fn on_review_work(view: &mut View, _: &Value, payload: &Value, _: String, _: &str) {
    let role = payload["role"].as_str().unwrap_or_default();
    let Ok(work) = serde_json::from_value::<AgentWork>(payload.clone()) else {
        return;
    };
    let work = AgentWork {
        place: clean_line(&work.place),
        ..work
    };
    view.agents.entry(role.to_owned()).or_default().review = Some(work);
}

/// Whether the agent of `role` was started for one part of a review only, as
/// earlier versions did. There were hundreds of them, so none stays listed.
pub(super) fn ends_with_its_turn(role: &str) -> bool {
    PART_ROLES.iter().any(|prefix| role.starts_with(prefix))
}
