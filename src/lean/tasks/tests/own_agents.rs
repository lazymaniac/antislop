use super::*;
use crate::config::{OwnAgent, OwnAgents};

const REPORTER: &str = "Reads the menus";
const FIXER: &str = "Clear words";

fn own_agents() -> OwnAgents {
    let agent = |name: &str, changes_code| {
        let task = format!("{name} for people who see the application for the first time.");
        (name.to_owned(), OwnAgent { task, changes_code })
    };
    [agent(REPORTER, false), agent(FIXER, true)].into()
}

fn own(name: &str) -> OptionalAgent {
    OptionalAgent::Own(name.into())
}

fn writer() -> TaskContract {
    serde_json::from_value(json!({
        "id": "writer", "title": "Writer", "goal": "Fix the behavior",
        "kind": "implementation", "change_kind": "code",
        "acceptance_criteria": [{"id": "C1", "text": "The behavior works"}],
    }))
    .unwrap()
}

/// The ids of a plan, each with those it waits for.
fn order(tasks: &[TaskContract]) -> Vec<(&str, Vec<&str>)> {
    let order = tasks.iter().map(|task| {
        let waits = task.depends_on.iter().map(String::as_str);
        (task.id.as_str(), waits.collect())
    });
    order.collect()
}

#[test]
fn an_agent_that_changes_code_works_before_those_that_only_look() {
    let agents = AgentSet::NONE
        .with(OptionalAgent::SecurityPerformance)
        .with(own(REPORTER))
        .with(own(FIXER));
    let plan = with_gates(vec![writer()], &agents, &own_agents());
    validate(&plan).unwrap();
    let after_the_fixer = vec!["writer", "agent-clear-words"];
    assert_eq!(
        order(&plan),
        [
            ("writer", vec![]),
            ("agent-clear-words", vec!["writer"]),
            ("security-performance-audit", after_the_fixer.clone()),
            ("agent-reads-the-menus", after_the_fixer),
        ]
    );
    let (fixer, reporter) = (&plan[1], &plan[3]);
    assert!(fixer.changes_code() && !reporter.changes_code());
    assert_eq!(reporter.agent(), REPORTER);
    assert_eq!(reporter.title, REPORTER);
    assert!(reporter.goal.contains("for the first time"));
    assert_eq!(
        with_gates(plan.clone(), &agents, &own_agents()),
        plan,
        "adding the gates again changes nothing"
    );
}

#[test]
fn an_agent_that_is_not_chosen_or_was_deleted_gets_no_task() {
    let chosen = AgentSet::NONE.with(own(REPORTER));
    let plan = with_gates(vec![writer()], &chosen, &own_agents());
    assert_eq!(plan.len(), 2);
    for (agents, own) in [
        (&AgentSet::NONE, own_agents()),
        (&chosen, OwnAgents::default()),
    ] {
        let plan = with_gates(plan.clone(), agents, &own);
        assert_eq!(order(&plan), [("writer", vec![])]);
    }
}

#[test]
fn a_task_can_wait_for_the_agent() {
    let mut report = writer();
    report.id = "report".into();
    report.change_kind = ChangeKind::None;
    report.depends_on = vec!["agent-reads-the-menus".into()];
    let authored = vec![writer(), report];
    let chosen = AgentSet::NONE.with(own(REPORTER));
    let plan = with_gates(authored.clone(), &chosen, &own_agents());
    let waits = |plan: &[TaskContract]| {
        let report = plan.iter().find(|task| task.id == "report");
        report.unwrap().depends_on.clone()
    };
    assert_eq!(waits(&plan), ["agent-reads-the-menus"]);
    let plan = with_gates(authored, &AgentSet::NONE, &own_agents());
    assert_eq!(waits(&plan), ["writer"], "nobody else is left to wait for");
}

#[test]
fn a_contract_remembers_its_own_agent_and_the_others_do_not_mention_one() {
    let chosen = AgentSet::NONE.with(own(REPORTER));
    let plan = with_gates(vec![writer()], &chosen, &own_agents());
    let kept: Vec<_> = plan.iter().map(|task| json!(task)).collect();
    assert!(kept[0].get("own_agent").is_none());
    assert_eq!(kept[1]["own_agent"], REPORTER);
    let read: TaskContract = serde_json::from_value(kept[1].clone()).unwrap();
    assert_eq!(read, plan[1]);
}
