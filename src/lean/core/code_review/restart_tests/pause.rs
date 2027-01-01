//! A pause during a run, and a review asked for in a paused session.

use super::*;
use crate::lean::code_review::{Choices, Scope, resolve};
use crate::lean::store::ReviewPart;
use std::thread;

/// The parts that ran, and what lets those of agents return.
struct Gate {
    ran: Arc<Mutex<Vec<u32>>>,
    open: Arc<AtomicBool>,
}

fn gated() -> (Dispatch, Gate) {
    let ran = Arc::new(Mutex::new(Vec::new()));
    let open = Arc::new(AtomicBool::new(false));
    let (seen, release) = (ran.clone(), open.clone());
    let dispatch: Dispatch = Arc::new(move |_, part, _| {
        seen.lock().unwrap().push(part.position);
        if part.kind != PartKind::Command {
            wait_until(|| release.load(Ordering::SeqCst));
        }
        Ok(passed(part))
    });
    (dispatch, Gate { ran, open })
}

/// How many parts have started when each desk is at its first: the commands, which
/// have ended by then, and one part at the desk of the gates and for each portion
/// of the judged parts.
fn started(parts: &[ReviewPart]) -> usize {
    let of_kind = |kind| parts.iter().filter(move |part| part.kind == kind);
    let agents = of_kind(PartKind::Gate).chain(of_kind(PartKind::Judged));
    let mut desks = Vec::new();
    for part in agents {
        let judged = part.kind == PartKind::Judged;
        let portion = judged.then(|| (part.files.clone(), part.reviewer.clone()));
        if !desks.contains(&portion) {
            desks.push(portion);
        }
    }
    of_kind(PartKind::Command).count() + desks.len()
}

/// Pauses the session while one part of each desk runs and lets those finish.
/// Returns what ran up to then.
fn paused_run(fixture: &Fixture) -> (String, Gate, Vec<u32>) {
    let (dispatch, gate) = gated();
    let review = fixture.start(dispatch).unwrap();
    let first = started(&fixture.read().parts);
    wait_until(|| gate.ran.lock().unwrap().len() == first);
    fixture.core.pause(&fixture.conversation, true).unwrap();
    gate.open.store(true, Ordering::SeqCst);
    let ran = sorted(&gate.ran);
    wait_until(|| {
        let parts = fixture.read().parts;
        let mut running = parts.iter().filter(|part| ran.contains(&part.position));
        running.all(|part| part.state == PartState::Done)
    });
    (review, gate, ran)
}

#[test]
fn a_paused_review_starts_no_part_until_the_session_is_continued() {
    let fixture = Fixture::new();
    let (_, gate, first) = paused_run(&fixture);
    thread::sleep(Duration::from_millis(600));

    let waiting = fixture.read();
    assert_eq!(waiting.state, ReviewState::Running);
    assert!(waiting.paused);
    assert_eq!(sorted(&gate.ran), first);
    let pending = positions(&waiting, |part| part.state == PartState::Pending);
    assert!(!pending.is_empty());

    fixture.core.pause(&fixture.conversation, false).unwrap();
    let complete = fixture.finished();
    assert_eq!(complete.state, ReviewState::Complete);
    assert!(!complete.paused);
    let dispatched = positions(&complete, |part| part.kind != PartKind::Size);
    assert_eq!(sorted(&gate.ran), dispatched);
}

#[test]
fn continue_lifts_the_pause_that_a_running_review_waits_for() {
    let fixture = Fixture::new();
    let (review, gate, _) = paused_run(&fixture);

    let (dispatch, second_job) = recording(None);
    let core = &fixture.core;
    core.continue_code_review_with(&review, dispatch).unwrap();

    assert!(!paused(&fixture));
    let complete = fixture.finished();
    assert_eq!(complete.state, ReviewState::Complete);
    let dispatched = positions(&complete, |part| part.kind != PartKind::Size);
    assert_eq!(sorted(&gate.ran), dispatched);
    assert!(second_job.lock().unwrap().is_empty());
}

/// Continuing a paused review is refused once `add` gave the session other
/// work, which the reason names.
fn assert_stays_paused(add: impl FnOnce(&Fixture), other: &str) {
    let fixture = Fixture::new();
    let (review, gate, first) = paused_run(&fixture);
    add(&fixture);

    let refused = fixture.core.continue_code_review(&review);

    let reason = refused.unwrap_err().to_string();
    assert!(reason.contains(other), "{reason}");
    assert!(paused(&fixture));
    assert_eq!(sorted(&gate.ran), first);
    fixture.core.stop_code_review(&review).unwrap();
    fixture.finished();
}

#[test]
fn a_running_review_stays_paused_while_the_session_holds_a_message() {
    let add = |fixture: &Fixture| {
        let store = &fixture.core.store;
        let conversation = &fixture.conversation;
        store.test_user_message(conversation, "what next?");
    };
    assert_stays_paused(add, "unanswered messages");
}

#[test]
fn a_running_review_stays_paused_while_another_agent_waits() {
    let add = |fixture: &Fixture| {
        let store = &fixture.core.store;
        let conversation = &fixture.conversation;
        store
            .start_turn(conversation, "worker:other", "codex", 0, None)
            .unwrap();
    };
    assert_stays_paused(add, "waiting agents");
}

#[test]
fn a_paused_review_can_be_stopped() {
    let fixture = Fixture::new();
    let (review, gate, first) = paused_run(&fixture);

    fixture.core.stop_code_review(&review).unwrap();

    assert_eq!(fixture.finished().state, ReviewState::Stopped);
    assert_eq!(sorted(&gate.ran), first);
}

#[test]
fn a_review_is_not_started_in_a_paused_session() {
    let fixture = Fixture::new();
    fixture.core.pause(&fixture.conversation, true).unwrap();
    let resolved = resolve(&fixture.project, &Scope::Project).unwrap();

    let core = &fixture.core;
    let refused = core.start_code_review(
        &fixture.conversation,
        &Scope::Project,
        &resolved,
        Choices::for_scope(&Scope::Project),
    );

    let reason = refused.unwrap_err().to_string();
    let expected = "the session is paused; continue it before starting a code review";
    assert_eq!(reason, expected);
    assert!(!core.activity.review_running(&fixture.conversation));
    let stored = core.store.code_review(&fixture.conversation).unwrap();
    assert_eq!(stored, None);
}
