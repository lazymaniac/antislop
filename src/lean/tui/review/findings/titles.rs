//! What a check is called on the screen.

use super::super::reply::CheckInfo;
use crate::config::review_risks::problem_of;
use crate::lean::code_review::Source;
use crate::lean::tasks::PREDEFINED_AGENT_POOL;
use crate::lean::tui::sanitize::sanitize_line;

#[derive(Debug, Clone, PartialEq)]
pub struct CheckMeta {
    pub title: String,
    pub source: Option<Source>,
}

pub fn check_meta(check: &CheckInfo) -> CheckMeta {
    CheckMeta {
        title: sanitize_line(&title(check)),
        source: check.source,
    }
}

fn title(check: &CheckInfo) -> String {
    let id = check.check.as_str();
    let text = check.text.as_deref().unwrap_or_default();
    match check.source {
        Some(Source::Risk(_)) => format!("{id} {}", problem_of(text)),
        Some(Source::Hygiene) => format!("{id} {text}"),
        Some(Source::Command) => text.to_owned(),
        Some(Source::Size) => size_title(id),
        Some(Source::Gate(_)) => gate_title(id),
        None => id.to_owned(),
    }
}

/// `size:function_lines` reads as "Function lines".
fn size_title(id: &str) -> String {
    let name = id.trim_start_matches("size:").replace('_', " ");
    let mut letters = name.chars();
    let first = letters.next().map(|first| first.to_ascii_uppercase());
    first.into_iter().chain(letters).collect()
}

fn gate_title(id: &str) -> String {
    let agent = id.trim_start_matches("gate:");
    let known = PREDEFINED_AGENT_POOL.iter().find(|known| known.id == agent);
    known.map_or_else(|| id.to_owned(), |known| known.title.to_owned())
}
