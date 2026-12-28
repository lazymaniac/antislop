mod common;
#[path = "lean_core/park_restart.rs"]
mod park_restart;
use antislop::{
    config::Config,
    lean::{Core, Startup, store::TurnStatus},
};
use rusqlite::{Connection, OpenFlags, params};
use serde_json::{Map, Value, json};
use std::path::{Path, PathBuf};
use std::process::{Child, Command};
use std::sync::Arc;
use std::time::{Duration, Instant};

fn init_project(project: &std::path::Path) {
    std::fs::create_dir_all(project).unwrap();
    assert!(
        std::process::Command::new("git")
            .args(["init", "-q", "-b", "main"])
            .current_dir(project)
            .status()
            .unwrap()
            .success()
    );
    std::fs::write(project.join(".session-test"), "fixture\n").unwrap();
    assert!(
        std::process::Command::new("git")
            .args([
                "-c",
                "user.name=test",
                "-c",
                "user.email=test@localhost",
                "add",
                "."
            ])
            .current_dir(project)
            .status()
            .unwrap()
            .success()
    );
    assert!(
        std::process::Command::new("git")
            .args([
                "-c",
                "user.name=test",
                "-c",
                "user.email=test@localhost",
                "commit",
                "-qm",
                "fixture"
            ])
            .current_dir(project)
            .status()
            .unwrap()
            .success()
    );
}

/// A codex-shaped CLI: records its arguments, answers with the prompt's last
/// line, sleeps on "slow" (longer on "sleepy") and fails on "fail".
fn fake_codex(dir: &std::path::Path) -> std::path::PathBuf {
    let script = dir.join("codex");
    let log = dir.canonicalize().unwrap().join("calls.log");
    std::fs::write(
        &script,
        format!(
            r#"#!/bin/sh
for last; do :; done
printf '%s\n---\n' "$*" >> '{log}'
answer=$(printf '%s' "$last" | tail -n 1)
case "$answer" in *slow*|*sleepy*)
  if [ -f '{dir}/hold-agent' ]; then
    touch '{dir}/agent-entered'
    while [ ! -f '{dir}/release-agent' ]; do sleep 0.01; done
  else
    case "$answer" in *slow*) sleep 1 ;; esac
    case "$answer" in *sleepy*) sleep 4 ;; esac
  fi ;;
esac
case "$answer" in *fail*) echo 'login required' >&2; exit 1 ;; esac
echo '{{"type":"thread.started","thread_id":"T1"}}'
echo '{{"type":"item.started","item":{{"type":"command_execution","command":"ls"}}}}'
printf '{{"type":"item.completed","item":{{"type":"agent_message","text":"answer: %s"}}}}\n' "$answer"
echo '{{"type":"turn.completed","usage":{{"input_tokens":1,"output_tokens":1}}}}'
"#,
            log = log.display(),
            dir = dir.canonicalize().unwrap().display()
        ),
    )
    .unwrap();
    std::fs::set_permissions(&script, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
    common::interactive(&script);
    script.canonicalize().unwrap()
}

fn config(codex: &std::path::Path) -> Config {
    Config::from_toml(&common::fixture_config_toml(codex, None)).unwrap()
}

fn wait_idle(core: &Core, conversation: &str) {
    common::wait_until("orchestrator never went idle", || {
        core.is_idle(conversation)
    });
}

/// Each new native session gets its own id; resuming preserves that id.
fn comment_codex(dir: &std::path::Path) -> std::path::PathBuf {
    let script = dir.join("comment-codex");
    let dir = dir.canonicalize().unwrap();
    std::fs::write(
        &script,
        format!(
            r#"#!/bin/sh
python3 - "$@" <<'PYARGS' >> '{dir}/comment-argv.jsonl'
import json, sys
print(json.dumps(sys.argv[1:-1]))
PYARGS
session="session-$$"
for arg; do
  case "$arg" in session-*) session="$arg" ;; esac
  last="$arg"
done
printf '%s\n---\n' "$*" >> '{dir}/comment-calls.log'
printf '{{"type":"thread.started","thread_id":"%s"}}\n' "$session"
case "$last" in
  *retry-once*)
    if [ ! -f '{dir}/failed-once' ]; then
      touch '{dir}/failed-once'
      echo 'thread-store conflict: thread already has an active writer' >&2
      exit 1
    fi ;;
esac
case "$last" in *slow-comment*) sleep 1 ;; esac
comment=$(printf '%s' "$last" | sed -n 's/^.*[Uu]ser comment #\([0-9][0-9]*\) on .*/ #\1./p' | head -1)
printf '{{"type":"item.completed","item":{{"type":"agent_message","text":"Feedback addressed%s"}}}}\n' "$comment"
echo '{{"type":"turn.completed"}}'
"#,
            dir = dir.display()
        ),
    )
    .unwrap();
    std::fs::set_permissions(&script, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
    common::interactive(&script);
    script.canonicalize().unwrap()
}

#[test]
fn comments_share_the_orchestrator_session_and_new_conversations_start_their_own() {
    let dir = common::tempdir();
    init_project(dir.path());
    let core = Core::open(
        &dir.path().join("state"),
        config(&comment_codex(dir.path())),
    )
    .unwrap();
    let conversation = core.start(dir.path()).unwrap();
    core.send(&conversation.id, "Original request").unwrap();
    wait_idle(&core, &conversation.id);
    let main = core
        .store
        .last_turn(&conversation.id, "orchestrator")
        .unwrap()
        .unwrap();
    assert_eq!(main.status, TurnStatus::Done, "{:?}", main.error);
    let first = core
        .comment(&conversation.id, "orchestrator", "slow-comment")
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(120);
    while core
        .store
        .last_turn(&conversation.id, "orchestrator")
        .unwrap()
        .is_none_or(|turn| turn.id == main.id)
    {
        assert!(Instant::now() < deadline);
        std::thread::sleep(Duration::from_millis(5));
    }
    let second = core
        .comment(&conversation.id, "orchestrator", "second comment")
        .unwrap();
    let third = core
        .comment(&conversation.id, "orchestrator", "third comment")
        .unwrap();
    wait_idle(&core, &conversation.id);

    let sessions = core.store.sessions(&conversation.id).unwrap();
    let comments: Vec<_> = sessions
        .iter()
        .filter(|turn| turn.role == "orchestrator" && turn.turn_id != main.id)
        .collect();
    assert_eq!(comments.len(), 3);
    assert!(comments.iter().all(|turn| turn.status == "done"));
    assert!(
        comments
            .iter()
            .all(|turn| turn.session_id == main.session_id)
    );
    assert!(
        comments
            .iter()
            .all(|turn| turn.session_id == comments[0].session_id)
    );
    let events = core.store.events_since(&conversation.id, 0, 500).unwrap();
    let ids: Vec<_> = events
        .iter()
        .filter(|event| {
            event.kind == "turn_started"
                && event.payload["role"] == "orchestrator"
                && event.turn_id.as_deref() != Some(main.id.as_str())
        })
        .map(|event| event.payload["comments"].clone())
        .collect();
    assert_eq!(
        ids,
        [json!([first.id]), json!([second.id]), json!([third.id])]
    );
    core.send(&conversation.id, "Continue the request").unwrap();
    wait_idle(&core, &conversation.id);
    let resumed_main = core
        .store
        .last_turn(&conversation.id, "orchestrator")
        .unwrap()
        .unwrap();
    assert_eq!(resumed_main.session_id, main.session_id);
    let calls = std::fs::read_to_string(dir.path().join("comment-calls.log")).unwrap();
    assert!(!calls.contains("The comment agent handled feedback"));
    assert!(!calls.contains("Task round handoff"));
    let other = core.start(dir.path()).unwrap();
    core.send(&other.id, "Another request").unwrap();
    wait_idle(&core, &other.id);
    let other_turn = core
        .store
        .last_turn(&other.id, "orchestrator")
        .unwrap()
        .unwrap();
    assert!(main.session_id.is_some());
    assert_ne!(other_turn.session_id, main.session_id);
    let first_session = main.session_id;
    let state = dir.path().join("state");
    drop(core);
    let reopened = Core::open(&state, config(&dir.path().join("comment-codex"))).unwrap();
    reopened
        .send(&conversation.id, "Continue after daemon restart")
        .unwrap();
    wait_idle(&reopened, &conversation.id);
    assert_eq!(
        reopened
            .store
            .last_turn(&conversation.id, "orchestrator")
            .unwrap()
            .unwrap()
            .session_id,
        first_session
    );
}

#[test]
fn diff_comments_are_delivered_to_the_validated_worker_once_with_location() {
    use antislop::lean::store::Store;
    let dir = common::tempdir();
    let core = Core::open(&dir.path().join("state"), config(&fake_codex(dir.path()))).unwrap();
    let conversation = core.store.create_conversation("project").unwrap();
    let task = core
        .store
        .add_plan(
            &conversation.id,
            &[json!({
                "id": "local-task",
                "title": "Implement feature",
                "acceptance_criteria":[{"id":"C1","text":"The task goal is verified"}],"goal": "Change source",
                "kind": "implementation",
                "change_kind": "code",
                "reviewer": {"summary": "Check the change"}
            })],
        )
        .unwrap()
        .remove(0);
    let operation = uuid::Uuid::new_v4().to_string();
    let target = "diff:local-task:src/lib.rs:line:19";
    let first = core
        .comment_at_with_operation(
            &conversation.id,
            Some(&operation),
            Some(&task.plan_id),
            target,
            "handle the bounds case",
            None,
            None,
        )
        .unwrap();
    let recipient = format!("worker:{}", task.id);
    let messages = core
        .store
        .pending_mail(&conversation.id, &recipient)
        .unwrap();
    assert_eq!(messages.len(), 1);
    assert!(messages[0].text.contains(target));
    assert!(messages[0].text.contains("handle the bounds case"));
    assert!(
        core.store
            .pending_mail(&conversation.id, "orchestrator")
            .unwrap()
            .is_empty()
    );

    let retry = core
        .comment_at_with_operation(
            &conversation.id,
            Some(&operation),
            Some(&task.plan_id),
            target,
            "handle the bounds case",
            None,
            None,
        )
        .unwrap();
    assert_eq!(retry.id, first.id);
    assert_eq!(
        core.store
            .pending_mail(&conversation.id, &recipient)
            .unwrap()
            .len(),
        1
    );
    assert_eq!(
        core.store.comments(&conversation.id, "open").unwrap().len(),
        1
    );
    let historical = core
        .comment_at(
            &conversation.id,
            Some(&task.plan_id),
            target,
            "note on a different round",
            Some(task.round + 1),
            None,
        )
        .unwrap();
    assert!(historical.label.ends_with(" · historical diff"));
    drop(core);
    let reopened = Store::open(&dir.path().join("state/core.db")).unwrap();
    assert_eq!(
        reopened.comments(&conversation.id, "open").unwrap().len(),
        2
    );
    assert_eq!(
        reopened
            .pending_mail(&conversation.id, &recipient)
            .unwrap()
            .len(),
        1
    );
}

#[test]
fn failed_comments_keep_visible_cause_and_reopening_retries_them() {
    use antislop::lean::tui::view::View;
    let dir = common::tempdir();
    init_project(dir.path());
    let core = Core::open(
        &dir.path().join("state"),
        config(&comment_codex(dir.path())),
    )
    .unwrap();
    let conversation = core.start(dir.path()).unwrap();
    let comment = core
        .comment(&conversation.id, "plan", "retry-once")
        .unwrap();
    // A comment on the plan is a draft until the user sends the review.
    assert_eq!(comment.status, "draft");
    assert!(core.is_idle(&conversation.id));
    core.review_comments(&conversation.id, "plan").unwrap();
    wait_idle(&core, &conversation.id);
    let comment = core
        .store
        .comments(&conversation.id, "open")
        .unwrap()
        .remove(0);
    let failed = core
        .store
        .last_turn(&conversation.id, "orchestrator")
        .unwrap()
        .unwrap();
    assert_eq!(failed.status, TurnStatus::Failed);
    assert!(
        failed
            .error
            .as_deref()
            .unwrap()
            .contains("thread-store conflict")
    );
    let mut view = View::default();
    for event in core.store.events_since(&conversation.id, 0, 500).unwrap() {
        view.apply(&serde_json::to_value(event).unwrap());
    }
    assert_eq!(view.comment_state(comment.id), "failed");
    assert!(
        view.comment_error(comment.id)
            .unwrap()
            .contains("thread-store conflict")
    );
    assert!(view.comment_activity().is_none());
    let reopened = core
        .set_comment(&conversation.id, comment.id, "open")
        .unwrap();
    assert!(reopened.message > comment.message);
    wait_idle(&core, &conversation.id);
    for event in core
        .store
        .events_since(&conversation.id, view.after, 500)
        .unwrap()
    {
        view.apply(&serde_json::to_value(event).unwrap());
    }
    assert_eq!(view.comment_state(comment.id), "answered");
    assert!(view.comment_error(comment.id).is_none());
    assert_eq!(
        core.store.comments(&conversation.id, "open").unwrap().len(),
        1
    );
}

#[test]
fn plan_revision_resolves_only_comments_in_its_answered_snapshot() {
    use antislop::lean::store::{Comment, Store};
    let dir = common::tempdir();
    let store = Store::open(&dir.path().join("core.db")).unwrap();
    let conversation = store.create_conversation("project").unwrap();
    let add = |target: &str| {
        store
            .add_comment(
                &conversation.id,
                &Comment {
                    id: 0,
                    plan_id: Some("p1".into()),
                    target: target.into(),
                    label: target.into(),
                    text: "feedback".into(),
                    status: "open".into(),
                    message: 0,
                },
                |id| format!("[user comment #{id}] feedback"),
            )
            .unwrap()
    };
    let first = add("plan:p1:line:2");
    let second = add("plan:p1");
    let other = add("worker:t1");
    store
        .resolve_plan_comments(&conversation.id, first.message)
        .unwrap();
    assert_eq!(
        store.comments(&conversation.id, "resolved").unwrap()[0].id,
        first.id
    );
    assert_eq!(
        store
            .comments(&conversation.id, "open")
            .unwrap()
            .iter()
            .map(|comment| comment.id)
            .collect::<Vec<_>>(),
        [second.id, other.id]
    );
    // A retry of an older comment must also stay outside a stale snapshot.
    store
        .set_comment_status(&conversation.id, first.id, "open")
        .unwrap();
    store
        .resolve_plan_comments(&conversation.id, second.message)
        .unwrap();
    assert!(
        store
            .comments(&conversation.id, "open")
            .unwrap()
            .iter()
            .any(|comment| comment.id == first.id)
    );
}

#[test]
fn interrupted_comment_sessions_resume_after_daemon_restart() {
    use antislop::lean::{
        COMMENT_ORCHESTRATOR,
        store::{Comment, Store},
        tui::view::View,
    };
    let dir = common::tempdir();
    let state = dir.path().join("state");
    antislop::lean::daemon::private_directory(&state).unwrap();
    let store = Store::open(&state.join("core.db")).unwrap();
    let conversation = store
        .create_conversation(dir.path().to_str().unwrap())
        .unwrap();
    let comment = store
        .add_comment(
            &conversation.id,
            &Comment {
                id: 0,
                plan_id: None,
                target: "plan".into(),
                label: "the plan".into(),
                text: "feedback".into(),
                status: "open".into(),
                message: 0,
            },
            |id| format!("[user comment #{id}] feedback"),
        )
        .unwrap();
    let turn = store
        .start_turn(
            &conversation.id,
            COMMENT_ORCHESTRATOR,
            "codex",
            comment.message,
            None,
        )
        .unwrap();
    store
        .append_event(
            &conversation.id,
            Some(&turn.id),
            None,
            "turn_started",
            &json!({"role":COMMENT_ORCHESTRATOR, "provider":"codex", "comments":[comment.id]}),
        )
        .unwrap();
    drop(store);
    let core = Core::open(&state, config(&comment_codex(dir.path()))).unwrap();
    wait_idle(&core, &conversation.id);
    let turns = core.store.sessions(&conversation.id).unwrap();
    assert!(
        turns
            .iter()
            .any(|session| session.turn_id == turn.id && session.status == "interrupted")
    );
    assert!(
        turns
            .iter()
            .any(|session| session.role == "orchestrator" && session.status == "done")
    );
    let mut view = View::default();
    for event in core.store.events_since(&conversation.id, 0, 500).unwrap() {
        view.apply(&serde_json::to_value(event).unwrap());
    }
    assert_eq!(view.comment_state(comment.id), "answered");
    assert!(view.comment_activity().is_none());
}

#[test]
fn messages_are_accepted_at_once_and_answered_in_order() {
    let dir = common::tempdir();
    let project = dir.path().join("project");
    init_project(&project);
    let core = Core::open(&dir.path().join("state"), config(&fake_codex(dir.path()))).unwrap();
    let conversation = core.start(&project).unwrap();

    std::fs::write(dir.path().join("hold-agent"), "hold").unwrap();
    let release = common::ReleaseOnDrop(dir.path().join("release-agent"));
    let send = |text: &str| {
        let (sent, receipt) = std::sync::mpsc::channel();
        let core = core.clone();
        let conversation = conversation.id.clone();
        let text = text.to_owned();
        let sender = std::thread::spawn(move || {
            let _ = sent.send(core.send(&conversation, &text));
        });
        let message = receipt
            .recv_timeout(Duration::from_secs(120))
            .expect("message acceptance waited for the blocked agent")
            .unwrap();
        sender.join().unwrap();
        message
    };
    send("slow: analyze the project architecture");
    assert_eq!(
        core.store.messages_after(&conversation.id, 0).unwrap()[0].text,
        "slow: analyze the project architecture"
    );
    common::wait_until("the agent never entered the gated turn", || {
        dir.path().join("agent-entered").exists()
    });
    let first_turn = core
        .store
        .last_turn(&conversation.id, "orchestrator")
        .unwrap()
        .unwrap();
    assert_eq!(first_turn.status, TurnStatus::Running);
    send("second message");
    let active = core
        .store
        .last_turn(&conversation.id, "orchestrator")
        .unwrap()
        .unwrap();
    assert_eq!(active.id, first_turn.id);
    assert_eq!(active.status, TurnStatus::Running);
    let messages = core.store.messages_after(&conversation.id, 0).unwrap();
    assert_eq!(
        messages
            .iter()
            .filter(|message| message.author == "user")
            .count(),
        2
    );
    assert!(
        messages
            .iter()
            .all(|message| message.author != "orchestrator"),
        "the agent stays blocked until both messages are accepted"
    );
    drop(release);
    wait_idle(&core, &conversation.id);

    let replies: Vec<_> = core
        .store
        .messages_after(&conversation.id, 0)
        .unwrap()
        .into_iter()
        .filter(|message| message.author == "orchestrator")
        .map(|message| message.text)
        .collect();
    assert_eq!(
        replies,
        [
            "answer: slow: analyze the project architecture",
            "answer: second message"
        ]
    );
    let calls = std::fs::read_to_string(dir.path().join("calls.log")).unwrap();
    let calls: Vec<_> = calls.split("\n---\n").filter(|c| !c.is_empty()).collect();
    assert_eq!(calls.len(), 2);
    assert!(
        calls[0].contains("--dangerously-bypass-approvals-and-sandbox"),
        "{}",
        calls[0]
    );
    assert!(calls[0].contains("You are the orchestrator of a team of coding agents"));
    assert!(
        calls[1].contains("resume"),
        "follow-up resumes: {}",
        calls[1]
    );
    assert!(!calls[1].contains("You are the orchestrator of a team of coding agents"));
    assert!(
        !calls[1].contains("analyze"),
        "answered text is not re-sent"
    );
}

#[test]
fn a_session_resumed_after_a_restart_gets_the_restart_notice() {
    let dir = common::tempdir();
    let project = dir.path().join("project");
    init_project(&project);
    let state = dir.path().join("state");
    let codex = fake_codex(dir.path());
    let core = Core::open(&state, config(&codex)).unwrap();
    let conversation = core.start(&project).unwrap();
    core.send(&conversation.id, "first message").unwrap();
    wait_idle(&core, &conversation.id);
    drop(core);

    // A new build may have changed the role's instructions.
    let core = Core::open(&state, config(&codex)).unwrap();
    core.send(&conversation.id, "second message").unwrap();
    wait_idle(&core, &conversation.id);
    core.send(&conversation.id, "third message").unwrap();
    wait_idle(&core, &conversation.id);
    let calls = std::fs::read_to_string(dir.path().join("calls.log")).unwrap();
    let calls: Vec<_> = calls.split("\n---\n").filter(|c| !c.is_empty()).collect();
    assert_eq!(calls.len(), 3);
    // R1: the restarted session is not given the full rules again; it gets
    // the one-line notice and continues from its recorded state.
    assert!(calls[1].contains("resume"), "{}", calls[1]);
    assert!(
        calls[1].contains(
            "The orchestration CLI session was restarted. Continue the current work from the recorded scope and state."
        ),
        "{}",
        calls[1]
    );
    assert!(!calls[1].contains("You are the orchestrator of a team of coding agents"));
    assert!(calls[2].contains("resume"), "{}", calls[2]);
    assert!(!calls[2].contains("You are the orchestrator of a team of coding agents"));
}

#[test]
fn a_failed_turn_blocks_nothing_and_its_question_is_asked_again() {
    let dir = common::tempdir();
    let project = dir.path().join("project");
    init_project(&project);
    let core = Core::open(&dir.path().join("state"), config(&fake_codex(dir.path()))).unwrap();
    let conversation = core.start(&project).unwrap();

    core.send(&conversation.id, "fail please").unwrap();
    wait_idle(&core, &conversation.id);
    let turn = core
        .store
        .last_turn(&conversation.id, "orchestrator")
        .unwrap()
        .unwrap();
    assert_eq!(turn.status, TurnStatus::Failed);
    assert!(
        turn.error
            .clone()
            .unwrap_or_default()
            .contains("login required"),
        "actual error: {:?}",
        turn.error
    );

    core.send(&conversation.id, "now it works").unwrap();
    wait_idle(&core, &conversation.id);
    let turn = core
        .store
        .last_turn(&conversation.id, "orchestrator")
        .unwrap()
        .unwrap();
    assert_eq!(turn.status, TurnStatus::Done);
    let calls = std::fs::read_to_string(dir.path().join("calls.log")).unwrap();
    assert!(calls.contains("fail please") && calls.contains("now it works"));
}

#[test]
fn paused_and_cancelled_orchestrator_turns_keep_the_provider_session() {
    let dir = common::tempdir();
    let project = dir.path().join("project");
    init_project(&project);
    let codex = fake_codex(dir.path());
    let wrapper = dir.path().join("slow-start-codex");
    let marker = dir.path().join("cancellable-cli-started");
    std::fs::write(
        &wrapper,
        format!(
            "#!/bin/sh\ncase \"$*\" in *sleepy-cancel*) touch '{}'; sleep 10;; esac\nexec '{}' \"$@\"\n",
            marker.display(),
            codex.display()
        ),
    )
    .unwrap();
    std::fs::set_permissions(
        &wrapper,
        std::os::unix::fs::PermissionsExt::from_mode(0o755),
    )
    .unwrap();
    common::interactive(&wrapper);
    let core = Core::open(&dir.path().join("state"), config(&wrapper)).unwrap();
    let conversation = core.start(&project).unwrap();
    core.send(&conversation.id, "first message").unwrap();
    wait_idle(&core, &conversation.id);
    let first = core
        .store
        .last_turn(&conversation.id, "orchestrator")
        .unwrap()
        .unwrap();
    assert_eq!(first.session_id.as_deref(), Some("T1"));

    core.pause(&conversation.id, true).unwrap();
    core.send(&conversation.id, "follow-up while paused")
        .unwrap();
    wait_idle(&core, &conversation.id);
    let paused_follow_up = core
        .store
        .last_turn(&conversation.id, "orchestrator")
        .unwrap()
        .unwrap();
    assert_eq!(paused_follow_up.session_id.as_deref(), Some("T1"));
    core.pause(&conversation.id, false).unwrap();

    core.send(&conversation.id, "sleepy-cancel").unwrap();
    let deadline = Instant::now() + Duration::from_secs(120);
    let running = loop {
        let turn = core
            .store
            .last_turn(&conversation.id, "orchestrator")
            .unwrap()
            .unwrap();
        if turn.id != paused_follow_up.id {
            let call_deadline = Instant::now() + Duration::from_secs(120);
            while !marker.exists() {
                assert!(
                    Instant::now() < call_deadline,
                    "CLI did not receive the cancellable turn"
                );
                std::thread::sleep(Duration::from_millis(5));
            }
            core.pause(&conversation.id, true).unwrap();
            break turn;
        }
        assert!(
            Instant::now() < deadline,
            "second orchestrator turn did not start"
        );
        std::thread::sleep(Duration::from_millis(5));
    };
    core.cancel(&conversation.id);
    let cancel_deadline = Instant::now() + Duration::from_secs(120);
    loop {
        let turn = core
            .store
            .sessions(&conversation.id)
            .unwrap()
            .into_iter()
            .find(|turn| turn.turn_id == running.id)
            .unwrap();
        if turn.status == "cancelled" {
            break;
        }
        assert!(
            Instant::now() < cancel_deadline,
            "cancel did not settle the active turn: {turn:?}"
        );
        std::thread::sleep(Duration::from_millis(10));
    }
    let cancelled = core
        .store
        .sessions(&conversation.id)
        .unwrap()
        .into_iter()
        .find(|turn| turn.turn_id == running.id)
        .unwrap();
    assert_eq!(cancelled.status, "cancelled");
    assert_eq!(cancelled.session_id.as_deref(), Some("T1"));
    let calls = std::fs::read_to_string(dir.path().join("calls.log")).unwrap();
    let calls: Vec<_> = calls
        .split("\n---\n")
        .filter(|call| !call.is_empty())
        .collect();
    assert!(
        calls[1].contains("resume ")
            && calls[1].contains(" T1 ")
            && calls[1].contains("follow-up while paused"),
        "{}",
        calls[1]
    );
    assert_eq!(calls.len(), 2);
    assert!(calls[1].contains("resume ") && calls[1].contains(" T1 "));
}

#[test]
fn a_rejected_provider_session_is_reported_and_retired_before_recovery() {
    let dir = common::tempdir();
    let project = dir.path().join("project");
    init_project(&project);
    let codex = fake_codex(dir.path());
    let wrapper = dir.path().join("rejecting-codex");
    std::fs::write(
        &wrapper,
        format!(
            "#!/bin/sh\nhas_resume=0\nfor arg; do [ \"$arg\" = resume ] && has_resume=1; done\ncase \"$*\" in *reject-session*) if [ $has_resume -eq 1 ]; then echo 'Session T1 was not found (Authorization: Bearer sk-secret-token-value)' >&2; exit 1; fi;; esac\nexec '{}' \"$@\"\n",
            codex.display()
        ),
    )
    .unwrap();
    std::fs::set_permissions(
        &wrapper,
        std::os::unix::fs::PermissionsExt::from_mode(0o755),
    )
    .unwrap();
    common::interactive(&wrapper);
    let core = Core::open(&dir.path().join("state"), config(&wrapper)).unwrap();
    let conversation = core.start(&project).unwrap();
    let planner_turn = core
        .store
        .start_turn(&conversation.id, "planner", "codex", 0, None)
        .unwrap();
    core.store.set_session(&planner_turn.id, "P1").unwrap();
    core.store
        .finish_turn(&planner_turn.id, TurnStatus::Done, None)
        .unwrap();
    core.send(&conversation.id, "first request").unwrap();
    wait_idle(&core, &conversation.id);
    core.send(&conversation.id, "reject-session follow-up")
        .unwrap();
    wait_idle(&core, &conversation.id);
    let recovered = core
        .store
        .last_turn(&conversation.id, "orchestrator")
        .unwrap()
        .unwrap();
    assert_eq!(recovered.status, TurnStatus::Done, "{:?}", recovered.error);
    assert_eq!(
        core.store
            .last_session(&conversation.id, "planner", "codex")
            .unwrap()
            .as_deref(),
        Some("P1"),
        "retiring the orchestrator session must not retire another role's scope"
    );
    let events = core.store.events_since(&conversation.id, 0, 500).unwrap();
    let lost = events
        .iter()
        .filter(|event| event.kind == "provider_session_lost")
        .collect::<Vec<_>>();
    assert_eq!(lost.len(), 1);
    assert_eq!(lost[0].turn_id.as_deref(), Some(recovered.id.as_str()));
    assert_eq!(lost[0].payload["role"], "orchestrator");
    assert_eq!(lost[0].payload["provider"], "codex");
    assert_eq!(lost[0].payload["session"], "T1");
    let lost_reason = lost[0].payload["reason"].as_str().unwrap();
    assert!(
        lost_reason.contains("Session T1 was not found"),
        "{lost_reason}"
    );
    assert!(
        !lost_reason.contains("sk-secret-token-value"),
        "secret leaked in provider_session_lost: {lost_reason}"
    );
    assert!(events.iter().any(|event| {
        event.kind == "notice"
            && event.turn_id.as_deref() == Some(recovered.id.as_str())
            && event.payload["text"].as_str().is_some_and(|text| {
                text.contains("retained context")
                    && text.contains("Session T1 was not found")
                    && !text.contains("sk-secret-token-value")
            })
    }));
    let calls = std::fs::read_to_string(dir.path().join("calls.log")).unwrap();
    let calls: Vec<_> = calls
        .split("\n---\n")
        .filter(|call| !call.is_empty())
        .collect();
    assert_eq!(calls.len(), 2);
    assert!(
        !calls[1].contains("resume T1"),
        "retired session was reused: {}",
        calls[1]
    );
    assert!(
        calls[1].contains("Retained conversation history") && calls[1].contains("first request"),
        "the fresh session lost the earlier conversation: {}",
        calls[1]
    );
}

fn write_late_rejecting_codex(wrapper: &Path, codex: &Path, attempts: &Path) {
    use std::os::unix::fs::PermissionsExt;
    std::fs::write(
        wrapper,
        format!(
            r#"#!/bin/sh
for last; do :; done
case "$last" in *reject-after-tool*)
  echo attempt >> '{attempts}'
  case "$*" in *resume*)
    python3 -c 'import json, os, urllib.request
body = {{"jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": {{"name": "read_turn_input",
    "arguments": {{"turn": os.environ["FIXTURE_TURN"]}}}}}}
reply = urllib.request.urlopen(urllib.request.Request(os.environ["ANTISLOP_MCP_URL"], json.dumps(body).encode(),
    {{"Authorization": "Bearer " + os.environ["ANTISLOP_MCP_TOKEN"], "Content-Type": "application/json"}}), timeout=30).read()
assert b"unavailable" not in reply, reply' && echo accepted >> '{attempts}'
    echo 'Session T1 was not found' >&2
    exit 1 ;;
  esac ;;
esac
exec '{codex}' "$@"
"#,
            attempts = attempts.display(),
            codex = codex.display()
        ),
    )
    .unwrap();
    std::fs::set_permissions(wrapper, PermissionsExt::from_mode(0o755)).unwrap();
    common::interactive(wrapper);
}

#[test]
fn a_session_rejected_after_a_tool_call_is_not_rerun() {
    let dir = common::tempdir();
    let project = dir.path().join("project");
    init_project(&project);
    let codex = fake_codex(dir.path());
    let wrapper = dir.path().join("late-rejecting-codex");
    let attempts = dir.path().canonicalize().unwrap().join("attempts");
    write_late_rejecting_codex(&wrapper, &codex, &attempts);
    let core = Core::open(&dir.path().join("state"), config(&wrapper)).unwrap();
    let conversation = core.start(&project).unwrap();
    core.send(&conversation.id, "first request").unwrap();
    wait_idle(&core, &conversation.id);
    core.send(&conversation.id, "reject-after-tool follow-up")
        .unwrap();
    wait_idle(&core, &conversation.id);

    let turn = core
        .store
        .last_turn(&conversation.id, "orchestrator")
        .unwrap()
        .unwrap();
    assert_eq!(turn.status, TurnStatus::Failed, "{:?}", turn.error);
    assert!(turn.error.unwrap().contains("Session T1 was not found"));
    assert_eq!(
        std::fs::read_to_string(&attempts).unwrap(),
        "attempt\naccepted\n",
        "a turn that already used a tool must not run a second time"
    );
    let lost = core
        .store
        .events_since(&conversation.id, 0, 500)
        .unwrap()
        .into_iter()
        .filter(|event| event.kind == "provider_session_lost")
        .count();
    assert_eq!(lost, 0, "a session that took a tool call is not retired");
    assert_eq!(turn.session_id.as_deref(), Some("T1"));
}

#[test]
fn a_cli_that_dies_while_starting_is_started_again_and_the_turn_completes() {
    let dir = common::tempdir();
    let project = dir.path().join("project");
    init_project(&project);
    let real = fake_codex(dir.path());
    let wrapper = dir.path().join("flaky-codex");
    std::fs::write(
        &wrapper,
        format!(
            "#!/bin/sh\nif [ ! -f '{marker}' ]; then touch '{marker}'; echo 'bootstrap failed' >&2; exit 1; fi\nexec '{real}' \"$@\"\n",
            marker = dir.path().join("started-once").display(),
            real = real.display()
        ),
    )
    .unwrap();
    std::fs::set_permissions(
        &wrapper,
        std::os::unix::fs::PermissionsExt::from_mode(0o755),
    )
    .unwrap();
    let core = Core::open(&dir.path().join("state"), config(&wrapper)).unwrap();
    let conversation = core.start(&project).unwrap();

    core.send(&conversation.id, "hello after a bad start")
        .unwrap();
    wait_idle(&core, &conversation.id);

    let turn = core
        .store
        .last_turn(&conversation.id, "orchestrator")
        .unwrap()
        .unwrap();
    assert_eq!(turn.status, TurnStatus::Done, "{:?}", turn.error);
    let events = core.store.events_since(&conversation.id, 0, 500).unwrap();
    assert!(events.iter().any(|event| {
        event.kind == "planning_progress"
            && event.payload["text"]
                .as_str()
                .is_some_and(|text| text.contains("starting it again"))
    }));
}

fn chat(dir: &std::path::Path, project: &std::path::Path, message: &str) -> String {
    common::runtime_environment(project);
    common::assert_test_socket(std::path::Path::new("../state"), project);
    let output = std::process::Command::new(env!("CARGO_BIN_EXE_antislop"))
        .current_dir(project)
        .arg("chat")
        .arg("--config")
        .arg(dir.join("antislop.toml").canonicalize().unwrap())
        .arg("--state")
        .arg("../state")
        .arg(message)
        .stdin(std::process::Stdio::null())
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:?}");
    String::from_utf8(output.stdout).unwrap()
}

#[test]
fn the_cli_talks_to_one_daemon_that_outlives_it() {
    let dir = common::tempdir();
    let dir = dir.path();
    let _daemon = common::DaemonStateGuard(dir.join("state"));
    let project = dir.join("project");
    init_project(&project);
    let codex = fake_codex(dir);
    std::fs::write(
        dir.join("antislop.toml"),
        common::fixture_config_toml(&codex, None),
    )
    .unwrap();

    let first = chat(dir, &project, "first");
    assert!(first.contains("answer: first"), "{first}");
    let pid = |state: &std::path::Path| {
        antislop::lean::daemon::Client::at(state)
            .call(&antislop::lean::daemon::Request::Control(
                antislop::lean::daemon::ControlRequest::Identity,
            ))
            .unwrap()["pid"]
            .clone()
    };
    let daemon = pid(&dir.join("state"));
    // The second frontend continues the same conversation on the same daemon.
    let second = chat(dir, &project, "second");
    assert!(
        second.contains("answer: second") && !second.contains("first"),
        "{second}"
    );
    assert_eq!(pid(&dir.join("state")), daemon);
    let calls = std::fs::read_to_string(dir.join("calls.log")).unwrap();
    assert!(
        calls.contains("exec resume") && calls.contains("T1 ") && calls.contains("[user]\nsecond"),
        "{calls}"
    );

    let client = antislop::lean::daemon::Client::at(&dir.join("state"));
    let conversation = client
        .call(&antislop::lean::daemon::Request::Control(
            antislop::lean::daemon::ControlRequest::Conversations,
        ))
        .unwrap()[0]["id"]
        .as_str()
        .unwrap()
        .to_owned();
    client
        .call(&antislop::lean::daemon::Request::Conversation(
            antislop::lean::daemon::ConversationRequest::Send {
                conversation: conversation.clone(),
                operation_id: None,
                text: "sleepy".into(),
                to: None,
                images: vec![],
            },
        ))
        .unwrap();
    let stop = |force: bool| {
        let mut command = std::process::Command::new(env!("CARGO_BIN_EXE_antislop"));
        command.current_dir(dir).args(["stop", "--state", "state"]);
        if force {
            command.arg("--force");
        }
        command.output().unwrap()
    };
    let database =
        Connection::open_with_flags(dir.join("state/core.db"), OpenFlags::SQLITE_OPEN_READ_ONLY)
            .unwrap();
    let mut running = None;
    common::wait_until("no CLI process was recorded", || {
        running = database
            .query_row(
                "SELECT t.id,t.role,t.upto_message,p.pid FROM turns t, native_processes p
                 WHERE t.status='running'",
                [],
                |row| {
                    Ok((
                        row.get::<_, String>(0)?,
                        row.get::<_, String>(1)?,
                        row.get::<_, i64>(2)?,
                        row.get::<_, i32>(3)?,
                    ))
                },
            )
            .ok();
        running.is_some()
    });
    let (turn, role, upto, cli) = running.unwrap();
    let busy = stop(false);
    assert!(!busy.status.success(), "{busy:?}");
    assert!(
        String::from_utf8_lossy(&busy.stderr).contains("the daemon is executing work"),
        "{busy:?}"
    );
    assert_eq!(pid(&dir.join("state")), daemon);
    let follower = antislop::lean::daemon::Client::connect(
        &project,
        &dir.join("antislop.toml"),
        &dir.join("state"),
        &std::env::current_exe().unwrap(),
    )
    .unwrap();
    let forced = stop(true);
    assert!(forced.status.success(), "{forced:?}");
    assert!(
        client
            .call(&antislop::lean::daemon::Request::Control(
                antislop::lean::daemon::ControlRequest::Identity
            ))
            .is_err()
    );
    // An existing frontend must not automatically restart an explicitly stopped daemon.
    assert!(
        follower
            .call(&antislop::lean::daemon::Request::History(
                antislop::lean::daemon::HistoryRequest::Events {
                    conversation,
                    after: 0,
                    wait_ms: 0,
                }
            ))
            .is_err()
    );
    assert!(
        client
            .call(&antislop::lean::daemon::Request::Control(
                antislop::lean::daemon::ControlRequest::Identity
            ))
            .is_err()
    );
    let store = antislop::lean::store::Store::open(&dir.join("state/core.db")).unwrap();
    assert!(store.running_processes().unwrap().is_empty());
    let claim = store.interruption_claim_for_turn(&turn).unwrap().unwrap();
    assert_eq!(claim.disposition, "pending");
    assert_eq!(claim.role, Some(role));
    assert_eq!(claim.upto_message, Some(upto));
    assert!(claim.pid.is_some());
    // SAFETY: signal zero only asks whether the process still exists.
    common::wait_until("the CLI outlived the forced stop", || unsafe {
        libc::kill(cli, 0) != 0
    });
    drop(store);
    // The saved conversation remains usable after a forced shutdown.
    assert!(chat(dir, &project, "after force").contains("answer: after force"));
    // Stopping works even after configuration has been removed.
    std::fs::remove_file(dir.join("antislop.toml")).unwrap();
    let stopped = stop(false);
    assert!(stopped.status.success(), "{stopped:?}");
    assert!(String::from_utf8_lossy(&stopped.stdout).contains("daemon stopped"));
    assert!(
        client
            .call(&antislop::lean::daemon::Request::Control(
                antislop::lean::daemon::ControlRequest::Identity
            ))
            .is_err()
    );
    let again = stop(false);
    assert!(again.status.success(), "{again:?}");
    assert!(String::from_utf8_lossy(&again.stdout).contains("daemon is not running"));
}

#[test]
fn stopping_without_a_daemon_creates_no_state() {
    let dir = common::tempdir();
    for args in [vec!["stop"], vec!["stop", "--state", "custom"]] {
        let output = std::process::Command::new(env!("CARGO_BIN_EXE_antislop"))
            .current_dir(dir.path())
            .args(args)
            .output()
            .unwrap();
        assert!(output.status.success(), "{output:?}");
        assert!(String::from_utf8_lossy(&output.stdout).contains("daemon is not running"));
    }
    for args in [
        vec!["stop", "--state"],
        vec!["stop", "--new"],
        vec!["stop", "oops"],
    ] {
        let output = std::process::Command::new(env!("CARGO_BIN_EXE_antislop"))
            .current_dir(dir.path())
            .args(args)
            .output()
            .unwrap();
        assert!(!output.status.success(), "{output:?}");
    }
    assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0);
}

#[test]
fn a_question_cut_off_by_a_restart_is_answered_after_it() {
    let dir = common::tempdir();
    let project = dir.path().join("project");
    init_project(&project);
    let state = dir.path().join("state");
    let codex = fake_codex(dir.path());
    let core = Core::open(&state, config(&codex)).unwrap();
    let conversation = core.start(&project).unwrap();
    // As if the daemon died while the orchestrator worked on this message.
    let message = core
        .store
        .add_message(&conversation.id, "user", "what next?")
        .unwrap();
    core.store
        .start_turn(&conversation.id, "orchestrator", "codex", message.seq, None)
        .unwrap();
    drop(core);

    let core = Core::open(&state, config(&codex)).unwrap();
    wait_idle(&core, &conversation.id);
    let last = core
        .store
        .messages_after(&conversation.id, 0)
        .unwrap()
        .pop()
        .unwrap();
    assert_eq!(
        (last.author.as_str(), last.text.as_str()),
        ("orchestrator", "answer: what next?")
    );
}

/// A daemon start holds interrupted work paused, so the user can change the
/// configuration before any agent starts; continuing resumes it.
#[test]
fn a_held_start_pauses_cut_off_work_until_the_user_continues() {
    let dir = common::tempdir();
    let project = dir.path().join("project");
    init_project(&project);
    let state = dir.path().join("state");
    let codex = fake_codex(dir.path());
    let core = Core::open(&state, config(&codex)).unwrap();
    let conversation = core.start(&project).unwrap();
    let message = core
        .store
        .add_message(&conversation.id, "user", "what next?")
        .unwrap();
    let cut_off = core
        .store
        .start_turn(&conversation.id, "orchestrator", "codex", message.seq, None)
        .unwrap();
    drop(core);

    let core = Core::open_with(&state, config(&codex), Startup::Hold).unwrap();
    assert!(core.store.paused(&conversation.id).unwrap());
    let notices = core
        .store
        .events_since(&conversation.id, 0, 10_000)
        .unwrap()
        .into_iter()
        .filter(|event| event.kind == "notice")
        .filter_map(|event| event.payload["text"].as_str().map(str::to_owned))
        .collect::<Vec<_>>();
    assert!(
        notices
            .iter()
            .any(|text| text.contains("paused so you can change the configuration")),
        "{notices:?}"
    );
    std::thread::sleep(Duration::from_millis(500));
    assert_eq!(
        core.store
            .last_turn(&conversation.id, "orchestrator")
            .unwrap()
            .unwrap()
            .id,
        cut_off.id,
        "no agent starts while the restart holds the session"
    );

    drop(core);
    let core = Core::open_with(&state, config(&codex), Startup::Hold).unwrap();
    std::thread::sleep(Duration::from_millis(500));
    assert!(core.store.paused(&conversation.id).unwrap());
    assert_eq!(
        core.store
            .last_turn(&conversation.id, "orchestrator")
            .unwrap()
            .unwrap()
            .id,
        cut_off.id
    );
    assert_eq!(
        core.store
            .pending_interruption_claims(&conversation.id)
            .unwrap()
            .len(),
        1
    );

    core.pause(&conversation.id, false).unwrap();
    wait_idle(&core, &conversation.id);
    let last = core
        .store
        .messages_after(&conversation.id, 0)
        .unwrap()
        .pop()
        .unwrap();
    assert_eq!(
        (last.author.as_str(), last.text.as_str()),
        ("orchestrator", "answer: what next?")
    );
    assert!(
        core.store
            .pending_interruption_claims(&conversation.id)
            .unwrap()
            .is_empty()
    );
}

fn held_before_submission(dir: &Path, request: &str) -> (Arc<Core>, String, String) {
    let project = dir.join("project");
    init_project(&project);
    let state = dir.join("state");
    let codex = fake_codex(dir);
    let core = Core::open(&state, config(&codex)).unwrap();
    let conversation = core.start(&project).unwrap().id;
    core.send(&conversation, "first request").unwrap();
    wait_idle(&core, &conversation);
    let message = core
        .store
        .add_message(&conversation, "user", request)
        .unwrap();
    let turn = core
        .store
        .start_turn(&conversation, "orchestrator", "codex", message.seq, None)
        .unwrap();
    core.store.set_session(&turn.id, "T1").unwrap();
    drop(core);
    // Copy the finished turn's execution identity, as preparing a turn does.
    let db = Connection::open(state.join("core.db")).unwrap();
    let columns = db
        .prepare("SELECT name FROM pragma_table_info('run_contexts') WHERE name<>'turn_id'")
        .unwrap()
        .query_map([], |row| row.get::<_, String>(0))
        .unwrap()
        .collect::<Result<Vec<_>, _>>()
        .unwrap()
        .join(",");
    db.execute(
        &format!("INSERT INTO run_contexts(turn_id,{columns}) SELECT ?1,{columns} FROM run_contexts LIMIT 1"),
        [&turn.id],
    )
    .unwrap();
    db.execute(
        "INSERT INTO events(conversation_id,turn_id,kind,payload,created_ms)
         SELECT conversation_id,?1,kind,payload,created_ms FROM events
         WHERE kind='turn_started' LIMIT 1",
        [&turn.id],
    )
    .unwrap();
    drop(db);
    let core = Core::open_with(&state, config(&codex), Startup::Hold).unwrap();
    assert!(core.store.paused(&conversation).unwrap());
    (core, conversation, turn.id)
}

#[test]
fn a_stop_before_prompt_submission_keeps_the_request() {
    let dir = common::tempdir();
    let (core, conversation, _) = held_before_submission(dir.path(), "undelivered request");
    core.pause(&conversation, false).unwrap();
    wait_idle(&core, &conversation);
    let calls = std::fs::read_to_string(dir.path().join("calls.log")).unwrap();
    let calls: Vec<_> = calls
        .split("\n---\n")
        .filter(|call| !call.is_empty())
        .collect();
    assert_eq!(calls.len(), 2);
    assert!(calls[1].contains(" T1 "), "{}", calls[1]);
    assert!(calls[1].contains("undelivered request"), "{}", calls[1]);
    assert!(!calls[1].contains("first request"), "{}", calls[1]);
}

#[test]
fn work_cancelled_during_a_hold_is_not_continued() {
    let dir = common::tempdir();
    let (core, conversation, held) = held_before_submission(dir.path(), "cancelled request");
    core.cancel(&conversation);
    core.pause(&conversation, false).unwrap();
    wait_idle(&core, &conversation);
    let last = || {
        core.store
            .last_turn(&conversation, "orchestrator")
            .unwrap()
            .unwrap()
    };
    assert_eq!(last().id, held, "the cancelled request was launched again");
    assert_eq!(last().status, TurnStatus::Cancelled);

    core.send(&conversation, "next request").unwrap();
    wait_idle(&core, &conversation);
    assert_ne!(last().id, held);
    assert_eq!(last().status, TurnStatus::Done);
}

#[test]
fn a_changed_configuration_waits_for_running_work_and_says_so() {
    reconnect_to_busy_daemon(false, true);
}

#[test]
fn a_rebuilt_frontend_reconnects_to_running_work() {
    reconnect_to_busy_daemon(true, false);
}

#[test]
fn a_rebuilt_frontend_with_changed_configuration_reconnects_to_running_work() {
    reconnect_to_busy_daemon(true, true);
}

fn reconnect_to_busy_daemon(rebuilt: bool, edit_config: bool) {
    let dir = common::tempdir();
    let dir = dir.path();
    let _daemon = common::DaemonStateGuard(dir.join("state"));
    let project = dir.join("project");
    init_project(&project);
    let codex = fake_codex(dir);
    let text = common::fixture_config_toml(&codex, None);
    std::fs::write(dir.join("antislop.toml"), &text).unwrap();
    let state = dir.join("state");
    let identity = || {
        antislop::lean::daemon::Client::at(&state)
            .call(&antislop::lean::daemon::Request::Control(
                antislop::lean::daemon::ControlRequest::Identity,
            ))
            .ok()
    };
    let current_build = std::path::Path::new(env!("CARGO_BIN_EXE_antislop"));
    let old_build = dir.join("antislop-old");
    if rebuilt {
        // A different executable path has a different build identity, just
        // like a rebuilt or reinstalled frontend.
        std::fs::copy(current_build, &old_build).unwrap();
    }
    let run = |binary: &std::path::Path, message: &str| {
        common::assert_test_socket(std::path::Path::new("../state"), &project);
        std::process::Command::new(binary)
            .current_dir(&project)
            .arg("chat")
            .arg("--config")
            .arg(dir.join("antislop.toml").canonicalize().unwrap())
            .arg("--state")
            .arg("../state")
            .arg(message)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .spawn()
            .map(common::ChildGuard::new)
            .unwrap()
    };

    common::runtime_environment(&project);
    std::fs::write(dir.join("hold-agent"), "hold").unwrap();
    let release = common::ReleaseOnDrop(dir.join("release-agent"));
    let mut first = run(
        if rebuilt { &old_build } else { current_build },
        "sleepy: first",
    );
    let deadline = Instant::now() + Duration::from_secs(120);
    let daemon = loop {
        let running_turn =
            Connection::open_with_flags(state.join("core.db"), OpenFlags::SQLITE_OPEN_READ_ONLY)
                .ok()
                .and_then(|db| {
                    db.query_row(
                        "SELECT EXISTS(SELECT 1 FROM turns WHERE status='running')",
                        [],
                        |row| row.get::<_, bool>(0),
                    )
                    .ok()
                })
                .unwrap_or(false);
        if let Some(identity) =
            identity().filter(|identity| identity["busy"] == true && running_turn)
        {
            break identity["pid"].clone();
        }
        if first.try_wait().unwrap().is_some() {
            panic!(
                "the first frontend exited: {:?}",
                first.wait_with_output().unwrap()
            );
        }
        assert!(Instant::now() < deadline, "the daemon never got busy");
        std::thread::sleep(Duration::from_millis(10));
    };
    common::wait_until("the first agent did not enter its gated turn", || {
        dir.join("agent-entered").exists()
    });
    // A foreign repository cannot change the active runtime configuration.
    let other_project = dir.join("other-project");
    std::fs::create_dir(&other_project).unwrap();
    let initialized = std::process::Command::new("git")
        .arg("init")
        .arg("--quiet")
        .arg(&other_project)
        .output()
        .unwrap();
    assert!(initialized.status.success());
    let selected = dir.join("antislop.toml");
    let original = std::fs::read(&selected).unwrap();
    let error = antislop::lean::daemon::Client::connect(
        &other_project,
        &dir.join("antislop.toml"),
        &state,
        current_build,
    )
    .err()
    .expect("foreign repository must be rejected");
    assert!(error.to_string().contains("another repository"));
    assert_eq!(std::fs::read(&selected).unwrap(), original);
    // A different explicit source must not silently reuse another configuration.
    let other_config = dir.join("other.toml");
    std::fs::write(&other_config, &text).unwrap();
    let error =
        antislop::lean::daemon::Client::connect(&project, &other_config, &state, current_build)
            .err()
            .expect("different source must be reported while work is active");
    assert!(
        error
            .to_string()
            .contains("another project or configuration path"),
        "{error}"
    );
    assert!(!state.join("antislop.toml").exists());
    assert_eq!(identity().unwrap()["pid"], daemon);
    if edit_config {
        // The user edits the configuration while the work runs.
        std::thread::sleep(Duration::from_millis(20));
        std::fs::write(dir.join("antislop.toml"), format!("{text}\n# edited\n")).unwrap();
    }
    let second = run(current_build, "second");
    common::wait_until("the second frontend did not queue its message", || {
        Connection::open_with_flags(state.join("core.db"), OpenFlags::SQLITE_OPEN_READ_ONLY)
            .and_then(|db| {
                db.query_row(
                    "SELECT count(*) FROM messages WHERE author='user'",
                    [],
                    |row| row.get::<_, i64>(0),
                )
            })
            .is_ok_and(|messages| messages == 2)
    });
    assert_eq!(identity().unwrap()["pid"], daemon);
    drop(release);
    let second = second.wait_with_output().unwrap();
    let stderr = String::from_utf8_lossy(&second.stderr);
    assert!(second.status.success(), "{stderr}");
    assert!(
        stderr.contains(if rebuilt {
            "connected to the running daemon"
        } else {
            "antislop.toml changed"
        }),
        "{stderr}"
    );
    let stdout = String::from_utf8_lossy(&second.stdout);
    assert!(stdout.contains("answer: second"), "{stdout}");
    assert_eq!(
        identity().unwrap()["pid"],
        daemon,
        "the running work kept its daemon"
    );
    assert!(first.wait_with_output().unwrap().status.success());

    // Once the work is done, the next frontend gets the new build/configuration.
    let third = chat(dir, &project, "third");
    assert!(third.contains("answer: third"), "{third}");
    assert_ne!(identity().unwrap()["pid"], daemon);
    common::stop_daemon(&antislop::lean::daemon::Client::at(&state));
}

#[test]
fn a_daemon_whose_state_is_deleted_leaves() {
    let dir = common::tempdir();
    let dir = dir.path();
    let _daemon = common::DaemonStateGuard(dir.join("state"));
    let project = dir.join("project");
    init_project(&project);
    let codex = fake_codex(dir);
    std::fs::write(
        dir.join("antislop.toml"),
        common::fixture_config_toml(&codex, None),
    )
    .unwrap();
    chat(dir, &project, "first");
    let pid = antislop::lean::daemon::Client::at(&dir.join("state"))
        .call(&antislop::lean::daemon::Request::Control(
            antislop::lean::daemon::ControlRequest::Identity,
        ))
        .unwrap()["pid"]
        .as_i64()
        .unwrap() as libc::pid_t;

    let deadline = Instant::now() + Duration::from_secs(120);
    // The daemon is alive and can add a file while its state is being removed.
    while let Err(error) = std::fs::remove_dir_all(dir.join("state")) {
        match error.kind() {
            std::io::ErrorKind::NotFound => break,
            std::io::ErrorKind::DirectoryNotEmpty if Instant::now() < deadline => {}
            _ => panic!("remove the daemon's state: {error}"),
        }
    }
    // SAFETY: signal 0 only asks whether the process exists.
    while unsafe { libc::kill(pid, 0) } == 0 {
        assert!(Instant::now() < deadline, "the daemon lingered");
        std::thread::sleep(Duration::from_millis(100));
    }
}

#[test]
fn a_daemon_whose_socket_is_removed_serves_it_again() {
    let dir = common::tempdir();
    let dir = dir.path();
    let state = dir.join("state");
    let _daemon = common::DaemonStateGuard(state.clone());
    let project = dir.join("project");
    init_project(&project);
    let codex = fake_codex(dir);
    let config = dir.join("antislop.toml");
    std::fs::write(&config, common::fixture_config_toml(&codex, None)).unwrap();
    chat(dir, &project, "first");
    let identity = || {
        antislop::lean::daemon::Client::at(&state).call(&antislop::lean::daemon::Request::Control(
            antislop::lean::daemon::ControlRequest::Identity,
        ))
    };
    let pid = identity().unwrap()["pid"].clone();
    assert_eq!(
        antislop::lean::daemon::state_lock_owner(&state).map(Value::from),
        Some(pid.clone())
    );

    // A cleaned temporary directory removes the endpoint, not the daemon.
    std::fs::remove_file(antislop::lean::daemon::socket(&state)).unwrap();
    let client = antislop::lean::daemon::Client::connect(
        &project,
        &config,
        &state,
        std::path::Path::new(env!("CARGO_BIN_EXE_antislop")),
    )
    .unwrap();
    assert_eq!(identity().unwrap()["pid"], pid, "the same daemon answers");
    common::stop_daemon(&client);
}

#[test]
fn a_dead_daemons_agent_is_ended_before_its_turn_resumes() {
    let dir = common::tempdir();
    let project = dir.path().join("project");
    init_project(&project);
    let state = dir.path().join("state");
    let codex = fake_codex(dir.path());
    let core = Core::open(&state, config(&codex)).unwrap();
    let conversation = core.start(&project).unwrap();
    // As if the daemon died with this CLI still working: it was its own
    // process group, so it outlived the daemon.
    let turn = core
        .store
        .start_turn(&conversation.id, "worker:t1", "codex", 0, None)
        .unwrap();
    let orphan_script = dir.path().join("orphan").join("codex");
    std::fs::create_dir(orphan_script.parent().unwrap()).unwrap();
    std::fs::write(&orphan_script, "#!/bin/sh\nsleep 30\n").unwrap();
    std::fs::set_permissions(
        &orphan_script,
        std::os::unix::fs::PermissionsExt::from_mode(0o755),
    )
    .unwrap();
    let mut orphan = std::os::unix::process::CommandExt::process_group(
        &mut std::process::Command::new(&orphan_script),
        0,
    )
    .spawn()
    .map(common::ChildGuard::new)
    .unwrap();
    core.store.set_turn_pid(&turn.id, orphan.id()).unwrap();
    drop(core);

    let _core = Core::open(&state, config(&codex)).unwrap();
    let deadline = Instant::now() + Duration::from_secs(120);
    while orphan.try_wait().unwrap().is_none() {
        assert!(Instant::now() < deadline, "the orphaned CLI still runs");
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// Kills the daemon serving `dir/state` outright, as a crash would.
fn kill_daemon(dir: &Path) {
    use antislop::lean::daemon::{Client, ControlRequest, Request};

    let daemon = Client::at(&dir.join("state"))
        .call(&Request::Control(ControlRequest::Identity))
        .unwrap()["pid"]
        .as_i64()
        .unwrap() as libc::pid_t;
    // SAFETY: kills the test's own daemon.
    unsafe { libc::kill(daemon, libc::SIGKILL) };
}

#[test]
fn a_frontend_outlives_a_daemon_killed_mid_turn() {
    let dir = common::tempdir();
    let dir = dir.path();
    let _daemon = common::DaemonStateGuard(dir.join("state"));
    let project = dir.join("project");
    init_project(&project);
    let codex = fake_codex(dir);
    std::fs::write(
        dir.join("antislop.toml"),
        common::fixture_config_toml(&codex, None),
    )
    .unwrap();
    common::runtime_environment(&project);
    common::assert_test_socket(std::path::Path::new("../state"), &project);
    let frontend = std::process::Command::new(env!("CARGO_BIN_EXE_antislop"))
        .current_dir(&project)
        .arg("chat")
        .arg("--config")
        .arg(dir.join("antislop.toml").canonicalize().unwrap())
        .arg("--state")
        .arg("../state")
        .arg("sleepy question")
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .map(common::ChildGuard::new)
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(120);
    while !std::fs::read_to_string(dir.join("calls.log"))
        .unwrap_or_default()
        .contains("sleepy question")
    {
        assert!(Instant::now() < deadline, "the orchestrator never started");
        std::thread::sleep(Duration::from_millis(20));
    }
    kill_daemon(dir);

    // The daemon the frontend restarts holds the interrupted turn paused, so
    // the configuration can change first; the frontend reports that and ends.
    let output = frontend.wait_with_output().unwrap();
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(output.status.success(), "{output:?}");
    assert!(
        stdout.contains("paused so you can change the configuration"),
        "{stdout}"
    );
    let calls = std::fs::read_to_string(dir.join("calls.log")).unwrap();
    assert_eq!(calls.matches("sleepy question").count(), 1, "{calls}");

    let client = antislop::lean::daemon::Client::at(&dir.join("state"));
    let conversation = client
        .call(&antislop::lean::daemon::Request::Control(
            antislop::lean::daemon::ControlRequest::Conversations,
        ))
        .unwrap()[0]["id"]
        .as_str()
        .unwrap()
        .to_owned();
    client
        .call(&antislop::lean::daemon::Request::Conversation(
            antislop::lean::daemon::ConversationRequest::Pause {
                conversation,
                paused: false,
            },
        ))
        .unwrap();
    common::wait_until("the continued turn never ran again", || {
        std::fs::read_to_string(dir.join("calls.log"))
            .unwrap_or_default()
            .matches("sleepy question")
            .count()
            == 2
    });
}

/// The runtime's new card-feedback shape — bounded effect text plus the
/// explicit `effect_cut` flag, and a coverage preview with bounded unknown
/// ids and an omitted count — written through the task row and announced as
/// a `task` event, then read back: nothing the runtime stored changes on
/// the way through SQLite, and the whole verdict keeps every id intact.
#[test]
fn new_card_feedback_payloads_survive_storage_and_events() {
    use antislop::lean::{store::Store, tasks};

    let dir = common::tempdir();
    let store = Store::open(&dir.path().join("core.db")).unwrap();
    let conversation = store.create_conversation("proj").unwrap();
    let specs = [
        json!({"id": "t1", "title": "x", "acceptance_criteria":[{"id":"C1","text":"The task goal is verified"}],"goal": "g",
        "change_kind": "code", "kind": "implementation", "reviewer": {"summary": "f"}}),
    ];
    let mut task = store.add_plan(&conversation.id, &specs).unwrap().remove(0);

    let obligations = vec![("R1".to_owned(), "risk".to_owned())];
    let mut coverage = Map::new();
    coverage.insert("R1".into(), json!({"status": "ok", "note": "checked"}));
    for id in ["W1", "W2", "W3"] {
        coverage.insert(id.into(), json!({"status": "ok", "note": "n"}));
    }
    let enormous = format!("X{}", "y".repeat(500));
    coverage.insert(enormous.clone(), json!({"status": "ok", "note": "n"}));
    let verdict = tasks::Verdict {
        resolved: Vec::new(),
        resolution_evidence: Default::default(),
        approved: true,
        findings: vec![],
        coverage,
    };
    let full = serde_json::to_value(&verdict).unwrap();

    // A diff stat longer than the effect budget: the stored text is cut on
    // whole clusters and the flag records that the runtime cut it.
    let files: Vec<String> = (0..40).map(|i| format!("src/m{i}.rs")).collect();
    let stat = format!("{} files changed, 500 insertions(+)", "z".repeat(260));
    let (effect, effect_cut) = tasks::effect(&stat, &files);
    assert!(effect.len() <= tasks::EFFECT_LIMIT, "{}", effect.len());
    assert!(effect_cut);
    let (card_effect, card_cut) = tasks::effect_keys(&Some((effect.clone(), effect_cut)));

    task.round = 2;
    task.feedback = Some(json!({
        "round": 2,
        "effect": card_effect,
        "effect_cut": card_cut,
        "coverage": tasks::coverage(&verdict, &obligations),
    }));
    task.verdict = Some(full);
    store.update_task(&task).unwrap();
    store
        .append_event(
            &conversation.id,
            None,
            Some(&task.plan_id),
            "task",
            &json!({"id": "t1", "task": task.id, "status": task.status,
                    "round": task.round, "reason": null,
                    "feedback": task.feedback}),
        )
        .unwrap();

    let feedback = task.feedback.clone().unwrap();
    let stored = store.task_by_id(&task.id).unwrap().expect("task stored");
    assert_eq!(stored.feedback, task.feedback);
    let event = store
        .events_since(&conversation.id, 0, 10)
        .unwrap()
        .into_iter()
        .rev()
        .find(|event| event.kind == "task")
        .expect("task event");
    assert_eq!(event.payload["feedback"], feedback);

    assert_eq!(feedback["effect"], effect);
    assert_eq!(feedback["effect_cut"], json!(true));
    assert!(feedback["effect"].as_str().unwrap().ends_with('…'));
    // Unknown ids: all four shown (fewer than the limit), each within the
    // preview's byte budget, the enormous one kept whole in the verdict.
    let shown = feedback["coverage"]["unknown"].as_array().unwrap();
    assert_eq!(shown.len(), 4);
    assert_eq!(feedback["coverage"]["unknown_more"], 0);
    assert!(
        shown
            .iter()
            .all(|id| id.as_str().unwrap().len() <= tasks::UNKNOWN_ID_BYTES)
    );
    assert!(
        shown.iter().any(|id| id.as_str().unwrap().ends_with('…')),
        "the oversized id is cut, not dropped"
    );
    assert_eq!(feedback["coverage"]["total"], 1);
    assert_eq!(feedback["coverage"]["ok"], 1);
    let stored_verdict = stored.verdict.expect("verdict stored");
    assert!(
        stored_verdict["coverage"]
            .as_object()
            .unwrap()
            .contains_key(&enormous),
        "the full verdict still holds the whole id"
    );

    // Older feedback stays readable: a row without the new keys round-trips
    // unchanged and the round contract never reads a cut from the text.
    let mut old = task.clone();
    old.round = 3;
    old.feedback = Some(json!({"round": 3, "effect": "done…", "coverage": {"total": 0}}));
    store.update_task(&old).unwrap();
    let restored = store.task_by_id(&task.id).unwrap().expect("task");
    assert_eq!(restored.feedback, old.feedback);
    assert_eq!(
        restored.feedback.as_ref().unwrap()["effect_cut"],
        Value::Null
    );
    assert!(!tasks::feedback_is_current(&restored.feedback.unwrap(), 2));
}

#[test]
fn missing_configuration_reports_project_and_global_candidates() {
    let root = common::tempdir();
    let project = root.path().join("project");
    let global = root.path().join("user-config");
    init_project(&project);
    let output = std::process::Command::new(env!("CARGO_BIN_EXE_antislop"))
        .current_dir(&project)
        .env("ANTISLOP_CONFIG_DIR", &global)
        .args(["chat", "hello"])
        .output()
        .unwrap();
    assert!(!output.status.success());
    let error = String::from_utf8(output.stderr).unwrap();
    assert!(error.contains("no configuration at"), "{error}");
    for candidate in [project.join("antislop.toml"), global.join("antislop.toml")] {
        assert!(error.contains(candidate.to_str().unwrap()), "{error}");
    }
    assert!(!global.exists());
    assert!(!project.join(".antislop").exists());
}

#[test]
fn configuration_snapshots_survive_live_replacement() {
    let dir = common::tempdir();
    let codex = fake_codex(dir.path());
    let initial = config(&codex);
    let core = Core::open(&dir.path().join(".antislop"), initial.clone()).unwrap();
    let in_flight = core.config_snapshot();
    let mut updated = initial.clone();

    updated.orchestrator.profile = "review".into();
    core.replace_config(updated.clone());
    assert_eq!(*in_flight, initial);
    assert_eq!(*core.config_snapshot(), updated);
}

#[test]
fn next_turn_uses_live_profile_while_running_turn_keeps_its_profile() {
    let dir = common::tempdir();
    init_project(dir.path());
    let codex = fake_codex(dir.path());
    let initial = config(&codex);
    let core = Core::open(&dir.path().join(".antislop"), initial.clone()).unwrap();
    let conversation = core.start(dir.path()).unwrap();
    core.send(&conversation.id, "sleepy").unwrap();
    let log = dir.path().join("calls.log");
    let deadline = Instant::now() + Duration::from_secs(120);
    while !std::fs::read_to_string(&log).is_ok_and(|text| text.ends_with("\n---\n")) {
        assert!(Instant::now() < deadline);
        std::thread::sleep(Duration::from_millis(20));
    }
    let running = std::fs::read_to_string(&log).unwrap();
    let mut updated = initial;
    updated.profiles.get_mut("agent").unwrap().model = Some("live-model".into());
    updated.profiles.get_mut("agent").unwrap().effort = antislop::config::Effort::Low;

    assert!(!core.is_idle(&conversation.id));
    core.replace_config(updated);
    wait_idle(&core, &conversation.id);
    let completed = std::fs::read_to_string(&log).unwrap();
    assert_eq!(
        completed, running,
        "configuration update restarted the active turn"
    );
    assert!(!completed.contains("live-model"));
    core.send(&conversation.id, "next request").unwrap();
    wait_idle(&core, &conversation.id);
    let calls = std::fs::read_to_string(log).unwrap();
    assert!(calls.contains("live-model"));
    assert!(calls.contains("model_reasoning_effort=\"low\""));
    assert!(calls.starts_with(&running));

    // The spec signature (profile, provider, binary, args, model and effort,
    // hashed by `rounds::spec_signature`) differs across the change, and the
    // next launch starts a fresh session: the pre-change session id must not
    // be resumed, so the live model actually takes effect.
    let calls: Vec<&str> = calls
        .split("\n---\n")
        .filter(|call| !call.is_empty())
        .collect();
    let signatures: Vec<String> = core
        .store
        .events_since(&conversation.id, 0, 100)
        .unwrap()
        .into_iter()
        .filter(|event| event.kind == "turn_started")
        .map(|event| {
            event.payload["execution_signature"]
                .as_str()
                .expect("turn records its execution signature")
                .to_owned()
        })
        .collect();
    assert_eq!(signatures.len(), 2, "one signature per turn");
    assert_ne!(
        signatures[0], signatures[1],
        "the changed model/effort must change the execution signature so the native session is not reused"
    );
    let last = calls.last().copied().expect("second turn launched");
    assert!(
        !last.contains("resume"),
        "a changed profile must not resume the old session: {last}"
    );
}

#[test]
fn process_failure_does_not_persist_credentials_from_cli_files() {
    let dir = common::tempdir();
    let project = dir.path().join("project");
    init_project(&project);
    let script = fake_codex(dir.path());
    let source = std::fs::read_to_string(&script).unwrap().replace(
        "login required",
        "login required https://user:file-only-secret@host/encoded-token",
    );
    std::fs::write(&script, source).unwrap();
    let core = Core::open(&dir.path().join("state"), config(&script)).unwrap();
    let conversation = core.start(&project).unwrap();
    core.send(&conversation.id, "fail please").unwrap();
    wait_idle(&core, &conversation.id);
    let turn = core
        .store
        .last_turn(&conversation.id, "orchestrator")
        .unwrap()
        .unwrap();
    assert_eq!(turn.status, TurnStatus::Failed);
    let stored = turn.error.unwrap();
    assert!(stored.contains("codex exited"), "{stored}");
    assert!(stored.contains("login required"), "{stored}");
    assert!(stored.contains("[REDACTED]"), "{stored}");
    assert!(!stored.contains("file-only-secret"));
    let events =
        serde_json::to_string(&core.store.events_since(&conversation.id, 0, 500).unwrap()).unwrap();
    assert!(!events.contains("file-only-secret"));
    assert!(!events.contains("encoded-token"));
}

#[test]
fn the_orchestrator_restarts_without_a_plan_and_preserves_history() {
    let dir = common::tempdir();
    init_project(dir.path());
    let core = Core::open(
        &dir.path().join("state"),
        config(&comment_codex(dir.path())),
    )
    .unwrap();
    let conversation = core.start(dir.path()).unwrap();
    core.send(&conversation.id, "Original request").unwrap();
    wait_idle(&core, &conversation.id);
    let first = core
        .store
        .last_turn(&conversation.id, "orchestrator")
        .unwrap()
        .unwrap();
    core.send(&conversation.id, "slow-comment").unwrap();
    let deadline = Instant::now() + Duration::from_secs(120);
    loop {
        let turn = core
            .store
            .last_turn(&conversation.id, "orchestrator")
            .unwrap()
            .unwrap();
        if turn.id != first.id && turn.status == TurnStatus::Running {
            break;
        }
        assert!(Instant::now() < deadline, "second turn did not start");
        std::thread::sleep(Duration::from_millis(10));
    }
    core.restart_orchestrator(&conversation.id).unwrap();
    wait_idle(&core, &conversation.id);
    let restarted = core
        .store
        .last_turn(&conversation.id, "orchestrator")
        .unwrap()
        .unwrap();
    assert_eq!(restarted.status, TurnStatus::Done);
    assert!(first.session_id.is_some());
    assert_eq!(restarted.session_id, first.session_id);
    assert!(core.store.latest_plan(&conversation.id).unwrap().is_empty());
    let calls = std::fs::read_to_string(dir.path().join("comment-calls.log")).unwrap();
    let last = calls.rsplit("---").nth(1).unwrap();
    assert!(!last.contains("fresh session"));
    let launches = std::fs::read_to_string(dir.path().join("comment-argv.jsonl")).unwrap();
    let args: Vec<String> = serde_json::from_str(launches.lines().last().unwrap()).unwrap();
    assert_eq!(args.first().map(String::as_str), Some("exec"));
    assert!(
        args.iter().any(|arg| arg == "resume" || arg == "--resume"),
        "{args:?}"
    );
    core.restart_orchestrator(&conversation.id).unwrap();
    wait_idle(&core, &conversation.id);
    assert_eq!(
        core.store
            .last_turn(&conversation.id, "orchestrator")
            .unwrap()
            .unwrap()
            .status,
        TurnStatus::Done
    );
}

#[test]
fn runtime_activation_checks_environment_drains_work_and_confirms_the_successor() {
    use antislop::lean::daemon::{
        Client, ControlRequest, ConversationRequest, HistoryRequest, Request,
    };
    let directory = common::tempdir();
    let dir = directory.path().canonicalize().unwrap();
    let project = dir.join("project");
    init_project(&project);
    let codex = fake_codex(&dir);
    let unique_cli = dir.join("activation-codex");
    std::fs::rename(&codex, &unique_cli).unwrap();
    std::fs::rename(
        codex.with_file_name("codex.shim.py"),
        unique_cli.with_file_name("activation-codex.shim.py"),
    )
    .unwrap();
    let config = dir.join("antislop.toml");
    std::fs::write(
        &config,
        common::fixture_config_toml(std::path::Path::new("activation-codex"), None),
    )
    .unwrap();
    let state = dir.join("state");
    common::runtime_environment(&project);
    common::assert_test_socket(std::path::Path::new("../state"), &project);
    let executable = std::path::Path::new(env!("CARGO_BIN_EXE_antislop"));
    antislop::lean::daemon::private_directory(&state).unwrap();
    let mut daemon = std::process::Command::new(executable)
        .arg("__core")
        .arg(&project)
        .arg(&config)
        .arg(&state)
        .env("PATH", "/usr/bin:/bin:/usr/sbin:/sbin")
        .current_dir(&project)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::fs::File::create(dir.join("daemon-test.log")).unwrap())
        .spawn()
        .map(common::ChildGuard::new)
        .unwrap();
    let client = Client::at(&state);
    let identity = || client.call(&Request::Control(ControlRequest::Identity));
    let wait_for = |predicate: &dyn Fn(&Value) -> bool| {
        let deadline = Instant::now() + Duration::from_secs(120);
        loop {
            if let Ok(value) = identity()
                && predicate(&value)
            {
                break value;
            }
            assert!(
                Instant::now() < deadline,
                "daemon condition timed out: {:?}; {}",
                identity(),
                std::fs::read_to_string(dir.join("daemon-test.log")).unwrap()
            );
            std::thread::sleep(Duration::from_millis(20));
        }
    };
    let original = wait_for(&|_| true);
    assert!(
        original["capabilities"]
            .as_array()
            .unwrap()
            .iter()
            .any(|cap| cap == "runtime_activation_async_v1")
    );
    assert!(
        original["launch_error"]
            .as_str()
            .unwrap()
            .contains("activation-codex")
    );
    let conversation = client
        .call(&Request::Control(ControlRequest::Start))
        .unwrap()["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let successor = dir.join("antislop-successor");
    std::fs::copy(executable, &successor).unwrap();
    let target = antislop::lean::daemon::build_identity(&successor).unwrap();
    let request = |path| {
        Request::Control(ControlRequest::ActivateRuntime {
            request_id: None,
            executable: successor.to_string_lossy().into_owned(),
            path,
            conversation: Some(conversation.clone()),
            task: None,
        })
    };
    let operation = client.call(&request(None)).unwrap();
    assert_eq!(operation["state"], "validating");
    let deadline = Instant::now() + Duration::from_secs(120);
    let failed = loop {
        let result = client
            .call(&Request::Control(ControlRequest::RuntimeActivationStatus))
            .unwrap();
        if result["state"] == "failed" {
            break result;
        }
        assert!(Instant::now() < deadline, "{result}");
        std::thread::sleep(Duration::from_millis(20));
    };
    assert_eq!(identity().unwrap()["build"], original["build"]);
    assert!(
        failed["error"]
            .as_str()
            .unwrap()
            .contains("activation-codex")
    );
    let launch_path = format!("{}:{}", dir.display(), std::env::var("PATH").unwrap());
    assert_eq!(
        client.call(&request(Some(launch_path.clone()))).unwrap()["state"],
        "validating"
    );
    let applied = wait_for(&|v| v["build"] == target && v["launch_error"].is_null());
    assert_eq!(
        applied["pid"], original["pid"],
        "handoff replaces this process without a helper service"
    );
    assert!(
        applied["launch_path"]
            .as_str()
            .unwrap()
            .contains(dir.to_str().unwrap())
    );
    assert_eq!(
        client
            .call(&Request::Control(ControlRequest::RuntimeActivationStatus))
            .unwrap()["state"],
        "applied"
    );

    std::fs::write(dir.join("hold-agent"), "hold").unwrap();
    let release = common::ReleaseOnDrop(dir.join("release-agent"));
    client
        .call(&Request::Conversation(ConversationRequest::Send {
            conversation: conversation.clone(),
            operation_id: None,
            text: "sleepy: keep this turn".into(),
            to: None,
            images: vec![],
        }))
        .unwrap();
    wait_for(&|v| v["busy"] == true);
    common::wait_until("the active turn never entered the fixture gate", || {
        dir.join("agent-entered").exists()
    });
    let second = dir.join("antislop-successor-2");
    std::fs::copy(executable, &second).unwrap();
    let second_build = antislop::lean::daemon::build_identity(&second).unwrap();
    let request = Request::Control(ControlRequest::ActivateRuntime {
        request_id: None,
        executable: second.to_string_lossy().into_owned(),
        path: Some(launch_path),
        conversation: Some(conversation.clone()),
        task: None,
    });
    assert_eq!(client.call(&request).unwrap()["state"], "validating");
    assert_eq!(
        identity().unwrap()["build"],
        target,
        "active turn must finish before handoff"
    );
    let accepted = client
        .call(&Request::Conversation(ConversationRequest::Send {
            conversation: conversation.clone(),
            operation_id: None,
            text: "new work accepted while validation runs".into(),
            to: None,
            images: vec![],
        }))
        .unwrap();
    assert!(!accepted.is_null());
    client
        .call(&Request::Conversation(ConversationRequest::Pause {
            conversation: conversation.clone(),
            paused: true,
        }))
        .unwrap();
    client
        .call(&Request::Conversation(ConversationRequest::Pause {
            conversation: conversation.clone(),
            paused: false,
        }))
        .unwrap();
    drop(release);
    wait_for(&|v| v["build"] == second_build && v["busy"] == false);
    let events = client
        .call(&Request::History(HistoryRequest::Events {
            conversation: conversation.clone(),
            after: 0,
            wait_ms: 0,
        }))
        .unwrap();
    assert!(
        events["events"]
            .as_array()
            .unwrap()
            .iter()
            .any(|e| e["kind"] == "turn_finished" && e["payload"]["status"] == "done"),
        "{events}"
    );
    assert!(!state.join("runtime-activation.pending.json").exists());
    assert!(Client::stop(&state, false).unwrap());
    assert!(daemon.wait().unwrap().success());
    std::fs::remove_file(&config).unwrap();
    let offline = std::process::Command::new(executable)
        .args(["activate", "--status", "--state"])
        .arg(&state)
        .current_dir(&project)
        .output()
        .unwrap();
    assert!(offline.status.success(), "{offline:?}");
    assert_eq!(
        serde_json::from_slice::<Value>(&offline.stdout).unwrap()["state"],
        "applied"
    );
}

#[test]
fn retained_store_queries_remain_publicly_callable() {
    use antislop::lean::store::Store;

    // Compile the public boundary without promoting all historical SQL details
    // to new semantic contracts. Use the existing external fixture owner.
    let targets = Store::pending_mail_targets;
    let answer = Store::turn_final_answer;
    let plans = Store::pending_mail_plans;
    let count = Store::count_since_user;
    let ran = Store::last_plan_that_ran;
    let approved = Store::last_plan_with_approvals;
    let dir = common::tempdir();
    let store = Store::open(&dir.path().join("api.db")).unwrap();
    assert!(targets(&store, "absent").unwrap().is_empty());
    assert_eq!(answer(&store, "absent", "absent").unwrap(), None);
    assert!(plans(&store).unwrap().is_empty());
    assert_eq!(count(&store, "absent", "orchestrator").unwrap(), 0);
    assert!(ran(&store, "absent", "except").unwrap().is_none());
    assert!(approved(&store, "absent", None).unwrap().is_empty());
}

#[test]
fn single_agent_serializes_conversations_before_starting_another_cli_turn() {
    let dir = common::tempdir();
    let project = dir.path().join("project");
    init_project(&project);
    let codex = fake_codex(dir.path());
    let source = std::fs::read_to_string(&codex).unwrap();
    let probe = format!(
        "if mkdir '{0}/active-agent' 2>/dev/null; then\n  trap \"rmdir '{0}/active-agent'\" EXIT\nelse\n  touch '{0}/overlap'\nfi\n",
        dir.path().display()
    );
    assert!(source.contains("for last; do :; done"));
    std::fs::write(
        &codex,
        source.replace("for last; do :; done", &(probe + "for last; do :; done")),
    )
    .unwrap();
    let mut config = config(&codex);
    config.policy.single_agent = true;
    let core = Core::open(&dir.path().join("state"), config).unwrap();
    let first = core.start(&project).unwrap();
    let second = core.start(&project).unwrap();
    std::fs::write(dir.path().join("hold-agent"), "hold").unwrap();
    let release = common::ReleaseOnDrop(dir.path().join("release-agent"));
    core.send(&first.id, "sleepy").unwrap();
    common::wait_until("first agent started", || {
        dir.path().join("agent-entered").exists()
    });
    core.send(&second.id, "fast").unwrap();
    common::wait_until("second conversation registered its turn", || {
        core.sessions(&second.id)
            .unwrap()
            .iter()
            .any(|turn| turn.status == "running")
    });
    std::thread::sleep(Duration::from_secs(1));
    assert!(!dir.path().join("overlap").exists());
    assert_eq!(
        std::fs::read_to_string(dir.path().join("calls.log"))
            .unwrap()
            .matches("\n---\n")
            .count(),
        1
    );
    std::fs::write(&release.0, "continue").unwrap();
    wait_idle(&core, &first.id);
    wait_idle(&core, &second.id);
    assert!(!dir.path().join("overlap").exists());
    assert!(
        core.sessions(&second.id)
            .unwrap()
            .iter()
            .all(|turn| turn.status == "done")
    );
}

fn record_fake_cli(dir: &Path, name: &str, body: &str) -> Child {
    use std::os::unix::{fs::PermissionsExt, process::CommandExt};

    let script = dir.join(name);
    std::fs::write(&script, format!("#!/bin/sh\n{body}")).unwrap();
    std::fs::set_permissions(&script, PermissionsExt::from_mode(0o755)).unwrap();
    let child = Command::new(&script)
        .current_dir(dir)
        .process_group(0)
        .spawn()
        .unwrap();
    Connection::open(dir.join("state/core.db"))
        .unwrap()
        .execute(
            "INSERT INTO native_processes(pid,started_ms,provider)
             VALUES(?1,CAST(unixepoch('subsec')*1000 AS INTEGER),'codex')",
            [child.id()],
        )
        .unwrap();
    child
}

fn force_stop_cli(dir: &Path) {
    let forced = Command::new(env!("CARGO_BIN_EXE_antislop"))
        .current_dir(dir)
        .args(["stop", "--state", "state", "--force"])
        .output()
        .unwrap();
    assert!(forced.status.success(), "{forced:?}");
}

struct ProcessGroups(Vec<Child>);

impl Drop for ProcessGroups {
    fn drop(&mut self) {
        for child in &mut self.0 {
            unsafe { libc::kill(-(child.id() as i32), libc::SIGKILL) };
            let _ = child.wait();
        }
    }
}

#[test]
fn force_stop_ends_stubborn_clis_within_the_client_limit() {
    let dir = common::tempdir();
    let dir = dir.path();
    let _daemon = common::DaemonStateGuard(dir.join("state"));
    let project = dir.join("project");
    init_project(&project);
    let config = common::fixture_config_toml(&fake_codex(dir), None);
    std::fs::write(dir.join("antislop.toml"), config).unwrap();
    assert!(chat(dir, &project, "first").contains("answer: first"));
    let mut clis = ProcessGroups(Vec::new());
    for n in 0..5 {
        let body = format!("trap '' TERM\nsleep 600 &\ntouch ready-{n}\nwait\n");
        let cli = record_fake_cli(dir, &format!("codex-stubborn-{n}"), &body);
        clis.0.push(cli);
        common::wait_until("the CLI did not start", || {
            dir.join(format!("ready-{n}")).exists()
        });
    }
    force_stop_cli(dir);
    for cli in &mut clis.0 {
        common::wait_until("a CLI or its child outlived the forced stop", || {
            cli.try_wait().unwrap().is_some() && unsafe { libc::kill(-(cli.id() as i32), 0) } != 0
        });
    }
}

#[test]
fn force_stop_preserves_terminal_and_paused_work() {
    use antislop::lean::{
        daemon::{Client, ControlRequest, ConversationRequest, Request},
        store::Store,
    };

    let dir = common::tempdir();
    let dir = dir.path();
    let _daemon = common::DaemonStateGuard(dir.join("state"));
    let project = dir.join("project");
    init_project(&project);
    let codex = fake_codex(dir);
    std::fs::write(
        dir.join("antislop.toml"),
        common::fixture_config_toml(&codex, None),
    )
    .unwrap();
    assert!(chat(dir, &project, "first").contains("answer: first"));
    let client = Client::at(&dir.join("state"));
    let conversation = client
        .call(&Request::Control(ControlRequest::Conversations))
        .unwrap()[0]["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let store = Store::open(&dir.join("state/core.db")).unwrap();
    let completed = store
        .last_turn(&conversation, "orchestrator")
        .unwrap()
        .unwrap();
    let other = store
        .create_conversation(project.to_str().unwrap())
        .unwrap()
        .id;
    store.set_paused(&other, true).unwrap();
    let cancelled = store
        .start_turn(&other, "orchestrator", "codex", 0, None)
        .unwrap();
    store
        .finish_turn(&cancelled.id, TurnStatus::Cancelled, Some("explicit"))
        .unwrap();

    let mut idle = record_fake_cli(dir, "codex-idle", "sleep 60\n");

    client
        .call(&Request::Conversation(ConversationRequest::Send {
            conversation: conversation.clone(),
            operation_id: None,
            text: "sleepy".into(),
            to: None,
            images: vec![],
        }))
        .unwrap();
    common::wait_until("the turn did not start", || {
        store
            .sessions(&conversation)
            .unwrap()
            .iter()
            .any(|turn| turn.status == "running" && turn.pid.is_some())
    });
    force_stop_cli(dir);
    common::wait_until("the idle CLI outlived the forced stop", || {
        idle.try_wait().unwrap().is_some()
    });
    drop(store);

    let turns = || {
        let store = Store::open(&dir.join("state/core.db")).unwrap();
        (
            store.sessions(&conversation).unwrap().len(),
            store.sessions(&other).unwrap().len(),
        )
    };
    let stopped = turns();
    for _ in 0..2 {
        let core = Core::open_with(&dir.join("state"), config(&codex), Startup::Hold).unwrap();
        std::thread::sleep(Duration::from_millis(300));
        assert!(core.store.paused(&conversation).unwrap());
        assert!(core.store.paused(&other).unwrap());
        assert!(
            core.store
                .pending_interruption_claims(&other)
                .unwrap()
                .is_empty()
        );
        for settled in [&completed.id, &cancelled.id] {
            assert!(
                core.store
                    .interruption_claim_for_turn(settled)
                    .unwrap()
                    .is_none()
            );
        }
        assert_eq!(
            core.store
                .pending_interruption_claims(&conversation)
                .unwrap()
                .len(),
            1
        );
        drop(core);
        assert_eq!(turns(), stopped);
    }
}

#[test]
fn interrupted_workflow_claims_keep_their_assignments() {
    use antislop::{
        Error,
        lean::store::{PlanRevision, WorkflowAssignment},
    };

    let dir = common::tempdir();
    let project = dir.path().join("project");
    init_project(&project);
    let state = dir.path().join("state");
    let codex = fake_codex(dir.path());
    let core = Core::open(&state, config(&codex)).unwrap();
    let conversation = core.start(&project).unwrap();
    let plan_id = core
        .store
        .add_plan(&conversation.id, &[json!({"id":"t1","title":"T","goal":"G","kind":"analysis","change_kind":"none","acceptance_criteria":[{"id":"C1","text":"ok"}]})])
        .unwrap()[0]
        .plan_id
        .clone();
    let revision = PlanRevision {
        scope: None,
        plan: plan_id.clone(),
        base_revision: 0,
        reason: "r".into(),
        tasks: vec![],
        retire: vec![],
        replacements: Default::default(),
        redo: vec![],
        finding_actions: vec![],
    };
    let (request, _) = core
        .store
        .reserve_revision_job(&conversation.id, "fence-key", &revision)
        .unwrap();
    let assignment = |kind: &str, id: &str, payload: String| WorkflowAssignment {
        owner_kind: kind.into(),
        owner_id: id.into(),
        payload: Some(payload),
        request_key: (kind == "revision_job").then(|| "fence-key".into()),
        binding: (kind == "audit").then(|| "audit-binding".into()),
    };
    let proposal = core
        .store
        .start_turn_with_assignment(
            &conversation.id,
            "plan-reviewer",
            "codex",
            0,
            Some(&plan_id),
            Some(assignment("proposal", &plan_id, "proposal-input".into())),
            None,
        )
        .unwrap();
    let revision_turn = core
        .store
        .start_turn_with_assignment(
            &conversation.id,
            "plan-reviewer",
            "codex",
            0,
            Some(&plan_id),
            Some(assignment(
                "revision_job",
                &request,
                serde_json::to_string(&revision).unwrap(),
            )),
            None,
        )
        .unwrap();
    let audit = core
        .store
        .start_turn_with_assignment(
            &conversation.id,
            "auditor",
            "codex",
            0,
            Some(&plan_id),
            Some(assignment("audit", &plan_id, "audit-input".into())),
            None,
        )
        .unwrap();

    core.store.interrupt_running_turns().unwrap();
    core.store.interrupt_revision_jobs().unwrap();
    assert!(
        core.store
            .plan(&plan_id)
            .unwrap()
            .iter()
            .all(|task| task.status == "proposed")
    );
    let proposal_claim = core
        .store
        .pending_workflow_interruption("proposal", &plan_id)
        .unwrap()
        .unwrap();
    assert_eq!(proposal_claim.payload.as_deref(), Some("proposal-input"));
    assert_eq!(
        proposal_claim.origin_turn_id.as_deref(),
        Some(proposal.id.as_str())
    );
    let revision_claim = core
        .store
        .pending_workflow_interruption("revision_job", &request)
        .unwrap()
        .unwrap();
    assert_eq!(revision_claim.request_key.as_deref(), Some("fence-key"));
    assert_eq!(
        revision_claim.origin_turn_id.as_deref(),
        Some(revision_turn.id.as_str())
    );
    let audit_claim = core
        .store
        .pending_workflow_interruption("audit", &plan_id)
        .unwrap()
        .unwrap();
    assert_eq!(audit_claim.binding.as_deref(), Some("audit-binding"));
    assert_eq!(
        audit_claim.origin_turn_id.as_deref(),
        Some(audit.id.as_str())
    );

    for turn in [&proposal, &revision_turn, &audit] {
        core.store
            .finish_turn(&turn.id, TurnStatus::Done, None)
            .unwrap();
        assert_eq!(
            core.store
                .last_turn(&conversation.id, &turn.role)
                .unwrap()
                .unwrap()
                .status,
            TurnStatus::Interrupted
        );
    }
    core.store.finish_revision_job(&request, &Ok(())).unwrap();
    core.store
        .finish_revision_job(&request, &Err(Error::Invalid("late".into())))
        .unwrap();
    let receipt = core.store.revision_job(&request).unwrap();
    assert_eq!(receipt["state"], "interrupted");
    let (request_key, submitted) = core.store.retained_revision(&request).unwrap();
    assert_eq!(request_key, "fence-key");
    assert_eq!(submitted.reason, "r");
    let events = core.store.events_since(&conversation.id, 0, 1000).unwrap();
    assert!(!events.iter().any(|event| {
        (event.kind == "plan_review" && event.payload["approved"] == false)
            || event.kind == "plan_rejected"
            || event.kind == "audit"
    }));
    assert!(
        !core
            .store
            .messages_after(&conversation.id, 0)
            .unwrap()
            .iter()
            .any(|message| message.text.contains("Plan revision interrupted"))
    );
}

struct ScriptedDaemon {
    _daemon: common::DaemonStateGuard,
    _directory: common::TestDir,
    root: PathBuf,
    state: PathBuf,
}

impl ScriptedDaemon {
    fn new(turn: &str) -> Self {
        use std::os::unix::fs::PermissionsExt;

        let directory = common::tempdir();
        let root = directory.path().canonicalize().unwrap();
        let state = root.join("state");
        antislop::lean::daemon::private_directory(&state).unwrap();
        init_project(&root.join("project"));
        let codex = root.join("barrier-codex");
        let prelude = format!(
            r#"#!/usr/bin/env python3
import json, os, sys, time
root = {root:?}
argv = sys.argv[1:]
prompt = argv[-1] if argv else ""
with open(os.path.join(root, "launches.jsonl"), "a") as fh:
    fh.write(json.dumps({{"argv": argv, "prompt": prompt}}) + "\n")
    fh.flush()
hold = os.path.join(root, "hold")

def barrier():
    if os.path.exists(hold):
        tag = open(hold).read().strip()
        if tag:
            open(os.path.join(root, "entered-" + tag), "w").write("entered\n")
            while os.path.exists(hold) and open(hold).read().strip() == tag:
                time.sleep(0.01)

def reply(thread, answer):
    print(json.dumps({{"type": "thread.started", "thread_id": thread}}), flush=True)
    print(json.dumps({{"type": "item.completed", "item": {{"type": "agent_message", "text": answer}}}}), flush=True)
    print(json.dumps({{"type": "turn.completed", "usage": {{"input_tokens": 1, "output_tokens": 1}}}}), flush=True)
"#,
            root = root.to_string_lossy(),
        );
        std::fs::write(&codex, prelude + turn).unwrap();
        std::fs::set_permissions(&codex, PermissionsExt::from_mode(0o755)).unwrap();
        common::interactive(&codex);
        std::fs::write(
            root.join("antislop.toml"),
            common::fixture_config_toml(&codex, None),
        )
        .unwrap();
        Self {
            _daemon: common::DaemonStateGuard(state.clone()),
            _directory: directory,
            root,
            state,
        }
    }

    fn start(&self) -> common::ChildGuard {
        use antislop::lean::daemon::{Client, ControlRequest, Request};
        use std::process::{Command, Stdio};

        let _ = std::fs::remove_file(self.state.join("stopped"));
        let project = self.root.join("project");
        let mut command = Command::new(env!("CARGO_BIN_EXE_antislop"));
        command
            .arg("__core")
            .arg(&project)
            .arg(self.root.join("antislop.toml"))
            .arg(&self.state)
            .current_dir(&project)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        let guard = common::ChildGuard::new(command.spawn().unwrap());
        let client = Client::at(&self.state);
        common::wait_until("daemon did not become ready", || {
            client
                .call(&Request::Control(ControlRequest::Identity))
                .is_ok()
        });
        guard
    }

    fn force_stop(&self, mut guard: common::ChildGuard) {
        use std::process::Command;

        let output = Command::new(env!("CARGO_BIN_EXE_antislop"))
            .current_dir(&self.root)
            .args(["stop", "--state", self.state.to_str().unwrap(), "--force"])
            .output()
            .unwrap();
        assert!(output.status.success(), "{output:?}");
        common::wait_until("daemon did not exit after force stop", || {
            guard.try_wait().unwrap().is_some()
        });
    }

    fn hold(&self, tag: &str) {
        std::fs::write(self.root.join("hold"), tag).unwrap();
    }

    fn release(&self) {
        let _ = std::fs::remove_file(self.root.join("hold"));
    }

    fn launches(&self) -> Vec<Value> {
        match std::fs::read_to_string(self.root.join("launches.jsonl")) {
            Ok(text) => text
                .lines()
                .filter(|line| !line.trim().is_empty())
                .map(|line| serde_json::from_str(line).unwrap())
                .collect(),
            Err(_) => Vec::new(),
        }
    }
}

#[test]
fn force_stop_resumes_unanswered_orchestration() {
    use antislop::lean::{
        PLANNER, REPLAN,
        daemon::{Client, ControlRequest, ConversationRequest, Request},
        store::{Mail, Store},
    };
    use std::sync::Barrier;

    let scripted = ScriptedDaemon::new(
        r#"
is_planner = ("PLAN-S1" in argv) or ("You are the planner" in prompt)
barrier()
if is_planner:
    reply("PLAN-S1", "planner-ok")
else:
    reply("ORCH-S1", "answer: " + (prompt.splitlines()[-1] if prompt else ""))
"#,
    );
    let (root, state) = (&scripted.root, &scripted.state);

    let client = Client::at(state);

    // --- 1. Orchestrator: saved ID + delivered floor == interrupted boundary,
    // pending mail & delivered-answer receipt, concurrent continue, and second interruption ---
    let daemon = scripted.start();
    // Opening a store writes, which can fail a turn of the running daemon;
    // open it once and only read through it while a turn runs.
    let store = Store::open(&state.join("core.db")).unwrap();
    let conv_orch = client
        .call(&Request::Control(ControlRequest::Start))
        .unwrap()["id"]
        .as_str()
        .unwrap()
        .to_owned();
    client
        .call(&Request::Conversation(ConversationRequest::Send {
            conversation: conv_orch.clone(),
            operation_id: None,
            text: "first-orch".into(),
            to: None,
            images: vec![],
        }))
        .unwrap();
    common::wait_until("first orchestrator turn did not complete", || {
        store
            .last_turn(&conv_orch, "orchestrator")
            .unwrap()
            .is_some_and(|turn| turn.status == TurnStatus::Done)
    });

    // Seed pending mail and a pending delivered-answer receipt before the interrupted turn.
    {
        let first_turn = store
            .last_turn(&conv_orch, "orchestrator")
            .unwrap()
            .unwrap();
        store
            .add_mail(
                &conv_orch,
                "orchestrator",
                &Mail {
                    id: 0,
                    sender: "worker:t1".into(),
                    recipient: "orchestrator".into(),
                    kind: "note".into(),
                    text: "pending-mail-survives-force-stop".into(),
                    created_ms: 0,
                    delivered_turn: None,
                    delivered_ms: None,
                    state: "queued".into(),
                },
            )
            .unwrap();
        let db = Connection::open(state.join("core.db")).unwrap();
        db.execute(
            "INSERT INTO agent_questions(id,conversation_id,turn_id,request_key,question,state,answer)
             VALUES('req-1',?1,?2,'topic','Which approach?','answered','Use option A')",
            params![&conv_orch, &first_turn.id],
        )
        .unwrap();
        db.execute(
            "INSERT INTO agent_answer_receipts(request,conversation,signature,result,resume_pending)
             VALUES('req-1',?1,'sig-1','{\"state\":\"delivered\"}',1)",
            [&conv_orch],
        )
        .unwrap();
    }

    // Active barrier for interrupted orchestrator turn #1.
    scripted.hold("orch-1");
    client
        .call(&Request::Conversation(ConversationRequest::Send {
            conversation: conv_orch.clone(),
            operation_id: None,
            text: "second-orch-unfinished".into(),
            to: None,
            images: vec![],
        }))
        .unwrap();
    common::wait_until("orchestrator did not reach active barrier", || {
        root.join("entered-orch-1").exists()
    });
    let interrupted_upto = {
        let turn = store
            .last_turn(&conv_orch, "orchestrator")
            .unwrap()
            .unwrap();
        assert_eq!(turn.status, TurnStatus::Running);
        assert_eq!(turn.session_id.as_deref(), Some("ORCH-S1"));
        assert_eq!(
            store
                .last_session_delivered_upto(&conv_orch, "orchestrator")
                .unwrap(),
            turn.upto_message
        );
        turn.upto_message
    };
    scripted.force_stop(daemon);

    // Restart (Startup::Hold): no invocation until continue.
    let launches_before_continue = scripted.launches().len();
    let daemon = scripted.start();
    std::thread::sleep(Duration::from_millis(300));
    assert_eq!(
        scripted.launches().len(),
        launches_before_continue,
        "held restart must not launch any agent before continue"
    );
    {
        assert!(store.paused(&conv_orch).unwrap());
        assert_eq!(
            store
                .last_session_delivered_upto(&conv_orch, "orchestrator")
                .unwrap(),
            interrupted_upto
        );
        assert_eq!(
            store.pending_interruption_claims(&conv_orch).unwrap().len(),
            1
        );
    }

    // Concurrent continue requests while successor enters barrier #2 -> only one successor launches.
    scripted.hold("orch-2");
    let barrier = Arc::new(Barrier::new(2));
    let mut handles = Vec::new();
    for _ in 0..2 {
        let state = state.clone();
        let conv = conv_orch.clone();
        let barrier = barrier.clone();
        handles.push(std::thread::spawn(move || {
            let client = Client::at(&state);
            barrier.wait();
            client
                .call(&Request::Conversation(ConversationRequest::Pause {
                    conversation: conv,
                    paused: false,
                }))
                .unwrap();
        }));
    }
    for handle in handles {
        handle.join().unwrap();
    }
    common::wait_until("successor orchestrator did not reach barrier", || {
        root.join("entered-orch-2").exists()
    });
    std::thread::sleep(Duration::from_millis(200));
    let launches_after_concurrent = scripted.launches();
    assert_eq!(
        launches_after_concurrent.len(),
        launches_before_continue + 1,
        "concurrent continue requests must launch only one successor"
    );
    let successor_argv: Vec<String> =
        serde_json::from_value(launches_after_concurrent.last().unwrap()["argv"].clone()).unwrap();
    assert!(
        successor_argv.iter().any(|arg| arg == "resume")
            && successor_argv.iter().any(|arg| arg == "ORCH-S1"),
        "successor must resume original session ID: {successor_argv:?}"
    );
    assert!(
        launches_after_concurrent.last().unwrap()["prompt"]
            .as_str()
            .unwrap()
            .contains("second-orch-unfinished"),
        "the resumed prompt must state the unfinished request"
    );

    // Interrupt the successor itself and verify the same recovery remains possible!
    scripted.force_stop(daemon);
    scripted.release();
    let launches_before_second_continue = scripted.launches().len();
    let daemon = scripted.start();
    std::thread::sleep(Duration::from_millis(300));
    assert_eq!(
        scripted.launches().len(),
        launches_before_second_continue,
        "second held restart must not launch before continue"
    );
    client
        .call(&Request::Conversation(ConversationRequest::Pause {
            conversation: conv_orch.clone(),
            paused: false,
        }))
        .unwrap();
    common::wait_until(
        "second recovered orchestrator turn did not complete",
        || {
            store
                .last_turn(&conv_orch, "orchestrator")
                .unwrap()
                .is_some_and(|turn| {
                    turn.status == TurnStatus::Done && turn.upto_message == interrupted_upto
                })
                && store
                    .pending_interruption_claims(&conv_orch)
                    .unwrap()
                    .is_empty()
        },
    );
    {
        let launches = scripted.launches();
        assert_eq!(launches.len(), launches_before_second_continue + 1);
        let last = launches.last().unwrap();
        let argv: Vec<String> = serde_json::from_value(last["argv"].clone()).unwrap();
        assert!(
            argv.iter().any(|arg| arg == "resume") && argv.iter().any(|arg| arg == "ORCH-S1"),
            "second recovery must reuse ORCH-S1: {argv:?}"
        );
        assert!(
            last["prompt"]
                .as_str()
                .unwrap()
                .contains("pending-mail-survives-force-stop"),
            "pending mail must be preserved across repeated force-stops"
        );
        let first_answers = store
            .messages_by(&conv_orch, "orchestrator", 0)
            .unwrap()
            .into_iter()
            .filter(|message| message.text.contains("answer: first-orch"))
            .count();
        assert_eq!(
            first_answers, 1,
            "prior completed answer must remain exactly once"
        );
        common::wait_until("delivered answer receipt did not clear", || {
            let db = Connection::open(state.join("core.db")).unwrap();
            let pending: i64 = db
                .query_row(
                    "SELECT count(*) FROM agent_answer_receipts WHERE conversation=?1 AND resume_pending=1",
                    [&conv_orch],
                    |row| row.get(0),
                )
                .unwrap();
            pending == 0
        });
    }

    // --- 2. Planner: saved ID + delivered floor == interrupted boundary,
    // prior plan publication remains once, original role & ID resumed ---
    let conv_plan = client
        .call(&Request::Control(ControlRequest::Start))
        .unwrap()["id"]
        .as_str()
        .unwrap()
        .to_owned();
    {
        let req = store
            .add_message(&conv_plan, "user", "Plan the feature")
            .unwrap();
        store
            .interview_summary(&conv_plan, "Plan the feature", req.seq)
            .unwrap();
        let db = Connection::open(state.join("core.db")).unwrap();
        db.execute(
            "UPDATE session_workflow SET phase='planning' WHERE conversation_id=?1",
            [&conv_plan],
        )
        .unwrap();
        db.execute(
            "INSERT OR REPLACE INTO teams(conversation_id,team,reason,origin,version,updated_ms)
             VALUES(?1,'small-change','direct planner test','user',1,1)",
            [&conv_plan],
        )
        .unwrap();
        drop(db);
        let tasks = store
            .add_plan(
                &conv_plan,
                &[json!({
                    "id": "p1",
                    "title": "Prior plan task",
                    "goal": "Existing plan",
                    "kind": "analysis",
                    "change_kind": "none",
                    "acceptance_criteria": [{"id": "C1", "text": "verified"}],
                })],
            )
            .unwrap();
        let plan_id = tasks[0].plan_id.clone();
        store
            .add_message(&conv_plan, "planner-draft", "# Prior plan draft")
            .unwrap();
        store
            .append_event(
                &conv_plan,
                None,
                Some(&plan_id),
                "plan_proposed",
                &json!({"plan": plan_id, "review": {"approved": true, "findings": []}}),
            )
            .unwrap();
        // Run a real first planner turn (no barrier) so PLAN-S1 and its execution
        // signature are persisted naturally before the interrupted REPLAN turn.
        store
            .add_message(&conv_plan, REPLAN, "Initial planner calibration")
            .unwrap();
    }
    client
        .call(&Request::Conversation(ConversationRequest::Pause {
            conversation: conv_plan.clone(),
            paused: false,
        }))
        .unwrap();
    common::wait_until("initial planner turn did not complete", || {
        store
            .last_turn(&conv_plan, PLANNER)
            .unwrap()
            .is_some_and(|turn| {
                turn.status == TurnStatus::Done && turn.session_id.as_deref() == Some("PLAN-S1")
            })
    });
    let plan_upto = {
        store
            .add_message(&conv_plan, REPLAN, "Refine the existing plan")
            .unwrap()
            .seq
    };

    scripted.hold("plan-1");
    // Pause->Continue wakes the queued REPLAN for the planner.
    client
        .call(&Request::Conversation(ConversationRequest::Pause {
            conversation: conv_plan.clone(),
            paused: false,
        }))
        .unwrap();
    common::wait_until("planner did not reach active barrier", || {
        root.join("entered-plan-1").exists()
    });
    {
        let turn = store.last_turn(&conv_plan, PLANNER).unwrap().unwrap();
        assert_eq!(turn.status, TurnStatus::Running);
        assert_eq!(turn.upto_message, plan_upto);
        assert_eq!(turn.session_id.as_deref(), Some("PLAN-S1"));
        assert_eq!(
            store
                .last_session_delivered_upto(&conv_plan, PLANNER)
                .unwrap(),
            plan_upto
        );
    }
    scripted.force_stop(daemon);

    scripted.release();
    let launches_before_plan_continue = scripted.launches().len();
    let daemon = scripted.start();
    std::thread::sleep(Duration::from_millis(300));
    assert_eq!(
        scripted.launches().len(),
        launches_before_plan_continue,
        "held planner must not launch before continue"
    );
    client
        .call(&Request::Conversation(ConversationRequest::Pause {
            conversation: conv_plan.clone(),
            paused: false,
        }))
        .unwrap();
    common::wait_until("recovered planner turn did not complete", || {
        store
            .last_turn(&conv_plan, PLANNER)
            .unwrap()
            .is_some_and(|turn| turn.status == TurnStatus::Done && turn.upto_message == plan_upto)
            && store
                .pending_interruption_claims(&conv_plan)
                .unwrap()
                .is_empty()
    });
    {
        let launches = scripted.launches();
        assert_eq!(launches.len(), launches_before_plan_continue + 1);
        let argv: Vec<String> =
            serde_json::from_value(launches.last().unwrap()["argv"].clone()).unwrap();
        assert!(
            argv.iter().any(|arg| arg == "resume") && argv.iter().any(|arg| arg == "PLAN-S1"),
            "planner recovery must reuse PLAN-S1: {argv:?}"
        );
        assert!(
            launches.last().unwrap()["prompt"]
                .as_str()
                .unwrap()
                .contains("Refine the existing plan"),
            "the resumed planner prompt must state the unfinished request"
        );
        let drafts = store
            .messages_by(&conv_plan, "planner-draft", 0)
            .unwrap()
            .len();
        assert_eq!(
            drafts, 1,
            "prior completed plan publication must remain once"
        );
        let proposed = store
            .events_since(&conv_plan, 0, 500)
            .unwrap()
            .into_iter()
            .filter(|event| event.kind == "plan_proposed")
            .count();
        assert_eq!(proposed, 1, "plan_proposed event must remain once");
    }

    // --- 3. Explicit cancel is not selected as an unfinished request ---
    let conv_cancel = client
        .call(&Request::Control(ControlRequest::Start))
        .unwrap()["id"]
        .as_str()
        .unwrap()
        .to_owned();
    scripted.hold("cancel-1");
    client
        .call(&Request::Conversation(ConversationRequest::Send {
            conversation: conv_cancel.clone(),
            operation_id: None,
            text: "cancel-me".into(),
            to: None,
            images: vec![],
        }))
        .unwrap();
    common::wait_until("cancellable turn did not reach barrier", || {
        root.join("entered-cancel-1").exists()
    });
    client
        .call(&Request::Conversation(ConversationRequest::Cancel {
            conversation: conv_cancel.clone(),
            operation_id: None,
            revision_token: None,
        }))
        .unwrap();
    scripted.release();
    scripted.force_stop(daemon);
    let launches_after_cancel = scripted.launches().len();
    let daemon = scripted.start();
    client
        .call(&Request::Conversation(ConversationRequest::Pause {
            conversation: conv_cancel.clone(),
            paused: false,
        }))
        .unwrap();
    std::thread::sleep(Duration::from_millis(300));
    assert_eq!(
        scripted.launches().len(),
        launches_after_cancel,
        "explicitly cancelled turn must not be selected as an unfinished request"
    );
    {
        assert!(
            store
                .pending_interruption_claims(&conv_cancel)
                .unwrap()
                .is_empty()
        );
    }
    scripted.force_stop(daemon);
}

#[test]
fn force_stop_continues_proposal_and_revision_reviews() {
    use antislop::lean::{
        REPLAN,
        daemon::{Client, ControlRequest, ConversationRequest, Request},
        store::Store,
    };

    let scripted = ScriptedDaemon::new(
        r##"
contract = {"id": "p1", "title": "Inspect", "goal": "Inspect the project", "kind": "analysis",
            "change_kind": "none", "deferred": True,
            "acceptance_criteria": [{"id": "C1", "text": "verified"}]}
if "REVIEW-S1" in argv or "independent plan reviewer" in prompt:
    refused = "was refused" in prompt
    severity = "bogus" if os.path.exists(hold) and not refused else None
    if refused:
        barrier()
    findings = [{"severity": severity, "issue": "x", "where": "p1"}] if severity else []
    verdict = {"approved": not findings, "findings": findings}
    reply("REVIEW-S1", "```verdict\n" + json.dumps(verdict) + "\n```")
elif "You are the planner" in prompt:
    reply("PLAN-S1", "# Plan\n```plan\n" + json.dumps({"tasks": [contract]}) + "\n```")
else:
    reply("ORCH-S1", "noted")
"##,
    );
    let state = &scripted.state;
    let daemon = scripted.start();
    let client = Client::at(state);
    let store = Store::open(&state.join("core.db")).unwrap();
    let conversation = client
        .call(&Request::Control(ControlRequest::Start))
        .unwrap()["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let asked = store
        .add_message(&conversation, "user", "Inspect the project")
        .unwrap();
    store
        .interview_summary(&conversation, "Inspect the project", asked.seq)
        .unwrap();
    {
        let db = Connection::open(state.join("core.db")).unwrap();
        db.execute(
            "UPDATE session_workflow SET phase='planning' WHERE conversation_id=?1",
            [&conversation],
        )
        .unwrap();
        db.execute(
            "INSERT OR REPLACE INTO teams(conversation_id,team,reason,origin,version,updated_ms)
             VALUES(?1,'no-quality-gates','direct planner test','user',1,1)",
            [&conversation],
        )
        .unwrap();
    }
    store
        .add_message(&conversation, REPLAN, "Plan the inspection")
        .unwrap();
    let resume = || {
        client
            .call(&Request::Conversation(ConversationRequest::Pause {
                conversation: conversation.clone(),
                paused: false,
            }))
            .unwrap();
    };
    let events = |kind: &str| -> Vec<Value> {
        store
            .events_since(&conversation, 0, 2_000)
            .unwrap()
            .into_iter()
            .filter(|event| event.kind == kind)
            .map(|event| event.payload)
            .collect()
    };
    let claimed = |kind: &str| {
        store
            .pending_interruption_claims(&conversation)
            .unwrap()
            .iter()
            .any(|claim| claim.owner_kind == kind)
    };
    let held_review = |tag: &str| {
        common::wait_until("the reviewer did not reach the barrier", || {
            scripted.root.join(format!("entered-{tag}")).exists()
                && store
                    .last_turn(&conversation, "plan-reviewer")
                    .unwrap()
                    .is_some_and(|turn| turn.session_id.as_deref() == Some("REVIEW-S1"))
        });
        scripted.launches().len()
    };
    let restart_and_continue = |daemon, done: &dyn Fn() -> bool| {
        scripted.force_stop(daemon);
        scripted.release();
        let before = scripted.launches().len();
        let daemon = scripted.start();
        std::thread::sleep(Duration::from_millis(300));
        assert_eq!(scripted.launches().len(), before, "held work must not run");
        assert!(store.paused(&conversation).unwrap());
        resume();
        common::wait_until("the held review was not concluded", done);
        let launched = scripted.launches().split_off(before);
        let reviews: Vec<Vec<String>> = launched
            .iter()
            .filter(|launch| {
                let argv = launch["argv"].to_string();
                argv.contains("REVIEW-S1") || argv.contains("independent plan reviewer")
            })
            .map(|launch| serde_json::from_value(launch["argv"].clone()).unwrap())
            .collect();
        assert_eq!(reviews.len(), 1, "{launched:?}");
        assert!(
            reviews[0].iter().any(|arg| arg == "resume")
                && reviews[0].iter().any(|arg| arg == "REVIEW-S1"),
            "the review must continue its session: {reviews:?}"
        );
        assert!(
            !launched.iter().any(|launch| launch["prompt"]
                .as_str()
                .unwrap()
                .contains("You are the planner")),
            "nothing is planned again: {launched:?}"
        );
        daemon
    };

    scripted.hold("proposal");
    resume();
    held_review("proposal");
    let plan = store.latest_plan(&conversation).unwrap()[0].plan_id.clone();
    assert!(events("plan_proposed").is_empty());
    let daemon = restart_and_continue(daemon, &|| !events("plan_proposed").is_empty());

    let published = events("plan_proposed");
    assert_eq!(published.len(), 1, "{published:?}");
    assert_eq!(published[0]["plan"], plan.as_str());
    assert_eq!(published[0]["review"]["approved"], true);
    assert_eq!(store.latest_plan(&conversation).unwrap()[0].plan_id, plan);
    assert!(events("plan_rejected").is_empty());
    assert_eq!(store.accepted_plan(&conversation).unwrap(), None);
    common::wait_until("the proposal claim did not settle", || !claimed("proposal"));
    common::wait_until("the conversation did not settle", || {
        store
            .last_turn(&conversation, "orchestrator")
            .unwrap()
            .is_none_or(|turn| turn.status != TurnStatus::Running)
    });

    store.queue_plan(&conversation, &plan).unwrap();
    scripted.hold("revision");
    let revision_key = "6f9d2c1a-3b4e-4a7d-9c55-0d2f8a1b7e31";
    let receipt = client
        .call(&Request::Conversation(ConversationRequest::RevisePlan {
            conversation: conversation.clone(),
            operation_id: Some(revision_key.into()),
            revision: serde_json::from_value(json!({
                "plan": plan, "base_revision": 0, "reason": "narrow the goal", "retire": [],
                "scope": "Inspect only storage",
                "tasks": [{"id": "p1", "title": "Inspect", "goal": "Inspect only storage",
                    "kind": "analysis", "change_kind": "none", "deferred": true,
                    "acceptance_criteria": [{"id": "C1", "text": "verified"}]}],
            }))
            .unwrap(),
            request_ai_review: true,
        }))
        .unwrap();
    let request = receipt["request"].as_str().unwrap().to_owned();
    held_review("revision");
    assert_eq!(store.revision_job(&request).unwrap()["state"], "reviewing");
    let daemon = restart_and_continue(daemon, &|| {
        store.revision_job(&request).unwrap()["state"] != "interrupted"
            && store.revision_job(&request).unwrap()["state"] != "reviewing"
    });

    let job = store.revision_job(&request).unwrap();
    assert_eq!(job["state"], "awaiting_acceptance", "{job}");
    let (request_key, submitted) = store.retained_revision(&request).unwrap();
    assert_eq!(request_key, revision_key);
    assert_eq!(submitted.reason, "narrow the goal");
    let db = Connection::open(state.join("core.db")).unwrap();
    let count = |query: &str| -> i64 { db.query_row(query, [], |row| row.get(0)).unwrap() };
    assert_eq!(count("SELECT count(*) FROM plan_revision_jobs"), 1);
    assert_eq!(count("SELECT count(*) FROM plan_heads WHERE revision>0"), 0);
    assert_eq!(
        store.plan(&plan).unwrap()[0].spec["goal"],
        "Inspect the project"
    );
    assert!(
        !store
            .messages_after(&conversation, 0)
            .unwrap()
            .iter()
            .any(|message| message.text.contains("rejected"))
    );
    common::wait_until("the revision claim did not settle", || {
        !claimed("revision_job")
    });
    scripted.force_stop(daemon);
}

#[test]
fn attention_covers_every_linked_worktree_through_either_daemon_connection() {
    use antislop::lean::daemon::{Client, ControlRequest, Request};
    use antislop::lean::{AttentionKind, AttentionSnapshot, store::Store};
    use std::fs;
    use std::{path::Path, process::Command};

    let dir = common::tempdir();
    let dir = dir.path();
    let state = dir.join("state");
    antislop::lean::daemon::private_directory(&state).unwrap();
    let _daemon = common::DaemonStateGuard(state.clone());
    let project = dir.join("project");
    init_project(&project);
    let linked = dir.join("linked");
    let added = Command::new("git")
        .args(["worktree", "add", "-q", "-b", "linked"])
        .arg(&linked)
        .current_dir(&project)
        .status()
        .unwrap();
    assert!(added.success());
    let codex = fake_codex(dir);
    let config = dir.join("antislop.toml");
    fs::write(&config, common::fixture_config_toml(&codex, None)).unwrap();
    let connect = |project: &Path| {
        Client::connect(
            project,
            &config,
            &state,
            Path::new(env!("CARGO_BIN_EXE_antislop")),
        )
        .unwrap()
    };
    let primary = connect(&project);
    let secondary = connect(&linked);
    let start = |path: &Path| {
        primary
            .call(&Request::Control(ControlRequest::StartIn {
                project: path.to_string_lossy().into_owned(),
            }))
            .unwrap()["id"]
            .as_str()
            .unwrap()
            .to_owned()
    };
    let conversations = [start(&project), start(&linked)];
    let store = Store::open(&state.join("core.db")).unwrap();
    let mut tasks = Vec::new();
    for conversation in &conversations {
        let mut task = store
            .add_plan(
                conversation,
                &[serde_json::json!({
                    "id":"t1","title":"First","goal":"g","kind":"implementation",
                    "change_kind":"code","reviewer":{"summary":"Check"},
                    "acceptance_criteria":[{"id":"C1","text":"verified"}]
                })],
            )
            .unwrap()
            .remove(0);
        task.status = "failed".into();
        task.feedback = Some(serde_json::json!({"current_reason":"raw failure: exit 2"}));
        store
            .update_task_with_event(
                &task,
                Some((
                    conversation,
                    &serde_json::json!({"task":task.id,"status":"failed","round":0}),
                )),
            )
            .unwrap();
        tasks.push(task);
    }
    let read = |client: &Client| -> AttentionSnapshot {
        serde_json::from_value(
            client
                .call(&Request::Control(ControlRequest::Attention))
                .unwrap(),
        )
        .unwrap()
    };

    let snapshot = read(&primary);
    assert_eq!(snapshot, read(&secondary));
    assert!(snapshot.complete);
    assert_eq!(snapshot.items.len(), 2);
    for (item, (conversation, path)) in snapshot
        .items
        .iter()
        .zip(conversations.iter().zip([&project, &linked]))
    {
        assert_eq!(&item.conversation, conversation);
        assert_eq!(item.kind, AttentionKind::TaskStop);
        assert_eq!(item.reason.as_deref(), Some("raw failure: exit 2"));
        assert_eq!(item.project, path.canonicalize().unwrap().to_string_lossy());
        assert!(item.arrival_seq > 0 && item.arrival_seq <= snapshot.watermark);
    }

    store
        .add_message(&conversations[1], "user", "Export the report")
        .unwrap();
    let content = state.join("session-content");
    let hidden = state.join("session-content.hidden");
    fs::rename(&content, &hidden).unwrap();
    let partial = read(&primary);
    assert!(!partial.complete);
    assert_eq!(partial.items, snapshot.items[..1]);
    let [failure] = &partial.failures[..] else {
        panic!("{:?}", partial.failures);
    };
    assert_eq!(failure.conversation, conversations[1]);
    assert_eq!(failure.project, snapshot.items[1].project);
    assert_eq!(failure.label, None);
    assert!(failure.error.contains("No such file"), "{}", failure.error);
    fs::rename(&hidden, &content).unwrap();

    tasks[0].status = "queued".into();
    store.update_task(&tasks[0]).unwrap();
    let restored = read(&secondary);
    assert!(restored.complete && restored.failures.is_empty());
    assert_eq!(restored.items.len(), 1);
    assert_eq!(restored.items[0].identity, snapshot.items[1].identity);
    assert_eq!(restored.items[0].label, "Export the report");
    common::stop_daemon(&primary);
}

#[test]
fn attention_resolves_and_restops_one_occurrence_at_a_time() {
    use antislop::lean::AttentionKind;
    use antislop::lean::store::Task;

    let dir = common::tempdir();
    init_project(dir.path());
    let core = Core::open(&dir.path().join("state"), config(&fake_codex(dir.path()))).unwrap();
    let conversation = core.start(dir.path()).unwrap().id;
    let turn = core
        .store
        .start_turn(&conversation, "orchestrator", "codex", 0, None)
        .unwrap();
    core.store
        .finish_turn(&turn.id, TurnStatus::Failed, Some("raw: exit 9"))
        .unwrap();
    let spec = |id: &str| {
        serde_json::json!({
            "id":id,"title":id,"goal":"g","kind":"implementation","change_kind":"code",
            "reviewer":{"summary":"Check"},
            "acceptance_criteria":[{"id":"C1","text":"verified"}]
        })
    };
    let mut tasks = core
        .store
        .add_plan(&conversation, &[spec("a"), spec("b")])
        .unwrap();
    let publish = |task: &mut Task, status: &str| {
        task.status = status.into();
        let event = serde_json::json!({"task":task.id,"status":status,"round":task.round});
        core.store
            .update_task_with_event(task, Some((&conversation, &event)))
            .unwrap();
    };
    publish(&mut tasks[0], "failed");
    publish(&mut tasks[1], "needs_user");

    let first = core.attention().unwrap();
    assert_eq!(
        first,
        core.attention().unwrap(),
        "stable identity and order"
    );
    let kinds: Vec<_> = first.items.iter().map(|item| item.kind).collect();
    assert_eq!(
        kinds,
        [
            AttentionKind::SessionStop,
            AttentionKind::TaskStop,
            AttentionKind::TaskStop
        ]
    );
    assert_eq!(first.items[0].task, None);
    assert_eq!(first.items[0].reason.as_deref(), Some("raw: exit 9"));
    assert_eq!(
        core.store.plan(&tasks[0].plan_id).unwrap()[0].status,
        "failed"
    );

    publish(&mut tasks[0], "queued");
    let resumed = core.attention().unwrap().items;
    assert_eq!(resumed, [first.items[0].clone(), first.items[2].clone()]);
    publish(&mut tasks[0], "failed");
    let again = core.attention().unwrap().items;
    assert_eq!(again[..2], resumed);
    assert_ne!(again[2].identity, first.items[1].identity);
    assert!(again[2].arrival_seq > first.watermark);

    core.store.set_paused(&conversation, true).unwrap();
    assert!(core.attention().unwrap().items.is_empty());
}

#[test]
fn the_command_line_refuses_what_it_does_not_know_and_says_how_to_call_it() {
    let dir = common::tempdir();
    let run = |args: &[&str]| {
        let mut command = std::process::Command::new(env!("CARGO_BIN_EXE_antislop"));
        command.current_dir(dir.path()).args(args).output().unwrap()
    };
    let version = run(&["--version"]);
    let said = String::from_utf8_lossy(&version.stdout).into_owned();
    let expected = concat!("antislop ", env!("CARGO_PKG_VERSION"), " (build ");
    assert!(
        version.status.success() && said.starts_with(expected),
        "{said}"
    );
    for (args, expected) in [
        (
            &["--version", "--jsn"][..],
            "usage: antislop --version [--json]",
        ),
        (&["bootstrap", "nothing"][..], "antislop help"),
    ] {
        let refused = run(args);
        let said = String::from_utf8_lossy(&refused.stderr).into_owned();
        assert!(
            !refused.status.success() && said.contains(expected),
            "{said}"
        );
    }
}
