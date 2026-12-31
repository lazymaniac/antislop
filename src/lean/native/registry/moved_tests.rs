use super::*;
use crate::config::{Config, ProviderKind};
use crate::lean::native::fixture::interactive;
use crate::lean::store::runtime_moves::rewrite_stored_paths;
use crate::lean::store::{RunContext, TurnStatus};
use crate::test_resources::{TestDir, tempdir};
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

struct Moved {
    directory: TestDir,
    core: Arc<Core>,
    conversation: String,
    former: PathBuf,
}

impl Moved {
    fn current(&self) -> PathBuf {
        self.directory.path().join("current")
    }

    fn restore(&self) -> Result<Arc<Session>> {
        self.core
            .native
            .restore(&self.core, &self.conversation, ORCHESTRATOR)
    }
}

fn config(binary: &Path) -> Config {
    let toml = crate::config::EXAMPLE_TOML;
    let mut config = Config::from_toml(toml).unwrap();
    let provider = config.providers.get_mut(&ProviderKind::Opencode).unwrap();
    provider.binary = binary.into();
    config.profiles.get_mut("agent").unwrap().provider = ProviderKind::Opencode;
    config
}

/// Records a finished turn in `cwd`, resuming by id or by `session_file`.
fn record_turn(fixture: &Moved, cwd: &Path, session_file: Option<&Path>) -> String {
    let Moved {
        core, conversation, ..
    } = fixture;
    let turn = core
        .store
        .start_turn(conversation, ORCHESTRATOR, "opencode", 0, None)
        .unwrap();
    core.store
        .record_run_context(&RunContext {
            turn_id: turn.id.clone(),
            conversation: conversation.clone(),
            role: ORCHESTRATOR.into(),
            provider: "opencode".into(),
            profile: "agent".into(),
            cwd: cwd.into(),
            add_dirs: vec![],
            provider_thread_id: session_file.is_none().then(|| "ses_moved".into()),
            provider_session_id: session_file.map(|path| path.to_str().unwrap().into()),
        })
        .unwrap();
    core.store
        .finish_turn(&turn.id, TurnStatus::Done, None)
        .unwrap();
    turn.id
}

fn opened(binary: impl FnOnce(&Path) -> PathBuf) -> Moved {
    let directory = tempdir();
    let former = directory.path().join("former");
    fs::create_dir(&former).unwrap();
    let config = config(&binary(directory.path()));
    let core = Core::open(&directory.path().join("state"), config).unwrap();
    let conversation = core.store.create_conversation("fixture").unwrap().id;
    Moved {
        directory,
        core,
        conversation,
        former,
    }
}

/// Renames `former` and rewrites the stored paths below it, as an upgrade does.
fn rename_former(fixture: &Moved) {
    fs::rename(&fixture.former, fixture.current()).unwrap();
    let mut db = fixture.core.store.db();
    let tx = db.transaction().unwrap();
    rewrite_stored_paths(&tx, &fixture.former, &fixture.current()).unwrap();
    tx.commit().unwrap();
}

fn moved(binary: impl FnOnce(&Path) -> PathBuf) -> Moved {
    let fixture = opened(binary);
    record_turn(&fixture, &fixture.former, None);
    rename_former(&fixture);
    fixture
}

fn idle_cli(directory: &Path) -> PathBuf {
    let script = directory.join("opencode");
    fs::write(&script, "#!/usr/bin/env python3\nprint('ready')\n").unwrap();
    fs::set_permissions(&script, fs::Permissions::from_mode(0o755)).unwrap();
    interactive(&script);
    script.canonicalize().unwrap()
}

#[test]
fn a_restored_session_says_that_its_directory_moved() {
    let fixture = moved(idle_cli);

    let session = fixture.restore().unwrap();

    assert_eq!(session.spec.cwd, fixture.current());
    assert_eq!(session.spec.resume.as_deref(), Some("ses_moved"));
    let events = fixture
        .core
        .store
        .events_since(&fixture.conversation, 0, 100);
    let notices: Vec<_> = events
        .unwrap()
        .into_iter()
        .filter(|event| event.kind == "notice")
        .map(|event| event.payload["text"].as_str().unwrap().to_owned())
        .collect();
    let expected = format!(
        "the orchestrator session ran in {}; that directory is now {}",
        fixture.former.display(),
        fixture.current().display()
    );
    assert!(
        notices.iter().any(|text| text.starts_with(&expected)),
        "{notices:?}"
    );
    fixture.core.native.shutdown().unwrap();
}

#[test]
fn a_failed_restore_of_a_moved_session_names_both_directories() {
    let fixture = moved(|directory| directory.join("missing-cli"));

    let error = fixture.restore().map(drop).unwrap_err().to_string();

    for path in [&fixture.former, &fixture.current()] {
        assert!(error.contains(&path.display().to_string()), "{error}");
    }
    assert!(error.contains("may not resume the session"), "{error}");
}

#[test]
fn a_restored_session_whose_directory_stayed_reports_no_move() {
    let fixture = opened(idle_cli);
    let project = fixture.directory.path().join("project");
    fs::create_dir(&project).unwrap();
    let session_file = fixture.former.join("session.jsonl");
    let turn = record_turn(&fixture, &project, Some(&session_file));
    rename_former(&fixture);
    let store = &fixture.core.store;
    assert!(store.turn_moved_from(&turn).unwrap().is_some());

    let session = fixture.restore().unwrap();

    assert_eq!(session.spec.cwd, project);
    let current = fixture.current().join("session.jsonl");
    assert_eq!(session.spec.resume.as_deref(), current.to_str());
    let events = store.events_since(&fixture.conversation, 0, 100).unwrap();
    assert!(
        events.iter().all(|event| event.kind != "notice"),
        "{:?}",
        events
            .iter()
            .map(|event| &event.payload)
            .collect::<Vec<_>>()
    );
    fixture.core.native.shutdown().unwrap();
}

/// The daemon after the user gave the session's profile another provider.
fn with_other_provider(fixture: Moved) -> Moved {
    let mut config = (*fixture.core.config_snapshot()).clone();
    config.profiles.get_mut("agent").unwrap().provider = ProviderKind::Codex;
    let Moved {
        directory,
        core,
        conversation,
        former,
    } = fixture;
    drop(core);
    let core = Core::open(&directory.path().join("state"), config).unwrap();
    Moved {
        directory,
        core,
        conversation,
        former,
    }
}

#[test]
fn an_ended_session_opens_after_its_profile_got_another_provider() {
    let fixture = opened(idle_cli);
    let turn = record_turn(&fixture, &fixture.former, None);
    let fixture = with_other_provider(fixture);

    let session = fixture.restore().unwrap();

    assert_eq!(session.spec.provider, ProviderKind::Opencode);
    assert_eq!(session.spec.resume.as_deref(), Some("ses_moved"));
    assert_eq!((&session.spec.model, &session.spec.effort), (&None, &None));
    // The next turn starts its own session instead of continuing this one.
    let scope = crate::lean::native::role_session_scope(
        &fixture.core,
        &fixture.conversation,
        ORCHESTRATOR,
        "agent",
    );
    let next = session.serves(&fixture.core, ORCHESTRATOR, &session.spec, &scope);
    assert!(!next.unwrap());
    fixture.core.native.shutdown().unwrap();

    // A turn that runs is not replaced by a CLI with other settings.
    let running = "UPDATE turns SET status='running' WHERE id=?1";
    let store = &fixture.core.store;
    store.db().execute(running, [&turn]).unwrap();
    let error = fixture.restore().map(drop).unwrap_err().to_string();
    assert!(error.contains("provider changed"), "{error}");
}
