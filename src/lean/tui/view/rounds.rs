//! What became of a task round by round: which checks came back, which of
//! them the next result repaired and which keep coming back.

use super::super::super::tasks::{DETAIL_LIMIT, bound, status};
use super::{ReviewChecks, clean_line};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};

/// How a round ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RoundEnd {
    Approved,
    SentBack,
    /// It stopped before a verdict, and why.
    Stopped(String),
}

/// One round of a task, from its start to a verdict or a stop.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Round {
    pub number: u64,
    /// The checks that did not hold, with what the reviewer wrote on each.
    pub rejected: BTreeMap<String, String>,
    pub held: BTreeSet<String>,
    /// `None` while it is in work, and where no verdict is known.
    pub end: Option<RoundEnd>,
}

/// The rounds of one task, the oldest first.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Story {
    rounds: Vec<Round>,
}

impl Story {
    pub fn rounds(&self) -> &[Round] {
        &self.rounds
    }

    /// Whether anything happened that the card of the task does not show.
    pub fn is_worth_telling(&self) -> bool {
        let past = self.rounds.len().saturating_sub(1);
        self.rounds[..past].iter().any(|round| round.end.is_some())
            || self.rounds.iter().any(|round| !round.rejected.is_empty())
    }

    fn round(&mut self, number: u64) -> &mut Round {
        let at = self.rounds.partition_point(|round| round.number < number);
        if self
            .rounds
            .get(at)
            .is_none_or(|round| round.number != number)
        {
            let round = Round {
                number,
                ..Round::default()
            };
            self.rounds.insert(at, round);
        }
        &mut self.rounds[at]
    }

    /// The task stands at `state` in the round `number`. Returns whether the
    /// result of the round before just came back.
    pub(super) fn stands(&mut self, number: u64, state: &str, reason: Option<&str>) -> bool {
        // A task that starts over counts its rounds from the beginning.
        self.rounds.retain(|round| round.number <= number);
        if number == 0 {
            self.rounds.clear();
            return false;
        }
        let begins = self.rounds.last().is_none_or(|last| last.number < number);
        let mut came_back = false;
        if begins && let Some(last) = self.rounds.last_mut() {
            came_back = !last.rejected.is_empty() && last.end.is_none();
            if came_back {
                last.end = Some(RoundEnd::SentBack);
            }
        }
        let round = self.round(number);
        match state {
            status::WORKING | status::REVIEWING => round.end = None,
            status::APPROVED => round.end = Some(RoundEnd::Approved),
            _ if status::finished(state) => {
                let reason = clean_line(reason.unwrap_or_default());
                round.end = Some(RoundEnd::Stopped(bound(&reason, DETAIL_LIMIT)));
            }
            _ => {}
        }
        came_back
    }

    /// The reviewer settled `check`.
    pub(super) fn judge(&mut self, number: u64, check: &str, state: &str) {
        let round = self.round(number);
        if ReviewChecks::is_rejection(state) {
            round.held.remove(check);
            round.rejected.entry(check.to_owned()).or_default();
        } else {
            round.rejected.remove(check);
            round.held.insert(check.to_owned());
        }
    }

    /// The reviewer wrote down what is wrong. It comes before the checks are
    /// settled, and only the first finding of each is kept.
    pub(super) fn explain(&mut self, number: u64, findings: &[Value]) {
        let round = self.round(number);
        for finding in findings {
            let text = |name: &str| clean_line(finding[name].as_str().unwrap_or_default());
            let (check, issue) = (text("check"), text("issue"));
            if check.is_empty() || issue.is_empty() {
                continue;
            }
            let known = round.rejected.entry(check).or_default();
            if known.is_empty() {
                *known = bound(&issue, DETAIL_LIMIT);
            }
        }
    }

    /// The checks that came back earlier and hold since `round`.
    pub fn repaired(&self, round: &Round) -> Vec<&str> {
        let before = self.rounds.iter().rev();
        let before = before.filter(|other| other.number < round.number);
        let mut seen = BTreeSet::new();
        let mut repaired = Vec::new();
        for earlier in before {
            for check in earlier.rejected.keys() {
                if seen.insert(check) && round.held.contains(check) {
                    repaired.push(check.as_str());
                }
            }
            seen.extend(&earlier.held);
        }
        repaired.sort_unstable();
        repaired
    }

    /// What the latest review that sent something back did not accept.
    pub fn last_rejected(&self) -> Option<&BTreeMap<String, String>> {
        let mut rounds = self.rounds.iter().rev();
        let last = rounds.find(|round| !round.rejected.is_empty())?;
        Some(&last.rejected)
    }

    /// Whether `check` holds since it was judged last.
    pub fn holds(&self, check: &str) -> Option<bool> {
        self.rounds.iter().rev().find_map(|round| {
            let rejected = round.rejected.contains_key(check);
            (rejected || round.held.contains(check)).then_some(!rejected)
        })
    }

    /// The checks that came back more than once and do not hold yet, with
    /// how often, the most stubborn first.
    pub fn stubborn(&self) -> Vec<(&str, usize)> {
        let mut times = BTreeMap::<&str, usize>::new();
        for check in self.rounds.iter().flat_map(|round| round.rejected.keys()) {
            *times.entry(check).or_default() += 1;
        }
        let mut stubborn: Vec<_> = times
            .into_iter()
            .filter(|(check, times)| *times > 1 && self.holds(check) == Some(false))
            .collect();
        stubborn.sort_by_key(|(_, times)| std::cmp::Reverse(*times));
        stubborn
    }
}

/// Something that just happened to a task and is worth a scene.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Moment {
    Approved,
    SentBack,
}

impl Moment {
    /// So long it is shown.
    pub const LASTS_MS: i64 = 8_000;
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lean::tui::view::View;
    use serde_json::json;

    fn story(view: &View) -> &Story {
        &view.stories["t1"]
    }

    fn view() -> View {
        let mut view = View::default();
        view.apply(
            &json!({"seq": 1, "kind": "plan_proposed", "plan_id": "p", "payload": {
            "tasks": [{"id": "t1", "title": "Part", "goal": "g", "kind": "implementation",
                "change_kind": "code", "depends_on": []}]}}),
        );
        view.plan = Some("p".into());
        view
    }

    fn goes(view: &mut View, status: &str, round: u64, reason: Option<&str>) {
        view.apply(
            &json!({"seq": 2, "kind": "task", "plan_id": "p", "payload": {
            "id": "t1", "task": "uuid", "status": status, "round": round, "reason": reason}}),
        );
    }

    /// A review of `round`: what the reviewer wrote, then how it was settled.
    fn review(view: &mut View, round: u64, rejected: &[(&str, &str)], held: &[&str]) {
        goes(view, "reviewing", round, None);
        let turn = format!("review-{round}");
        let findings: Vec<_> = rejected
            .iter()
            .map(|(check, issue)| {
                json!({"id": check, "check": check, "severity": "high", "issue": issue,
                    "where": "a.rs:1"})
            })
            .collect();
        let text = json!({"type": "review", "report": "r",
            "verdict": {"approved": rejected.is_empty(), "findings": findings}});
        let role = json!({"role": "reviewer:t1", "provider": "claude"});
        for (kind, payload) in [
            ("turn_started", role),
            ("agent_final", json!({"text": text.to_string()})),
        ] {
            view.apply(
                &json!({"seq": 2, "kind": kind, "plan_id": "p", "turn_id": turn,
                "payload": payload}),
            );
        }
        let rejected = rejected.iter().map(|(check, _)| (*check, "issue"));
        for (check, status) in rejected.chain(held.iter().map(|check| (*check, "ok"))) {
            view.apply(
                &json!({"seq": 2, "kind": "check", "plan_id": "p", "payload": {
                "id": "t1", "task": "uuid", "round": round, "check": check, "status": status}}),
            );
        }
    }

    #[test]
    fn the_story_tells_what_came_back_what_was_repaired_and_what_never_holds() {
        let mut view = view();
        goes(&mut view, "working", 1, None);
        assert!(!story(&view).is_worth_telling());
        review(&mut view, 1, &[("C1", "one"), ("C2", "two")], &["C3"]);
        goes(&mut view, "working", 2, None);
        review(&mut view, 2, &[("C2", "still two")], &["C1", "C3"]);
        goes(&mut view, "working", 3, None);
        let told = story(&view);
        assert!(told.is_worth_telling());
        let [first, second, third] = told.rounds() else {
            panic!("{told:?}");
        };
        assert_eq!(first.end, Some(RoundEnd::SentBack));
        assert_eq!(first.rejected["C1"], "one");
        assert_eq!(second.rejected["C2"], "still two");
        assert_eq!(told.repaired(second), ["C1"]);
        assert_eq!((third.end.clone(), third.rejected.len()), (None, 0));
        assert_eq!(told.stubborn(), [("C2", 2)]);
        assert_eq!(told.holds("C1"), Some(true));
        assert_eq!(told.holds("C2"), Some(false));
        assert_eq!(told.holds("C9"), None);

        review(&mut view, 3, &[], &["C1", "C2", "C3"]);
        goes(&mut view, "approved", 3, None);
        let told = story(&view);
        let last = told.rounds().last().unwrap();
        assert_eq!(last.end, Some(RoundEnd::Approved));
        // What the round before had repaired is not repaired again.
        assert_eq!(told.repaired(last), ["C2"]);
        assert!(told.stubborn().is_empty());
    }

    #[test]
    fn a_stop_ends_a_round_a_retry_goes_on_and_a_restart_forgets() {
        let mut view = view();
        goes(&mut view, "working", 1, None);
        goes(&mut view, "failed", 1, Some("the CLI\u{1b}[31m went away"));
        let end = story(&view).rounds()[0].end.clone();
        assert_eq!(end, Some(RoundEnd::Stopped("the CLI went away".into())));
        // The same round goes on.
        goes(&mut view, "working", 1, None);
        assert_eq!(story(&view).rounds()[0].end, None);
        goes(&mut view, "failed", 1, Some("again"));
        goes(&mut view, "working", 2, None);
        assert_eq!(story(&view).rounds().len(), 2);
        assert!(story(&view).is_worth_telling());
        // A task that starts over has no past.
        goes(&mut view, "working", 1, None);
        assert_eq!(story(&view).rounds().len(), 1);
        goes(&mut view, "queued", 0, None);
        assert!(story(&view).rounds().is_empty());
        assert_eq!(view.moment("t1"), None);
    }

    #[test]
    fn a_verdict_that_outlives_its_round_is_not_mixed_with_the_next() {
        let mut view = view();
        review(&mut view, 1, &[("C1", "one")], &[]);
        goes(&mut view, "working", 2, None);
        // The daemon tells the state of a check again: nothing gets lost.
        view.apply(
            &json!({"seq": 2, "kind": "check", "plan_id": "p", "payload": {
            "id": "t1", "task": "uuid", "round": 1, "check": "C1", "status": "issue"}}),
        );
        let rounds = story(&view).rounds();
        assert_eq!(rounds[0].rejected["C1"], "one");
        assert!(rounds[1].rejected.is_empty());
    }
}
