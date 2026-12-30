use super::super::handle;
use super::*;
use crate::config::Config;
use crate::lean::PlanProposal;
use crate::lean::daemon::ControlRequest;
use crate::lean::native::fixture::interactive;
use crate::lean::tasks::{AgentSet, OptionalAgent, TaskContract};
use std::os::unix::fs::PermissionsExt;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::JoinHandle;
use tempfile::TempDir;

mod planning_stop;
mod recovery_gaps;
mod review_resume;
mod stop_errors;

#[derive(Clone, Copy, PartialEq)]
enum Ending {
    ForceStop,
    Cancel,
    CommitThenStop,
}

#[derive(Clone, Copy, PartialEq)]
enum Workflow {
    Proposal,
    Revision,
    Audit,
}

struct Fixture {
    directory: TempDir,
    core: Arc<Core>,
    conversation: String,
}

fn fixture(agents: AgentSet) -> Fixture {
    let directory = tempfile::tempdir().unwrap();
    let root = directory.path().canonicalize().unwrap();
    let script = root.join("fake-codex");
    std::fs::write(
        &script,
        format!(
            r#"#!/bin/sh
if [ "$2" = resume ]; then echo resumed; else echo fresh; fi >> '{root}/launches'
touch '{root}/entered'
while [ ! -f '{root}/release' ]; do sleep 0.01; done
echo '{{"type":"thread.started","thread_id":"review"}}'
printf '%s\n' '{{"type":"item.completed","item":{{"type":"agent_message","text":"```verdict\n{{\"approved\":true,\"findings\":[]}}\n```"}}}}'
echo '{{"type":"turn.completed"}}'
"#,
            root = root.display()
        ),
    )
    .unwrap();
    std::fs::set_permissions(&script, PermissionsExt::from_mode(0o755)).unwrap();
    interactive(&script);
    let project = root.join("project");
    std::fs::create_dir(&project).unwrap();
    let core = Core::open(&root.join("state"), config(&root)).unwrap();
    let conversation = core
        .store
        .create_conversation(project.to_str().unwrap())
        .unwrap()
        .id;
    core.store.choose_agents(&conversation, agents).unwrap();
    Fixture {
        directory,
        core,
        conversation,
    }
}

/// Nobody but the final auditor looks at the finished work.
fn audited() -> AgentSet {
    AgentSet::NONE.with(OptionalAgent::FinalAudit)
}

fn config(root: &Path) -> Config {
    Config::from_toml(
        &crate::config::EXAMPLE_TOML
            .replace(
                "binary = \"codex\"",
                &format!("binary = {:?}", root.join("fake-codex").to_str().unwrap()),
            )
            .replace("provider = \"agy\"", "provider = \"codex\""),
    )
    .unwrap()
}

fn contract(goal: &str) -> Value {
    json!({"id":"t1","title":"T","goal":goal,"kind":"analysis","change_kind":"none",
        "acceptance_criteria":[{"id":"C1","text":"ok"}],"reviewer":{"summary":"check"}})
}

struct Run {
    plan: String,
    revision: Option<String>,
    worker: Option<JoinHandle<()>>,
}

fn start(fixture: &Fixture, workflow: Workflow, cancel: &Arc<AtomicBool>) -> Run {
    let core = fixture.core.clone();
    let conversation = fixture.conversation.clone();
    let project = fixture.directory.path().join("project");
    let cancel = cancel.clone();
    if workflow == Workflow::Proposal {
        let specs: Vec<TaskContract> = vec![serde_json::from_value(contract("Inspect")).unwrap()];
        let worker = std::thread::spawn(move || {
            let config = core.config_snapshot();
            let proposal = PlanProposal {
                keep: &[],
                scope: Some("Inspect the project"),
                config: &config,
                specs: &specs,
            };
            let _ = core.propose(&conversation, &project, "# Plan", proposal, None, &cancel);
        });
        return Run {
            plan: String::new(),
            revision: None,
            worker: Some(worker),
        };
    }
    let plan = core
        .store
        .add_plan(&conversation, &[contract("Inspect")])
        .unwrap()[0]
        .plan_id
        .clone();
    let scope = core
        .store
        .create_scope(&conversation, "Inspect the project")
        .unwrap();
    core.store
        .bind_plan_scope(&conversation, &plan, &scope.id)
        .unwrap();
    if workflow == Workflow::Audit {
        core.store
            .set_plan_status(&plan, "proposed", "approved")
            .unwrap();
        let audited = plan.clone();
        let worker = std::thread::spawn(move || {
            if let Err(error) = core.finished_plan_report(&conversation, &audited, &cancel) {
                eprintln!("audit: {error}");
            }
        });
        return Run {
            plan,
            revision: None,
            worker: Some(worker),
        };
    }
    core.store.queue_plan(&conversation, &plan).unwrap();
    let revision = serde_json::from_value(json!({
        "plan": plan, "base_revision": 0, "reason": "narrow the goal",
        "tasks": [contract("Inspect only storage")], "retire": [], "replacements": {}, "redo": [],
    }))
    .unwrap();
    let receipt = core
        .submit_revision(&conversation, "key", revision, &[], false)
        .unwrap();
    Run {
        plan,
        revision: Some(receipt["request"].as_str().unwrap().into()),
        worker: None,
    }
}

fn wait_for(what: &str, ready: impl Fn() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(60);
    while !ready() {
        assert!(Instant::now() < deadline, "{what}");
        std::thread::sleep(Duration::from_millis(10));
    }
}

fn force_stop(fixture: &Fixture) {
    let project = fixture.directory.path().join("project");
    handle(
        &fixture.core,
        &project,
        &fixture.directory.path().join("antislop.toml"),
        Request::Control(ControlRequest::ForceShutdown),
        None,
    )
    .unwrap();
}

fn settle(workflow: Workflow, ending: Ending) {
    let fixture = fixture(if workflow == Workflow::Audit {
        audited()
    } else {
        AgentSet::NONE
    });
    let core = &fixture.core;
    let conversation = &fixture.conversation;
    let root = fixture.directory.path().canonicalize().unwrap();
    let cancel = Arc::new(AtomicBool::new(false));
    if ending == Ending::CommitThenStop {
        std::fs::write(root.join("release"), "").unwrap();
    }
    let mut run = start(&fixture, workflow, &cancel);
    let started = Instant::now();
    if ending != Ending::CommitThenStop {
        wait_for("review did not start", || {
            if run.worker.as_ref().is_some_and(|w| w.is_finished())
                || started.elapsed().as_secs() > 30
            {
                eprintln!(
                    "{:?}",
                    core.store.events_since(conversation, 0, 100).unwrap()
                );
                eprintln!("{:?}", core.store.messages_after(conversation, 0).unwrap());
                panic!("review did not start");
            }
            root.join("entered").exists()
        });
    }
    match ending {
        Ending::CommitThenStop => {}
        Ending::ForceStop => force_stop(&fixture),
        Ending::Cancel => {
            cancel.store(true, Ordering::SeqCst);
            core.cancel(conversation);
        }
    }
    if let Some(worker) = run.worker.take() {
        worker.join().unwrap();
    }
    let outcome = match (workflow, ending) {
        (Workflow::Revision, Ending::Cancel) => Some("rejected"),
        (Workflow::Revision, Ending::CommitThenStop) => Some("applied"),
        _ => None,
    };
    if let Some(outcome) = outcome {
        wait_for("revision was not reported", || {
            let messages = core.store.messages_after(conversation, 0).unwrap();
            messages.iter().any(|m| m.text.contains(outcome))
        });
    }
    if ending == Ending::Cancel {
        std::fs::write(root.join("release"), "").unwrap();
    }
    wait_for("work did not settle", || !core.busy());
    if ending == Ending::CommitThenStop {
        force_stop(&fixture);
    }
    if workflow == Workflow::Proposal {
        run.plan = core.store.latest_plan(conversation).unwrap()[0]
            .plan_id
            .clone();
    }

    let events = core.store.events_since(conversation, 0, 10_000).unwrap();
    let kinds: Vec<_> = events.iter().map(|event| event.kind.as_str()).collect();
    let messages = core.store.messages_after(conversation, 0).unwrap();
    let tasks = core.store.plan(&run.plan).unwrap();
    let (kind, owner) = match workflow {
        Workflow::Proposal => ("proposal", run.plan.clone()),
        Workflow::Revision => ("revision_job", run.revision.clone().unwrap()),
        Workflow::Audit => ("audit", run.plan.clone()),
    };
    let claim = core
        .store
        .pending_workflow_interruption(kind, &owner)
        .unwrap();
    assert_eq!(claim.is_some(), ending == Ending::ForceStop, "{kinds:?}");
    if let Some(claim) = &claim {
        assert_eq!(claim.payload.is_some(), workflow != Workflow::Audit);
        assert!(claim.origin_turn_id.is_some());
    }

    match (workflow, ending) {
        (Workflow::Proposal, Ending::ForceStop) => {
            assert!(tasks.iter().all(|task| task.status == "proposed"));
            assert!(!kinds.contains(&"plan_proposed") && !kinds.contains(&"plan_rejected"));
        }
        (Workflow::Proposal, Ending::Cancel) => {
            assert!(
                tasks.iter().all(|task| task.status == "cancelled"),
                "{tasks:?}"
            );
        }
        (Workflow::Proposal, Ending::CommitThenStop) => {
            assert_eq!(
                kinds
                    .iter()
                    .filter(|kind| **kind == "plan_proposed")
                    .count(),
                1
            );
        }
        (Workflow::Revision, _) => {
            let receipt = core.store.revision_job(&owner).unwrap();
            let state = match ending {
                Ending::ForceStop => "interrupted",
                Ending::Cancel => "rejected",
                Ending::CommitThenStop => "applied",
            };
            assert_eq!(receipt["state"], state, "{receipt}");
            let (request_key, revision) = core.store.retained_revision(&owner).unwrap();
            assert_eq!(request_key, "key");
            assert_eq!(revision.reason, "narrow the goal");
            if let Some(claim) = &claim {
                assert_eq!(claim.request_key.as_deref(), Some("key"));
            }
            let told = |text: &str| messages.iter().any(|m| m.text.contains(text));
            assert_eq!(told("rejected"), ending == Ending::Cancel, "{messages:?}");
            assert_eq!(
                told("applied"),
                ending == Ending::CommitThenStop,
                "{messages:?}"
            );
        }
        (Workflow::Audit, Ending::ForceStop) => {
            assert!(claim.unwrap().binding.is_some());
            assert!(!kinds.contains(&"audit"), "{kinds:?}");
        }
        (Workflow::Audit, _) => {
            let audit = events.iter().find(|event| event.kind == "audit").unwrap();
            assert_eq!(
                audit.payload["approved"] == true,
                ending == Ending::CommitThenStop,
                "{}",
                audit.payload
            );
        }
    }
}

#[test]
fn force_stop_fences_review_workflow_settlement() {
    for workflow in [Workflow::Proposal, Workflow::Revision, Workflow::Audit] {
        for ending in [Ending::ForceStop, Ending::Cancel, Ending::CommitThenStop] {
            eprintln!("scenario {} {}", workflow as u8, ending as u8);
            settle(workflow, ending);
        }
    }
}
