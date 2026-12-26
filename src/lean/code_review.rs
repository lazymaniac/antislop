//! What a code review checks and what it records. Pure rules: the list of
//! checks and the data types the rest of a review shares.

pub(in crate::lean) mod brief;
mod fix;
mod freshness;
mod inventory;
mod model;
mod offer;
mod part;
mod parts;
mod places;
mod preview;
mod rigor;
mod scope;
mod size;

pub(in crate::lean) use fix::{FixScope, confirmed_fix, fix_plan_refusal, fix_planning_rules};
pub(in crate::lean) use freshness::{File, Version, Versions, fix_preview, fix_token};
pub use freshness::{FixCheck, FixPreview, Freshness, PreviewedFinding};
pub use inventory::{Check, Source, inventory};
pub use model::*;
pub(in crate::lean) use offer::{ProjectSize, tally_whole_project};
pub use part::{CHECK_ROLE, CONFIRM_ROLE, Part, PartFile, finding_label, role_position};
pub use parts::{Lane, PART_BYTES, PART_CHECKS, lanes};
pub use places::{Checkout, Place, places};
pub(in crate::lean) use preview::PREVIEW_AGAIN;
pub use preview::{Preview, Previews};
pub use rigor::Recommendation;
use rigor::recommend;
pub use scope::*;
pub use size::{SizeReview, measure_sizes, size_review};
