//! The desks of a review: who sits there stays, and how many are open is up to
//! the user.

use crate::common;
use crate::judged::fixture::{Agents, Mark, big, chosen, judged_parts, ran, starts};
use crate::judged::{assert_confirmed_and_rejected, planted_file};
use antislop::config::ProviderKind;
use antislop::lean::code_review::{PART_CHECKS, is_review_agent};
use antislop::lean::store::{CodeReview, PartState, ReviewState};
use std::collections::{BTreeMap, BTreeSet};

const REVIEWER: &str = "code-reviewer:";

/// 11 files, so that each of the two lanes has 11 parts. Every other file has
/// a problem, and two turns fail.
fn many_parts(single_agent: bool) -> Agents {
    let names: Vec<String> = (0..11).map(|n| format!("src/f{n:02}.rs")).collect();
    let files = names.iter().enumerate();
    let files: Vec<(&str, String)> = files
        .map(|(n, name)| (name.as_str(), big(n % 2 == 1)))
        .collect();
    let agents = Agents::new(&files, single_agent);
    agents.set(".fail.code-reviewer", "R900 src/f02.rs\n");
    agents.set(".fail.code-verifier", "H003 src/f03.rs\n");
    agents.set(".mutate", "");
    agents
}

/// The most agent CLIs that any mark saw alive.
fn most_alive(marks: &[Mark]) -> usize {
    marks.iter().map(|mark| mark.alive).max().unwrap()
}

/// Who had turns on the files, gates left out.
fn roles(marks: &[Mark]) -> BTreeSet<String> {
    starts(marks).into_iter().map(|mark| mark.role).collect()
}

/// The desks whose reviewers have started.
fn seated(marks: &[Mark]) -> BTreeSet<String> {
    let roles = roles(marks).into_iter();
    let desks = roles.filter_map(|role| role.strip_prefix(REVIEWER).map(str::to_owned));
    desks.collect()
}

fn desks(numbers: impl IntoIterator<Item = u32>) -> BTreeSet<String> {
    numbers.into_iter().map(|n| n.to_string()).collect()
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
fn the_same_reviewers_take_one_portion_after_another() {
    let agents = many_parts(false);
    agents.set(".meet", "2");
    agents.start_with(2);
    let finished = agents.finished();

    assert_many_parts(&agents, &finished);
    let marks = agents.marks();
    // The two desks, and beside them the one of the project.
    assert!((2..=3).contains(&most_alive(&marks)), "{marks:?}");
    let expected = [
        "code-reviewer:1",
        "code-reviewer:2",
        "code-verifier:1",
        "code-verifier:2",
    ];
    assert_eq!(roles(&marks), expected.map(String::from).into());
    for mark in starts(&marks) {
        let own = mark.role.replace("code-verifier:", "checker-");
        let shared = mark.role.starts_with(REVIEWER);
        let expected = if shared { "reviewers" } else { &*own };
        assert!(mark.checkout.ends_with(&format!("/{expected}")), "{mark:?}");
    }
}

#[test]
fn one_agent_mode_never_has_two_agent_clis() {
    let agents = many_parts(true);
    agents.start();
    let finished = agents.finished();

    assert_many_parts(&agents, &finished);
    let marks = agents.marks();
    assert_eq!(most_alive(&marks), 1);
    assert_eq!(seated(&marks), desks([1]));
}

/// How many turns the reviewer of each desk had.
fn portions(marks: &[Mark]) -> BTreeMap<String, usize> {
    let mut counted = BTreeMap::new();
    for mark in starts(marks) {
        if let Some(desk) = mark.role.strip_prefix(REVIEWER) {
            *counted.entry(desk.to_owned()).or_default() += 1;
        }
    }
    counted
}

#[test]
fn desks_open_and_close_while_the_review_runs() {
    let agents = many_parts(false);
    agents.set(".hold.code-reviewer", "src/\n");
    let review = agents.start_with(1);
    agents.wait_for_starts("the only reviewer waits", |marks| marks.len() == 1);
    let core = &agents.project.core;

    core.choose_for_code_review(&review, chosen(4)).unwrap();
    agents.wait_for_starts("three more sit down", |marks| seated(marks) == desks(1..=4));
    core.choose_for_code_review(&review, chosen(1)).unwrap();
    agents.unset(".hold.code-reviewer");
    let finished = agents.finished();

    assert_many_parts(&agents, &finished);
    let portions = portions(&agents.marks());
    // Each one ends the portion at hand before its desk closes.
    assert_eq!(portions.values().sum::<usize>(), 22);
    for desk in ["2", "3", "4"] {
        assert_eq!(portions[desk], 1, "{portions:?}");
    }
    assert_eq!(finished.choices, chosen(1));
}

/// One profile judges everything, by more checks than fit one turn: a portion
/// has a list of risks and one of hygiene checks. The agents are of Claude,
/// which is started with the name of its conversation.
fn two_lists() -> Agents {
    let source = "fn a() {} \n// PLANTED\n";
    Agents::configured(&[("src/a.rs", source.into())], |config| {
        let cli = config.providers[&ProviderKind::Codex].clone();
        config.providers.insert(ProviderKind::Claude, cli);
        let profiles = config.profiles.values_mut();
        profiles.for_each(|profile| profile.provider = ProviderKind::Claude);
        let routed = config.routing.values_mut();
        routed.for_each(|routing| routing.reviewer = Some("agent".into()));
        let more = (1..PART_CHECKS).map(|number| format!("R{}", 900 + number));
        for id in more {
            let planted = config.own_checks["R900"].clone();
            let switches = config.checks.get_mut("implementation").unwrap();
            switches.insert(id.clone(), true);
            config.own_checks.insert(id, planted);
        }
    })
}

#[test]
fn a_reviewer_reads_its_files_once_for_all_their_lists_of_checks() {
    let agents = two_lists();
    agents.start();
    let finished = agents.finished();

    assert_confirmed_and_rejected(&agents, &finished, 2);
    let marks = starts(&agents.marks());
    let reads = marks.iter().filter(|mark| mark.role.starts_with(REVIEWER));
    let reads: Vec<(&str, &str, bool, bool)> = reads
        .map(|mark| (&*mark.role, &*mark.lane, mark.goes_on, mark.resumed))
        .collect();
    let expected = [
        ("code-reviewer:1", "risk", false, false),
        ("code-reviewer:1", "hygiene", true, true),
    ];
    assert_eq!(reads, expected);
    let tests = marks.iter().filter(|mark| !mark.role.starts_with(REVIEWER));
    assert!(tests.clone().all(|mark| !mark.resumed), "{marks:?}");
    assert_eq!(tests.count(), 2);
}

#[test]
fn a_reviewer_whose_terminal_was_opened_between_two_lists_reports_on_the_second() {
    let agents = two_lists();
    agents.set(".hold.code-verifier", "src/a.rs\n");
    agents.start();
    agents.wait_for_starts("the first list is tested", |marks| {
        marks.iter().any(|mark| mark.role == "code-verifier:1")
    });
    let (core, session) = (&agents.project.core, &agents.project.conversation);

    // Starts the CLI of the reviewer again, which its next turn then uses.
    let opened = core.terminal_open(session, "code-reviewer:1", 120, 40, false);
    opened.unwrap();
    agents.unset(".hold.code-verifier");
    let finished = agents.finished();

    assert_eq!(finished.state, ReviewState::Complete);
    let parts = judged_parts(&finished);
    let unfinished = parts.iter().filter(|part| part.state != PartState::Done);
    assert_eq!(unfinished.count(), 0, "{parts:?}");
    assert_confirmed_and_rejected(&agents, &finished, 2);
}

#[test]
fn the_findings_of_an_agent_are_those_it_reported_or_tested() {
    let agents = planted_file(false);
    let review = agents.start();
    agents.finished();

    let store = &agents.project.core.store;
    let found = |role: &str| -> BTreeSet<String> {
        let rows = store.code_review_agent_findings(&review, role).unwrap();
        rows.into_iter().map(|finding| finding.check).collect()
    };
    let of = |check: &str| BTreeSet::from([check.to_owned()]);
    let lanes = [found("code-reviewer:1"), found("code-reviewer:2")];
    // Either desk may get either portion.
    let ways = [[of("R900"), of("H003")], [of("H003"), of("R900")]];
    assert!(ways.contains(&lanes), "{lanes:?}");
    assert_eq!(found("code-verifier:1"), lanes[0]);
    assert!(
        found("code-reviewer:project")
            .iter()
            .all(|check| check.starts_with("gate:"))
    );
    assert!(found("code-reviewer:9").is_empty());
}

#[test]
fn a_review_that_is_continued_keeps_its_choices() {
    let agents = planted_file(false);
    agents.set(".fail.code-reviewer", "R900 src/a.rs\n");
    let review = agents.start_with(1);
    agents.finished();
    let before = agents.marks().len();
    agents.unset(".fail.code-reviewer");
    let core = &agents.project.core;
    core.choose_for_code_review(&review, chosen(3)).unwrap();

    core.continue_code_review(&review).unwrap();
    let continued = agents.finished();

    assert_eq!(continued.choices, chosen(3));
    let again = &agents.marks()[before..];
    let expected = ["check risk src/a.rs", "confirm risk src/a.rs"];
    assert_eq!(ran(again), expected.map(String::from).into());
    // One portion is left, so one desk is enough.
    assert_eq!(seated(again), desks([1]));
}

/// Turns of the review that are registered and not ended, whether they run or
/// wait.
fn open_turns(agents: &Agents) -> usize {
    let project = &agents.project;
    let sessions = project.core.sessions(&project.conversation).unwrap();
    let open = sessions.iter().filter(|turn| turn.status == "running");
    open.filter(|turn| is_review_agent(&turn.role)).count()
}

#[test]
fn continue_lifts_a_pause_that_only_the_reviews_own_agents_wait_for() {
    let agents = planted_file(true);
    agents.set(".hold.code-reviewer", "src/a.rs\n");
    let review = agents.start();
    agents.wait_for_starts("one check agent runs", |marks| marks.len() == 1);
    common::wait_until("the agent of a gate is queued", || open_turns(&agents) == 2);
    let project = &agents.project;
    project.core.pause(&project.conversation, true).unwrap();

    project.core.continue_code_review(&review).unwrap();

    assert!(!project.core.store.paused(&project.conversation).unwrap());
    agents.unset(".hold.code-reviewer");
    let finished = agents.finished();
    assert_eq!(finished.state, ReviewState::Complete);
    assert_confirmed_and_rejected(&agents, &finished, 2);
}
