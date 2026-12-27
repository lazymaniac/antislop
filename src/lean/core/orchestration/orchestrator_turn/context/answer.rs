use super::*;
use crate::lean::turn_result::TurnResult;

pub(super) fn finish(
    core: &Arc<Core>,
    context: &OrchestrationContext<'_>,
    answer: &str,
    cancel: &AtomicBool,
) -> Result<()> {
    let result = TurnResult::decode(answer);
    let conversation = context.conversation;
    let text = result.text();
    if let TurnResult::Report { audit_response, .. } = &result
        && let Some(report) = &context.plan_report
    {
        if let Err(error) =
            core.validate_audit_reply(conversation, Some(report), audit_response.as_ref())
        {
            core.notice(conversation, &format!("The audit remains open. {error}"));
            return Ok(());
        }
        let turn = core
            .store
            .last_turn(conversation, &context.role)?
            .ok_or_else(|| crate::invalid("the plan report reply has no orchestrator turn"))?;
        core.emit_comment_reply(
            conversation,
            &context.request.full.comments.comments,
            &result,
        )?;
        core.store.reply_to_plan_report(
            conversation,
            &turn.id,
            &report.handoff,
            &text,
            audit_response.as_ref(),
        )?;
        return Ok(());
    }

    // Recorded atomically by the tool; nothing is published or finalized.
    if matches!(result, TurnResult::Reframing { .. }) {
        return Ok(());
    }
    core.emit_comment_reply(
        conversation,
        &context.request.full.comments.comments,
        &result,
    )?;
    match result {
        TurnResult::Question { question } if context.interviewing => {
            let asked = match context.recovered {
                Some(turn) => {
                    core.store
                        .recorded_since_settling(turn, "interview_question", None)?
                }
                None => false,
            };
            if !asked {
                core.store.ask_interview_question(conversation, &question)?;
            }
        }
        TurnResult::Question { question } => {
            core.store.ask_user_decision(conversation, &question)?
        }
        TurnResult::Requirements {
            markdown,
            title,
            branch,
        } if context.interviewing => {
            core.store.interview_summary_with_title(
                conversation,
                &markdown,
                &title,
                context.upto,
            )?;
            start_session_branch(core, context, &branch)?;
        }
        TurnResult::Plan { .. } => {
            return Err(crate::invalid("only the Planner can submit a plan"));
        }
        _ => {}
    }
    core.store.add_message(conversation, ORCHESTRATOR, &text)?;
    if context.interviewing
        && let Some(turn) = core.store.last_turn(conversation, ORCHESTRATOR)?
    {
        core.complete_reframing_handoff(conversation, &turn.id)?;
    }
    finish_interview(core, context, cancel)?;
    Ok(())
}

/// Without Git there is no branch, so no name is kept for one.
fn start_session_branch(
    core: &Core,
    context: &OrchestrationContext<'_>,
    branch: &str,
) -> Result<()> {
    if !git::is_repository(&context.project) {
        return Ok(());
    }
    if !branch.is_empty() {
        core.store
            .set_session_branch_name(context.conversation, branch)?;
    }
    core.create_session_branch(context.conversation, &context.project)?;
    Ok(())
}

fn finish_interview(
    core: &Core,
    context: &OrchestrationContext<'_>,
    cancel: &AtomicBool,
) -> Result<()> {
    if context.interviewing && !cancel.load(Ordering::SeqCst) {
        core.store.finish_interview(context.conversation)?;
    }
    Ok(())
}

#[cfg(test)]
#[path = "answer/no_git_tests.rs"]
mod no_git_tests;
#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::Value;

    fn with_final_report(
        approved: bool,
        code_review: bool,
        test: impl FnOnce(&Arc<Core>, &str, &str, u64, u64),
    ) {
        let directory = tempfile::tempdir().unwrap();
        let config = Config::from_toml(include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/examples/antislop.toml"
        )))
        .unwrap();
        let core = Core::open(&directory.path().join("state"), config).unwrap();
        let conversation = core.store.create_conversation("fixture").unwrap().id;
        let tasks = core
            .store
            .add_plan(
                &conversation,
                &[json!({
                    "id":"implementation","title":"Implementation","goal":"Deliver the request",
                    "change_kind":"code","kind":"implementation",
                    "acceptance_criteria":[{"id":"C1","text":"The task goal is verified"}],
                })],
            )
            .unwrap();
        let plan = &tasks[0].plan_id;
        core.store
            .db()
            .execute(
                "UPDATE session_workflow SET phase='implementation' WHERE conversation_id=?1",
                [&conversation],
            )
            .unwrap();
        let audit = core
            .store
            .append_event(
                &conversation,
                None,
                Some(plan),
                "audit",
                &json!({
                    "approved":approved,"code_review":code_review,
                    "findings":[{"issue":"Missing test evidence"},{"issue":"Missing outcome"}],
                    "report":"Independent report",
                }),
            )
            .unwrap();
        core.store
            .publish_plan_report(&conversation, plan, "Task results", Some(audit))
            .unwrap();
        let message = core.store.messages_by(&conversation, RUNTIME, 0).unwrap()[0].seq;
        test(&core, &conversation, plan, audit, message);
    }

    #[test]
    fn rejects_incomplete_dispositions_in_the_same_turn_and_checks_each_forwarded_finding() {
        with_final_report(false, false, |core, conversation, plan, audit, message| {
            let turn = core
                .store
                .start_turn(conversation, ORCHESTRATOR, "fixture", message, Some(plan))
                .unwrap();
            let call = |tool, args: Value| {
                core.agent_tool(conversation, ORCHESTRATOR, &turn.id, tool, &args)
            };
            let reference = format!("audit:{audit}");
            assert!(
                call("finish_turn", json!({"text":"Zakończono"}))
                    .unwrap_err()
                    .to_string()
                    .contains("audit_response")
            );
            assert!(
                call(
                    "request_replan",
                    json!({"reason":"x","audit_ref":"audit:999","finding_ids":[1]})
                )
                .is_err()
            );
            assert!(
                call(
                    "request_replan",
                    json!({"reason":"x","audit_ref":reference,"finding_ids":[3]})
                )
                .is_err()
            );
            assert_eq!(call("request_replan", json!({
                "reason":"Collect missing test evidence","audit_ref":reference,"finding_ids":[1]
            })).unwrap()["state"], "requested");
            let reply = |status| {
                json!({"text":"Brakuje dwóch dowodów.","audit_response":{
                    "audit_ref":reference, "findings":[
                        {"id":1,"status":"forwarded","reason":"Planner zbierze dowody."},
                        {"id":2,"status":status,"reason":"Brakuje wyniku pomiaru."}
                    ]
                }})
            };
            assert!(
                call("finish_turn", reply("forwarded"))
                    .unwrap_err()
                    .to_string()
                    .contains("finding 2")
            );
            let receipt = call("finish_turn", reply("blocked")).unwrap();
            let result: TurnResult = serde_json::from_value(receipt["result"].clone()).unwrap();
            let context = prepare(core, conversation, message, None).unwrap();
            finish(
                core,
                &context,
                &result.encode().unwrap(),
                &AtomicBool::new(false),
            )
            .unwrap();
            assert_eq!(
                core.store
                    .audit_reply_received(conversation, plan, audit)
                    .unwrap(),
                Some(true)
            );
            assert_eq!(
                core.store
                    .messages_by(conversation, ORCHESTRATOR, 0)
                    .unwrap()[0]
                    .text,
                "Brakuje dwóch dowodów."
            );
            assert!(!core.final_audit_current(conversation, plan).unwrap());
        });
    }

    #[test]
    fn a_question_keeps_the_bound_audit_pending_and_a_later_unpublished_audit_does_not_replace_it()
    {
        with_final_report(false, false, |core, conversation, plan, audit, message| {
            let turn = core
                .store
                .start_turn(conversation, ORCHESTRATOR, "fixture", message, Some(plan))
                .unwrap();
            let newer = core
                .store
                .append_event(
                    conversation,
                    None,
                    Some(plan),
                    "audit",
                    &json!({"approved":true}),
                )
                .unwrap();
            assert_ne!(audit, newer);
            assert_eq!(
                core.store
                    .audit_reply_received(conversation, plan, newer)
                    .unwrap(),
                Some(false)
            );
            assert_eq!(
                core.plan_report_for_turn(conversation, &turn.id)
                    .unwrap()
                    .unwrap()
                    .handoff
                    .audit,
                Some(audit)
            );
            let question = core
                .agent_tool(
                    conversation,
                    ORCHESTRATOR,
                    &turn.id,
                    "ask_user",
                    &json!({
                        "context":"The audit needs a decision.",
                        "question":"Which outcome is required?",
                        "options":[{"label":"A"},{"label":"B"}]
                    }),
                )
                .unwrap();
            let result: TurnResult = serde_json::from_value(question["result"].clone()).unwrap();
            let context = prepare(core, conversation, message, None).unwrap();
            finish(
                core,
                &context,
                &result.encode().unwrap(),
                &AtomicBool::new(false),
            )
            .unwrap();
            assert!(
                core.store
                    .open_user_decision(conversation)
                    .unwrap()
                    .is_some_and(|question| question.is_some())
            );
            assert_eq!(
                core.store
                    .audit_reply_received(conversation, plan, audit)
                    .unwrap(),
                Some(false)
            );
            assert_eq!(
                core.pending_plan_report(conversation, message, Some(plan))
                    .unwrap()
                    .unwrap()
                    .handoff
                    .audit,
                Some(audit)
            );
        });
    }

    #[test]
    fn an_approved_code_review_can_report_defects_without_remediation() {
        with_final_report(true, true, |core, conversation, plan, audit, message| {
            let turn = core
                .store
                .start_turn(conversation, ORCHESTRATOR, "fixture", message, Some(plan))
                .unwrap();
            let receipt = core
                .agent_tool(
                    conversation,
                    ORCHESTRATOR,
                    &turn.id,
                    "finish_turn",
                    &json!({
                        "text":"Review wykazało dwa problemy."
                    }),
                )
                .unwrap();
            let result: TurnResult = serde_json::from_value(receipt["result"].clone()).unwrap();
            let context = prepare(core, conversation, message, None).unwrap();
            let prompt = super::super::render_prompt(
                core,
                &context,
                crate::lean::prompt_context::SessionContext {
                    start: crate::lean::prompt_context::SessionStart::Resumed,
                    restarted: false,
                    switched: false,
                },
                &mut Default::default(),
                false,
            )
            .unwrap();
            assert!(prompt.contains("Read the final auditor report with read_audit"));
            assert!(!prompt.contains("Use reported"));
            finish(
                core,
                &context,
                &result.encode().unwrap(),
                &AtomicBool::new(false),
            )
            .unwrap();
            assert_eq!(
                core.store
                    .audit_reply_received(conversation, plan, audit)
                    .unwrap(),
                Some(true)
            );
            assert!(
                core.store
                    .messages_by(conversation, REPLAN, 0)
                    .unwrap()
                    .is_empty()
            );
        });
    }
}
