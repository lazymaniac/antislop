//! What a code review checks and what it records. Pure rules: the list of
//! checks and the data types the rest of a review shares.

mod inventory;
mod model;

pub use inventory::{Check, Source, inventory};
pub use model::*;
