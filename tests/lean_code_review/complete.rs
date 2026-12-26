//! A finished review has a status for every check the project defines. The
//! checks are collected here from their definitions, not from the inventory.

use crate::judged::fixture::Agents;
use crate::project::{Project, run, write};
use antislop::config::{Config, WorkKind};
use antislop::hash;
use antislop::lean::code_review::{CheckStatus, Scope};
use antislop::lean::code_size::Rule;
use antislop::lean::store::CodeReview;
use antislop::lean::{risks, tasks};
use std::collections::{BTreeMap, BTreeSet};

const COMMANDS: [&str; 2] = ["true", "echo checked"];
/// The kind whose shipped risks the project switches off.
const OFF: WorkKind = WorkKind::SecurityPerformance;

/// The shipped risks, a custom one, a kind without any, and two commands.
fn configure(config: &mut Config) {
    config.review_risks.clear();
    let custom = serde_json::json!(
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

/// Every check id and whether the configuration switched it off.
fn defined(config: &Config) -> BTreeMap<String, bool> {
    let mut on: BTreeSet<String> = Rule::ALL.map(|rule| format!("size:{}", rule.name())).into();
    let commands = config.verification.commands.iter();
    on.extend(commands.map(|command| format!("cmd:{}", &hash(command)[..16])));
    for kind in WorkKind::ALL {
        on.extend(ids(risks::effective_for_kind(config, kind)));
    }
    on.extend(ids(tasks::hygiene_obligations()));
    let agents = tasks::PREDEFINED_AGENT_POOL.iter();
    let gates = agents.filter(|agent| tasks::GATE_KINDS.contains(&agent.kind));
    on.extend(gates.map(|agent| format!("gate:{}", agent.id)));
    let shipped = WorkKind::ALL.into_iter();
    let shipped = shipped.flat_map(|kind| ids(risks::default_for_kind(kind)));
    let mut all: BTreeMap<String, bool> = shipped.map(|id| (id, true)).collect();
    all.extend(on.into_iter().map(|id| (id, false)));
    all
}

fn assert_every_check_has_a_status(config: &Config, review: &CodeReview) {
    let expected = defined(config);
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

/// Gives the next review a session of its own.
fn new_session(project: &mut Project) {
    let root = project.root.to_str().unwrap().to_owned();
    let conversation = project.core.store.create_conversation(&root).unwrap();
    project.conversation = conversation.id;
}

#[test]
fn every_defined_check_has_a_result() {
    let files = [
        ("src/a.rs", "fn a() {}\n".to_owned()),
        ("lib/b.rs", "fn b() {}\n".to_owned()),
    ];
    let mut agents = Agents::configured(&files, configure);
    let config = agents.project.config.clone();
    let expected = defined(&config);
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
        new_session(&mut agents.project);
        let review = agents.reviewed(&scope);
        assert_every_check_has_a_status(&config, &review);
    }
}
