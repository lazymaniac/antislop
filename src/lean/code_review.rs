//! The rules of a code review: which files it covers, which checks it goes
//! through, what it hands to each agent and what it records. Nothing here
//! starts an agent or stores a result. `scope` and `size` do run Git, to
//! resolve, pin and measure the reviewed files.

mod agent_work;
pub(in crate::lean) mod brief;
mod choices;
mod filter;
mod fix;
mod fix_agents;
mod freshness;
mod inventory;
mod manifests;
mod model;
mod offer;
mod part;
mod parts;
mod places;
mod preview;
mod refusal;
mod reviewed;
mod rounds;
mod scope;
mod security;
mod size;
mod topic;

pub use agent_work::{AgentWork, Step};
pub use choices::{Choices, DEFAULT_REVIEWERS, Wishes};
pub use filter::{admits, mentions};
pub(in crate::lean) use fix::{
    FixScope, confirmed_fix, fix_plan_refusal, fix_planning_rules, plan_names_finding,
};
pub use fix_agents::Recommendation;
use fix_agents::recommend;
pub(in crate::lean) use freshness::{
    File, Version, Versions, closest_size_line, fix_preview, fix_token, recommendation,
};
pub use freshness::{FixCheck, FixPreview, FixStart, Freshness, PreviewedFinding};
pub use inventory::{Check, Source, check_title, inventory};
pub(in crate::lean) use manifests::manifest_groups;
pub use model::*;
pub(in crate::lean) use offer::{ProjectSize, tally_whole_project};
pub use part::{
    CHECK_ROLE, CONFIRM_ROLE, FIXES_DESK, PART_ROLES, PROJECT_DESK, Part, PartFile, SUMMARY_ROLE,
    Work, files_text, finding_label, finding_number, is_review_agent,
};
pub use parts::{Lane, PART_CHECKS, lanes};
pub use places::{
    Checkout, Lookup, Place, comparable_line, is_span_or_source, names_only_a_place, place_text,
    places,
};
pub(in crate::lean) use preview::PREVIEW_AGAIN;
pub use preview::{Preview, Previews};
pub use refusal::*;
pub use reviewed::Reviewed;
use reviewed::is_document;
pub(in crate::lean) use rounds::next_round;
pub use rounds::{FixRounds, ROUND, rounds};
pub use scope::*;
pub(in crate::lean) use security::UPGRADE_CHECKS;
pub use size::{SizeReview, measure_sizes, size_review};
pub use topic::Topic;
