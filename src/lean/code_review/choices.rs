//! What the user chooses for a review besides its scope. The number of
//! reviewers and the severities may change while the review runs.

use super::{Scope, Topic};
use serde::{Deserialize, Serialize};

/// How many reviewers work at the same time unless the user chooses otherwise.
pub const DEFAULT_REVIEWERS: u32 = 16;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Choices {
    /// How many reviewers work at the same time, at least one.
    pub reviewers: u32,
    /// Whether findings of low severity are reported.
    pub trifles: bool,
    /// What the review looks for, which stays as it was started.
    #[serde(default, skip_serializing_if = "Topic::is_quality")]
    pub topic: Topic,
}

impl Choices {
    /// A change is small, so trifles in it are few and cheap to fix at once. In
    /// a whole project they bury what matters.
    pub fn for_scope(scope: &Scope) -> Self {
        Self::usual(scope, Topic::Quality)
    }

    /// A review only for security reports everything: a dependency that is only
    /// a little behind is a low finding, and all of them are to be raised.
    pub fn usual(scope: &Scope, topic: Topic) -> Self {
        Self {
            reviewers: DEFAULT_REVIEWERS,
            trifles: scope.is_change() || topic == Topic::Security,
            topic,
        }
    }

    /// The next larger or smaller number of reviewers. The steps grow with the
    /// number, which has no upper limit.
    pub fn stepped(self, more: bool) -> Self {
        let step = |number: u32| (1 << (31 - number.max(1).leading_zeros())).max(4) / 4;
        let reviewers = if more {
            self.reviewers.saturating_add(step(self.reviewers))
        } else {
            let below = self.reviewers.saturating_sub(1);
            self.reviewers.saturating_sub(step(below)).max(1)
        };
        Self { reviewers, ..self }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_steps_lead_up_and_back_through_the_same_numbers() {
        let start = Choices {
            reviewers: 1,
            ..Choices::for_scope(&Scope::Project)
        };
        let mut up = vec![start];
        for _ in 0..18 {
            up.push(up[up.len() - 1].stepped(true));
        }
        let numbers: Vec<u32> = up.iter().map(|choices| choices.reviewers).collect();
        assert_eq!(numbers[..12], [1, 2, 3, 4, 5, 6, 7, 8, 10, 12, 14, 16]);
        assert_eq!(numbers[12..], [20, 24, 28, 32, 40, 48, 56]);
        for pair in up.windows(2) {
            assert_eq!(pair[1].stepped(false), pair[0]);
        }
        assert_eq!(start.stepped(false), start);
    }

    #[test]
    fn only_a_change_reports_trifles_unless_told_so() {
        assert!(Choices::for_scope(&Scope::WorkingDiff).trifles);
        assert!(!Choices::for_scope(&Scope::Project).trifles);
        assert!(Choices::usual(&Scope::Project, Topic::Security).trifles);
        assert!(!Choices::usual(&Scope::Project, Topic::Both).trifles);
    }
}
