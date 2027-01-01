use super::*;
use crate::config::{Config, ProjectCommand};
use std::fs;

/// A plan whose one code task is approved and whose work is in the session.
struct Finished {
    root: tempfile::TempDir,
    core: Arc<Core>,
    conversation: String,
    task: Task,
}

/// Its only command adds the code it sees to `runs`, and fails unless that is
/// good.
fn config(runs: &Path) -> Config {
    let runs = runs.display();
    let command = ProjectCommand {
        run: format!("cat state.txt >> '{runs}'; cat state.txt; grep -q good state.txt"),
        enabled: true,
        when: CommandTime::PlanEnd,
    };
    let mut config = Config::example();
    config.commands.insert("501".into(), command);
    config
}

/// The plan wrote `text`.
fn finished(text: &str, agents: &tasks::AgentSet) -> Finished {
    let root = tempfile::tempdir().unwrap();
    let project = root.path().join("project");
    fs::create_dir(&project).unwrap();
    git::ok(&project, &["init", "-q", "-b", "main"]).unwrap();
    fs::write(project.join("state.txt"), "good\n").unwrap();
    let base = git::commit_all(&project, git::CommitPurpose::TestFixture).unwrap();
    let config = config(&root.path().join("runs"));
    let core = Core::open(&root.path().join("state"), config).unwrap();
    let conversation = core.store.test_conversation(&project).id;
    core.store.choose_agents(&conversation, agents).unwrap();
    let joined = core.session_worktree(&conversation, &project).unwrap();
    fs::write(joined.join("state.txt"), text).unwrap();
    let result = git::commit_all(&joined, git::CommitPurpose::TestFixture).unwrap();
    let mut task = core.store.test_task(
        &conversation,
        &json!({"id":"t1", "title":"Change the state", "goal":"Change the state", "kind":"implementation",
            "change_kind":"code", "acceptance_criteria":[{"id":"C1","text":"The state is changed"}]}),
    );
    (task.base, task.result) = (Some(base), Some(result));
    task.status = status::APPROVED.into();
    core.store.update_task(&task).unwrap();
    Finished {
        root,
        core,
        conversation,
        task,
    }
}

impl Finished {
    fn report(&self) -> (String, Option<u64>) {
        let (plan, cancel) = (&self.task.plan_id, AtomicBool::new(false));
        let report = self
            .core
            .finished_plan_report(&self.conversation, plan, &cancel);
        report.unwrap()
    }

    /// The code that each run of the command saw.
    fn runs(&self) -> Vec<String> {
        let runs = fs::read_to_string(self.root.path().join("runs")).unwrap_or_default();
        runs.lines().map(str::to_owned).collect()
    }

    fn audit(&self) -> Option<serde_json::Value> {
        let event = self.core.store.latest_audit_event(&self.conversation);
        event.unwrap().map(|event| event.payload)
    }
}

#[test]
fn a_command_of_the_end_runs_once_on_the_joined_work_and_is_reported() {
    let plan = finished("good again\n", &tasks::AgentSet::NONE);
    let (report, audit) = plan.report();
    assert_eq!(plan.runs(), ["good again"]);
    assert!(
        report.contains("## Commands of the project on the joined result"),
        "{report}"
    );
    assert!(report.contains("exit 0"), "{report}");
    assert!(audit.is_none(), "nobody asked for an auditor");
    assert_eq!(plan.audit(), None);
    plan.report();
    assert_eq!(plan.runs().len(), 1, "the same code is not checked again");
}

#[test]
fn a_failure_at_the_end_rejects_the_plan_with_or_without_an_auditor() {
    for agents in [
        tasks::AgentSet::NONE,
        tasks::AgentSet::NONE.with(tasks::OptionalAgent::FinalAudit),
    ] {
        let plan = finished("broken 👩‍💻\n", &agents);
        let (report, audit) = plan.report();
        assert_eq!(plan.runs(), ["broken 👩‍💻", "good"], "then the code before");
        assert!(report.contains("not approved"), "{report}");
        let verdict = plan.audit().unwrap();
        assert!(audit.is_some());
        assert_eq!(verdict["approved"], false);
        assert_eq!(verdict["error"], serde_json::Value::Null);
        let issue = verdict["findings"][0]["issue"].as_str().unwrap();
        assert!(
            issue.contains("grep -q good") && issue.contains("exit 1"),
            "{issue}"
        );
        let written = verdict["report"].as_str().unwrap();
        assert!(written.contains("broken 👩‍💻"), "{written}");
        let turns = plan.core.store.last_turn(&plan.conversation, AUDITOR);
        assert!(turns.unwrap().is_none(), "no auditor reads broken work");
    }
}

#[test]
fn a_failure_from_before_the_plan_does_not_reject_it() {
    let mut plan = finished("still broken\n", &tasks::AgentSet::NONE);
    let project = plan.root.path().join("project");
    fs::write(project.join("state.txt"), "broken before\n").unwrap();
    plan.task.base = Some(git::commit_all(&project, git::CommitPurpose::TestFixture).unwrap());
    plan.core.store.update_task(&plan.task).unwrap();
    let (report, audit) = plan.report();
    assert!(audit.is_none(), "{report}");
    assert!(
        report.contains("it also fails on the code before"),
        "{report}"
    );
}

#[test]
fn a_plan_with_open_tasks_or_without_code_runs_no_command_at_its_end() {
    let mut plan = finished("good again\n", &tasks::AgentSet::NONE);
    plan.task.status = status::FAILED.into();
    plan.core.store.update_task(&plan.task).unwrap();
    plan.report();
    plan.task.status = status::APPROVED.into();
    plan.task.result = None;
    plan.core.store.update_task(&plan.task).unwrap();
    plan.report();
    assert!(plan.runs().is_empty());
}

#[test]
fn the_user_reads_which_command_runs_and_a_restart_goes_on_with_it() {
    let plan = finished("good again\n", &tasks::AgentSet::NONE);
    assert!(plan.core.has_work_at_plan_end(&plan.conversation).unwrap());
    plan.report();
    let events = plan.core.store.events_since(&plan.conversation, 0, 500);
    let notices: Vec<_> = events
        .unwrap()
        .into_iter()
        .filter(|event| event.kind == "notice")
        .filter_map(|event| event.payload["text"].as_str().map(str::to_owned))
        .collect();
    assert!(
        notices
            .iter()
            .any(|text| text.contains("the command 1/1 of the project runs")),
        "{notices:?}"
    );
}
