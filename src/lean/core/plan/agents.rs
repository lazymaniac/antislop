//! A change of the agents of a goal, and what it does to the plan at hand.

use super::preserved::unchanged_approved_ids;
use super::proposal::checked_plan;
use crate::lean::store::{DirectRevision, PlanRevision};
use crate::lean::tasks::AgentSet;
use crate::lean::*;
use std::collections::BTreeSet;

struct AgentChange {
    revision: PlanRevision,
    baseline: Vec<Task>,
    specs: Vec<TaskContract>,
    accepted: bool,
}

impl Core {
    /// The agents of the goal, without those that the settings no longer have.
    pub(in crate::lean) fn agents(&self, conversation: &str) -> Result<AgentSet> {
        let chosen = self.store.agents(conversation)?;
        Ok(chosen.known(&self.config_snapshot().agents))
    }

    /// Chooses the agents of the goal. Its plan, if there is one, gets or
    /// loses the tasks of these agents without another turn of the planner;
    /// work that has started keeps its contract.
    pub(in crate::lean) fn choose_agents(
        self: &Arc<Self>,
        conversation: &str,
        agents: &AgentSet,
    ) -> Result<()> {
        let changing = self.locks.turn(conversation, "agents-change");
        let _changing = changing.lock().expect("conversation agents change");
        let change = {
            let _graph = self.locks.graph();
            let change = self.plan_with_agents(conversation, agents)?;
            if change.is_none() {
                self.store.choose_agents(conversation, agents)?;
            }
            change
        };
        let Some(change) = change else {
            return Ok(());
        };
        self.apply_direct_revision(
            conversation,
            &change.revision,
            &change.baseline,
            &change.specs,
            DirectRevision::Agents(agents),
            change.accepted,
        )?;
        if change.accepted {
            self.maybe_continue_plan(conversation, &change.revision.plan)?;
        }
        Ok(())
    }

    /// `None` when `agents` change nothing in the plan, or when no plan is
    /// open to changes.
    fn plan_with_agents(
        &self,
        conversation: &str,
        agents: &AgentSet,
    ) -> Result<Option<AgentChange>> {
        let baseline = self.store.latest_plan(conversation)?;
        let Some(plan) = baseline.first().map(|task| task.plan_id.clone()) else {
            return Ok(None);
        };
        let accepted = self.store.accepted_plan(conversation)?.as_ref() == Some(&plan);
        let open = if accepted {
            // From the next interview on it is the plan of an earlier goal.
            self.store.workflow(conversation)?.phase == "implementation"
        } else {
            baseline.iter().all(|task| task.status == status::PROPOSED)
        };
        if !open {
            return Ok(None);
        }
        let current: Vec<TaskContract> = self
            .store
            .plan_specs(&plan)?
            .into_iter()
            .map(serde_json::from_value)
            .collect::<std::result::Result<_, _>>()?;
        let history = self.store.approved_task_history(conversation)?;
        let mut kept = unchanged_approved_ids(&history, &current, &[]);
        kept.extend(started(&baseline));
        let own = &self.config_snapshot().agents;
        let specs = checked_plan(&current, agents, own, &kept).map_err(Error::Invalid)?;
        if specs == current {
            return Ok(None);
        }
        let base = self.store.plan_revision(&plan)?;
        let reason = format!("Agents of this goal: {}", agents.titles());
        Ok(Some(AgentChange {
            revision: PlanRevision::new(plan, base, reason),
            baseline,
            specs,
            accepted,
        }))
    }
}

/// The tasks that were handed out already.
fn started(tasks: &[Task]) -> BTreeSet<String> {
    let waits = |task: &&Task| [status::PROPOSED, status::QUEUED].contains(&task.status.as_str());
    let started = tasks.iter().filter(|task| !waits(task));
    let ids = started.filter_map(|task| task.spec["id"].as_str());
    ids.map(str::to_owned).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lean::tasks::OptionalAgent::{CodeQuality, FinalAudit, Options, StaticChecks};

    struct Fixture {
        _directory: tempfile::TempDir,
        core: Arc<Core>,
        conversation: String,
        plan: String,
    }

    /// A session whose plan has one writer and what `agents` add to it.
    fn fixture(agents: AgentSet) -> Fixture {
        let directory = tempfile::tempdir().unwrap();
        let core = Core::open_example(&directory.path().join("state"));
        let project = directory.path().to_str().unwrap();
        let conversation = core.store.create_conversation(project).unwrap().id;
        core.store.choose_agents(&conversation, &agents).unwrap();
        let writer = serde_json::from_value(json!({
            "id": "writer", "title": "Writer", "goal": "Fix the behavior",
            "kind": "implementation", "change_kind": "code",
            "acceptance_criteria": [{"id": "C1", "text": "The behavior works"}],
        }));
        let specs = core.candidate_plan(&conversation, &[writer.unwrap()], &[]);
        let specs: Vec<_> = specs.unwrap().iter().map(|spec| json!(spec)).collect();
        let tasks = core.store.add_plan(&conversation, &specs).unwrap();
        Fixture {
            plan: tasks[0].plan_id.clone(),
            _directory: directory,
            core,
            conversation,
        }
    }

    impl Fixture {
        fn choose(&self, agents: AgentSet) -> Result<()> {
            self.core.choose_agents(&self.conversation, &agents)
        }

        fn tasks(&self) -> Vec<Task> {
            self.core.store.plan(&self.plan).unwrap()
        }

        fn ids(&self) -> Vec<String> {
            let tasks = self.tasks();
            let ids = tasks.iter().map(|task| task.spec["id"].as_str().unwrap());
            ids.map(str::to_owned).collect()
        }

        fn agents(&self) -> AgentSet {
            self.core.store.agents(&self.conversation).unwrap()
        }

        fn revision(&self) -> i64 {
            self.core.store.plan_revision(&self.plan).unwrap()
        }
    }

    #[test]
    fn a_draft_follows_the_chosen_agents_without_the_planner() {
        let fixture = fixture(AgentSet::NONE);
        assert_eq!(fixture.ids(), ["writer"]);
        let writer = fixture.tasks().remove(0).id;

        let agents = AgentSet::NONE.with(Options).with(StaticChecks);
        fixture.choose(agents.clone()).unwrap();
        assert_eq!(fixture.ids(), ["writer-options", "writer", "code-quality"]);
        assert_eq!(fixture.agents(), agents);
        let tasks = fixture.tasks();
        assert_eq!(tasks[1].id, writer);
        assert!(tasks.iter().all(|task| task.status == status::PROPOSED));

        // The final audit is no task, so choosing it leaves the plan alone.
        let head = fixture.revision();
        fixture.choose(agents.clone().with(FinalAudit)).unwrap();
        assert_eq!((fixture.tasks(), fixture.revision()), (tasks, head));
        assert_eq!(fixture.agents(), agents.with(FinalAudit));

        fixture.choose(AgentSet::NONE).unwrap();
        assert_eq!(fixture.ids(), ["writer"]);
        assert!(fixture.core.is_idle(&fixture.conversation));
    }

    #[test]
    fn a_choice_that_cannot_be_stored_leaves_the_plan_alone() {
        let fixture = fixture(AgentSet::NONE);
        let before = (fixture.tasks(), fixture.revision());
        let refuse = "CREATE TRIGGER refuse BEFORE UPDATE ON session_agents
            BEGIN SELECT RAISE(ABORT,'choice not written'); END;";
        fixture.core.store.db().execute_batch(refuse).unwrap();
        let error = fixture.choose(AgentSet::default()).unwrap_err();
        assert!(error.to_string().contains("choice not written"), "{error}");
        assert_eq!((fixture.tasks(), fixture.revision()), before);
        assert_eq!(fixture.agents(), AgentSet::NONE);
    }

    #[test]
    fn an_accepted_plan_gets_new_gates_and_keeps_the_work_that_started() {
        let fixture = fixture(AgentSet::NONE.with(Options));
        let core = &fixture.core;
        let phase = "UPDATE session_workflow SET phase='implementation' WHERE conversation_id=?1";
        let conversation = &fixture.conversation;
        core.store.db().execute(phase, [conversation]).unwrap();
        core.store.queue_plan(conversation, &fixture.plan).unwrap();
        for mut task in fixture.tasks() {
            task.status = status::APPROVED.into();
            task.report = Some("Completed".into());
            core.store.update_task(&task).unwrap();
        }
        let done = fixture.tasks();
        // Keep scheduling separate from the change of the plan.
        let running = Arc::new(AtomicBool::new(false));
        let mut plans = core.activity.plans.lock().unwrap();
        plans.insert(conversation.clone(), running);
        drop(plans);

        fixture.choose(AgentSet::NONE.with(CodeQuality)).unwrap();
        let tasks = fixture.tasks();
        assert_eq!(tasks[..2], done[..]);
        assert_eq!(tasks.len(), 3);
        assert_eq!(tasks[2].spec["id"], "code-quality");
        assert_eq!(tasks[2].status, status::QUEUED);
    }
}
