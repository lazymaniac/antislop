use super::*;
use crate::config::ProviderKind;
use crate::invalid;
use crate::lean::native::blocks::{BlockCause, ProviderBlock};
use crate::lean::store::provider_blocks::{Learned, SwitchOutcome, SwitchRequest};
use crate::lean::store::runtime_moves::rewrite_stored_paths;
use std::sync::atomic::{AtomicUsize, Ordering::SeqCst};

#[path = "tests/session_loss.rs"]
mod session_loss;

fn fixture() -> (tempfile::TempDir, Arc<Core>, String, Task) {
    let dir = tempfile::tempdir().unwrap();
    let config = Config::from_toml(include_str!("../../../examples/antislop.toml")).unwrap();
    let core = Core::open(&dir.path().join(".antislop"), config).unwrap();
    let conversation = core
        .store
        .create_conversation(dir.path().to_str().unwrap())
        .unwrap();
    let _message = core
        .store
        .add_message(&conversation.id, "user", "Keep all context")
        .unwrap();
    let run = core
        .store
        .create_scope(&conversation.id, "Keep all context")
        .unwrap();
    let task = core
        .store
        .add_plan(
            &conversation.id,
            &[json!({

            "id":"task", "title":"Round task", "acceptance_criteria":[{"id":"C1","text":"The task goal is verified"}],"goal":"Keep all context",
                "change_kind": "none", "kind":"implementation", "reviewer":{"summary": "Check everything"}})],
        )
        .unwrap()
        .remove(0);
    core.store
        .bind_plan_scope(&conversation.id, &task.plan_id, &run.id)
        .unwrap();
    (dir, core, conversation.id, task)
}

#[test]
fn sessions_follow_persisted_round_and_compatible_execution_context() {
    let (_dir, core, conversation, mut task) = fixture();
    let profile = core
        .config_snapshot()
        .resolve(WorkKind::Implementation, RoleKind::Executor)
        .unwrap();
    let cwd = PathBuf::from(core.store.conversation(&conversation).unwrap().project);
    for role in [
        format!("worker:{}", task.id),
        format!("reviewer:{}", task.id),
    ] {
        task.round = 1;
        core.store.update_task(&task).unwrap();
        let turn = core
            .store
            .start_turn(
                &conversation,
                &role,
                agent::name(profile.provider),
                0,
                Some(&task.plan_id),
            )
            .unwrap();
        core.store
            .record_run_context(&store::RunContext {
                turn_id: turn.id.clone(),
                conversation: conversation.clone(),
                role: role.clone(),
                provider: agent::name(profile.provider).into(),
                profile: profile.profile.clone(),
                cwd: cwd.clone(),
                add_dirs: vec![],

                provider_thread_id: None,
                provider_session_id: None,
            })
            .unwrap();
        core.store
            .append_event(
                &conversation,
                Some(&turn.id),
                Some(&task.plan_id),
                "turn_started",
                &json!({"execution_signature":execution_signature(&profile).unwrap()}),
            )
            .unwrap();
        core.store
            .set_session(&turn.id, "round-one-session")
            .unwrap();
        let lookup = |round, cwd: &Path| {
            core.session_for_turn(&SessionQuery {
                conversation: &conversation,
                role: &role,
                provider: agent::name(profile.provider),
                policy: &SessionPolicy::TaskRound {
                    task: task.id.clone(),
                    round,
                },
                chain: Some(&ProfileChain::from(profile.clone())),
                cwd,
                add_dirs: &[],
            })
            .unwrap()
        };
        assert_eq!(lookup(1, &cwd).as_deref(), Some("round-one-session"));
        assert_eq!(lookup(2, &cwd), None);
        assert_eq!(lookup(1, &cwd.join("other")), None);
        let mut changed_profile = profile.clone();
        changed_profile.profile.push_str("-changed");
        assert!(
            core.session_for_turn(&SessionQuery {
                conversation: &conversation,
                role: &role,
                provider: agent::name(profile.provider),
                policy: &SessionPolicy::TaskRound {
                    task: task.id.clone(),
                    round: 1
                },
                chain: Some(&ProfileChain::from(changed_profile.clone())),
                cwd: &cwd,
                add_dirs: &[]
            })
            .unwrap()
            .is_none()
        );
        for field in ["model", "effort", "configured_effort", "binary", "args"] {
            let mut changed = profile.clone();
            match field {
                "model" => changed.model = Some("another-model".into()),
                "effort" => changed.native_effort = Some("another-effort".into()),
                "configured_effort" => {
                    changed.effort = if profile.effort == crate::config::Effort::Low {
                        crate::config::Effort::High
                    } else {
                        crate::config::Effort::Low
                    }
                }
                "binary" => changed.binary = cwd.join("different-cli"),
                "args" => changed.args.push("--different".into()),
                _ => unreachable!(),
            }
            assert!(
                core.session_for_turn(&SessionQuery {
                    conversation: &conversation,
                    role: &role,
                    provider: agent::name(profile.provider),
                    policy: &SessionPolicy::TaskRound {
                        task: task.id.clone(),
                        round: 1
                    },
                    chain: Some(&ProfileChain::from(changed.clone())),
                    cwd: &cwd,
                    add_dirs: &[]
                })
                .unwrap()
                .is_none(),
                "{field}"
            );
        }
        let other = core
            .store
            .start_turn(
                &conversation,
                &role,
                "other-provider",
                0,
                Some(&task.plan_id),
            )
            .unwrap();
        let mut context = core
            .store
            .run_context(&conversation, &turn.id)
            .unwrap()
            .unwrap();
        context.turn_id = other.id.clone();
        context.provider = "other-provider".into();
        context.provider_thread_id = None;
        context.provider_session_id = None;
        core.store.record_run_context(&context).unwrap();
        core.store.set_session(&other.id, "other-session").unwrap();
        assert_eq!(lookup(1, &cwd), None);
    }
}

#[test]
fn handoff_recovers_latest_report_after_interruption_without_older_reports() {
    let (_dir, core, conversation, mut task) = fixture();
    // This also exercises a read-only task outside Git.
    let cwd = core.state.parent().unwrap();
    task.round = 1;
    task.report = Some("OLD REPORT MUST NOT APPEAR".into());
    core.store.update_task(&task).unwrap();
    let historical = core
        .store
        .start_turn(
            &conversation,
            &format!("worker:{}", task.id),
            "codex",
            0,
            Some(&task.plan_id),
        )
        .unwrap();
    core.store
        .append_event(
            &conversation,
            Some(&historical.id),
            Some(&task.plan_id),
            "agent",
            &json!({"type":"tool","name":"shell","detail":"HISTORICAL TOOL NEVER IN HANDOFF"}),
        )
        .unwrap();
    core.store
        .finish_turn(&historical.id, TurnStatus::Done, None)
        .unwrap();
    task.round = 2;
    task.report = Some("Latest complete report\n".repeat(2000));
    task.verdict = Some(json!({"findings":[{"message":"Fix this", "evidence":"file:12"}]}));
    core.store.update_task(&task).unwrap();
    task.round = 3;
    task.report = Some("[failed] CLI failure before producing a report".into());
    task.verdict = None;
    core.store.update_task(&task).unwrap();
    let turn = core
        .store
        .start_turn(
            &conversation,
            &format!("worker:{}", task.id),
            "codex",
            0,
            Some(&task.plan_id),
        )
        .unwrap();
    core.store
        .finish_turn(&turn.id, TurnStatus::Interrupted, Some("CLI failure"))
        .unwrap();
    let handoff = core.round_handoff(&task.id, 4, cwd).unwrap();
    assert!(handoff.interrupted);
    assert_eq!(handoff.report.as_ref().unwrap().0, 2);
    let prompt = tasks::round_handoff_prompt(&handoff, false, &mut Default::default());
    assert!(!prompt.contains("Latest complete report\n"));
    assert!(prompt.contains("read_dependency_result"));
    assert_eq!(
        core.store.task_round(&task.id, 2).unwrap()["report"],
        "Latest complete report\n".repeat(2000)
    );
    assert!(!prompt.contains("view=review"));
    assert!(
        tasks::round_handoff_prompt(&handoff, true, &mut Default::default())
            .contains("view=review")
    );
    assert!(!prompt.contains("OLD REPORT MUST NOT APPEAR"));
    assert!(!prompt.contains("HISTORICAL TOOL NEVER IN HANDOFF"));
    assert!(handoff.files.is_empty());
}
#[test]
fn the_next_round_and_same_round_followups_resume_the_roles_session() {
    let (dir, core, conversation, mut task) = fixture();
    let script = dir.path().join("fake-codex");
    std::fs::write(
        &script,
        r#"#!/bin/sh
session="session-$$"
for arg; do
  case "$arg" in session-*) session="$arg" ;; esac
done
printf '{"type":"thread.started","thread_id":"%s"}\n' "$session"
echo '{"type":"item.completed","item":{"type":"agent_message","text":"complete report"}}'
echo '{"type":"turn.completed"}'
"#,
    )
    .unwrap();
    std::fs::set_permissions(&script, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
    super::super::native::fixture::interactive(&script);
    let mut previous = HashMap::new();
    for round in 1..=2 {
        task.round = round;
        task.report = Some(format!("report for round {round}"));
        core.store.update_task(&task).unwrap();
        for role in [
            format!("worker:{}", task.id),
            format!("reviewer:{}", task.id),
        ] {
            for _ in 0..2 {
                let mut profile = core
                    .config_snapshot()
                    .resolve(WorkKind::Orchestration, RoleKind::Orchestrator)
                    .unwrap();
                profile.provider = ProviderKind::Codex;
                profile.binary = script.clone();
                profile.args = vec!["--fake-cli".into()];
                let setup = TurnSetup {
                    session_policy: SessionPolicy::TaskRound {
                        task: task.id.clone(),
                        round,
                    },
                    conversation: &conversation,
                    plan_id: Some(task.plan_id.clone()),
                    role: role.clone(),
                    profile: Ok(profile.into()),
                    cwd: dir.path().into(),
                    add_dirs: vec![],

                    upto_message: 0,
                    recovery_origin: None,
                    assignment: None,
                    review_generation: None,
                };
                assert_eq!(
                    core.turn(setup, &AtomicBool::new(false), |_, _| Ok(
                        "Do the task".into()
                    ))
                    .unwrap()
                    .map(|s| serde_json::from_str::<turn_result::TurnResult>(&s)
                        .unwrap()
                        .text()
                        .to_owned())
                    .as_deref(),
                    Some("complete report")
                );
            }
            set_reviews_approved(&core, false);
            let sessions = core.store.sessions(&conversation).unwrap();
            let turns: Vec<_> = sessions.iter().filter(|s| s.role == role).collect();
            assert_eq!(
                turns[turns.len() - 1].session_id,
                turns[turns.len() - 2].session_id
            );
            let session = turns.last().unwrap().session_id.clone();
            if let Some(old) = previous.insert(role, session.clone()) {
                assert_eq!(old, session, "a normal next round keeps its session");
            }
        }
    }
    let state = core.state.clone();
    let config = (*core.config_snapshot()).clone();
    drop(core);
    let core = Core::open(&state, config).unwrap();
    let handoff = core.round_handoff(&task.id, 3, dir.path()).unwrap();
    assert_eq!(handoff.report.unwrap(), (2, "complete report".into()));
    let role = format!("worker:{}", task.id);
    let mut profile = core
        .config_snapshot()
        .resolve(WorkKind::Orchestration, RoleKind::Orchestrator)
        .unwrap();
    profile.provider = ProviderKind::Codex;
    profile.binary = script;
    profile.args = vec!["--fake-cli".into()];
    let resumed = |round, cwd: &Path| {
        core.session_for_turn(&SessionQuery {
            conversation: &conversation,
            role: &role,
            provider: "codex",
            policy: &SessionPolicy::TaskRound {
                task: task.id.clone(),
                round,
            },
            chain: Some(&ProfileChain::from(profile.clone())),
            cwd,
            add_dirs: &[],
        })
        .unwrap()
    };
    assert!(resumed(2, dir.path()).is_some());
    assert!(resumed(3, dir.path()).is_some());
    let moved = dir.path().join("moved");
    {
        let mut db = core.store.db();
        let tx = db.transaction().unwrap();
        rewrite_stored_paths(&tx, dir.path(), &moved).unwrap();
        tx.commit().unwrap();
    }
    assert!(resumed(2, &moved).is_none());
}

#[test]
fn file_history_includes_deletions_renames_and_restored_paths() {
    let (dir, core, _conversation, mut task) = fixture();
    let git = |args: &[&str]| {
        let output = std::process::Command::new("git")
            .args(args)
            .current_dir(dir.path())
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8(output.stdout).unwrap().trim().to_owned()
    };
    git(&["init"]);
    git(&["config", "user.name", "Test"]);
    git(&["config", "user.email", "test@example.com"]);
    std::fs::write(dir.path().join("deleted"), "delete").unwrap();
    std::fs::write(dir.path().join("old-name"), "rename").unwrap();
    std::fs::write(dir.path().join("restored"), "original").unwrap();
    git(&["add", "deleted", "old-name", "restored"]);
    git(&["commit", "-m", "base"]);
    let base = git(&["rev-parse", "HEAD"]);
    std::fs::remove_file(dir.path().join("deleted")).unwrap();
    std::fs::rename(dir.path().join("old-name"), dir.path().join("new-name")).unwrap();
    std::fs::write(dir.path().join("restored"), "temporary").unwrap();
    std::fs::write(dir.path().join("added"), "added").unwrap();
    git(&[
        "add", "deleted", "old-name", "new-name", "restored", "added",
    ]);
    git(&["commit", "-m", "round one"]);
    task.round = 1;
    task.base = Some(base.clone());
    task.result = Some(git(&["rev-parse", "HEAD"]));
    core.store.update_task(&task).unwrap();
    std::fs::write(dir.path().join("restored"), "original").unwrap();
    git(&["add", "restored"]);
    git(&["commit", "-m", "restore"]);
    task.round = 2;
    task.result = Some(git(&["rev-parse", "HEAD"]));
    core.store.update_task(&task).unwrap();
    task.status = "approved".into();
    core.store.update_task(&task).unwrap();
    core.store
        .enqueue_agent_message(&store::AgentMessage {
            conversation: core.store.plan_conversation(&task.plan_id).unwrap(),
            plan: Some(task.plan_id.clone()),
            recipient: format!("worker:{}", task.id),
            operation_id: crate::id(),
            expected_round: Some(2),
            expected_run: None,
            delivery: Default::default(),
            text: "Review this result again".into(),
        })
        .unwrap();
    let queued = core.store.task_by_id(&task.id).unwrap().unwrap();
    assert!(queued.result.is_none());
    core.store.update_task(&queued).unwrap();
    let handoff = core.round_handoff(&task.id, 3, dir.path()).unwrap();
    assert_eq!(handoff.result, task.result);
    assert_eq!(
        handoff.files,
        ["added", "deleted", "new-name", "old-name", "restored"]
    );
    assert!(
        !git::changed_files(dir.path(), &base, task.result.as_deref().unwrap())
            .unwrap()
            .contains(&"restored".into())
    );
}
#[test]
fn missing_report_content_and_git_objects_surface_the_original_failure() {
    let (dir, core, _conversation, mut task) = fixture();
    task.round = 1;
    task.report = Some("complete report".into());
    core.store.update_task(&task).unwrap();
    let records = core.store.handoff_rounds(&task.id, 1).unwrap();
    let reference = records[0].1["report"]["session_content"]["id"]
        .as_str()
        .unwrap();
    std::fs::remove_file(core.state.join("session-content").join(reference)).unwrap();
    task.round = 2;
    task.report = None;
    core.store.update_task(&task).unwrap();
    let error = core
        .round_handoff(&task.id, 2, dir.path())
        .unwrap_err()
        .to_string();
    assert!(error.contains("No such file"), "{error}");
    task.round = 1;
    task.report = Some("restored report".into());
    task.base = Some("missing-base".into());
    task.result = Some("missing-result".into());
    core.store.update_task(&task).unwrap();
    let error = core
        .round_handoff(&task.id, 2, dir.path())
        .unwrap_err()
        .to_string();
    assert!(error.contains("git diff:"), "{error}");
}
#[test]
fn final_answer_survives_restart_before_round_snapshot_is_updated() {
    let (_dir, core, conversation, mut task) = fixture();
    task.round = 1;
    task.report = None;
    core.store.update_task(&task).unwrap();
    let turn = core
        .store
        .start_turn(
            &conversation,
            &format!("worker:{}", task.id),
            "codex",
            0,
            Some(&task.plan_id),
        )
        .unwrap();
    core.store
        .save_turn_result(
            &turn.id,
            &turn_result::TurnResult::Completed {
                summary: "Complete report".into(),
                report: "Complete report before scheduler crash".into(),
                commit_message: String::new(),
                selection: None,
            },
        )
        .unwrap();
    core.store
        .append_event(
            &conversation,
            Some(&turn.id),
            Some(&task.plan_id),
            "agent_final",
            &json!({"text":"Complete report before scheduler crash"}),
        )
        .unwrap();
    let state = core.state.clone();
    let cwd = state.parent().unwrap().to_path_buf();
    let config = (*core.config_snapshot()).clone();
    drop(core);
    let core = Core::open(&state, config).unwrap();
    let receipt = core
        .store
        .start_turn(
            &conversation,
            &format!("worker:{}", task.id),
            "codex",
            0,
            Some(&task.plan_id),
        )
        .unwrap();
    core.store
        .append_event(
            &conversation,
            Some(&receipt.id),
            Some(&task.plan_id),
            "turn_started",
            &json!({"mail_only":true}),
        )
        .unwrap();
    core.store
        .append_event(
            &conversation,
            Some(&receipt.id),
            Some(&task.plan_id),
            "agent_final",
            &json!({"text":"Mail receipt must not replace the report"}),
        )
        .unwrap();
    let handoff = core.round_handoff(&task.id, 2, &cwd).unwrap();
    assert_eq!(
        handoff.report,
        Some((1, "Complete report before scheduler crash".into()))
    );
}
fn fake_cli(dir: &Path) -> PathBuf {
    let binary = dir.join("offline-codex");
    std::fs::write(
        &binary,
        r#"#!/bin/sh
session="session-$$"
reject=false
resumed=false
omit_session=false
unnamed=false
for arg; do
  case "$arg" in session-*) session="$arg"; resumed=true ;; --reject-context) reject=true ;; --omit-resumed-session-id) omit_session=true ;; --no-session) unnamed=true ;; esac
done
if [ "$unnamed" != true ] && { [ "$resumed" != true ] || [ "$omit_session" != true ]; }; then
  printf '{"type":"thread.started","thread_id":"%s"}\n' "$session"
fi
if [ "$reject" = true ]; then
  echo 'context_length_exceeded: full handoff rejected by offline provider' >&2
  exit 1
fi
echo '{"type":"item.completed","item":{"type":"agent_message","text":"complete report"}}'
echo '{"type":"turn.completed"}'
"#,
    )
    .unwrap();
    std::fs::set_permissions(&binary, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
    super::super::native::fixture::interactive(&binary);
    binary
}

fn fake_profile(core: &Core, binary: &Path) -> ResolvedProfile {
    let mut profile = core
        .config_snapshot()
        .resolve(WorkKind::Orchestration, RoleKind::Orchestrator)
        .unwrap();
    profile.provider = ProviderKind::Codex;
    profile.binary = binary.into();
    profile.args = vec!["--offline-cli".into()];
    profile
}

fn execute(
    core: &Arc<Core>,
    conversation: &str,
    task: &Task,
    profile: ResolvedProfile,
    reviewer: bool,
) -> Option<String> {
    run_turn(core, conversation, task, profile, reviewer)
        .unwrap()
        .map(|s| {
            serde_json::from_str::<turn_result::TurnResult>(&s)
                .unwrap()
                .text()
                .to_owned()
        })
}

fn run_turn(
    core: &Arc<Core>,
    conversation: &str,
    task: &Task,
    profile: ResolvedProfile,
    reviewer: bool,
) -> Result<Option<String>> {
    core.turn(
        TurnSetup {
            session_policy: SessionPolicy::TaskRound {
                task: task.id.clone(),
                round: task.round,
            },
            conversation,
            plan_id: Some(task.plan_id.clone()),
            role: format!(
                "{}:{}",
                if reviewer { "reviewer" } else { "worker" },
                task.id
            ),
            cwd: PathBuf::from(core.store.conversation(conversation).unwrap().project),
            add_dirs: vec![],

            profile: Ok(profile.into()),
            upto_message: 0,
            recovery_origin: None,
            assignment: None,
            review_generation: None,
        },
        &AtomicBool::new(false),
        // Production identity markers live in the Assignment opening; the
        // fixture prompt must carry them too now that prompts name no role.
        |_, _| {
            Ok(if reviewer {
                "You review the result in the project. Submit review."
            } else {
                "You are a worker on a team."
            }
            .into())
        },
    )
}

/// The prompt typed into the fixture CLI for `turn` (the fixture records what
/// it is given; the runtime keeps no copy).
fn turn_prompt(dir: &Path, turn: &str) -> String {
    std::fs::read_to_string(dir.join("offline-codex.prompts"))
        .unwrap()
        .lines()
        .filter_map(|line| serde_json::from_str::<serde_json::Value>(line).ok())
        .find(|record| record["turn"] == turn)
        .unwrap()["prompt"]
        .as_str()
        .unwrap()
        .to_owned()
}

/// A turn of `role` as `profile` queues it, before any CLI.
fn queued_turn(core: &Core, task: &Task, role: &str, profile: &ResolvedProfile) -> store::Turn {
    let conversation = core.store.plan_conversation(&task.plan_id).unwrap();
    let turn = core
        .store
        .start_turn(
            &conversation,
            role,
            agent::name(profile.provider),
            0,
            Some(&task.plan_id),
        )
        .unwrap();
    queued_as(core, &conversation, &turn, profile);
    turn
}

fn queued_as(core: &Core, conversation: &str, turn: &store::Turn, profile: &ResolvedProfile) {
    let payload = json!({"profile":profile.profile});
    core.store
        .append_event(conversation, Some(&turn.id), None, "turn_queued", &payload)
        .unwrap();
}

/// What a started CLI of `profile` leaves behind for `turn`.
fn started(core: &Core, turn: &store::Turn, profile: &ResolvedProfile, session: &str) {
    let conversation = core.store.conversations().unwrap().remove(0).id;
    core.store
        .record_run_context(&store::RunContext {
            turn_id: turn.id.clone(),
            conversation: conversation.clone(),
            role: turn.role.clone(),
            provider: agent::name(profile.provider).into(),
            profile: profile.profile.clone(),
            cwd: PathBuf::from(core.store.conversation(&conversation).unwrap().project),
            add_dirs: vec![],
            provider_thread_id: None,
            provider_session_id: None,
        })
        .unwrap();
    let signature = execution_signature(profile).unwrap();
    let payload = json!({"execution_signature":signature});
    core.store
        .append_event(
            &conversation,
            Some(&turn.id),
            None,
            "turn_started",
            &payload,
        )
        .unwrap();
    core.store.set_session(&turn.id, session).unwrap();
}

/// Moves `turn` to `to`, and returns the successor, which has not started.
fn taken_over(
    core: &Core,
    turn: &store::Turn,
    to: &ResolvedProfile,
    launched: bool,
) -> store::Turn {
    let block = ProviderBlock {
        cause: BlockCause::Quota,
        reason: "out of quota".into(),
        resets_at_ms: None,
    };
    let request = SwitchRequest {
        blocked_turn: &turn.id,
        role: &turn.role,
        from_profile: "main",
        from_provider: agent::name(to.provider),
        to_profile: &to.profile,
        to_provider: agent::name(to.provider),
        block: &block,
        learned: None,
        launched,
        prompt_bytes: None,
        upto_message: turn.upto_message,
        plan_id: turn.plan_id.as_deref(),
    };
    let SwitchOutcome::Switched(successor) = core.store.switch_turn(request).unwrap() else {
        panic!("expected a switch");
    };
    let conversation = core.store.conversations().unwrap().remove(0).id;
    queued_as(core, &conversation, &successor, to);
    successor
}

#[test]
fn a_turn_that_started_no_cli_neither_hides_nor_ends_the_fallbacks_session() {
    let (_dir, core, conversation, task) = fixture();
    let fallback = core
        .config_snapshot()
        .resolve(WorkKind::Implementation, RoleKind::Executor)
        .unwrap();
    let mut main = fallback.clone();
    main.profile = "main".into();
    let chain = ProfileChain {
        primary: fallback.clone(),
        fallbacks: vec![main.clone()],
        has_fallback: true,
    };
    let cwd = PathBuf::from(core.store.conversation(&conversation).unwrap().project);
    let worker = format!("worker:{}", task.id);
    let scoped = SessionPolicy::TaskRound {
        task: task.id.clone(),
        round: task.round,
    };
    for (role, policy) in [("orchestrator", SessionPolicy::Role), (&worker, scoped)] {
        let provider = agent::name(fallback.provider);
        let lookup = || {
            core.session_for_turn(&SessionQuery {
                conversation: &conversation,
                role,
                provider,
                policy: &policy,
                chain: Some(&chain),
                cwd: &cwd,
                add_dirs: &[],
            })
            .unwrap()
        };
        let ran = queued_turn(&core, &task, role, &fallback);
        started(&core, &ran, &fallback, "kept");
        core.store
            .finish_turn(&ran.id, store::TurnStatus::Done, None)
            .unwrap();
        let passed = queued_turn(&core, &task, role, &main);
        let successor = taken_over(&core, &passed, &fallback, false);

        assert_eq!(lookup().as_deref(), Some("kept"), "{role}");
        core.store
            .finish_turn(&successor.id, store::TurnStatus::Done, None)
            .unwrap();
    }
}

#[test]
fn a_profile_that_ran_since_ends_the_session_of_the_last_in_its_chain() {
    let (_dir, core, conversation, task) = fixture();
    let last = core
        .config_snapshot()
        .resolve(WorkKind::Implementation, RoleKind::Executor)
        .unwrap();
    let mut main = last.clone();
    main.profile = "main".into();
    // Another provider, so only the ran-since rule can end the session.
    main.provider = ProviderKind::Codex;
    assert_ne!(main.provider, last.provider);
    for (profile, session) in [(&last, "kept"), (&main, "mains")] {
        let turn = queued_turn(&core, &task, "orchestrator", profile);
        started(&core, &turn, profile, session);
        core.store
            .finish_turn(&turn.id, store::TurnStatus::Done, None)
            .unwrap();
    }
    // As the chain stands once its other profiles were tried.
    let chain = ProfileChain {
        primary: last.clone(),
        fallbacks: vec![],
        has_fallback: true,
    };

    let cwd = PathBuf::from(core.store.conversation(&conversation).unwrap().project);
    let session = core
        .session_for_turn(&SessionQuery {
            conversation: &conversation,
            role: "orchestrator",
            provider: agent::name(last.provider),
            policy: &SessionPolicy::Role,
            chain: Some(&chain),
            cwd: &cwd,
            add_dirs: &[],
        })
        .unwrap();
    assert_eq!(session, None);
}

#[test]
fn a_cut_off_fallback_turn_is_found_behind_turns_that_started_no_cli() {
    let (_dir, core, conversation, task) = fixture();
    let fallback = core
        .config_snapshot()
        .resolve(WorkKind::Implementation, RoleKind::Executor)
        .unwrap();
    let refused = queued_turn(&core, &task, "orchestrator", &fallback);
    let cut_off = taken_over(&core, &refused, &fallback, true);
    started(&core, &cut_off, &fallback, "cut");
    core.store
        .finish_turn(&cut_off.id, store::TurnStatus::Interrupted, None)
        .unwrap();
    let passed = queued_turn(&core, &task, "orchestrator", &fallback);
    taken_over(&core, &passed, &fallback, false);

    let cwd = PathBuf::from(core.store.conversation(&conversation).unwrap().project);
    let session = core
        .session_for_turn(&SessionQuery {
            conversation: &conversation,
            role: "orchestrator",
            provider: agent::name(fallback.provider),
            policy: &SessionPolicy::Role,
            chain: Some(&ProfileChain::from(fallback.clone())),
            cwd: &cwd,
            add_dirs: &[],
        })
        .unwrap();
    assert_eq!(session, None);
}

#[test]
fn an_orchestration_cli_is_never_kept_for_another_profile() {
    let (dir, core, conversation, _task) = fixture();
    let mut profile = fake_profile(&core, &fake_cli(dir.path()));
    profile.args.push("--no-session".into());
    let mut same_command = profile.clone();
    same_command.profile = "another-name".into();
    let live_after = |profile: &ResolvedProfile| {
        let setup = TurnSetup {
            session_policy: SessionPolicy::Role,
            conversation: &conversation,
            plan_id: None,
            role: ORCHESTRATOR.into(),
            cwd: PathBuf::from(core.store.conversation(&conversation).unwrap().project),
            add_dirs: vec![],
            profile: Ok(profile.clone().into()),
            upto_message: 0,
            recovery_origin: None,
            assignment: None,
            review_generation: None,
        };
        let cancel = AtomicBool::new(false);
        core.turn(setup, &cancel, |_, _| Ok("Answer.".into()))
            .unwrap();
        core.native
            .get(&conversation, ORCHESTRATOR)
            .unwrap()
            .unwrap()
    };

    let first = live_after(&profile);
    assert!(Arc::ptr_eq(&first, &live_after(&profile)));
    assert!(!Arc::ptr_eq(&first, &live_after(&same_command)));
}

#[test]
fn a_prompt_error_fails_the_turn_once_with_its_raw_text() {
    let (dir, core, conversation, task) = fixture();
    let binary = fake_cli(dir.path());
    let role = format!("worker:{}", task.id);
    let builds = AtomicUsize::new(0);
    let answer = core
        .turn(
            TurnSetup {
                session_policy: SessionPolicy::Independent,
                conversation: &conversation,
                plan_id: Some(task.plan_id.clone()),
                role: role.clone(),
                profile: Ok(fake_profile(&core, &binary).into()),
                cwd: dir.path().into(),
                add_dirs: vec![],
                upto_message: 0,
                recovery_origin: None,
                assignment: None,
                review_generation: None,
            },
            &AtomicBool::new(false),
            |_, _| {
                builds.fetch_add(1, SeqCst);
                Err(invalid("the retained report is unreadable"))
            },
        )
        .unwrap();
    assert!(answer.is_none());
    assert_eq!(builds.into_inner(), 1);
    let turn = core.store.last_turn(&conversation, &role).unwrap().unwrap();
    assert_eq!(turn.status, store::TurnStatus::Failed);
    assert_eq!(
        turn.error.as_deref(),
        Some("the retained report is unreadable")
    );
    let events = core.store.events_since(&conversation, 0, 100).unwrap();
    let finished: Vec<_> = events
        .iter()
        .filter(|event| event.kind == "turn_finished")
        .collect();
    assert_eq!(finished.len(), 1);
    assert_eq!(finished[0].payload["status"], "failed");
    assert_eq!(
        finished[0].payload["error"],
        "the retained report is unreadable"
    );
    assert!(events.iter().all(|event| event.kind != "agent"));
}

#[test]
fn editing_same_named_profile_rotates_cli_and_supplies_full_context_after_restart() {
    let (dir, core, conversation, mut task) = fixture();
    let binary = fake_cli(dir.path());
    task.round = 1;
    core.store.update_task(&task).unwrap();
    let profile = fake_profile(&core, &binary);
    assert_eq!(
        execute(&core, &conversation, &task, profile.clone(), false).as_deref(),
        Some("complete report")
    );
    let role = format!("worker:{}", task.id);
    let first = core.store.last_turn(&conversation, &role).unwrap().unwrap();
    let mut changed = profile.clone();
    changed.model = Some("changed-model-under-the-same-name".into());
    assert_eq!(
        execute(&core, &conversation, &task, changed.clone(), false).as_deref(),
        Some("complete report")
    );
    let second = core.store.last_turn(&conversation, &role).unwrap().unwrap();
    assert_ne!(first.session_id, second.session_id);
    let prompt = turn_prompt(dir.path(), &second.id);
    assert!(prompt.contains("read_dependency_result") && prompt.contains("round=1"));
    assert_eq!(
        execute(&core, &conversation, &task, changed.clone(), false).as_deref(),
        Some("complete report")
    );
    assert_eq!(
        core.store
            .last_turn(&conversation, &role)
            .unwrap()
            .unwrap()
            .session_id,
        second.session_id
    );
    let state = core.state.clone();
    let config = (*core.config_snapshot()).clone();
    drop(core);
    let core = Core::open(&state, config).unwrap();
    assert_eq!(
        execute(&core, &conversation, &task, changed.clone(), false).as_deref(),
        Some("complete report")
    );
    assert_eq!(
        core.store
            .last_turn(&conversation, &role)
            .unwrap()
            .unwrap()
            .session_id,
        second.session_id
    );
    changed.native_effort = Some("low".into());
    assert_eq!(
        execute(&core, &conversation, &task, changed, false).as_deref(),
        Some("complete report")
    );
    assert_ne!(
        core.store
            .last_turn(&conversation, &role)
            .unwrap()
            .unwrap()
            .session_id,
        second.session_id
    );
}

#[test]
fn provider_context_rejection_preserves_full_report_and_raw_reason() {
    let (dir, core, conversation, mut task) = fixture();
    let report = "COMPLETE-LONG-REPORT\n".repeat(4000);
    task.round = 1;
    task.report = Some(report.clone());
    core.store.update_task(&task).unwrap();
    task.round = 2;
    task.report = None;
    core.store.update_task(&task).unwrap();
    let mut profile = fake_profile(&core, &fake_cli(dir.path()));
    profile.args.push("--reject-context".into());
    assert!(execute(&core, &conversation, &task, profile, false).is_none());
    let turn = core
        .store
        .last_turn(&conversation, &format!("worker:{}", task.id))
        .unwrap()
        .unwrap();
    assert!(
        turn.error
            .as_deref()
            .unwrap()
            .contains("context_length_exceeded: full handoff rejected by offline provider")
    );
    assert!(!turn_prompt(dir.path(), &turn.id).contains(&report));
    assert!(turn_prompt(dir.path(), &turn.id).contains("read_dependency_result"));
    assert_eq!(
        core.store.task_round(&task.id, 1).unwrap()["report"],
        report
    );
    assert_eq!(
        core.round_handoff(&task.id, 3, dir.path()).unwrap().report,
        Some((1, report))
    );
}

#[test]
fn restart_before_report_or_verdict_keeps_handoff_and_next_round_sessions_fresh() {
    for after_report in [false, true] {
        let (dir, core, conversation, mut task) = fixture();
        let profile = fake_profile(&core, &fake_cli(dir.path()));
        task.round = 1;
        task.report = Some("earlier complete report".into());
        core.store.update_task(&task).unwrap();
        task.round = 2;
        task.report = after_report.then(|| "completed report awaiting verdict".into());
        core.store.update_task(&task).unwrap();
        let role = format!(
            "{}:{}",
            if after_report { "reviewer" } else { "worker" },
            task.id
        );
        let turn = core
            .store
            .start_turn(&conversation, &role, "codex", 0, Some(&task.plan_id))
            .unwrap();
        core.store
            .set_session(&turn.id, "interrupted-round-two-session")
            .unwrap();
        core.store
            .append_event(
                &conversation,
                Some(&turn.id),
                Some(&task.plan_id),
                "turn_started",
                &json!({"execution_signature":execution_signature(&profile).unwrap()}),
            )
            .unwrap();
        let state = core.state.clone();
        let config = (*core.config_snapshot()).clone();
        drop(core);
        let core = Core::open(&state, config).unwrap();
        assert_eq!(
            core.store
                .last_turn(&conversation, &role)
                .unwrap()
                .unwrap()
                .status,
            TurnStatus::Interrupted
        );
        let handoff = core.round_handoff(&task.id, 3, dir.path()).unwrap();
        let expected = if after_report {
            "completed report awaiting verdict"
        } else {
            "earlier complete report"
        };
        assert_eq!(handoff.report.as_ref().unwrap().1, expected);
        if !after_report {
            assert!(handoff.interrupted)
        }
        let context = tasks::round_handoff_prompt(&handoff, false, &mut Default::default());
        assert!(context.contains("interrupted"));
        assert!(context.contains(&role));
        task.round = 3;
        task.report = None;
        core.store.update_task(&task).unwrap();
        execute(&core, &conversation, &task, profile.clone(), false).unwrap();
        execute(&core, &conversation, &task, profile, true).unwrap();
        for prefix in ["worker", "reviewer"] {
            let latest = core
                .store
                .last_turn(&conversation, &format!("{prefix}:{}", task.id))
                .unwrap()
                .unwrap();
            assert_ne!(
                latest.session_id.as_deref(),
                Some("interrupted-round-two-session")
            );
            let prompt = turn_prompt(dir.path(), &latest.id);
            assert!(prompt.contains("(round 3)"));
            if prefix == "worker" {
                assert!(!prompt.contains(expected));
                assert!(prompt.contains("read_dependency_result"));
                assert!(
                    core.round_handoff(&task.id, 3, dir.path())
                        .unwrap()
                        .report
                        .is_some()
                );
            }
        }
    }
}
/// The fixture reviewer approves; most next rounds follow a rejection.
fn set_reviews_approved(core: &Core, approved: bool) {
    core.store
        .db()
        .execute(
            "UPDATE agent_results SET result=json_set(result,'$.verdict.approved',json(?1))
             WHERE json_extract(result,'$.verdict') IS NOT NULL",
            [approved.to_string()],
        )
        .unwrap();
}

#[test]
fn only_a_round_that_ended_normally_hands_its_session_to_the_next() {
    let (dir, core, conversation, mut task) = fixture();
    let profile = fake_profile(&core, &fake_cli(dir.path()));
    task.round = 1;
    core.store.update_task(&task).unwrap();
    execute(&core, &conversation, &task, profile.clone(), false).unwrap();
    execute(&core, &conversation, &task, profile.clone(), true).unwrap();
    task.round = 2;
    core.store.update_task(&task).unwrap();
    let lookup = |reviewer: bool| {
        core.session_for_turn(&SessionQuery {
            conversation: &conversation,
            role: &format!(
                "{}:{}",
                if reviewer { "reviewer" } else { "worker" },
                task.id
            ),
            provider: "codex",
            policy: &SessionPolicy::TaskRound {
                task: task.id.clone(),
                round: 2,
            },
            chain: Some(&profile.clone().into()),
            cwd: dir.path(),
            add_dirs: &[],
        })
        .unwrap()
    };
    assert_eq!((lookup(false), lookup(true)), (None, None), "approved");
    set_reviews_approved(&core, false);
    let (worker, reviewer) = (lookup(false), lookup(true));
    assert!(worker.is_some() && reviewer.is_some());
    assert_ne!(worker, reviewer, "roles never share a conversation");

    let generation = |change: i64| {
        core.store
            .db()
            .execute(
                "INSERT INTO task_inputs(task_id,generation) VALUES(?1,?2)
                 ON CONFLICT(task_id) DO UPDATE SET generation=generation+?2",
                params![task.id, change],
            )
            .unwrap();
    };
    generation(1);
    assert_eq!(
        (lookup(false), lookup(true)),
        (None, None),
        "inputs changed"
    );
    generation(-1);
    assert_eq!(lookup(false), worker);

    let retry = core
        .store
        .append_event(
            &conversation,
            None,
            Some(&task.plan_id),
            "task_recovery",
            &json!({"task":task.id,"action":"retry_with_guidance"}),
        )
        .unwrap();
    assert_eq!((lookup(false), lookup(true)), (None, None), "asked retry");
    core.store
        .db()
        .execute("DELETE FROM events WHERE seq=?1", [retry as i64])
        .unwrap();
    assert_eq!(lookup(false), worker);

    // A reviewer that fails leaves both roles to a fresh start.
    let failed = core
        .store
        .start_turn(
            &conversation,
            &format!("reviewer:{}", task.id),
            "codex",
            0,
            Some(&task.plan_id),
        )
        .unwrap();
    core.store
        .finish_turn(&failed.id, TurnStatus::Failed, Some("CLI failure"))
        .unwrap();
    task.round = 3;
    core.store.update_task(&task).unwrap();
    for role in ["worker", "reviewer"] {
        let next = core
            .session_for_turn(&SessionQuery {
                conversation: &conversation,
                role: &format!("{role}:{}", task.id),
                provider: "codex",
                policy: &SessionPolicy::TaskRound {
                    task: task.id.clone(),
                    round: 3,
                },
                chain: Some(&profile.clone().into()),
                cwd: dir.path(),
                add_dirs: &[],
            })
            .unwrap();
        assert_eq!(next, None, "{role}");
    }
}

/// A CLI may have dropped a session since the last round. The task must go on
/// in a new one instead of failing.
#[test]
fn a_refused_session_gives_way_to_a_fresh_one_in_the_same_turn() {
    let (dir, core, conversation, mut task) = fixture();
    let binary = fake_cli(dir.path());
    let profile = fake_profile(&core, &binary);
    let role = format!("worker:{}", task.id);
    let last = || core.store.last_turn(&conversation, &role).unwrap().unwrap();
    task.round = 1;
    core.store.update_task(&task).unwrap();
    execute(&core, &conversation, &task, profile.clone(), false).unwrap();
    let old = last().session_id.unwrap();

    std::fs::write(format!("{}.require_used_resume", binary.display()), "").unwrap();
    task.round = 2;
    core.store.update_task(&task).unwrap();
    let report = execute(&core, &conversation, &task, profile, false);
    assert_eq!(report.as_deref(), Some("complete report"));
    let turn = last();
    assert_eq!(turn.status, TurnStatus::Done);
    assert_ne!(turn.session_id.as_deref(), Some(old.as_str()));
    let prompt = turn_prompt(dir.path(), &turn.id);
    assert!(prompt.contains("Working directory:"), "{prompt}");
    let events = core.store.events_since(&conversation, 0, 1000).unwrap();
    let of = |kind: &str| {
        events
            .iter()
            .filter(|event| event.kind == kind && event.turn_id.as_ref() == Some(&turn.id))
            .collect::<Vec<_>>()
    };
    assert_eq!(of("provider_session_lost").len(), 1);
    assert!(of("notice").iter().any(|event| {
        event.payload["text"]
            .as_str()
            .unwrap()
            .contains("No conversation found")
    }));
}

/// Two CLIs on one provider session would write the same history.
#[test]
fn an_earlier_round_opened_for_reading_gives_way_to_the_round_that_continues_it() {
    let (dir, core, conversation, mut task) = fixture();
    let profile = fake_profile(&core, &fake_cli(dir.path()));
    let mut config = (*core.config_snapshot()).clone();
    let provider = config.providers.get_mut(&profile.provider).unwrap();
    provider.binary = profile.binary.clone();
    provider.args = profile.args.clone();
    config.profiles.get_mut(&profile.profile).unwrap().provider = profile.provider;
    core.replace_config(config);
    let profile = core
        .config_snapshot()
        .resolve(WorkKind::Orchestration, RoleKind::Orchestrator)
        .unwrap();
    task.round = 1;
    core.store.update_task(&task).unwrap();
    execute(&core, &conversation, &task, profile.clone(), false).unwrap();
    let history = format!("worker:{}#r1", task.id);
    let session = core
        .native
        .restore(&core, &conversation, &history)
        .unwrap()
        .identity();
    assert!(session.is_some());
    assert!(core.native.get(&conversation, &history).unwrap().is_some());

    task.round = 2;
    core.store.update_task(&task).unwrap();
    execute(&core, &conversation, &task, profile, false).unwrap();
    let latest = core
        .store
        .last_turn(&conversation, &format!("worker:{}", task.id))
        .unwrap()
        .unwrap();
    assert_eq!(latest.session_id, session);
    assert!(core.native.get(&conversation, &history).unwrap().is_none());
}

#[test]
fn protection_data_is_formatted_for_the_actual_workspace_mode() {
    let (dir, core, _conversation, mut task) = fixture();
    let git = |args: &[&str]| {
        let output = std::process::Command::new("git")
            .current_dir(dir.path())
            .args(args)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
    };
    git(&["init"]);
    git(&["config", "user.name", "Test"]);
    git(&["config", "user.email", "test@example.com"]);
    std::fs::write(dir.path().join(".gitignore"), ".antislop/\n").unwrap();
    std::fs::write(dir.path().join("user.txt"), "original").unwrap();
    git(&["add", ".gitignore", "user.txt"]);
    git(&["commit", "-m", "base"]);
    std::fs::write(dir.path().join("user.txt"), "user draft").unwrap();
    task.spec["change_kind"] = "code".into();
    core.store
        .db()
        .execute(
            "UPDATE tasks SET spec=?2 WHERE id=?1",
            params![task.id, task.spec.to_string()],
        )
        .unwrap();
    task.round = 1;
    task.base = Some(git::snapshot(dir.path(), git::CommitPurpose::TestFixture).unwrap());
    core.store.update_task(&task).unwrap();
    let handoff = core.round_handoff(&task.id, 2, dir.path()).unwrap();
    assert_eq!(handoff.protected_paths, ["user.txt"]);
    let prompt = tasks::round_handoff_prompt(&handoff, false, &mut Default::default());
    assert!(prompt.contains("Protected uncommitted paths in the primary working tree"));
    assert!(!prompt.contains("You work directly in the user's directory"));
}
#[test]
fn handoff_reads_only_requested_dependency_reports_and_no_dependency_verdicts() {
    let (_dir, core, conversation, mut task) = fixture();
    let extra_specs: Vec<_>=["dep","unrelated"].into_iter().map(|id|json!({
        "id":id,"title":id,"acceptance_criteria":[{"id":"C1","text":"The task goal is verified"}],"goal":"Provide evidence","change_kind": "none", "kind":"analysis","reviewer":{"summary": "Check evidence"}})).collect();
    let mut others = core.store.add_plan(&conversation, &extra_specs).unwrap();
    let full_report = "FULL DEPENDENCY REPORT\n".repeat(2000);
    for (index, other) in others.iter_mut().enumerate() {
        core.store
            .db()
            .execute(
                "UPDATE tasks SET plan_id=?2,position=?3 WHERE id=?1",
                params![other.id, task.plan_id, 100 + index as i64],
            )
            .unwrap();
        other.plan_id = task.plan_id.clone();
        other.round = 1;
        other.status = status::APPROVED.into();
        other.report = Some(if index == 0 {
            full_report.clone()
        } else {
            "UNRELATED REPORT".into()
        });
        other.verdict = Some(json!({"approved":true,"findings":[]}));
        core.store.update_task(other).unwrap();
    }
    let content_path = |id: &str, field: &str| {
        let encoded: String = core
            .store
            .db()
            .query_row(
                &format!("SELECT {field} FROM tasks WHERE id=?1"),
                [id],
                |row| row.get(0),
            )
            .unwrap();
        let reference: serde_json::Value =
            serde_json::from_str(encoded.strip_prefix("\0antislop-content:").unwrap()).unwrap();
        core.state
            .join("session-content")
            .join(reference["id"].as_str().unwrap())
    };
    std::fs::remove_file(content_path(&others[1].id, "report")).unwrap();
    std::fs::remove_file(content_path(&others[0].id, "verdict")).unwrap();
    task.spec["depends_on"] = json!(["dep"]);
    core.store
        .db()
        .execute(
            "UPDATE tasks SET spec=?2 WHERE id=?1",
            params![task.id, task.spec.to_string()],
        )
        .unwrap();
    assert_eq!(core.store.plan_specs(&task.plan_id).unwrap().len(), 3);
    let handoff = core
        .round_handoff(&task.id, 1, core.state.parent().unwrap())
        .unwrap();
    let prompt = tasks::round_handoff_prompt(&handoff, false, &mut Default::default());
    assert!(!prompt.contains(&full_report));
    assert!(!prompt.contains("UNRELATED REPORT"));
}
#[test]
fn same_round_cli_turns_keep_known_identity_when_resumed_output_omits_it() {
    let (dir, core, conversation, mut task) = fixture();
    task.round = 1;
    core.store.update_task(&task).unwrap();
    let mut profile = fake_profile(&core, &fake_cli(dir.path()));
    profile.args.push("--omit-resumed-session-id".into());
    let mut turns = 0;
    for reviewer in [false, true] {
        let role = format!(
            "{}:{}",
            if reviewer { "reviewer" } else { "worker" },
            task.id
        );
        execute(&core, &conversation, &task, profile.clone(), reviewer).unwrap();
        let first = core.store.last_turn(&conversation, &role).unwrap().unwrap();
        assert!(first.session_id.is_some());
        let marker = if reviewer {
            "Submit review."
        } else {
            "You are a worker on a team."
        };
        let opening = turn_prompt(dir.path(), &first.id);
        assert!(opening.contains(marker), "{opening}");
        assert!(!opening.contains("Task role:"), "{opening}");
        assert_eq!(opening.matches("Inspect current files here").count(), 1);
        let recorded = core
            .store
            .run_context(&conversation, &first.id)
            .unwrap()
            .unwrap();
        assert!(opening.contains(recorded.cwd.to_string_lossy().as_ref()));
        let expected = core
            .state
            .join("task-state")
            .join(&task.checkout)
            .join(format!("g{}", task.input_generation));
        if reviewer {
            // The reviewer gets no write instructions and no scratch anchor.
            assert!(!opening.contains("Scratch dir:"), "{opening}");
        } else {
            let durable = opening
                .lines()
                .find_map(|line| line.strip_prefix("Scratch dir: "))
                .and_then(|line| line.split(" (").next())
                .unwrap();
            assert_eq!(PathBuf::from(durable), expected);
            assert!(expected.is_dir());
            assert!(!expected.starts_with(core.state.join("worktrees")));
        }
        for _ in 0..2 {
            // A real next turn changes its handoff; the resumed session keeps
            // its identity and receives only what it has not seen yet.
            turns += 1;
            task.result = Some(format!("result commit {turns}"));
            core.store.update_task(&task).unwrap();
            execute(&core, &conversation, &task, profile.clone(), reviewer).unwrap();
            let next = core.store.last_turn(&conversation, &role).unwrap().unwrap();
            assert_eq!(next.session_id, first.session_id);
            let prompt = turn_prompt(dir.path(), &next.id);
            assert!(prompt.contains("Round handoff"), "{prompt}");
            assert!(
                prompt.contains(&format!("latest result result commit {turns}")),
                "{prompt}"
            );
            // R2: identical sections of the resumed session are not pasted again.
            assert_eq!(
                prompt
                    .matches("Current runtime allocation (for this turn only):")
                    .count(),
                0,
                "the resumed session already received the identical allocation"
            );
            assert!(!prompt.contains("Task role:"), "{prompt}");
        }
    }
}

struct Origin<'a> {
    conversation: &'a str,
    role: &'a str,
    plan: &'a str,
    profile: &'a ResolvedProfile,
    cwd: &'a Path,
    assignment: Option<store::WorkflowAssignment>,
    session: Option<&'a str>,
}

fn interrupted_origin(core: &Core, origin: Origin<'_>) -> String {
    let provider = agent::name(origin.profile.provider);
    let turn = core
        .store
        .start_turn_with_assignment(
            origin.conversation,
            origin.role,
            provider,
            0,
            Some(origin.plan),
            origin.assignment,
            None,
        )
        .unwrap();
    core.store
        .record_run_context(&store::RunContext {
            turn_id: turn.id.clone(),
            conversation: origin.conversation.into(),
            role: origin.role.into(),
            provider: provider.into(),
            profile: origin.profile.profile.clone(),
            cwd: origin.cwd.into(),
            add_dirs: vec![],
            provider_thread_id: None,
            provider_session_id: None,
        })
        .unwrap();
    core.store
        .append_event(
            origin.conversation,
            Some(&turn.id),
            Some(origin.plan),
            "turn_started",
            &json!({"execution_signature":execution_signature(origin.profile).unwrap()}),
        )
        .unwrap();
    if let Some(session) = origin.session {
        core.store.set_session(&turn.id, session).unwrap();
    }
    core.store.interrupt_running_turns().unwrap();
    turn.id
}

#[test]
fn interrupted_session_fallback_preserves_context() {
    let (dir, core, conversation, mut task) = fixture();
    let binary = fake_cli(dir.path());
    task.round = 1;
    task.report = Some("RETAINED ROUND ONE REPORT".into());
    core.store.update_task(&task).unwrap();
    task.round = 2;
    task.report = None;
    core.store.update_task(&task).unwrap();
    let profile = fake_profile(&core, &binary);
    let role = format!("worker:{}", task.id);
    let cwd = PathBuf::from(core.store.conversation(&conversation).unwrap().project);
    let assignment = store::WorkflowAssignment::for_task("task", &task.id);

    let run = |profile: ResolvedProfile, session: Option<&str>, mail: &str| {
        let origin = interrupted_origin(
            &core,
            Origin {
                conversation: &conversation,
                role: &role,
                plan: &task.plan_id,
                profile: &fake_profile(&core, &binary),
                cwd: &cwd,
                assignment: Some(assignment.clone()),
                session,
            },
        );
        let mail = core
            .store
            .add_mail(
                &conversation,
                &role,
                &store::Mail {
                    id: 0,
                    sender: "user".into(),
                    recipient: role.clone(),
                    kind: "agent_work".into(),
                    text: mail.into(),
                    created_ms: 0,
                    delivered_turn: None,
                    delivered_ms: None,
                    state: "queued".into(),
                },
            )
            .unwrap();
        core.store
            .db()
            .execute(
                "UPDATE mail SET delivered_turn=?2 WHERE id=?1",
                params![mail.id as i64, origin],
            )
            .unwrap();
        core.turn(
            TurnSetup {
                session_policy: SessionPolicy::TaskRound {
                    task: task.id.clone(),
                    round: 2,
                },
                conversation: &conversation,
                plan_id: Some(task.plan_id.clone()),
                role: role.clone(),
                profile: Ok(profile.into()),
                cwd: cwd.clone(),
                add_dirs: vec![],
                upto_message: 0,
                recovery_origin: Some(origin),
                review_generation: None,
                assignment: Some(assignment.clone()),
            },
            &AtomicBool::new(false),
            |_, _| Ok("You are a worker on a team.".into()),
        )
        .unwrap()
        .expect("recovery turn completes");
        core.store.last_turn(&conversation, &role).unwrap().unwrap()
    };
    let notices = || {
        core.store
            .events_since(&conversation, 0, 1000)
            .unwrap()
            .into_iter()
            .filter(|event| event.kind == "notice")
            .map(|event| event.payload["text"].as_str().unwrap().to_owned())
            .collect::<Vec<_>>()
    };

    let resumed = run(
        fake_profile(&core, &binary),
        Some("session-exact"),
        "UNFINISHED MAIL A",
    );
    assert_eq!(resumed.session_id.as_deref(), Some("session-exact"));
    let prompt = turn_prompt(dir.path(), &resumed.id);
    assert!(prompt.contains(prompts::RESUMED_RECOVERY));
    assert!(prompt.contains("UNFINISHED MAIL A"), "{prompt}");
    assert!(notices().is_empty());

    let mut changed = fake_profile(&core, &binary);
    changed.model = Some("another-model".into());
    for (profile, session, mail, reason) in [
        (
            changed,
            Some("session-changed"),
            "UNFINISHED MAIL B",
            "execution settings changed",
        ),
        (
            profile,
            None,
            "UNFINISHED MAIL C",
            "no provider session identifier",
        ),
    ] {
        let fresh = run(profile, session, mail);
        assert_ne!(fresh.session_id.as_deref(), session.or(Some("")));
        let prompt = turn_prompt(dir.path(), &fresh.id);
        assert!(prompt.contains(prompts::FRESH_RECOVERY));
        assert!(prompt.contains(mail), "{prompt}");
        assert!(prompt.contains("Round handoff"), "{prompt}");
        assert!(
            notices().last().unwrap().contains(reason),
            "{:?}",
            notices()
        );
    }
}

#[test]
fn an_interrupted_fallback_continues_on_its_profile_unless_that_is_blocked() {
    let (dir, core, conversation, task) = fixture();
    let primary = fake_profile(&core, &fake_cli(dir.path()));
    let mut fallback = primary.clone();
    fallback.profile = "fallback".into();
    let role = format!("worker:{}", task.id);
    let cwd = PathBuf::from(core.store.conversation(&conversation).unwrap().project);
    let assignment = store::WorkflowAssignment::for_task("task", &task.id);
    let recover = || {
        let origin = interrupted_origin(
            &core,
            Origin {
                conversation: &conversation,
                role: &role,
                plan: &task.plan_id,
                profile: &fallback,
                cwd: &cwd,
                assignment: Some(assignment.clone()),
                session: Some("session-exact"),
            },
        );
        let setup = TurnSetup {
            session_policy: SessionPolicy::TaskRound {
                task: task.id.clone(),
                round: task.round,
            },
            conversation: &conversation,
            plan_id: Some(task.plan_id.clone()),
            role: role.clone(),
            profile: Ok(ProfileChain {
                primary: primary.clone(),
                fallbacks: vec![fallback.clone()],
                has_fallback: true,
            }),
            cwd: cwd.clone(),
            add_dirs: vec![],
            upto_message: 0,
            recovery_origin: Some(origin),
            review_generation: None,
            assignment: Some(assignment.clone()),
        };
        core.turn(setup, &AtomicBool::new(false), |_, _| Ok("Work.".into()))
            .unwrap()
            .expect("recovery turn completes");
        let turn = core.store.last_turn(&conversation, &role).unwrap().unwrap();
        let context = core.store.run_context(&conversation, &turn.id).unwrap();
        (turn, context.unwrap().profile)
    };

    let (turn, profile) = recover();
    assert_eq!(turn.session_id.as_deref(), Some("session-exact"));
    assert_eq!(profile, "fallback");
    assert!(!core.store.is_switch_successor(&turn.id).unwrap());

    let signature = execution_signature(&fallback).unwrap();
    let learned = Learned {
        signature: &signature,
        at_ms: store::now_ms(),
    };
    let block = ProviderBlock {
        cause: BlockCause::Quota,
        reason: "usage limit reached".into(),
        resets_at_ms: None,
    };
    core.store.save_provider_block(learned, &block).unwrap();
    let (turn, profile) = recover();
    assert_ne!(turn.session_id.as_deref(), Some("session-exact"));
    assert_eq!(profile, primary.profile);
    assert!(core.store.is_switch_successor(&turn.id).unwrap());
    let prompt = turn_prompt(dir.path(), &turn.id);
    assert!(prompt.contains(prompts::FRESH_RECOVERY), "{prompt}");
    let events = core.store.events_since(&conversation, 0, 1000).unwrap();
    let told = events.iter().any(|event| {
        let text = event.payload["text"].as_str().unwrap_or_default();
        event.kind == "notice" && text.contains("profile fallback is blocked: usage limit reached")
    });
    assert!(told, "{events:?}");
}

#[test]
fn interrupted_independent_review_resumes_only_matching_assignment() {
    let (dir, core, conversation, task) = fixture();
    let profile = core
        .config_snapshot()
        .resolve(WorkKind::Implementation, RoleKind::Executor)
        .unwrap();
    let provider = agent::name(profile.provider);
    let role = format!("code-review:{}", task.id);
    let cwd = dir.path().to_path_buf();
    let assignment = store::WorkflowAssignment::for_task("code_review", &task.id);
    let origin = interrupted_origin(
        &core,
        Origin {
            conversation: &conversation,
            role: &role,
            plan: &task.plan_id,
            profile: &profile,
            cwd: &cwd,
            assignment: Some(assignment.clone()),
            session: Some("review-session"),
        },
    );
    let decide = |assignment: Option<&store::WorkflowAssignment>, role: &str, cwd: &Path| {
        core.interrupted_session(
            &origin,
            &RecoveryScope {
                conversation: &conversation,
                role,
                provider,
                plan_id: Some(&task.plan_id),
                policy: &SessionPolicy::Independent,
                assignment,
                profile: Some(&profile),
                cwd,
                add_dirs: &[],
            },
        )
        .unwrap()
    };
    assert_eq!(
        decide(Some(&assignment), &role, &cwd),
        ResumeDecision::Reuse {
            session: "review-session".into()
        }
    );
    let other = store::WorkflowAssignment::for_task("code_review", "other");
    for (decision, reason) in [
        (decide(Some(&other), &role, &cwd), "assignment"),
        (decide(None, &role, &cwd), "assignment"),
        (decide(Some(&assignment), "auditor", &cwd), "role"),
        (
            decide(Some(&assignment), &role, &cwd.join("moved")),
            "working directory",
        ),
    ] {
        assert!(
            matches!(&decision, ResumeDecision::Fresh { reason: actual } if actual.contains(reason)),
            "{reason}: {decision:?}"
        );
    }
    assert_eq!(
        core.session_for_turn(&SessionQuery {
            conversation: &conversation,
            role: &role,
            provider,
            policy: &SessionPolicy::Independent,
            chain: Some(&profile.into()),
            cwd: &cwd,
            add_dirs: &[],
        })
        .unwrap(),
        None,
        "an ordinary independent review stays fresh"
    );
}
