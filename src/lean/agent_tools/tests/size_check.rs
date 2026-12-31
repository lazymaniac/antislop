use super::*;
use std::path::PathBuf;

struct Change {
    directory: tempfile::TempDir,
    core: Arc<Core>,
    conversation: String,
    task: Task,
    worktree: PathBuf,
}

impl Change {
    /// A code task whose checkout holds one new function of 40 lines.
    fn new() -> Self {
        let (directory, core, conversation) = Core::example_session();
        let contract = json!({"id":"code","title":"Code","goal":"Add steps","change_kind":"code","kind":"implementation","acceptance_criteria":[{"id":"C1","text":"Steps run"}]});
        let mut task = core.store.test_task(&conversation, &contract);
        let worktree = core.task_worktree_path(&task).unwrap().unwrap();
        std::fs::create_dir_all(&worktree).unwrap();
        git::ok(&worktree, &["init", "-q"]).unwrap();
        std::fs::write(worktree.join("a.py"), "x = 1\n").unwrap();
        task.base = Some(git::commit_all(&worktree, git::CommitPurpose::TestFixture).unwrap());
        core.store.update_task(&task).unwrap();
        let steps = format!("def steps():\n{}", "    step()\n".repeat(39));
        std::fs::write(worktree.join("steps.py"), steps).unwrap();
        Self {
            directory,
            core,
            conversation,
            task,
            worktree,
        }
    }

    fn complete(&self, exceptions: Value) -> Result<Value> {
        let role = format!("worker:{}", self.task.id);
        let plan = Some(self.task.plan_id.as_str());
        let store = &self.core.store;
        let turn = store.last_turn(&self.conversation, &role)?;
        let turn = match turn.filter(|turn| turn.status == store::TurnStatus::Running) {
            Some(turn) => turn,
            None => store.start_turn(&self.conversation, &role, "fixture", 0, plan)?,
        };
        let args = json!({"summary":"Steps","report":"Added steps.","commit_message":"feat: add steps","size_exceptions":exceptions});
        self.core
            .agent_tool(&self.conversation, &role, &turn.id, "complete", &args)
    }

    fn refusal(&self, exceptions: Value) -> String {
        self.complete(exceptions).unwrap_err().to_string()
    }
}

const PLACE: &str = "steps.py:steps:function_lines";

#[test]
fn an_oversized_change_is_refused_until_it_is_fixed() {
    let change = Change::new();
    let refusal = change.refusal(Value::Null);
    assert!(refusal.contains("1 place(s)"), "{refusal}");
    assert!(refusal.contains(PLACE), "{refusal}");
    let wrong = change.refusal(json!([{"place":"steps","reason":"one list"}]));
    assert!(
        wrong.contains("match no place in the list: steps."),
        "{wrong}"
    );
    let blank = change.refusal(json!([{"place":PLACE,"reason":" "}]));
    assert!(blank.contains("needs a reason"), "{blank}");

    std::fs::write(
        change.worktree.join("steps.py"),
        "def steps():\n    step()\n",
    )
    .unwrap();
    let done = change.complete(Value::Null).unwrap();
    assert_eq!(done["result"]["report"], "Added steps.");
}

#[test]
fn an_explained_place_reaches_the_reviewer_with_its_reason() {
    let mut change = Change::new();
    let kept = json!([{"place":PLACE,"reason":"One flat list."}, {"place":"gone","reason":"old"}]);
    let done = change.complete(kept).unwrap();
    let report = done["result"]["report"].as_str().unwrap();
    assert!(report.ends_with(&format!("Size exceptions:\n- `{PLACE}`: One flat list.")));

    let result = git::commit_all(&change.worktree, git::CommitPurpose::TestFixture).unwrap();
    change.task.result = Some(result);
    let spec: TaskContract = serde_json::from_value(change.task.spec.clone()).unwrap();
    let measured = |task: &Task| {
        change
            .core
            .with_change_size(&change.worktree, task, &spec, "diff".into())
    };
    let note = measured(&change.task);
    assert!(note.starts_with("diff\n") && note.contains(PLACE), "{note}");
    let mut broken = change.task.clone();
    broken.base = Some("0000".into());
    assert!(measured(&broken).contains(prompts::SIZE_FAILED));
}

#[test]
fn switched_off_or_merging_work_is_not_measured() {
    let mut change = Change::new();
    change.task.feedback = Some(json!({"round":1,"integration_repairs":1}));
    change.core.store.update_task(&change.task).unwrap();
    change.complete(Value::Null).unwrap();

    let change = Change::new();
    let mut config = change.core.config_snapshot().as_ref().clone();
    let off = crate::lean::code_size::Rule::ALL.map(|rule| (rule.check_id(), false));
    let every_change = crate::config::EVERY_CHANGE.to_owned();
    config.checks.insert(every_change, off.into());
    change.core.replace_config(config);
    change.complete(Value::Null).unwrap();
    assert!(change.directory.path().exists());
}
