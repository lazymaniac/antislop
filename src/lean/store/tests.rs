use super::*;
use serde_json::json;

mod agent_exchange;
mod completion_actions;
mod events_and_recovery;
mod image_attachments;
mod plan_events;
mod result_documents;
mod rows_and_feedback;
mod schema_and_comments;
mod upgrade;

mod plan_history;
mod plan_revision;
mod provider_blocks;
mod restart_hold;
mod review_risks;
mod switch_reads;

fn planned_task(store: &Store, conversation: &str) -> Task {
    let spec = json!({"id":"work","title":"Work","acceptance_criteria":[{"id":"C1","text":"Done"}],
        "goal":"Do work","change_kind":"none","kind":"analysis"});
    store.test_task(conversation, &spec)
}

impl Store {
    #[track_caller]
    pub(in crate::lean) fn test_conversation(&self, project: &Path) -> Conversation {
        self.create_conversation(project.to_str().unwrap()).unwrap()
    }

    /// Store a one-task plan and return its task with the assigned runtime ID.
    #[track_caller]
    pub(in crate::lean) fn test_task(&self, conversation: &str, spec: &Value) -> Task {
        self.add_plan(conversation, std::slice::from_ref(spec))
            .unwrap()
            .remove(0)
    }

    #[track_caller]
    pub(in crate::lean) fn test_turn(
        &self,
        conversation: &str,
        role: &str,
        upto_message: u64,
        plan_id: Option<&str>,
    ) -> Turn {
        self.start_turn(conversation, role, "fixture", upto_message, plan_id)
            .unwrap()
    }

    #[track_caller]
    pub(in crate::lean) fn test_user_message(&self, conversation: &str, text: &str) -> Message {
        self.add_message(conversation, "user", text).unwrap()
    }

    #[track_caller]
    pub(in crate::lean) fn test_turn_done(&self, turn: &str) {
        self.finish_turn(turn, TurnStatus::Done, None).unwrap();
    }

    #[track_caller]
    pub(in crate::lean) fn test_session_event(
        &self,
        conversation: &str,
        kind: &str,
        payload: &Value,
    ) -> u64 {
        self.append_event(conversation, None, None, kind, payload)
            .unwrap()
    }

    pub(in crate::lean) fn test_completion(&self, task: &Task, report: &str) {
        let conversation = self.plan_conversation(&task.plan_id).unwrap();
        let turn = self.test_turn(
            &conversation,
            &format!("worker:{}", task.id),
            0,
            Some(&task.plan_id),
        );
        self.save_turn_result(
            &turn.id,
            &crate::lean::turn_result::TurnResult::Completed {
                summary: report
                    .lines()
                    .find(|line| !line.trim().is_empty())
                    .unwrap_or("Fixture result")
                    .into(),
                report: report.into(),
                commit_message: String::new(),
                selection: None,
            },
        )
        .unwrap();
        self.test_turn_done(&turn.id);
    }

    pub(in crate::lean) fn test_result_source(&self, task: &Task, producer: &Task) {
        self.db().execute("INSERT INTO task_result_sources(task_id,generation,producer_task_id) VALUES(?1,?2,?3)",params![task.id,task.input_generation,producer.id]).unwrap();
    }
}
