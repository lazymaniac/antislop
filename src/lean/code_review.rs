//! What a code review checks and what it records. Pure rules: the list of
//! checks and the data types the rest of a review shares.

pub(in crate::lean) mod brief;
mod inventory;
mod model;
mod part;
mod parts;
mod places;
mod preview;
mod scope;
mod size;

pub use inventory::{Check, Source, inventory};
pub use model::*;
pub use part::{CHECK_ROLE, CONFIRM_ROLE, Part, PartFile, finding_label, role_position};
pub use parts::{Lane, PART_BYTES, PART_CHECKS, lanes};
pub use places::{Checkout, Place, places};
pub use preview::{Preview, Previews};
pub use scope::*;
pub use size::{SizeReview, measure_sizes, size_review};
