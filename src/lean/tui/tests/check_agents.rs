//! How the agents of a code review are named and listed, and what they are
//! shown to work on.

use super::*;
use crate::lean::code_review::{AgentWork, Step, SUMMARY_ROLE};
use crate::lean::tui::graph::{agent_heading, Graph};
use crate::lean::tui::palette::{Kind, Picker};
use crate::lean::tui::view::{agent_name, View};
use crate::lean::tui::work_units::{WorkUnitId, WorkUnits};
use crate::lean::tui::{workbench, Theme};
use serde_json::{json, Value};
use std::collections::BTreeSet;

mod findings;

fn event(seq: u64, kind: &str, turn: &str, payload: Value) -> Value {
    json!({"seq": seq, "kind": kind, "turn_id": turn, "created_ms": seq, "payload": payload})
}

/// The events of a turn that runs. Turns of one agent have different `seq`s.
fn started(seq: u64, role: &str) -> [Value; 2] {
    let payload = json!({"role": role, "provider": "codex"});
    let turn = format!("{role}@{seq}");
    [
        event(seq, "turn_queued", &turn, payload.clone()),
        event(seq + 1, "turn_started", &turn, payload),
    ]
}

fn finished(seq: u64, role: &str, started: u64) -> Value {
    let payload = json!({"role": role, "status": "done"});
    event(seq, "turn_finished", &format!("{role}@{started}"), payload)
}

fn work(step: Step, place: &str) -> AgentWork {
    AgentWork {
        step,
        place: place.into(),
        topics: vec!["tests".into(), "code quality".into()],
        list: 2,
        lists: 4,
        findings: 3,
    }
}

fn takes_up(seq: u64, role: &str, work: &AgentWork) -> Value {
    let mut payload = serde_json::to_value(work).unwrap();
    payload["role"] = role.into();
    event(seq, "code_review_work", "", payload)
}

/// Agents of `roles` that each work on a directory of their own.
fn reviewing(roles: &[&str]) -> View {
    let mut view = View::default();
    for (index, role) in roles.iter().enumerate() {
        let seq = index as u64 * 3 + 1;
        let step = match role.starts_with("code-reviewer:") {
            true => Step::Check,
            false => Step::Confirm,
        };
        let place = format!("src/part{index} (8 files)");
        view.apply(&takes_up(seq, role, &work(step, &place)));
        for turn in started(seq + 1, role) {
            view.apply(&turn);
        }
    }
    view
}

/// The review agents of the sidebar, each of which has one row of its own.
fn listed(view: &View) -> Vec<String> {
    let rows = workbench::sidebar(view).into_iter();
    let agents = rows.filter(|row| row.stage && row.key != "orchestrator");
    agents.map(|row| row.key).collect()
}

#[test]
fn review_agents_have_names_that_say_what_they_do() {
    for (role, name) in [
        ("code-reviewer:3", "code reviewer 3"),
        ("code-verifier:3", "fact checker 3"),
        ("code-reviewer:project", "project tester"),
        ("code-verifier:project", "project fact checker"),
        ("code-verifier:fixes", "fix checker"),
        (SUMMARY_ROLE, "review summary writer"),
    ] {
        assert_eq!(agent_name(role), name);
    }
}

/// Earlier versions started an agent for each part; a session that was
/// reviewed so has hundreds of their turns in its history.
#[test]
fn agents_of_a_single_part_leave_with_their_turn() {
    let mut view = View::default();
    let mut seq = 1;
    for part in 0..300 {
        for prefix in ["code-check", "code-confirm"] {
            let role = format!("{prefix}:{part}");
            started(seq, &role).iter().for_each(|turn| view.apply(turn));
            view.apply(&finished(seq + 2, &role, seq));
            seq += 3;
        }
    }
    assert!(view.agents.is_empty(), "{:?}", view.agents.keys());
    assert!(listed(&view).is_empty());
}

#[test]
fn a_reviewer_stays_listed_while_its_work_changes() {
    let role = "code-reviewer:1";
    let mut view = reviewing(&[role]);
    view.apply(&finished(4, role, 2));
    assert_eq!(view.agents.keys().collect::<Vec<_>>(), [role]);
    view.apply(&takes_up(
        5,
        role,
        &work(Step::Check, "src/other (2 files)"),
    ));
    started(6, role).iter().for_each(|turn| view.apply(turn));

    let agent = &view.agents[role];
    assert!(agent.running);
    assert_eq!(agent.review.as_ref().unwrap().place, "src/other (2 files)");
    assert_eq!(listed(&view), [role]);
}

#[test]
fn a_desk_is_one_unit_named_after_the_place_it_looks_at() {
    let roles = [
        "code-reviewer:10",
        "code-verifier:10",
        "code-reviewer:2",
        "code-reviewer:project",
    ];
    let view = reviewing(&roles);
    let units = WorkUnits::new(&view);
    let desks = units.units.iter();
    let desks: Vec<(&str, &str)> = desks
        .filter_map(|unit| match &unit.id {
            WorkUnitId::ReviewDesk(desk) => Some((desk.as_str(), unit.title.as_str())),
            _ => None,
        })
        .collect();
    let titles: BTreeSet<_> = desks.iter().copied().collect();
    assert_eq!(titles.len(), 3, "{desks:?}");
    assert!(desks.iter().all(|(_, title)| title.starts_with("src/part")));
    let order: Vec<&str> = desks.iter().map(|(desk, _)| *desk).collect();
    let place = |desk| order.iter().position(|other| *other == desk);
    assert!(place("2") < place("10"), "{order:?}");
}

#[test]
fn an_open_card_names_the_agent_and_its_state() {
    let view = reviewing(&["code-reviewer:7"]);
    let theme = Theme::new(true, false);
    let heading = agent_heading(&view, "code-reviewer:7", &theme);
    assert_eq!(heading, "code reviewer 7 · working");
}

#[test]
fn every_listing_shows_each_review_agent_once() {
    let roles = ["code-reviewer:1", "code-verifier:1", "code-reviewer:2"];
    let view = reviewing(&roles);
    let cards: BTreeSet<_> = Graph::new(&view)
        .nodes
        .iter()
        .map(|node| node.key.clone())
        .collect();
    // The two agents at a desk share a card.
    let expected = ["code-reviewer:1", "code-reviewer:2", "orchestrator"];
    assert_eq!(cards, expected.map(String::from).into());
    assert_eq!(listed(&view), roles);
    let picked = Picker::new(Kind::Agents).items(&view);
    for role in roles {
        let name = agent_name(role);
        let shown = picked
            .iter()
            .filter(|(label, _)| label.to_lowercase().starts_with(&name));
        assert_eq!(shown.count(), 1, "{name}: {picked:?}");
    }
}

#[test]
fn the_graph_says_what_a_desk_works_on() {
    let mut app = App::test_app();
    app.view = reviewing(&["code-reviewer:1", "code-verifier:1"]);
    app.select_node("code-reviewer:1".into());
    let drawn = screen(&mut app, 140, 40);
    for words in [
        "src/part0 (8 files)",
        "Code reviewer 1: looks at tests,",
        "Fact checker 1: tests 3 findings",
    ] {
        assert!(drawn.contains(words), "{words:?} missing in\n{drawn}");
    }
}

#[test]
fn the_sidebar_says_what_a_desk_works_on() {
    let view = reviewing(&["code-verifier:1"]);
    let rows = workbench::sidebar(&view).into_iter();
    let labels: Vec<String> = rows.map(|row| row.label).collect();
    for words in ["src/part0 (8 files)", "  tests 3 findings found here"] {
        assert!(labels.iter().any(|label| label == words), "{labels:?}");
    }
}

#[test]
fn entries_of_other_agents_stay_after_their_turns() {
    let mut view = View::default();
    let roles = ["worker:t1", "reviewer:t1", "planner", "auditor"];
    for (index, role) in roles.into_iter().enumerate() {
        let seq = index as u64 * 3 + 1;
        for turn in started(seq, role) {
            view.apply(&turn);
        }
        view.apply(&finished(seq + 2, role, seq));
    }
    let kept: BTreeSet<_> = view.agents.keys().map(String::as_str).collect();
    assert_eq!(kept, roles.into());
    assert!(roles.iter().all(|role| view.agents[*role].turns == 1));
}

#[test]
fn unblock_on_a_review_agent_targets_that_agent_not_the_orchestrator() {
    let mut app = App::test_app();
    app.view = reviewing(&["code-reviewer:1"]);
    app.select_node("code-reviewer:1".into());
    app.open_unblock(None);
    let modal = app.unblock.as_ref().expect("review agent unblock modal");
    assert_eq!(modal.task, "code-reviewer:1");
    assert_eq!(modal.title, "Code reviewer 1");
    assert_eq!(modal.choices.len(), 1);
    assert_eq!(
        modal.choices[0].action,
        crate::lean::RecoveryAction::RestartAgent
    );

    app.unblock = None;
    app.open_unblock(Some("code-verifier:1".into()));
    let modal = app.unblock.as_ref().expect("named verifier unblock modal");
    assert_eq!(modal.task, "code-verifier:1");
    assert_eq!(modal.title, "Fact checker 1");
}

fn screen(app: &mut App, width: u16, height: u16) -> String {
    let terminal = drawn_app(app, width, height);
    let cells = terminal.backend().buffer().content.chunks(width.into());
    let rows = cells.map(|row| row.iter().map(|cell| cell.symbol()).collect::<String>());
    rows.collect::<Vec<_>>().join("\n")
}
