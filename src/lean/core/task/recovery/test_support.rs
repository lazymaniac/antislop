use super::*;
use crate::lean::plan_tests::analysis_spec;

pub(super) fn recovery_fixture() -> (tempfile::TempDir, Arc<Core>, String, Task, store::Turn) {
    let (directory, core, conversation) = Core::example_session();
    let message = core
        .store
        .test_user_message(&conversation, "Validate results");
    core.store
        .interview_summary(&conversation, &message.text, message.seq)
        .unwrap();
    core.store.confirm_scope_for_test(&conversation);
    let run = core
        .store
        .create_scope(&conversation, &message.text)
        .unwrap();
    let spec = analysis_spec("integration-gate", "Integration", "Validate");
    let mut accepted = core.store.test_task(&conversation, &spec);
    core.store
        .bind_plan_scope(&conversation, &accepted.plan_id, &run.id)
        .unwrap();
    accepted.status = status::FAILED.into();
    core.store.update_task(&accepted).unwrap();
    let authorize = |plan: &str| {
        core.store
            .db()
            .execute(
                "INSERT INTO plan_activations(plan_id,conversation_id) VALUES(?1,?2)",
                rusqlite::params![plan, conversation],
            )
            .unwrap();
    };
    authorize(&accepted.plan_id);
    let upto = core
        .store
        .messages_after(&conversation, 0)
        .unwrap()
        .last()
        .unwrap()
        .seq;
    let turn = core
        .store
        .test_turn(&conversation, ORCHESTRATOR, upto, Some(&accepted.plan_id));
    core.pause(&conversation, true).unwrap();
    core.activity
        .running
        .lock()
        .unwrap()
        .insert(conversation.clone(), Arc::new(AtomicBool::new(false)));
    core.activity
        .plans
        .lock()
        .unwrap()
        .insert(conversation.clone(), Arc::new(AtomicBool::new(false)));
    (directory, core, conversation, accepted, turn)
}
