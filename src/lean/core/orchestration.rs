pub(in crate::lean) mod agent_turn;
pub(in crate::lean) mod approvals;
pub(in crate::lean) mod comment_at;
pub(in crate::lean) mod comment_helpers;
pub(in crate::lean) mod config_snapshot;
mod handled;
pub(in crate::lean) mod orchestrator_turn;
pub(in crate::lean) mod planner_turn;
pub(in crate::lean) mod planning_context;
pub(in crate::lean) mod prompt_helpers;
mod reframing;
mod request_context;
mod task_change;
pub(in crate::lean) mod unanswered;

use crate::Result;
use std::sync::atomic::AtomicBool;

pub(in crate::lean) type RecoveredReply<'a> = Box<dyn FnOnce(&str, &AtomicBool) -> Result<()> + 'a>;
