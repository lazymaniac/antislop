//! What a check is called on the screen.

use super::super::reply::CheckInfo;
use crate::lean::code_review::{Source, check_title};
use crate::lean::tui::sanitize::sanitize_line;

#[derive(Debug, Clone, PartialEq)]
pub struct CheckMeta {
    pub title: String,
    pub source: Option<Source>,
}

pub fn check_meta(check: &CheckInfo) -> CheckMeta {
    let text = check.text.as_deref().unwrap_or_default();
    let title = check_title(&check.check, check.source, text);
    CheckMeta {
        title: sanitize_line(&title),
        source: check.source,
    }
}
