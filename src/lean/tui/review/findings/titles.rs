//! What a check is called on the screen.

use super::super::reply::CheckInfo;
use crate::lean::code_review::{Source, check_title};
use crate::lean::tui::sanitize::sanitize_line;
use std::collections::BTreeMap;

#[derive(Debug, Clone, PartialEq)]
pub struct CheckMeta {
    pub title: String,
    pub source: Option<Source>,
}

/// The title of a check, or its id while no title is known.
pub fn title_of<'a>(checks: &'a BTreeMap<String, CheckMeta>, id: &'a str) -> &'a str {
    checks.get(id).map_or(id, |check| &check.title)
}

pub fn check_meta(check: &CheckInfo) -> CheckMeta {
    let text = check.text.as_deref().unwrap_or_default();
    let title = check_title(&check.check, check.source, text);
    CheckMeta {
        title: sanitize_line(&title),
        source: check.source,
    }
}
