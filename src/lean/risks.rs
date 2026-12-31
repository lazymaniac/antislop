//! What a reviewer goes through for a task, each check with its id and the text
//! the reviewer reads.
//!
//! What the settings say is stored with the task when its first review starts,
//! so `default_*`, what antislop ships, is only for tasks from before that and
//! for tests.

use crate::config::review_risks::{effective, render_check};
use crate::config::{Config, EVERY_CHANGE, WorkKind};
use crate::lean::prompts::STATIC_CHECKS_SUMMARY;
use crate::lean::tasks::{
    CONTEXT_CHECK, TaskContract, hygiene_obligations, task_review_applies, work_kind_name,
};

/// The static-analysis risks: all that a `code_quality` gate answers for when
/// only static checks are chosen.
const STATIC_CHECKS_RISKS: &[&str] = &["R181", "R183", "R184", "R186"];

fn runs_static_checks_only(task: &TaskContract) -> bool {
    task.kind == WorkKind::CodeQuality
        && task.quality_gate
        && task.summary.as_deref() == Some(STATIC_CHECKS_SUMMARY)
}

/// The risks of one kind of work, in the order of the library.
pub fn effective_for_kind(config: &Config, kind: WorkKind) -> Vec<(String, String)> {
    risks_of_agent(config, work_kind_name(kind))
}

fn risks_of_agent(config: &Config, agent: &str) -> Vec<(String, String)> {
    effective(config, agent).iter().map(render_check).collect()
}

pub fn default_for_kind(kind: WorkKind) -> Vec<(String, String)> {
    effective_for_kind(Config::shipped(), kind)
}

/// The risks of the agent that does the task. A review that the user asks for
/// has no more than these.
pub fn risks_of_task(config: &Config, task: &TaskContract) -> Vec<(String, String)> {
    let mut risks = risks_of_agent(config, task.agent());
    if runs_static_checks_only(task) {
        risks.retain(|(id, _)| STATIC_CHECKS_RISKS.contains(&id.as_str()));
    }
    risks
}

/// All that the reviewer of a task goes through: its risks, then the checks of
/// every change. Work without code has only the one on texts.
pub fn effective_for_task(config: &Config, task: &TaskContract) -> Vec<(String, String)> {
    let changes_code = task_review_applies(task);
    let every_change = hygiene_obligations().into_iter().filter(|(id, _)| {
        (changes_code || id == CONTEXT_CHECK) && config.has_check(EVERY_CHANGE, id, true)
    });
    let mut checks = risks_of_task(config, task);
    checks.extend(every_change);
    checks
}

pub fn default_for_task(task: &TaskContract) -> Vec<(String, String)> {
    effective_for_task(Config::shipped(), task)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lean::tasks::HYGIENE_OBLIGATION_IDS;
    use std::collections::BTreeSet;

    #[test]
    fn every_risk_has_exactly_one_kind_and_every_kind_has_risks() {
        let all: Vec<_> = WorkKind::ALL
            .into_iter()
            .flat_map(|kind| {
                crate::config::shipped_review_risks()
                    .get(&kind)
                    .into_iter()
                    .flatten()
                    .map(move |check| (kind, check))
            })
            .collect();
        let ids: BTreeSet<_> = all.iter().map(|(_, check)| check.id.as_str()).collect();
        assert_eq!(ids.len(), all.len(), "ids are unique");
        assert_eq!(all.len(), 109, "the shipped catalog has 109 rows");
        let shared: usize = WorkKind::ALL
            .into_iter()
            .map(|kind| default_for_kind(kind).len())
            .sum();
        assert_eq!(shared, all.len(), "no risk is left out or doubled");
        for kind in WorkKind::ALL {
            if kind == WorkKind::UiDesign {
                assert!(default_for_kind(kind).is_empty());
            } else {
                assert!(!default_for_kind(kind).is_empty(), "{kind:?} has no risks");
            }
        }
        let light_ids: Vec<_> = default_for_kind(WorkKind::CodeQuality)
            .into_iter()
            .map(|(id, _)| id)
            .filter(|id| STATIC_CHECKS_RISKS.contains(&id.as_str()))
            .collect();
        assert_eq!(light_ids, STATIC_CHECKS_RISKS);
    }

    #[test]
    fn final_stage_workers_know_the_failure_and_compatibility_checks() {
        for (kind, id, duty) in [
            (WorkKind::CodeQuality, "R331", "say what failed and on what"),
            (WorkKind::Testing, "R332", "callers from before a change"),
            (WorkKind::Testing, "R031", "a test for every fixed bug"),
        ] {
            let mut gates = crate::lean::tasks::GATES.iter();
            let gate = gates.find(|gate| gate.kind == kind).unwrap();
            assert!(gate.focus.contains(duty), "{}", gate.focus);
            assert!(default_for_kind(kind).iter().any(|(known, _)| known == id));
        }
        assert!(!STATIC_CHECKS_RISKS.contains(&"R331"));
    }

    fn task(kind: WorkKind) -> TaskContract {
        serde_json::from_value(serde_json::json!({
            "id": "risk-task",
            "title": "Risk task",
            "acceptance_criteria": [{"id": "C1", "text": "criteria"}],
            "goal": "goal",
            "change_kind": "code",
            "kind": kind
        }))
        .unwrap()
    }

    fn static_checks_gate() -> TaskContract {
        TaskContract {
            quality_gate: true,
            summary: Some(STATIC_CHECKS_SUMMARY.into()),
            ..task(WorkKind::CodeQuality)
        }
    }

    fn ids(checks: &[(String, String)]) -> Vec<&str> {
        checks.iter().map(|(id, _)| id.as_str()).collect()
    }

    fn switched(group: &str, id: &str, on: bool) -> Config {
        let mut config = Config::example();
        config
            .checks
            .insert(group.into(), [(id.to_owned(), on)].into());
        config
    }

    #[test]
    fn a_task_is_checked_for_its_risks_and_then_like_every_change() {
        let mut task = task(WorkKind::Testing);
        let config = Config::example();
        let risks = effective_for_kind(&config, WorkKind::Testing);
        let every_change = HYGIENE_OBLIGATION_IDS.to_vec();
        let expected = [ids(&risks), every_change].concat();
        assert_eq!(ids(&effective_for_task(&config, &task)), expected);
        assert_eq!(risks_of_task(&config, &task), risks);

        task.change_kind = crate::lean::tasks::ChangeKind::None;
        let expected = [ids(&risks), vec![CONTEXT_CHECK]].concat();
        assert_eq!(ids(&effective_for_task(&config, &task)), expected);
    }

    #[test]
    fn a_check_that_is_switched_off_reaches_neither_the_prompt_nor_the_verdict() {
        let task = task(WorkKind::Testing);
        for (group, id) in [("testing", "R031"), (EVERY_CHANGE, "H004")] {
            let checks = effective_for_task(&switched(group, id, false), &task);
            assert_eq!(checks.len() + 1, default_for_task(&task).len());
            let prompt = crate::lean::tasks::reviewer_prompt("p", &task, "report", None, &checks);
            assert!(!prompt.contains(&format!("- {id}:")), "{prompt}");
            let owed = crate::lean::tasks::obligations_for(&task, &checks);
            assert!(!ids(&owed).contains(&id));
        }
    }

    #[test]
    fn a_static_checks_gate_answers_for_no_other_risks() {
        let gate = static_checks_gate();
        let config = switched("code_quality", "R031", true);
        assert_eq!(ids(&risks_of_task(&config, &gate)), STATIC_CHECKS_RISKS);
        let config = switched("code_quality", "R184", false);
        let left = ["R181", "R183", "R186"];
        assert_eq!(ids(&risks_of_task(&config, &gate)), left);
    }
}
