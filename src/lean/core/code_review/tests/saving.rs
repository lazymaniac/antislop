//! What a failed save or a job that never started leaves behind, and what is
//! fixed at the start.

use super::refusals::refused;
use super::*;

fn sql(fixture: &Fixture, statements: &str) {
    fixture.core.store.db().execute_batch(statements).unwrap();
}

fn continued(fixture: &Fixture, review: &str) -> (CodeReview, Vec<u32>) {
    let (dispatch, ran) = recording(None);
    let core = &fixture.core;
    core.continue_code_review_with(review, dispatch).unwrap();
    let after = fixture.finished();
    (after, sorted(&ran))
}

#[test]
fn a_part_that_cannot_be_saved_leaves_the_review_interrupted_until_continued() {
    let fixture = Fixture::new();
    sql(
        &fixture,
        "CREATE TRIGGER full BEFORE UPDATE ON code_review_parts
         WHEN NEW.kind='command' AND NEW.state IN ('running','failed')
         BEGIN SELECT RAISE(ABORT,'disk is full'); END",
    );
    let (dispatch, _) = recording(None);
    let review = fixture.start(dispatch).unwrap();

    let left = fixture.finished();
    assert_eq!(left.state, ReviewState::Interrupted);
    assert!(left.reason.as_ref().unwrap().contains("disk is full"));
    let command = positions(&left, |part| part.kind == PartKind::Command);
    let interrupted = positions(&left, |part| part.state == PartState::Interrupted);
    assert_eq!(interrupted, command);
    assert!(results(&left, PartKind::Command)[0].note.contains("full"));

    sql(&fixture, "DROP TRIGGER full");
    let (after, ran) = continued(&fixture, &review);
    assert_eq!(after.state, ReviewState::Complete);
    assert_eq!(ran, command);
}

#[test]
fn a_review_whose_job_cannot_start_is_not_left_running() {
    let fixture = Fixture::new();
    sql(
        &fixture,
        "CREATE TRIGGER unreadable AFTER INSERT ON code_reviews
         BEGIN UPDATE code_reviews SET inventory='7' WHERE id=NEW.id; END",
    );

    refused(&fixture);

    let db = fixture.core.store.db();
    let state = db.query_row("SELECT state FROM code_reviews", [], |row| {
        row.get::<_, String>(0)
    });
    assert_eq!(state.unwrap(), "interrupted");
    assert!(!fixture.core.activity.review_running(&fixture.conversation));
}

#[test]
fn a_review_runs_when_its_progress_cannot_be_announced() {
    let fixture = Fixture::new();
    sql(
        &fixture,
        "CREATE TRIGGER silent BEFORE INSERT ON events
         WHEN NEW.kind='code_review_progress'
         BEGIN SELECT RAISE(ABORT,'no events'); END",
    );
    let (dispatch, _) = recording(None);
    fixture.start(dispatch).unwrap();

    let complete = fixture.finished();
    assert_eq!(complete.state, ReviewState::Complete);
    let done = positions(&complete, |part| part.state == PartState::Done);
    assert_eq!(done.len(), complete.parts.len());
}

#[test]
fn stop_leaves_another_review_of_the_session_alone() {
    let fixture = Fixture::new();
    let (dispatch, _) = recording(None);
    let review = fixture.start(dispatch).unwrap();
    fixture.finished();
    let core = &fixture.core;
    let store = &core.store;
    store
        .set_code_review_state(&review, ReviewState::Running, None)
        .unwrap();
    let task_review = core.reserve_review(&fixture.conversation).unwrap();

    let error = core.stop_code_review(&review).unwrap_err().to_string();

    assert_eq!(error, "this code review is not running");
    assert!(!task_review.load(Ordering::SeqCst));
}

#[test]
fn gate_and_judged_parts_keep_the_reviewer_chosen_at_the_start() {
    let fixture = Fixture::new();
    let (dispatch, _) = recording(Some(PartKind::Judged));
    let review = fixture.start(dispatch).unwrap();
    let started = fixture.finished().parts;
    for part in &started {
        let judged = matches!(part.kind, PartKind::Gate | PartKind::Judged);
        assert_eq!(part.reviewer.is_some(), judged, "{part:?}");
    }
    let mut config = (*fixture.core.config_snapshot()).clone();
    config.profiles.get_mut("agent").unwrap().model = Some("another".into());
    fixture.core.replace_config(config);

    let (continued, _) = continued(&fixture, &review);

    let reviewers = |parts: &[ReviewPart]| -> Vec<_> {
        parts.iter().map(|part| part.reviewer.clone()).collect()
    };
    assert_eq!(reviewers(&continued.parts), reviewers(&started));
}

#[test]
fn independent_turn_picks_up_live_config_updates_for_a_stored_part() {
    let fixture = Fixture::new();
    let (dispatch, _) = recording(Some(PartKind::Judged));
    let _review = fixture.start(dispatch).unwrap();
    let started = fixture.finished().parts;
    let stored = started
        .iter()
        .find(|part| part.kind == PartKind::Judged)
        .and_then(|part| part.reviewer.clone())
        .expect("judged part stores a reviewer");

    let mut config = (*fixture.core.config_snapshot()).clone();
    config.profiles.get_mut(&stored.profile).unwrap().model = Some("updated-model".into());
    fixture.core.replace_config(config);

    let setup = super::super::job::independent_turn(
        &fixture.core,
        &fixture.conversation,
        "code-reviewer:1".into(),
        fixture.project.clone(),
        stored,
    );
    let chain = setup.profile.unwrap();
    assert_eq!(chain.primary.model.as_deref(), Some("updated-model"));
}

#[test]
fn restarting_a_review_agent_restarts_only_that_role_without_waking_orchestrator() {
    let fixture = Fixture::new();
    let (entered, ready) = mpsc::channel();
    let (release_tx, release_rx) = mpsc::channel();
    let release = Arc::new(Mutex::new(release_rx));
    let tested = Arc::new(AtomicBool::new(false));
    let dispatch: Dispatch = Arc::new(move |job, part, desk| {
        if part.kind != PartKind::Judged || tested.swap(true, Ordering::SeqCst) {
            return Ok(passed(part));
        }
        let role = format!("code-reviewer:{}", desk.name);
        let first = job.slot.begin_role_turn(&role);
        let other = job.slot.begin_role_turn("code-reviewer:other");
        let _ = entered.send(role.clone());
        wait_until(|| first.was_restarted() || job.slot.was_stopped());
        assert!(first.was_restarted(), "targeted role should be restarted");
        assert!(
            !other.was_restarted(),
            "unrelated review role must stay untouched"
        );
        assert!(
            !job.slot.was_stopped(),
            "whole review must stay running when one role restarts"
        );
        let _ = release.lock().unwrap().recv();
        Ok(passed(part))
    });
    let _review = fixture.start(dispatch).unwrap();
    let role = ready.recv_timeout(Duration::from_secs(30)).unwrap();

    let notice = fixture
        .core
        .restart_review_agent(&fixture.conversation, &role)
        .unwrap();
    assert!(notice.contains(&role), "{notice}");
    let _ = release_tx.send(());
    let complete = fixture.finished();
    assert_eq!(complete.state, ReviewState::Complete);
    assert!(
        fixture
            .core
            .store
            .messages_after(&fixture.conversation, 0)
            .unwrap()
            .is_empty(),
        "restarting a review agent must not inject orchestration messages"
    );
    assert!(
        fixture
            .core
            .store
            .last_turn(&fixture.conversation, ORCHESTRATOR)
            .unwrap()
            .is_none(),
        "restarting a review agent must not wake the orchestrator"
    );
}

#[test]
fn restarting_a_stopped_review_agent_continues_the_review_without_waking_orchestrator() {
    let fixture = Fixture::new();
    let (review, _) = held_review(&fixture);
    fixture.core.stop_code_review(&review).unwrap();
    assert_eq!(fixture.finished().state, ReviewState::Stopped);

    let notice = fixture
        .core
        .restart_review_agent(&fixture.conversation, "code-reviewer:1")
        .unwrap();
    assert!(notice.contains("continuing the code review"), "{notice}");
    let after = fixture.finished();
    assert_eq!(after.state, ReviewState::Complete);
    assert!(
        fixture
            .core
            .store
            .messages_after(&fixture.conversation, 0)
            .unwrap()
            .is_empty()
    );
    assert!(
        fixture
            .core
            .store
            .last_turn(&fixture.conversation, ORCHESTRATOR)
            .unwrap()
            .is_none()
    );
}
