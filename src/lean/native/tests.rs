use super::*;
use crate::test_resources::TestDir;
use crate::{config::ProviderKind, lean::core::orchestration::approvals::approver};
use serde_json::json;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::mpsc::{Receiver, channel};
use std::{env, fs, fs::Permissions, os::unix::fs::PermissionsExt, sync::mpsc, thread};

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

fn test_tempdir() -> crate::test_resources::TestDir {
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

fn core(dir: &Path) -> Arc<Core> {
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

    let mut observed = None;
    let deadline = Instant::now() + Duration::from_secs(60);
    while Instant::now() < deadline {
        if let Err(error) = session.check_alive() {
            let error = error.to_string();
            // The exit can be seen before the reader has drained the output.
            let complete = error.contains("provider detail 73");
            observed = Some(error);
            if complete {
                break;
            }
        }
        std::thread::sleep(Duration::from_millis(25));
    }

    let error = observed.expect("the process should exit promptly");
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

fn claude_spec(core: &Core, dir: &Path, binary: std::path::PathBuf) -> agent::Spec {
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
            profile: config.resolve(WorkKind::Orchestration, RoleKind::Orchestrator),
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
        while session.terminal.lock().unwrap().exited().is_none()
            || !terminal::tail(&session.screen, SCREEN_LINES).contains(line)
        {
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
                    profile: Ok(profile.clone()),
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
