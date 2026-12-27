use super::*;
use crate::lean::turn_result::TurnResult;

fn reframing() -> TurnResult {
    TurnResult::Reframing {
        expert_contrast: "e".into(),
        rawest_material: "r".into(),
        methods_and_tools: "m".into(),
        independent_evidence: "i".into(),
        reframed_request: "Request, verifiably".into(),
    }
}

struct Handoff {
    conversation: String,
    entry: u64,
    turn: String,
    session: String,
}

/// A handoff that a turn, which failed afterwards, claimed with `session`.
fn claimed_handoff(fixture: &Fixture, store: &Store, session: String) -> Handoff {
    let project = fixture.project.to_str().unwrap();
    let conversation = store.create_conversation(project).unwrap().id;
    let request = store.add_message(&conversation, "user", "Request").unwrap();
    let start = || {
        store
            .start_turn(&conversation, ORCHESTRATOR, "pi", request.seq, None)
            .unwrap()
            .id
    };
    let origin = start();
    store
        .record_interview_reframing(&conversation, &origin, &reframing())
        .unwrap();
    store.finish_turn(&origin, TurnStatus::Done, None).unwrap();
    let entry = store.pending_interview_reframings(&conversation).unwrap()[0].entry_seq;
    let turn = start();
    store.set_session(&turn, &session).unwrap();
    store
        .bind_interview_reframing(&conversation, entry, &turn, &session)
        .unwrap();
    store.finish_turn(&turn, TurnStatus::Failed, None).unwrap();
    Handoff {
        conversation,
        entry,
        turn,
        session,
    }
}

/// One path below the state directory, and values that a rename must keep.
fn stored_values(fixture: &Fixture, file: &str) -> [String; 4] {
    let state = fixture.state.to_str().unwrap();
    [
        format!("{state}/{file}"),
        format!("{state}-sibling/{file}"),
        fixture.root.join(file).to_str().unwrap().to_owned(),
        format!("turn:{file}"),
    ]
}

/// `values` after the rename from `former`, which moves only the first one.
fn renamed(fixture: &Fixture, former: &Path, mut values: [String; 4]) -> [String; 4] {
    let relative = Path::new(&values[0]).strip_prefix(former).unwrap();
    values[0] = fixture.state.join(relative).to_str().unwrap().to_owned();
    values
}

fn assert_resumes(core: &Core, handoff: &Handoff, expected: &str) {
    let turn = core
        .store
        .last_turn(&handoff.conversation, ORCHESTRATOR)
        .unwrap()
        .unwrap();
    let session = core
        .interview_session(&handoff.conversation, ORCHESTRATOR, turn.session_id)
        .unwrap();
    assert_eq!(session, (Some(expected.to_owned()), true, true));
}

fn completed_session(core: &Core, handoff: &Handoff) -> Option<String> {
    core.store
        .active_interview_reframing(&handoff.conversation)
        .unwrap()
        .unwrap()
        .completed_session
}

#[test]
fn an_interview_handoff_keeps_its_session_across_the_rename() {
    let mut fixture = Fixture::new(1);
    let store = fixture.store();
    let claimed = stored_values(&fixture, "pi/sessions/claimed.jsonl")
        .map(|session| claimed_handoff(&fixture, &store, session));
    let [session, ..] = stored_values(&fixture, "pi/sessions/done.jsonl");
    let done = claimed_handoff(&fixture, &store, session);
    store
        .complete_interview_reframing(&done.conversation, done.entry, &done.turn, &done.session)
        .unwrap();
    drop(store);
    let former = rename_state(&mut fixture);
    let sessions = claimed.each_ref().map(|handoff| handoff.session.clone());
    let expected = renamed(&fixture, &former, sessions);
    let completed = fixture.state.join("pi/sessions/done.jsonl");

    for _start in 0..2 {
        let core = Core::open(&fixture.state, config()).unwrap();
        for (handoff, expected) in claimed.iter().zip(&expected) {
            assert_resumes(&core, handoff, expected);
        }
        assert_eq!(
            completed_session(&core, &done).as_deref(),
            completed.to_str()
        );
    }
}

#[test]
fn only_check_logs_below_the_state_directory_are_rewritten() {
    let mut fixture = Fixture::new(1);
    let logs = stored_values(&fixture, "verification/logs/tree/check.log");
    let store = fixture.store();
    for (tree, log) in logs.iter().enumerate() {
        store
            .db()
            .execute(
                "INSERT INTO verification_checks(tree,command,exit,log,finished_ms)
                 VALUES(?1,'check',0,?2,0)",
                params![tree.to_string(), log],
            )
            .unwrap();
    }
    drop(store);
    let former = rename_state(&mut fixture);
    let expected = renamed(&fixture, &former, logs);

    for _start in 0..2 {
        drop(Core::open(&fixture.state, config()).unwrap());
        let stored = fixture.lines("SELECT log FROM verification_checks ORDER BY tree");
        assert_eq!(stored, expected);
    }
}
