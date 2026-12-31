use crate::lean::core::orchestration::comment_helpers::comment_label;
use crate::lean::*;

impl Core {
    /// Gives the planner a change that the user described in words, for one
    /// task or for the whole plan. Comments that still wait on the plan go
    /// with it, because the plan they are about is about to change.
    pub fn change_task(
        self: &Arc<Self>,
        conversation: &str,
        plan_id: &str,
        task: Option<&str>,
        change: TaskChange,
        text: &str,
    ) -> Result<Comment> {
        let text = text.trim();
        require(!text.is_empty(), "say what to change")?;
        require(
            task.is_some() || change == TaskChange::Add,
            "this change needs a task",
        )?;
        require(
            !self.store.workflow(conversation)?.interviewing(),
            "answer the questions about the goal first; the plan can change after that",
        )?;
        let plan = self.changeable_plan(conversation, plan_id)?;
        let target = match task {
            Some(id) => {
                let row = plan.iter().find(|row| row.spec["id"] == id);
                let row = row
                    .ok_or_else(|| Error::Invalid(format!("the plan has no task {id} any more")))?;
                require(
                    row.status != status::APPROVED,
                    &format!("{id} is finished, so it is locked"),
                )?;
                format!("plan:{plan_id}:task:{id}")
            }
            None => format!("plan:{plan_id}"),
        };
        let label = comment_label(&target, &plan);
        let comment = Comment {
            id: 0,
            plan_id: Some(plan_id.into()),
            label: format!("{label}; requested change: {}", change.request(task)),
            target,
            text: text.into(),
            status: "open".into(),
            message: 0,
        };
        let sent = self.store.send_with_drafts(conversation, &comment)?;
        self.wake(conversation);
        Ok(sent)
    }

    /// The tasks of the plan in work, or of the one the user reviews.
    fn changeable_plan(&self, conversation: &str, plan_id: &str) -> Result<Vec<Task>> {
        let latest = self.store.latest_plan(conversation)?;
        if latest.first().is_some_and(|task| task.plan_id == plan_id) {
            return Ok(latest);
        }
        let accepted = self.store.accepted_plan(conversation)?;
        require(
            accepted.as_deref() == Some(plan_id),
            "another plan replaced this one: open the current plan",
        )?;
        self.store.plan(plan_id)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lean::plan_tests::analysis_spec;

    fn session_with_plan() -> (tempfile::TempDir, Arc<Core>, String, String) {
        let (dir, core, id) = Core::example_session();
        let request = core.store.test_user_message(&id, "Inspect");
        core.store
            .interview_summary(&id, "Inspect", request.seq)
            .unwrap();
        core.store.confirm_scope_for_test(&id);
        let mut later = analysis_spec("t2", "Check the parser", "Check it");
        later["depends_on"] = json!(["t1"]);
        let first = analysis_spec("t1", "Read the parser", "Read it");
        let plan = core.store.add_plan(&id, &[first, later]).unwrap();
        // The agents stay out of these tests.
        core.pause(&id, true).unwrap();
        (dir, core, id, plan[0].plan_id.clone())
    }

    #[test]
    fn a_described_change_reaches_the_planner_with_the_comments_that_wait() {
        let (_dir, core, id, plan) = session_with_plan();
        let line = format!("plan:{plan}:line:2");
        core.comment_scoped(&id, Some(&plan), &line, "Name the module")
            .unwrap();
        let sent = core
            .change_task(
                &id,
                &plan,
                Some("t1"),
                TaskChange::Split,
                " One task per file \n",
            )
            .unwrap();
        assert_eq!(sent.status, "open");
        assert_eq!(sent.text, "One task per file");
        assert_eq!(sent.target, format!("plan:{plan}:task:t1"));
        assert_eq!(
            sent.label,
            format!(
                "task t1 \"Read the parser\" of the plan {plan}; requested change: split this task into several"
            )
        );
        assert!(core.store.comments(&id, "draft").unwrap().is_empty());
        let messages = core.store.messages_by(&id, "user", 0).unwrap();
        let message = messages.last().unwrap();
        assert_eq!(message.seq, sent.message);
        for text in ["Name the module", "One task per file", &sent.label] {
            assert!(message.text.contains(text), "{text}: {}", message.text);
        }
        assert!(core.planner_owns_turn(&id, message.seq).unwrap());
    }

    #[test]
    fn a_new_task_needs_no_task_to_follow_but_every_other_change_does() {
        let (_dir, core, id, plan) = session_with_plan();
        let sent = core
            .change_task(&id, &plan, None, TaskChange::Add, "Write the docs")
            .unwrap();
        assert_eq!(sent.target, format!("plan:{plan}"));
        assert!(sent.label.ends_with("requested change: add a task"));
        for change in [TaskChange::Edit, TaskChange::Split, TaskChange::Retire] {
            let refused = core.change_task(&id, &plan, None, change, "x").unwrap_err();
            assert!(refused.to_string().contains("needs a task"), "{refused}");
        }
    }

    #[test]
    fn a_finished_task_is_locked_and_the_ones_in_work_are_not() {
        let (_dir, core, id, plan) = session_with_plan();
        let mut first = core.store.plan(&plan).unwrap().remove(0);
        let change = |task: &str, text: &str| {
            core.change_task(&id, &plan, Some(task), TaskChange::Edit, text)
        };
        for status in [status::QUEUED, status::WORKING, status::REVIEWING] {
            first.status = status.into();
            core.store.update_task(&first).unwrap();
            change("t1", "Read the lexer too").unwrap();
        }
        first.status = status::APPROVED.into();
        core.store.update_task(&first).unwrap();
        let refused = change("t1", "Read the lexer too").unwrap_err();
        assert!(refused.to_string().contains("t1 is finished"), "{refused}");
        change("t2", "Check the lexer too").unwrap();
        for (task, text, reason) in [
            ("t9", "x", "no task t9"),
            ("t2", "  ", "say what to change"),
        ] {
            let refused = change(task, text).unwrap_err();
            assert!(refused.to_string().contains(reason), "{refused}");
        }
    }

    #[test]
    fn a_plan_that_was_replaced_takes_no_change() {
        let (_dir, core, id, plan) = session_with_plan();
        core.store
            .add_plan(&id, &[analysis_spec("t1", "Read it all", "Read it")])
            .unwrap();
        let refused = core
            .change_task(&id, &plan, Some("t1"), TaskChange::Edit, "x")
            .unwrap_err();
        assert!(refused.to_string().contains("replaced"), "{refused}");
    }
}
