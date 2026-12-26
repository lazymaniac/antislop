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
    let toml = include_str!("../../../../examples/antislop.toml");
    let mut config = Config::from_toml(toml).unwrap();
    let provider = config.providers.get_mut(&ProviderKind::Opencode).unwrap();
    provider.binary = binary.into();
    config.profiles.get_mut("agent").unwrap().provider = ProviderKind::Opencode;
    config
}

fn record_turn(core: &Core, conversation: &str, cwd: &Path) {
    let turn = core
        .store
        .start_turn(conversation, ORCHESTRATOR, "opencode", 0, None)
        .unwrap();
    core.store
        .record_run_context(&RunContext {
            turn_id: turn.id.clone(),
            conversation: conversation.into(),
            role: ORCHESTRATOR.into(),
            provider: "opencode".into(),
            profile: "agent".into(),
            cwd: cwd.into(),
            add_dirs: vec![],
            provider_thread_id: Some("ses_moved".into()),
            provider_session_id: None,
        })
        .unwrap();
    core.store
        .finish_turn(&turn.id, TurnStatus::Done, None)
        .unwrap();
}

fn moved(binary: impl FnOnce(&Path) -> PathBuf) -> Moved {
    let directory = tempdir();
    let former = directory.path().join("former");
    fs::create_dir(&former).unwrap();
    let config = config(&binary(directory.path()));
    let core = Core::open(&directory.path().join("state"), config).unwrap();
    let conversation = core.store.create_conversation("fixture").unwrap().id;
    record_turn(&core, &conversation, &former);
    let fixture = Moved {
        directory,
        core,
        conversation,
        former,
    };
    fs::rename(&fixture.former, fixture.current()).unwrap();
    let mut db = fixture.core.store.db();
    let tx = db.transaction().unwrap();
    rewrite_stored_paths(&tx, &fixture.former, &fixture.current()).unwrap();
    tx.commit().unwrap();
    drop(db);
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
