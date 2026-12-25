use super::*;
use crate::lean::tui::graph::{Graph, agent_heading};
use crate::lean::tui::palette::{Kind, Picker};
use crate::lean::tui::view::{CODE_CHECKS, Usage, View, agent_name};
use crate::lean::tui::{Theme, work_units, workbench};
use serde_json::{Value, json};
use std::collections::BTreeSet;

#[path = "check_agents/following.rs"]
mod following;

const PROMPT_BYTES: u64 = 400;
const ANSWER_BYTES: u64 = 40;

fn event(seq: u64, kind: &str, turn: &str, payload: Value) -> Value {
    json!({"seq": seq, "kind": kind, "turn_id": turn, "created_ms": seq, "payload": payload})
}

fn started(seq: u64, role: &str) -> [Value; 2] {
    let payload = json!({"role": role, "provider": "codex"});
    [
        event(seq, "turn_queued", role, payload.clone()),
        event(seq + 1, "turn_started", role, payload),
    ]
}

fn finished(seq: u64, role: &str, status: &str) -> Value {
    let payload = json!({"role": role, "status": status, "error": "boom",
        "prompt_bytes": PROMPT_BYTES, "answer_bytes": ANSWER_BYTES});
    event(seq, "turn_finished", role, payload)
}

fn large_review() -> View {
    let mut view = View::default();
    let mut seq = 1;
    for part in 0..=500 {
        for prefix in ["code-check", "code-confirm"] {
            let role = format!("{prefix}:{part}");
            for turn in started(seq, &role) {
                view.apply(&turn);
            }
            if part < 500 {
                let status = if part == 7 { "failed" } else { "done" };
                view.apply(&finished(seq + 2, &role, status));
            }
            seq += 3;
        }
    }
    view
}

fn expected_keys() -> BTreeSet<String> {
    ["code-check:500", "code-confirm:500", CODE_CHECKS]
        .map(str::to_owned)
        .into()
}

#[test]
fn check_agents_leave_no_entries() {
    let view = large_review();
    assert_eq!(
        view.agents.keys().cloned().collect::<BTreeSet<_>>(),
        expected_keys()
    );
    let total = &view.agents[CODE_CHECKS];
    assert_eq!(total.turns, 1000);
    assert_eq!(total.busy_ms, 1000);
    assert!(!total.running);
    assert_eq!(total.activity, "✗ failed: boom");
    assert_eq!(
        total.usage(),
        Usage::Estimated {
            tokens_in: 1000 * PROMPT_BYTES / 4,
            tokens_out: 1000 * ANSWER_BYTES / 4,
        }
    );
    assert!(view.agents["code-check:500"].running);
    assert_listed_agents(&view);
}

fn assert_listed_agents(view: &View) {
    let mut expected = expected_keys();
    expected.insert("orchestrator".into());
    let graph = Graph::new(view);
    let cards: BTreeSet<_> = graph.nodes.iter().map(|node| node.key.clone()).collect();
    assert_eq!(cards, expected);
    let listed: BTreeSet<_> = workbench::sidebar(view)
        .into_iter()
        .map(|row| row.key)
        .filter(|key| key != "conversation")
        .collect();
    assert_eq!(listed, expected);
    let picked: Vec<_> = Picker::new(Kind::Agents)
        .items(view)
        .into_iter()
        .map(|(label, _)| label)
        .collect();
    let names = expected.iter().map(|key| agent_name(key));
    assert_eq!(picked.len(), expected.len(), "{picked:?}");
    for name in names {
        assert!(picked.iter().any(|label| label.to_lowercase() == name));
    }
    assert_eq!(work_units::WorkUnits::new(view).units.len(), expected.len());
}

#[test]
fn check_agents_have_readable_names() {
    assert_eq!(agent_name("code-check:12"), "code check 12");
    assert_eq!(agent_name("code-confirm:12"), "confirm 12");
    assert_eq!(agent_name(CODE_CHECKS), "code checks");
}

#[test]
fn a_replayed_turn_cut_off_or_without_its_start_is_collected() {
    let mut view = View::default();
    for turn in started(1, "code-check:1") {
        view.apply(&turn);
    }
    view.apply(&finished(3, "code-check:1", "interrupted"));
    view.apply(&finished(4, "code-confirm:1", "done"));
    assert_eq!(view.agents.keys().collect::<Vec<_>>(), [CODE_CHECKS]);
    let total = &view.agents[CODE_CHECKS];
    assert_eq!((total.turns, total.provider.as_str()), (2, "codex"));
    assert_eq!(total.activity, "✗ interrupted: boom");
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
        view.apply(&finished(seq + 2, role, "done"));
    }
    let kept: BTreeSet<_> = view.agents.keys().map(String::as_str).collect();
    assert_eq!(kept, roles.into());
    assert!(roles.iter().all(|role| view.agents[*role].turns == 1));
}

#[test]
fn an_open_check_card_names_the_agent_and_its_state() {
    let mut view = View::default();
    for turn in started(1, "code-check:7") {
        view.apply(&turn);
    }
    let theme = Theme::new(true, false);
    let heading = agent_heading(&view, "code-check:7", &theme);
    assert_eq!(heading, "code check 7 · working");
}
