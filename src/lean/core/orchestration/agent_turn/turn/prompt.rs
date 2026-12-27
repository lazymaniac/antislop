use super::*;
use crate::lean::agent_tools::turn_inputs::{ReadFor, TurnInputs};
use crate::lean::core::task::runtime;
use crate::lean::prompts;

pub(super) fn prepare_prompt(
    core: &Core,
    state: &TurnState<'_>,
    spec: &agent::Spec,
    switched: bool,
    prompt: &mut impl FnMut(
        crate::lean::prompt_context::SessionContext,
        &mut crate::lean::agent_tools::turn_inputs::TurnInputs,
    ) -> Result<String>,
    inputs: &mut TurnInputs,
) -> Result<String> {
    use crate::lean::prompt_context::{PromptContext, SessionContext, SessionStart};
    // A resumed session that predates this daemon start gets the one-line
    // restart notice in its Assignment instead of a full re-paste.
    let restarted = state.resume.is_some() && role_introduction(core, state)?;
    // Whether the CLI asked has the conversation.
    let continued = state.resume.is_some() || relies_on_live_cli(core, state)?;
    let session = SessionContext {
        start: if continued {
            SessionStart::Resumed
        } else {
            SessionStart::Initial
        },
        restarted,
        // A CLI that continues was not cut off and has the earlier messages.
        switched: switched && !continued,
    };
    let mut context = PromptContext::default();
    let orchestrator = matches!(state.role.as_str(), ORCHESTRATOR | COMMENT_ORCHESTRATOR);
    if orchestrator {
        if !core.store.workflow(state.conversation)?.interviewing() {
            context.section(
                prompts::READ_ONLY_COORDINATION_LABEL,
                prompts::ORCHESTRATOR_EXECUTION_RULES,
            );
        }
    } else if review_only_role(&state.role) {
        context.section(prompts::REVIEW_ONLY_LABEL, tasks::READ_ONLY_REVIEW);
    }
    if task_role(&state.role).is_some() && core.config_snapshot().policy.single_agent {
        context.section(prompts::EXECUTION_MODE_LABEL, prompts::SINGLE_AGENT_POLICY);
    }
    if session.switched {
        context.section(
            prompts::PROVIDER_SWITCH_LABEL,
            prompts::PROVIDER_SWITCH_GUIDANCE,
        );
    }
    context.section(prompts::INBOX_LABEL, inbox_text(state));
    let mut assignment = prompt(session, inputs)?;
    if session.restarted {
        assignment.insert_str(0, prompts::ORCHESTRATOR_RESTART_GUIDANCE);
        assignment.push_str("\n\n");
    }
    let findings_in_assignment = assignment.contains(prompts::EARLIER_FINDINGS_HEADING);
    context.section(prompts::ASSIGNMENT_LABEL, assignment);
    if task_role(&state.role).is_some() {
        let mut allocation = String::new();
        append_allocation_context(state, spec, &mut allocation);
        context.section(prompts::ALLOCATION_LABEL, allocation);
        let mut task_context = String::new();
        append_task_context(core, state, spec, &mut task_context, inputs)?;
        context.section(prompts::INPUTS_AND_EVIDENCE_LABEL, task_context);
    }
    let mut handoff = String::new();
    append_round_handoff(
        core,
        state,
        spec,
        findings_in_assignment,
        &mut handoff,
        inputs,
    )?;
    context.section(prompts::CONTINUATION_LABEL, handoff);
    let required = inputs.required_read_instructions();
    // Required reads gate completion, so a turn with unread inputs always
    // shows its full prompt; only settled turns may skip repeated sections.
    if required.is_empty()
        && let Some(session) = state.resume.as_deref()
        && let Some(seen) = core
            .store
            .prompt_section_hashes(state.conversation, session)?
    {
        context.retain_undelivered(&seen, &REPEATED_IDENTITY_SECTIONS);
    }
    context.prepend_required_inputs(required);
    let text = context.render();
    core.store.append_event(state.conversation, Some(&state.turn.id), state.turn.plan_id.as_deref(), "prompt_sections", &json!({"body_bytes":text.len(),"sections":context.bytes(),"section_hashes":context.section_hashes(),"measurement":"UTF-8 prompt body bytes; excludes footer, provider context and tokens"}))?;
    Ok(text)
}

/// Whether only the live CLI has the conversation: a fallback chain may keep one
/// that names no session, and a CLI that replaces it has had no prompt.
pub(super) fn relies_on_live_cli(core: &Core, state: &TurnState<'_>) -> Result<bool> {
    Ok(state.resume.is_none()
        && state.has_fallback()
        && core.native.was_prompted(state.conversation, &state.role)?)
}

/// Sections whose body is stable per conversation or task; a resumed session
/// may skip them when it already received the identical rendering. Dynamic
/// sections are excluded because identical bodies can encode different input.
const REPEATED_IDENTITY_SECTIONS: [&str; 4] = [
    prompts::REVIEW_ONLY_LABEL,
    prompts::READ_ONLY_COORDINATION_LABEL,
    prompts::EXECUTION_MODE_LABEL,
    prompts::ALLOCATION_LABEL,
];

/// The roles whose prompt carries a dedicated `Review only` section. Their
/// Assignment templates carry no boundary, so the section is the only carrier.
fn review_only_role(role: &str) -> bool {
    !assignment_states_read_only(role)
        && (role == PLAN_REVIEWER || task_role(role).is_some_and(|(_, reviewer)| reviewer))
}

/// Roles whose Assignment already states the read-only boundary exactly once;
/// they never receive the `Review only` section. Never covers `plan-reviewer`
/// or `reviewer:<task>`: their only boundary carrier is the section above.
fn assignment_states_read_only(role: &str) -> bool {
    matches!(role, AUDITOR) || role.starts_with("code-review:")
}

fn inbox_text(state: &TurnState<'_>) -> String {
    let mut mail = state
        .inbox
        .iter()
        .filter(|item| !state.history_mail.contains(&item.id))
        .peekable();
    if mail.peek().is_none() {
        String::new()
    } else {
        tasks::inbox_text_from(mail)
    }
}

fn append_task_context(
    core: &Core,
    state: &TurnState<'_>,
    spec: &agent::Spec,
    text: &mut String,
    inputs: &mut TurnInputs,
) -> Result<()> {
    let Some((id, reviewer)) = task_role(&state.role) else {
        return Ok(());
    };
    let task = core
        .store
        .task_by_id(id)?
        .ok_or_else(|| Error::Invalid("task no longer exists".into()))?;
    let contract: TaskContract = serde_json::from_value(task.spec.clone())?;
    // Only work that produces user-facing text needs the language sample;
    // reviewers and plain code/analysis workers do not write for the user.
    let user_facing = !reviewer
        && (matches!(
            contract.kind,
            WorkKind::Options | WorkKind::Delivery | WorkKind::Writing
        ) || contract.change_kind == tasks::ChangeKind::Artifact);
    if user_facing {
        let language_sample = core.store.workflow(state.conversation)?.summary;
        if !language_sample.trim().is_empty() {
            text.push_str(&format!(
                prompts::template!(LANGUAGE_GUIDANCE),
                crate::lean::prompt_context::untrusted(
                    prompts::LANGUAGE_SAMPLE_LABEL,
                    &tasks::bound(&language_sample, 160)
                )
            ));
        }
    }
    if git::is_repository(&spec.cwd) {
        text.push_str(&format!(
            prompts::template!(HEAD_LINE),
            git::head(&spec.cwd)?
        ));
    }
    let runtime = runtime::directory(&core.store, &core.state, &task)?;
    if !reviewer {
        text.push_str(&format!(
            prompts::template!(SCRATCH_ALLOCATION),
            runtime.display()
        ));
    }
    let sources = runtime::sources(core, &task)?;
    if !sources.is_empty() {
        text.push_str(&format!(
            prompts::template!(PRODUCER_SCRATCH),
            crate::lean::prompt_context::untrusted(
                prompts::RUNTIME_SOURCES_LABEL,
                &crate::lean::prompt_context::markdown(&sources)
            )
        ));
    }
    append_questions(core, &state.turn.id, text)?;
    let evidence = core
        .store
        .task_evidence_context(&task.id, task.input_generation)?;
    // A worker meets the evidence that matters next to the finding that
    // cites it; only a reviewer needs the whole index to compare records.
    if reviewer && !evidence.is_empty() {
        let index = crate::lean::prompt_context::untrusted(
            prompts::EVIDENCE_INDEX_LABEL,
            &crate::lean::prompt_context::markdown(&evidence),
        );
        text.push_str(&format!(prompts::template!(EVIDENCE_INDEX_REVIEWER), index));
    }
    let transferred = core.store.transferred_criteria(&task)?;
    if !transferred.is_empty() {
        text.push_str(&format!(
            "\nTransferred proof criteria: {}. {}\n",
            transferred.into_iter().collect::<Vec<_>>().join(", "),
            if reviewer {
                prompts::TRANSFERRED_PROOF_REVIEWER
            } else {
                prompts::TRANSFERRED_PROOF_WORKER
            }
        ));
    }
    if let Some(owner) = &contract.options_for
        && let Some(owner) = core.store.task_in_plan_by_id(&task.plan_id, owner)?
    {
        let label = format!("Options owner contract for {}", owner.spec["id"]);
        let required = if reviewer {
            ReadFor::Review
        } else {
            ReadFor::Work
        };
        let mut owner_spec = owner.spec;
        if !reviewer && let Some(object) = owner_spec.as_object_mut() {
            object.remove("planning_inputs");
        }
        text.push_str(&inputs.block(
            &label,
            &crate::lean::prompt_context::markdown(&owner_spec),
            required,
        ));
        text.push('\n');
    }
    if reviewer && !contract.planning_inputs.is_empty() {
        text.push_str(prompts::REQUIRED_PLANNING_REPORTS);
        text.push_str(&crate::lean::prompt_context::markdown(
            &contract.planning_inputs,
        ));
        text.push('\n');
    }
    if !contract.result_inputs.is_empty() {
        text.push_str(prompts::HISTORICAL_REPORT_INPUTS);
        text.push_str(&crate::lean::prompt_context::markdown(
            &contract.result_inputs,
        ));
    }
    // Only a worker ever activates a running build, and the runtime already
    // knows the deterministic identifiers the command needs.
    if !reviewer && contract.goal.contains("antislop activate") {
        text.push_str(&format!(
            prompts::template!(ACTIVATION_GUIDANCE),
            conversation = state.conversation,
            task = task.id,
            state = core.state.display()
        ));
    }
    Ok(())
}

fn append_questions(core: &Core, turn: &str, text: &mut String) -> Result<()> {
    let questions = core.store.local_questions(turn)?;
    if !questions.is_empty() {
        text.push_str(&format!(
            prompts::template!(QUESTION_HISTORY),
            crate::lean::prompt_context::untrusted(
                prompts::QUESTION_HISTORY_LABEL,
                &crate::lean::prompt_context::markdown(&questions)
            )
        ));
    }
    Ok(())
}

fn append_allocation_context(state: &TurnState<'_>, spec: &agent::Spec, text: &mut String) {
    if task_role(&state.role).is_none() {
        return;
    }
    // The deterministic activation identifiers travel in the worker's
    // activation guidance instead of a five-field JSON block on every turn.
    text.push_str(&format!(
        prompts::template!(APPEND_ALLOCATION_CONTEXT),
        spec.cwd.display()
    ));
}

fn role_introduction(core: &Core, state: &TurnState<'_>) -> Result<bool> {
    match &state.resume {
        None => Ok(true),
        Some(session) => Ok(core
            .store
            .session_last_used_ms(state.conversation, session, &state.turn.id)?
            .is_none_or(|used| used < core.opened_ms)),
    }
}

fn append_round_handoff(
    core: &Core,
    state: &TurnState<'_>,
    spec: &agent::Spec,
    findings_in_assignment: bool,
    text: &mut String,
    inputs: &mut TurnInputs,
) -> Result<()> {
    let SessionPolicy::TaskRound { task, round } = &state.session_policy else {
        return Ok(());
    };
    let handoff = core.round_handoff(task, *round, &spec.cwd)?;
    if task_role(&state.role).is_some_and(|(_, reviewer)| reviewer)
        && !findings_in_assignment
        && let Some(findings) = handoff
            .verdict
            .as_ref()
            .and_then(|v| v["findings"].as_array())
    {
        text.push_str(&tasks::earlier_findings(findings, inputs));
    }
    text.push_str(&tasks::round_handoff_prompt(
        &handoff,
        task_role(&state.role).is_some_and(|(_, reviewer)| reviewer),
        inputs,
    ));
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lean::core::orchestration::prompt_helpers::orchestrator_prompt;
    use crate::lean::prompt_context::{SessionContext, SessionStart};
    use crate::lean::risks::default_for_task;

    #[test]
    fn completed_prompt_layers_preserve_contracts_and_measure_sections_for_every_rigor_and_session()
    {
        let (directory, core, conversation) = crate::lean::agent_tools::tests::core();
        git::ok(
            directory.path(),
            &["init", "--quiet", "--initial-branch=main"],
        )
        .unwrap();
        std::fs::write(directory.path().join(".gitignore"), "state/\n").unwrap();
        git::commit_all(directory.path(), git::CommitPurpose::TestFixture).unwrap();
        for team in tasks::Team::ALL {
            for delivery in ["none", "artifact", "untracked", "code"] {
                let contract: TaskContract = serde_json::from_value(json!({
                    "id":"subject", "title":"Subject", "goal":"GOAL_SENTINEL preserve e\u{301} and 👩‍💻",
                    "kind":"analysis", "change_kind":if delivery == "untracked" {"artifact"} else {delivery},
                    "delivery":if delivery == "untracked" {json!("untracked")} else {json!(null)},
                    "outputs":if matches!(delivery, "artifact" | "untracked") {json!(["report.md"])} else {json!([])},
                    "acceptance_criteria":[{"id":"C1","text":"CRITERION_SENTINEL retains every qualifier"}],
                    "planning_inputs":["planning:REVIEW_ONLY_SENTINEL"],
                })).unwrap();
                let specs =
                    crate::lean::core::plan::helpers::finalize_team_plan(vec![contract], team);
                let tasks = core
                    .store
                    .add_plan(
                        &conversation,
                        &specs
                            .iter()
                            .map(|s| serde_json::to_value(s).unwrap())
                            .collect::<Vec<_>>(),
                    )
                    .unwrap();
                let task = tasks
                    .iter()
                    .find(|task| task.spec["id"] == "subject")
                    .unwrap();
                let contract: TaskContract = serde_json::from_value(task.spec.clone()).unwrap();
                for reviewer in [false, true] {
                    let role = format!(
                        "{}:{}",
                        if reviewer { "reviewer" } else { "worker" },
                        task.id
                    );
                    for start in [SessionStart::Initial, SessionStart::Resumed] {
                        let session = format!("{role}-{start:?}");
                        if start != SessionStart::Initial {
                            let previous = core
                                .store
                                .start_turn(&conversation, &role, "fixture", 0, Some(&task.plan_id))
                                .unwrap();
                            core.store.set_session(&previous.id, &session).unwrap();
                            core.store
                                .finish_turn(&previous.id, store::TurnStatus::Done, None)
                                .unwrap();
                        }
                        let turn = core
                            .store
                            .start_turn(&conversation, &role, "fixture", 0, Some(&task.plan_id))
                            .unwrap();
                        let project =
                            PathBuf::from(core.store.conversation(&conversation).unwrap().project);
                        let state = TurnState {
                            session_policy: SessionPolicy::TaskRound {
                                task: task.id.clone(),
                                round: task.round,
                            },
                            conversation: &conversation,
                            role: role.clone(),
                            profile: core
                                .config_snapshot()
                                .resolve(
                                    WorkKind::Analysis,
                                    if reviewer {
                                        RoleKind::Reviewer
                                    } else {
                                        RoleKind::Executor
                                    },
                                )
                                .map(ProfileChain::from),
                            cwd: project.clone(),
                            add_dirs: vec![],
                            provider: "fixture".into(),
                            resume: (start != SessionStart::Initial).then_some(session),
                            handoff: false,
                            replace_session: false,
                            inbox: vec![],
                            history_mail: Default::default(),
                            comments: vec![],
                            blocked: vec![],
                            upto_message: 0,
                            turn,
                        };
                        let spec = agent::Spec {
                            provider: crate::config::ProviderKind::Codex,
                            binary: "unused-preview".into(),
                            args: vec![],
                            model: None,
                            effort: None,
                            cwd: project.clone(),
                            runtime: core.state.clone(),
                            add_dirs: vec![],
                            resume: state.resume.clone(),
                        };
                        let preflight = super::super::check_retained_inputs(&core, &state);
                        if reviewer {
                            assert!(
                                preflight.is_err(),
                                "missing reviewer report must be reported"
                            );
                        } else {
                            assert!(
                                preflight.is_ok(),
                                "worker does not depend on planning reports"
                            );
                        }
                        let prompt = prepare_prompt(
                            &core,
                            &state,
                            &spec,
                            false,
                            &mut |session, _| {
                                assert_eq!(session.start, start);
                                Ok(if reviewer {
                                    tasks::reviewer_turn_prompt(tasks::ReviewerTurnPrompt {
                                        project: &project.to_string_lossy(),
                                        task: &contract,
                                        report: "RESULT_SENTINEL",
                                        changes: None,
                                        fresh: session.introduce(),
                                        upstream: "",
                                        earlier: &[],
                                        selected_risks: &crate::lean::risks::default_for_task(
                                            &contract,
                                        ),
                                    })
                                } else {
                                    tasks::worker_turn_prompt(
                                        &project.to_string_lossy(),
                                        &contract,
                                        None,
                                        "",
                                    )
                                })
                            },
                            &mut TurnInputs::default(),
                        )
                        .unwrap();
                        assert_eq!(
                            prompt.matches("GOAL_SENTINEL").count(),
                            1,
                            "{} {delivery} {start:?}",
                            team.name()
                        );
                        assert_eq!(prompt.matches("CRITERION_SENTINEL").count(), 1);
                        if reviewer {
                            assert!(prompt.contains("Required planning reports:"));
                            assert!(prompt.contains("planning:REVIEW_ONLY_SENTINEL"));
                        } else {
                            assert!(!prompt.contains("read_planning_result"), "{prompt}");
                            assert!(
                                !prompt.contains("planning:REVIEW_ONLY_SENTINEL"),
                                "{prompt}"
                            );
                        }
                        assert_eq!(prompt.matches("Inspect current files here").count(), 1);
                        assert!(!prompt.contains("Current runtime allocation"), "{prompt}");
                        assert!(
                            !prompt.contains("always allowed")
                                && !prompt.contains("full filesystem access")
                        );
                        assert!(
                            !prompt.contains("```json")
                                && !prompt.contains("antislop activate --binary")
                        );
                        for (id, text) in crate::lean::risks::default_for_task(&contract) {
                            if reviewer {
                                assert!(prompt.contains(&id) && prompt.contains(&text));
                            } else {
                                assert!(!prompt.contains(&text), "{prompt}");
                            }
                        }
                        let event = core
                            .store
                            .events_since(&conversation, 0, usize::MAX)
                            .unwrap()
                            .into_iter()
                            .rev()
                            .find(|event| event.kind == "prompt_sections")
                            .unwrap();
                        assert_eq!(event.payload["body_bytes"], prompt.len());
                        let total: u64 = event.payload["sections"]
                            .as_array()
                            .unwrap()
                            .iter()
                            .map(|part| part[1].as_u64().unwrap())
                            .sum();
                        assert_eq!(total, prompt.len() as u64);
                        core.store
                            .finish_turn(&state.turn.id, store::TurnStatus::Done, None)
                            .unwrap();
                    }
                }
            }
        }
    }

    fn boundary_fixture() -> (
        tempfile::TempDir,
        std::sync::Arc<Core>,
        String,
        store::Task,
        PathBuf,
    ) {
        let (directory, core, conversation) = crate::lean::agent_tools::tests::core();
        git::ok(
            directory.path(),
            &["init", "--quiet", "--initial-branch=main"],
        )
        .unwrap();
        std::fs::write(directory.path().join(".gitignore"), "state/\n").unwrap();
        git::commit_all(directory.path(), git::CommitPurpose::TestFixture).unwrap();
        let contract: TaskContract = serde_json::from_value(json!({
            "id":"boundary","title":"Boundary","goal":"Verify the read-only boundary",
            "kind":"analysis","change_kind":"none",
            "acceptance_criteria":[{"id":"C1","text":"The boundary holds"}],
        }))
        .unwrap();
        let specs = crate::lean::core::plan::helpers::finalize_team_plan(
            vec![contract],
            tasks::Team::SmallChange,
        );
        let tasks = core
            .store
            .add_plan(
                &conversation,
                &specs
                    .iter()
                    .map(|s| serde_json::to_value(s).unwrap())
                    .collect::<Vec<_>>(),
            )
            .unwrap();
        let task = tasks
            .iter()
            .find(|task| task.spec["id"] == "boundary")
            .unwrap()
            .clone();
        let project = PathBuf::from(core.store.conversation(&conversation).unwrap().project);
        (directory, core, conversation, task, project)
    }

    fn spec_at(project: &Path) -> agent::Spec {
        agent::Spec {
            provider: crate::config::ProviderKind::Codex,
            binary: "unused-preview".into(),
            args: vec![],
            model: None,
            effort: None,
            cwd: project.to_path_buf(),
            runtime: PathBuf::from("unused-runtime"),
            add_dirs: vec![],
            resume: None,
        }
    }

    #[test]
    fn plain_review_roles_receive_the_read_only_boundary_exactly_once() {
        let (_directory, core, conversation, task, project) = boundary_fixture();
        let spec = spec_at(&project);
        for role in [
            PLAN_REVIEWER.to_string(),
            AUDITOR.to_string(),
            "code-review:change".to_string(),
            format!("reviewer:{}", task.id),
        ] {
            for start in [SessionStart::Initial, SessionStart::Resumed] {
                let turn = core
                    .store
                    .start_turn(&conversation, &role, "fixture", 0, Some(&task.plan_id))
                    .unwrap();
                let state = TurnState {
                    session_policy: SessionPolicy::Role,
                    conversation: &conversation,
                    role: role.clone(),
                    profile: core
                        .config_snapshot()
                        .resolve(WorkKind::Analysis, RoleKind::Reviewer)
                        .map(ProfileChain::from),
                    cwd: project.clone(),
                    add_dirs: vec![],
                    provider: "fixture".into(),
                    resume: (start != SessionStart::Initial).then(|| format!("{role}-{start:?}")),
                    handoff: false,
                    replace_session: false,
                    inbox: vec![],
                    history_mail: Default::default(),
                    comments: vec![],
                    blocked: vec![],
                    upto_message: 0,
                    turn,
                };
                // The reviewing roles carry their boundary the way production
                // renders it: the auditor's self-contained boundary and
                // code-review inside their Assignment templates, the section
                // carriers in the `Review only` section.
                let contract: TaskContract = serde_json::from_value(task.spec.clone()).unwrap();
                let prompt = prepare_prompt(
                    &core,
                    &state,
                    &spec,
                    false,
                    &mut |_, _| {
                        Ok(match role.as_str() {
                            AUDITOR => tasks::audit_prompt("project", "request", "results"),
                            _ if role.starts_with("code-review:") => tasks::code_review_prompt(
                                "project",
                                &contract,
                                "base",
                                None,
                                &[],
                                &default_for_task(&contract),
                            ),
                            _ => "ASSIGNMENT".into(),
                        })
                    },
                    &mut TurnInputs::default(),
                )
                .unwrap();
                // The auditor (P26) carries its own read-only sentence once;
                // every other listed role carries the shared boundary once.
                let boundary = if role == AUDITOR {
                    "do not modify, create, delete, or commit project files"
                } else {
                    tasks::READ_ONLY_REVIEW
                };
                assert_eq!(
                    prompt.matches(boundary).count(),
                    1,
                    "{role} {start:?}: {prompt}"
                );
                if role == AUDITOR {
                    assert!(
                        !prompt.contains(tasks::READ_ONLY_REVIEW),
                        "{role}: {prompt}"
                    );
                }
                if matches!(role.as_str(), PLAN_REVIEWER) || role.starts_with("reviewer:") {
                    assert!(
                        prompt.contains(&format!(
                            "## {}\n\n{}",
                            prompts::REVIEW_ONLY_LABEL,
                            tasks::READ_ONLY_REVIEW
                        )),
                        "{role}: {prompt}"
                    );
                } else {
                    assert!(assignment_states_read_only(&role), "{role}");
                    assert!(!prompt.contains("## Review only"), "{role}");
                }
                for excluded in ["Task role:", "Session: ", "Continuation: "] {
                    assert!(!prompt.contains(excluded), "{role}: {excluded}");
                }
                let event = core
                    .store
                    .events_since(&conversation, 0, usize::MAX)
                    .unwrap()
                    .into_iter()
                    .rev()
                    .find(|event| event.kind == "prompt_sections")
                    .unwrap();
                assert_eq!(event.payload["body_bytes"], prompt.len());
                let total: u64 = event.payload["sections"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|part| part[1].as_u64().unwrap())
                    .sum();
                assert_eq!(total, prompt.len() as u64);
                core.store
                    .finish_turn(&state.turn.id, store::TurnStatus::Done, None)
                    .unwrap();
            }
        }
    }

    #[test]
    fn activation_guidance_interpolates_runtime_flags_only_for_workers() {
        let (_directory, core, conversation) = crate::lean::agent_tools::tests::core();
        let tasks = core
            .store
            .add_plan(
                &conversation,
                &[json!({"id":"activate","title":"Activate","goal":"Activate the successor build with antislop activate",
                    "kind":"analysis","change_kind":"none",
                    "acceptance_criteria":[{"id":"C1","text":"The task goal is verified"}]})],
            )
            .unwrap();
        let task = &tasks[0];
        let spec = agent::Spec {
            provider: crate::config::ProviderKind::Codex,
            binary: "unused-preview".into(),
            args: vec![],
            model: None,
            effort: None,
            cwd: PathBuf::from(core.store.conversation(&conversation).unwrap().project),
            runtime: core.state.clone(),
            add_dirs: vec![],
            resume: None,
        };
        let expected = format!(
            "`antislop activate --binary FILE --conversation {conversation} --task {} --config CONFIG --state {}`",
            task.id,
            core.state.display()
        );
        for reviewer in [false, true] {
            let role = format!(
                "{}:{}",
                if reviewer { "reviewer" } else { "worker" },
                task.id
            );
            let turn = core
                .store
                .start_turn(&conversation, &role, "fixture", 0, Some(&task.plan_id))
                .unwrap();
            let state = TurnState {
                session_policy: SessionPolicy::TaskRound {
                    task: task.id.clone(),
                    round: task.round,
                },
                conversation: &conversation,
                role: role.clone(),
                profile: core
                    .config_snapshot()
                    .resolve(
                        WorkKind::Analysis,
                        if reviewer {
                            RoleKind::Reviewer
                        } else {
                            RoleKind::Executor
                        },
                    )
                    .map(ProfileChain::from),
                cwd: spec.cwd.clone(),
                add_dirs: vec![],
                provider: "fixture".into(),
                resume: None,
                handoff: false,
                replace_session: false,
                inbox: vec![],
                history_mail: Default::default(),
                comments: vec![],
                blocked: vec![],
                upto_message: 0,
                turn,
            };
            let contract: TaskContract = serde_json::from_value(task.spec.clone()).unwrap();
            let prompt = prepare_prompt(
                &core,
                &state,
                &spec,
                false,
                &mut |_, _| Ok("ASSIGNMENT".into()),
                &mut TurnInputs::default(),
            )
            .unwrap();
            if reviewer {
                assert!(
                    !prompt.contains("antislop activate"),
                    "the reviewer never activates the build: {prompt}"
                );
            } else {
                assert!(prompt.contains(&expected), "{prompt}");
                assert!(!prompt.contains("--conversation CONVERSATION"), "{prompt}");
            }
            let _ = &contract;
            core.store
                .finish_turn(&state.turn.id, store::TurnStatus::Done, None)
                .unwrap();
        }
    }

    #[test]
    fn restarted_session_receives_the_restart_notice_instead_of_a_full_repaste() {
        let (_directory, core, conversation, task, project) = boundary_fixture();
        let role = format!("worker:{}", task.id);
        let previous = core
            .store
            .start_turn(&conversation, &role, "fixture", 0, Some(&task.plan_id))
            .unwrap();
        core.store.set_session(&previous.id, "old-session").unwrap();
        core.store
            .finish_turn(&previous.id, store::TurnStatus::Done, None)
            .unwrap();
        core.store
            .db()
            .execute(
                "UPDATE turns SET started_ms=?1 WHERE id=?2",
                rusqlite::params![core.opened_ms - 1, previous.id],
            )
            .unwrap();
        let turn = core
            .store
            .start_turn(&conversation, &role, "fixture", 0, Some(&task.plan_id))
            .unwrap();
        let state = TurnState {
            session_policy: SessionPolicy::Role,
            conversation: &conversation,
            role: role.clone(),
            profile: core
                .config_snapshot()
                .resolve(WorkKind::Analysis, RoleKind::Executor)
                .map(ProfileChain::from),
            cwd: project.clone(),
            add_dirs: vec![],
            provider: "fixture".into(),
            resume: Some("old-session".into()),
            handoff: false,
            replace_session: false,
            inbox: vec![],
            history_mail: Default::default(),
            comments: vec![],
            blocked: vec![],
            upto_message: 0,
            turn,
        };
        let mut spec = spec_at(&project);
        spec.runtime = core.state.clone();
        spec.resume = Some("old-session".into());
        let prompt = prepare_prompt(
            &core,
            &state,
            &spec,
            false,
            &mut |session, _| {
                assert!(session.restarted);
                assert!(!session.introduce());
                Ok("ASSIGNMENT".into())
            },
            &mut TurnInputs::default(),
        )
        .unwrap();
        assert!(
            prompt.contains(prompts::ORCHESTRATOR_RESTART_GUIDANCE),
            "{prompt}"
        );
        assert!(!prompt.contains("Task role:"), "{prompt}");
        core.store
            .finish_turn(&state.turn.id, store::TurnStatus::Done, None)
            .unwrap();
    }

    fn state_for<'a>(core: &Core, conversation: &'a str, role: &str, cwd: &Path) -> TurnState<'a> {
        let turn = core
            .store
            .start_turn(conversation, role, "fixture", 0, None)
            .unwrap();
        TurnState {
            session_policy: SessionPolicy::Role,
            conversation,
            role: role.into(),
            profile: core
                .config_snapshot()
                .resolve(WorkKind::Analysis, RoleKind::Executor)
                .map(ProfileChain::from),
            cwd: cwd.into(),
            add_dirs: vec![],
            provider: "fixture".into(),
            resume: None,
            handoff: false,
            replace_session: false,
            inbox: vec![],
            history_mail: Default::default(),
            comments: vec![],
            blocked: vec![],
            upto_message: 0,
            turn,
        }
    }

    #[test]
    fn the_same_closure_rebuilds_complete_prompts_with_fresh_inputs() {
        let (_directory, core, conversation, task, project) = boundary_fixture();
        let large = "LARGE_SENTINEL é👩‍💻 ".repeat(600);
        let mut contract: TaskContract = serde_json::from_value(task.spec.clone()).unwrap();
        contract.goal = large.clone();
        for text in [large.as_str(), "LAST_MESSAGE_SENTINEL"] {
            core.store.add_message(&conversation, "user", text).unwrap();
        }
        let messages = core.store.messages_by(&conversation, "user", 0).unwrap();
        let project_text = project.to_string_lossy();
        let risks = default_for_task(&contract);
        let report = tasks::ReviewReport::Text("REPORT_SENTINEL");
        let worker = |_, inputs: &mut TurnInputs| {
            let spec = inputs.task_contract(&contract, ReadFor::Work);
            Ok(tasks::worker_turn_prompt(&project_text, &spec, None, ""))
        };
        let reviewer = |_, inputs: &mut TurnInputs| {
            Ok(tasks::reviewer_result_prompt(
                &project_text,
                &contract,
                report.clone(),
                None,
                true,
                "",
                &[],
                "",
                inputs,
                &risks,
            ))
        };
        let orchestrator = |session: SessionContext, inputs: &mut TurnInputs| {
            Ok(orchestrator_prompt(
                &project,
                session.introduce(),
                &messages,
                inputs,
            ))
        };
        type Prompt<'a> = &'a dyn Fn(SessionContext, &mut TurnInputs) -> Result<String>;
        let roles: [(String, Prompt<'_>, &str); 3] = [
            (
                format!("worker:{}", task.id),
                &worker,
                prompts::WORKER_READ_ONLY_CLOSING,
            ),
            (
                format!("reviewer:{}", task.id),
                &reviewer,
                "REPORT_SENTINEL",
            ),
            (ORCHESTRATOR.into(), &orchestrator, "LAST_MESSAGE_SENTINEL"),
        ];
        for (role, mut prompt, marker) in roles {
            let state = state_for(&core, &conversation, &role, &project);
            let mut build = || {
                let mut inputs = TurnInputs::default();
                let spec = spec_at(&project);
                let text =
                    prepare_prompt(&core, &state, &spec, false, &mut prompt, &mut inputs).unwrap();
                let index = inputs.read("turn", &json!({})).unwrap();
                let first = inputs.read("turn", &json!({"input":"input-1"})).unwrap();
                (text, index, first)
            };
            let first = build();
            assert_eq!(first, build(), "{role}");
            assert!(first.0.contains(marker), "{role}: {}", first.0);
            assert!(first.0.contains("input-1"), "{role}: {}", first.0);
            assert!(
                first.2["text"].as_str().unwrap().contains("LARGE_SENTINEL"),
                "{role}"
            );
            core.store
                .finish_turn(&state.turn.id, store::TurnStatus::Done, None)
                .unwrap();
        }
    }

    #[test]
    fn only_a_switched_session_is_told_the_previous_agent_was_cut_off() {
        let (_directory, core, conversation, _task, project) = boundary_fixture();
        let state = state_for(&core, &conversation, PLAN_REVIEWER, &project);
        let spec = spec_at(&project);
        let build = |switched| {
            prepare_prompt(
                &core,
                &state,
                &spec,
                switched,
                &mut |session, _| {
                    assert_eq!(session.switched, switched);
                    Ok("ASSIGNMENT".into())
                },
                &mut TurnInputs::default(),
            )
            .unwrap()
        };
        let section = format!(
            "## {}\n\n{}\n\n",
            prompts::PROVIDER_SWITCH_LABEL,
            prompts::PROVIDER_SWITCH_GUIDANCE
        );
        let usual = build(false);
        assert!(
            !usual.contains(prompts::PROVIDER_SWITCH_GUIDANCE),
            "{usual}"
        );
        let switched = build(true);
        assert_eq!(switched.matches(&section).count(), 1, "{switched}");
        assert_eq!(switched.replace(&section, ""), usual);
    }
}
