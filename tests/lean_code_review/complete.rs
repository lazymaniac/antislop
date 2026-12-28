//! A finished review has a status for every check that fits what it reviewed. The
//! checks are collected here from their definitions, not from the inventory.

use crate::judged::fixture::Agents;
use crate::project::{run, write};
use antislop::config::{Config, WorkKind};
use antislop::hash;
use antislop::lean::code_review::{CheckStatus, Scope};
use antislop::lean::code_size::Rule;
use antislop::lean::store::CodeReview;
use antislop::lean::{risks, tasks};
use serde_json::json;
use std::collections::{BTreeMap, BTreeSet};

const COMMANDS: [&str; 2] = ["true", "echo checked"];
/// The kind whose shipped risks the project switches off.
const OFF: WorkKind = WorkKind::SecurityPerformance;

/// Work that a review of code without documents has nothing to judge of.
const LEFT_OUT: [WorkKind; 7] = [
    WorkKind::Options,
    WorkKind::Planning,
    WorkKind::Research,
    WorkKind::Analysis,
    WorkKind::Delivery,
    WorkKind::Orchestration,
    WorkKind::Writing,
];
/// Shipped checks that are not used like the others of their kind.
const OF_TASKS: [&str; 11] = [
    "R023", "R024", "R173", "R181", "R183", "R186", "R202", "R207", "R208", "R210", "R305",
];
const OF_CHANGES: [&str; 4] = ["R038", "R172", "R175", "R332"];
const OF_EVERYTHING: [&str; 1] = ["R260"];

/// The shipped risks, a custom one, a kind without any, and two commands.
fn configure(config: &mut Config) {
    config.review_risks.clear();
    let custom = json!(
        [{"id": "R900", "problem": "A planted problem.", "detect": "Read the file."}]
    );
    let custom = serde_json::from_value(custom).unwrap();
    config.review_risks.insert(WorkKind::Implementation, custom);
    config.review_risks.insert(OFF, Vec::new());
    config.verification.commands = COMMANDS.map(String::from).into();
}

fn ids(pairs: Vec<(String, String)>) -> impl Iterator<Item = String> {
    pairs.into_iter().map(|(id, _)| id)
}

/// Whether a review of code, or of a change of it, judges the risk.
fn fits(id: &str, kind: WorkKind, change: bool) -> bool {
    let known = OF_EVERYTHING.contains(&id) || !LEFT_OUT.contains(&kind);
    known && !OF_TASKS.contains(&id) && (change || !OF_CHANGES.contains(&id))
}

/// Every fitting check id and whether the configuration switched it off.
fn defined(config: &Config, change: bool) -> BTreeMap<String, bool> {
    let mut on: BTreeSet<String> = Rule::ALL.map(|rule| format!("size:{}", rule.name())).into();
    let commands = config.verification.commands.iter();
    on.extend(commands.map(|command| format!("cmd:{}", &hash(command)[..16])));
    let of_kind = |risks: fn(&Config, WorkKind) -> Vec<(String, String)>, kind| {
        let ids = ids(risks(config, kind));
        ids.filter(move |id| fits(id, kind, change))
    };
    for kind in WorkKind::ALL {
        on.extend(of_kind(risks::effective_for_kind, kind));
    }
    let hygiene = ids(tasks::hygiene_obligations());
    on.extend(hygiene.filter(|id| id != "H005" && (change || id != "H001")));
    let agents = tasks::PREDEFINED_AGENT_POOL.iter();
    let gates = agents.filter(|agent| tasks::GATE_KINDS.contains(&agent.kind));
    on.extend(gates.map(|agent| format!("gate:{}", agent.id)));
    let shipped = |_: &Config, kind| risks::default_for_kind(kind);
    let shipped = WorkKind::ALL
        .into_iter()
        .flat_map(|kind| of_kind(shipped, kind));
    let mut all: BTreeMap<String, bool> = shipped.map(|id| (id, true)).collect();
    all.extend(on.into_iter().map(|id| (id, false)));
    all
}

fn is_change(scope: &Scope) -> bool {
    let files = matches!(scope, Scope::Project | Scope::Paths(_) | Scope::Symbol(_));
    !files
}

fn assert_every_check_has_a_status(config: &Config, review: &CodeReview) {
    let expected = defined(config, is_change(&review.scope));
    let reported: Vec<&str> = review.results.iter().map(|r| r.check.as_str()).collect();
    let ids: Vec<&str> = expected.keys().map(String::as_str).collect();
    assert_eq!(reported, ids);
    for result in &review.results {
        let off = expected[&result.check];
        let switched = result.status == CheckStatus::SwitchedOff;
        assert_eq!(switched, off, "{result:?}");
        assert_ne!(result.status, CheckStatus::NotReached, "{result:?}");
    }
}

#[test]
fn every_fitting_check_has_a_result() {
    let files = [
        ("src/a.rs", "fn a() {}\n".to_owned()),
        ("lib/b.rs", "fn b() {}\n".to_owned()),
    ];
    let mut agents = Agents::configured(&files, configure);
    let config = agents.project.config.clone();
    let expected = defined(&config, false);
    assert!(expected.contains_key("R900") && expected.values().any(|off| *off));
    write(&agents.project.root, "src/a.rs", "fn a() {}\nfn c() {}\n");
    run(&agents.project.root, &["add", "-A"]);
    let scopes = [
        Scope::Project,
        Scope::Paths(vec!["src".into()]),
        Scope::Paths(vec!["lib/b.rs".into()]),
        Scope::WorkingDiff,
    ];
    for scope in scopes {
        agents.project.new_session();
        let review = agents.reviewed(&scope);
        assert_every_check_has_a_status(&config, &review);
    }
}
