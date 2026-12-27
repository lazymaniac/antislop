#[path = "lean_protocol/code_review.rs"]
mod code_review;
mod common;
mod support;
use antislop::lean::daemon::{Client, Request};
use serde_json::{Value, json};
use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

fn fake_codex(dir: &Path) -> PathBuf {
    let script = dir.join("codex");
    std::fs::write(
        &script,
        r#"#!/usr/bin/env python3
import json, sys
prompt = sys.argv[-1]
thread = "orch"
if "Then call submit_reframing" in prompt:
    thread = "orch-reframing"
    answer = "```reframing\n" + json.dumps({"expert_contrast": "none", "rawest_material": "the request", "methods_and_tools": "inspection", "independent_evidence": "none available", "reframed_request": "inspect the requested fixture"}) + "\n```"
elif "SESSION PHASE: INTERVIEW." in prompt:
    answer = "```requirements\nGoal, scope and acceptance: inspect the requested fixture.\n```"
elif "propose" in prompt or "SESSION PHASE: planning" in prompt:
    answer = "Plan:\n```plan\n{\"tasks\": [{\"id\": \"t1\", \"title\": \"T1\", \"goal\": \"g\", \"change_kind\": \"none\", \"kind\": \"analysis\", \"reviewer\": {\"summary\": \"f\"}}]}\n```"
else:
    answer = "answer: " + prompt.splitlines()[-1] if prompt else "answer: ok"
print(json.dumps({"type": "thread.started", "thread_id": thread}))
print(json.dumps({"type": "item.completed", "item": {"type": "agent_message", "text": answer}}))
print(json.dumps({"type": "turn.completed", "usage": {"input_tokens": 10, "output_tokens": 5}}))
"#,
    )
    .unwrap();
    support::install_task_protocol(&script);
    std::fs::set_permissions(&script, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
    common::interactive(&script);
    script
}

fn fake_agy(dir: &Path) -> PathBuf {
    let script = dir.join("agy");
    std::fs::write(
        &script,
        r#"#!/usr/bin/env python3
import json, sys
prompt = sys.argv[-1]
import os, time, re
root = os.path.dirname(__file__)
if 'independent plan reviewer' in prompt and os.path.exists(os.path.join(root, 'hold-plan-review')):
    open(os.path.join(root, 'plan-review-started'), 'w').close()
    while not os.path.exists(os.path.join(root, 'release-plan-review')): time.sleep(0.01)
if 'independent code checker' in prompt:
    body = json.dumps({"jsonrpc": "2.0", "id": 5, "method": "tools/list"}).encode()
    headers = {"Authorization": "Bearer " + os.environ["ANTISLOP_MCP_TOKEN"], "Content-Type": "application/json"}
    from urllib.request import Request, urlopen
    tools = json.load(urlopen(Request(os.environ["ANTISLOP_MCP_URL"], body, headers), timeout=30))["result"]["tools"]
    schema = next(tool["inputSchema"] for tool in tools if tool["name"] == "report_findings")
    checks = schema["properties"]["checks"]["required"]
    _fixture_tool("report_findings", checks={check: {"status": "passed"} for check in checks}, findings=[])
    sys.exit()
if 'independent plan reviewer' in prompt or 'independent Task Reviewer' in prompt or 'independent delivery auditor' in prompt:
    ids = re.findall(r'^- ([A-Za-z0-9_.-]+): ', prompt, re.M)
    answer = '```verdict\n'+json.dumps({'approved':True,'findings':[],'coverage':{i:{'status':'ok','note':'fixture checked'} for i in ids}})+'\n```'
else:
    answer = 'ok'
print(json.dumps({"event": "init", "conversation_id": "worker-1"}))
print(json.dumps({"event": "result", "result": {"conversation_id": "worker-1", "status": "SUCCESS", "response": answer, "usage": {}}}))
"#,
    )
    .unwrap();
    support::install_task_protocol(&script);
    std::fs::set_permissions(&script, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
    common::interactive(&script);
    script
}

fn write_config(dir: &Path, codex: &Path, agy: &Path) -> PathBuf {
    let config_path = dir.join("antislop.toml");
    let content = common::fixture_config_toml(codex, Some(agy));
    std::fs::write(&config_path, content).unwrap();
    config_path
}

struct DaemonGuard {
    child: common::ChildGuard,
    client: Client,
    state: PathBuf,
}

impl DaemonGuard {
    fn start(project: &Path, config: &Path, state: &Path) -> Self {
        common::runtime_environment(project);
        std::fs::create_dir_all(state).unwrap();
        std::fs::set_permissions(state, std::os::unix::fs::PermissionsExt::from_mode(0o700))
            .unwrap();
        let mut child = std::process::Command::new(env!("CARGO_BIN_EXE_antislop"))
            .arg("__core")
            .arg(project)
            .arg(config)
            .arg(state)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::inherit())
            .spawn()
            .map(common::ChildGuard::new)
            .unwrap();
        let client = Client::at(state);
        let deadline = Instant::now() + Duration::from_secs(120);
        while Instant::now() < deadline {
            if client
                .call(&Request::Control(
                    antislop::lean::daemon::ControlRequest::Identity,
                ))
                .is_ok()
            {
                return Self {
                    child,
                    client,
                    state: state.to_path_buf(),
                };
            }
            std::thread::sleep(Duration::from_millis(25));
        }
        let _ = child.kill();
        let _ = child.wait();
        panic!("daemon did not start within 10 seconds");
    }

    /// Accepts the latest proposed plan once its independent review approved
    /// it; a plan the user did not accept never starts.
    fn accept_active_plan(&self, conversation: &str) -> String {
        let deadline = Instant::now() + Duration::from_secs(120);
        loop {
            let plans = self
                .call_raw(&json!({"op":"plans","conversation":conversation}))
                .unwrap();
            if let Some(plan) = plans["active_plan_id"].as_str()
                && self
                    .call_raw(&json!({"op":"resume","conversation":conversation,"plan":plan}))
                    .is_ok()
            {
                return plan.to_owned();
            }
            assert!(Instant::now() < deadline, "reviewed plan was not accepted");
            std::thread::sleep(Duration::from_millis(50));
        }
    }

    fn wait_for_planning(&self, conversation: &str) {
        // Parallel protocol tests launch independent PTYs and daemons. Use the
        // same budget as plan completion instead of assuming a five-second startup.
        let deadline = Instant::now() + Duration::from_secs(120);
        let mut confirmed: Option<String> = None;
        loop {
            let reply = self
                .call_raw(&json!({"op":"events","conversation":conversation,"after":0,"wait_ms":0}))
                .unwrap();
            let events = reply["events"].as_array().unwrap();
            if events
                .iter()
                .any(|event| event["kind"] == "workflow" && event["payload"]["phase"] == "planning")
            {
                return;
            }
            // Planning starts once the user confirms the summarised scope.
            let confirmation = events
                .iter()
                .rev()
                .find(|event| event["kind"] == "scope_confirmation_requested")
                .and_then(|event| event["payload"]["question"]["id"].as_str());
            if let Some(id) = confirmation
                && confirmed.as_deref() != Some(id)
            {
                self.call_raw(&json!({
                    "op": "send",
                    "conversation": conversation,
                    "text": format!("Interview answer ({id})\nAnswer: Confirm scope"),
                }))
                .unwrap();
                confirmed = Some(id.to_owned());
            }
            assert!(
                Instant::now() < deadline,
                "interview did not start planning automatically; last response: {reply}"
            );
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    fn call_raw(&self, json_payload: &Value) -> std::result::Result<Value, String> {
        self.call_as(None, json_payload)
    }

    /// A request from the frontend named `client`; unnamed when `None`.
    fn call_as(
        &self,
        client: Option<&str>,
        json_payload: &Value,
    ) -> std::result::Result<Value, String> {
        let socket_path = antislop::lean::daemon::socket(&self.state);
        let mut stream = UnixStream::connect(&socket_path).unwrap();
        let mut bytes =
            serde_json::to_vec(&json!({"protocol":6,"request":json_payload,"client":client}))
                .unwrap();
        bytes.push(b'\n');
        stream.write_all(&bytes).unwrap();
        let mut reader = BufReader::new(stream);
        let mut line = String::new();
        reader.read_line(&mut line).unwrap();
        let resp: Value = serde_json::from_str(&line).unwrap();
        if let Some(err) = resp["error"].as_str() {
            Err(err.to_string())
        } else {
            Ok(resp["data"].clone())
        }
    }
}

impl Drop for DaemonGuard {
    fn drop(&mut self) {
        common::stop_daemon(&self.client);
        self.child.stop();
    }
}

#[test]
fn test_conversations_structured_summary() {
    let dir = common::tempdir();
    let dir_path = dir.path().canonicalize().unwrap();
    let project = dir_path.join("project");
    std::fs::create_dir(&project).unwrap();
    common::initialize_git_project(&project);
    let codex = fake_codex(&dir_path);
    let agy = fake_agy(&dir_path);
    let config = write_config(&dir_path, &codex, &agy);
    let state = dir_path.join("state");

    let daemon = DaemonGuard::start(&project, &config, &state);

    // Initially no conversations
    let convs = daemon.call_raw(&json!({"op": "conversations"})).unwrap();
    let array = convs.as_array().expect("must be array");
    assert!(array.is_empty());

    // Start a new conversation
    let started = daemon.call_raw(&json!({"op": "start"})).unwrap();
    let conv_id = started["id"].as_str().expect("must have conv id");

    // Query conversations again
    let convs = daemon.call_raw(&json!({"op": "conversations"})).unwrap();
    let array = convs.as_array().expect("must be array");
    assert_eq!(array.len(), 1);
    let item = &array[0];
    assert_eq!(item["id"], conv_id);
    assert_eq!(item["project"], project.to_str().unwrap());
    assert!(item["created_ms"].as_u64().unwrap() > 0);
    assert_eq!(item["status"], "idle");
    assert!(item["active_plan"].is_null());
    assert_eq!(item["tasks_total"], 0);
    assert_eq!(item["tasks_done"], 0);
    assert!(item["revision_token"].as_str().unwrap().len() >= 8);
}

#[test]
fn test_history_and_events_pagination_and_unavailable_flag() {
    let dir = common::tempdir();
    let dir_path = dir.path().canonicalize().unwrap();
    let project = dir_path.join("project");
    std::fs::create_dir(&project).unwrap();
    common::initialize_git_project(&project);
    let codex = fake_codex(&dir_path);
    let agy = fake_agy(&dir_path);
    let config = write_config(&dir_path, &codex, &agy);
    let state = dir_path.join("state");

    let daemon = DaemonGuard::start(&project, &config, &state);
    let started = daemon.call_raw(&json!({"op": "start"})).unwrap();
    let conv_id = started["id"].as_str().unwrap();

    // Send 3 messages to generate multiple events
    for i in 1..=3 {
        daemon
            .call_raw(&json!({
                "op": "send",
                "conversation": conv_id,
                "text": format!("message {i}")
            }))
            .unwrap();
    }

    // Let orchestrator finish turns
    std::thread::sleep(Duration::from_millis(500));

    // Test History pagination
    let page1 = daemon
        .call_raw(&json!({
            "op": "history",
            "conversation": conv_id,
            "after": 0,
            "limit": 2
        }))
        .unwrap();
    let events1 = page1["events"].as_array().unwrap();
    assert_eq!(events1.len(), 2);
    assert_eq!(page1["after"], 0);
    assert!(page1["has_more"].as_bool().unwrap());
    assert!(!page1["history_unavailable"].as_bool().unwrap());
    let next_after = page1["next_after"].as_u64().unwrap();
    assert_eq!(next_after, events1.last().unwrap()["seq"].as_u64().unwrap());

    // Fetch next page
    let page2 = daemon
        .call_raw(&json!({
            "op": "history",
            "conversation": conv_id,
            "after": next_after,
            "limit": 50
        }))
        .unwrap();
    let events2 = page2["events"].as_array().unwrap();
    assert!(!events2.is_empty());
    assert!(!page2["history_unavailable"].as_bool().unwrap());

    // Out-of-bounds history query -> history_unavailable flag is true
    let page_oob = daemon
        .call_raw(&json!({
            "op": "history",
            "conversation": conv_id,
            "after": 99999,
            "limit": 10
        }))
        .unwrap();
    assert!(page_oob["history_unavailable"].as_bool().unwrap());

    // Test Events pagination
    let events_resp = daemon
        .call_raw(&json!({
            "op": "events",
            "conversation": conv_id,
            "after": 0,
            "wait_ms": 0,
            "limit": 2
        }))
        .unwrap();
    let evs = events_resp["events"].as_array().unwrap();
    assert_eq!(evs.len(), 2);
    assert!(events_resp["has_more"].as_bool().unwrap());
    assert!(!events_resp["history_unavailable"].as_bool().unwrap());
    assert!(events_resp["total"].as_u64().unwrap() >= 2);
    assert_eq!(events_resp["oldest_seq"], 1);

    // Out-of-bounds events query
    let events_oob = daemon
        .call_raw(&json!({
            "op": "events",
            "conversation": conv_id,
            "after": 99999,
            "wait_ms": 0,
            "limit": 10
        }))
        .unwrap();
    assert!(events_oob["history_unavailable"].as_bool().unwrap());
}

#[test]
fn test_message_addressing_validation_and_mail_queue() {
    let dir = common::tempdir();
    let dir_path = dir.path().canonicalize().unwrap();
    let project = dir_path.join("project");
    std::fs::create_dir(&project).unwrap();
    common::initialize_git_project(&project);
    let codex = fake_codex(&dir_path);
    let agy = fake_agy(&dir_path);
    let config = write_config(&dir_path, &codex, &agy);
    let state = dir_path.join("state");

    let daemon = DaemonGuard::start(&project, &config, &state);
    let started = daemon.call_raw(&json!({"op": "start"})).unwrap();
    let conv_id = started["id"].as_str().unwrap();

    // 1. Valid explicit addressing to orchestrator
    daemon
        .call_raw(&json!({
            "op": "send",
            "conversation": conv_id,
            "text": "addressed to orchestrator",
            "to": "orchestrator"
        }))
        .unwrap();

    // 1b. Valid explicit addressing to plan-reviewer
    daemon
        .call_raw(&json!({
            "op": "send",
            "conversation": conv_id,
            "text": "addressed to reviewer",
            "to": "plan-reviewer"
        }))
        .unwrap();

    // 2. Invalid recipient role rejection
    let err = daemon
        .call_raw(&json!({
            "op": "send",
            "conversation": conv_id,
            "text": "addressed to bad role",
            "to": "nonexistent_role"
        }))
        .unwrap_err();
    assert!(err.contains("nonexistent_role"), "error was: {err}");

    // 3. Broadcast to 'all' rejected without active plan tasks
    let err_broadcast = daemon
        .call_raw(&json!({
            "op": "send",
            "conversation": conv_id,
            "text": "broadcast message",
            "to": "all"
        }))
        .unwrap_err();
    assert!(
        err_broadcast.contains("no valid recipients for broadcast"),
        "error was: {err_broadcast}"
    );

    // 4. Review mail_rejected events were produced in event log
    let hist = daemon
        .call_raw(&json!({
            "op": "history",
            "conversation": conv_id,
            "after": 0,
            "limit": 100
        }))
        .unwrap();
    let rejected_events: Vec<_> = hist["events"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|e| e["kind"] == "mail_rejected")
        .collect();
    assert_eq!(
        rejected_events.len(),
        2,
        "both rejected messages should emit mail_rejected events"
    );
    assert_eq!(
        rejected_events[0]["payload"]["recipient"],
        "nonexistent_role"
    );
    assert_eq!(rejected_events[1]["payload"]["recipient"], "all");

    // 5. Query mail queue states
    let mail_resp = daemon
        .call_raw(&json!({
            "op": "mail",
            "conversation": conv_id
        }))
        .unwrap();
    let mail_list = mail_resp.as_array().expect("mail must be an array");
    assert!(!mail_list.is_empty());
    let first_mail = &mail_list[0];
    assert!(first_mail["created_ms"].as_u64().unwrap() > 0);
    assert!(first_mail["state"] == "delivered" || first_mail["state"] == "queued");

    // 6. Project validation
    let err_foreign = daemon
        .call_raw(&json!({
            "op": "send",
            "conversation": "foreign-conv-123",
            "text": "hello"
        }))
        .unwrap_err();
    assert!(
        err_foreign.contains("no conversation") || err_foreign.contains("does not belong"),
        "error was: {err_foreign}"
    );
}

#[test]
fn test_sessions_structured_data() {
    let dir = common::tempdir();
    let dir_path = dir.path().canonicalize().unwrap();
    let project = dir_path.join("project");
    std::fs::create_dir(&project).unwrap();
    common::initialize_git_project(&project);
    let codex = fake_codex(&dir_path);
    let agy = fake_agy(&dir_path);
    let config = write_config(&dir_path, &codex, &agy);
    let state = dir_path.join("state");

    let daemon = DaemonGuard::start(&project, &config, &state);
    let started = daemon.call_raw(&json!({"op": "start"})).unwrap();
    let conv_id = started["id"].as_str().unwrap();

    daemon
        .call_raw(&json!({
            "op": "send",
            "conversation": conv_id,
            "text": "trigger session turn"
        }))
        .unwrap();

    let deadline = Instant::now() + Duration::from_secs(120);
    let mut last_status = String::new();
    let mut sess = Value::Null;
    while Instant::now() < deadline {
        let sessions_resp = daemon
            .call_raw(&json!({
                "op": "sessions",
                "conversation": conv_id
            }))
            .unwrap();
        let sessions = sessions_resp.as_array().expect("sessions must be array");
        if !sessions.is_empty() {
            sess = sessions[0].clone();
            last_status = sess["status"].as_str().unwrap_or("").to_string();
            if last_status == "done" {
                break;
            }
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    assert_eq!(last_status, "done");
    assert_eq!(sess["role"], "orchestrator");
    assert!(sess["started_ms"].as_u64().unwrap() > 0);
    assert!(sess["finished_ms"].as_u64().unwrap() > 0);
    let context = daemon
        .client
        .call(&Request::Session(
            antislop::lean::daemon::SessionRequest::RunContext {
                conversation: conv_id.into(),
                turn: sess["turn_id"].as_str().unwrap().into(),
            },
        ))
        .unwrap();
    assert_eq!(context["conversation"], conv_id);
    assert_eq!(context["role"], "orchestrator");
    assert_eq!(context["provider"], "codex");
    assert!(context.get("backend").is_none());
    assert_eq!(context["profile"], "orchestrator");
    assert_eq!(context["cwd"], project.to_str().unwrap());
    assert!(context.get("access").is_none());
    assert_eq!(context["provider_thread_id"], "orch-reframing");
    assert!(context["provider_session_id"].is_null());
    let other = daemon.call_raw(&json!({"op":"start"})).unwrap();
    let hidden = daemon
        .call_raw(&json!({
            "op":"run_context", "conversation":other["id"], "turn":sess["turn_id"]
        }))
        .unwrap();
    assert!(hidden.is_null());
}

#[test]
fn test_revision_token_review_and_stale_revision_rejection() {
    let dir = common::tempdir();
    let dir_path = dir.path().canonicalize().unwrap();
    let project = dir_path.join("project");
    std::fs::create_dir(&project).unwrap();
    common::initialize_git_project(&project);
    let codex = fake_codex(&dir_path);
    let agy = fake_agy(&dir_path);
    let config = write_config(&dir_path, &codex, &agy);
    let state = dir_path.join("state");

    let daemon = DaemonGuard::start(&project, &config, &state);
    let started = daemon.call_raw(&json!({"op": "start"})).unwrap();
    let conv_id = started["id"].as_str().unwrap();

    // 1. Get conversation scope hash from summary
    let convs = daemon.call_raw(&json!({"op": "conversations"})).unwrap();
    let current_scope = convs[0]["revision_token"].as_str().unwrap().to_string();

    // 2. Cancel with stale revision_token -> must be rejected with 'stale_revision'
    let stale_err = daemon
        .call_raw(&json!({
            "op": "cancel",
            "conversation": conv_id,
            "revision_token": "stale_revision_token_12345"
        }))
        .unwrap_err();
    assert!(
        stale_err.contains("stale_revision"),
        "error was: {stale_err}"
    );

    // 3. Cancel with correct revision_token -> succeeds
    let cancel_ok = daemon
        .call_raw(&json!({
            "op": "cancel",
            "conversation": conv_id,
            "revision_token": current_scope
        }))
        .unwrap();
    assert!(cancel_ok.is_null());

    // 4. Cancel without revision_token -> succeeds as an unconditional cancellation
    let cancel_none = daemon
        .call_raw(&json!({
            "op": "cancel",
            "conversation": conv_id
        }))
        .unwrap();
    assert!(cancel_none.is_null());

    // 5. The removed accept operation has no decoder.
    let accept_err = daemon
        .call_raw(&json!({
            "op": "accept",
            "conversation": conv_id,
            "plan": "P99",
            "revision_token": "stale_plan_hash"
        }))
        .unwrap_err();
    assert!(
        accept_err.contains("unknown variant `accept`"),
        "error was: {accept_err}"
    );

    // 6. Resume with stale revision_token -> rejected with 'stale_revision'
    let resume_err = daemon
        .call_raw(&json!({
            "op": "resume",
            "conversation": conv_id,
            "plan": "P99",
            "revision_token": "stale_plan_hash"
        }))
        .unwrap_err();
    assert!(
        resume_err.contains("stale_revision"),
        "error was: {resume_err}"
    );

    // 7. Review with stale revision_token -> rejected with 'stale_revision'
    let review_err = daemon
        .call_raw(&json!({
            "op": "review",
            "conversation": conv_id,
            "plan": "P99",
            "id": "T1",
            "revision_token": "stale_diff_hash"
        }))
        .unwrap_err();
    assert!(
        review_err.contains("stale_revision"),
        "error was: {review_err}"
    );
}

#[test]
fn grouped_requests_reach_each_daemon_dispatch_domain() {
    use antislop::lean::daemon::{
        ControlRequest, ConversationRequest, HistoryRequest, SessionRequest, TerminalRequest,
    };

    let dir = common::tempdir();
    let dir_path = dir.path().canonicalize().unwrap();
    let project = dir_path.join("project");
    std::fs::create_dir(&project).unwrap();
    common::initialize_git_project(&project);
    let codex = fake_codex(&dir_path);
    let agy = fake_agy(&dir_path);
    let config = write_config(&dir_path, &codex, &agy);
    let state = dir_path.join("state");
    let daemon = DaemonGuard::start(&project, &config, &state);

    let identity = daemon
        .client
        .call(&Request::Control(ControlRequest::Identity))
        .unwrap();
    assert_eq!(identity["project"], project.to_string_lossy().as_ref());
    let started = daemon
        .client
        .call(&Request::Control(ControlRequest::Start))
        .unwrap();
    let conversation = started["id"].as_str().unwrap().to_owned();

    assert_eq!(
        daemon
            .client
            .call(&Request::Session(SessionRequest::Sessions {
                conversation: conversation.clone(),
            }))
            .unwrap(),
        json!([])
    );
    assert!(
        daemon
            .client
            .call(&Request::History(HistoryRequest::Events {
                conversation: conversation.clone(),
                after: 0,
                wait_ms: 0,
            }))
            .unwrap()["events"]
            .is_array()
    );
    assert!(
        daemon
            .client
            .call(&Request::Conversation(ConversationRequest::Plans {
                conversation: conversation.clone(),
                offset: None,
                limit: None,
            }))
            .unwrap()
            .is_object()
    );
    let terminal_error = daemon
        .client
        .call(&Request::Terminal(TerminalRequest::TerminalRead {
            conversation: conversation.clone(),
            role: "writer".into(),
            handle: "missing-handle".into(),
            after: 0,
        }))
        .unwrap_err();
    assert!(terminal_error.to_string().contains("native session ended"));
    daemon
        .client
        .call(&Request::Session(SessionRequest::DeleteSession {
            conversation: conversation.clone(),
            discard: false,
        }))
        .unwrap();
    assert!(
        !daemon
            .client
            .call(&Request::Control(ControlRequest::Conversations))
            .unwrap()
            .as_array()
            .unwrap()
            .iter()
            .any(|summary| summary["id"] == conversation)
    );
}

#[test]
fn test_wire_request_deny_unknown_fields_and_defaults() {
    let dir = common::tempdir();
    let dir_path = dir.path().canonicalize().unwrap();
    let project = dir_path.join("project");
    std::fs::create_dir(&project).unwrap();
    common::initialize_git_project(&project);
    let codex = fake_codex(&dir_path);
    let agy = fake_agy(&dir_path);
    let config = write_config(&dir_path, &codex, &agy);
    let state = dir_path.join("state");

    let daemon = DaemonGuard::start(&project, &config, &state);

    let started = daemon.call_raw(&json!({"op": "start"})).unwrap();
    let conv_id = started["id"].as_str().unwrap();

    // Reject unknown fields due to #[serde(deny_unknown_fields)]
    let err = daemon
        .call_raw(&json!({
            "op": "send",
            "conversation": conv_id,
            "text": "test",
            "unrecognized_field": true
        }))
        .unwrap_err();
    assert!(err.contains("unknown field"), "error was: {err}");

    // Accept missing optional fields: send text without 'to'
    let send_ok = daemon
        .call_raw(&json!({
            "op": "send",
            "conversation": conv_id,
            "text": "plain message"
        }))
        .unwrap();
    assert!(send_ok.as_u64().unwrap() > 0);
}

#[test]
fn test_stale_revision_forced_change_between_read_and_execution_has_no_side_effects() {
    let dir = common::tempdir();
    let dir_path = dir.path().canonicalize().unwrap();
    let project = dir_path.join("project");
    std::fs::create_dir(&project).unwrap();
    common::initialize_git_project(&project);
    let codex = fake_codex(&dir_path);
    let agy = fake_agy(&dir_path);
    let config = write_config(&dir_path, &codex, &agy);
    let state = dir_path.join("state");

    let daemon = DaemonGuard::start(&project, &config, &state);

    let started = daemon.call_raw(&json!({"op": "start"})).unwrap();
    let conv_id = started["id"].as_str().unwrap();

    // 1. Read current conversation scope hash
    let convs = daemon.call_raw(&json!({"op": "conversations"})).unwrap();
    let scope_at_read = convs[0]["revision_token"].as_str().unwrap().to_string();

    // 2. Change runtime state deterministically, without launching agents.
    daemon
        .call_raw(&json!({"op":"pause", "conversation":conv_id,"paused":true}))
        .unwrap();
    let changed = daemon.call_raw(&json!({"op":"conversations"})).unwrap();
    let scope_after_change = changed[0]["revision_token"].as_str().unwrap().to_owned();
    assert_ne!(scope_at_read, scope_after_change);

    // 3. Execution attempt with scope_at_read (stale scope)
    let stale_err = daemon
        .call_raw(&json!({
            "op": "cancel",
            "conversation": conv_id,
            "revision_token": scope_at_read
        }))
        .unwrap_err();
    assert!(
        stale_err.contains("stale_revision"),
        "error must be stale_revision, got: {stale_err}"
    );

    // 4. Review ZERO side effects: conversation was not cancelled, events remain intact
    let convs_after = daemon.call_raw(&json!({"op": "conversations"})).unwrap();
    assert_eq!(convs_after[0]["id"], conv_id);
    assert_eq!(
        convs_after[0]["revision_token"].as_str().unwrap(),
        scope_after_change,
        "state must remain untouched after stale scope error"
    );

    // 5. The removed accept operation is rejected rather than interpreted:
    let plan_stale_err = daemon
        .call_raw(&json!({
            "op": "accept",
            "conversation": conv_id,
            "plan": "P_nonexistent",
            "revision_token": "outdated_plan_hash"
        }))
        .unwrap_err();
    assert!(
        plan_stale_err.contains("unknown variant `accept`"),
        "error must be stale_revision, got: {plan_stale_err}"
    );

    // 6. Test resume with stale scope:
    let resume_stale_err = daemon
        .call_raw(&json!({
            "op": "resume",
            "conversation": conv_id,
            "plan": "P_nonexistent",
            "revision_token": "outdated_resume_hash"
        }))
        .unwrap_err();
    assert!(
        resume_stale_err.contains("stale_revision"),
        "error must be stale_revision, got: {resume_stale_err}"
    );

    // 7. Test review with stale scope:
    let review_stale_err = daemon
        .call_raw(&json!({
            "op": "review",
            "conversation": conv_id,
            "plan": "P_nonexistent",
            "id": "T_nonexistent",
            "revision_token": "outdated_diff_hash"
        }))
        .unwrap_err();
    assert!(
        review_stale_err.contains("stale_revision"),
        "error must be stale_revision, got: {review_stale_err}"
    );
}

#[test]
fn test_task_scoped_query_includes_freshness_token() {
    let dir = common::tempdir();
    let dir_path = dir.path().canonicalize().unwrap();
    let project = dir_path.join("project");
    std::fs::create_dir(&project).unwrap();
    common::initialize_git_project(&project);
    // Initialize git repo in project so git commands succeed
    let _ = std::process::Command::new("git")
        .args(["init"])
        .current_dir(&project)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .output();
    let _ = std::process::Command::new("git")
        .args(["commit", "--allow-empty", "-m", "init"])
        .current_dir(&project)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_AUTHOR_NAME", "test")
        .env("GIT_AUTHOR_EMAIL", "test@test.com")
        .env("GIT_COMMITTER_NAME", "test")
        .env("GIT_COMMITTER_EMAIL", "test@test.com")
        .output();

    let codex = fake_codex(&dir_path);
    let agy = fake_agy(&dir_path);
    let config = write_config(&dir_path, &codex, &agy);
    let state = dir_path.join("state");

    let daemon = DaemonGuard::start(&project, &config, &state);
    let started = daemon.call_raw(&json!({"op": "start"})).unwrap();
    let conv_id = started["id"].as_str().unwrap();
    std::fs::write(dir_path.join("hold-plan-review"), "").unwrap();

    daemon
        .call_raw(&json!({
            "op": "send",
            "conversation": conv_id,
            "text": "propose plan"
        }))
        .unwrap();

    daemon.wait_for_planning(conv_id);
    let review_deadline = Instant::now() + Duration::from_secs(120);
    while !dir_path.join("plan-review-started").exists() {
        assert!(
            Instant::now() < review_deadline,
            "independent review did not start"
        );
        std::thread::sleep(Duration::from_millis(20));
    }
    daemon
        .call_raw(&json!({"op":"pause","conversation":conv_id,"paused":true}))
        .unwrap();
    std::fs::write(dir_path.join("release-plan-review"), "").unwrap();
    let plan_id = daemon.accept_active_plan(conv_id);

    let deadline = Instant::now() + Duration::from_secs(120);
    loop {
        let task = daemon
            .call_raw(&json!({"op":"task_checks","conversation":conv_id,"plan":plan_id,"id":"t1"}))
            .unwrap();
        // Pause prevents the turn from running, while scheduler preparation
        // still transitions queued -> working. Wait for that persisted state.
        if task["status"] == "working" {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "paused task was not prepared: {task}"
        );
        std::thread::sleep(Duration::from_millis(20));
    }

    // Query task with conversation
    let task_resp = daemon
        .call_raw(&json!({
            "op": "task",
            "conversation": conv_id,
            "plan": plan_id,
            "id": "t1"
        }))
        .unwrap();
    assert_eq!(task_resp["status"], "working");
    assert!(task_resp["freshness_token"].is_string());
    let token = task_resp["freshness_token"].as_str().unwrap();
    assert!(!token.is_empty());

    // Query task without explicit conversation (daemon resolves it via plan)
    let task_resp2 = daemon
        .call_raw(&json!({
            "op": "task",
            "plan": plan_id,
            "id": "t1"
        }))
        .unwrap();
    assert_eq!(task_resp2["status"], "working");
    assert_eq!(task_resp2["freshness_token"].as_str().unwrap(), token);
    daemon
        .call_raw(&json!({"op":"cancel","conversation":conv_id}))
        .unwrap();
}

#[test]
fn recovery_requests_cross_the_wire_and_only_apply_to_stopped_tasks() {
    let dir = common::tempdir();
    let dir_path = dir.path().canonicalize().unwrap();
    let project = dir_path.join("project");
    std::fs::create_dir(&project).unwrap();
    common::initialize_git_project(&project);
    let codex = fake_codex(&dir_path);
    let agy = fake_agy(&dir_path);
    let config = write_config(&dir_path, &codex, &agy);
    let daemon = DaemonGuard::start(&project, &config, &dir_path.join("state"));

    let conv = daemon.call_raw(&json!({"op": "start"})).unwrap();
    let conv = conv["id"].as_str().unwrap();
    std::fs::write(dir_path.join("hold-plan-review"), "").unwrap();
    daemon
        .call_raw(&json!({"op": "send", "conversation": conv, "text": "please propose"}))
        .unwrap();
    daemon.wait_for_planning(conv);
    let review_deadline = Instant::now() + Duration::from_secs(120);
    while !dir_path.join("plan-review-started").exists() {
        assert!(
            Instant::now() < review_deadline,
            "independent review did not start"
        );
        std::thread::sleep(Duration::from_millis(20));
    }
    daemon
        .call_raw(&json!({"op":"pause","conversation":conv,"paused":true}))
        .unwrap();
    std::fs::write(dir_path.join("release-plan-review"), "").unwrap();
    daemon.accept_active_plan(conv);
    let deadline = Instant::now() + Duration::from_secs(120);
    // Candidate task rows appear before review/replanning finishes. Wait for
    // the completed planning turn, then select its final active plan and token.
    let plan = loop {
        let list = daemon.call_raw(&json!({"op":"conversations"})).unwrap();
        if let Some(plan) = list[0]["active_plan"].as_str() {
            let task = daemon
                .call_raw(&json!({"op":"task_checks","conversation":conv,"plan":plan,"id":"t1"}))
                .unwrap();
            if task["status"] == "working" && task["round"].as_u64().unwrap_or(0) >= 1 {
                break plan.to_owned();
            }
        }
        assert!(Instant::now() < deadline, "reviewed task was not queued");
        std::thread::sleep(Duration::from_millis(20));
    };
    let task = daemon
        .call_raw(&json!({"op": "task", "plan": plan, "id": "t1"}))
        .unwrap();
    let inspector = daemon
        .call_raw(&json!({"op": "task_checks", "conversation": conv, "plan": plan, "id": "t1"}))
        .unwrap();
    assert_eq!(inspector["id"], task["id"]);
    assert!(inspector["round"].as_u64().unwrap() >= task["round"].as_u64().unwrap());
    assert_eq!(inspector["checks"], task["checks"]);
    assert!(inspector.get("freshness_token").is_none_or(Value::is_null));
    let other = daemon.call_raw(&json!({"op": "start"})).unwrap();
    assert!(
        daemon
            .call_raw(
                &json!({"op": "task_checks", "conversation": other["id"], "plan": plan, "id": "t1"})
            )
            .is_err()
    );
    let token = task["freshness_token"]
        .as_str()
        .expect("a token")
        .to_owned();

    // A queued task does not need the stopped-task retry operation.
    let error = daemon
        .call_raw(&json!({
            "op": "recover", "conversation": conv, "plan": plan, "task": "t1",
            "action": "extend_rounds", "freshness_token": token
        }))
        .unwrap_err();
    assert!(error.contains("unknown variant `extend_rounds`"), "{error}");
    let error = daemon
        .call_raw(&json!({
            "op": "recover", "conversation": conv, "plan": plan, "task": "t1",
            "action": "retry_with_guidance", "freshness_token": token, "message":"Retry the existing task"
        }))
        .unwrap_err();
    assert!(
        error.contains("not waiting for recovery") || error.contains("still running"),
        "{error}"
    );

    // Unknown actions and fields are refused by the protocol.
    assert!(
        daemon
            .call_raw(&json!({
                "op": "recover", "conversation": conv, "plan": plan, "task": "t1",
                "action": "explode", "freshness_token": token
            }))
            .is_err()
    );
    daemon
        .call_raw(&json!({"op":"cancel","conversation":conv}))
        .unwrap();
}

#[test]
fn removed_options_are_refused_with_a_reason() {
    let dir = common::tempdir();
    let run = |args: &[&str]| {
        std::process::Command::new(env!("CARGO_BIN_EXE_antislop"))
            .args(args)
            .current_dir(dir.path())
            .output()
            .unwrap()
    };
    // The working directory is the project: there is no --project.
    let project = run(&["--project", "."]);
    assert!(!project.status.success());
    assert!(String::from_utf8_lossy(&project.stderr).contains("unknown option --project"));
    // Removed options and commands are not advertised.
    let help = String::from_utf8_lossy(&run(&["--help"]).stdout).into_owned();
    assert!(!help.contains("--project") && !help.contains("export"));
}

#[test]
fn unattended_start_uses_global_state_without_a_trust_registry() {
    let dir = common::tempdir();
    let root = dir.path().canonicalize().unwrap();
    let project = root.join("project");
    std::fs::create_dir(&project).unwrap();
    common::initialize_git_project(&project);
    let codex = fake_codex(&root);
    let agy = fake_agy(&root);
    let config = write_config(&root, &codex, &agy);
    std::fs::copy(&config, project.join("antislop.toml")).unwrap();
    let global = root.join("runtime");
    // A new project's state carries the project's name.
    let state = global.join("projects/project");
    let output = std::process::Command::new(env!("CARGO_BIN_EXE_antislop"))
        .current_dir(&project)
        .env("ANTISLOP_STATE_ROOT", &global)
        .env("ANTISLOP_CONFIG_DIR", root.join("config"))
        .args(["chat", "--new"])
        .stdin(std::process::Stdio::null())
        .output()
        .unwrap();
    let client = Client::at(&state);
    let identity = client.call(&Request::Control(
        antislop::lean::daemon::ControlRequest::Identity,
    ));
    let stopped = Client::stop(&state, true);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(stopped.unwrap());
    assert_eq!(
        identity.unwrap()["config"],
        project.join("antislop.toml").to_string_lossy().as_ref()
    );
    assert!(state.join("core.db").exists());
    assert!(!project.join(".antislop").exists());
    assert!(!root.join("config/trusted.json").exists());
    assert!(!String::from_utf8_lossy(&output.stderr).contains("Trust this directory"));
}

/// The reply budget counts payload bytes, but the first event of a page
/// is always taken whole: one oversized historical event must advance the
/// cursor, never stall a follower. A reply therefore has no strict size
/// ceiling deducible from the budget alone — the cursor, not the size,
/// bounds it — and events over the budget wait for the next poll.
#[test]
fn an_oversized_first_event_still_advances_the_cursor() {
    use antislop::lean::daemon::reply_event_count;
    use antislop::lean::store::Event;
    let event = |seq: u64, size: usize| Event {
        seq,
        turn_id: None,
        plan_id: None,
        kind: "notice".into(),
        payload: json!({"text": "x".repeat(size)}),
        created_ms: 0,
    };
    let budget = 1024 * 1024;
    // Alone over the budget: still taken, so `next_after` moves past it.
    let page = [event(9, 2 * budget)];
    assert_eq!(reply_event_count(&page, budget), 1);
    // Whole events only: the page stops at the first crossing and the
    // rest is left for the next poll, which the advanced cursor opens.
    let page = [event(10, 400_000), event(11, 400_000), event(12, 400_000)];
    let taken = reply_event_count(&page, budget);
    assert_eq!(taken, 2, "the third would cross the budget");
    let next_after = page[taken - 1].seq;
    assert_eq!(next_after, 11);
    assert_eq!(reply_event_count(&page[taken..], budget), 1);
    // Nothing to send is nothing to take.
    assert_eq!(reply_event_count(&[], budget), 0);
}

#[test]
fn live_config_updates_are_validated_and_preserve_daemon_identity() {
    let temp = common::tempdir();
    let canonical = temp.path().canonicalize().unwrap();
    let project = canonical.as_path();
    common::initialize_git_project(project);
    let codex = fake_codex(project);
    let agy = fake_agy(project);
    let config = write_config(project, &codex, &agy);
    let state = project.join(".antislop");
    let daemon = DaemonGuard::start(project, &config, &state);
    let before = daemon.call_raw(&json!({"op": "get_config"})).unwrap();
    assert_eq!(
        before["revision"],
        antislop::hash(before["toml"].as_str().unwrap())
    );
    let identity = daemon.call_raw(&json!({"op": "identity"})).unwrap();
    assert!(
        daemon
            .call_raw(&json!({"op": "set_config", "toml": "invalid = ["}))
            .is_err()
    );
    assert_eq!(
        daemon.call_raw(&json!({"op": "get_config"})).unwrap(),
        before
    );
    let text = before["toml"]
        .as_str()
        .unwrap()
        .replace("local_commits = true", "local_commits = false")
        .replace("effort = \"high\"", "effort = \"low\"");
    assert_ne!(text, before["toml"].as_str().unwrap());
    assert!(text.contains("local_commits = false"));
    assert!(text.contains("effort = \"low\""));
    let missing_revision = daemon
        .call_raw(&json!({"op": "set_config", "toml": text}))
        .unwrap_err();
    assert!(
        missing_revision.contains("expected_revision"),
        "{missing_revision}"
    );
    daemon
        .call_raw(
            &json!({"op": "set_config", "toml": text, "expected_revision": before["revision"]}),
        )
        .unwrap();
    assert_eq!(std::fs::read_to_string(&config).unwrap(), text);
    let stale = daemon.call_raw(&json!({"op": "set_config", "toml": before["toml"], "expected_revision": before["revision"]})).unwrap_err();
    assert!(stale.contains("configuration changed"), "{stale}");
    assert_eq!(std::fs::read_to_string(&config).unwrap(), text);
    assert_eq!(
        daemon.call_raw(&json!({"op": "get_config"})).unwrap()["toml"],
        text
    );
    assert_eq!(
        daemon.call_raw(&json!({"op": "identity"})).unwrap()["pid"],
        identity["pid"]
    );
    let output = std::process::Command::new(env!("CARGO_BIN_EXE_antislop"))
        .current_dir(project)
        .arg("chat")
        .arg("--config")
        .arg(&config)
        .arg("--state")
        .arg(&state)
        .arg("--new")
        .stdin(std::process::Stdio::null())
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:?}");
    assert_eq!(
        daemon.call_raw(&json!({"op": "identity"})).unwrap()["pid"],
        identity["pid"]
    );
}

#[test]
fn old_daemon_errors_are_reported_without_a_protocol_fallback() {
    let dir = common::tempdir();
    let listener =
        std::os::unix::net::UnixListener::bind(antislop::lean::daemon::socket(dir.path())).unwrap();
    let server = std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        let mut line = String::new();
        BufReader::new(&stream).read_line(&mut line).unwrap();
        let request: Value = serde_json::from_str(&line).unwrap();
        assert_eq!(request["protocol"], 6);
        assert_eq!(request["request"]["op"], "task_checks");
        writeln!(stream, "{}", json!({"error":"incompatible protocol"})).unwrap();
    });
    let error = Client::at(dir.path())
        .call(&Request::Conversation(
            antislop::lean::daemon::ConversationRequest::TaskChecks {
                conversation: Some("c".into()),
                plan: "p".into(),
                id: "t".into(),
            },
        ))
        .unwrap_err();
    assert!(error.to_string().contains("incompatible protocol"));
    server.join().unwrap();
}

#[test]
fn chunked_transport_round_trips_sources_larger_than_four_megabytes() {
    let dir = common::tempdir();
    let project = dir.path().join("project");
    std::fs::create_dir(&project).unwrap();
    common::initialize_git_project(&project);
    let config = write_config(dir.path(), &fake_codex(dir.path()), &fake_agy(dir.path()));
    let daemon = DaemonGuard::start(&project, &config, &dir.path().join("state"));
    let conversation = daemon
        .client
        .call(&Request::Control(
            antislop::lean::daemon::ControlRequest::Start,
        ))
        .unwrap()["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let text = "👩‍💻e\u{301}\n\"\\".repeat(400_000);
    assert!(text.len() > antislop::transport::MAX_FRAME);
    let source = daemon
        .client
        .call(&Request::Conversation(
            antislop::lean::daemon::ConversationRequest::AddSource {
                conversation: conversation.clone(),
                text: text.clone(),
            },
        ))
        .unwrap();
    let restored = daemon
        .client
        .call(&Request::Conversation(
            antislop::lean::daemon::ConversationRequest::GetSource {
                conversation,
                source_id: source["id"].as_str().unwrap().into(),
            },
        ))
        .unwrap();
    assert_eq!(restored["text"], text);
}

#[test]
fn history_reference_pages_stream_large_rounds_and_mail_without_hydrating_them() {
    use antislop::lean::store::{ContentOwner, HistoryScope, Mail, Store, TurnStatus};
    let dir = common::tempdir();
    let project = dir.path().join("project");
    let state = dir.path().join("state");
    std::fs::create_dir(&project).unwrap();
    common::initialize_git_project(&project);
    std::fs::create_dir(&state).unwrap();
    let project = project.canonicalize().unwrap();
    let store = Store::open(&state.join("core.db")).unwrap();
    let conversation = store
        .create_conversation(&project.to_string_lossy())
        .unwrap()
        .id;
    let foreign = store
        .create_conversation(&project.to_string_lossy())
        .unwrap()
        .id;
    let text = "👩‍💻e\u{301}\n\"\\".repeat(300_000);
    assert!(text.len() > antislop::transport::MAX_FRAME);
    let mut task = store
        .add_plan(
            &conversation,
            &[json!({"id":"t1","title":"Historical result","kind":"analysis","change_kind":"none"})],
        )
        .unwrap()
        .remove(0);
    task.round = 1;
    task.status = "approved".into();
    task.report = Some(text.clone());
    task.verdict = Some(json!({"approved":true}));
    store.update_task(&task).unwrap();
    let role = format!("worker:{}", task.id);
    let turn = store
        .start_turn(&conversation, &role, "codex", 0, Some(&task.plan_id))
        .unwrap();
    let event = store
        .append_event(
            &conversation,
            Some(&turn.id),
            Some(&task.plan_id),
            "agent",
            &json!({"type":"prompt","text":text}),
        )
        .unwrap();
    let mail = store
        .add_mail(
            &conversation,
            &role,
            &Mail {
                id: 0,
                sender: "user".into(),
                recipient: role.clone(),
                kind: "copy".into(),
                text: text.clone(),
                created_ms: 0,
                delivered_turn: None,
                delivered_ms: None,
                state: "queued".into(),
            },
        )
        .unwrap();
    store
        .mark_delivered(&conversation, &[mail.id], &turn.id)
        .unwrap();
    store.finish_turn(&turn.id, TurnStatus::Done, None).unwrap();
    drop(store);
    let config = write_config(dir.path(), &fake_codex(dir.path()), &fake_agy(dir.path()));
    let daemon = DaemonGuard::start(&project, &config, &state);
    let snapshot = daemon
        .client
        .call(&Request::History(
            antislop::lean::daemon::HistoryRequest::TaskRound {
                conversation: conversation.clone(),
                plan: task.plan_id.clone(),
                id: task.id.clone(),
                round: 1,
                references: Some(true),
            },
        ))
        .unwrap();
    assert!(snapshot.to_string().len() < 4096);
    assert!(snapshot["report"]["session_content"].is_object());
    let events = daemon
        .client
        .call(&Request::Session(
            antislop::lean::daemon::SessionRequest::SessionEvents {
                conversation: conversation.clone(),
                turn: turn.id.clone(),
                after: 0,
                limit: Some(100),
                include_messages: Some(false),
            },
        ))
        .unwrap();
    assert!(events.to_string().len() < 4096);
    assert!(events["messages"].as_array().unwrap().is_empty());
    assert_eq!(events["events"][0]["seq"], event);
    let page = daemon
        .client
        .call(&Request::History(
            antislop::lean::daemon::HistoryRequest::HistoryMessages {
                conversation: conversation.clone(),
                scope: HistoryScope::Round {
                    task: task.id.clone(),
                    round: 1,
                },
                after: 0,
                limit: Some(1),
            },
        ))
        .unwrap();
    assert!(page.to_string().len() < 1024);
    assert_eq!(page["messages"][0]["id"], mail.id);
    for owner in [
        ContentOwner::Round {
            task: task.id.clone(),
            round: 1,
            field: "report".into(),
        },
        ContentOwner::Mail { id: mail.id },
    ] {
        assert!(
            daemon
                .client
                .call(&Request::History(
                    antislop::lean::daemon::HistoryRequest::HistoryContent {
                        conversation: foreign.clone(),
                        owner: owner.clone(),
                        offset: 0
                    }
                ))
                .is_err()
        );
        let mut offset = 0;
        let mut restored = String::new();
        loop {
            let chunk = daemon
                .client
                .call(&Request::History(
                    antislop::lean::daemon::HistoryRequest::HistoryContent {
                        conversation: conversation.clone(),
                        owner: owner.clone(),
                        offset,
                    },
                ))
                .unwrap();
            let part = chunk["text"].as_str().unwrap();
            assert!(part.len() <= 64 * 1024);
            restored.push_str(part);
            if chunk["done"] == true {
                break;
            }
            let next = chunk["next_offset"].as_u64().unwrap();
            assert!(next > offset);
            offset = next;
        }
        assert_eq!(restored, text);
    }
}

#[test]
fn removed_fixture_endpoint_is_rejected() {
    assert!(
        serde_json::from_value::<Request>(
            json!({"op":"list_plan_items","query":{"conversation":"c","run_id":"r"}})
        )
        .is_err()
    );
    assert!(serde_json::from_value::<Request>(json!({"op":"list_requirements","query":{"conversation":"c","run_id":"r","kind":"requirement"}})).is_err());
}

#[test]
fn retried_operations_act_once_and_return_their_first_result() {
    let dir = common::tempdir();
    let dir_path = dir.path().canonicalize().unwrap();
    let project = dir_path.join("project");
    std::fs::create_dir(&project).unwrap();
    common::initialize_git_project(&project);
    let codex = fake_codex(&dir_path);
    let agy = fake_agy(&dir_path);
    let config = write_config(&dir_path, &codex, &agy);
    let daemon = DaemonGuard::start(&project, &config, &dir_path.join("state"));
    let started = daemon.call_raw(&json!({"op": "start"})).unwrap();
    let conv = started["id"].as_str().unwrap();
    let operation = "6f1d7c1e-3c55-4c1a-9a43-0d1f0b6f7a10";
    let send =
        json!({"op":"send","conversation":conv,"text":"say this once","operation_id":operation});
    let first = daemon.call_raw(&send).unwrap();
    let retry = daemon.call_raw(&send).unwrap();
    assert_eq!(first, retry);
    let events = daemon
        .call_raw(&json!({"op":"events","conversation":conv,"after":0,"wait_ms":0}))
        .unwrap();
    let sent = events["events"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|event| event["kind"] == "message" && event["payload"]["text"] == "say this once")
        .count();
    assert_eq!(sent, 1, "{events}");
    let reused = daemon
        .call_raw(&json!({"op":"cancel","conversation":conv,"operation_id":operation}))
        .unwrap_err();
    assert!(reused.contains("already used for send"), "{reused}");
    let invalid = daemon
        .call_raw(&json!({"op":"send","conversation":conv,"text":"x","operation_id":"not-a-uuid"}))
        .unwrap_err();
    assert!(invalid.contains("UUID"), "{invalid}");
    daemon
        .call_raw(&json!({"op":"cancel","conversation":conv}))
        .unwrap();
}

#[test]
fn one_named_frontend_steers_a_conversation_and_the_others_watch_until_they_take_control() {
    let dir = common::tempdir();
    let dir_path = dir.path().canonicalize().unwrap();
    let project = dir_path.join("project");
    std::fs::create_dir(&project).unwrap();
    common::initialize_git_project(&project);
    let codex = fake_codex(&dir_path);
    let agy = fake_agy(&dir_path);
    let config = write_config(&dir_path, &codex, &agy);
    let daemon = DaemonGuard::start(&project, &config, &dir_path.join("state"));
    let started = daemon.call_raw(&json!({"op": "start"})).unwrap();
    let conv = started["id"].as_str().unwrap();
    let pause = |paused: bool| json!({"op":"pause","conversation":conv,"paused":paused});
    let events = json!({"op":"events","conversation":conv,"after":0,"wait_ms":0});
    let observer =
        |client: &str| daemon.call_as(Some(client), &events).unwrap()["observer"].clone();

    assert_eq!(observer("first"), false);
    daemon.call_as(Some("first"), &pause(true)).unwrap();
    assert_eq!(observer("first"), false);
    assert_eq!(observer("second"), true);
    let refused = daemon.call_as(Some("second"), &pause(false)).unwrap_err();
    assert!(refused.starts_with("observer:"), "{refused}");
    // Scripts that do not name themselves are never leased.
    daemon.call_raw(&pause(true)).unwrap();

    daemon
        .call_as(
            Some("second"),
            &json!({"op":"take_control","conversation":conv}),
        )
        .unwrap();
    assert_eq!(observer("second"), false);
    assert_eq!(observer("first"), true);
    daemon.call_as(Some("first"), &pause(false)).unwrap_err();
    daemon.call_as(Some("second"), &pause(false)).unwrap();
}
