//! What a review looks for: what makes code good, what makes it unsafe, or both.

use super::{Check, Source};
use crate::config::WorkKind;
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Topic {
    /// Stored and sent under the name it had while it was alone.
    #[default]
    #[serde(rename = "everything", alias = "quality")]
    Quality,
    /// Weaknesses in the code, and dependencies that are behind or unsafe.
    Security,
    Both,
}

impl Topic {
    const ALL: [Self; 3] = [Self::Quality, Self::Security, Self::Both];

    /// The topic of a stored review, told from its checks.
    pub fn of(inventory: &[Check]) -> Self {
        let sources = || inventory.iter().map(|check| check.source);
        if !sources().any(|source| source == Source::Security) {
            Self::Quality
        } else if sources().all(belongs_to_security) {
            Self::Security
        } else {
            Self::Both
        }
    }

    /// What a request leaves out, so that a daemon from before reads it.
    pub fn is_quality(&self) -> bool {
        *self == Self::Quality
    }

    pub fn includes_security(self) -> bool {
        self != Self::Quality
    }

    pub fn turned(self, back: bool) -> Self {
        let step = if back { Self::ALL.len() - 1 } else { 1 };
        Self::ALL[(self as usize + step) % Self::ALL.len()]
    }
}

/// Whether a review that looks only for security asks checks of this source.
fn belongs_to_security(source: Source) -> bool {
    match source {
        Source::Security | Source::Dependency => true,
        Source::Risk(kind) | Source::Gate(kind) => kind == WorkKind::SecurityPerformance,
        Source::Size | Source::Command | Source::Hygiene => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_arrows_go_round_the_topics_and_a_stored_one_keeps_its_name() {
        for (topic, next, stored) in [
            (Topic::Quality, Topic::Security, "\"everything\""),
            (Topic::Security, Topic::Both, "\"security\""),
            (Topic::Both, Topic::Quality, "\"both\""),
        ] {
            assert_eq!(topic.turned(false), next);
            assert_eq!(next.turned(true), topic);
            assert_eq!(serde_json::to_string(&topic).unwrap(), stored);
            assert_eq!(serde_json::from_str::<Topic>(stored).unwrap(), topic);
        }
    }
}
