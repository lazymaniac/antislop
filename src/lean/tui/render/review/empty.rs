//! What an empty list says, which tells the cases apart.

use super::super::super::review::{Findings, ReviewInfo};
use super::rows::count;

pub(super) fn empty_text(findings: &Findings, review: &ReviewInfo) -> String {
    if let Some(reason) = &findings.listing.failed {
        return format!("✗ {reason}\nr reads the findings again.");
    }
    if !findings.listing.loaded {
        return "Reading the findings…".into();
    }
    let listed = findings.listing.rows.iter().any(|row| !row.fixed());
    if listed {
        return "No finding matches the filter.".into();
    }
    let unreadable = match review.unreadable {
        0 => String::new(),
        files => format!(" {} could not be read.", count(files, "file")),
    };
    none_found(review) + &unreadable
}

fn none_found(review: &ReviewInfo) -> String {
    let total = review.checks_total();
    let missed = total.saturating_sub(review.checks_done());
    let waiting = review.findings(Some("candidate"));
    if missed == 0 && waiting == 0 {
        let files = count(review.files, "file");
        return format!("+ No findings. All {total} checks have a result for {files}.");
    }
    let mut text = "? No findings so far.".to_owned();
    if missed > 0 {
        text += &format!(" {missed} of {total} checks were not reached; see 2 Coverage.");
    }
    if waiting > 0 {
        text += &format!(" {waiting} wait for a 2nd agent.");
    }
    text
}
