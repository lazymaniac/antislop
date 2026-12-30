//! The summary of a review of a change: when it is written, what its agent is
//! told and what a failed one leaves to continue.

use crate::common;
use crate::judged::fixture::{Agents, Mark};
use crate::project::{commit, run, write};
use crate::recheck::fixed;
use crate::recheck::fixture::{Fixture, solved};
use crate::support::contained_change;
use antislop::config::Config;
use antislop::lean::code_review::{CheckStatus, Outcome, Scope};
use antislop::lean::store::{CodeReview, PartKind, PartState, ReviewPart, ReviewState};
use serde_json::Value;
use std::fs;

const ROLE: &str = "code-review-summary";
const WRITTEN: &str = "The change adds code. See F1.";
/// A function over the limit that no change of these tests touches.
const OLD: &str = "fn old() {\n    one();\n    two();\n    three();\n}\n";

fn short_functions(config: &mut Config) {
    config.code_size.max_function_lines = 3;
}

/// A file with an oversized function, and a second one without a problem.
fn agents() -> Agents {
    let files = [("src/a.rs", OLD.to_owned()), ("src/b.rs", "\n".to_owned())];
    Agents::configured(&files, short_functions)
}

fn change(agents: &Agents) {
    let changed = format!("{OLD}// PLANTED\n");
    write(&agents.project.root, "src/a.rs", &changed);
    write(&agents.project.root, "assets/logo.bin", "\0\u{1}\0");
    run(&agents.project.root, &["add", "-A"]);
}

/// The events that show a summary, oldest first.
fn summaries(agents: &Agents) -> Vec<Value> {
    let project = &agents.project;
    let events = project
        .core
        .store
        .events_since(&project.conversation, 0, 10_000);
    let events = events.unwrap().into_iter();
    let shown = events.filter(|event| event.kind == "code_review_summary");
    shown.map(|event| event.payload).collect()
}

fn summary_part(review: &CodeReview) -> Option<&ReviewPart> {
    let mut parts = review.parts.iter();
    parts.find(|part| part.kind == PartKind::Summary)
}

fn turns(marks: &[Mark]) -> usize {
    let starts = marks.iter().filter(|mark| mark.event == "start");
    starts.filter(|mark| mark.role == ROLE).count()
}

/// What the last summary agent was told.
fn told(agents: &Agents) -> String {
    let path = agents.project.directory.path().join("codex.summary");
    fs::read_to_string(path).unwrap()
}

/// A review of `scope` in a session of its own, after `before` summary turns.
fn summarised(agents: &mut Agents, scope: &Scope, before: usize) {
    agents.project.new_session();
    let review = agents.reviewed(scope);
    let findings = agents.project.findings(&review.id);

    assert!(!findings.is_empty(), "{scope}");
    let oversized = findings.iter().any(|f| f.check.starts_with("size:"));
    assert!(!oversized, "{scope}: the unchanged function is listed");
    assert_eq!(turns(&agents.marks()), before + 1, "{scope}");
    let last = review.parts.last().unwrap();
    assert_eq!(
        (last.kind, last.state),
        (PartKind::Summary, PartState::Done)
    );
    assert!(last.turn.is_some() && last.text.is_some());
    let shown = summaries(agents);
    assert_eq!(shown.len(), 1, "{scope}: {shown:?}");
    assert_eq!(shown[0]["review"], review.id.as_str());
    assert_eq!(shown[0]["report"], WRITTEN);
}

#[test]
fn a_review_of_a_change_has_findings_and_one_summary() {
    let mut agents = agents();
    change(&agents);
    summarised(&mut agents, &Scope::WorkingDiff, 0);
    commit(&agents.project.root, "change");
    summarised(&mut agents, &Scope::Commit("HEAD".into()), 1);
    let range = Scope::Range {
        from: "HEAD~1".into(),
        to: "HEAD".into(),
    };
    summarised(&mut agents, &range, 2);

    agents.project.new_session();
    let directory = agents.reviewed(&Scope::Paths(vec!["src".into()]));

    assert!(summary_part(&directory).is_none());
    assert_eq!(turns(&agents.marks()), 3);
    assert!(summaries(&agents).is_empty());
}

#[test]
fn the_agent_is_told_the_change_its_findings_and_what_was_not_reached() {
    let agents = agents();
    change(&agents);
    commit(&agents.project.root, "change");
    agents.set(".fail.code-reviewer", "R900");

    let review = agents.reviewed(&Scope::Commit("HEAD".into()));

    let told = told(&agents);
    let base = review.base.as_deref().unwrap();
    assert!(told.contains(&format!("base {base}, commit {}", review.snapshot)));
    assert!(told.contains("- src/a.rs lines "), "{told}");
    let found = &agents.project.findings(&review.id)[0];
    let listed = format!("- F{} [", found.number);
    assert!(
        told.contains(&listed) && told.contains("src/a.rs:6"),
        "{told}"
    );
    assert!(told.contains("- R900 A planted problem"), "{told}");
    assert!(told.contains("- skipped file assets/logo.bin: "), "{told}");
    assert!(told.contains("switched off, so not checked: "), "{told}");
}

#[test]
fn a_summary_adds_no_message_and_starts_no_orchestrator_turn() {
    let agents = agents();
    change(&agents);
    let review = agents.reviewed(&Scope::WorkingDiff);
    let project = &agents.project;
    let core = &project.core;

    core.pause(&project.conversation, true).unwrap();
    core.pause(&project.conversation, false).unwrap();
    common::wait_until("the session is idle", || {
        core.is_idle(&project.conversation)
    });

    let messages = core.store.messages_after(&project.conversation, 0);
    assert_eq!(messages.unwrap(), []);
    let turn = core.store.last_turn(&project.conversation, "orchestrator");
    assert!(turn.unwrap().is_none());
    assert_eq!(agents.read().revision, review.revision);
}

#[test]
fn a_failed_summary_keeps_the_review_and_is_all_that_continue_runs() {
    let agents = agents();
    change(&agents);
    agents.set(".fail.code-review-summary", "summary");

    let failed = agents.reviewed(&Scope::WorkingDiff);

    let part = summary_part(&failed).unwrap();
    assert_eq!(part.state, PartState::Failed);
    let reason = part.reason.clone().unwrap();
    assert!(reason.contains("Not logged in"), "{reason}");
    let others = failed.parts.iter().filter(|p| p.kind != PartKind::Summary);
    assert!(others.clone().all(|p| p.state == PartState::Done));
    assert!(!agents.project.findings(&failed.id).is_empty());
    let unreached = |check: &CheckStatus| *check == CheckStatus::NotReached;
    assert!(!failed.results.iter().any(|r| unreached(&r.status)));
    assert_eq!(summaries(&agents)[0]["error"], reason.as_str());

    let before = agents.marks().len();
    agents.unset(".fail.code-review-summary");
    let core = &agents.project.core;
    core.continue_code_review(&failed.id).unwrap();
    let complete = agents.finished();

    let marks = agents.marks();
    assert!(marks[before..].iter().all(|mark| mark.role == ROLE));
    assert_eq!(turns(&marks), 2);
    assert_eq!(complete.state, ReviewState::Complete);
    assert_eq!(summaries(&agents)[1]["report"], WRITTEN);
    let again = core.continue_code_review(&failed.id).unwrap_err();
    assert_eq!(again.to_string(), "nothing is missing");
}

#[test]
fn new_results_of_another_part_get_a_new_summary() {
    let agents = agents();
    change(&agents);
    agents.set(".fail.code-reviewer", "R900");
    let failed = agents.reviewed(&Scope::WorkingDiff);
    assert_eq!(summaries(&agents).len(), 1);
    agents.unset(".fail.code-reviewer");

    let core = &agents.project.core;
    core.continue_code_review(&failed.id).unwrap();
    let complete = agents.finished();

    assert_eq!(turns(&agents.marks()), 2);
    assert_eq!(summaries(&agents).len(), 2);
    assert_eq!(summary_part(&complete).unwrap().state, PartState::Done);
    assert!(!told(&agents).contains("- R900 "));
}

#[test]
fn a_stopped_review_gets_its_summary_once_continued() {
    let agents = agents();
    change(&agents);
    agents.set(".hold.code-reviewer", "R900");
    let review = agents.project.review(&Scope::WorkingDiff).unwrap();
    agents.wait_for_starts("a check agent waits", |starts| !starts.is_empty());
    let core = &agents.project.core;

    core.stop_code_review(&review).unwrap();
    let stopped = agents.finished();

    assert_eq!(stopped.state, ReviewState::Stopped);
    assert_eq!(
        summary_part(&stopped).unwrap().state,
        PartState::Interrupted
    );
    assert_eq!(turns(&agents.marks()), 0);
    assert!(summaries(&agents).is_empty());

    agents.unset(".hold.code-reviewer");
    core.continue_code_review(&review).unwrap();
    agents.finished();

    assert_eq!(turns(&agents.marks()), 1);
    assert_eq!(summaries(&agents).len(), 1);
}

#[test]
fn continue_runs_a_failed_summary_and_a_failed_recheck_together() {
    let fixture = Fixture::of_commit(solved(), ".fail-summary");
    fixture.set(".fail-recheck", "");
    fixed(&fixture, contained_change());
    let store = &fixture.project.core.store;
    let read = || {
        let review = store.code_review(&fixture.project.conversation);
        review.unwrap().unwrap()
    };
    let before = read();
    assert_eq!(summary_part(&before).unwrap().state, PartState::Failed);
    let rechecks = fixture.rechecks();
    let unanswered = before.unanswered.len();
    assert!(unanswered > 0 && fixture.summaries() == 1);

    fixture.unset(".fail-summary");
    fixture.unset(".fail-recheck");
    let core = &fixture.project.core;
    core.continue_code_review(&fixture.review).unwrap();
    fixture.settled();

    assert_eq!(fixture.rechecks(), rechecks + unanswered);
    assert_eq!(fixture.summaries(), 2);
    let after = read();
    let summary = summary_part(&after).unwrap();
    assert_eq!(summary.state, PartState::Done);
    let kept = after.parts.len() - 1;
    assert_eq!(after.parts[..kept], before.parts[..kept]);
    assert!(fixture.all(Outcome::Fixed));
    let again = core.continue_code_review(&fixture.review).unwrap_err();
    assert_eq!(again.to_string(), "nothing is missing");
}
