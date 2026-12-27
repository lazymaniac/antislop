#[path = "lean_workflow/code_review.rs"]
mod code_review;
mod common;
mod support;

use antislop::{config::Config, lean::Core};
use std::time::{Duration, Instant};

fn idle(core: &Core, conversation: &str) {
    let deadline = Instant::now() + Duration::from_secs(120);
    while !core.is_idle(conversation) {
        assert!(Instant::now() < deadline, "session did not become idle");
        std::thread::sleep(Duration::from_millis(10));
    }
}

fn plan_proposed(core: &Core, conversation: &str) -> serde_json::Value {
    let deadline = Instant::now() + Duration::from_secs(120);
    loop {
        if let Some(event) = core
            .store
            .events_since(conversation, 0, 1000)
            .unwrap()
            .into_iter()
            .find(|event| event.kind == "plan_proposed")
        {
            return event.payload;
        }
        if core.is_idle(conversation)
            && let Some(turn) = core
                .store
                .last_turn(conversation, antislop::lean::PLANNER)
                .unwrap()
            && turn.status == antislop::lean::store::TurnStatus::Failed
        {
            panic!("planner failed before proposing a plan: {:?}", turn.error);
        }
        assert!(
            Instant::now() < deadline,
            "planner did not propose a plan after scope confirmation"
        );
        std::thread::sleep(Duration::from_millis(10));
    }
}

/// Fake agents for the scope interview and planning workflow.
fn guided_session_source(dir: &std::path::Path) -> String {
    let git_init = std::process::Command::new("git")
        .args(["init", "-q"])
        .current_dir(dir)
        .status()
        .unwrap();
    assert!(
        git_init.success(),
        "could not initialize workflow fixture repository"
    );
    let initial_commit = std::process::Command::new("git")
        .args([
            "-c",
            "user.name=antislop",
            "-c",
            "user.email=antislop@localhost",
            "commit",
            "--allow-empty",
            "-qm",
            "Initial fixture",
        ])
        .current_dir(dir)
        .status()
        .unwrap();
    assert!(
        initial_commit.success(),
        "could not commit workflow fixture"
    );

    for name in ["codex", "agy"] {
        let script = dir.join(name);
        std::fs::write(&script, r#"#!/usr/bin/env python3
import json, sys, os, re
prompt = sys.argv[-1]
plan = '```plan\n' + json.dumps({'tasks':[{'id':'t1','title':'Inspect','goal':'Inspect the project','kind':'analysis','change_kind':'none','reviewer':{'summary':'Check the observations'}}]}) + '\n```'
if 'Then call submit_reframing' in prompt:
    open(os.path.abspath(sys.argv[0]) + '.reframed', 'a').close()
    if 'information only' in prompt:
        answer = 'It is a fixture project.'
    else:
        answer = '```reframing\n' + json.dumps({'expert_contrast':'An expert would measure first','rawest_material':'Inspected: the repository; no logs','methods_and_tools':'Read the sources with rg','independent_evidence':'No independent evidence is available','reframed_request':'REWRITTEN: inspect the project and report verifiable observations'}) + '\n```'
elif 'SESSION PHASE: INTERVIEW.' in prompt:
    # A premature plan from an agent must never bypass the interview gate.
    users = re.findall(r'\[user\]\n([^\n]+)', prompt)
    if 'Answer: Confirm scope' in prompt:
        answer = 'The scope is confirmed; planning may begin.'
    elif 'no open decisions' in prompt:
        assert 'Reframed request (authoritative)' in prompt
        answer = '```requirements\nGoal: inspect the project.\nAcceptance: report observations.\n```\n' + plan
    elif users and users[-1].startswith('Interview answer ('):
        answer = '```requirements\nGoal: inspect the project.\nScope: read only.\nAcceptance: report observations.\n```\n' + plan
    else:
        answer = '```question\n' + json.dumps({'id':'scope','context':'The scope determines what we inspect.','question':'What should we inspect?','options':[{'label':'Source code','description':'Inspect code quality first'},{'label':'Documentation','description':'Inspect documentation first'}]}) + '\n```\n' + plan
elif any(marker in prompt for marker in ['independent plan reviewer', 'Updated plan:', 'Updated candidate revision:', 'independent Task Reviewer', 'independent delivery auditor', 'Your reviewer found']):
    ids = re.findall(r'^- ([A-Za-z0-9_.-]+): ', prompt, re.M)
    answer = '```verdict\n' + json.dumps({'approved':True,'findings':[], 'coverage':{i:{'status':'ok','note':'checked'} for i in ids}}) + '\n```'
elif 'Task: ' in prompt:
    answer = 'Project inspected.'
elif 'The plan finished. Results of each task follow.' in prompt and 'SESSION PHASE: planning' not in prompt:
    answer = 'Implementation results received.'
else:
    assert 'Planning findings consumed before drafting:' in prompt
    reports = json.loads(prompt.split('Planning findings consumed before drafting:\n', 1)[1])
    assert [report['kind'] for report in reports] == ['analysis', 'architecture']
    for report in reports:
        assert report['report'].startswith('Fixture preparation (' + report['kind'] + '):')
    references = [report['reference'] for report in reports]
    assert len(set(references)) == 2
    answer = '## Inspection\nUse established findings: ' + ', '.join(dict.fromkeys(references)) + '\nVerify the inspection task against observable findings.\n' + plan
if 'Address the comments supplied for this turn' in prompt:
    ids = sorted(set(int(i) for i in re.findall(r'\[user comment #(\d+)', prompt)))
    answer += '\n```comments\n' + json.dumps({'addressed':[{'id':i,'how':'Clarified inspection scope'} for i in ids]}) + '\n```'
if os.path.basename(sys.argv[0]) == 'codex':
    # Every new CLI process has its own thread, as the real one does.
    thread = sys.argv[-2] if 'resume' in sys.argv else 'workflow-%d' % os.getppid()
    print(json.dumps({'type':'thread.started','thread_id':thread}))
    print(json.dumps({'type':'item.completed','item':{'type':'agent_message','text':answer}}))
    print(json.dumps({'type':'turn.completed'}))
else:
    print(json.dumps({'event':'init','conversation_id':'workflow-review'}))
    print(json.dumps({'event':'result','result':{'conversation_id':'workflow-review','status':'SUCCESS','response':answer,'usage':{}}}))
"#).unwrap();
        support::install_task_protocol(&script);
        std::fs::set_permissions(&script, std::os::unix::fs::PermissionsExt::from_mode(0o755))
            .unwrap();
        common::interactive(&script);
    }
    common::fixture_config_toml(&dir.join("codex"), Some(&dir.join("agy")))
}

#[test]
fn restart_resumes_scope_interview_and_starts_planning_after_confirmation() {
    let dir = tempfile::tempdir().unwrap();
    let source = guided_session_source(dir.path());
    let core = Core::open(
        &dir.path().join("state"),
        Config::from_toml(&source).unwrap(),
    )
    .unwrap();
    let waiting = core.start(dir.path()).unwrap();
    let message = core
        .store
        .add_message(
            &waiting.id,
            "user",
            "Inspect the project; no open decisions",
        )
        .unwrap();
    let origin = core
        .store
        .start_turn(&waiting.id, "orchestrator", "codex", message.seq, None)
        .unwrap();
    record_reframing(&core, &waiting.id, &origin.id);
    drop(core);
    let core = guided(dir.path(), &source);
    idle(&core, &waiting.id);
    assert_fresh_handoff(dir.path());
    assert!(
        core.store
            .pending_interview_reframings(&waiting.id)
            .unwrap()
            .is_empty()
    );
    assert!(events_of(&core, &waiting.id, "interview_question").is_empty());
    assert_eq!(core.store.workflow(&waiting.id).unwrap().phase, "interview");
    assert!(core.store.latest_plan(&waiting.id).unwrap().is_empty());
    drop(core);
    let core = Core::open(
        &dir.path().join("state"),
        Config::from_toml(&source).unwrap(),
    )
    .unwrap();
    idle(&core, &waiting.id);
    let confirmation = core
        .store
        .events_since(&waiting.id, 0, 100)
        .unwrap()
        .into_iter()
        .rev()
        .find(|event| event.kind == "scope_confirmation_requested")
        .unwrap();
    let question_id = confirmation.payload["question"]["id"].as_str().unwrap();
    core.send(
        &waiting.id,
        &format!("Interview answer ({question_id})\nAnswer: Confirm scope"),
    )
    .unwrap();
    let proposed = plan_proposed(&core, &waiting.id);
    core.cancel(&waiting.id);
    idle(&core, &waiting.id);
    let workflow = core.store.workflow(&waiting.id).unwrap();
    assert_ne!(
        workflow.phase,
        "interview",
        "workflow={workflow:?}, scope events={:?}, users={:?}",
        core.store
            .events_since(&waiting.id, 0, 100)
            .unwrap()
            .into_iter()
            .filter(|event| matches!(
                event.kind.as_str(),
                "scope_confirmation_requested" | "scope_confirmed"
            ))
            .map(|event| (event.kind, event.payload))
            .collect::<Vec<_>>(),
        core.store.messages_by(&waiting.id, "user", 0).unwrap()
    );
    assert_eq!(proposed["automatic"], false);
    assert_eq!(
        core.store
            .messages_by(&waiting.id, "user", 0)
            .unwrap()
            .len(),
        2
    );
    assert_eq!(
        events_of(&core, &waiting.id, "interview_reframing").len(),
        1
    );
}

#[test]
fn checked_plan_starts_only_after_the_user_accepts_the_reviewed_plan() {
    check_plan_acceptance(false);
}

#[test]
fn serial_planning_reads_indexed_specialist_reports_before_drafting() {
    check_plan_acceptance(true);
}

fn check_plan_acceptance(single_agent: bool) {
    let dir = tempfile::tempdir().unwrap();
    let source = guided_session_source(dir.path());
    let mut config = Config::from_toml(&source).unwrap();
    config.policy.single_agent = single_agent;
    let core = Core::open(&dir.path().join("state"), config).unwrap();
    let conversation = core.start(dir.path()).unwrap();
    core.send(&conversation.id, "Inspect the project").unwrap();
    idle(&core, &conversation.id);
    let event = core
        .store
        .events_since(&conversation.id, 0, 100)
        .unwrap()
        .into_iter()
        .find(|e| e.kind == "interview_question")
        .unwrap();
    let answer = format!(
        "Interview answer ({})\nAnswer: Source code",
        event.payload["id"].as_str().unwrap()
    );
    core.send(&conversation.id, &answer).unwrap();
    idle(&core, &conversation.id);
    assert_eq!(
        core.store.workflow(&conversation.id).unwrap().phase,
        "interview"
    );
    assert!(core.store.latest_plan(&conversation.id).unwrap().is_empty());
    let events = core.store.events_since(&conversation.id, 0, 1000).unwrap();
    assert!(
        !events.iter().any(|event| {
            event.kind == "turn_started" && event.payload["role"] == antislop::lean::PLANNER
        }),
        "the planner must not appear in the graph before scope confirmation"
    );
    assert!(
        core.store
            .last_turn(&conversation.id, antislop::lean::PLANNER)
            .unwrap()
            .is_none()
    );

    let confirmation = core
        .store
        .events_since(&conversation.id, 0, 1000)
        .unwrap()
        .into_iter()
        .find(|event| event.kind == "scope_confirmation_requested")
        .expect("the user must be asked to confirm the collected scope");
    assert_eq!(
        confirmation.payload["summary"],
        core.store.workflow(&conversation.id).unwrap().summary
    );
    assert!(
        confirmation.payload["summary"]
            .as_str()
            .unwrap()
            .contains("Acceptance:")
    );
    let question_id = confirmation.payload["question"]["id"].as_str().unwrap();
    let question = confirmation.payload["question"]["question"]
        .as_str()
        .unwrap();
    core.send(
        &conversation.id,
        &format!("Interview answer ({question_id})\nQuestion: {question}\nAnswer: Confirm scope"),
    )
    .unwrap();
    assert!(
        core.store
            .events_since(&conversation.id, 0, 1000)
            .unwrap()
            .iter()
            .any(|event| { event.kind == "scope_confirmed" }),
        "scope confirmation was not recorded: {:?}",
        core.store.events_since(&conversation.id, 0, 1000).unwrap()
    );
    let proposed = plan_proposed(&core, &conversation.id);
    assert_eq!(proposed["automatic"], false);
    let plan = proposed["plan"].as_str().unwrap();
    assert_eq!(core.store.accepted_plan(&conversation.id).unwrap(), None);
    assert!(
        core.store
            .latest_plan(&conversation.id)
            .unwrap()
            .iter()
            .all(|task| task.status == "proposed")
    );
    assert!(
        core.store
            .last_turn(&conversation.id, "worker:t1")
            .unwrap()
            .is_none()
    );
    core.resume_plan(&conversation.id, plan).unwrap();
    idle(&core, &conversation.id);
    assert_ne!(
        core.store.workflow(&conversation.id).unwrap().phase,
        "interview"
    );
    // Planning starts after scope confirmation, but execution waits for a separate plan acceptance.
    let planner = core
        .store
        .last_turn(&conversation.id, antislop::lean::PLANNER)
        .unwrap()
        .expect("the planner drafted the plan");
    assert!(
        core.store
            .events_since(&conversation.id, 0, 1000)
            .unwrap()
            .iter()
            .any(|event| event.kind == "turn_started"
                && event.payload["role"] == antislop::lean::PLANNER)
    );
    assert_eq!(planner.status, antislop::lean::store::TurnStatus::Done);
    let events = core
        .store
        .events_since(&conversation.id, 0, 10_000)
        .unwrap();
    let preparation: Vec<_> = events
        .iter()
        .filter(|e| e.kind == "planning_consultation")
        .collect();
    assert_eq!(
        preparation.len(),
        2,
        "preparation must run once per specialist"
    );
    for request in preparation {
        let role = request.payload["role"].as_str().unwrap();
        let specialist = core
            .store
            .last_turn(&conversation.id, role)
            .unwrap()
            .unwrap();
        assert_eq!(specialist.status, antislop::lean::store::TurnStatus::Done);
        assert!(
            proposed["document"]
                .as_str()
                .unwrap()
                .contains(request.payload["reference"].as_str().unwrap())
        );
        let finished = events
            .iter()
            .find(|e| e.kind == "turn_finished" && e.turn_id.as_deref() == Some(&specialist.id))
            .unwrap();
        let proposed_event = events.iter().find(|e| e.kind == "plan_proposed").unwrap();
        assert!(finished.seq < proposed_event.seq);
    }

    assert_eq!(
        core.store
            .accepted_plan(&conversation.id)
            .unwrap()
            .as_deref(),
        Some(plan)
    );

    let events = core
        .store
        .events_since(&conversation.id, 0, 10_000)
        .unwrap();
    assert!(!events.iter().any(|event| {
        event.kind.starts_with("ledger_")
            || event.payload["role"]
                .as_str()
                .is_some_and(|role| role.starts_with("requirements-"))
    }));
    assert_eq!(
        events
            .iter()
            .filter(|event| event.kind == "turn_started" && event.payload["role"] == "auditor")
            .count(),
        1
    );
    assert!(
        proposed["document"]
            .as_str()
            .unwrap()
            .contains("Acceptance criteria for")
    );
    assert_eq!(
        proposed["scope"]["summary"],
        core.store.workflow(&conversation.id).unwrap().summary
    );
    if !single_agent {
        check_later_entry_reframes_once(dir.path(), &core, &conversation.id);
    }
}

/// New work after a completed goal reframes again: the live session that
/// cannot reframe is relaunched with the tool, then replaced by a fresh one.
fn check_later_entry_reframes_once(dir: &std::path::Path, core: &std::sync::Arc<Core>, id: &str) {
    assert_eq!(events_of(core, id, "interview_reframing").len(), 1);
    let before = shim_records(dir, ".launches").len();
    let previous = orchestrator_turn(core, id).session_id.unwrap();
    core.send(id, "Now inspect the documentation").unwrap();
    idle(core, id);
    assert_eq!(events_of(core, id, "interview_reframing").len(), 2);
    let launches = shim_records(dir, ".launches");
    let added = &launches[before..];
    assert_eq!(added.len(), 2, "{launches:?}");
    assert_eq!(added[0]["resume"], previous.as_str(), "{launches:?}");
    assert!(added[0]["tools"].to_string().contains("submit_reframing"));
    assert_fresh_handoff(dir);
    assert!(
        core.store
            .pending_interview_reframings(id)
            .unwrap()
            .is_empty()
    );
}

#[test]
fn orchestrator_requests_a_user_decision_during_execution_without_reopening_worker_questions() {
    let dir = tempfile::tempdir().unwrap();
    let script = dir.path().join("codex");
    std::fs::write(&script, r#"#!/usr/bin/env python3
import json, sys
prompt = sys.argv[-1]
if 'Answer: Reject' in prompt:
    answer = 'Decision received; existing gates remain unchanged.'
else:
    answer = '```question\n' + json.dumps({'id':'metadata-scope','context':'Allow read-only access to the current project worktree metadata. No writes or historical evidence reconstruction.','question':'Approve this metadata scope?','options':[{'label':'Approve'},{'label':'Reject'}]}) + '\n```'
print(json.dumps({'type':'thread.started','thread_id':'execution-decision'}))
print(json.dumps({'type':'item.completed','item':{'type':'agent_message','text':answer}}))
print(json.dumps({'type':'turn.completed'}))
"#).unwrap();
    common::interactive(&script);
    let source = common::fixture_config_toml(&script, None);
    let core = Core::open(
        &dir.path().join("state"),
        Config::from_toml(&source).unwrap(),
    )
    .unwrap();
    let conversation = support::fixture_conversation(&core, dir.path()).unwrap();
    let mut task = core.store.add_plan(&conversation.id, &[serde_json::json!({"id":"context","title":"Context","acceptance_criteria":[{"id":"C1","text":"The task goal is verified"}],"goal":"Inspect source","change_kind": "none", "kind":"analysis","reviewer":{"summary": "Inspect evidence"}})]).unwrap().remove(0);
    core.store
        .queue_plan(&conversation.id, &task.plan_id)
        .unwrap();
    task.status = "coordinating".into();
    core.store.update_task(&task).unwrap();
    core.send(&conversation.id, "Present the scope decision")
        .unwrap();
    idle(&core, &conversation.id);
    let events = core.store.events_since(&conversation.id, 0, 1000).unwrap();
    let question = events
        .iter()
        .rev()
        .find(|event| event.kind == "user_decision_requested")
        .expect("execution question is delivered");
    // The runtime names the question; the agent gives only its content.
    assert_eq!(question.payload["question"], "Approve this metadata scope?");
    let id = question.payload["id"].as_str().unwrap().to_owned();
    assert!(!id.is_empty());
    assert!(!events.iter().any(|event| event.kind == "planning_progress"
        && event.payload["text"] == "Plan draft requires correction"));
    assert_eq!(
        core.store.workflow(&conversation.id).unwrap().phase,
        "implementation"
    );
    assert_eq!(
        core.store.task_by_id(&task.id).unwrap().unwrap().status,
        "coordinating"
    );
    core.send(
        &conversation.id,
        &format!("Interview answer ({id})\nQuestion: Approve this metadata scope?\nAnswer: Reject"),
    )
    .unwrap();
    idle(&core, &conversation.id);
    assert_eq!(
        core.store.task_by_id(&task.id).unwrap().unwrap().status,
        "coordinating"
    );
    assert!(
        !core
            .store
            .events_since(&conversation.id, 0, 1000)
            .unwrap()
            .iter()
            .any(|event| event.kind == "agent_tool_rejected")
    );
    assert!(
        core.store
            .messages_by(&conversation.id, "orchestrator", 0)
            .unwrap()
            .iter()
            .any(|message| message.text == "Decision received; existing gates remain unchanged.")
    );
}

fn guided(dir: &std::path::Path, source: &str) -> std::sync::Arc<Core> {
    let deadline = Instant::now() + Duration::from_secs(120);
    loop {
        match Core::open(&dir.join("state"), Config::from_toml(source).unwrap()) {
            // A worker of the previous core can still hold its state lock.
            Err(error) if error.to_string().contains("another antislop process") => {
                assert!(Instant::now() < deadline, "{error}");
                std::thread::sleep(Duration::from_millis(50));
            }
            opened => return opened.unwrap(),
        }
    }
}

/// JSON lines the CLI shim left next to the orchestrator fixture.
fn shim_records(dir: &std::path::Path, suffix: &str) -> Vec<serde_json::Value> {
    std::fs::read_to_string(dir.join(format!("codex{suffix}")))
        .unwrap_or_default()
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect()
}

fn events_of(core: &Core, conversation: &str, kind: &str) -> Vec<serde_json::Value> {
    core.store
        .events_since(conversation, 0, 10_000)
        .unwrap()
        .into_iter()
        .filter(|event| event.kind == kind)
        .map(|event| event.payload)
        .collect()
}

fn orchestrator_turn(core: &Core, conversation: &str) -> antislop::lean::store::Turn {
    core.store
        .last_turn(conversation, "orchestrator")
        .unwrap()
        .unwrap()
}

/// The fresh CLI took the stored rewrite and resumed nothing.
fn assert_fresh_handoff(dir: &std::path::Path) {
    let launches = shim_records(dir, ".launches");
    let fresh = launches.last().unwrap();
    assert_eq!(fresh["resume"], serde_json::Value::Null, "{launches:?}");
    assert!(!fresh["tools"].to_string().contains("submit_reframing"));
    let prompts = shim_records(dir, ".prompts");
    let prompt = prompts.last().unwrap()["prompt"].as_str().unwrap();
    assert!(
        prompt.contains("Reframed request (authoritative)"),
        "{prompt}"
    );
    assert!(
        prompt.contains("REWRITTEN: inspect the project"),
        "{prompt}"
    );
}

#[test]
fn a_recorded_reframing_continues_in_a_fresh_session_and_reframes_once() {
    let dir = tempfile::tempdir().unwrap();
    let source = guided_session_source(dir.path());
    let core = guided(dir.path(), &source);
    let conversation = core.start(dir.path()).unwrap();
    let id = &conversation.id;

    core.send(id, "information only: what is this project?")
        .unwrap();
    idle(&core, id);
    assert!(events_of(&core, id, "interview_reframing").is_empty());
    assert_eq!(shim_records(dir.path(), ".launches").len(), 1);

    let request = format!(
        "Inspect the project. {} END-OF-REQUEST",
        "detail ".repeat(3000)
    );
    core.send(id, &request).unwrap();
    idle(&core, id);
    let events = events_of(&core, id, "interview_reframing");
    assert_eq!(events.len(), 1);
    assert!(
        events[0]["source_messages"]
            .to_string()
            .contains("END-OF-REQUEST")
    );
    let launches = shim_records(dir.path(), ".launches");
    assert_eq!(launches.len(), 2, "{launches:?}");
    let first = launches[0]["tools"].to_string();
    assert!(first.contains("submit_reframing"), "{first}");
    assert!(!first.contains("ask_user") && !first.contains("submit_requirements"));
    assert_ne!(launches[0]["pid"], launches[1]["pid"]);
    assert_fresh_handoff(dir.path());
    let inputs = std::fs::read_to_string(dir.path().join("codex.inputs")).unwrap();
    assert!(
        inputs.contains("END-OF-REQUEST"),
        "original input was not served"
    );
    let fresh = orchestrator_turn(&core, id);
    assert!(events_of(&core, id, "interview_question").len() == 1);
    assert!(events_of(&core, id, "scope_confirmation_requested").is_empty());
    assert!(
        core.store
            .pending_interview_reframings(id)
            .unwrap()
            .is_empty()
    );
    assert_eq!(core.store.conversations().unwrap().len(), 1);
    assert!(
        core.store
            .last_turn(id, antislop::lean::PLANNER)
            .unwrap()
            .is_none()
    );

    let question = events_of(&core, id, "interview_question")[0]["id"]
        .as_str()
        .unwrap()
        .to_owned();
    core.send(
        id,
        &format!("Interview answer ({question})\nAnswer: Source code"),
    )
    .unwrap();
    idle(&core, id);
    assert_eq!(shim_records(dir.path(), ".launches").len(), 2);
    assert_eq!(orchestrator_turn(&core, id).session_id, fresh.session_id);
    assert_eq!(events_of(&core, id, "interview_reframing").len(), 1);
    assert_eq!(
        events_of(&core, id, "scope_confirmation_requested").len(),
        1
    );
    assert!(core.store.latest_plan(id).unwrap().is_empty());
}

#[test]
fn a_failed_fresh_launch_keeps_the_handoff_for_an_explicit_retry() {
    let dir = tempfile::tempdir().unwrap();
    let source = guided_session_source(dir.path());
    let failure = dir.path().join("codex.fail_fresh");
    std::fs::write(&failure, "boom-launch-failure\n").unwrap();
    let core = guided(dir.path(), &source);
    let conversation = core.start(dir.path()).unwrap();
    let id = &conversation.id;
    core.send(id, "Inspect the project").unwrap();
    idle(&core, id);
    std::thread::sleep(Duration::from_millis(500));
    idle(&core, id);

    let failed = orchestrator_turn(&core, id);
    let error = failed.error.unwrap_or_default();
    assert!(error.contains("boom-launch-failure"), "{error}");
    assert_eq!(events_of(&core, id, "interview_reframing").len(), 1);
    assert_eq!(
        core.store.pending_interview_reframings(id).unwrap().len(),
        1
    );
    assert!(events_of(&core, id, "interview_question").is_empty());
    assert!(events_of(&core, id, "scope_confirmation_requested").is_empty());
    let turns = events_of(&core, id, "turn_started").len();
    assert_eq!(turns, 2, "the failed handoff must not spin");

    std::fs::remove_file(&failure).unwrap();
    core.send(id, "please retry").unwrap();
    idle(&core, id);
    assert_fresh_handoff(dir.path());
    let prompts = shim_records(dir.path(), ".prompts");
    assert!(prompts.last().unwrap().to_string().contains("please retry"));
    assert_eq!(events_of(&core, id, "interview_reframing").len(), 1);
    assert_eq!(events_of(&core, id, "interview_question").len(), 1);
    assert!(
        core.store
            .pending_interview_reframings(id)
            .unwrap()
            .is_empty()
    );
}

/// Leaves the store as a reframing turn that ended normally does.
fn record_reframing(core: &Core, conversation: &str, turn: &str) {
    core.store.set_session(turn, "reframing-session").unwrap();
    let result = antislop::lean::turn_result::tool_result(
        "submit_reframing",
        &serde_json::json!({"expert_contrast":"e","rawest_material":"r","methods_and_tools":"m",
            "independent_evidence":"i","reframed_request":"REWRITTEN: inspect the project"}),
    )
    .unwrap();
    core.store
        .record_interview_reframing(conversation, turn, &result)
        .unwrap();
    core.store
        .finish_turn(turn, antislop::lean::store::TurnStatus::Done, None)
        .unwrap();
}

/// Where the daemon stopped: each case leaves the store as that moment would.
#[derive(Debug, PartialEq)]
enum Stopped {
    BeforeRecording,
    BeforeHandoffTurn,
    DuringHandoffStart,
}

#[test]
fn restart_reframes_only_unrecorded_work_and_resumes_no_old_session() {
    for stopped in [
        Stopped::BeforeRecording,
        Stopped::BeforeHandoffTurn,
        Stopped::DuringHandoffStart,
    ] {
        let dir = tempfile::tempdir().unwrap();
        let source = guided_session_source(dir.path());
        let core = guided(dir.path(), &source);
        let conversation = core.start(dir.path()).unwrap();
        let id = conversation.id.clone();
        let message = core
            .store
            .add_message(&id, "user", "Inspect the project")
            .unwrap();
        let origin = core
            .store
            .start_turn(&id, "orchestrator", "codex", message.seq, None)
            .unwrap();
        // Cut off before recording, the CLI had not reported its session yet.
        if stopped != Stopped::BeforeRecording {
            record_reframing(&core, &id, &origin.id);
        }
        if stopped == Stopped::DuringHandoffStart {
            core.store
                .start_turn(&id, "orchestrator", "codex", message.seq, None)
                .unwrap();
        }
        drop(core);

        let core = guided(dir.path(), &source);
        idle(&core, &id);
        assert_eq!(
            events_of(&core, &id, "interview_reframing").len(),
            1,
            "{stopped:?}"
        );
        assert_eq!(
            events_of(&core, &id, "interview_question").len(),
            1,
            "{stopped:?}"
        );
        let launches = shim_records(dir.path(), ".launches");
        assert!(
            launches
                .iter()
                .all(|launch| launch["resume"] != "reframing-session"),
            "{stopped:?}: {launches:?}"
        );
        assert_fresh_handoff(dir.path());
        assert!(
            core.store
                .pending_interview_reframings(&id)
                .unwrap()
                .is_empty()
        );
    }
}
