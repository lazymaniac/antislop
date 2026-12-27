use super::super::reviewer_setup;
use crate::lean::*;

pub(super) struct ReviewRound<'a> {
    pub core: &'a Arc<Core>,
    pub conversation: &'a str,
    pub task: &'a mut Task,
    pub cancel: &'a AtomicBool,
    pub spec: &'a TaskContract,
    pub workdir: &'a Path,
    pub add_dirs: &'a [PathBuf],
    pub upstream: &'a str,
    pub reviewer: &'a str,
    pub round: u32,
    pub findings: &'a [serde_json::Value],
    pub report: &'a str,
    pub changes: Option<&'a str>,
    pub committed: Option<store::TaskTurnResult>,
    pub recovery_origin: Option<String>,
}

struct ReviewTurn<'a> {
    core: &'a Core,
    cancel: &'a AtomicBool,
    setup: TurnSetup<'a>,
    reviewdir: &'a Path,
    spec: &'a TaskContract,
    report: tasks::ReviewReport<'a>,
    changes: Option<&'a str>,
    /// A new round states the whole contract and the review rules again, even
    /// in a session that continues: the CLI may have compacted its history.
    new_round: bool,
    upstream: &'a str,
    findings: &'a [serde_json::Value],
    user_checks: String,
    selected_risks: Vec<(String, String)>,
}

pub(super) struct VerdictSave<'a> {
    pub core: &'a Core,
    pub task: &'a mut Task,
    pub spec: &'a TaskContract,
    pub verdict: Verdict,
    pub report: &'a str,
    pub changes: Option<&'a str>,
    pub summary_effect: Option<(String, bool)>,
    pub repairs: u64,
    pub selected_risks: Vec<(String, String)>,
}

pub(super) struct CompletedReview {
    pub verdict: Verdict,
    pub selected_risks: Vec<(String, String)>,
}

pub(super) fn run(mut input: ReviewRound<'_>) -> Result<Option<CompletedReview>> {
    // Pin (or reuse) this generation's selection before the reviewer
    // launches, from the active project Config on first registration.
    let selected_risks = input.core.pin_review_risks(input.task, input.spec)?;
    let answer = request_review(&mut input, &selected_risks)?;
    let Some(answer) = answer else {
        input
            .core
            .stop_task(input.conversation, input.task, input.reviewer, input.cancel)?;
        return Ok(None);
    };
    let verdict = parse_verdict(
        input.core,
        input.conversation,
        input.task,
        answer,
        input.report,
    )?;
    Ok(verdict.map(|verdict| CompletedReview {
        verdict,
        selected_risks,
    }))
}

fn request_review(
    input: &mut ReviewRound<'_>,
    selected_risks: &[(String, String)],
) -> Result<Option<String>> {
    if let Some(committed) = input.committed.take() {
        input
            .core
            .store
            .complete_committed_turn(&committed.turn_id, true)?;
        input
            .core
            .set_status(input.conversation, input.task, status::REVIEWING)?;
        return Ok(Some(committed.result));
    }
    input
        .core
        .set_status(input.conversation, input.task, status::REVIEWING)?;
    let setup = reviewer_setup::build(
        input.conversation,
        input.task,
        input.reviewer.to_owned(),
        input
            .core
            .config_snapshot()
            .resolve_chain(input.spec.kind, RoleKind::Reviewer),
        input.workdir,
        input.add_dirs.to_vec(),
        input.recovery_origin.take(),
    );
    let checks = input
        .core
        .check_comments(input.conversation, &input.task.plan_id, &input.spec.id);
    let new_round = input.round == 1
        || !input
            .core
            .has_round_turn(input.conversation, input.reviewer, input.task)?;
    run_review_turn(ReviewTurn {
        core: input.core,
        cancel: input.cancel,
        setup,
        reviewdir: input.workdir,
        spec: input.spec,
        report: tasks::ReviewReport::for_task(
            &input.core.store,
            input.task,
            input.spec,
            input.report,
        ),
        changes: input.changes,
        new_round,
        upstream: input.upstream,
        findings: input.findings,
        user_checks: checks,
        selected_risks: selected_risks.to_vec(),
    })
}

fn run_review_turn(input: ReviewTurn<'_>) -> Result<Option<String>> {
    input
        .core
        .turn(input.setup, input.cancel, |session, inputs| {
            let first = session.introduce();
            Ok(tasks::reviewer_result_prompt(
                &input.reviewdir.to_string_lossy(),
                input.spec,
                input.report.clone(),
                input.changes,
                first || input.new_round,
                input.upstream,
                input.findings,
                &input.user_checks,
                inputs,
                &input.selected_risks,
            ))
        })
}

pub(super) fn parse_verdict(
    core: &Core,
    conversation: &str,
    task: &mut Task,
    answer: String,
    report: &str,
) -> Result<Option<Verdict>> {
    let completion: turn_result::TurnResult = serde_json::from_str(&answer)?;
    match completion {
        turn_result::TurnResult::Review { verdict, .. } => Ok(Some(verdict)),
        turn_result::TurnResult::NeedsInput {
            request,
            checkpoint,
        } => {
            task.report = Some(format!("{report}\n{checkpoint}"));
            core.wait_for_question(conversation, task, &request, true)?;
            Ok(None)
        }
        _ => Err(Error::Invalid("reviewer did not submit a review".into())),
    }
}

/// Stores the checks a complete verdict reports, in obligation order.
pub(super) fn record_checks(
    core: &Core,
    conversation: &str,
    task: &Task,
    spec: &TaskContract,
    verdict: &Verdict,
    selected_risks: &[(String, String)],
) -> Result<()> {
    if core.fenced() {
        return Ok(());
    }
    let updates: Vec<_> = tasks::review_obligations(spec, selected_risks)
        .iter()
        .filter_map(|(id, _)| check_update(verdict, id))
        .collect();
    core.store.set_verdict_checks(conversation, task, &updates)
}

fn check_update(verdict: &Verdict, id: &str) -> Option<tasks::CheckUpdate> {
    let entry = verdict.coverage.get(id)?;
    let status = entry["status"]
        .as_str()
        .map(str::to_ascii_lowercase)
        .filter(|s| matches!(s.as_str(), "ok" | "issue" | "blocked" | "n/a"));
    let note = tasks::bound(
        entry["note"].as_str().unwrap_or_default(),
        tasks::DETAIL_LIMIT,
    );
    Some(tasks::CheckUpdate {
        id: id.to_owned(),
        status,
        note,
    })
}

pub(super) fn save_verdict(mut input: VerdictSave<'_>) -> Result<()> {
    if input.core.fenced() {
        return Ok(());
    }
    stamp_verdict(input.task, &mut input.verdict);
    input.task.verdict = Some(serde_json::to_value(&input.verdict)?);
    set_feedback(&mut input);
    if input.spec.kind == WorkKind::Options && input.verdict.approved {
        let result = input.core.store.completed_task_output(input.task)?;
        let selection: turn_result::Selection =
            serde_json::from_value(result["selection"].clone())?;
        let chosen = selection.chosen().ok_or_else(|| {
            Error::Invalid("options completion has no selected alternative".into())
        })?;
        input.task.feedback.as_mut().expect("round feedback")["selection"] = json!({
            "selected":tasks::bound(&selection.selected, tasks::DETAIL_LIMIT),
            "user_summary":tasks::bound(&selection.user_summary, tasks::DETAIL_LIMIT),
            "approach":tasks::bound(&chosen.approach, tasks::DETAIL_LIMIT),
            "tradeoffs":tasks::bound(&chosen.tradeoffs, tasks::DETAIL_LIMIT),
            "rationale":tasks::bound(&selection.rationale, tasks::DETAIL_LIMIT)
        });
    }
    input.core.store.update_task(input.task)?;
    Ok(())
}

fn stamp_verdict(task: &Task, verdict: &mut Verdict) {
    let mut value = serde_json::to_value(&*verdict).expect("verdict serializes");
    if let Some(object) = value.as_object_mut() {
        object.insert("round".into(), json!(task.round));
        if let Some(result) = &task.result {
            object.insert("result".into(), json!(result));
        }
    }
    *verdict = serde_json::from_value(value).expect("stamped verdict deserializes");
}

fn set_feedback(input: &mut VerdictSave<'_>) {
    let VerdictSave {
        task,
        spec,
        verdict,
        report,
        changes,
        summary_effect,
        repairs,
        selected_risks,
        ..
    } = input;
    let obligations = tasks::review_obligations(spec, selected_risks);
    let effect = summary_effect
        .take()
        .or_else(|| changes.map(|change| (change.to_owned(), false)))
        .or_else(|| (!spec.change_kind.has_delivery()).then(|| tasks::report_effect(report)));
    let (effect, effect_cut) = tasks::effect_keys(&effect);
    let carried = task
        .feedback
        .as_ref()
        .and_then(|f| f["carried_from"].as_str())
        .map(str::to_owned);
    task.feedback = Some(
        json!({"round":task.round,"effect":effect,"effect_cut":effect_cut,
        "coverage":tasks::coverage(verdict, &obligations)}),
    );
    if let Some(source) = carried {
        task.feedback.as_mut().unwrap()["carried_from"] = source.into();
    }
    if *repairs > 0 {
        task.feedback.as_mut().expect("round feedback")["integration_repairs"] = json!(*repairs);
    }
}
