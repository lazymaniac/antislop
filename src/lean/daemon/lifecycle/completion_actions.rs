use super::*;
use crate::lean::daemon::{CompletionActionReceipt, SessionActionKind};
use crate::test_resources::ChildGuard;
use std::sync::Barrier;

mod fixture_cli {
    include!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/support/fixture_cli.rs"
    ));
}

const DAEMON_PHASE: &str = "ANTISLOP_TEST_COMPLETION_RECEIPT_DAEMON";

#[test]
fn completion_receipts_survive_a_stop_before_wake_and_concurrent_socket_retries() {
    if let Some(phase) = std::env::var_os(DAEMON_PHASE) {
        let project = Path::new("project");
        let config = Path::new("fixture.toml");
        let state = Path::new("state").canonicalize().unwrap();
        if phase == "hold-wake" {
            let (runtime, listener) = start(project, config, &state).unwrap();
            // Hold the existing wake fence while accepting actual protocol
            // requests. The parent can kill this process after observing the
            // committed receipt without letting the first wake run.
            let _fence = runtime.core.locks.session_lifecycle.lock().unwrap();
            accept_connections(listener, runtime.clone());
        } else {
            serve(project, config, &state).unwrap();
        }
        return;
    }

    let (temp, runtime, listener) = super::tests::runtime();
    let directory = temp.path();
    let state = directory.join("state");
    let conversation = runtime
        .core
        .store
        .create_conversation(runtime.project.to_str().unwrap())
        .unwrap()
        .id;
    drop(listener);
    drop(runtime);
    install_orchestrator_fixture(directory);
    let store = crate::lean::Store::open(&state.join("core.db")).unwrap();
    let completed = || {
        store
            .append_event(
                &conversation,
                None,
                None,
                "session_completed",
                &json!({"cleanup_complete":true}),
            )
            .unwrap()
    };
    let request = |completion| {
        Request::Session(SessionRequest::CompletionAction {
            conversation: conversation.clone(),
            completion,
            action: SessionActionKind::ContinueWork,
            operation_id: crate::id(),
        })
    };
    let first = request(completed());
    let client = Client::at(&state);
    let identity = Request::Control(ControlRequest::Identity);
    let mut before_wake = daemon_child(directory, "hold-wake");
    wait_until("daemon identity before the first enqueue", || {
        client.call(&identity).is_ok()
    });
    assert!(
        client.call(&identity).unwrap()["capabilities"]
            .as_array()
            .unwrap()
            .contains(&json!("completion_action_receipts_v1"))
    );

    let lost_reply = send_without_reading(&state, &first);
    let saved_messages = || {
        store.db().prepare(
            "SELECT message_seq FROM completion_action_receipts WHERE conversation_id=?1 ORDER BY message_seq"
        ).unwrap().query_map([&conversation], |row| Ok(row.get::<_, i64>(0)? as u64))
            .unwrap().collect::<rusqlite::Result<Vec<_>>>().unwrap()
    };
    wait_until("receipt committed before wake", || {
        !saved_messages().is_empty()
    });
    let original = saved_messages()[0];
    assert!(store.sessions(&conversation).unwrap().is_empty());
    assert_eq!(
        store.messages_by(&conversation, "user", 0).unwrap().len(),
        1
    );
    drop(lost_reply);
    before_wake.stop();

    let mut restarted = daemon_child(directory, "serve");
    wait_until("restarted daemon identity", || {
        client.call(&identity).is_ok()
    });
    assert!(store.sessions(&conversation).unwrap().is_empty());
    let replay: CompletionActionReceipt =
        serde_json::from_value(client.call(&first).unwrap()).unwrap();
    assert_eq!(replay.message, original);
    let wait_idle = || {
        wait_until("orchestrator became idle", || {
            client.call(&identity).unwrap()["busy"] == false
        });
    };
    wait_idle();
    let assert_consumed_once = |messages: &[u64]| {
        assert_eq!(saved_messages(), messages);
        assert_eq!(
            store
                .messages_by(&conversation, "user", 0)
                .unwrap()
                .iter()
                .map(|message| message.seq)
                .collect::<Vec<_>>(),
            messages
        );
        let events = store.events_since(&conversation, 0, 1000).unwrap();
        let message_events: Vec<_> = events
            .iter()
            .filter(|event| event.kind == "message" && event.payload["author"] == "user")
            .map(|event| event.payload["seq"].as_u64().unwrap())
            .collect();
        assert_eq!(message_events, messages);
        let turns = store.sessions(&conversation).unwrap();
        assert_eq!(turns.len(), messages.len(), "{turns:?}");
        for (turn, message) in turns.iter().zip(messages) {
            assert_eq!(turn.role, crate::lean::ORCHESTRATOR);
            assert_eq!(turn.upto_message, *message);
            assert_eq!(turn.status, "done", "{turn:?}");
        }
    };
    assert_consumed_once(&[original]);
    let replayed: CompletionActionReceipt =
        serde_json::from_value(client.call(&first).unwrap()).unwrap();
    assert_eq!(replayed, replay);
    wait_idle();
    assert_consumed_once(&[original]);

    let fresh = request(completed());
    let same_key = Barrier::new(3);
    let replies = std::thread::scope(|scope| {
        let responding = (0..2)
            .map(|_| {
                scope.spawn(|| {
                    same_key.wait();
                    serde_json::from_value::<CompletionActionReceipt>(client.call(&fresh).unwrap())
                        .unwrap()
                })
            })
            .collect::<Vec<_>>();
        same_key.wait();
        drop(send_without_reading(&state, &fresh));
        responding
            .into_iter()
            .map(|thread| thread.join().unwrap())
            .collect::<Vec<_>>()
    });
    assert_eq!(replies[0], replies[1]);
    assert!(replies[0].message > original);
    wait_idle();
    assert_consumed_once(&[original, replies[0].message]);
    client
        .call(&Request::Control(ControlRequest::Shutdown))
        .unwrap();
    assert!(restarted.wait().unwrap().success());
}

fn daemon_child(directory: &Path, phase: &str) -> ChildGuard {
    ChildGuard::new(
        std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                concat!(
                    module_path!(),
                    "::completion_receipts_survive_a_stop_before_wake_and_concurrent_socket_retries"
                )
                .strip_prefix("antislop::")
                .unwrap(),
                "--nocapture",
            ])
            .env(DAEMON_PHASE, phase)
            .current_dir(directory)
            .spawn()
            .unwrap(),
    )
}

fn send_without_reading(state: &Path, request: &Request) -> UnixStream {
    let mut stream = UnixStream::connect(socket(state)).unwrap();
    crate::transport::write(
        &mut stream,
        &json!({"protocol":PROTOCOL_VERSION,"request":request}),
    )
    .unwrap();
    stream
}

fn wait_until(description: &str, mut ready: impl FnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(30);
    while !ready() {
        assert!(Instant::now() < deadline, "{description}");
        std::thread::sleep(Duration::from_millis(10));
    }
}

fn install_orchestrator_fixture(directory: &Path) {
    let executor = directory.join("fixture-codex");
    std::fs::write(&executor, r#"#!/bin/sh
echo '{"type":"thread.started","thread_id":"completion-fixture"}'
echo '{"type":"item.completed","item":{"type":"agent_message","text":"Continuation acknowledged by fixture."}}'
echo '{"type":"turn.completed"}'
"#).unwrap();
    fixture_cli::interactive(&executor);
    let config = include_str!("../../../../examples/antislop.toml")
        .replace("provider = \"agy\"", "provider = \"codex\"")
        .replace(
            "binary = \"codex\"",
            &format!("binary = {:?}", executor.to_str().unwrap()),
        );
    std::fs::write(directory.join("fixture.toml"), config).unwrap();
}
