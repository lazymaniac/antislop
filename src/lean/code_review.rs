//! What a code review checks and what it records. Pure rules: the list of
//! checks and the data types the rest of a review shares.

pub(in crate::lean) mod brief;
mod filter;
mod fix;
mod freshness;
mod inventory;
mod model;
mod offer;
mod part;
mod parts;
mod places;
mod preview;
mod refusal;
mod reviewed;
mod rigor;
mod scope;
mod size;

pub use filter::{admits, mentions};
pub(in crate::lean) use fix::plan_names_finding;
pub(in crate::lean) use fix::{FixScope, confirmed_fix, fix_plan_refusal, fix_planning_rules};
pub(in crate::lean) use freshness::{
    File, Version, Versions, closest_size_line, fix_preview, fix_token,
};
pub use freshness::{FixCheck, FixPreview, Freshness, PreviewedFinding};
pub use inventory::{Check, Source, check_title, inventory};
pub use model::*;
pub(in crate::lean) use offer::{ProjectSize, tally_whole_project};
pub use part::{CHECK_ROLE, CONFIRM_ROLE, Part, PartFile, SUMMARY_ROLE, finding_label};
pub use part::{finding_number, rechecked_finding, role_position, works_one_turn};
pub use parts::{Lane, PART_BYTES, PART_CHECKS, lanes};
pub use places::{Checkout, Lookup, Place, is_span_or_source, places};
pub use places::{comparable_line, names_only_a_place, place_text};
pub(in crate::lean) use preview::PREVIEW_AGAIN;
pub use preview::{Preview, Previews};
pub use refusal::*;
pub use reviewed::Reviewed;
use reviewed::is_document;
pub use rigor::Recommendation;
use rigor::recommend;
pub use scope::*;
pub use size::{SizeReview, measure_sizes, size_review};
