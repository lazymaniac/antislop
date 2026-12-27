use super::*;
use crate::test_resources::TestDir;
use crate::{config::ProviderKind, lean::core::orchestration::approvals::approver};
use jiff::{ToSpan, Zoned};
use serde_json::json;
use std::process::{Command, Stdio};
use std::sync::mpsc::{Receiver, channel};
use std::{
    env, fs, fs::Permissions, os::unix::fs::PermissionsExt, path::PathBuf, sync::mpsc, thread,
};

#[test]
fn turn_text_keeps_the_current_turn_and_gateway_completion_scope() {
    let gateway = mcp::Gateway::start().unwrap();
    gateway.set_role("worker:task").unwrap();
    let contract = serde_json::from_value(json!({"id":"task","title":"Task","kind":"analysis","change_kind":"none","goal":"Report","acceptance_criteria":[{"id":"C1","text":"Verified"}]})).unwrap();
    gateway.set_task_contract(contract).unwrap();
    let body = "Preserve this body, including an old turn = \"previous\".";
    let text = turn_text(body, &gateway.completion_footer(None, "current").unwrap());
    assert!(text.starts_with(body));
    let (_, footer) = text.rsplit_once("\n\n---\n").unwrap();
    assert!(footer.contains("turn = \"current\""));
    assert!(footer.contains("`complete`") && footer.contains("recorded=true"));
    assert!(!footer.contains("`finish_turn`") && !footer.contains("`select`"));
}

#[test]
fn steering_keeps_the_runtime_directive_outside_the_untrusted_block() {
    let rendered = super::steering_prompt("turn-7", "also check the README");
    let (_, block) = rendered
        .split_once("BEGIN ANTISLOP_REFERENCE_DATA\n")
        .unwrap();
    let (data, directive) = block.split_once("\nEND ANTISLOP_REFERENCE_DATA\n").unwrap();
    assert_eq!(data, "also check the README");
    assert!(
        directive.contains("end turn \"turn-7\" with its MCP result tool"),
        "{rendered}"
    );
    assert!(!directive.contains("also check the README"), "{rendered}");
}

pub(super) fn test_tempdir() -> crate::test_resources::TestDir {
    crate::test_resources::tempdir()
}

/// Unwrap a parked turn; anything else is unexpected.
fn parked(result: Result<agent::RunOutcome>) -> agent::ParkedBlock {
    match result {
        Ok(agent::RunOutcome::Parked(block)) => block,
        Ok(agent::RunOutcome::Completed(outcome)) => {
            panic!("unexpected Completed: {outcome:?}")
        }
        Err(error) => panic!("{error}"),
    }
}

/// An OpenCode that lists one new session when asked and otherwise
/// behaves as an interactive CLI (through the fixture shim).
fn opencode(dir: &Path) -> std::path::PathBuf {
    let script = dir.join("opencode");
    std::fs::write(
        &script,
        r#"#!/usr/bin/env python3
import json, os, sys, time
if "session" in sys.argv[1:] and "list" in sys.argv[1:]:
    print(json.dumps([{"id": "ses_found", "created": int(time.time() * 1000),
                       "directory": os.getcwd()}]))
    sys.exit(0)
print(json.dumps({"type": "text", "part": {"text": "opencode answer"}}))
"#,
    )
    .unwrap();
    std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
    fixture::interactive(&script);
    script.canonicalize().unwrap()
}

pub(super) fn core(dir: &Path) -> Arc<Core> {
    let config =
        crate::config::Config::from_toml(include_str!("../../../examples/antislop.toml")).unwrap();
    Core::open(&dir.join("state"), config).unwrap()
}

#[test]
fn opencode_learns_the_session_it_created_without_locking_itself() {
    let dir = test_tempdir();
    let project = dir.path().join("project");
    std::fs::create_dir(&project).unwrap();
    let core = core(dir.path());
    let spec = agent::Spec {
        provider: crate::config::ProviderKind::Opencode,
        binary: opencode(dir.path()),
        args: vec![],
        model: None,
        effort: None,
        cwd: project,
        runtime: core.state.clone(),
        add_dirs: vec![],

        resume: None,
    };
    let session = core
        .native
        .prepare_scoped(&core, "c", "orchestrator", &spec, "")
        .unwrap();
    let (finished, result) = std::sync::mpsc::channel();
    let worker = session.clone();
    let registry = core.clone();
    std::thread::spawn(move || {
        let outcome =
            worker.run_completed(&registry.native, "turn-1", "hello", &AtomicBool::new(false));
        let _ = finished.send(outcome);
    });
    let outcome = result
        .recv_timeout(Duration::from_secs(120))
        .expect("learning the identity must not deadlock")
        .unwrap();
    assert_eq!(outcome.text, "opencode answer");
    assert_eq!(outcome.session.as_deref(), Some("ses_found"));
    // Another live session in the same directory is not handed the same one.
    assert_eq!(session.identity().as_deref(), Some("ses_found"));
    assert_eq!(core.native.claimed(), ["ses_found"]);
}

#[test]
fn continuous_terminal_redraw_does_not_block_connected_first_or_followup_turns() {
    let dir = test_tempdir();
    let core = core(dir.path());
    let binary = opencode(dir.path());
    let shim_path = binary.with_extension("shim.py");
    let shim = std::fs::read_to_string(&shim_path).unwrap();
    let shim = shim.replacen(
        "        buffer = b\"\"\n",
        "        import threading, time\n        def animate():\n            while True:\n                sys.stdout.write('\\rWorking')\n                sys.stdout.flush()\n                time.sleep(0.05)\n        threading.Thread(target=animate, daemon=True).start()\n        buffer = b\"\"\n",
        1,
    );
    assert!(shim.contains("def animate():"));
    std::fs::write(shim_path, shim).unwrap();
    let spec = agent::Spec {
        provider: crate::config::ProviderKind::Opencode,
        binary,
        args: vec![],
        model: None,
        effort: None,
        cwd: dir.path().into(),
        runtime: core.state.clone(),
        add_dirs: vec![],

        resume: None,
    };
    let session = core
        .native
        .prepare_scoped(&core, "c", "orchestrator", &spec, "")
        .unwrap();
    let cancel = Arc::new(AtomicBool::new(false));
    let worker_cancel = cancel.clone();
    let (send, receive) = std::sync::mpsc::channel();
    let worker = session.clone();
    std::thread::spawn(move || {
        let outcomes = ["first", "followup"]
            .map(|turn| worker.run_completed(&core.native, turn, "hello", &worker_cancel));
        let _ = send.send(outcomes);
    });
    let result = receive.recv_timeout(Duration::from_secs(120));
    if result.is_err() {
        cancel.store(true, Ordering::SeqCst);
        let _ = receive.recv_timeout(Duration::from_secs(120));
    }
    for outcome in result.expect("terminal animations must not block a connected CLI") {
        assert_eq!(outcome.unwrap().text, "opencode answer");
    }
    assert!(session.gateway.connected());
}

#[test]
fn ready_cli_receives_one_reminder_and_finishes_through_its_mcp_tool() {
    let dir = test_tempdir();
    let core = core(dir.path());
    let binary = opencode(dir.path());
    std::fs::write(binary.with_extension("wait_for_reminder"), "hold").unwrap();
    let spec = agent::Spec {
        provider: crate::config::ProviderKind::Opencode,
        binary: binary.clone(),
        args: vec![],
        model: None,
        effort: None,
        cwd: dir.path().into(),
        runtime: core.state.clone(),
        add_dirs: vec![],
        resume: None,
    };
    let session = core
        .native
        .prepare_scoped(&core, "ready", "orchestrator", &spec, "")
        .unwrap();
    let (send, receive) = std::sync::mpsc::channel();
    let worker = session.clone();
    let registry = core.clone();
    std::thread::spawn(move || {
        let result = worker.run_completed(
            &registry.native,
            "ready-turn",
            "answer this",
            &AtomicBool::new(false),
        );
        let _ = send.send(result);
    });
    let outcome = receive
        .recv_timeout(Duration::from_secs(120))
        .expect("the reminder should let the CLI continue")
        .unwrap();
    assert_eq!(outcome.text, "opencode answer");
    let reminders = std::fs::read_to_string(binary.with_extension("reminders")).unwrap();
    assert_eq!(
        reminders.lines().count(),
        1,
        "one reminder for one ready state"
    );
    assert!(reminders.contains("is still open"));
}

#[test]
fn ready_cli_gets_another_reminder_only_after_work_resumes() {
    let dir = test_tempdir();
    let core = core(dir.path());
    let binary = opencode(dir.path());
    std::fs::write(binary.with_extension("readiness_cycles"), "2").unwrap();
    let spec = agent::Spec {
        provider: crate::config::ProviderKind::Opencode,
        binary: binary.clone(),
        args: vec![],
        model: None,
        effort: None,
        cwd: dir.path().into(),
        runtime: core.state.clone(),
        add_dirs: vec![],
        resume: None,
    };
    let session = core
        .native
        .prepare_scoped(&core, "ready-cycles", "orchestrator", &spec, "")
        .unwrap();
    let outcome = session
        .run_completed(
            &core.native,
            "ready-cycles-turn",
            "answer this",
            &AtomicBool::new(false),
        )
        .unwrap();

    assert_eq!(outcome.text, "opencode answer");
    let reminders = std::fs::read_to_string(binary.with_extension("reminders")).unwrap();
    let reminders: Vec<&str> = reminders.lines().collect();
    assert_eq!(
        reminders.len(),
        2,
        "each resumed ready cycle gets one reminder"
    );
    assert!(
        reminders
            .iter()
            .all(|reminder| { reminder.contains("is still open") })
    );
}

#[test]
fn cancelling_during_recognized_work_sends_no_readiness_reminder() {
    let dir = test_tempdir();
    let core = core(dir.path());
    let binary = opencode(dir.path());
    std::fs::write(binary.with_extension("hold_after_work"), "hold").unwrap();
    let spec = agent::Spec {
        provider: crate::config::ProviderKind::Opencode,
        binary: binary.clone(),
        args: vec![],
        model: None,
        effort: None,
        cwd: dir.path().into(),
        runtime: core.state.clone(),
        add_dirs: vec![],
        resume: None,
    };
    let session = core
        .native
        .prepare_scoped(&core, "cancel-ready", "orchestrator", &spec, "")
        .unwrap();
    let cancel = Arc::new(AtomicBool::new(false));
    let worker_cancel = cancel.clone();
    let worker = session.clone();
    let registry = core.clone();
    let (send, receive) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let result = worker.run_completed(
            &registry.native,
            "cancel-ready-turn",
            "answer this",
            &worker_cancel,
        );
        let _ = send.send(result);
    });
    let working = binary.with_extension("working");
    let deadline = Instant::now() + Duration::from_secs(120);
    while !working.exists() {
        assert!(
            Instant::now() < deadline,
            "fixture did not reach its work state"
        );
        std::thread::sleep(Duration::from_millis(10));
    }

    cancel.store(true, Ordering::SeqCst);
    std::fs::write(binary.with_extension("release_work"), "release").unwrap();
    let error = receive
        .recv_timeout(Duration::from_secs(120))
        .expect("cancellation should end the open MCP turn")
        .unwrap_err();
    assert_eq!(error.to_string(), mcp::CANCELLED);
    assert!(!binary.with_extension("reminders").exists());
    core.native.shutdown().unwrap();
}

#[test]
fn gemini_connects_and_finishes_a_turn_through_the_session_gateway() {
    // SAFETY: fixture-only override, as in the launch tests.
    assert_eq!(
        std::env::var("ANTISLOP_SKIP_GEMINI_SETTINGS_CHECK").as_deref(),
        Ok("1"),
        "run ./cargo.sh test"
    );
    let dir = test_tempdir();
    let project = dir.path().join("project");
    std::fs::create_dir(&project).unwrap();
    let core = core(dir.path());
    let spec = agent::Spec {
        provider: crate::config::ProviderKind::Gemini,
        binary: opencode(dir.path()),
        args: vec![],
        model: None,
        effort: None,
        cwd: project,
        runtime: core.state.clone(),
        add_dirs: vec![],

        resume: None,
    };
    let session = core
        .native
        .prepare_scoped(&core, "g", "reviewer", &spec, "")
        .unwrap();
    let outcome = session
        .run_completed(
            &core.native,
            "gemini-turn",
            "hello",
            &AtomicBool::new(false),
        )
        .unwrap();
    assert_eq!(outcome.text, "opencode answer");
}

#[test]
fn a_session_is_replaced_when_the_wanted_one_differs_from_the_live_one() {
    let dir = test_tempdir();
    let project = dir.path().join("project");
    std::fs::create_dir(&project).unwrap();
    let core = core(dir.path());
    let mut spec = agent::Spec {
        provider: crate::config::ProviderKind::Opencode,
        binary: opencode(dir.path()),
        args: vec![],
        model: None,
        effort: None,
        cwd: project,
        runtime: core.state.clone(),
        add_dirs: vec![],

        resume: None,
    };
    let first = core
        .native
        .prepare_scoped(&core, "c", "orchestrator", &spec, "")
        .unwrap();
    // Not yet used: the same terminal serves the next request.
    let again = core
        .native
        .prepare_scoped(&core, "c", "orchestrator", &spec, "")
        .unwrap();
    assert!(Arc::ptr_eq(&first, &again));
    first.primed.store(true, Ordering::SeqCst);
    *first.identity.lock().unwrap() = Some("ses_old".into());
    // A turn that resumes the live session keeps it; one that wants a
    // fresh session (or another one) gets a new terminal.
    spec.resume = Some("ses_old".into());
    let kept = core
        .native
        .prepare_scoped(&core, "c", "orchestrator", &spec, "")
        .unwrap();
    assert!(Arc::ptr_eq(&first, &kept));
    spec.resume = None;
    let fresh = core
        .native
        .prepare_scoped(&core, "c", "orchestrator", &spec, "")
        .unwrap();
    assert!(!Arc::ptr_eq(&first, &fresh));
}

#[test]
fn cancelled_gateway_startup_keeps_the_session_retryable() {
    for variant in 0..3 {
        let dir = test_tempdir();
        let core = core(dir.path());
        let binary = dir.path().join("never-connect");
        std::fs::write(&binary, "#!/bin/sh\nexec sleep 30\n").unwrap();
        std::fs::set_permissions(&binary, std::fs::Permissions::from_mode(0o755)).unwrap();
        let mut spec = agent::Spec {
            provider: crate::config::ProviderKind::Opencode,
            binary: binary.canonicalize().unwrap(),
            args: vec![],
            model: None,
            effort: None,
            cwd: dir.path().into(),
            runtime: core.state.clone(),
            add_dirs: vec![],

            resume: None,
        };
        if variant > 0 {
            let pi = pi_lifecycle_spec(&core, dir.path(), variant == 2);
            spec.provider = pi.provider;
            spec.args = pi.args;
        }
        let session = core
            .native
            .prepare_scoped(&core, "c", "orchestrator", &spec, "")
            .unwrap();

        let error = session
            .run_completed(
                &core.native,
                "cancelled",
                "must not be typed",
                &AtomicBool::new(true),
            )
            .unwrap_err();

        assert_eq!(error.to_string(), mcp::CANCELLED);
        assert!(!session.failed_before_start());
        assert!(!session.stop.load(Ordering::SeqCst));
        assert!(!session.primed.load(Ordering::SeqCst));
        assert!(!session.gateway.connected());
        core.native.shutdown().unwrap();
    }
}

#[test]
fn cancelling_a_running_turn_interrupts_without_discarding_its_session() {
    let dir = test_tempdir();
    let core = core(dir.path());
    let binary = dir.path().join("slow-agent");
    let started = dir.path().join("turn-started");
    let release = dir.path().join("release-turn");
    std::fs::write(
        &binary,
        format!(
            "#!/usr/bin/env python3\nimport json, os, time\nopen({:?}, 'w').write('started')\nwhile not os.path.exists({:?}): time.sleep(0.01)\nprint(json.dumps({{'type':'text','part':{{'text':'late answer'}}}}))\n",
            started.to_string_lossy(), release.to_string_lossy()
        ),
    )
    .unwrap();
    std::fs::set_permissions(&binary, std::fs::Permissions::from_mode(0o755)).unwrap();
    fixture::interactive(&binary);
    let spec = agent::Spec {
        provider: crate::config::ProviderKind::Opencode,
        binary: binary.canonicalize().unwrap(),
        args: vec![],
        model: None,
        effort: None,
        cwd: dir.path().into(),
        runtime: core.state.clone(),
        add_dirs: vec![],

        resume: None,
    };
    let session = core
        .native
        .prepare_scoped(&core, "cancel", "orchestrator", &spec, "")
        .unwrap();
    let cancel = Arc::new(AtomicBool::new(false));
    let worker_cancel = cancel.clone();
    let worker = session.clone();
    let registry = core.clone();
    let (send, receive) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let _ = send.send(worker.run_completed(
            &registry.native,
            "running-turn",
            "wait",
            &worker_cancel,
        ));
    });
    let started_by = Instant::now() + Duration::from_secs(120);
    while !started.exists() {
        assert!(
            Instant::now() < started_by,
            "fixture did not receive the prompt"
        );
        std::thread::sleep(Duration::from_millis(10));
    }
    cancel.store(true, Ordering::SeqCst);
    let error = receive
        .recv_timeout(Duration::from_secs(120))
        .expect("cancel returns promptly")
        .unwrap_err();
    assert_eq!(error.to_string(), mcp::CANCELLED);
    assert!(!session.stop.load(Ordering::SeqCst));
    assert!(session.primed.load(Ordering::SeqCst));
    core.native.shutdown().unwrap();
}

#[test]
fn a_message_is_typed_into_the_running_turn_and_only_while_one_runs() {
    let dir = test_tempdir();
    let core = core(dir.path());
    let binary = dir.path().join("steered-agent");
    let started = dir.path().join("turn-started");
    let release = dir.path().join("release-turn");
    std::fs::write(
        &binary,
        format!(
            "#!/usr/bin/env python3\nimport json, os, time\nopen({:?}, 'w').write('started')\nwhile not os.path.exists({:?}): time.sleep(0.01)\nprint(json.dumps({{'type':'text','part':{{'text':'done'}}}}))\n",
            started.to_string_lossy(), release.to_string_lossy()
        ),
    )
    .unwrap();
    std::fs::set_permissions(&binary, std::fs::Permissions::from_mode(0o755)).unwrap();
    fixture::interactive(&binary);
    let spec = agent::Spec {
        provider: crate::config::ProviderKind::Opencode,
        binary: binary.canonicalize().unwrap(),
        args: vec![],
        model: None,
        effort: None,
        cwd: dir.path().into(),
        runtime: core.state.clone(),
        add_dirs: vec![],
        resume: None,
    };
    let session = core
        .native
        .prepare_scoped(&core, "steer", "orchestrator", &spec, "")
        .unwrap();
    assert_eq!(session.steer("too early", false).unwrap(), None);
    let worker = session.clone();
    let registry = core.clone();
    let (send, receive) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let cancel = AtomicBool::new(false);
        let _ = send.send(worker.run_completed(&registry.native, "running-turn", "work", &cancel));
    });
    let deadline = Instant::now() + Duration::from_secs(120);
    while !started.exists() {
        assert!(
            Instant::now() < deadline,
            "fixture did not receive the prompt"
        );
        std::thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(
        session
            .steer("also check the README", false)
            .unwrap()
            .as_deref(),
        Some("running-turn")
    );
    std::fs::write(&release, "go").unwrap();
    receive
        .recv_timeout(Duration::from_secs(120))
        .expect("turn ends")
        .unwrap();
    let mut prompts = binary.as_os_str().to_owned();
    prompts.push(".prompts");
    while !std::fs::read_to_string(&prompts)
        .unwrap_or_default()
        .contains("also check the README")
    {
        assert!(
            Instant::now() < deadline + Duration::from_secs(20),
            "the steered text never reached the CLI"
        );
        std::thread::sleep(Duration::from_millis(20));
    }
    assert_eq!(session.steer("after the turn", false).unwrap(), None);
    core.native.shutdown().unwrap();
}

#[test]
fn failed_fixture_reports_raw_terminal_tail_and_discards_the_session() {
    let dir = test_tempdir();
    let project = dir.path().join("project");
    std::fs::create_dir(&project).unwrap();
    let core = core(dir.path());
    let binary = dir.path().join("broken-agent");
    std::fs::write(
            &binary,
            "#!/usr/bin/env python3\nimport sys\nprint('fixture failure marker', flush=True)\nsys.exit(17)\n",
        )
        .unwrap();
    std::fs::set_permissions(&binary, std::fs::Permissions::from_mode(0o755)).unwrap();
    fixture::interactive(&binary);
    let spec = agent::Spec {
        provider: crate::config::ProviderKind::Opencode,
        binary: binary.canonicalize().unwrap(),
        args: vec![],
        model: None,
        effort: None,
        cwd: project,
        runtime: core.state.clone(),
        add_dirs: vec![],

        resume: None,
    };
    let session = core
        .native
        .prepare_scoped(&core, "failure", "orchestrator", &spec, "")
        .unwrap();

    let error = session
        .run_completed(
            &core.native,
            "failed-turn",
            "trigger fixture failure",
            &AtomicBool::new(false),
        )
        .unwrap_err()
        .to_string();

    assert!(error.contains(EXECUTION_FAILED), "{error}");
    assert!(error.contains("fixture failure marker"), "{error}");
    assert!(error.contains("exited ("), "{error}");
    assert!(session.stop.load(Ordering::SeqCst));
    assert!(session.check_alive().is_err());
}

#[test]
fn live_cli_that_never_connects_is_cancellable_and_cleaned_up() {
    let dir = test_tempdir();
    let project = dir.path().join("project");
    std::fs::create_dir(&project).unwrap();
    let core = core(dir.path());
    let binary = dir.path().join("never-connect");
    let pid_file = dir.path().join("never-connect.pid");
    std::fs::write(
        &binary,
        format!(
            "#!/usr/bin/env python3\nimport os, time\nopen({:?}, 'w').write(str(os.getpid()))\nprint('fixture waiting without MCP', flush=True)\nwhile True: time.sleep(1)\n",
            pid_file.to_string_lossy()
        ),
    )
    .unwrap();
    std::fs::set_permissions(&binary, std::fs::Permissions::from_mode(0o755)).unwrap();
    let spec = agent::Spec {
        provider: crate::config::ProviderKind::Opencode,
        binary: binary.canonicalize().unwrap(),
        args: vec![],
        model: None,
        effort: None,
        cwd: project,
        runtime: core.state.clone(),
        add_dirs: vec![],

        resume: None,
    };
    let session = core
        .native
        .prepare_scoped(&core, "never-connect", "orchestrator", &spec, "")
        .unwrap();
    let output_deadline = Instant::now() + Duration::from_secs(120);
    while !terminal::tail(&session.screen, SCREEN_LINES).contains("fixture waiting without MCP") {
        assert!(Instant::now() < output_deadline, "fixture did not start");
        std::thread::sleep(Duration::from_millis(10));
    }
    let cancel = AtomicBool::new(false);
    let error = std::thread::scope(|scope| {
        scope.spawn(|| {
            std::thread::sleep(Duration::from_millis(300));
            assert!(session.check_alive().is_ok());
            cancel.store(true, Ordering::SeqCst);
        });
        session
            .run_completed(
                &core.native,
                "never-connect-turn",
                "must not be typed",
                &cancel,
            )
            .unwrap_err()
            .to_string()
    });
    assert_eq!(error, mcp::CANCELLED);
    assert!(!session.failed_before_start());
    assert!(!session.primed.load(Ordering::SeqCst));
    assert!(!session.gateway.connected());
    assert!(!session.stop.load(Ordering::SeqCst));
    assert!(Arc::ptr_eq(
        &session,
        &core
            .native
            .get("never-connect", "orchestrator")
            .unwrap()
            .unwrap()
    ));

    let pid: i32 = std::fs::read_to_string(pid_file).unwrap().parse().unwrap();
    core.native.shutdown().unwrap();
    drop(session);
    // Session drop must kill and reap a CLI that stayed alive through the
    // readiness failure, rather than leaving a daemon child behind.
    assert_eq!(unsafe { libc::kill(pid, 0) }, -1);
    assert!(
        core.native
            .get("never-connect", "orchestrator")
            .unwrap()
            .is_none()
    );
    let process_rows: i64 = core
        .store
        .db()
        .query_row("SELECT COUNT(*) FROM native_processes", [], |row| {
            row.get(0)
        })
        .unwrap();
    assert_eq!(process_rows, 0, "the timed-out CLI must be reaped");
}

#[test]
fn exited_cli_error_contains_the_raw_terminal_tail() {
    let dir = test_tempdir();
    let core = core(dir.path());
    let binary = dir.path().join("exit-agent");
    std::fs::write(
        &binary,
        "#!/bin/sh\nprintf 'provider detail 73\\n'\nexit 17\n",
    )
    .unwrap();
    std::fs::set_permissions(&binary, std::fs::Permissions::from_mode(0o755)).unwrap();
    let spec = agent::Spec {
        provider: crate::config::ProviderKind::Opencode,
        binary: binary.canonicalize().unwrap(),
        args: vec![],
        model: None,
        effort: None,
        cwd: dir.path().into(),
        runtime: core.state.clone(),
        add_dirs: vec![],

        resume: None,
    };
    let session = core
        .native
        .prepare_scoped(&core, "c", "orchestrator", &spec, "")
        .unwrap();

    // The first report of the exit already carries the last output.
    let deadline = Instant::now() + Duration::from_secs(60);
    let error = loop {
        if let Err(error) = session.check_alive() {
            break error.to_string();
        }
        assert!(
            Instant::now() < deadline,
            "the process should exit promptly"
        );
        std::thread::sleep(Duration::from_millis(1));
    };
    assert!(error.contains("opencode exited ("), "{error}");
    assert!(error.contains("provider detail 73"), "{error}");
    assert!(!error.contains("automatic retry"));

    // The CLI is already gone when its first turn runs: still a failed
    // startup, which the turn starts again.
    let error = session
        .run(
            &core.native,
            "first-turn",
            "never typed",
            &AtomicBool::new(false),
        )
        .unwrap_err()
        .to_string();
    assert!(error.contains("opencode exited ("), "{error}");
    assert!(session.failed_before_start(), "{error}");
    core.native.shutdown().unwrap();
}

#[test]
fn an_exit_is_reported_only_once_its_last_output_was_read() {
    for (name, late, cause) in [
        ("error", "provider detail 73", "[process_exit]"),
        ("login", "Not logged in", "[login_required]"),
    ] {
        let dir = test_tempdir();
        let core = core(dir.path());
        let binary = dir.path().join("exiting");
        std::fs::write(&binary, "#!/bin/sh\nexit 1\n").unwrap();
        std::fs::set_permissions(&binary, Permissions::from_mode(0o755)).unwrap();
        let spec = claude_spec(&core, dir.path(), binary);
        let session = core
            .native
            .prepare_scoped(&core, name, "orchestrator", &spec, "")
            .unwrap();
        terminal::print_late_for_test(&session.screen, late, Duration::from_millis(300));
        let until = Instant::now() + Duration::from_secs(60);
        let error = loop {
            if let Err(error) = session.check_alive() {
                break error.to_string();
            }
            assert!(Instant::now() < until, "{name}: the CLI did not exit");
        };
        assert!(error.starts_with(cause), "{name}: {error}");
        assert!(error.contains(late), "{name}: {error}");
        core.native.shutdown().unwrap();
    }
}

#[test]
fn a_silent_live_cli_is_not_failed_by_an_idle_budget() {
    let dir = test_tempdir();
    let core = core(dir.path());
    let binary = dir.path().join("hung-agent");
    std::fs::write(&binary, "#!/bin/sh\nprintf 'last words 41\\n'\nsleep 30\n").unwrap();
    std::fs::set_permissions(&binary, std::fs::Permissions::from_mode(0o755)).unwrap();
    let spec = agent::Spec {
        provider: crate::config::ProviderKind::Opencode,
        binary: binary.canonicalize().unwrap(),
        args: vec![],
        model: None,
        effort: None,
        cwd: dir.path().into(),
        runtime: core.state.clone(),
        add_dirs: vec![],

        resume: None,
    };
    let session = core
        .native
        .prepare_scoped(&core, "c", "orchestrator", &spec, "")
        .unwrap();

    let output_deadline = Instant::now() + Duration::from_secs(120);
    while !terminal::tail(&session.screen, SCREEN_LINES).contains("last words 41") {
        assert!(
            Instant::now() < output_deadline,
            "fixture output was not captured"
        );
        std::thread::sleep(Duration::from_millis(10));
    }

    std::thread::sleep(Duration::from_millis(500));
    assert!(session.check_alive().is_ok());
    core.native.shutdown().unwrap();
}

/// An interactive Claude double that answers each prompt, optionally showing
/// replayed history at startup and refusing every prompt with `after_prompt`.
fn claude_double(
    dir: &Path,
    history: Option<&str>,
    after_prompt: Option<&str>,
) -> std::path::PathBuf {
    let binary = dir.join("claude-double");
    std::fs::write(
        &binary,
        "#!/usr/bin/env python3\nimport json\nprint(json.dumps({'type':'text','part':{'text':'claude answer'}}))\n",
    )
    .unwrap();
    std::fs::set_permissions(&binary, std::fs::Permissions::from_mode(0o755)).unwrap();
    fixture::interactive(&binary);
    for (suffix, text) in [(".history", history), (".after_prompt", after_prompt)] {
        if let Some(text) = text {
            let mut path = binary.as_os_str().to_owned();
            path.push(suffix);
            std::fs::write(path, format!("{text}\n")).unwrap();
        }
    }
    binary.canonicalize().unwrap()
}

pub(super) fn claude_spec(core: &Core, dir: &Path, binary: std::path::PathBuf) -> agent::Spec {
    agent::Spec {
        provider: crate::config::ProviderKind::Claude,
        binary,
        args: vec![],
        model: None,
        effort: None,
        cwd: dir.into(),
        runtime: core.state.clone(),
        add_dirs: vec![],
        resume: None,
    }
}

const OLD_LIMIT: &str = "  ⎿  You've hit your 5-hour limit · resets 1:10pm (Europe/Warsaw)";

#[test]
fn provider_limit_parks_with_raw_reset_message() {
    let dir = test_tempdir();
    let core = core(dir.path());
    let binary = claude_double(
        dir.path(),
        None,
        Some("⎿  You've hit your 5-hour limit · resets 4pm"),
    );
    let session = core
        .native
        .prepare_scoped(
            &core,
            "synthetic",
            "orchestrator",
            &claude_spec(&core, dir.path(), binary),
            "",
        )
        .unwrap();
    let started = Instant::now();
    let block = parked(session.run(
        &core.native,
        "limit-turn",
        "Report",
        &AtomicBool::new(false),
    ));
    assert!(started.elapsed() < Duration::from_secs(60), "{block:?}");
    assert!(block.raw_line.contains("resets 4pm"), "{block:?}");
    assert!(!session.stop.load(Ordering::SeqCst));
    assert_eq!(
        block.submission_state,
        agent::SubmissionState::PossiblySubmitted
    );
}

#[test]
fn a_limit_replayed_from_resumed_history_does_not_fail_the_new_turn() {
    let dir = test_tempdir();
    let core = core(dir.path());
    let history = format!("> earlier prompt\n{OLD_LIMIT}");
    let binary = claude_double(dir.path(), Some(&history), None);
    let mut spec = claude_spec(&core, dir.path(), binary);
    spec.resume = Some("previous-session".into());
    let session = core
        .native
        .prepare_scoped(&core, "resumed", "orchestrator", &spec, "")
        .unwrap();
    let outcome = session
        .run_completed(
            &core.native,
            "after-reset",
            "Report",
            &AtomicBool::new(false),
        )
        .unwrap();
    assert_eq!(outcome.text, "claude answer");
    core.native.shutdown().unwrap();
}

#[test]
fn native_startup_quota_same_limit_after_prompt_reparks() {
    let dir = test_tempdir();
    let core = core(dir.path());
    let history = format!("> earlier prompt\n{OLD_LIMIT}");
    let binary = claude_double(dir.path(), Some(&history), Some(OLD_LIMIT));
    let mut spec = claude_spec(&core, dir.path(), binary);
    spec.resume = Some("previous-session".into());
    let session = core
        .native
        .prepare_scoped(&core, "still-limited", "orchestrator", &spec, "")
        .unwrap();
    let block = parked(session.run(
        &core.native,
        "same-window",
        "Report",
        &AtomicBool::new(false),
    ));
    assert!(block.raw_line.contains("resets 1:10pm"), "{block:?}");
    assert!(!session.stop.load(Ordering::SeqCst));
}

/// Opt-in live-provider acceptance probe. Uses only a synthetic directory.
/// Run once per provider with ANTISLOP_REAL_CLI_PROVIDER and --ignored.
#[test]
#[ignore = "requires installed authenticated provider CLI and may consume provider quota"]
fn real_cli_permission_policy_smoke() {
    let provider = match std::env::var("ANTISLOP_REAL_CLI_PROVIDER")
        .expect("set ANTISLOP_REAL_CLI_PROVIDER")
        .as_str()
    {
        "claude" => ProviderKind::Claude,
        "codex" => ProviderKind::Codex,
        "agy" => ProviderKind::Agy,
        "opencode" => ProviderKind::Opencode,
        "gemini" => ProviderKind::Gemini,
        _ => panic!("unsupported provider"),
    };
    let dir = test_tempdir();
    let core = core(dir.path());
    let project = dir.path().join("synthetic-project");
    std::fs::create_dir(&project).unwrap();
    std::fs::write(project.join("input.txt"), "synthetic input\n").unwrap();
    for role_kind in ["worker", "reviewer", "orchestrator"] {
        let mut spec = agent::Spec {
            provider,
            binary: agent::name(provider).into(),
            args: vec![],
            model: None,
            effort: None,
            cwd: project.clone(),
            runtime: core.state.clone(),
            add_dirs: vec![],
            resume: None,
        };
        for resumed in [false, true] {
            let role = format!("smoke-{role_kind}-{resumed}");
            let session = core
                .native
                .prepare_scoped(&core, "synthetic", &role, &spec, "")
                .unwrap();
            let cancel = Arc::new(AtomicBool::new(false));
            let timer_cancel = cancel.clone();
            let timer = std::thread::spawn(move || {
                for _ in 0..450 {
                    if timer_cancel.load(Ordering::SeqCst) {
                        return;
                    }
                    std::thread::sleep(Duration::from_millis(100));
                }
                timer_cancel.store(true, Ordering::SeqCst);
            });
            let instructions = "Write output.txt containing full-access, read it back, and finish_turn with text='probe passed'. Do not ask for permission.";
            let outcome = session.run_completed(
                &core.native,
                &format!("smoke-{resumed}"),
                instructions,
                &cancel,
            );
            cancel.store(true, Ordering::SeqCst);
            timer.join().unwrap();
            let outcome = outcome.unwrap_or_else(|error| {
                panic!(
                    "{provider:?} {role_kind} resume={resumed}: {error}; terminal: {}",
                    agent::persisted_error(&terminal::tail(&session.screen, 40))
                )
            });
            assert!(!outcome.text.contains("FAILED"), "{}", outcome.text);
            assert!(project.join("output.txt").exists());
            if !resumed {
                spec.resume = outcome.session;
                assert!(
                    spec.resume.is_some(),
                    "provider did not expose a resumable identity"
                );
            }
            core.native.shutdown().unwrap();
        }
    }
}

#[test]
fn a_provider_limit_parks_without_blocking_later_launches_or_restart() {
    use crate::config::{ProviderConfig, RoleKind, WorkKind};
    let directory = test_tempdir();
    let binary = claude_double(
        directory.path(),
        None,
        Some("You've hit your 5-hour limit · resets 4pm"),
    );
    let mut prompts = binary.as_os_str().to_owned();
    prompts.push(".prompts");
    let mut config =
        crate::config::Config::from_toml(include_str!("../../../examples/antislop.toml")).unwrap();
    config.providers.insert(
        ProviderKind::Claude,
        ProviderConfig {
            binary: binary.clone(),
            args: vec![],
            command: None,
        },
    );
    let profile = config.profiles.get_mut("agent").unwrap();
    profile.provider = ProviderKind::Claude;
    profile.binary = Some(binary);
    profile.command = None;
    profile.args.clear();
    profile.model = None;
    let state = directory.path().join("state");
    let core = Core::open(&state, config.clone()).unwrap();
    let conversation = core
        .store
        .create_conversation(directory.path().to_str().unwrap())
        .unwrap()
        .id;
    let probe = |core: &Arc<Core>, role: &str| {
        let setup = crate::lean::TurnSetup {
            session_policy: crate::lean::SessionPolicy::Independent,
            conversation: &conversation,
            plan_id: None,
            role: role.into(),
            profile: config
                .resolve(WorkKind::Orchestration, RoleKind::Orchestrator)
                .map(Into::into),
            cwd: directory.path().into(),
            add_dirs: vec![],

            upto_message: 0,
            recovery_origin: None,
            assignment: None,
            review_generation: None,
        };
        let cancel = AtomicBool::new(false);
        std::thread::scope(|scope| {
            let running = scope.spawn(|| {
                core.turn(setup, &cancel, |_, _| Ok("Synthetic limit probe".into()))
                    .unwrap()
            });
            let deadline = Instant::now() + Duration::from_secs(30);
            let parked = || {
                core.store
                    .last_turn(&conversation, role)
                    .unwrap()
                    .filter(|turn| turn.status == store::TurnStatus::Parked)
            };
            let turn = loop {
                if let Some(turn) = parked() {
                    break turn;
                }
                assert!(Instant::now() < deadline, "the limit never parked");
                std::thread::sleep(Duration::from_millis(20));
            };
            assert!(turn.error.is_none(), "a quota is not a failure");
            let park = core.store.parked_turn(&turn.id).unwrap().unwrap();
            assert!(park.raw_line.contains("resets 4pm"), "{park:?}");
            cancel.store(true, Ordering::SeqCst);
            assert!(running.join().unwrap().is_none());
        });
    };
    probe(&core, "first-limit-probe");
    probe(&core, "second-limit-probe");
    core.native.shutdown().unwrap();
    drop(core);
    let reopened = Core::open(&state, config.clone()).unwrap();
    probe(&reopened, "after-restart-limit-probe");
    assert_eq!(
        std::fs::read_to_string(prompts).unwrap().lines().count(),
        3,
        "each explicit turn reaches the CLI once; no persistent profile ban"
    );
}

#[test]
fn native_startup_quota_fresh_launch_parks_before_ready_without_a_write() {
    let dir = test_tempdir();
    let core = core(dir.path());
    let limit = "You've hit your 5-hour limit · resets 4pm";
    let binary = claude_double(dir.path(), Some(limit), None);
    let spec = claude_spec(&core, dir.path(), binary);
    let session = core
        .native
        .prepare_scoped(&core, "startup-quota", "orchestrator", &spec, "")
        .unwrap();
    let block = parked(session.run(
        &core.native,
        "startup-quota-turn",
        "must not be typed",
        &AtomicBool::new(false),
    ));
    assert_eq!(
        block.submission_state,
        agent::SubmissionState::ProvenUnsubmitted
    );
    assert!(block.raw_screen.contains("resets 4pm"), "{block:?}");
    assert!(!session.primed.load(Ordering::SeqCst));
    assert!(!session.stop.load(Ordering::SeqCst));
    let again = core
        .native
        .prepare_scoped(&core, "startup-quota", "orchestrator", &spec, "")
        .unwrap();
    assert!(
        Arc::ptr_eq(&session, &again),
        "a parked startup session must be reused"
    );
    core.native.shutdown().unwrap();
}

#[test]
fn native_startup_quota_resumed_live_refusal_parks_before_a_write() {
    // Printed below the composer that ends the history, or shown with the
    // menu of an active limit.
    for (name, after) in [
        ("boundary", format!("❯\n{OLD_LIMIT}")),
        ("menu", "❯ 1. Stop and wait for limit to reset".to_owned()),
    ] {
        let dir = test_tempdir();
        let core = core(dir.path());
        let history = format!("> earlier prompt\n{OLD_LIMIT}\n{after}");
        let binary = claude_double(dir.path(), Some(&history), None);
        let mut spec = claude_spec(&core, dir.path(), binary);
        spec.resume = Some("previous-session".into());
        let session = core
            .native
            .prepare_scoped(&core, name, "orchestrator", &spec, "")
            .unwrap();
        let block = parked(session.run(&core.native, name, "Report", &AtomicBool::new(false)));
        assert_eq!(
            block.submission_state,
            agent::SubmissionState::ProvenUnsubmitted
        );
        assert_eq!(block.prompt_origin, agent::PromptOrigin::Original);
        assert!(block.raw_line.contains("resets 1:10pm"), "{block:?}");
        assert!(!session.primed.load(Ordering::SeqCst));
        if name == "menu" {
            // The menu is still on screen and would take the prompt's keys.
            let again = parked(session.run(&core.native, name, "Report", &AtomicBool::new(false)));
            assert_eq!(
                again.submission_state,
                agent::SubmissionState::ProvenUnsubmitted
            );
            assert_eq!(again.prompt_origin, agent::PromptOrigin::Original);
            assert!(!session.primed.load(Ordering::SeqCst));
            let mut prompts = session.spec.binary.as_os_str().to_owned();
            prompts.push(".prompts");
            assert!(!Path::new(&prompts).exists(), "nothing may be typed");
        } else {
            // Trying again writes the prompt that was never sent: the line the
            // caller already got does not park it a second time.
            session
                .run_completed(&core.native, name, "Report", &AtomicBool::new(false))
                .unwrap();
            assert!(!session.parked());
            assert_eq!(
                session.submission_record().unwrap().origin,
                agent::PromptOrigin::Original
            );
        }
        core.native.shutdown().unwrap();
    }
}

#[test]
fn native_startup_quota_exited_cli_keeps_login_and_dialog_causes() {
    for (name, line, cause) in [
        ("limit", "You've hit your 5-hour limit", "[process_exit]"),
        ("login", "Not logged in", "[login_required]"),
        (
            "dialog",
            "Do you want to allow Bash?",
            "[unexpected_dialog]",
        ),
    ] {
        let dir = test_tempdir();
        let core = core(dir.path());
        let binary = dir.path().join("exiting");
        std::fs::write(&binary, format!("#!/bin/sh\necho \"{line}\"\nexit 1\n")).unwrap();
        std::fs::set_permissions(&binary, Permissions::from_mode(0o755)).unwrap();
        let session = core
            .native
            .prepare_scoped(
                &core,
                name,
                "orchestrator",
                &claude_spec(&core, dir.path(), binary),
                "",
            )
            .unwrap();
        let until = Instant::now() + Duration::from_secs(30);
        while session.terminal.lock().unwrap().exited().is_none() {
            assert!(Instant::now() < until, "{name}: the CLI did not exit");
            std::thread::sleep(Duration::from_millis(20));
        }
        let error = session.check_alive().unwrap_err().to_string();
        assert!(error.starts_with(cause), "{name}: {error}");
        core.native.shutdown().unwrap();
    }
}

#[test]
fn a_limit_printed_after_the_result_does_not_park_the_finished_turn() {
    let dir = test_tempdir();
    let core = core(dir.path());
    let binary = claude_double(dir.path(), None, None);
    let mut after = binary.as_os_str().to_owned();
    after.push(".after_result");
    std::fs::write(after, format!("{OLD_LIMIT}\n")).unwrap();
    let session = core
        .native
        .prepare_scoped(
            &core,
            "late-limit",
            "orchestrator",
            &claude_spec(&core, dir.path(), binary),
            "",
        )
        .unwrap();
    session
        .run_completed(&core.native, "done", "Report", &AtomicBool::new(false))
        .unwrap();
    let until = Instant::now() + Duration::from_secs(30);
    while !terminal::tail(&session.screen, SCREEN_LINES).contains("resets 1:10pm") {
        assert!(Instant::now() < until, "the limit was not printed");
        std::thread::sleep(Duration::from_millis(20));
    }
    // The serial idle wait makes this check after the result.
    assert_eq!(session.check_alive().unwrap(), Alive::Ready);
    core.native.shutdown().unwrap();
}

#[test]
fn native_startup_quota_leaves_a_login_screen_an_error() {
    let dir = test_tempdir();
    let core = core(dir.path());
    let binary = claude_double(dir.path(), Some("Not logged in · Please run /login"), None);
    let session = core
        .native
        .prepare_scoped(
            &core,
            "login",
            "orchestrator",
            &claude_spec(&core, dir.path(), binary),
            "",
        )
        .unwrap();
    let error = session
        .run(
            &core.native,
            "login-turn",
            "Report",
            &AtomicBool::new(false),
        )
        .unwrap_err()
        .to_string();
    assert!(error.contains("[login_required]"), "{error}");
    assert!(session.stop.load(Ordering::SeqCst));
    core.native.shutdown().unwrap();
}

#[test]
fn native_submission_state_durable_hook_precedes_pty_write() {
    let dir = test_tempdir();
    let core = core(dir.path());
    let spec = agent::Spec {
        provider: ProviderKind::Opencode,
        binary: opencode(dir.path()),
        args: vec![],
        model: None,
        effort: None,
        cwd: dir.path().into(),
        runtime: core.state.clone(),
        add_dirs: vec![],
        resume: None,
    };
    let session = core
        .native
        .prepare_scoped(&core, "durable-submit", "orchestrator", &spec, "")
        .unwrap();
    let records = Arc::new(Mutex::new(Vec::new()));
    let captured = records.clone();
    session
        .set_durable_submit_hook(Some(Arc::new(move |record| {
            captured.lock().unwrap().push(record);
            Ok(())
        })))
        .unwrap();
    let outcome = session.run_completed(
        &core.native,
        "durable-submit-turn",
        "hello",
        &AtomicBool::new(false),
    );
    assert!(outcome.is_ok(), "{outcome:?}");
    let records = records.lock().unwrap();
    assert_eq!(
        records.first().unwrap().state,
        agent::SubmissionState::PossiblySubmitted
    );
    assert_eq!(
        records.first().unwrap().origin,
        agent::PromptOrigin::Original
    );
    assert_eq!(
        records.last().unwrap().state,
        agent::SubmissionState::Completed
    );
    assert!(records.last().unwrap().completion_receipt.is_some());
    assert_eq!(
        session.submission_record().unwrap().state,
        agent::SubmissionState::Completed
    );
    core.native.shutdown().unwrap();
}

#[test]
fn native_submission_state_session_identity_is_verified_once() {
    let dir = test_tempdir();
    let core = core(dir.path());
    let binary = claude_double(dir.path(), Some("error: quota exceeded · resets 4pm"), None);
    let mut spec = claude_spec(&core, dir.path(), binary);
    spec.provider = ProviderKind::Opencode;
    let session = core
        .native
        .prepare_scoped(&core, "identity-quota", "orchestrator", &spec, "")
        .unwrap();
    assert_eq!(
        session.identity_discovery().unwrap().state,
        transport::IdentityState::Unbound
    );
    session.gateway.set_session_for_test("verified-late");
    let _ = parked(session.run(
        &core.native,
        "identity-quota-turn",
        "must not be typed",
        &AtomicBool::new(false),
    ));
    assert_eq!(session.identity().as_deref(), Some("verified-late"));
    session.gateway.set_session_for_test("different-late-id");
    assert_eq!(session.identity().as_deref(), Some("verified-late"));
    let discovery = session.identity_discovery().unwrap();
    assert_eq!(discovery.verified_id(), Some("verified-late"));
    assert!(discovery.evidence.iter().any(|evidence| matches!(
        evidence,
        transport::IdentityEvidence::Gateway(id) if id == "different-late-id"
    )));
    core.native.shutdown().unwrap();
}

#[test]
fn worktree_cleanup_defers_while_a_native_session_is_in_use() {
    let dir = test_tempdir();
    let core = core(dir.path());
    let registry = core.native.sessions.lock().unwrap();
    assert!(!core.native.retire_directory(dir.path()).unwrap());
    drop(registry);
    let spec = agent::Spec {
        provider: crate::config::ProviderKind::Opencode,
        binary: opencode(dir.path()),
        args: vec![],
        model: None,
        effort: None,
        cwd: dir.path().into(),
        runtime: core.state.clone(),
        add_dirs: vec![],

        resume: None,
    };
    let session = core
        .native
        .prepare_scoped(&core, "fixture", "orchestrator", &spec, "")
        .unwrap();
    assert!(!core.native.retire_directory(dir.path()).unwrap());
    let screen = core
        .terminal_open("fixture", "orchestrator", 80, 24, false)
        .unwrap();
    drop(session);
    assert!(
        !core.native.retire_directory(dir.path()).unwrap(),
        "an attached terminal retains its directory"
    );
    core.terminal_detach("fixture", "orchestrator", &screen.handle)
        .unwrap();
    assert!(core.native.retire_directory(dir.path()).unwrap());
    assert!(
        core.native
            .get("fixture", "orchestrator")
            .unwrap()
            .is_none()
    );
}

#[test]
fn polled_idle_session_survives_reap_but_detached_idle_session_is_collected() {
    let dir = test_tempdir();
    let core = core(dir.path());
    let spec = agent::Spec {
        provider: crate::config::ProviderKind::Opencode,
        binary: opencode(dir.path()),
        args: vec![],
        model: None,
        effort: None,
        cwd: dir.path().into(),
        runtime: core.state.clone(),
        add_dirs: vec![],
        resume: None,
    };
    let session = core
        .native
        .prepare_scoped(&core, "polled", "orchestrator", &spec, "")
        .unwrap();
    let screen = core
        .terminal_open("polled", "orchestrator", 80, 24, false)
        .unwrap();
    let age_touched = |session: &Session| {
        *session.touched.lock().unwrap() = Instant::now()
            .checked_sub(IDLE + Duration::from_secs(1))
            .expect("simulated idle session");
    };
    let assert_fresh = |session: &Session| {
        assert!(
            session.touched.lock().unwrap().elapsed() < IDLE,
            "real terminal activity refreshed the idle clock"
        );
    };
    // A real poll, changed or not, refreshes the session's idle clock.
    age_touched(&session);
    core.terminal_read("polled", "orchestrator", &screen.handle, screen.revision)
        .unwrap();
    assert_fresh(&session);
    // Accepted and deduplicated input do the same.
    age_touched(&session);
    core.terminal_input(
        "polled",
        "orchestrator",
        &screen.handle,
        1,
        crate::lean::terminal::Input::Scroll { lines: 0 },
    )
    .unwrap();
    assert_fresh(&session);
    age_touched(&session);
    core.terminal_input(
        "polled",
        "orchestrator",
        &screen.handle,
        1,
        crate::lean::terminal::Input::Scroll { lines: 0 },
    )
    .unwrap();
    assert_fresh(&session);
    // The handle is still fresh from that input, so an aged session clock
    // alone must not collect an attached, polled CLI.
    age_touched(&session);
    drop(session);
    core.native.reap_idle().unwrap();
    assert!(
        core.native.get("polled", "orchestrator").unwrap().is_some(),
        "an attached handle keeps an idle CLI through reap_idle"
    );
    // Detach, then age the clock: the abandoned session is collected, and a
    // later read keeps the existing missing-session failure.
    let session = core
        .native
        .get("polled", "orchestrator")
        .unwrap()
        .expect("attached session survived the reap");
    core.terminal_detach("polled", "orchestrator", &screen.handle)
        .unwrap();
    age_touched(&session);
    drop(session);
    core.native.reap_idle().unwrap();
    assert!(
        core.native.get("polled", "orchestrator").unwrap().is_none(),
        "a detached idle session remains eligible for collection"
    );
    assert!(
        core.terminal_read("polled", "orchestrator", &screen.handle, screen.revision)
            .unwrap_err()
            .to_string()
            .contains("native session ended")
    );
}

/// The screen a real CLI showed (see `tests/fixtures/approvals`), without the
/// fixture's header line.
fn dialog_text(fixture: &str) -> String {
    fixture.split_once('\n').unwrap().1.to_owned()
}

/// A Claude session whose CLI shows `dialog` when `when` (`startup` or `turn`)
/// comes, and records the one key it receives.
fn session_with_dialog(
    dir: &Path,
    when: &str,
    dialog: &str,
) -> (Arc<Core>, Arc<Session>, std::path::PathBuf) {
    let project = dir.join("project");
    std::fs::create_dir(&project).unwrap();
    let core = core(dir);
    let binary = opencode(dir);
    std::fs::write(binary.with_extension(format!("dialog.{when}")), dialog).unwrap();
    // The shim looks for `<script>.dialog.<when>` and records `<script>.keys`.
    let mut shown = binary.as_os_str().to_owned();
    shown.push(format!(".dialog.{when}"));
    std::fs::rename(binary.with_extension(format!("dialog.{when}")), shown).unwrap();
    let mut keys = binary.as_os_str().to_owned();
    keys.push(".keys");
    let spec = agent::Spec {
        provider: crate::config::ProviderKind::Claude,
        binary,
        args: vec![],
        model: None,
        effort: None,
        cwd: project,
        runtime: core.state.clone(),
        add_dirs: vec![],
        resume: None,
    };
    let session = core
        .native
        .prepare_scoped(&core, "c", "orchestrator", &spec, "")
        .unwrap();
    (core, session, std::path::PathBuf::from(keys))
}

fn run_turn(core: &Arc<Core>, session: &Arc<Session>) -> Result<agent::Outcome> {
    let (send, receive) = std::sync::mpsc::channel();
    let (core, session) = (core.clone(), session.clone());
    std::thread::spawn(move || {
        let _ = send.send(session.run(&core.native, "turn-1", "hello", &AtomicBool::new(false)));
    });
    let waited = receive.recv_timeout(Duration::from_secs(60));
    waited
        .expect("the turn must end")
        .map(|outcome| match outcome {
            agent::RunOutcome::Completed(outcome) => outcome,
            agent::RunOutcome::Parked(block) => panic!("unexpected Parked: {block:?}"),
        })
}

#[test]
fn a_pending_approval_dialog_suppresses_readiness_reminder_until_answered() {
    let dir = test_tempdir();
    let dialog = dialog_text(include_str!(
        "../../../tests/fixtures/approvals/claude/command.txt"
    ));
    let (core, session, keys) = session_with_dialog(dir.path(), "after_work", &dialog);
    let binary = dir.path().join("opencode");
    std::fs::write(binary.with_extension("wait_for_reminder"), "hold").unwrap();
    std::fs::write(binary.with_extension("readiness_work_signal"), "✻ Thinking").unwrap();

    let (approval_seen_tx, approval_seen_rx) = std::sync::mpsc::channel();
    let (release_approval_tx, release_approval_rx) = std::sync::mpsc::channel();
    let release_approval_rx = Mutex::new(release_approval_rx);
    session
        .set_approver(Arc::new(move |approval, _, shown| {
            let visible = shown();
            approval_seen_tx.send((approval.kind, visible)).unwrap();
            release_approval_rx
                .lock()
                .unwrap()
                .recv_timeout(Duration::from_secs(120))
                .map_err(|error| invalid(format!("test did not release approval: {error}")))?;
            Ok(approvals::Verdict::Choose("1".into()))
        }))
        .unwrap();

    let (result_tx, result_rx) = std::sync::mpsc::channel();
    let worker_core = core.clone();
    let worker_session = session.clone();
    std::thread::spawn(move || {
        let _ = result_tx.send(worker_session.run_completed(
            &worker_core.native,
            "approval-readiness-turn",
            "hello",
            &AtomicBool::new(false),
        ));
    });

    let (kind, visible) = approval_seen_rx
        .recv_timeout(Duration::from_secs(120))
        .expect("session should detect the fixture's visible approval dialog");
    assert_eq!(kind, approvals::Kind::Command);
    assert!(
        visible,
        "approver must be called while the actual dialog is shown"
    );
    std::thread::sleep(Duration::from_millis(350));
    assert!(
        !binary.with_extension("reminders").exists(),
        "no readiness reminder while an approval dialog is awaiting an answer"
    );

    release_approval_tx.send(()).unwrap();
    let outcome = result_rx
        .recv_timeout(Duration::from_secs(120))
        .unwrap_or_else(|error| {
            panic!(
                "answering approval should allow the ready CLI to continue: {error}; keys={:?}; reminders={:?}; screen=\n{}",
                std::fs::read(&keys).ok(),
                std::fs::read_to_string(binary.with_extension("reminders")).ok(),
                terminal::tail(&session.screen, 40),
            )
        })
        .unwrap();
    assert_eq!(outcome.text, "opencode answer");
    assert_eq!(std::fs::read(keys).unwrap(), b"1");
    let reminders = std::fs::read_to_string(binary.with_extension("reminders")).unwrap();
    assert_eq!(reminders.lines().count(), 1);
    assert!(reminders.contains("is still open"));
}

#[test]
fn a_dialog_at_startup_is_answered_with_the_chosen_keys_and_the_turn_goes_on() {
    let dir = test_tempdir();
    let dialog = dialog_text(include_str!(
        "../../../tests/fixtures/approvals/claude/command.txt"
    ));
    let (core, session, keys) = session_with_dialog(dir.path(), "startup", &dialog);
    let asked = Arc::new(Mutex::new(Vec::new()));
    let seen = asked.clone();
    session
        .set_approver(Arc::new(move |approval, _, _| {
            seen.lock().unwrap().push(approval.clone());
            Ok(approvals::Verdict::Choose("2".into()))
        }))
        .unwrap();
    let outcome = run_turn(&core, &session).unwrap();
    assert_eq!(outcome.text, "opencode answer");
    assert_eq!(std::fs::read(keys).unwrap(), b"2");
    let asked = asked.lock().unwrap();
    assert_eq!(asked.len(), 1, "a dialog is asked once, not per redraw");
    assert_eq!(asked[0].kind, approvals::Kind::Command);
    assert!(asked[0].summary.contains("touch"));
}

/// A session showing the repository trust dialog that was opened from the
/// agent's folder, with the runtime's own approver set for its conversation.
fn session_at_repository_trust(dir: &Path) -> (Arc<Core>, Arc<Session>, PathBuf) {
    let project = dir.join("project");
    let folder = project.to_str().unwrap();
    let dialog = dialog_text(include_str!(
        "../../../tests/fixtures/approvals/claude/trust_repository_live.txt"
    ))
    .replace("/private/tmp/claude358/lane", folder);
    let (core, session, keys) = session_with_dialog(dir, "startup", &dialog);
    let conversation = core.store.create_conversation(folder).unwrap().id;
    let turn = core
        .store
        .start_turn(&conversation, "worker:t1", "claude", 0, None)
        .unwrap();
    session
        .set_approver(approver(
            &core,
            &conversation,
            "worker:t1",
            &turn.id,
            &session.spec,
        ))
        .unwrap();
    (core, session, keys)
}

/// Answers the first approval that is open for the user.
fn answer_as_user(core: Arc<Core>, choice: &'static str) -> thread::JoinHandle<()> {
    thread::spawn(move || {
        let until = Instant::now() + Duration::from_secs(60);
        loop {
            let open = core.store.db().query_row(
                "SELECT conversation_id,id FROM approvals WHERE state='open' AND decider='user'",
                [],
                |row| Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?)),
            );
            if let Ok((conversation, request)) = open {
                core.answer_approval(&conversation, &request, choice)
                    .unwrap();
                return;
            }
            assert!(Instant::now() < until, "no approval was opened");
            thread::sleep(Duration::from_millis(20));
        }
    })
}

#[test]
fn a_repository_trust_dialog_waits_for_the_user_and_gets_their_keys() {
    for (choice, pressed) in [("2", b"\x1b[B\r".as_slice()), ("1", b"\r")] {
        let dir = test_tempdir();
        let (core, session, keys) = session_at_repository_trust(dir.path());
        let user = answer_as_user(core.clone(), choice);
        run_turn(&core, &session).unwrap();
        user.join().unwrap();
        assert_eq!(fs::read(keys).unwrap(), pressed);
    }
}

#[test]
fn a_dialog_in_the_middle_of_a_turn_is_answered_too() {
    let dir = test_tempdir();
    let dialog = dialog_text(include_str!(
        "../../../tests/fixtures/approvals/claude/command.txt"
    ));
    let (core, session, keys) = session_with_dialog(dir.path(), "turn", &dialog);
    session
        .set_approver(Arc::new(|_, _, _| {
            Ok(approvals::Verdict::Choose("1".into()))
        }))
        .unwrap();
    let outcome = run_turn(&core, &session).unwrap();
    assert_eq!(outcome.text, "opencode answer");
    assert_eq!(std::fs::read(keys).unwrap(), b"1");
}

#[test]
fn a_dialog_answered_in_the_terminal_gets_no_keys_from_the_runtime() {
    let dir = test_tempdir();
    let dialog = dialog_text(include_str!(
        "../../../tests/fixtures/approvals/claude/command.txt"
    ));
    let (core, session, keys) = session_with_dialog(dir.path(), "turn", &dialog);
    let screen = session.screen.clone();
    session
        .set_approver(Arc::new(move |approval, _, shown| {
            // The user presses 4 in the attached view.
            terminal::Session::press(&screen, &[approvals::Key::Char('4')]).unwrap();
            let until = Instant::now() + Duration::from_secs(120);
            while shown() && Instant::now() < until {
                std::thread::sleep(Duration::from_millis(20));
            }
            assert!(!shown(), "{approval:?}");
            Ok(approvals::Verdict::AnsweredInTerminal)
        }))
        .unwrap();
    let outcome = run_turn(&core, &session).unwrap();
    assert_eq!(outcome.text, "opencode answer");
    assert_eq!(std::fs::read(keys).unwrap(), b"4");
}

#[test]
fn a_dialog_nobody_is_set_to_answer_fails_loudly_with_the_screen() {
    let dir = test_tempdir();
    let dialog = dialog_text(include_str!(
        "../../../tests/fixtures/approvals/claude/command.txt"
    ));
    let (core, session, _) = session_with_dialog(dir.path(), "startup", &dialog);
    let error = run_turn(&core, &session).unwrap_err().to_string();
    assert!(error.contains("[unexpected_dialog]"), "{error}");
    assert!(error.contains("Do you want to proceed?"), "{error}");
}

/// Drives a real CLI through approval dialogs: every dialog is logged with the
/// raw screen to `ANTISLOP_APPROVAL_LOG`, and the first allowing choice is
/// pressed. Run once per provider with ANTISLOP_REAL_CLI_PROVIDER and --ignored.
#[test]
#[ignore = "requires installed authenticated provider CLI and may consume provider quota"]
fn real_cli_approval_dialogs_are_recognized_and_answered() {
    let provider = match std::env::var("ANTISLOP_REAL_CLI_PROVIDER")
        .expect("set ANTISLOP_REAL_CLI_PROVIDER")
        .as_str()
    {
        "claude" => ProviderKind::Claude,
        "codex" => ProviderKind::Codex,
        "opencode" => ProviderKind::Opencode,
        "agy" => ProviderKind::Agy,
        "gemini" => ProviderKind::Gemini,
        _ => panic!("unsupported provider"),
    };
    let log = std::env::var("ANTISLOP_APPROVAL_LOG").expect("set ANTISLOP_APPROVAL_LOG");
    let dir = test_tempdir();
    let core = core(dir.path());
    let project = dir.path().join("project");
    std::fs::create_dir(&project).unwrap();
    std::process::Command::new("git")
        .arg("init")
        .arg("-q")
        .current_dir(&project)
        .status()
        .unwrap();
    let outside = dir.path().join("outside");
    std::fs::create_dir(&outside).unwrap();
    let spec = agent::Spec {
        provider,
        binary: std::env::var("ANTISLOP_REAL_CLI_BINARY")
            .map_or_else(|_| agent::name(provider).into(), Into::into),
        args: std::env::var("ANTISLOP_REAL_CLI_ARGS")
            .map(|args| args.split_whitespace().map(str::to_owned).collect())
            .unwrap_or_default(),
        model: std::env::var("ANTISLOP_REAL_CLI_MODEL").ok(),
        effort: None,
        cwd: project.clone(),
        runtime: core.state.clone(),
        add_dirs: vec![],
        resume: None,
    };
    let session = core
        .native
        .prepare_scoped(&core, "live", "orchestrator", &spec, "")
        .unwrap();
    let screen = session.screen.clone();
    session
        .set_approver(Arc::new(move |approval, _, _| {
            use std::io::Write;
            let mut file = std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(&log)
                .unwrap();
            writeln!(
                file,
                "=== {:?} {:?}\n{}\n--- choices: {:?}\n--- screen:\n{}\n",
                provider,
                approval.kind,
                approval.summary,
                approval
                    .choices
                    .iter()
                    .map(|choice| (&choice.id, &choice.label, choice.decision))
                    .collect::<Vec<_>>(),
                terminal::tail(&screen, 40)
            )
            .unwrap();
            // ANTISLOP_REAL_CLI_PICK=always exercises the non-first choice.
            let wanted = if std::env::var("ANTISLOP_REAL_CLI_PICK").as_deref() == Ok("always")
                && approval
                    .choices
                    .iter()
                    .any(|choice| choice.decision == approvals::Decision::AllowAlways)
            {
                approvals::Decision::AllowAlways
            } else {
                approvals::Decision::Allow
            };
            let allow = approval
                .choices
                .iter()
                .find(|choice| choice.decision == wanted)
                .expect("an allowing choice");
            Ok(approvals::Verdict::Choose(allow.id.clone()))
        }))
        .unwrap();
    let cancel = Arc::new(AtomicBool::new(false));
    let timer_cancel = cancel.clone();
    let watched = session.screen.clone();
    let stuck_log = format!("{}.stuck", std::env::var("ANTISLOP_APPROVAL_LOG").unwrap());
    std::thread::spawn(move || {
        // A screen that stops changing is a dialog nobody recognized: keep it.
        let mut last = String::new();
        for tick in 0..24 {
            std::thread::sleep(Duration::from_secs(10));
            let now = terminal::tail(&watched, 40);
            if now == last && tick > 3 {
                let _ = std::fs::write(&stuck_log, &now);
            }
            last = now;
        }
        timer_cancel.store(true, Ordering::SeqCst);
    });
    let target = outside.join("probe.txt");
    let prompt = format!(
        "Run exactly this shell command: touch {} . Then end the turn with finish_turn, text='probe passed'.",
        target.display()
    );
    let outcome = session.run_completed(&core.native, "live-turn", &prompt, &cancel);
    cancel.store(true, Ordering::SeqCst);
    let outcome = outcome.unwrap_or_else(|error| {
        panic!(
            "{provider:?}: {error}; terminal: {}",
            terminal::tail(&session.screen, 40)
        )
    });
    assert!(
        target.exists(),
        "the approved command ran: {}",
        outcome.text
    );
}

#[test]
#[ignore = "requires installed authenticated Claude Code 2.1.353 with ANTISLOP_REAL_CLI_ARGS=\"--permission-mode manual\" and may consume provider quota"]
fn claude_2_1_353_production_approver_pty_smoke() {
    let dir = test_tempdir();
    let core = core(dir.path());
    let project = dir.path().join("project");
    fs::create_dir(&project).unwrap();
    let outside = dir.path().join("outside");
    fs::create_dir(&outside).unwrap();
    let conversation = core
        .store
        .create_conversation(project.to_str().unwrap())
        .unwrap()
        .id;
    let spec = agent::Spec {
        provider: ProviderKind::Claude,
        binary: "claude".into(),
        args: env::var("ANTISLOP_REAL_CLI_ARGS")
            .map(|args| args.split_whitespace().map(str::to_owned).collect())
            .unwrap_or_default(),
        model: None,
        effort: None,
        cwd: project.clone(),
        runtime: core.state.clone(),
        add_dirs: vec![],
        resume: None,
    };
    let session = core
        .native
        .prepare_scoped(&core, &conversation, "orchestrator", &spec, "")
        .unwrap();
    session
        .set_approver(approver(
            &core,
            &conversation,
            "orchestrator",
            "live-turn",
            &spec,
        ))
        .unwrap();
    let target = outside.join("probe.txt");
    let prompt = format!(
        "Run exactly this shell command: touch {} . Then end the turn with finish_turn, text='probe passed'.",
        target.display()
    );
    let cancel = Arc::new(AtomicBool::new(false));
    let (send, receive) = mpsc::channel();
    let worker = session.clone();
    let registry = core.clone();
    let worker_cancel = cancel.clone();
    thread::spawn(move || {
        let outcome = worker.run_completed(&registry.native, "live-turn", &prompt, &worker_cancel);
        let _ = send.send(outcome);
    });
    let mut request = None;
    for _ in 0..600 {
        request = core
            .store
            .db()
            .query_row(
                "SELECT id FROM approvals WHERE conversation_id=?1 AND state='open'",
                [&conversation],
                |row| row.get::<_, String>(0),
            )
            .ok();
        if request.is_some() {
            break;
        }
        thread::sleep(Duration::from_millis(200));
    }
    let request = request.expect("Bash dialog reached the user");
    let (kind, decider, summary): (String, String, String) = core
        .store
        .db()
        .query_row(
            "SELECT kind,decider,summary FROM approvals WHERE id=?1",
            [&request],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )
        .unwrap();
    eprintln!("approval request {request}: kind={kind} decider={decider} summary={summary:?}");
    assert_eq!(kind, "command");
    assert_eq!(decider, "user");
    core.answer_approval(&conversation, &request, "1").unwrap();
    let outcome = receive
        .recv_timeout(Duration::from_secs(120))
        .expect("turn completes")
        .unwrap();
    assert!(target.exists(), "approved command ran: {}", outcome.text);
    assert!(
        !terminal::tail(&session.screen, 40).contains("Do you want to proceed?"),
        "answered dialog disappeared"
    );
    let (state, choice, _) = core.store.approval_state(&request).unwrap();
    eprintln!("approval resolved: state={state} choice={choice:?}");
    assert_eq!(state, "answered");
    assert_eq!(choice.as_deref(), Some("1"));
}

#[test]
fn session_completion_releases_its_clis_and_preserves_other_conversations() {
    let dir = test_tempdir();
    let core = core(dir.path());
    let spec = agent::Spec {
        provider: crate::config::ProviderKind::Opencode,
        binary: opencode(dir.path()),
        args: vec![],
        model: None,
        effort: None,
        cwd: dir.path().into(),
        runtime: core.state.clone(),
        add_dirs: vec![],
        resume: None,
    };
    let first = core
        .native
        .prepare_scoped(&core, "finished", "orchestrator", &spec, "")
        .unwrap();
    let foreign = core
        .native
        .prepare_scoped(&core, "other", "orchestrator", &spec, "")
        .unwrap();
    assert!(
        !core.native.retire_conversation("finished").unwrap(),
        "an in-flight reference fences cleanup"
    );
    drop(first);
    assert!(core.native.retire_conversation("finished").unwrap());
    assert!(
        core.native
            .get("finished", "orchestrator")
            .unwrap()
            .is_none()
    );
    assert!(core.native.get("other", "orchestrator").unwrap().is_some());
    foreign.check_alive().unwrap();
}

#[test]
fn pi_pty_executes_shipped_extension_and_terminal_prose_does_not_finish_the_turn() {
    for wrapped in [false, true] {
        let dir = test_tempdir();
        let core = core(dir.path());
        let script = dir.path().join("pi");
        let adapter_fixture =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/support/pi_extension.mjs");
        // The wrapper has the same argv forwarding contract as a configured command.
        let prefix = if wrapped {
            "[ \"$1\" = launch ] && [ \"$2\" = pi ] || exit 2\nshift 2\n"
        } else {
            ""
        };
        std::fs::write(
            &script,
            format!(
                "#!/bin/sh\n{prefix}exec node '{}' \"$@\"\n",
                adapter_fixture.display()
            ),
        )
        .unwrap();
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
        let release = dir.path().join("release");
        let spec = agent::Spec {
            provider: crate::config::ProviderKind::Pi,
            binary: script,
            args: [
                if wrapped {
                    vec!["launch".into(), "pi".into(), "--tools-first".into()]
                } else {
                    vec![]
                },
                vec![
                    "--interactive".into(),
                    "--release".into(),
                    release.to_str().unwrap().into(),
                ],
            ]
            .concat(),
            model: Some("fixture/model".into()),
            effort: Some("high".into()),
            cwd: dir.path().into(),
            runtime: core.state.clone(),
            add_dirs: vec![],
            resume: None,
        };
        let session = core
            .native
            .prepare_scoped(&core, "c", "worker:task", &spec, "")
            .unwrap();
        session
            .set_tool_handler(Arc::new(|name, args| {
                assert_eq!(name, "complete");
                assert_eq!(args["report"], "adapter result");
                Ok(json!({"recorded":true}))
            }))
            .unwrap();
        let cancel = Arc::new(AtomicBool::new(false));
        let worker_cancel = cancel.clone();
        let worker = session.clone();
        let (send, receive) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let outcome = worker.run_completed(&core.native, "current", "hello", &worker_cancel);
            let _ = send.send(outcome);
        });
        let deadline = Instant::now() + Duration::from_secs(120);
        while !terminal::tail(&session.screen, SCREEN_LINES)
            .contains("terminal prose is not a result")
        {
            if Instant::now() >= deadline {
                cancel.store(true, Ordering::SeqCst);
                panic!(
                    "Pi fixture failed: {}",
                    terminal::tail(&session.screen, SCREEN_LINES)
                );
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        assert!(
            receive.try_recv().is_err(),
            "terminal prose must leave the turn open"
        );
        std::fs::write(release, "accept").unwrap();
        let outcome = receive.recv_timeout(Duration::from_secs(120));
        if outcome.is_err() {
            cancel.store(true, Ordering::SeqCst);
        }
        assert_eq!(
            serde_json::from_str::<serde_json::Value>(&outcome.unwrap().unwrap().text).unwrap()["report"],
            "adapter result"
        );
        assert!(session.gateway.connected());
        assert!(session.identity().unwrap().ends_with(".jsonl"));
    }
}

#[test]
fn interview_reframing_retires_a_primed_pi_session_before_the_fresh_launch() {
    let dir = test_tempdir();
    let core = core(dir.path());
    let spec = pi_lifecycle_spec(&core, dir.path(), false);
    let prepare = || {
        core.native
            .prepare_scoped(&core, "c", "orchestrator", &spec, "")
    };
    let first = prepare().unwrap();
    first.primed.store(true, Ordering::SeqCst);
    *first.identity.lock().unwrap() = Some("reframing.jsonl".into());
    // Without retirement Pi refuses a fresh launch over a primed session.
    let refused = prepare().err().expect("the primed session is guarded");
    assert!(refused.to_string().contains("already has context"));
    core.native.retire_role("c", "orchestrator").unwrap();
    let fresh = prepare().unwrap();
    assert!(!Arc::ptr_eq(&first, &fresh));
    assert_ne!(fresh.identity().as_deref(), Some("reframing.jsonl"));
}

fn pi_lifecycle_spec(core: &Core, directory: &Path, wrapped: bool) -> agent::Spec {
    let script = directory.join(if wrapped { "unsloth" } else { "pi-lifecycle" });
    let fixture = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/support/pi_extension.mjs");
    let prefix = if wrapped {
        "[ \"$1\" = start ] && [ \"$2\" = pi ] || exit 2\nshift 2\n"
    } else {
        ""
    };
    let invocation = if wrapped {
        "exec 3<&0\nnode"
    } else {
        "exec node"
    };
    let wait = if wrapped { " <&3 &\nwait $!" } else { "" };
    std::fs::write(
        &script,
        format!(
            "#!/bin/sh\n{prefix}{invocation} '{}' \"$@\"{wait}\n",
            fixture.display()
        ),
    )
    .unwrap();
    std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
    let mut args: Vec<String> = if wrapped {
        vec!["start".into(), "pi".into()]
    } else {
        vec![]
    };
    args.extend(
        [
            "--interactive",
            "--lifecycle",
            "--model",
            "unsloth/Qwen3.8-Flash-Next-GGUF:UD-Q4_K_XL",
            "--context-length",
            "200000",
            "--reasoning",
            "auto",
        ]
        .map(str::to_owned),
    );
    agent::Spec {
        provider: crate::config::ProviderKind::Pi,
        binary: script,
        args,
        model: None,
        effort: None,
        cwd: directory.into(),
        runtime: core.state.clone(),
        add_dirs: vec![],
        resume: None,
    }
}

fn pi_fixture_handler(session: &Session) {
    session
        .set_tool_handler(Arc::new(|_, _| Ok(json!({"recorded":true}))))
        .unwrap();
}

#[test]
fn single_agent_closes_the_previous_cli_before_launching_another_role() {
    let dir = test_tempdir();
    let core = core(dir.path());
    let mut config = (*core.config_snapshot()).clone();
    config.policy.single_agent = true;
    core.replace_config(config);
    let spec = pi_lifecycle_spec(&core, dir.path(), false);

    let planner = core
        .native
        .prepare_scoped(&core, "serial", "planner", &spec, "")
        .unwrap();
    let research = core
        .native
        .prepare_scoped(&core, "serial", "planning-research:fixture", &spec, "")
        .unwrap();

    assert!(planner.check_alive().is_err());
    assert!(research.check_alive().is_ok());
    let processes: i64 = core
        .store
        .db()
        .query_row("SELECT COUNT(*) FROM native_processes", [], |row| {
            row.get(0)
        })
        .unwrap();
    assert_eq!(processes, 1);
}

#[test]
fn pi_and_unsloth_keep_context_across_cancel_failure_and_restart() {
    for wrapped in [false, true] {
        let dir = test_tempdir();
        let core = core(dir.path());
        let mut spec = pi_lifecycle_spec(&core, dir.path(), wrapped);
        let session = core
            .native
            .prepare_scoped(&core, "pi-life", "worker:task", &spec, "")
            .unwrap();
        pi_fixture_handler(&session);
        let cancel = AtomicBool::new(false);
        let lease = core
            .execution
            .enter("first", "pi-life", "worker:task", &cancel)
            .unwrap();
        let first = session
            .run_completed(
                &core.native,
                "first",
                "fixture-finish-without-tool",
                &cancel,
            )
            .unwrap();
        drop(lease);
        let error = core
            .native
            .prepare_scoped(&core, "pi-life", "worker:task", &spec, "")
            .err()
            .expect("the same execution scope requires its recorded Pi identity");
        assert!(
            error.to_string().contains("resume its recorded JSONL"),
            "{error}"
        );
        spec.resume = first.session.clone();
        let same = core
            .native
            .prepare_scoped(&core, "pi-life", "worker:task", &spec, "")
            .unwrap();
        assert!(Arc::ptr_eq(&same, &session));
        let attached = core
            .terminal_open("pi-life", "worker:task", 80, 24, false)
            .unwrap();
        core.terminal_read("pi-life", "worker:task", &attached.handle, 0)
            .unwrap();
        core.terminal_detach("pi-life", "worker:task", &attached.handle)
            .unwrap();
        assert_eq!(session.identity(), spec.resume);
        let cancel = Arc::new(AtomicBool::new(false));
        let worker_cancel = cancel.clone();
        let worker = same.clone();
        let worker_core = core.clone();
        let (send, receive) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let _ = send.send(worker.run_completed(
                &worker_core.native,
                "cancelled",
                "fixture-delay-start fixture-wait",
                &worker_cancel,
            ));
        });
        let deadline = Instant::now() + Duration::from_secs(120);
        while !terminal::tail(&session.screen, SCREEN_LINES).contains("queued cancelled") {
            assert!(
                Instant::now() < deadline,
                "{}",
                terminal::tail(&session.screen, SCREEN_LINES)
            );
            std::thread::sleep(Duration::from_millis(20));
        }
        cancel.store(true, Ordering::SeqCst);
        assert_eq!(
            receive
                .recv_timeout(Duration::from_secs(120))
                .unwrap()
                .unwrap_err()
                .to_string(),
            mcp::CANCELLED
        );
        let following = session
            .run_completed(
                &core.native,
                "following",
                "fixture-work-across-ticks",
                &AtomicBool::new(false),
            )
            .unwrap();
        assert_eq!(following.session, first.session);
        let error = session
            .run_completed(
                &core.native,
                "exit",
                "fixture-exit",
                &AtomicBool::new(false),
            )
            .unwrap_err()
            .to_string();
        assert!(
            error.contains("process_exit") && error.contains('7'),
            "{error}"
        );
        drop(same);
        drop(session);
        core.native.shutdown().unwrap();
        // Reopen the actual durable store through Core's daemon recovery path.
        let conversation = core
            .store
            .create_conversation(dir.path().to_str().unwrap())
            .unwrap();
        let saved = core
            .store
            .start_turn(&conversation.id, "worker:recovery", "pi", 0, None)
            .unwrap();
        core.store
            .set_session(&saved.id, spec.resume.as_deref().unwrap())
            .unwrap();
        core.store
            .append_event(
                &conversation.id,
                Some(&saved.id),
                None,
                "agent_final",
                &json!({"text":first.text}),
            )
            .unwrap();
        core.store
            .finish_turn(&saved.id, store::TurnStatus::Done, None)
            .unwrap();
        let interrupted = core
            .store
            .start_turn(&conversation.id, "worker:recovery", "pi", 0, None)
            .unwrap();
        drop(core);
        let core = self::core(dir.path());
        assert_eq!(
            core.store
                .last_turn(&conversation.id, "worker:recovery")
                .unwrap()
                .unwrap()
                .status,
            store::TurnStatus::Interrupted
        );
        assert!(
            core.store
                .events_since(&conversation.id, 0, 100)
                .unwrap()
                .iter()
                .any(|event| event.kind == "agent_final" && event.payload["text"] == first.text)
        );
        assert_ne!(saved.id, interrupted.id);
        let restarted = core
            .native
            .prepare_scoped(&core, "pi-life", "worker:task", &spec, "")
            .unwrap();
        pi_fixture_handler(&restarted);
        let resumed = restarted
            .run_completed(&core.native, "resumed", "continue", &AtomicBool::new(false))
            .unwrap();
        assert_eq!(resumed.session, first.session);
        let history = std::fs::read_to_string(first.session.unwrap()).unwrap();
        for turn in ["first", "cancelled", "following", "exit", "resumed"] {
            assert!(history.contains(turn), "missing {turn}");
        }
        let error = restarted
            .run_completed(
                &core.native,
                "malformed",
                "fixture-malformed fixture-wait",
                &AtomicBool::new(false),
            )
            .unwrap_err()
            .to_string();
        assert!(error.contains("Pi extension:"), "{error}");
        assert_eq!(
            serde_json::from_str::<serde_json::Value>(&first.text).unwrap()["report"],
            "adapter result"
        );
    }
}

#[test]
fn pi_core_rounds_continue_and_startup_retry_binds_only_the_ready_session() {
    use crate::config::{RoleKind, WorkKind};
    use crate::lean::{SessionPolicy, TurnSetup};
    for wrapped in [false, true] {
        let dir = test_tempdir();
        let core = core(dir.path());
        let mut config = (*core.config_snapshot()).clone();
        config.policy.single_agent = true;
        core.replace_config(config);
        let spec = pi_lifecycle_spec(&core, dir.path(), wrapped);
        let attempts = dir.path().join("launches.jsonl");
        let marker = dir.path().join("first-launch-failed");
        let script = std::fs::read_to_string(&spec.binary).unwrap();
        let retry = format!(
            "printf '%s\\n' \"$ANTISLOP_PI_EXPECTED\" >> {attempts:?}\nif [ ! -e {marker:?} ]; then touch {marker:?}; printf 'Pi startup failed before prompt\\n'; exit 19; fi\n"
        );
        std::fs::write(
            &spec.binary,
            script.replacen("#!/bin/sh\n", &format!("#!/bin/sh\n{retry}"), 1),
        )
        .unwrap();
        let conversation = core
            .store
            .create_conversation(dir.path().to_str().unwrap())
            .unwrap()
            .id;
        let mut task = core.store.add_plan(&conversation, &[json!({"id":"pi-rounds","title":"Pi rounds","goal":"Preserve round isolation and startup recovery","kind":"analysis","change_kind":"none","acceptance_criteria":[{"id":"C1","text":"The fixture reports its result"}]})]).unwrap().remove(0);
        let role = format!("worker:{}", task.id);
        let mut profile = core
            .config_snapshot()
            .resolve(WorkKind::Analysis, RoleKind::Executor)
            .unwrap();
        profile.provider = crate::config::ProviderKind::Pi;
        profile.binary = spec.binary.clone();
        profile.args = spec.args.clone();
        profile.model = None;
        let mut histories = Vec::new();
        for round in 1..=2 {
            task.round = round;
            core.store.update_task(&task).unwrap();
            let mut previous = None;
            for _ in 0..2 {
                let setup = TurnSetup {
                    session_policy: SessionPolicy::TaskRound {
                        task: task.id.clone(),
                        round,
                    },
                    conversation: &conversation,
                    plan_id: Some(task.plan_id.clone()),
                    role: role.clone(),
                    profile: Ok(profile.clone().into()),
                    cwd: dir.path().into(),
                    add_dirs: vec![],
                    upto_message: 0,
                    recovery_origin: None,
                    assignment: None,
                    review_generation: None,
                };
                let answer = core
                    .turn(setup, &AtomicBool::new(false), |_, inputs| {
                        let body = "a👩‍💻é".repeat(3000);
                        let index = inputs.block(
                            "Fixture contract",
                            &body,
                            crate::lean::agent_tools::turn_inputs::ReadFor::Work,
                        );
                        Ok(format!(
                            "Complete the fixture task. fixture-read-input\n{index}"
                        ))
                    })
                    .unwrap()
                    .unwrap_or_else(|| {
                        panic!(
                            "startup retry failed: {:?}",
                            core.store
                                .last_turn(&conversation, &role)
                                .unwrap()
                                .unwrap()
                                .error
                        )
                    });
                assert_eq!(
                    serde_json::from_str::<serde_json::Value>(&answer).unwrap()["report"],
                    "adapter result"
                );
                let turn = core.store.last_turn(&conversation, &role).unwrap().unwrap();
                assert_eq!(turn.status, store::TurnStatus::Done);
                let context = core
                    .store
                    .run_context(&conversation, &turn.id)
                    .unwrap()
                    .unwrap();
                assert_eq!(context.provider_session_id, turn.session_id);
                if let Some(previous) = previous.replace(turn.session_id.clone()) {
                    assert_eq!(previous, turn.session_id);
                }
            }
            histories.push(previous.unwrap().unwrap());
        }
        assert_eq!(histories[0], histories[1], "the next round continues");
        for path in &histories {
            assert!(
                std::fs::read_to_string(path)
                    .unwrap()
                    .contains("Complete the fixture task")
            );
        }
        let launches = std::fs::read_to_string(attempts)
            .unwrap()
            .lines()
            .map(|line| serde_json::from_str::<serde_json::Value>(line).unwrap())
            .collect::<Vec<_>>();
        // The current run_cli policy retires a worker CLI after each
        // successful turn; each explicit turn therefore has its own process,
        // while the provider session is resumed within a round.
        assert_eq!(
            launches.len(),
            5,
            "one failed startup and one process per successful turn, retired after its result"
        );
        assert!(
            histories
                .iter()
                .all(|path| launches[0]["session_file"] != *path),
            "the failed startup's session was bound"
        );
        for (launch, history) in launches[1..].chunks(2).zip(&histories) {
            assert_eq!(launch[0]["session_file"], *history);
            assert_eq!(launch[1]["session_file"], *history);
        }
        let events = core.store.events_since(&conversation, 0, 1000).unwrap();
        assert_eq!(
            events
                .iter()
                .filter(|event| event.kind == "planning_progress"
                    && event.payload["text"]
                        .as_str()
                        .is_some_and(|text| text.contains("attempt 1")))
                .count(),
            1
        );
        assert!(
            !core
                .store
                .sessions(&conversation)
                .unwrap()
                .iter()
                .any(|turn| turn.status == "running")
        );
        core.native.shutdown().unwrap();
    }
}

#[test]
#[ignore = "runs installed unsloth and the exact requested model; requires ANTISLOP_PI_PROBE_DIRECTORY outside checkout"]
fn installed_unsloth_exact_profile_lifecycle_probe() {
    let directory =
        std::env::var("ANTISLOP_PI_PROBE_DIRECTORY").expect("durable evidence directory required");
    let directory = Path::new(&directory);
    std::fs::create_dir_all(directory).unwrap();
    let core = core(directory);
    let args = [
        "start",
        "pi",
        "--model",
        "unsloth/Qwen3.8-Flash-Next-GGUF:UD-Q4_K_XL",
        "--context-length",
        "200000",
    ]
    .map(str::to_owned)
    .into();
    let mut spec = agent::Spec {
        provider: crate::config::ProviderKind::Pi,
        binary: "unsloth".into(),
        args,
        model: None,
        effort: Some("low".into()),
        cwd: directory.into(),
        runtime: core.state.clone(),
        add_dirs: vec![],
        resume: None,
    };
    let session = core
        .native
        .prepare_scoped(&core, "probe", "worker:task", &spec, "")
        .unwrap();
    pi_fixture_handler(&session);
    let result = session.run_completed(
        &core.native,
        "probe-first",
        "Call complete with report='probe passed' and commit_message='test: probe'.",
        &AtomicBool::new(false),
    );
    let screen = terminal::tail(&session.screen, 40).replace(session.gateway.token(), "[REDACTED]");
    std::fs::write(directory.join("terminal.txt"), &screen).unwrap();
    let result = result.unwrap_or_else(|error| panic!("{error}; terminal:\n{screen}"));
    spec.resume = result.session;
    let same = core
        .native
        .prepare_scoped(&core, "probe", "worker:task", &spec, "")
        .unwrap();
    assert!(Arc::ptr_eq(&session, &same));
    let second = same
        .run_completed(
            &core.native,
            "probe-second",
            "Call complete again with report='followup passed' and commit_message='test: probe'.",
            &AtomicBool::new(false),
        )
        .unwrap();
    assert_eq!(second.session, spec.resume);
    let cancel = Arc::new(AtomicBool::new(false));
    let worker_cancel = cancel.clone();
    let worker = same.clone();
    let worker_core = core.clone();
    let (send, receive) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let _ = send.send(worker.run_completed(
            &worker_core.native,
            "probe-cancel",
            "Write a long numbered list of 1000 unique test ideas before calling complete.",
            &worker_cancel,
        ));
    });
    while !same.executing.load(Ordering::SeqCst) {
        std::thread::sleep(Duration::from_millis(10));
    }
    // Deliberate manual cancellation of the probe, independent of progress.
    std::thread::sleep(Duration::from_secs(1));
    cancel.store(true, Ordering::SeqCst);
    assert_eq!(
        receive.recv().unwrap().unwrap_err().to_string(),
        mcp::CANCELLED
    );
    let after_cancel = same
        .run_completed(
            &core.native,
            "probe-after-cancel",
            "Call complete with report='abort confirmed' and commit_message='test: probe'.",
            &AtomicBool::new(false),
        )
        .unwrap();
    assert_eq!(after_cancel.session, spec.resume);
    drop(same);
    drop(session);
    core.native.shutdown().unwrap();
    let resumed = core
        .native
        .prepare_scoped(&core, "probe", "worker:task", &spec, "")
        .unwrap();
    pi_fixture_handler(&resumed);
    resumed
        .run_completed(
            &core.native,
            "probe-resumed",
            "Call complete with report='resume passed' and commit_message='test: probe'.",
            &AtomicBool::new(false),
        )
        .unwrap();
}

#[test]
fn pi_and_unsloth_report_start_failure_and_disconnection_without_erasing_history() {
    for wrapped in [false, true] {
        let dir = test_tempdir();
        let core = core(dir.path());
        let mut spec = pi_lifecycle_spec(&core, dir.path(), wrapped);
        spec.args.push("--fixture-start-failure".into());
        let startup = core
            .native
            .prepare_scoped(&core, "startup", "worker:task", &spec, "")
            .unwrap();
        let error = startup
            .run_completed(
                &core.native,
                "not-submitted",
                "hello",
                &AtomicBool::new(false),
            )
            .unwrap_err()
            .to_string();
        assert!(
            error.contains("missing backend") && error.contains("13"),
            "{error}"
        );
        assert!(startup.failed_before_start());
        assert!(!startup.primed.load(Ordering::SeqCst));
        spec.args.pop();
        let session = core
            .native
            .prepare_scoped(&core, "startup", "worker:task", &spec, "")
            .unwrap();
        pi_fixture_handler(&session);
        let accepted = session
            .run_completed(&core.native, "accepted", "hello", &AtomicBool::new(false))
            .unwrap();
        let error = session
            .run_completed(
                &core.native,
                "disconnected",
                "fixture-disconnect fixture-wait",
                &AtomicBool::new(false),
            )
            .unwrap_err()
            .to_string();
        assert!(error.contains("connection reset by peer"), "{error}");
        let history = std::fs::read_to_string(accepted.session.unwrap()).unwrap();
        assert!(history.contains("accepted") && history.contains("disconnected"));
        assert!(!session.executing.load(Ordering::SeqCst));
        assert_eq!(
            serde_json::from_str::<serde_json::Value>(&accepted.text).unwrap()["report"],
            "adapter result"
        );
    }
}

#[test]
fn pi_recovery_does_not_claim_a_foreign_wrapper_by_command_substring() {
    use std::os::unix::process::CommandExt;
    let dir = test_tempdir();
    let core = core(dir.path());
    let foreign = dir.path().join("pi-foreign");
    std::fs::write(&foreign, "#!/bin/sh\nsleep 30\n").unwrap();
    std::fs::set_permissions(&foreign, std::fs::Permissions::from_mode(0o755)).unwrap();
    let mut child = std::process::Command::new(&foreign)
        .process_group(0)
        .spawn()
        .unwrap();
    core.store
        .db()
        .execute(
            "INSERT INTO native_processes(pid,started_ms,provider) VALUES(?1,?2,'pi')",
            rusqlite::params![child.id(), store::now_ms()],
        )
        .unwrap();
    recover(&core.store, &core.state).unwrap();
    assert!(child.try_wait().unwrap().is_none());
    // This test owns the foreign process too; clean it after the assertion.
    unsafe {
        libc::kill(-(child.id() as i32), libc::SIGTERM);
    }
    child.wait().unwrap();
}

#[test]
fn session_launch_exposes_phase_tools_before_first_turn_and_splits_phase_scopes() {
    let dir = test_tempdir();
    let project = dir.path().join("project");
    std::fs::create_dir(&project).unwrap();
    let core = core(dir.path());
    let conversation = core
        .store
        .create_conversation(project.to_str().unwrap())
        .unwrap();
    let spec = agent::Spec {
        provider: crate::config::ProviderKind::Opencode,
        binary: opencode(dir.path()),
        args: vec![],
        model: None,
        effort: None,
        cwd: project,
        runtime: core.state.clone(),
        add_dirs: vec![],
        resume: None,
    };

    // Planner revision of a running plan: tools/list must include revise_plan
    // and preview_plan_revision (and withhold submit_plan) at launch time,
    // before turn_prompt ever runs.
    assert_eq!(role_phase_scope(&core, &conversation.id, PLANNER), "");
    core.revisions
        .set_view_for_test(&conversation.id, Some(("plan-1".into(), 1)));
    assert_eq!(
        role_phase_scope(&core, &conversation.id, PLANNER),
        "phase:revision"
    );
    core.activity
        .set_plan_running_for_test(&conversation.id, true);
    let scope = role_phase_scope(&core, &conversation.id, PLANNER);
    assert_eq!(scope, "phase:revision-running");
    let planner = core
        .native
        .prepare_scoped(&core, &conversation.id, PLANNER, &spec, &scope)
        .unwrap();
    let tools = planner.gateway.tool_names();
    assert!(tools.contains(&"revise_plan"), "{tools:?}");
    assert!(tools.contains(&"preview_plan_revision"), "{tools:?}");
    assert!(!tools.contains(&"submit_plan"), "{tools:?}");

    // Orchestrator interview phase: submit_requirements must be exposed at
    // launch, before turn_prompt ever runs.
    let interview_scope = role_phase_scope(&core, &conversation.id, ORCHESTRATOR);
    assert_eq!(interview_scope, "phase:interview");
    let interview_orch = core
        .native
        .prepare_scoped(
            &core,
            &conversation.id,
            ORCHESTRATOR,
            &spec,
            &interview_scope,
        )
        .unwrap();
    let interview_tools = interview_orch.gateway.tool_names();
    assert!(
        interview_tools.contains(&"submit_requirements"),
        "{interview_tools:?}"
    );

    // Orchestrator execution and post-completion phases: session_actions must
    // be exposed at launch and use a distinct scope from execution.
    let request = core
        .store
        .add_message(&conversation.id, "user", "Run plan")
        .unwrap();
    core.store
        .interview_summary(&conversation.id, "Run plan", request.seq)
        .unwrap();
    core.store.confirm_scope_for_test(&conversation.id);
    assert_eq!(role_phase_scope(&core, &conversation.id, ORCHESTRATOR), "");
    core.store
        .append_event(
            &conversation.id,
            None,
            None,
            "session_completed",
            &json!({}),
        )
        .unwrap();
    let orch_scope = role_phase_scope(&core, &conversation.id, ORCHESTRATOR);
    assert_eq!(orch_scope, "phase:session-actions");
    let orch = core
        .native
        .prepare_scoped(&core, &conversation.id, ORCHESTRATOR, &spec, &orch_scope)
        .unwrap();
    let orch_tools = orch.gateway.tool_names();
    assert!(orch_tools.contains(&"create_session_pr"), "{orch_tools:?}");
    assert!(
        orch_tools.contains(&"merge_session_with_main"),
        "{orch_tools:?}"
    );

    // Asking to merge or publish the finished result keeps that phase; a new
    // goal reopens the interview, which can still merge the finished branch.
    let task = core
        .store
        .add_plan(
            &conversation.id,
            &[serde_json::json!({"id":"t1","title":"Done","goal":"g","kind":"analysis","change_kind":"none"})],
        )
        .unwrap()
        .remove(0);
    let db = core.store.db();
    db.execute("UPDATE tasks SET status='approved' WHERE id=?1", [&task.id])
        .unwrap();
    db.execute(
        "UPDATE session_workflow SET phase='implementation' WHERE conversation_id=?1",
        [&conversation.id],
    )
    .unwrap();
    drop(db);
    for action in [
        crate::lean::daemon::SessionActionKind::MergeWithMain,
        crate::lean::daemon::SessionActionKind::CreatePr,
    ] {
        core.store
            .add_message(&conversation.id, "user", action.request_text())
            .unwrap();
        assert_eq!(
            role_phase_scope(&core, &conversation.id, ORCHESTRATOR),
            "phase:session-actions"
        );
    }
    core.store
        .add_message(&conversation.id, "user", "Add a dark mode")
        .unwrap();
    let scope = role_phase_scope(&core, &conversation.id, ORCHESTRATOR);
    assert_eq!(scope, "phase:interview-finished");
    let reopened = core
        .native
        .prepare_scoped(&core, &conversation.id, ORCHESTRATOR, &spec, &scope)
        .unwrap();
    let tools = reopened.gateway.tool_names();
    assert!(tools.contains(&"submit_requirements"), "{tools:?}");
    assert!(tools.contains(&"merge_session_with_main"), "{tools:?}");
}

#[test]
fn disconnected_reader_keeps_the_live_cli_owned_by_retry_open() {
    let dir = test_tempdir();
    let core = core(dir.path());
    let launches = dir.path().join("reader-launches.log");
    let exit = dir.path().join("reader-exit");
    let binary = dir.path().join("live-reader-fixture");
    std::fs::write(
        &binary,
        format!(
            "#!/usr/bin/env python3\nimport os,time\nwith open({launches:?}, 'a') as log: log.write(str(os.getpid()) + '\\n')\nprint('LIVE-READER-FIXTURE', flush=True)\nfor _ in range(600):\n    if os.path.exists({exit:?}): break\n    time.sleep(0.05)\n",
            launches = launches.to_string_lossy(),
            exit = exit.to_string_lossy(),
        ),
    )
    .unwrap();
    std::fs::set_permissions(&binary, std::fs::Permissions::from_mode(0o755)).unwrap();
    let spec = agent::Spec {
        provider: crate::config::ProviderKind::Opencode,
        binary: binary.canonicalize().unwrap(),
        args: vec![],
        model: None,
        effort: None,
        cwd: dir.path().into(),
        runtime: core.state.clone(),
        add_dirs: vec![],
        resume: None,
    };
    let session = core
        .native
        .prepare_scoped(&core, "reader", "orchestrator", &spec, "")
        .unwrap();
    let launch_deadline = Instant::now() + Duration::from_secs(60);
    // The file exists before the fixture has written its process id to it.
    while !std::fs::read_to_string(&launches).is_ok_and(|log| log.ends_with('\n')) {
        assert!(
            Instant::now() < launch_deadline,
            "fixture CLI did not launch"
        );
        std::thread::sleep(Duration::from_millis(20));
    }
    let first = core
        .terminal_open("reader", "orchestrator", 80, 24, false)
        .unwrap();
    terminal::disconnect_for_test(&session.screen);
    let disconnected = core
        .terminal_read("reader", "orchestrator", &first.handle, 0)
        .unwrap()
        .unwrap();
    assert_eq!(
        disconnected.error.as_deref(),
        Some("native terminal disconnected; retry attachment")
    );
    session.check_alive().unwrap();

    // retry=true must reuse the live child, not launch a replacement merely
    // because its reader is gone. The returned screen is still disconnected.
    let retried = core
        .terminal_open("reader", "orchestrator", 80, 24, true)
        .unwrap();
    assert_eq!(
        retried.error.as_deref(),
        Some("native terminal disconnected; retry attachment")
    );
    assert_ne!(retried.handle, first.handle);
    assert!(Arc::ptr_eq(
        &session,
        &core.native.get("reader", "orchestrator").unwrap().unwrap()
    ));
    let pid: i32 = std::fs::read_to_string(&launches)
        .unwrap()
        .lines()
        .next()
        .unwrap()
        .parse()
        .unwrap();
    assert_eq!(unsafe { libc::kill(pid, 0) }, 0, "the original CLI died");
    assert_eq!(
        std::fs::read_to_string(&launches).unwrap().lines().count(),
        1
    );
    let error = core
        .terminal_input(
            "reader",
            "orchestrator",
            &retried.handle,
            1,
            terminal::Input::Paste {
                text: "must not arrive".into(),
            },
        )
        .unwrap_err()
        .to_string();
    assert!(error.contains("native terminal disconnected"), "{error}");

    // Once the real child exits, the existing restore path gets a chance to
    // recover a recorded session or report that none is available.
    std::fs::write(&exit, "1").unwrap();
    let deadline = Instant::now() + Duration::from_secs(120);
    while session.check_alive().is_ok() {
        assert!(Instant::now() < deadline, "fixture CLI did not exit");
        std::thread::sleep(Duration::from_millis(20));
    }
    match core.terminal_open("reader", "orchestrator", 80, 24, true) {
        Ok(screen) => assert!(screen.error.is_none(), "{screen:?}"),
        Err(error) => {
            let message = error.to_string();
            assert!(
                message.contains("native session has not started")
                    || message.contains("no session was recorded")
                    || message.contains("recorded no working directory"),
                "{message}"
            );
        }
    }
    assert!(
        std::fs::read_to_string(&launches).unwrap().lines().count() <= 2,
        "retry open launched an unexpected restore storm"
    );
    core.native.shutdown().unwrap();
}

/// How one turn of a double ended and what the session says blocked it.
struct Ended {
    result: Result<agent::Outcome>,
    block: Option<blocks::ProviderBlock>,
    reminders: usize,
}

impl Ended {
    fn error(&self) -> String {
        match &self.result {
            Err(error) => error.to_string(),
            Ok(outcome) => panic!("the turn ended with {outcome:?}"),
        }
    }

    fn cause(&self) -> Option<blocks::BlockCause> {
        self.block.clone().map(|block| block.cause)
    }
}

/// Runs one turn and cancels it if it has not ended after a minute.
fn end_turn(core: &Arc<Core>, session: &Arc<Session>, prompt: &str) -> Result<agent::Outcome> {
    let cancel = Arc::new(AtomicBool::new(false));
    let (send, receive) = mpsc::channel();
    let (core, worker, worker_cancel) = (core.clone(), session.clone(), cancel.clone());
    let prompt = prompt.to_owned();
    thread::spawn(move || {
        let _ = send.send(worker.run_completed(&core.native, "turn-1", &prompt, &worker_cancel));
    });
    receive
        .recv_timeout(Duration::from_secs(60))
        .unwrap_or_else(|_| {
            cancel.store(true, Ordering::SeqCst);
            panic!(
                "the turn did not end: {}",
                terminal::tail(&session.screen, 40)
            )
        })
}

pub(super) fn double_session(
    core: &Arc<Core>,
    name: &str,
    spec: &agent::Spec,
    detect: bool,
) -> Arc<Session> {
    let session = core
        .native
        .prepare_scoped(core, name, "orchestrator", spec, "")
        .unwrap();
    session.set_fallback_available(detect);
    session
}

/// A clock time too far ahead for a 5-hour limit, as Claude prints it.
fn clock_past_five_hours() -> String {
    let at = Zoned::now().checked_add(7.hours()).unwrap();
    at.strftime("%-I:%M%P").to_string()
}

fn pi_session(core: &Arc<Core>, name: &str, spec: &agent::Spec, detect: bool) -> Arc<Session> {
    let session = core
        .native
        .prepare_scoped(core, name, "worker:task", spec, "")
        .unwrap();
    session.set_fallback_available(detect);
    pi_fixture_handler(&session);
    session
}

fn retire_double(
    core: &Arc<Core>,
    name: &str,
    session: &Session,
    result: Result<agent::Outcome>,
    reminders: usize,
) -> Ended {
    let block = session.take_block();
    core.native.retire_role(name, "orchestrator").unwrap();
    Ended {
        result,
        block,
        reminders,
    }
}

/// What a Claude double of this name shows: replayed `history`, then either a
/// refusal of the prompt, or an answer whose turn stays open below `printed`.
#[derive(Default)]
struct Claude<'a> {
    history: Option<&'static str>,
    refusal: Option<&'static str>,
    printed: Option<&'a str>,
}

impl Claude<'_> {
    fn run(self, core: &Arc<Core>, root: &Path, name: &str, detect: bool) -> Ended {
        let dir = root.join(name);
        fs::create_dir(&dir).unwrap();
        let binary = claude_double(&dir, self.history, self.refusal);
        if let Some(printed) = self.printed {
            fs::write(binary.with_extension("wait_for_reminder"), "hold").unwrap();
            fs::write(binary.with_extension("readiness_work_signal"), "✻ Thinking").unwrap();
            fs::write(
                binary.with_extension("final_output"),
                format!("{printed}\n"),
            )
            .unwrap();
        }
        let spec = claude_spec(core, &dir, binary.clone());
        let session = double_session(core, name, &spec, detect);
        let result = end_turn(core, &session, "Report");
        let reminders = fs::read_to_string(binary.with_extension("reminders"))
            .map_or(0, |text| text.lines().count());
        retire_double(core, name, &session, result, reminders)
    }
}

const LIMIT: &str = "  ⎿  You've hit your 5-hour limit · resets 4pm";
const PROSE: &str = "You've hit your usage limit is the title, and the rest is the hint.";
const AUTO_CONTINUE: &str = "∷ Usage limit reached · set to continue automatically at 2:30am";
const OVERLOADED: &str =
    "  ⎿  API Error: Server is temporarily limiting requests (not your usage limit)";

#[test]
fn a_refused_prompt_is_a_typed_block_with_detection_on() {
    use blocks::BlockCause;
    let dir = test_tempdir();
    let core = core(dir.path());
    let refused = |name: &str, refusal, detect| {
        Claude {
            refusal: Some(refusal),
            ..Default::default()
        }
        .run(&core, dir.path(), name, detect)
    };

    let quota = refused("quota", LIMIT, true);
    assert!(
        quota.error().contains("[provider_limit]"),
        "{}",
        quota.error()
    );
    let block = quota.block.unwrap();
    assert_eq!(block.cause, BlockCause::Quota);
    assert_eq!(block.reason, LIMIT.trim());

    let login = refused("login", "  ⎿  Not logged in · Please run /login", true);
    assert!(
        login.error().contains("[login_required]"),
        "{}",
        login.error()
    );
    assert_eq!(login.cause(), Some(BlockCause::Login));

    let working = refused(
        "working",
        "  ⎿  You've hit your 5-hour limit · resets 4pm\r\n✻ Thinking",
        true,
    );
    assert!(
        working.error().contains("[provider_limit]"),
        "{}",
        working.error()
    );
    assert_eq!(working.block, None);
}

#[test]
fn a_refused_prompt_parks_the_turn_without_a_fallback() {
    let dir = test_tempdir();
    let core = core(dir.path());
    let binary = claude_double(dir.path(), None, Some(LIMIT));
    let spec = claude_spec(&core, dir.path(), binary);
    let session = double_session(&core, "off", &spec, false);
    let cancel = AtomicBool::new(false);
    let outcome = session.run(&core.native, "turn-1", "Report", &cancel);
    let Ok(agent::RunOutcome::Parked(block)) = outcome else {
        panic!("the turn did not park: {outcome:?}");
    };
    assert_eq!(block.raw_line, LIMIT.trim());
    assert_eq!(session.take_block(), None);
    core.native.retire_role("off", "orchestrator").unwrap();
}

#[test]
fn an_open_quota_menu_moves_a_new_session_to_the_fallback() {
    let dir = test_tempdir();
    let core = core(dir.path());
    let menu = format!("{LIMIT}\n❯ 1. Stop and wait for limit to reset");
    let claude = ProviderKind::Claude;
    let session = unconnected(&core, dir.path(), claude, "menu", &menu, None);
    session.set_fallback_available(true);
    let error = end_turn(&core, &session, "Report").unwrap_err().to_string();
    assert!(error.contains("[provider_limit]"), "{error}");
    let block = session.take_block().unwrap();
    assert_eq!(block.cause, blocks::BlockCause::Quota);
    core.native.shutdown().unwrap();
}

#[test]
fn a_final_error_ends_the_turn_before_a_reminder_only_with_detection_on() {
    use blocks::BlockCause;
    let dir = test_tempdir();
    let core = core(dir.path());
    let printed = |name: &str, printed, detect| {
        Claude {
            printed: Some(printed),
            ..Default::default()
        }
        .run(&core, dir.path(), name, detect)
    };

    for (name, text, message, cause, marker) in [
        (
            "overloaded",
            OVERLOADED,
            OVERLOADED,
            BlockCause::Unavailable,
            "[provider_unavailable]",
        ),
        (
            "below-prose",
            "⏺ I fixed the code path for retrying uploads.\r\n  ⎿  API Error: Server is temporarily limiting requests (not your usage limit)",
            OVERLOADED,
            BlockCause::Unavailable,
            "[provider_unavailable]",
        ),
        (
            "below-wrapped-prose",
            "⏺ I updated the client. A failed request is now\r\n  sent again, retrying in 5 seconds.\r\n  ⎿  API Error: Server is temporarily limiting requests (not your usage limit)",
            OVERLOADED,
            BlockCause::Unavailable,
            "[provider_unavailable]",
        ),
        (
            "below-dot-message",
            "● The client now backs off, retrying in 5 seconds.\r\n  ⎿  API Error: Server is temporarily limiting requests (not your usage limit)",
            OVERLOADED,
            BlockCause::Unavailable,
            "[provider_unavailable]",
        ),
        (
            "below-tool-output",
            "  ⎿  WARN upload failed, retrying in 2s\r\n  ⎿  API Error: Server is temporarily limiting requests (not your usage limit)",
            OVERLOADED,
            BlockCause::Unavailable,
            "[provider_unavailable]",
        ),
        (
            "continues",
            AUTO_CONTINUE,
            AUTO_CONTINUE,
            BlockCause::Quota,
            "[provider_limit]",
        ),
    ] {
        let on = printed(name, text, true);
        assert!(on.error().contains(marker), "{}", on.error());
        assert!(on.error().contains(message.trim()), "{}", on.error());
        assert_eq!(on.reminders, 0, "{name}");
        let block = on.block.unwrap();
        assert_eq!(
            (block.cause, block.reason.as_str()),
            (cause, message.trim())
        );

        let off = printed(&format!("{name}-off"), text, false);
        assert_eq!(off.result.unwrap().text, "claude answer");
        assert_eq!(off.reminders, 1, "{name}");
        assert_eq!(off.block, None);
    }
}

#[test]
fn retries_prose_and_followed_errors_are_not_blocks() {
    let dir = test_tempdir();
    let core = core(dir.path());
    for (name, printed) in [
        (
            "retrying",
            "Retrying in 5 seconds… (attempt 2/10)\r\n  ⎿  API Error: Server is temporarily limiting requests (not your usage limit)",
        ),
        (
            "retrying-status",
            "  ⎿  API Error (529) · Retrying in 4s · attempt 3/10\r\n  ⎿  API Error: Server is temporarily limiting requests (not your usage limit)",
        ),
        (
            "followed",
            "  ⎿  API Error: Server is temporarily limiting requests (not your usage limit)\r\n⏺ The request went through",
        ),
        (
            "prose",
            "The log said: You've hit your 5-hour limit · resets 4pm",
        ),
        (
            "quoted",
            "⏺ Usage limit reached · set to continue automatically at 2:30am",
        ),
    ] {
        let ended = Claude {
            printed: Some(printed),
            ..Default::default()
        }
        .run(&core, dir.path(), name, true);
        assert_eq!(ended.result.unwrap().text, "claude answer", "{name}");
        assert_eq!(ended.reminders, 1, "{name}");
        assert_eq!(ended.block, None, "{name}");
    }
}

macro_rules! captured {
    ($name:literal) => {
        include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/tests/fixtures/provider_blocks/",
            $name,
            "-screen.txt"
        ))
    };
}

#[derive(Clone, Copy)]
struct Shown<'a> {
    provider: ProviderKind,
    history: Option<&'a str>,
    screen: &'a str,
    detect: bool,
    /// How long the drawn screen is watched before the turn is cancelled.
    watch: Duration,
}

impl<'a> Shown<'a> {
    fn new(provider: ProviderKind, screen: &'a str) -> Self {
        Self {
            provider,
            history: None,
            screen,
            detect: true,
            watch: Duration::from_secs(1),
        }
    }

    fn of_single_profile(provider: ProviderKind, screen: &'a str) -> Self {
        Self {
            detect: false,
            ..Self::new(provider, screen)
        }
    }

    /// The output above the input box of `screen` is there before the prompt.
    fn replayed(provider: ProviderKind, screen: &'a str) -> Self {
        let (history, input_box) = split_at_input_box(screen);
        Self {
            history: Some(history),
            ..Self::new(provider, input_box)
        }
    }

    fn session(&self, core: &Arc<Core>, root: &Path, name: &str) -> (PathBuf, Arc<Session>) {
        let dir = root.join(name);
        fs::create_dir(&dir).unwrap();
        let binary = claude_double(&dir, self.history, Some(self.screen));
        let mut spec = claude_spec(core, &dir, binary.clone());
        spec.provider = self.provider;
        (binary, double_session(core, name, &spec, self.detect))
    }

    fn run(self, core: &Arc<Core>, root: &Path, name: &str) -> Ended {
        let (_, session) = self.session(core, root, name);
        let cancel = Arc::new(AtomicBool::new(false));
        let watcher = cancel_once_drawn(session.clone(), self.screen, cancel.clone(), self.watch);
        let result = session.run_completed(&core.native, "turn-1", "Report", &cancel);
        watcher.join().unwrap();
        retire_double(core, name, &session, result, 0)
    }
}

fn cancel_once_drawn(
    session: Arc<Session>,
    screen: &str,
    cancel: Arc<AtomicBool>,
    watch: Duration,
) -> thread::JoinHandle<()> {
    let last_line = screen.trim_end().lines().last().unwrap().trim().to_owned();
    thread::spawn(move || {
        let deadline = Instant::now() + Duration::from_secs(30);
        while !terminal::buffer(&session.screen).contains(&last_line) && Instant::now() < deadline {
            thread::sleep(Duration::from_millis(10));
        }
        thread::sleep(watch);
        cancel.store(true, Ordering::SeqCst);
    })
}

type BlockCase<'a> = (&'a str, ProviderKind, &'a str, blocks::BlockCause, &'a str);

fn assert_blocks(cases: &[BlockCase]) {
    let dir = test_tempdir();
    let core = core(dir.path());
    for &(name, provider, screen, cause, reason) in cases {
        let ended = Shown::new(provider, screen).run(&core, dir.path(), name);
        let block = ended.block.clone().expect(name);
        assert_eq!(block.cause, cause, "{name}");
        assert!(block.reason.starts_with(reason), "{name}: {}", block.reason);
        assert!(ended.error().contains(reason), "{name}: {}", ended.error());
    }
    core.native.shutdown().unwrap();
}

fn assert_no_blocks(cases: &[(&str, Shown)]) {
    let dir = test_tempdir();
    let core = core(dir.path());
    for &(name, shown) in cases {
        let ended = shown.run(&core, dir.path(), name);
        assert_eq!(ended.error(), mcp::CANCELLED, "{name}");
        assert_eq!(ended.block, None, "{name}");
    }
    core.native.shutdown().unwrap();
}

pub(super) const RULE: &str = "────────────────────────────────────────";
pub(super) const FOOTER: &str = "  ⏵⏵ auto mode on (shift+tab to cycle)";
const WRAPPED_GATEWAY_ERROR: &str = "∷ API Error: 529 Overloaded. This is a server-side issue, usually temporary — try again in a moment.\n  If it persists, check https://status.claude.com.";

pub(super) fn boxed(output: &str, prompt: &str, footer: &str) -> String {
    format!("{output}\n{RULE}\n{prompt}\n{RULE}\n{footer}")
}

const RECORDED_BLOCKS: [BlockCase; 10] = [
    (
        "refused",
        ProviderKind::Claude,
        captured!("claude/unavailable-real-connection-refused"),
        blocks::BlockCause::Unavailable,
        "∷ API Error: Connection refused",
    ),
    (
        "rate-limit",
        ProviderKind::Claude,
        captured!("claude/unavailable-real-rate-limit"),
        blocks::BlockCause::Unavailable,
        "∷ API Error: Request rejected (429)",
    ),
    (
        "proxy",
        ProviderKind::Claude,
        captured!("claude/unavailable-real-proxy"),
        blocks::BlockCause::Unavailable,
        "∷ API Error: Couldn't connect through your proxy",
    ),
    (
        "internal",
        ProviderKind::Claude,
        captured!("claude/unavailable-real-internal"),
        blocks::BlockCause::Unavailable,
        "∷ API Error: 500",
    ),
    (
        "overloaded",
        ProviderKind::Claude,
        captured!("claude/unavailable-real-overloaded"),
        blocks::BlockCause::Unavailable,
        "∷ API Error: 529",
    ),
    (
        "repeated",
        ProviderKind::Claude,
        captured!("claude/unavailable-real-repeated-overloaded"),
        blocks::BlockCause::Unavailable,
        "∷ API Error: Repeated 529",
    ),
    (
        "logged-out",
        ProviderKind::Claude,
        captured!("claude/login-real-not-logged-in"),
        blocks::BlockCause::Login,
        "⎿  Not logged in",
    ),
    (
        "capacity",
        ProviderKind::Codex,
        captured!("codex/unavailable-real-capacity"),
        blocks::BlockCause::Unavailable,
        "■ Selected model is at capacity",
    ),
    (
        "status-503",
        ProviderKind::Codex,
        captured!("codex/unavailable-real-503"),
        blocks::BlockCause::Unavailable,
        "■ unexpected status 503",
    ),
    (
        "status-500",
        ProviderKind::Codex,
        captured!("codex/unavailable-real-500"),
        blocks::BlockCause::Unavailable,
        "■ We’re currently experiencing high demand",
    ),
];

#[test]
fn recorded_errors_above_the_input_box_are_blocks() {
    assert_blocks(&RECORDED_BLOCKS);
}

#[test]
fn a_recorded_codex_lost_connection_is_a_block_also_when_wrapped() {
    let lost = |name, screen| {
        let cause = blocks::BlockCause::Unavailable;
        let reason = "■ stream disconnected before completion: ";
        (name, ProviderKind::Codex, screen, cause, reason)
    };
    assert_blocks(&[
        lost("closed", captured!("codex/unavailable-real-stream-closed")),
        lost(
            "narrow",
            captured!("codex/unavailable-real-stream-closed-narrow"),
        ),
        lost("idle", captured!("codex/unavailable-real-idle-timeout-sse")),
        lost("cut", captured!("codex/unavailable-real-transport-error")),
    ]);
}

#[test]
fn a_codex_lost_connection_that_is_not_the_end_of_the_turn_is_not_a_block() {
    let codex = ProviderKind::Codex;
    let screen = captured!("codex/unavailable-real-stream-closed");
    let message =
        "■ stream disconnected before completion: stream closed before response.completed";
    let followed = boxed(&format!("{message}\nThe next answer."), "›", FOOTER);
    let worked_on = boxed(&format!("{message}\n• Ran cargo test"), "›", FOOTER);
    let waiting = captured!("codex/none-real-waiting-for-network");
    let reason = "■ stream disconnected before completion: stream closed";
    assert_raw_errors(&[("followed", Shown::new(codex, &followed), reason)]);
    assert_no_blocks(&[
        ("waiting-for-network", Shown::new(codex, waiting)),
        ("worked-on", Shown::new(codex, &worked_on)),
        ("replayed", Shown::replayed(codex, screen)),
    ]);
}

#[test]
fn what_the_footer_holds_does_not_hide_the_error_above_the_box() {
    use blocks::BlockCause::{Quota, Unavailable};
    let claude = ProviderKind::Claude;
    let status_line = "  ╭─ ❯ ● working · retry in 5s\n  │ • thinking\n".repeat(8);
    let tall = boxed(
        WRAPPED_GATEWAY_ERROR,
        "❯ Send a message to try again",
        &format!("{status_line}{FOOTER}"),
    );
    let plain = boxed(WRAPPED_GATEWAY_ERROR, "❯", FOOTER);
    let continues = boxed(AUTO_CONTINUE, "❯", FOOTER);
    let warning = "  ⚠ Usage limit reached · limit resets 2:30am";
    let warned = boxed("⏺ Stopped.", "❯", &format!("{FOOTER}\n{warning}"));
    let reason = "∷ API Error: 529";
    assert_blocks(&[
        ("plain", claude, &plain, Unavailable, reason),
        ("tall-footer", claude, &tall, Unavailable, reason),
        ("auto-continue", claude, &continues, Quota, AUTO_CONTINUE),
        ("footer-warning", claude, &warned, Quota, warning.trim()),
    ]);
}

#[test]
fn a_message_right_before_the_error_is_not_work() {
    use blocks::BlockCause::{Quota, Unavailable};
    let (claude, codex) = (ProviderKind::Claude, ProviderKind::Codex);
    let throttled = "∷ API Error: Server is temporarily limiting requests (not your usage limit)";
    let busy = boxed(&format!("● Read(src/lib.rs)\n{throttled}"), "❯", FOOTER);
    let capacity = "■ Selected model is at capacity. Please try a different model.";
    let full = boxed(&format!("• Ran cargo test\n{capacity}"), "›", FOOTER);
    let limit = "■ You've hit your usage limit. Try again later.";
    let limited = boxed(&format!("• I will run the tests.\n{limit}"), "›", FOOTER);
    assert_blocks(&[
        ("claude-bullet", claude, &busy, Unavailable, throttled),
        ("codex-bullet", codex, &full, Unavailable, capacity),
        ("codex-limit", codex, &limited, Quota, limit),
    ]);
}

fn split_at_input_box(screen: &str) -> (&str, &str) {
    screen.split_at(screen.find('─').unwrap())
}

fn with_error_above_box(screen: &str, error: &str) -> String {
    let (output, input_box) = split_at_input_box(screen);
    format!("{output}{error}\n{input_box}")
}

#[test]
fn a_working_or_retrying_input_box_screen_is_not_a_block() {
    let (claude, codex) = (ProviderKind::Claude, ProviderKind::Codex);
    let capacity = "■ Selected model is at capacity. Please try a different model.";
    let retrying = with_error_above_box(
        captured!("claude/none-real-retrying"),
        WRAPPED_GATEWAY_ERROR,
    );
    let reconnecting = with_error_above_box(captured!("codex/none-real-reconnecting"), capacity);
    let working =
        with_error_above_box(captured!("claude/none-real-working"), WRAPPED_GATEWAY_ERROR);
    let retry = "✻ API error · retrying in 4s · attempt 3/10";
    let below = boxed(&format!("{WRAPPED_GATEWAY_ERROR}\n{retry}"), "❯", FOOTER);
    let above = boxed(&format!("{retry}\n{WRAPPED_GATEWAY_ERROR}"), "❯", FOOTER);
    let interruptible = boxed(
        WRAPPED_GATEWAY_ERROR,
        "❯",
        &format!("{FOOTER} · esc to interrupt"),
    );
    let warning = format!("{FOOTER}\n  ⚠ Usage limit reached · limit resets 2:30am");
    let spinner = boxed("✻ Gesticulating…", "❯", &warning);
    assert_no_blocks(&[
        ("claude-retrying", Shown::new(claude, &retrying)),
        ("codex-reconnecting", Shown::new(codex, &reconnecting)),
        ("claude-working", Shown::new(claude, &working)),
        ("retry-below", Shown::new(claude, &below)),
        ("retry-above", Shown::new(claude, &above)),
        ("interruptible", Shown::new(claude, &interruptible)),
        ("work-above-box", Shown::new(claude, &spinner)),
    ]);
}

#[test]
fn an_input_box_screen_without_a_final_error_or_a_fallback_is_not_a_block() {
    let claude = ProviderKind::Claude;
    let prose = format!("{WRAPPED_GATEWAY_ERROR}\n  is what the old client printed");
    let followed = boxed(&prose, "❯", FOOTER);
    let dialog = boxed(WRAPPED_GATEWAY_ERROR, "❯ 1. Yes", "  2. No");
    let other_box = boxed(WRAPPED_GATEWAY_ERROR, "Choose a model", FOOTER);
    let off = Shown::of_single_profile(claude, captured!("claude/unavailable-real-internal"));
    let reason = "∷ API Error: 529 Overloaded.";
    assert_raw_errors(&[("followed", Shown::new(claude, &followed), reason)]);
    assert_no_blocks(&[
        ("dialog", Shown::new(claude, &dialog)),
        ("other-box", Shown::new(claude, &other_box)),
        ("off", off),
    ]);
}

#[test]
fn an_error_from_before_the_prompt_above_an_input_box_is_not_a_block() {
    let (claude, codex) = (ProviderKind::Claude, ProviderKind::Codex);
    let internal = captured!("claude/unavailable-real-internal");
    let busy = captured!("codex/unavailable-real-503");
    let refused = captured!("claude/unavailable-real-connection-refused");
    let limited = captured!("claude/unavailable-real-rate-limit");
    assert_no_blocks(&[
        ("claude-replayed", Shown::replayed(claude, internal)),
        ("codex-replayed", Shown::replayed(codex, busy)),
        ("refused-replayed", Shown::replayed(claude, refused)),
        ("429-replayed", Shown::replayed(claude, limited)),
    ]);
}

const REFUSED: &str =
    "∷ API Error: Connection refused — a firewall or proxy may be blocking it (ECONNREFUSED)";
const CAPACITY_429: &str = "∷ API Error: Request rejected (429) · this may be a temporary capacity issue. If it persists, check https://status.claude.com.";

#[test]
fn a_network_failure_claude_is_still_retrying_is_not_a_block() {
    let claude = ProviderKind::Claude;
    let refused = captured!("claude/none-real-retrying-refused");
    let limited = captured!("claude/none-real-retrying-rate-limit");
    let refused_above = with_error_above_box(refused, REFUSED);
    let limited_above = with_error_above_box(limited, CAPACITY_429);
    assert_no_blocks(&[
        ("refused", Shown::new(claude, refused)),
        ("429", Shown::new(claude, limited)),
        ("refused-above", Shown::new(claude, &refused_above)),
        ("429-above", Shown::new(claude, &limited_above)),
    ]);
}

#[test]
fn a_followed_unprefixed_or_single_profile_network_failure_is_not_a_block() {
    let claude = ProviderKind::Claude;
    let followed = |error| boxed(&format!("{error}\n⏺ Connected again."), "❯", FOOTER);
    let (refused, limited) = (followed(REFUSED), followed(CAPACITY_429));
    let tool = boxed("  ⎿  Request timed out", "❯", FOOTER);
    let off = |screen| Shown::of_single_profile(claude, screen);
    assert_no_blocks(&[
        ("refused-followed", Shown::new(claude, &refused)),
        ("429-followed", Shown::new(claude, &limited)),
        ("tool-timeout", Shown::new(claude, &tool)),
        (
            "off-refused",
            off(captured!("claude/unavailable-real-connection-refused")),
        ),
        (
            "off-429",
            off(captured!("claude/unavailable-real-rate-limit")),
        ),
        ("off-proxy", off(captured!("claude/unavailable-real-proxy"))),
    ]);
}

const BAD_GATEWAY: &str = "∷ API Error: 502 Bad Gateway. This is a server-side issue, usually temporary — try again in a moment. If it persists, check your inference gateway (127.0.0.1:8080).";
const SLOW_ANSWER: &str = "∷ Request timed out. If the API is slow to answer, or a proxy or gateway holds responses, set API_TIMEOUT_MS above 4000.";

const GATEWAY_SCREENS: [(&str, &str, &str); 7] = [
    (
        "dropped",
        captured!("claude/unavailable-real-gateway-dropped"),
        "∷ API Error: Connection dropped",
    ),
    (
        "timed-out",
        captured!("claude/unavailable-real-request-timed-out"),
        "∷ Request timed out. If the API is slow",
    ),
    (
        "default-limit",
        captured!("claude/unavailable-real-timed-out-default-limit"),
        "∷ Request timed out. If the API is slow",
    ),
    (
        "no-data",
        captured!("claude/unavailable-real-no-data-arrived"),
        "∷ Request timed out. No data arrived",
    ),
    (
        "bad-gateway",
        captured!("claude/unavailable-real-bad-gateway"),
        "∷ API Error: 502",
    ),
    (
        "no-upstream",
        captured!("claude/unavailable-real-no-healthy-upstream"),
        "∷ API Error: 503",
    ),
    (
        "upstream-timeout",
        captured!("claude/unavailable-real-upstream-timeout"),
        "∷ API Error: 504",
    ),
];

#[test]
fn a_recorded_gateway_failure_above_the_input_box_is_a_block() {
    let claude = ProviderKind::Claude;
    let cases = GATEWAY_SCREENS.map(|(name, screen, reason)| {
        let cause = blocks::BlockCause::Unavailable;
        (name, claude, screen, cause, reason)
    });
    assert_blocks(&cases);
}

#[test]
fn a_gateway_failure_claude_is_still_retrying_is_not_a_block() {
    let claude = ProviderKind::Claude;
    let gateway = captured!("claude/none-real-retrying-bad-gateway");
    let slow = captured!("claude/none-real-retrying-timed-out");
    let gateway_above = with_error_above_box(gateway, BAD_GATEWAY);
    let slow_above = with_error_above_box(slow, SLOW_ANSWER);
    assert_no_blocks(&[
        ("5xx", Shown::new(claude, gateway)),
        ("timeout", Shown::new(claude, slow)),
        ("5xx-above", Shown::new(claude, &gateway_above)),
        ("timeout-above", Shown::new(claude, &slow_above)),
    ]);
}

#[test]
fn a_replayed_followed_or_tool_gateway_failure_is_not_a_block() {
    let claude = ProviderKind::Claude;
    let followed = |error| boxed(&format!("{error}\n⏺ Connected again."), "❯", FOOTER);
    let (gateway, slow) = (followed(BAD_GATEWAY), followed(SLOW_ANSWER));
    let tool = SLOW_ANSWER.replacen('∷', "  ⎿ ", 1);
    let tool = boxed(&tool, "❯", FOOTER);
    let gateway_screen = captured!("claude/unavailable-real-bad-gateway");
    let slow_screen = captured!("claude/unavailable-real-request-timed-out");
    assert_no_blocks(&[
        ("5xx-followed", Shown::new(claude, &gateway)),
        ("timeout-followed", Shown::new(claude, &slow)),
        ("tool-timeout", Shown::new(claude, &tool)),
        ("5xx-replayed", Shown::replayed(claude, gateway_screen)),
        ("timeout-replayed", Shown::replayed(claude, slow_screen)),
    ]);
}

#[test]
fn a_single_profile_gateway_failure_is_not_a_block() {
    let claude = ProviderKind::Claude;
    let cases =
        GATEWAY_SCREENS.map(|(name, screen, _)| (name, Shown::of_single_profile(claude, screen)));
    assert_no_blocks(&cases);
}

const SERVER_429: &str = "∷ API Error: Request rejected (429) · rate limited";
const PROXY_429: &str = "∷ API Error: Request rejected (429) · Too Many Requests";
const CAP_429: &str = "∷ API Error: Request rejected (429) · spend limit reached · resets Dec 1";
const WRAPPED_429: &str = "∷ API Error: Request rejected (429) · This request exceeds your group's budget. Ask your organization's admins\n  to raise it, or try again after it resets on November 1 at 00:00 UTC.";

fn server_429_screens() -> [(&'static str, String); 4] {
    let shown = |message| boxed(message, "❯", FOOTER);
    let recorded = captured!("claude/unavailable-real-server-429");
    [
        ("recorded", recorded.to_owned()),
        ("title", shown(PROXY_429)),
        ("cap", shown(CAP_429)),
        ("wrapped", shown(WRAPPED_429)),
    ]
}

#[test]
fn a_429_with_the_servers_own_text_above_the_input_box_is_a_block() {
    let claude = ProviderKind::Claude;
    let screens = server_429_screens();
    let cases = screens.each_ref().map(|(name, screen)| {
        let cause = blocks::BlockCause::Unavailable;
        let reason = "∷ API Error: Request rejected (429) · ";
        (*name, claude, screen.as_str(), cause, reason)
    });
    assert_blocks(&cases);
}

#[test]
fn a_single_profile_429_with_the_servers_own_text_is_not_a_block() {
    let screens = server_429_screens();
    let claude = ProviderKind::Claude;
    let cases = screens
        .each_ref()
        .map(|(name, screen)| (*name, Shown::of_single_profile(claude, screen)));
    assert_no_blocks(&cases);
}

#[test]
fn a_changed_status_line_below_the_box_is_not_part_of_the_server_text() {
    let dir = test_tempdir();
    let core = core(dir.path());
    let status = |at| format!("{FOOTER}\n  status 12:0{at}");
    let history = boxed("⏺ Ready.", "❯", &status(0));
    for (name, message) in [("short", SERVER_429), ("wrapped", WRAPPED_429)] {
        let screen = format!("\x1b[H\x1b[2J{}", boxed(message, "❯", &status(1)));
        let shown = Shown {
            history: Some(&history),
            ..Shown::new(ProviderKind::Claude, &screen)
        };
        let block = shown.run(&core, dir.path(), name).block.expect(name);
        assert_eq!(block.cause, blocks::BlockCause::Unavailable, "{name}");
        let words: Vec<&str> = message.split_whitespace().collect();
        assert_eq!(block.reason, words.join(" "), "{name}");
    }
    core.native.shutdown().unwrap();
}

#[test]
fn a_server_text_that_is_not_claudes_last_message_is_not_a_block() {
    let claude = ProviderKind::Claude;
    let unmarked = SERVER_429.trim_start_matches("∷ ");
    let screens = [
        ("indented", format!("  {SERVER_429}")),
        ("unmarked", unmarked.to_owned()),
        ("bullet", format!("⏺ {unmarked}")),
        ("dot", format!("● {unmarked}")),
        ("quoted", format!("∷ \"{unmarked}\"")),
        ("prose", format!("The log said {SERVER_429}")),
        ("capacity", format!("{CAPACITY_429} Ask your provider.")),
        ("blank", format!("{SERVER_429}\n\n  Try later.")),
        ("followed", format!("{SERVER_429}\n\n⏺ Connected again.")),
        ("indented-after", format!("{SERVER_429}\n\n  Connected.")),
    ]
    .map(|(name, output)| (name, boxed(&output, "❯", FOOTER)));
    let cases = screens
        .each_ref()
        .map(|(name, screen)| (*name, Shown::new(claude, screen)));
    assert_no_blocks(&cases);
}

#[test]
fn a_replayed_or_still_retried_server_text_is_not_a_block() {
    let claude = ProviderKind::Claude;
    let recorded = captured!("claude/unavailable-real-server-429");
    let retrying = captured!("claude/none-real-retrying-rate-limit");
    let retrying = with_error_above_box(retrying, SERVER_429);
    assert_no_blocks(&[
        ("replayed", Shown::replayed(claude, recorded)),
        ("retrying", Shown::new(claude, &retrying)),
    ]);
}

const EXPIRED_LOGIN: &str = "∷ Please run /login · API Error: 401 OAuth access token has expired. Obtain a new token or refresh your existing\n  token.";

#[test]
fn a_recorded_expired_or_rejected_login_ends_the_turn() {
    use blocks::BlockCause::Login;
    let claude = ProviderKind::Claude;
    let expired = captured!("claude/login-real-expired");
    let invalid = captured!("claude/login-real-invalid-credentials");
    let reason = "∷ Please run /login · API Error: 401";
    assert_blocks(&[
        ("expired", claude, expired, Login, reason),
        ("invalid", claude, invalid, Login, reason),
    ]);
}

#[test]
fn a_replayed_followed_or_single_profile_login_failure_is_not_a_block() {
    let claude = ProviderKind::Claude;
    let expired = captured!("claude/login-real-expired");
    let below = |line| boxed(&format!("{EXPIRED_LOGIN}\n{line}"), "❯", FOOTER);
    let (continued, followed) = (below("  is what it printed"), below("⏺ Signed in."));
    let off = |screen| Shown::of_single_profile(claude, screen);
    let reason = "∷ Please run /login · API Error: 401";
    assert_raw_errors(&[("continued", Shown::new(claude, &continued), reason)]);
    assert_no_blocks(&[
        ("replayed", Shown::replayed(claude, expired)),
        ("followed", Shown::new(claude, &followed)),
        ("off-expired", off(expired)),
        (
            "off-invalid",
            off(captured!("claude/login-real-invalid-credentials")),
        ),
    ]);
}

#[test]
fn an_unmarked_or_quoted_login_failure_is_not_a_block() {
    let claude = ProviderKind::Claude;
    let message = "Please run /login · API Error: 401 Invalid authentication credentials";
    let shown = |line: String| boxed(&line, "❯", FOOTER);
    let unmarked = shown(message.into());
    let tool = shown(format!("⏺ {message}"));
    let dot = shown(format!("● {message}"));
    let quoted = shown(format!("∷ \"{message}\""));
    assert_no_blocks(&[
        ("unmarked", Shown::new(claude, &unmarked)),
        ("tool", Shown::new(claude, &tool)),
        ("dot", Shown::new(claude, &dot)),
        ("quoted", Shown::new(claude, &quoted)),
    ]);
}

/// Runs a turn of a CLI that never connects and cancels it a second after
/// `screen` is drawn.
fn cancel_unconnected(core: &Arc<Core>, root: &Path, name: &str, screen: &str) -> Ended {
    let session = unconnected(core, root, ProviderKind::Claude, name, screen, None);
    session.set_fallback_available(true);
    let cancel = Arc::new(AtomicBool::new(false));
    let watch = Duration::from_secs(1);
    let watcher = cancel_once_drawn(session.clone(), screen, cancel.clone(), watch);
    let result = session.run_completed(&core.native, "turn-1", "Report", &cancel);
    watcher.join().unwrap();
    retire_double(core, name, &session, result, 0)
}

#[test]
fn a_login_failure_replayed_before_the_cli_connects_does_not_end_the_turn() {
    let dir = test_tempdir();
    let core = core(dir.path());
    let marked = "∷ Login expired · Please run /login";
    for (name, screen) in [("expired", EXPIRED_LOGIN), ("marked", marked)] {
        let screen = format!("> earlier prompt\n{screen}");
        let ended = cancel_unconnected(&core, dir.path(), name, &screen);
        assert_eq!(ended.error(), mcp::CANCELLED, "{name}");
        assert_eq!(ended.block, None, "{name}");
    }
    core.native.shutdown().unwrap();
}

#[test]
fn replayed_limits_and_unrecognized_exits_are_not_blocks() {
    let dir = test_tempdir();
    let core = core(dir.path());
    let history = "> earlier prompt\n  ⎿  You've hit your 5-hour limit · resets 1:10pm";
    let resumed = Claude {
        history: Some(history),
        ..Default::default()
    }
    .run(&core, dir.path(), "resumed", true);
    assert_eq!(resumed.result.unwrap().text, "claude answer");
    assert_eq!(resumed.block, None);

    let crash = dir.path().join("crash");
    fs::write(&crash, "#!/bin/sh\necho 'segmentation fault' >&2\nexit 7\n").unwrap();
    fs::set_permissions(&crash, fs::Permissions::from_mode(0o755)).unwrap();
    fixture::interactive(&crash);
    let mut history_path = crash.as_os_str().to_owned();
    history_path.push(".history");
    fs::write(history_path, format!("{history}\n")).unwrap();
    let session = core
        .native
        .prepare_scoped(
            &core,
            "crash",
            "orchestrator",
            &claude_spec(&core, dir.path(), crash.canonicalize().unwrap()),
            "",
        )
        .unwrap();
    session.set_fallback_available(true);
    let error = end_turn(&core, &session, "Report").unwrap_err().to_string();
    assert!(error.contains("[process_exit]"), "{error}");
    assert!(!session.failed_before_start());
    assert_eq!(session.take_block(), None);
}

/// A CLI that never connects: it prints `screen` and, unless it `exits`, stays.
fn unconnected(
    core: &Arc<Core>,
    root: &Path,
    provider: ProviderKind,
    name: &str,
    screen: &str,
    exits: Option<i32>,
) -> Arc<Session> {
    let dir = root.join(name);
    fs::create_dir(&dir).unwrap();
    let binary = dir.join(name);
    let end = exits.map_or("exec sleep 60".into(), |code| format!("exit {code}"));
    fs::write(
        &binary,
        format!("#!/bin/sh\ncat <<'END'\n{screen}\nEND\nprintf '%s\\n' \"$@\"\n{end}\n"),
    )
    .unwrap();
    fs::set_permissions(&binary, fs::Permissions::from_mode(0o755)).unwrap();
    let mut spec = claude_spec(core, &dir, binary.canonicalize().unwrap());
    spec.provider = provider;
    core.native
        .prepare_scoped(core, name, "orchestrator", &spec, "")
        .unwrap()
}

#[test]
fn a_cli_that_cannot_start_reports_a_login_screen_or_a_failed_start() {
    use blocks::BlockCause;
    let dir = test_tempdir();
    let core = core(dir.path());
    for (name, provider, screen, shown) in [
        (
            "claude-login",
            ProviderKind::Claude,
            "Select login method:\n\n ❯ 1. Claude account with subscription · Pro, Max, Team, or Enterprise",
            "Claude account",
        ),
        (
            "codex-login",
            ProviderKind::Codex,
            include_str!(
                "../../../tests/fixtures/provider_blocks/codex/login-documented-onboarding.txt"
            ),
            "usage-based billing",
        ),
    ] {
        for drawn_before_run in [false, true] {
            let name = format!("{name}-{drawn_before_run}");
            let session = unconnected(&core, dir.path(), provider, &name, screen, None);
            session.set_fallback_available(true);
            let deadline = Instant::now() + Duration::from_secs(10);
            while drawn_before_run && !terminal::tail(&session.screen, SCREEN_LINES).contains(shown)
            {
                assert!(Instant::now() < deadline, "{name}: the screen is not drawn");
                thread::sleep(Duration::from_millis(10));
            }
            let error = end_turn(&core, &session, "Report").unwrap_err().to_string();
            assert!(error.contains("[login_required]"), "{name}: {error}");
            assert!(session.failed_before_start(), "{name}");
            let block = session.take_block().expect(&name);
            assert_eq!(block.cause, BlockCause::Login, "{name}");
        }
    }

    let session = unconnected(
        &core,
        dir.path(),
        ProviderKind::Claude,
        "broken",
        "missing backend",
        Some(13),
    );
    session.set_fallback_available(true);
    let error = end_turn(&core, &session, "Report").unwrap_err().to_string();
    assert!(session.failed_before_start());
    let block = session.take_block().expect(&error);
    assert_eq!(block.cause, BlockCause::StartFailed);
    assert!(block.reason.contains("missing backend"), "{}", block.reason);
    assert!(block.reason.contains("13"), "{}", block.reason);
    assert!(
        !block.reason.contains(session.gateway.token()),
        "{}",
        block.reason
    );

    let session = unconnected(
        &core,
        dir.path(),
        ProviderKind::Claude,
        "replayed",
        LIMIT,
        None,
    );
    session.set_fallback_available(true);
    let cancel = Arc::new(AtomicBool::new(false));
    let timer = cancel.clone();
    thread::spawn(move || {
        thread::sleep(Duration::from_secs(1));
        timer.store(true, Ordering::SeqCst);
    });
    let error = session
        .run(&core.native, "turn-1", "Report", &cancel)
        .unwrap_err();
    assert_eq!(error.to_string(), mcp::CANCELLED);
    assert_eq!(
        session.take_block(),
        None,
        "a limit on the startup screen is replayed history"
    );
    core.native.shutdown().unwrap();
}

/// A setup check that finds the setup missing; the test run skips the real one.
fn no_setup(_: ProviderKind) -> Result<()> {
    Err(Error::Invalid("run `antislop setup` once".into()))
}

#[test]
fn a_missing_setup_is_a_spawn_block_only_when_it_refused_the_launch() {
    use blocks::BlockCause;
    let dir = test_tempdir();
    let absent = dir.path().join("absent/agy");
    let refused = no_setup(ProviderKind::Agy).unwrap_err();
    let unrelated = Error::Invalid("task no longer exists".into());
    for provider in [ProviderKind::Agy, ProviderKind::Gemini] {
        let block = |binary: &Path, error| {
            session::fallback::spawn_block(provider, binary, error, &no_setup)
        };
        let missing = block(&absent, &refused).unwrap();
        assert_eq!(missing.cause, BlockCause::CliMissing);
        assert!(missing.reason.contains("absent/agy"), "{}", missing.reason);

        let unset = block(Path::new("sh"), &refused).unwrap();
        assert_eq!(unset.cause, BlockCause::StartFailed);
        assert_eq!(unset.reason, refused.to_string());

        assert_eq!(block(Path::new("sh"), &unrelated), None);
    }
}

#[test]
fn only_a_missing_executable_is_a_spawn_block() {
    let dir = test_tempdir();
    let core = core(dir.path());
    let spec = claude_spec(&core, dir.path(), dir.path().join("absent/claude"));
    let error = core
        .native
        .prepare_scoped(&core, "c", "orchestrator", &spec, "")
        .err()
        .expect("nothing to spawn");
    let block = |binary: &Path| {
        let setup = &launch::setup_ready;
        session::fallback::spawn_block(spec.provider, binary, &error, setup)
    };
    let missing = block(&spec.binary);
    let block_of_sh = block(Path::new("sh"));
    let block = missing.unwrap();
    assert_eq!(block.cause, blocks::BlockCause::CliMissing);
    assert!(block.reason.contains("absent/claude"), "{}", block.reason);
    assert_eq!(block_of_sh, None);
}

#[test]
fn a_command_that_cannot_run_is_refused_for_what_the_lookup_found() {
    use session::fallback::{require_startable, spawn_block};
    let dir = test_tempdir();
    let present = dir.path().join("claude");
    fs::write(&present, "#!/bin/sh\n").unwrap();
    for binary in [present, dir.path().join("absent/claude")] {
        let refusal = require_startable(ProviderKind::Claude, &binary).unwrap_err();
        let setup = &launch::setup_ready;
        let block = spawn_block(ProviderKind::Claude, &binary, &refusal, setup).unwrap();
        assert_eq!(block.cause, blocks::BlockCause::CliMissing);
        assert_eq!(
            block.reason,
            format!(
                "cannot launch `{}`, which is not an executable file or on PATH",
                binary.display()
            )
        );
    }
}

#[test]
fn dialogs_and_cancellation_are_never_blocks() {
    let dir = test_tempdir();
    let dialog = dialog_text(include_str!(
        "../../../tests/fixtures/approvals/claude/command.txt"
    ));
    let (core, session, _) = session_with_dialog(dir.path(), "turn", &dialog);
    session.set_fallback_available(true);
    let error = run_turn(&core, &session).unwrap_err().to_string();
    assert!(error.contains("[unexpected_dialog]"), "{error}");
    assert_eq!(session.take_block(), None);

    for (name, cancelled) in [("finished", false), ("cancelled", true)] {
        let dir = dir.path().join(name);
        fs::create_dir(&dir).unwrap();
        let binary = claude_double(&dir, None, None);
        for (suffix, text) in [
            ("wait_for_reminder", "hold".to_owned()),
            ("hold_after_work", "hold".to_owned()),
            ("readiness_work_signal", format!("{LIMIT}\r\n✻ Thinking")),
            ("final_output", format!("{LIMIT}\n")),
        ] {
            fs::write(binary.with_extension(suffix), text).unwrap();
        }
        let session = core
            .native
            .prepare_scoped(
                &core,
                name,
                "orchestrator",
                &claude_spec(&core, &dir, binary.clone()),
                "",
            )
            .unwrap();
        session.set_fallback_available(true);
        let cancel = Arc::new(AtomicBool::new(false));
        let timer = cancel.clone();
        thread::spawn(move || {
            let working = binary.with_extension("working");
            while !working.exists() {
                thread::sleep(Duration::from_millis(10));
            }
            thread::sleep(Duration::from_millis(300));
            timer.store(cancelled, Ordering::SeqCst);
            fs::write(binary.with_extension("release_work"), "go").unwrap();
        });
        let error = session
            .run(&core.native, "turn-2", "Report", &cancel)
            .unwrap_err()
            .to_string();
        // The cancelled CLI still works below its limit line, so that line
        // never ends the turn.
        if cancelled {
            assert_eq!(error, mcp::CANCELLED, "{name}");
        } else {
            assert!(error.contains("[provider_limit]"), "{name}: {error}");
        }
        assert_eq!(
            session.take_block().map(|block| block.cause),
            (!cancelled).then_some(blocks::BlockCause::Quota),
            "{name}"
        );
    }
    core.native.shutdown().unwrap();
}

#[test]
fn a_pi_error_is_a_block_once_pi_has_given_up() {
    let dir = test_tempdir();
    let core = core(dir.path());
    let spec = pi_lifecycle_spec(&core, dir.path(), false);
    for (name, prompt, blocked) in [
        ("settled", "fixture-provider-error", true),
        ("older", "fixture-provider-error fixture-no-settled", true),
        ("aborted", "fixture-provider-error fixture-aborted", false),
        (
            "recovered",
            "fixture-provider-error fixture-recovered",
            false,
        ),
    ] {
        for detect in [true, false] {
            let conversation = format!("{name}-{detect}");
            let session = pi_session(&core, &conversation, &spec, detect);
            let result = end_turn(&core, &session, prompt);
            let history = fs::read_to_string(session.identity().unwrap()).unwrap();
            let prompts = history.matches("\"role\":\"user\"").count();
            if detect && blocked {
                let error = result.unwrap_err().to_string();
                assert!(error.contains("ECONNREFUSED"), "{name}: {error}");
                assert_eq!(prompts, 1, "{name}: no reminder is typed");
                let block = session.take_block().expect(name);
                assert_eq!(block.cause, blocks::BlockCause::Unavailable);
                assert_eq!(
                    block.reason,
                    "Connection error.: connect ECONNREFUSED 127.0.0.1:8000"
                );
            } else {
                result.unwrap();
                assert_eq!(prompts, 2, "{name}: the reminder is typed as before");
                assert_eq!(session.take_block(), None, "{name}");
            }
            core.native
                .retire_role(&conversation, "worker:task")
                .unwrap();
        }
    }
}

#[path = "tests/network.rs"]
mod network;
#[path = "tests/raw_error.rs"]
mod raw_error;
use raw_error::assert_raw_errors;
#[path = "tests/before_prompt.rs"]
mod before_prompt;
#[path = "tests/running_turn.rs"]
mod running_turn;
#[test]
fn a_session_id_is_bound_during_the_turn_kept_on_interrupt_and_launched_again() {
    let dir = test_tempdir();
    let core = core(dir.path());
    let binary = dir.path().join("early-codex");
    std::fs::write(
        &binary,
        r#"#!/usr/bin/env python3
import json, os, time, urllib.request
body = {"jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": {
    "name": "record_evidence", "_meta": {"threadId": "thread-early"},
    "arguments": {"turn": os.environ["FIXTURE_TURN"], "label": "l", "text": "t"}}}
urllib.request.urlopen(urllib.request.Request(
    os.environ["ANTISLOP_MCP_URL"], json.dumps(body).encode(),
    {"Authorization": "Bearer " + os.environ["ANTISLOP_MCP_TOKEN"],
     "Content-Type": "application/json"}), timeout=30).read()
time.sleep(60)
"#,
    )
    .unwrap();
    std::fs::set_permissions(&binary, PermissionsExt::from_mode(0o755)).unwrap();
    fixture::interactive(&binary);
    let conversation = core
        .store
        .create_conversation(dir.path().to_str().unwrap())
        .unwrap()
        .id;
    let turn = core
        .store
        .start_turn(&conversation, "worker:task", "codex", 0, None)
        .unwrap();
    let mut spec = agent::Spec {
        provider: ProviderKind::Codex,
        binary,
        args: vec![],
        model: None,
        effort: None,
        cwd: dir.path().into(),
        runtime: core.state.clone(),
        add_dirs: vec![],
        resume: None,
    };
    let session = core
        .native
        .prepare_scoped(&core, &conversation, "worker:task", &spec, "")
        .unwrap();
    session
        .set_tool_handler(Arc::new(|_, _| Ok(json!({"recorded":true}))))
        .unwrap();
    assert_eq!(
        session.identity(),
        None,
        "nothing is invented before launch"
    );
    let cancel = Arc::new(AtomicBool::new(false));
    let (worker, registry, stop, id) = (
        session.clone(),
        core.clone(),
        cancel.clone(),
        turn.id.clone(),
    );
    let running =
        std::thread::spawn(move || worker.run(&registry.native, &id, "work", &stop).map(drop));
    let bound = || {
        core.store
            .last_turn(&conversation, "worker:task")
            .unwrap()
            .unwrap()
    };
    let deadline = Instant::now() + Duration::from_secs(60);
    while bound().session_id.is_none() && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(20));
    }
    assert_eq!(bound().session_id.as_deref(), Some("thread-early"));
    assert_eq!(bound().status, store::TurnStatus::Running);
    cancel.store(true, Ordering::SeqCst);
    assert!(running.join().unwrap().is_err());
    core.store.interrupt_running_turns().unwrap();
    assert_eq!(bound().session_id.as_deref(), Some("thread-early"));

    spec.resume = bound().session_id;
    let gateway = mcp::Gateway::start().unwrap();
    gateway.set_role("worker:task").unwrap();
    for (provider, expected) in [
        (ProviderKind::Codex, ["resume", "thread-early"]),
        (ProviderKind::Claude, ["--resume", "thread-early"]),
        (ProviderKind::Opencode, ["--session", "thread-early"]),
    ] {
        spec.provider = provider;
        let launch = launch::command(&spec, &gateway).unwrap();
        let args = launch
            .command
            .get_argv()
            .iter()
            .map(|arg| arg.to_string_lossy().into_owned())
            .collect::<Vec<_>>();
        assert!(args.windows(2).any(|pair| pair == expected), "{args:?}");
        assert_eq!(launch.session.as_deref(), Some("thread-early"));
    }
}

#[test]
fn ambiguous_provider_discovery_binds_no_session() {
    let dir = test_tempdir();
    let project = dir.path().join("project");
    std::fs::create_dir(&project).unwrap();
    let core = core(dir.path());
    let binary = opencode(dir.path());
    let script = std::fs::read_to_string(&binary).unwrap();
    let one = r#""directory": os.getcwd()}]))"#;
    assert!(script.contains(one));
    std::fs::write(
        &binary,
        script.replace(
            one,
            r#""directory": os.getcwd()},
                      {"id": "ses_other", "created": int(time.time() * 1000),
                       "directory": os.getcwd()}]))"#,
        ),
    )
    .unwrap();
    let spec = agent::Spec {
        provider: ProviderKind::Opencode,
        binary,
        args: vec![],
        model: None,
        effort: None,
        cwd: project,
        runtime: core.state.clone(),
        add_dirs: vec![],
        resume: None,
    };
    let session = core
        .native
        .prepare_scoped(&core, "c", "orchestrator", &spec, "")
        .unwrap();
    let outcome = run_turn(&core, &session).unwrap();
    assert_eq!(outcome.session, None);
    assert_eq!(session.identity(), None);
}

struct LookupTurn {
    core: Arc<Core>,
    session: Arc<Session>,
    conversation: String,
    cancel: Arc<AtomicBool>,
    ended: Receiver<Result<agent::Outcome>>,
    script: PathBuf,
    _dir_dropped_last: TestDir,
}

fn recording_opencode(dir: &Path, listing: &str, turn: &str) -> PathBuf {
    let script = opencode(dir);
    let source = std::fs::read_to_string(&script).unwrap();
    let list = "\"list\" in sys.argv[1:]:\n";
    let answer = "print(json.dumps({\"type\": \"text\"";
    assert!(source.contains(list) && source.contains(answer));
    let record = "    print(os.getpid(), file=open(__file__ + \".lookups\", \"a\"))\n";
    let source = source
        .replace(list, &format!("{list}{record}{listing}"))
        .replace(answer, &format!("{turn}{answer}"));
    std::fs::write(&script, source).unwrap();
    script
}

fn lookup_turn(listing: &str, turn_script: &str) -> LookupTurn {
    let dir = test_tempdir();
    let core = core(dir.path());
    core.native
        .lookup_interval
        .set(Duration::from_millis(50))
        .unwrap();
    let script = recording_opencode(dir.path(), listing, turn_script);
    start_lookup_turn(dir, core, script)
}

fn start_lookup_turn(dir: TestDir, core: Arc<Core>, script: PathBuf) -> LookupTurn {
    let conversation = core
        .store
        .create_conversation(dir.path().to_str().unwrap())
        .unwrap()
        .id;
    let turn = core
        .store
        .start_turn(&conversation, "worker:task", "opencode", 0, None)
        .unwrap();
    let session = lookup_session(&core, &conversation, dir.path(), &script);
    let cancel = Arc::new(AtomicBool::new(false));
    let (send, ended) = channel();
    let (worker, registry, stop) = (session.clone(), core.clone(), cancel.clone());
    std::thread::spawn(move || {
        let _ = send.send(worker.run_completed(&registry.native, &turn.id, "work", &stop));
    });
    LookupTurn {
        core,
        session,
        conversation,
        cancel,
        ended,
        script,
        _dir_dropped_last: dir,
    }
}

fn lookup_session(core: &Arc<Core>, conversation: &str, cwd: &Path, script: &Path) -> Arc<Session> {
    let spec = agent::Spec {
        provider: ProviderKind::Opencode,
        binary: script.into(),
        args: vec![],
        model: None,
        effort: None,
        cwd: cwd.into(),
        runtime: core.state.clone(),
        add_dirs: vec![],
        resume: None,
    };
    let session = core
        .native
        .prepare_scoped(core, conversation, "worker:task", &spec, "")
        .unwrap();
    session
        .set_tool_handler(Arc::new(|_, _| Ok(json!({"recorded":true}))))
        .unwrap();
    session
}

impl LookupTurn {
    fn beside_script(&self, suffix: &str) -> PathBuf {
        let mut path = self.script.as_os_str().to_owned();
        path.push(suffix);
        path.into()
    }

    fn lookup_pids(&self) -> Vec<String> {
        std::fs::read_to_string(self.beside_script(".lookups"))
            .unwrap_or_default()
            .lines()
            .map(str::to_owned)
            .collect()
    }

    fn first_lookup(&self) -> String {
        let deadline = Instant::now() + Duration::from_secs(60);
        loop {
            if let Some(pid) = self.lookup_pids().into_iter().next() {
                return pid;
            }
            assert!(Instant::now() < deadline, "no session lookup ran");
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    fn release(&self) {
        std::fs::write(self.beside_script(".release"), "").unwrap();
    }

    fn outcome(&self) -> Result<agent::Outcome> {
        self.ended
            .recv_timeout(Duration::from_secs(60))
            .expect("the turn must end")
    }

    fn stored(&self) -> store::Turn {
        self.core
            .store
            .last_turn(&self.conversation, "worker:task")
            .unwrap()
            .unwrap()
    }

    fn cancel_hanging_lookup(&self) -> Result<agent::Outcome> {
        let pid = self.first_lookup();
        let cancelled = Instant::now();
        self.cancel.store(true, Ordering::SeqCst);
        let outcome = self.outcome();
        let waited = cancelled.elapsed();
        assert!(waited < Duration::from_millis(2500), "{waited:?}");
        let alive = Command::new("kill")
            .args(["-0", &pid])
            .stderr(Stdio::null())
            .status()
            .unwrap();
        assert!(!alive.success(), "lookup {pid} still runs");
        outcome
    }
}

const CALL_TOOL_AND_AWAIT_RELEASE: &str = r#"import urllib.request
body = {"jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": {
    "name": "record_evidence",
    "arguments": {"turn": os.environ["FIXTURE_TURN"], "label": "l", "text": "t"}}}
urllib.request.urlopen(urllib.request.Request(
    os.environ["ANTISLOP_MCP_URL"], json.dumps(body).encode(),
    {"Authorization": "Bearer " + os.environ["ANTISLOP_MCP_TOKEN"],
     "Content-Type": "application/json"}), timeout=30).read()
while not os.path.exists(__file__ + ".release"):
    time.sleep(0.02)
"#;

const HANGING_LIST: &str = "    time.sleep(60)\n";

#[test]
fn an_ambiguous_lookup_is_not_repeated_while_the_turn_runs() {
    let two = r#"    print(json.dumps([{"id": id, "created": int(time.time() * 1000),
                       "directory": os.getcwd()} for id in ("ses_one", "ses_two")]))
    sys.exit(0)
"#;
    let turn = lookup_turn(two, CALL_TOOL_AND_AWAIT_RELEASE);
    turn.first_lookup();
    std::thread::sleep(Duration::from_millis(600));
    assert_eq!(turn.lookup_pids().len(), 1, "during the turn");
    turn.release();
    assert_eq!(turn.outcome().unwrap().session, None);
    assert_eq!(turn.lookup_pids().len(), 2, "one more after the result");
    assert_eq!(turn.session.identity(), None);
    assert_eq!(turn.stored().session_id, None);
}

#[test]
fn a_session_listed_late_is_bound_during_the_turn() {
    let late = r#"    if len(open(__file__ + ".lookups").readlines()) == 1:
        print("[]")
        sys.exit(0)
"#;
    let turn = lookup_turn(late, CALL_TOOL_AND_AWAIT_RELEASE);
    let deadline = Instant::now() + Duration::from_secs(60);
    while turn.stored().session_id.is_none() && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(20));
    }
    assert_eq!(turn.stored().session_id.as_deref(), Some("ses_found"));
    assert_eq!(turn.stored().status, store::TurnStatus::Running);
    assert_eq!(turn.lookup_pids().len(), 2);
    turn.release();
    assert_eq!(
        turn.outcome().unwrap().session.as_deref(),
        Some("ses_found")
    );
}

#[test]
fn cancelling_ends_a_hanging_lookup_and_the_turn() {
    let turn = lookup_turn(HANGING_LIST, CALL_TOOL_AND_AWAIT_RELEASE);
    let error = turn.cancel_hanging_lookup().unwrap_err();
    assert_eq!(error.to_string(), mcp::CANCELLED);
}

#[test]
fn cancelling_the_lookup_after_the_result_still_returns_the_result() {
    let turn = lookup_turn(HANGING_LIST, "");
    assert_eq!(turn.cancel_hanging_lookup().unwrap().session, None);
}

#[test]
fn pi_resume_validation_names_missing_and_corrupt_sessions() {
    let dir = test_tempdir();
    let path = dir.path().join("session.jsonl");
    let check =
        || launch::providers::pi::check_resume(path.to_str().unwrap()).map_err(|e| e.to_string());
    assert!(check().unwrap_err().contains("Pi resume session"));
    std::fs::write(&path, "{broken\n").unwrap();
    assert!(check().unwrap_err().contains("Pi resume JSONL entry 1"));
    std::fs::write(
        &path,
        "{\"type\":\"session\",\"version\":3,\"id\":\"s\"}\n{\"type\":\"message\",\"id\":\"m\"}\n",
    )
    .unwrap();
    check().unwrap();
}
