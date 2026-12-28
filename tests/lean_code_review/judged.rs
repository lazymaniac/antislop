//! Check and confirm agents in a real review, played by a fixture CLI.

#[path = "judged/fixture.rs"]
pub mod fixture;

use crate::common;
use crate::project::control_file;
use antislop::config::{Config, ProviderKind};
use antislop::lean::code_review::{CheckStatus, FindingState, Origin, Severity, role_position};
use antislop::lean::store::{CodeReview, FindingDetail, PartKind, PartState, ReviewState};
use fixture::{Agents, Mark, big, judged_parts, ran, result, starts, status};
use std::collections::{BTreeMap, BTreeSet};
use std::fs;

const FAILS: &str = "the fixture fails this";
const LIMIT: &str = "■ You've hit your usage limit. Try again at 4:00 PM.\n›";

fn planted_file(single_agent: bool) -> Agents {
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

fn assert_confirmed_and_rejected(agents: &Agents, review: &CodeReview, line: usize) {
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
    agents.set(".hold.code-confirm", "PLANTED\nsrc/a.rs\n");
    let review = agents.start();
    agents.wait_for_starts("both confirm agents wait", |marks| {
        let confirms = marks.iter().filter(|m| m.role.starts_with("code-confirm:"));
        confirms.count() == 2
    });
    assert!(agents.judged_findings(&review).is_empty());

    agents.unset(".hold.code-confirm");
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
    let working = config.providers[&ProviderKind::Codex].binary.clone();
    let limited = working.with_file_name("codex-limited");
    common::install_probe_cli(&limited, include_str!("judged/checker.py"));
    fs::write(control_file(&limited, ".after_prompt"), LIMIT).unwrap();
    let mut backup = config.profiles.values().next().unwrap().clone();
    backup.binary = Some(working);
    for profile in config.profiles.values_mut() {
        profile.binary = Some(limited.clone());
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

/// Each agent had a turn of its own with the profile of its lane.
fn assert_independent_turns(agents: &Agents, review: &CodeReview) {
    let sessions = agents
        .project
        .core
        .sessions(&agents.project.conversation)
        .unwrap();
    let mut roles: Vec<String> = sessions.iter().map(|turn| turn.role.clone()).collect();
    roles.sort();
    let agent_kinds = [PartKind::Judged, PartKind::Gate];
    let parts = review.parts.iter();
    let parts = parts.filter(|part| agent_kinds.contains(&part.kind));
    let mut expected: Vec<String> = parts
        .flat_map(|part| {
            ["code-check", "code-confirm"].map(|kind| format!("{kind}:{}", part.position))
        })
        .collect();
    expected.sort();
    assert_eq!(roles, expected);
    let profiles = judged_parts(review).into_iter();
    let profiles = profiles.map(|part| part.reviewer.clone().unwrap().profile);
    assert_eq!(profiles.collect::<Vec<_>>(), ["agent", "second"]);
}

/// Two parts in each lane. The first file has a problem; the check turn of
/// the risk lane and the confirm turn of the other one fail on it.
fn failing_turns() -> Agents {
    let files = [("src/a.rs", big(true)), ("src/b.rs", big(false))];
    let agents = Agents::new(&files, false);
    agents.set(".fail.code-check", "R900 src/a.rs\n");
    agents.set(".fail.code-confirm", "H003 src/a.rs\n");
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

    agents.unset(".fail.code-check");
    agents.unset(".fail.code-confirm");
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

/// 11 files, so that each of the two lanes has 11 parts. Every other file has
/// a problem, and two turns fail.
fn many_parts(single_agent: bool) -> Agents {
    let names: Vec<String> = (0..11).map(|n| format!("src/f{n:02}.rs")).collect();
    let files = names.iter().enumerate();
    let files: Vec<(&str, String)> = files
        .map(|(n, name)| (name.as_str(), big(n % 2 == 1)))
        .collect();
    let agents = Agents::new(&files, single_agent);
    agents.set(".fail.code-check", "R900 src/f02.rs\n");
    agents.set(".fail.code-confirm", "H003 src/f03.rs\n");
    agents.set(".mutate", "");
    agents
}

/// The most agent CLIs that any mark saw alive.
fn most_alive(marks: &[Mark]) -> usize {
    marks.iter().map(|mark| mark.alive).max().unwrap()
}

/// Lanes whose agents were running at one time, by the order of the marks.
fn overlaps(marks: &[Mark]) -> BTreeSet<(String, String)> {
    let mut open: BTreeMap<&str, &str> = BTreeMap::new();
    let mut found = BTreeSet::new();
    for mark in marks {
        if mark.event == "end" {
            open.remove(mark.role.as_str());
            continue;
        }
        let others = open.values();
        found.extend(others.map(|other| (other.to_string(), mark.lane.clone())));
        open.insert(&mark.role, &mark.lane);
    }
    found
}

fn assert_many_parts(agents: &Agents, review: &CodeReview) {
    assert_eq!(review.state, ReviewState::Complete);
    let parts = judged_parts(review);
    assert_eq!(parts.len(), 22);
    let failed = parts.iter().filter(|part| part.state == PartState::Failed);
    assert_eq!(failed.count(), 2);
    let marks = agents.marks();
    // 22 check turns and a confirm turn for each of 5 planted files in two
    // lanes, less the confirm turn that the failing check never reached.
    assert_eq!(starts(&marks).len(), 32);
    let dirty = starts(&marks).into_iter().filter(|mark| mark.dirty);
    assert_eq!(dirty.count(), 0, "a part saw what another agent changed");
}

#[test]
fn lanes_run_side_by_side_and_their_parts_one_after_another() {
    let agents = many_parts(false);
    agents.set(".meet", "");
    agents.start();
    let finished = agents.finished();

    assert_many_parts(&agents, &finished);
    let marks = agents.marks();
    // The two lanes, and beside them the track of the gates.
    assert!((2..=3).contains(&most_alive(&marks)), "{marks:?}");
    let overlapping = overlaps(&marks);
    assert!(!overlapping.is_empty());
    let within = overlapping.iter().filter(|(one, other)| one == other);
    assert_eq!(within.count(), 0, "{overlapping:?}");
}

#[test]
fn one_agent_mode_never_has_two_agent_clis() {
    let agents = many_parts(true);
    agents.start();
    let finished = agents.finished();

    assert_many_parts(&agents, &finished);
    let marks = agents.marks();
    assert_eq!(most_alive(&marks), 1);
    assert!(overlaps(&marks).is_empty());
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
    agents.set(".hold.code-confirm", "H003\n");
    let review = agents.start();
    agents.wait_for_starts("the confirm agent waits", |marks| {
        let waits = marks
            .iter()
            .any(|m| m.lane == "hygiene" && m.role.starts_with("code-confirm:"));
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
    agents.unset(".hold.code-confirm");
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
    agents.unset(".hold.code-confirm");

    // Opening the core with no pause continues the session at once.
    let agents = agents.restart();

    assert_only_confirm_runs_again(&agents, &review, before);
}

/// Turns of judged parts that are registered and not ended, whether they run
/// or wait.
fn open_judged_turns(agents: &Agents) -> usize {
    let project = &agents.project;
    let review = agents.read();
    let judged: Vec<u32> = judged_parts(&review).iter().map(|p| p.position).collect();
    let sessions = project.core.sessions(&project.conversation).unwrap();
    let open = sessions.iter().filter(|turn| turn.status == "running");
    let positions = open.filter_map(|turn| role_position(&turn.role));
    positions.filter(|p| judged.contains(p)).count()
}

#[test]
fn continue_lifts_a_pause_that_only_the_reviews_own_agents_wait_for() {
    let agents = planted_file(true);
    agents.set(".hold.code-check", "src/a.rs\n");
    let review = agents.start();
    agents.wait_for_starts("one check agent runs", |marks| marks.len() == 1);
    common::wait_until("the other one is queued", || {
        open_judged_turns(&agents) == 2
    });
    let project = &agents.project;
    project.core.pause(&project.conversation, true).unwrap();

    project.core.continue_code_review(&review).unwrap();

    assert!(!project.core.store.paused(&project.conversation).unwrap());
    agents.unset(".hold.code-check");
    let finished = agents.finished();
    assert_eq!(finished.state, ReviewState::Complete);
    assert_confirmed_and_rejected(&agents, &finished, 2);
}
