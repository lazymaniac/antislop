use super::super::handle;
use super::*;
use crate::lean::daemon::ControlRequest;
use serde_json::json;

struct Fixture {
    directory: tempfile::TempDir,
    core: Arc<Core>,
}

impl Fixture {
    fn new() -> Self {
        let (directory, core, _) = Core::example_session();
        Self { directory, core }
    }

    fn shared(&self) -> PathBuf {
        self.directory.path().join("settings.toml")
    }

    fn call(&self, request: ControlRequest) -> Result<Value> {
        let request = Request::Control(request);
        let project = self.directory.path();
        handle(&self.core, project, &self.shared(), request, None)
    }

    fn change(&self, scope: Scope, change: Change) -> Result<Value> {
        let changes = vec![change];
        self.call(ControlRequest::ChangeSettings { scope, changes })
    }
}

fn commits(on: bool) -> Change {
    Change::set(&["policy", "local_commits"], on)
}

#[test]
fn a_change_holds_at_once_and_is_kept() {
    let fixture = Fixture::new();
    let before = fixture.core.config_snapshot();
    assert!(before.policy.local_commits);
    let reply = fixture.change(Scope::Shared, commits(false)).unwrap();
    let expected = json!({"shared": {"policy": {"local_commits": false}}, "project": {}});
    assert_eq!(reply, expected);
    assert_eq!(fixture.call(ControlRequest::GetSettings).unwrap(), expected);
    assert!(!fixture.core.config_snapshot().policy.local_commits);
    assert!(
        before.policy.local_commits,
        "work in progress keeps its own"
    );

    fixture.change(Scope::Project, commits(true)).unwrap();
    assert!(fixture.core.config_snapshot().policy.local_commits);
}

#[test]
fn a_change_that_nothing_could_run_with_is_refused() {
    let fixture = Fixture::new();
    let before = fixture.core.config_snapshot();
    let ghost = Change::set(&["orchestrator", "profile"], "ghost");
    let error = fixture.change(Scope::Shared, ghost).unwrap_err();
    assert!(error.to_string().contains("ghost"), "{error}");
    assert_eq!(*fixture.core.config_snapshot(), *before);
    assert!(!fixture.shared().exists());
}
