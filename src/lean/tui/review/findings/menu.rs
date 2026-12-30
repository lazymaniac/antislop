//! The findings filter menu, on the pattern of the graph's: every row is a
//! checkbox of its own, and a set with nothing checked lets all pass.

use super::Filter;
use crate::lean::code_review::{Origin, Severity, Source};
use crate::lean::tui::review::movement::stepped;
use crossterm::event::KeyCode;
use std::collections::BTreeSet;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Choice {
    Severity(Severity),
    Origin(Origin),
    Source(&'static str),
    Check(String),
    Marked,
}

pub fn flip<T: Ord>(set: &mut BTreeSet<T>, value: T) {
    if !set.remove(&value) {
        set.insert(value);
    }
}

impl Choice {
    pub fn checked(&self, filter: &Filter) -> bool {
        match self {
            Self::Severity(severity) => filter.severities.contains(severity),
            Self::Origin(origin) => filter.origins.contains(origin),
            Self::Source(source) => filter.sources.contains(source),
            Self::Check(check) => filter.checks.contains(check),
            Self::Marked => filter.marked_only,
        }
    }

    fn toggle(&self, filter: &mut Filter) {
        match self {
            Self::Severity(severity) => flip(&mut filter.severities, *severity),
            Self::Origin(origin) => flip(&mut filter.origins, *origin),
            Self::Source(source) => flip(&mut filter.sources, source),
            Self::Check(check) => flip(&mut filter.checks, check.clone()),
            Self::Marked => filter.marked_only = !filter.marked_only,
        }
    }

    pub fn heading(&self) -> &'static str {
        match self {
            Self::Severity(_) => "Severity (none = all)",
            Self::Origin(_) => "Origin (none = all)",
            Self::Source(_) => "Source (none = all)",
            Self::Check(_) => "Check (none = all)",
            Self::Marked => "Marks",
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Menu {
    pub choices: Vec<Choice>,
    pub cursor: usize,
}

impl Menu {
    /// `held` are the sources of the review's checks, `checks` the ones that have
    /// findings.
    pub fn new(held: &BTreeSet<&str>, checks: BTreeSet<String>) -> Self {
        let severities = Severity::ALL.map(Choice::Severity);
        let origins = Origin::ALL.map(Choice::Origin);
        let sources = Source::NAMES.into_iter();
        let sources = sources.filter(|source| held.contains(source));
        let sources = sources.map(Choice::Source);
        let mut choices = vec![Choice::Marked];
        choices.extend(severities.into_iter().chain(origins).chain(sources));
        choices.extend(checks.into_iter().map(Choice::Check));
        Self { choices, cursor: 0 }
    }

    pub fn step(&mut self, down: bool) {
        self.cursor = stepped(self.cursor, self.choices.len(), down);
    }

    /// False when the key closes the menu.
    pub fn key(&mut self, code: KeyCode, filter: &mut Filter) -> bool {
        match code {
            KeyCode::Esc | KeyCode::Char('f' | 'q') => return false,
            KeyCode::Up | KeyCode::Char('k') => self.step(false),
            KeyCode::Down | KeyCode::Char('j') => self.step(true),
            KeyCode::Char(' ') | KeyCode::Enter => {
                if let Some(choice) = self.choices.get(self.cursor) {
                    choice.toggle(filter);
                }
            }
            KeyCode::Char('r') => *filter = Filter::default(),
            _ => {}
        }
        true
    }
}
