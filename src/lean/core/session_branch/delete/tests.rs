use super::*;
use crate::lean::core::worktree::paths::{branch, worktree_path};

mod history;
mod renamed;

const TREE: &str = "HEAD^{tree}";

fn config() -> Config {
    Config::from_toml(include_str!("../../../../../examples/antislop.toml")).unwrap()
}

struct Fixture {
    core: Arc<Core>,
    project: PathBuf,
    conversation: String,
    task: Task,
    _directory: tempfile::TempDir,
}

impl Fixture {
    /// A session with its own branch and one task with a clean checkout.
    fn new() -> Self {
        let directory = tempfile::tempdir().unwrap();
        let project = directory.path().join("project");
        std::fs::create_dir_all(&project).unwrap();
        git::ok(&project, &["init", "-q", "-b", "main"]).unwrap();
        std::fs::write(project.join("source.txt"), "base\n").unwrap();
        git::commit_all(&project, git::CommitPurpose::TestFixture).unwrap();
        let core = Core::open(&directory.path().join("state"), config()).unwrap();
        let conversation = core.start(&project).unwrap().id;
        core.store
            .interview_summary(&conversation, "Session that is deleted", 0)
            .unwrap();
        core.session_worktree(&conversation, &project).unwrap();
        let spec = json!({"id":"t1","title":"Task","checkout_name":"task-checkout",
            "goal":"Write the result","kind":"implementation","change_kind":"code",
            "acceptance_criteria":[{"id":"C1","text":"The result is written"}]});
        let task = core.store.add_plan(&conversation, &[spec]).unwrap();
        let task = task.into_iter().next().unwrap();
        let fixture = Self {
            core,
            project,
            conversation,
            task,
            _directory: directory,
        };
        fixture.add_checkout();
        fixture
    }

    fn add_checkout(&self) {
        let (path, name) = (self.checkout(), branch(&self.task).unwrap());
        let path = path.to_string_lossy();
        git::ok(
            &self.project,
            &["worktree", "add", "-q", "-b", &name, &path],
        )
        .unwrap();
    }

    fn checkout(&self) -> PathBuf {
        worktree_path(&self.core.state, &self.task).unwrap()
    }

    fn work_files(&self) -> PathBuf {
        self.core.state.join("task-state").join(&self.task.checkout)
    }

    fn session(&self) -> PathBuf {
        self.core.session_worktree_path(&self.conversation).unwrap()
    }

    fn record_pi_session(&self, conversation: &str, session: &Path) {
        let store = &self.core.store;
        let turn = store
            .start_turn(conversation, "worker", "pi", 0, None)
            .unwrap();
        store
            .set_session(&turn.id, session.to_str().unwrap())
            .unwrap();
        store
            .finish_turn(&turn.id, crate::lean::store::TurnStatus::Done, None)
            .unwrap();
    }

    fn commit(&self, path: &Path) {
        std::fs::write(path.join("source.txt"), "work\n").unwrap();
        git::commit_all(path, git::CommitPurpose::TestFixture).unwrap();
    }

    fn delete(&self, discard: bool) -> Result<Option<String>> {
        self.core.delete_session(&self.conversation, discard)
    }

    fn refused(&self) -> String {
        let error = self.delete(false).unwrap_err().to_string();
        assert!(error.contains(daemon::UNSAVED_WORK), "{error}");
        assert!(self.core.store.conversation(&self.conversation).is_ok());
        assert!(self.checkout().exists(), "a refusal removes nothing");
        error
    }

    fn references(&self) -> String {
        let format = "--format=%(refname)";
        git::ok(
            &self.project,
            &["for-each-ref", format, "refs/heads", "refs/antislop"],
        )
        .unwrap()
    }

    fn assert_gone(&self) {
        assert!(self.core.store.conversation(&self.conversation).is_err());
        for path in [
            self.checkout(),
            self.work_files(),
            self.session(),
            self.core.session_branch_path(&self.conversation).unwrap(),
            self.core.plan_base_path(&self.task.plan_id).unwrap(),
        ] {
            assert!(!path.exists(), "{} is left", path.display());
        }
        let listed = git::ok(&self.project, &["worktree", "list"]).unwrap();
        assert_eq!(listed.lines().count(), 1, "{listed}");
    }
}

#[test]
fn deleting_a_session_removes_everything_it_owned() {
    let fixture = Fixture::new();
    std::fs::create_dir_all(fixture.work_files().join("g0")).unwrap();
    let base = fixture.core.plan_base_path(&fixture.task.plan_id).unwrap();
    std::fs::create_dir_all(base.parent().unwrap()).unwrap();
    std::fs::write(&base, "{}").unwrap();
    let session = crate::hash(fixture.conversation.as_bytes());
    for name in [
        format!("refs/antislop/session-history/{session}/old"),
        "refs/antislop/session-history/another-session/old".to_owned(),
    ] {
        git::ok(&fixture.project, &["update-ref", &name, "HEAD"]).unwrap();
    }

    assert_eq!(fixture.delete(false).unwrap(), None);

    fixture.assert_gone();
    assert_eq!(
        fixture.references(),
        "refs/antislop/session-history/another-session/old\nrefs/heads/main"
    );
}

#[test]
fn uncommitted_files_refuse_the_deletion_until_they_are_given_up() {
    let fixture = Fixture::new();
    std::fs::write(fixture.checkout().join("draft.txt"), "draft\n").unwrap();

    let error = fixture.refused();
    assert!(error.contains("1 uncommitted files in"), "{error}");

    fixture.delete(true).unwrap();
    fixture.assert_gone();
}

#[test]
fn commits_of_an_unfinished_task_refuse_the_deletion() {
    let fixture = Fixture::new();
    fixture.commit(&fixture.checkout());

    let error = fixture.refused();
    assert!(error.contains("unfinished work on branch antislop/task-checkout"));

    fixture.delete(true).unwrap();
    fixture.assert_gone();
    assert_eq!(fixture.references(), "refs/heads/main");
}

#[test]
fn work_kept_on_its_own_branch_counts_as_unsaved_and_landed_work_does_not() {
    let mut fixture = Fixture::new();
    fixture.commit(&fixture.checkout());
    fixture.task.status = status::APPROVED.into();
    fixture.task.feedback = Some(json!({"integration":{"outcome":"left_on_branch"}}));
    fixture.core.store.update_task(&fixture.task).unwrap();
    fixture.refused();

    fixture.task.feedback = Some(json!({"integration":{"outcome":"committed"}}));
    fixture.core.store.update_task(&fixture.task).unwrap();
    fixture.delete(false).unwrap();
    fixture.assert_gone();
}

#[test]
fn a_result_that_main_does_not_contain_keeps_its_branch() {
    let fixture = Fixture::new();
    fixture.commit(&fixture.session());
    let tree = git::ok(&fixture.session(), &["rev-parse", TREE]).unwrap();

    let kept = fixture.delete(false).unwrap().expect("kept branch");

    fixture.assert_gone();
    let kept_tree = format!("{kept}^{{tree}}");
    assert_eq!(
        git::ok(&fixture.project, &["rev-parse", &kept_tree]).unwrap(),
        tree
    );
}

#[test]
fn an_interrupted_deletion_is_finished_by_the_next_one() {
    let fixture = Fixture::new();
    std::fs::remove_file(fixture.checkout().join(".git")).unwrap();
    std::fs::remove_dir_all(fixture.session()).unwrap();

    fixture.delete(false).unwrap();

    fixture.assert_gone();
    assert_eq!(fixture.references(), "refs/heads/main");
}

#[test]
fn a_session_whose_project_is_gone_can_be_deleted() {
    let fixture = Fixture::new();
    std::fs::remove_dir_all(&fixture.project).unwrap();

    fixture.delete(false).unwrap();

    assert!(!fixture.checkout().exists());
    assert!(!fixture.session().exists());
}

#[test]
fn a_symlink_in_place_of_a_checkout_is_never_followed() {
    let fixture = Fixture::new();
    std::fs::rename(fixture.checkout(), fixture.project.join("moved")).unwrap();
    std::os::unix::fs::symlink(&fixture.project, fixture.checkout()).unwrap();

    let error = fixture.delete(true).unwrap_err().to_string();

    assert!(error.contains("symlink"), "{error}");
    assert!(fixture.project.join("source.txt").exists());
    assert!(
        fixture
            .core
            .store
            .conversation(&fixture.conversation)
            .is_ok()
    );
}

fn pi_session(runtime: &Path, name: &str) -> PathBuf {
    runtime.join("sessions").join(format!("{name}.jsonl"))
}

fn write_launch(launch: &Path, status: &str) {
    std::fs::create_dir_all(launch).unwrap();
    std::fs::write(launch.join("status.json"), status).unwrap();
}

#[test]
fn pi_sessions_of_the_deleted_conversation_go_with_it() {
    let fixture = Fixture::new();
    let runtime = fixture.core.state.join("pi");
    let former = fixture.core.state.with_file_name("former-state").join("pi");
    std::fs::create_dir_all(runtime.join("sessions")).unwrap();
    for name in ["own", "foreign"] {
        std::fs::write(pi_session(&runtime, name), "{}\n").unwrap();
        for (launch, root) in [(name, &runtime), (&format!("{name}-former"), &former)] {
            let status = json!({"session_file": pi_session(root, name)});
            write_launch(&runtime.join(launch), &status.to_string());
        }
    }
    write_launch(&runtime.join("unreadable"), "{");
    let other = fixture.core.start(&fixture.project).unwrap().id;
    fixture.record_pi_session(&other, &pi_session(&runtime, "foreign"));
    fixture.record_pi_session(&fixture.conversation, &pi_session(&runtime, "own"));

    fixture.delete(false).unwrap();

    assert!(!pi_session(&runtime, "own").exists() && !runtime.join("own").exists());
    assert!(pi_session(&runtime, "foreign").exists() && runtime.join("foreign").exists());
    assert!(!runtime.join("own-former").exists());
    assert!(runtime.join("foreign-former").exists() && runtime.join("unreadable").exists());
}

#[test]
fn leftovers_of_deleted_sessions_are_reported_and_kept() {
    let fixture = Fixture::new();
    fixture.core.report_leftovers().unwrap();
    assert!(fixture.core.worktrees.leftovers.get().is_none());

    let lost = fixture.core.state.join("task-state").join("deleted-task");
    std::fs::create_dir_all(&lost).unwrap();
    fixture.core.report_leftovers().unwrap();

    let report = fixture.core.worktrees.leftovers.get().unwrap();
    assert!(
        report.starts_with("1 directories of deleted sessions"),
        "{report}"
    );
    assert!(lost.exists());
}
