//! Fixing the marked findings in rounds, as the Fix tab starts, changes and ends
//! it.

use super::{Act, ReviewScreen};
use crate::lean::code_review::FixRounds;
use crate::lean::tui::review::{FixButton, Held};

const OBSERVER: &str = "An observer cannot change the rounds of a fix.";

impl ReviewScreen {
    /// How the review is fixed in rounds, while it is.
    pub fn fix_rounds(&self) -> Option<&FixRounds> {
        match &self.held {
            Held::Review(review) => review.rounds.as_ref(),
            _ => None,
        }
    }

    /// Whether the plans of the rounds start without the user.
    pub fn accepts_plans(&self) -> bool {
        let running = self.fix_rounds().map(|rounds| rounds.accept_plans);
        running.unwrap_or(self.fix.accept_plans)
    }

    /// The rounds as a confirmation would start them.
    pub(super) fn wanted_rounds(&self) -> FixRounds {
        FixRounds {
            agents: self.fix.agents.clone(),
            accept_plans: self.fix.accept_plans,
        }
    }

    /// Changes who accepts the plans, of running rounds too.
    pub(super) fn turn_plan_approval(&mut self) -> Act {
        let accept_plans = !self.accepts_plans();
        let Some(rounds) = self.fix_rounds() else {
            if matches!(self.fix_button(), FixButton::Queue(_)) {
                self.fix.accept_plans = accept_plans;
            }
            return Act::None;
        };
        let changed = FixRounds {
            accept_plans,
            ..rounds.clone()
        };
        self.change_rounds(Some(changed))
    }

    pub(super) fn end_rounds(&mut self) -> Act {
        match self.fix_rounds() {
            Some(_) => self.change_rounds(None),
            None => Act::None,
        }
    }

    fn change_rounds(&mut self, rounds: Option<FixRounds>) -> Act {
        if self.observer {
            self.hint = Some(OBSERVER.into());
            return Act::None;
        }
        Act::Rounds(rounds)
    }
}
