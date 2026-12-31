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
    store.add_plan(conversation, &[spec]).unwrap().remove(0)
}

impl Store {
    #[track_caller]
    pub(in crate::lean) fn test_conversation(&self, project: &Path) -> Conversation {
        self.create_conversation(project.to_str().unwrap()).unwrap()
    }

    pub(in crate::lean) fn test_completion(&self, task: &Task, report: &str) {
        let conversation = self.plan_conversation(&task.plan_id).unwrap();
        let turn = self
            .start_turn(
                &conversation,
                &format!("worker:{}", task.id),
                "fixture",
                0,
                Some(&task.plan_id),
            )
            .unwrap();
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
        self.finish_turn(&turn.id, TurnStatus::Done, None).unwrap();
    }

    pub(in crate::lean) fn test_result_source(&self, task: &Task, producer: &Task) {
        self.db().execute("INSERT INTO task_result_sources(task_id,generation,producer_task_id) VALUES(?1,?2,?3)",params![task.id,task.input_generation,producer.id]).unwrap();
    }
}
