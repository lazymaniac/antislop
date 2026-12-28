//! Which findings the list shows. A set with nothing in it lets all pass.

use super::{CheckMeta, Finding};
use crate::lean::code_review::{Origin, Severity, admits, mentions};
use crate::lean::tui::InputBuffer;
use std::collections::BTreeSet;

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Filter {
    pub severities: BTreeSet<Severity>,
    pub origins: BTreeSet<Origin>,
    /// [`crate::lean::code_review::Source::name`]s.
    pub sources: BTreeSet<&'static str>,
    pub checks: BTreeSet<String>,
    pub marked_only: bool,
    /// Matches a path, a check or a finding number.
    pub text: InputBuffer,
}

impl Filter {
    pub fn passes(&self, finding: &Finding, check: Option<&CheckMeta>, marked: bool) -> bool {
        let source = check.and_then(|check| check.source);
        admits(&self.severities, &finding.severity)
            && admits(&self.origins, &finding.origin)
            && (self.sources.is_empty()
                || source.is_some_and(|source| self.sources.contains(source.name())))
            && self.admits_check(finding)
            && (marked || !self.marked_only)
            && self.matches_text(finding, check)
    }

    fn admits_check(&self, finding: &Finding) -> bool {
        let mut wanted = self.checks.iter();
        self.checks.is_empty() || wanted.any(|check| finding.found_by(check))
    }

    fn matches_text(&self, finding: &Finding, check: Option<&CheckMeta>) -> bool {
        let title = check.map_or("", |check| check.title.as_str());
        let number = format!("F{}", finding.number);
        let fields = [&finding.location(), &finding.check, title, &number];
        mentions(&fields, &self.text.text.to_lowercase())
    }

    /// What is filtered, for the line above the list; empty when nothing is.
    pub fn describe(&self) -> String {
        let severities = self.severities.iter().map(|severity| severity.name());
        let origins = self.origins.iter().map(|origin| origin.name());
        let mut parts: Vec<&str> = severities.chain(origins).collect();
        parts.extend(self.sources.iter().copied());
        parts.extend(self.checks.iter().map(String::as_str));
        parts.extend(self.marked_only.then_some("marked"));
        let text = format!("/{}", self.text.text);
        parts.extend((!self.text.is_empty()).then_some(text.as_str()));
        parts.join(", ")
    }
}
