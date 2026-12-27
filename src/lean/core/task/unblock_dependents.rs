use crate::lean::mcp::CANCELLED;
use crate::lean::*;

impl Core {
    pub(in crate::lean) fn unblock_dependent_tasks(
        &self,
        conversation: &str,
        plan_id: &str,
        approved_task_id: &str,
    ) -> Result<()> {
        self.store.refresh_answer_waits(conversation)?;
        let tasks = self.store.plan(plan_id)?;
        for mut task in tasks_to_unblock(&tasks, approved_task_id) {
            task.status = status::QUEUED.to_string();
            // Whatever it showed while blocked no longer stands.
            task.feedback = None;
            self.publish_task(conversation, &task, None)?;
        }
        Ok(())
    }

    pub(in crate::lean) fn check_comments(
        &self,
        conversation: &str,
        plan: &str,
        spec_id: &str,
    ) -> String {
        let prefix = format!("check:{spec_id}:");
        let comments: Vec<(String, String)> = self
            .store
            .comments(conversation, "open")
            .unwrap_or_default()
            .into_iter()
            .filter(|comment| comment.plan_id.as_deref().is_none_or(|id| id == plan))
            .filter_map(|comment| {
                let id = comment.target.strip_prefix(&prefix)?.to_owned();
                Some((id, comment.text))
            })
            .collect();
        tasks::check_comments_text(&comments)
    }

    pub(in crate::lean) fn notice(&self, conversation: &str, text: &str) {
        if let Err(error) =
            self.store
                .append_event(conversation, None, None, "notice", &json!({"text": text}))
        {
            eprintln!("antislop: {text}; could not persist runtime notice: {error}");
        }
    }

    pub(in crate::lean) fn maybe_continue_plan(
        self: &Arc<Self>,
        conversation: &str,
        plan_id: &str,
    ) -> Result<()> {
        self.continue_plan_unless(conversation, plan_id, None, &AtomicBool::new(false))
    }

    /// Continues work a stop interrupted, and returns whether `work_left` found
    /// any. The floor is read first: a report published before it is seen by
    /// `work_left`, and one published after it is seen when the plan starts.
    pub(in crate::lean) fn continue_interrupted_plan(
        self: &Arc<Self>,
        conversation: &str,
        plan_id: &str,
        work_left: impl FnOnce() -> Result<bool>,
    ) -> Result<bool> {
        let floor = self.store.latest_event_seq(conversation)?;
        let left = work_left()?;
        if left {
            let never = AtomicBool::new(false);
            self.continue_plan_unless(conversation, plan_id, Some(floor), &never)?;
        }
        Ok(left)
    }

    /// Continues a plan unless `cancelled` is set before its start is itself
    /// registered for cancellation. `floor` marks a start that only continues
    /// interrupted work: a plan reported after that event has none left.
    pub(in crate::lean) fn continue_plan_unless(
        self: &Arc<Self>,
        conversation: &str,
        plan_id: &str,
        floor: Option<u64>,
        cancelled: &AtomicBool,
    ) -> Result<()> {
        self.store.refresh_answer_waits(conversation)?;
        let tasks = self.store.plan(plan_id)?;
        let has_queued = tasks.iter().any(|t| t.status == status::QUEUED);
        let all_approved = Task::all_approved(&tasks);
        if all_approved && self.park_recovering(conversation, AUDITOR) {
            return Ok(());
        }
        if (has_queued || all_approved) && !self.activity.plan_running(conversation) {
            self.start_continuation(conversation, plan_id, floor, cancelled)?;
        }
        Ok(())
    }

    fn start_continuation(
        self: &Arc<Self>,
        conversation: &str,
        plan_id: &str,
        floor: Option<u64>,
        cancelled: &AtomicBool,
    ) -> Result<()> {
        let mut reported = false;
        let started = self.start_plan_with_scope_lock(conversation, plan_id, |store, _| {
            require(!cancelled.load(Ordering::SeqCst), CANCELLED)?;
            reported = store.plan_reported_since(conversation, plan_id, floor)?;
            require(!reported, "the plan report is already published")?;
            store.active_plan_tasks(conversation, plan_id)
        });
        // Another start may have come first; it continues the plan too.
        if !reported && !self.activity.plan_running(conversation) {
            started?;
        }
        Ok(())
    }

    pub(in crate::lean) fn start_plan(
        self: &Arc<Self>,
        conversation: &str,
        plan_id: &str,
        queue: impl FnOnce(&Store, &AtomicBool) -> Result<Vec<Task>>,
    ) -> Result<Vec<Task>> {
        // A current writer may hold integration while waiting for orchestration.
        // Reject replacement start before waiting for that lock. The inner
        // check still closes the race with another start.
        require(
            !self.activity.plan_running(conversation),
            "a plan is already running; revise the active plan instead",
        )?;
        self.start_plan_with_scope_lock(conversation, plan_id, queue)
    }
}

fn tasks_to_unblock(tasks: &[Task], approved_task_id: &str) -> Vec<Task> {
    let target_spec_id = tasks
        .iter()
        .find(|task| task.id == approved_task_id || task.spec["id"] == approved_task_id)
        .and_then(|task| task.spec["id"].as_str())
        .unwrap_or_default();
    tasks
        .iter()
        .filter(|task| skipped_task_ready(tasks, task, approved_task_id, target_spec_id))
        .cloned()
        .collect()
}

fn skipped_task_ready(tasks: &[Task], task: &Task, approved: &str, target_spec: &str) -> bool {
    if !matches!(task.status.as_str(), status::SKIPPED | status::CANCELLED) {
        return false;
    }
    let dependencies: Vec<String> =
        serde_json::from_value(task.spec["depends_on"].clone()).unwrap_or_default();
    dependencies
        .iter()
        .any(|id| id == target_spec || id == approved)
        && dependencies
            .iter()
            .all(|id| dependency_approved(tasks, id, approved))
}

fn dependency_approved(tasks: &[Task], id: &str, approved: &str) -> bool {
    tasks.iter().any(|task| {
        (task.id == id || task.spec["id"] == id)
            && (task.status == status::APPROVED
                || task.id == approved
                || task.spec["id"] == approved)
    })
}

#[cfg(test)]
mod start_tests {
    use super::*;

    #[test]
    fn another_plan_start_does_not_wait_for_an_active_writers_integration_lock() {
        let directory = tempfile::tempdir().unwrap();
        let config = Config::from_toml(include_str!("../../../../examples/antislop.toml")).unwrap();
        let core = Core::open(&directory.path().join("state"), config).unwrap();
        let conversation = core
            .store
            .create_conversation(directory.path().to_str().unwrap())
            .unwrap();
        core.activity
            .plans
            .lock()
            .unwrap()
            .insert(conversation.id.clone(), Arc::new(AtomicBool::new(false)));
        let held = core.locks.integrating.lock().unwrap();
        let (tx, rx) = std::sync::mpsc::channel();
        let worker = core.clone();
        let id = conversation.id.clone();
        let joining = std::thread::spawn(move || {
            let result =
                worker.start_plan(&id, "replacement", |_, _| panic!("replacement was queued"));
            tx.send(result.map_err(|error| error.to_string())).unwrap();
        });
        let immediate = rx.recv_timeout(std::time::Duration::from_secs(120));
        drop(held);
        joining.join().unwrap();
        let error = immediate
            .expect("replacement start waited on active integration")
            .unwrap_err();
        assert!(error.contains("a plan is already running"), "{error}");
        assert!(core.activity.plan_running(&conversation.id));
        core.activity.plans.lock().unwrap().remove(&conversation.id);
    }

    #[test]
    fn continuing_a_plan_that_another_start_just_took_is_no_error() {
        let directory = tempfile::tempdir().unwrap();
        let config = Config::from_toml(include_str!("../../../../examples/antislop.toml")).unwrap();
        let core = Core::open(&directory.path().join("state"), config).unwrap();
        let id = core
            .store
            .create_conversation(directory.path().to_str().unwrap())
            .unwrap()
            .id;
        let task = json!({"id":"only","title":"Only","goal":"List inputs","kind":"analysis",
            "change_kind":"none","acceptance_criteria":[{"id":"C1","text":"Done"}]});
        let mut task = core.store.add_plan(&id, &[task]).unwrap().remove(0);
        task.status = status::QUEUED.into();
        core.store.update_task(&task).unwrap();
        let starting = core.locks.turn(&id, "plan-start");
        let held = starting.lock().unwrap();
        let (worker, conversation) = (core.clone(), id.clone());
        let continuing =
            std::thread::spawn(move || worker.maybe_continue_plan(&conversation, &task.plan_id));
        while core.activity.operations.lock().unwrap().is_empty() {
            assert!(!continuing.is_finished(), "no plan start was registered");
            std::thread::yield_now();
        }
        core.activity.set_plan_running_for_test(&id, true);
        drop(held);
        continuing.join().unwrap().unwrap();
        core.activity.set_plan_running_for_test(&id, false);
    }
}
