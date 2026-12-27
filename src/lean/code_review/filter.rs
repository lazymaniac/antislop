//! How a list of a review is narrowed, on the screen and in the daemon.

use std::collections::BTreeSet;

/// A set with nothing in it lets all pass.
pub fn admits<T: Ord>(wanted: &BTreeSet<T>, value: &T) -> bool {
    wanted.is_empty() || wanted.contains(value)
}

/// Whether `wanted`, written in lower case, is part of one of the fields.
pub fn mentions(fields: &[&str], wanted: &str) -> bool {
    wanted.is_empty()
        || fields
            .iter()
            .any(|field| field.to_lowercase().contains(wanted))
}
