use super::*;
use crate::lean::agent::shell_group::ShellGroup;
use crate::lean::store::now_ms;
use rusqlite::params;
use std::os::unix::process::ExitStatusExt;

fn stubborn_cli(fixture: &Fixture) -> ShellGroup {
    let cli = ShellGroup::start(fixture.directory.path(), "ready", "");
    fixture
        .core
        .store
        .db()
        .execute(
            "INSERT INTO native_processes(pid,started_ms,provider) VALUES(?1,?2,'sh')",
            params![cli.0.id(), now_ms()],
        )
        .unwrap();
    cli
}

#[test]
fn an_error_while_cancelling_leaves_no_recorded_process_running() {
    let fixture = fixture(Team::NoQualityGates);
    let mut cli = stubborn_cli(&fixture);
    fixture
        .core
        .store
        .db()
        .execute_batch("ALTER TABLE runtime_activations RENAME COLUMN state TO broken")
        .unwrap();
    let error = handle(
        &fixture.core,
        &fixture.directory.path().join("project"),
        &fixture.directory.path().join("antislop.toml"),
        Request::Control(ControlRequest::ForceShutdown),
        None,
    )
    .map(|_| ())
    .unwrap_err();
    assert!(error.to_string().contains("state"), "{error}");
    assert_eq!(cli.0.wait().unwrap().signal(), Some(libc::SIGKILL));
}
