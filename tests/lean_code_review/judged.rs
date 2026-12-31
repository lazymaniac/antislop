//! Check and confirm agents in a real review, played by a fixture CLI.

#[path = "judged/fixture.rs"]
pub mod fixture;

use crate::common;
use crate::project::control_file;
use antislop::config::{CommandLine, Config, ProviderKind};
use antislop::lean::code_review::{CheckStatus, FindingState, Origin, Severity};
use antislop::lean::store::{CodeReview, FindingDetail, PartKind, PartState, ReviewState};
use fixture::{Agents, big, judged_parts, ran, result, status};
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::Path;

const FAILS: &str = "the fixture fails this";
const LIMIT: &str = "■ You've hit your usage limit. Try again at 4:00 PM.\n›";

pub fn planted_file(single_agent: bool) -> Agents {
    let source = "fn a() {} \n// PLANTED\n";
    Agents::new(&[("src/a.rs", source.into())], single_agent)
}

fn summary(detail: &FindingDetail) -> String {
    let finding = &detail.finding;
    assert_eq!(finding.origin, Origin::Judged);
    assert_eq!(finding.severity, Severity::High);
    assert_eq!(finding.state, FindingState::Open);
    format!(
        "{} {}:{} {} | {} | {}",
        finding.check,
        finding.path.as_deref().unwrap(),
        finding.line.unwrap(),
        detail.text.problem,
        detail.text.evidence,
        detail.text.suggestion
    )
}

fn expected(check: &str, line: usize) -> String {
    format!(
        "{check} src/a.rs:{line} problem {check} src/a.rs | evidence {check} | suggestion {check}"
    )
}

pub fn assert_confirmed_and_rejected(agents: &Agents, review: &CodeReview, line: usize) {
    let found = agents.judged_findings(&review.id);
    let mut found: Vec<String> = found.iter().map(summary).collect();
    found.sort();
    assert_eq!(found, [expected("H003", line), expected("R900", line)]);
    assert_eq!(status(review, "H003"), CheckStatus::Failed);
    assert_eq!(status(review, "R900"), CheckStatus::Failed);
    let rejected = result(review, "H004");
    assert_eq!(rejected.status, CheckStatus::Passed, "{rejected:?}");
    assert!(rejected.note.contains("rejected"), "{rejected:?}");
    assert_eq!(status(review, "H006"), CheckStatus::Passed);
}

#[test]
fn a_confirmed_candidate_is_a_finding_and_a_rejected_one_is_not() {
    let agents = planted_file(false);
    agents.set(".hold.code-verifier", "PLANTED\nsrc/a.rs\n");
    let review = agents.start();
    agents.wait_for_starts("both confirm agents wait", |marks| {
        let confirms = marks
            .iter()
            .filter(|m| m.role.starts_with("code-verifier:"));
        confirms.count() == 2
    });
    assert!(agents.judged_findings(&review).is_empty());

    agents.unset(".hold.code-verifier");
    let finished = agents.finished();

    assert_eq!(finished.state, ReviewState::Complete);
    assert_confirmed_and_rejected(&agents, &finished, 2);
    let parts = judged_parts(&finished);
    assert!(parts.iter().all(|part| part.state == PartState::Done));
    assert_independent_turns(&agents, &finished);
}

#[test]
fn a_defect_that_several_agents_report_is_one_finding() {
    // Nothing here is measured, so that an agent reports first.
    let source = "fn a() {}\n// PLANTED\n";
    let agents = Agents::new(&[("src/a.rs", source.into())], false);
    agents.set(".joins", "");
    let review = agents.start();
    let finished = agents.finished();

    assert_eq!(finished.state, ReviewState::Complete);
    let listed = agents.project.findings(&review).into_iter();
    let judged = listed.filter(|finding| finding.origin == Origin::Judged);
    let judged: Vec<_> = judged.collect();
    assert_eq!(judged.len(), 1, "{judged:?}");
    // Both lanes and the three gates report the planted line.
    let mut checks = BTreeSet::from([judged[0].check.as_str()]);
    checks.extend(judged[0].also.iter().map(String::as_str));
    assert_eq!(checks.len(), 5, "{checks:?}");
    assert!(checks.is_superset(&BTreeSet::from(["H003", "R900"])));
    for check in checks {
        assert_eq!(status(&finished, check), CheckStatus::Failed, "{check}");
    }
}

/// Gives every profile a CLI that only shows a provider limit, and the working
/// one as its fallback.
fn behind_a_limit(config: &mut Config) {
    let working = config.providers[&ProviderKind::Codex].command.clone();
    let limited = Path::new(&working.0[0]).with_file_name("codex-limited");
    common::install_probe_cli(&limited, include_str!("judged/checker.py"));
    fs::write(control_file(&limited, ".after_prompt"), LIMIT).unwrap();
    let mut backup = config.profiles.values().next().unwrap().clone();
    backup.command = Some(working);
    for profile in config.profiles.values_mut() {
        profile.command = Some(CommandLine(vec![limited.to_str().unwrap().into()]));
        profile.fallback = vec!["backup".into()];
    }
    config.profiles.insert("backup".into(), backup);
}

#[test]
fn agents_behind_a_provider_limit_move_to_the_fallback_of_their_profile() {
    let source = "fn a() {} \n// PLANTED\n";
    let agents = Agents::configured(&[("src/a.rs", source.into())], behind_a_limit);

    agents.start();
    let finished = agents.finished();

    assert_eq!(finished.state, ReviewState::Complete);
    assert_confirmed_and_rejected(&agents, &finished, 2);
    let core = &agents.project.core;
    let events = core
        .store
        .events_since(&agents.project.conversation, 0, 10_000);
    let events = events.unwrap().into_iter();
    let mut switched = events.filter(|event| event.kind == "agent_switched");
    assert!(switched.any(|event| event.payload["to_profile"] == "backup"));
}

/// A reviewer and a fact checker sat at each desk, and those of the project
/// worked on every gate. Each lane had its own profile.
fn assert_independent_turns(agents: &Agents, review: &CodeReview) {
    let project = &agents.project;
    let sessions = project.core.sessions(&project.conversation).unwrap();
    let mut turns = BTreeMap::new();
    for session in &sessions {
        *turns.entry(session.role.as_str()).or_insert(0) += 1;
    }
    let gates = review
        .parts
        .iter()
        .filter(|part| part.kind == PartKind::Gate);
    let gates = gates.count();
    let expected = [("1", 1), ("2", 1), ("project", gates)].map(|(desk, turns)| {
        ["code-reviewer", "code-verifier"].map(|kind| (format!("{kind}:{desk}"), turns))
    });
    let expected: BTreeMap<String, usize> = expected.into_iter().flatten().collect();
    let expected: BTreeMap<&str, usize> = expected.iter().map(|(k, v)| (k.as_str(), *v)).collect();
    assert_eq!(turns, expected);
    let profiles = judged_parts(review).into_iter();
    let profiles = profiles.map(|part| part.reviewer.clone().unwrap().profile);
    assert_eq!(profiles.collect::<Vec<_>>(), ["agent", "second"]);
}

/// Two parts in each lane. The first file has a problem; the check turn of
/// the risk lane and the confirm turn of the other one fail on it.
fn failing_turns() -> Agents {
    let files = [("src/a.rs", big(true)), ("src/b.rs", big(false))];
    let agents = Agents::new(&files, false);
    agents.set(".fail.code-reviewer", "R900 src/a.rs\n");
    agents.set(".fail.code-verifier", "H003 src/a.rs\n");
    agents
}

fn assert_not_reached(review: &CodeReview, check: &str) {
    let found = result(review, check);
    assert_eq!(found.status, CheckStatus::NotReached, "{found:?}");
    assert!(found.note.contains(FAILS), "{found:?}");
}

fn assert_failed_parts(review: &CodeReview) {
    let parts = judged_parts(review);
    let states: Vec<PartState> = parts.iter().map(|part| part.state).collect();
    let (failed, done) = (PartState::Failed, PartState::Done);
    assert_eq!(states, [failed, done, failed, done]);
    for part in parts.iter().filter(|part| part.state == failed) {
        let reason = part.reason.as_deref().unwrap();
        assert!(reason.contains(FAILS), "{reason}");
    }
}

#[test]
fn a_failed_turn_leaves_its_checks_not_reached_and_only_it_runs_again() {
    let agents = failing_turns();
    let review = agents.start();
    let failed = agents.finished();

    assert_eq!(failed.state, ReviewState::Complete);
    assert_failed_parts(&failed);
    for check in ["R900", "H003", "H004"] {
        assert_not_reached(&failed, check);
    }
    assert_eq!(status(&failed, "H006"), CheckStatus::Passed);
    assert!(agents.judged_findings(&review).is_empty());
    let before = agents.marks().len();

    agents.unset(".fail.code-reviewer");
    agents.unset(".fail.code-verifier");
    agents.project.core.continue_code_review(&review).unwrap();
    let continued = agents.finished();

    let expected = [
        "check risk src/a.rs",
        "confirm hygiene src/a.rs",
        "confirm risk src/a.rs",
    ];
    let again = ran(&agents.marks()[before..]);
    assert_eq!(again, expected.map(String::from).into());
    assert_confirmed_and_rejected(&agents, &continued, 1);
}

/// Marks the size finding of a review whose confirm agent waits.
fn mark_size_finding(agents: &Agents, review: &str) {
    let findings = agents.project.findings(review);
    let size = findings.iter().find(|f| f.check.starts_with("size:"));
    let ids = [size.unwrap().id.clone()];
    let store = &agents.project.core.store;
    store.mark_code_review_findings(review, &ids, true).unwrap();
    assert!(agents.project.findings(review).iter().any(|f| f.marked));
}

/// The risk lane is done and the confirm agent of the other one waits.
fn held_confirm(agents: &Agents) -> String {
    agents.set(".hold.code-verifier", "H003\n");
    let review = agents.start();
    agents.wait_for_starts("the confirm agent waits", |marks| {
        let waits = marks
            .iter()
            .any(|m| m.lane == "hygiene" && m.role.starts_with("code-verifier:"));
        waits && marks.len() == 4
    });
    wait_for_review(agents, |review| {
        judged_parts(review)[0].state == PartState::Done
    });
    review
}

fn wait_for_review(agents: &Agents, done: impl Fn(&CodeReview) -> bool) {
    common::wait_until("the review gets there", || done(&agents.read()));
}

fn assert_only_confirm_runs_again(agents: &Agents, review: &str, before: usize) {
    let finished = agents.finished();
    assert_eq!(finished.state, ReviewState::Complete);
    let again = ran(&agents.marks()[before..]);
    let expected = ["confirm hygiene src/a.rs".to_owned()];
    assert_eq!(again, expected.into());
    assert_confirmed_and_rejected(agents, &finished, 2);
    assert!(agents.project.findings(review).iter().any(|f| f.marked));
}

#[test]
fn a_stopped_review_keeps_what_was_saved_and_continues_the_rest() {
    let agents = planted_file(false);
    let review = held_confirm(&agents);
    mark_size_finding(&agents, &review);

    agents.project.core.stop_code_review(&review).unwrap();
    let stopped = agents.finished();

    assert_eq!(stopped.state, ReviewState::Stopped);
    assert_eq!(status(&stopped, "R900"), CheckStatus::Failed);
    assert_eq!(status(&stopped, "H003"), CheckStatus::NotReached);
    assert_eq!(status(&stopped, "H006"), CheckStatus::Passed);
    let before = agents.marks().len();
    agents.unset(".hold.code-verifier");
    agents.project.core.continue_code_review(&review).unwrap();
    assert_only_confirm_runs_again(&agents, &review, before);
}

#[test]
fn a_restart_starts_no_turn_for_what_is_done() {
    let agents = planted_file(false);
    let review = held_confirm(&agents);
    mark_size_finding(&agents, &review);
    agents.project.core.stop_code_review(&review).unwrap();
    agents.finished();
    // As a daemon that died while the review ran left it.
    let store = &agents.project.core.store;
    let running = ReviewState::Running;
    store.set_code_review_state(&review, running, None).unwrap();
    let before = agents.marks().len();
    agents.unset(".hold.code-verifier");

    // Opening the core with no pause continues the session at once.
    let agents = agents.restart();

    assert_only_confirm_runs_again(&agents, &review, before);
}
