use super::*;
use crate::lean::core::task::feedback_helpers::land_applied;
use std::collections::BTreeSet;

pub(super) fn apply(core: &Arc<Core>, work: &mut RecoveryWork) -> Result<()> {
    require(
        work.task
            .verdict
            .as_ref()
            .is_some_and(|v| v["approved"] == true),
        "independent review must approve the current result before integration",
    )?;
    let manual = manual_snapshot_current(work);
    let (base, change) = integration_commits(work)?;
    let project = if manual || work.spec.delivery == Some(tasks::DeliveryMode::Untracked) {
        work.project.clone()
    } else {
        core.session_worktree(&work.req.conversation, &work.project)?
    };
    let changed = git::changed_files(&project, &base, &change)?;
    let commit = if manual {
        integrate_manual_snapshot(work, &change, &changed)?
    } else {
        validate_consent(work, &changed)?;
        require_untracked_consent(work, &changed)?;
        work.spec.validate_change_paths(&changed)?;
        let commit = integrate_changes(core, work, &project, &base, &change)?;
        work.task.status = status::APPROVED.into();
        if let Some(files) = work.req.consent_files.take() {
            work.integrated_files = files;
            mark_remaining_changes(work, &project, &change, &changed)?;
        } else {
            work.integrated_files = changed;
        }
        commit
    };
    let notice = finish_integration(core, work, commit.as_deref(), manual)?;
    if !manual || work.task.status == status::APPROVED {
        core.queue_worktree_cleanup(&work.task.id);
    }
    work.notice = notice;
    Ok(())
}

fn manual_snapshot_current(work: &RecoveryWork) -> bool {
    let Some(result) = work.task.result.as_deref() else {
        return false;
    };
    work.task.feedback.as_ref().is_some_and(|feedback| {
        feedback["manual_snapshot"]["result"] == result
            && feedback["manual_snapshot"]["round"] == work.task.round
            && work.task.verdict.as_ref().is_some_and(|verdict| {
                verdict["result"] == result && verdict["round"] == work.task.round
            })
    })
}

fn integrate_manual_snapshot(
    work: &mut RecoveryWork,
    result: &str,
    changed: &[String],
) -> Result<Option<String>> {
    let consent = work
        .req
        .consent_files
        .as_deref()
        .ok_or_else(|| Error::Invalid("explicit file consent is required".into()))?;
    require(!consent.is_empty(), "choose at least one file to integrate")?;
    require(
        consent.iter().collect::<BTreeSet<_>>().len() == consent.len(),
        "file consent contains duplicate paths",
    )?;
    validate_consent(work, changed)?;
    work.spec.validate_change_paths(changed)?;
    require_untracked_consent(work, changed)?;

    // A manual recovery snapshot describes edits already in the project's
    // working tree. Confirm each authorized path still has the reviewed tree
    // entry, then commit those paths in place; applying the snapshot as a Git
    // change would replay the same edits and could overwrite newer user work.
    let mut completed = work
        .task
        .feedback
        .as_ref()
        .and_then(|feedback| feedback["manual_snapshot"]["integrated_files"].as_array())
        .map(|files| {
            files
                .iter()
                .filter_map(|file| file.as_str().map(str::to_owned))
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    for file in consent {
        if !completed.contains(file) {
            completed.push(file.clone());
        }
    }
    require(
        keeps_content(&work.project, result, &completed)?,
        CHANGED_AFTER_REVIEW,
    )?;
    let commit = if work.config.policy.local_commits {
        Some(git::commit_paths(
            &work.project,
            consent,
            git::CommitPurpose::ManualRecovery,
        )?)
    } else {
        None
    };
    if let Some(feedback) = work.task.feedback.as_mut()
        && let Some(manual) = feedback["manual_snapshot"].as_object_mut()
    {
        manual.insert("integrated_files".into(), json!(completed));
    }
    work.integrated_files = consent.to_vec();
    work.task.status = if changed.iter().all(|file| completed.contains(file)) {
        status::APPROVED
    } else {
        status::NEEDS_USER
    }
    .into();
    Ok(commit)
}

fn finish_integration(
    core: &Arc<Core>,
    work: &mut RecoveryWork,
    commit: Option<&str>,
    manual: bool,
) -> Result<String> {
    let graph = core.locks.graph();
    let integration = core.locks.integration();
    super::ensure_current(core, work)?;
    let manual_notice = manual.then(|| match commit {
        Some(id) => format!("integrated selected manual files as {id}"),
        None => "selected manual files remain applied in the project working tree".into(),
    });
    let notice = land_applied(
        &mut work.task,
        "recovery",
        commit,
        &work.integrated_files,
        manual_notice,
    );
    note(&mut work.task, &notice);
    core.publish_task(&work.req.conversation, &work.task, None)?;
    integration_event(core, work, &notice)?;
    if work.task.status == status::APPROVED {
        core.unblock_dependent_tasks(&work.req.conversation, &work.req.plan, &work.task.id)?;
    }
    drop(integration);
    drop(graph);
    core.maybe_continue_plan(&work.req.conversation, &work.req.plan)?;
    Ok(notice)
}

fn integration_commits(work: &RecoveryWork) -> Result<(String, String)> {
    let change = work
        .task
        .result
        .clone()
        .ok_or_else(|| Error::Invalid("task has no result commit to integrate".into()))?;
    let base = work
        .task
        .base
        .clone()
        .ok_or_else(|| Error::Invalid("task has no base commit".into()))?;
    Ok((base, change))
}

fn validate_consent(work: &RecoveryWork, changed: &[String]) -> Result<()> {
    if let Some(files) = &work.req.consent_files {
        let paths: BTreeSet<_> = changed.iter().collect();
        if let Some(file) = files.iter().find(|file| !paths.contains(*file)) {
            return Err(Error::Invalid(format!(
                "consent file '{file}' is not in changed files"
            )));
        }
    }
    Ok(())
}

fn require_untracked_consent(work: &RecoveryWork, changed: &[String]) -> Result<()> {
    if work.spec.delivery == Some(tasks::DeliveryMode::Untracked)
        && let Some(files) = &work.req.consent_files
    {
        require(
            files.iter().collect::<BTreeSet<_>>() == changed.iter().collect(),
            "untracked artifact recovery requires consent for every changed output",
        )?;
    }
    Ok(())
}

fn integrate_changes(
    core: &Core,
    work: &RecoveryWork,
    integration_project: &Path,
    base: &str,
    change: &str,
) -> Result<Option<String>> {
    let result = if work.spec.delivery == Some(tasks::DeliveryMode::Untracked) {
        core.deliver_artifact_change(
            &work.task,
            &work.spec,
            &work.project,
            base,
            change,
            &work.cancel,
        )?
    } else {
        git::integrate_scoped(
            integration_project,
            base,
            change,
            work.req.consent_files.as_deref(),
            work.config.policy.local_commits,
        )?
    };
    match result {
        git::Integration::Committed(commit) => Ok(Some(commit)),
        git::Integration::Applied => Ok(None),
        git::Integration::Conflict(files) => Err(Error::Invalid(format!(
            "conflicts remain in {}",
            files.join(", ")
        ))),
        git::Integration::UserEdits(files) => Err(Error::Invalid(format!(
            "uncommitted edits remain in {}",
            files.join(", ")
        ))),
    }
}

fn mark_remaining_changes(
    work: &mut RecoveryWork,
    integration_project: &Path,
    change: &str,
    all: &[String],
) -> Result<()> {
    if work.integrated_files.len() >= all.len() {
        return Ok(());
    }
    let snapshot = git::snapshot(integration_project, git::CommitPurpose::WorkspaceSnapshot)?;
    if git::matching_paths(integration_project, &snapshot, change, all)?.len() != all.len() {
        work.task.status = status::NEEDS_USER.into();
    }
    Ok(())
}

fn integration_event(core: &Core, work: &RecoveryWork, notice: &str) -> Result<()> {
    let mut payload = events::action_payload(work, tasks::action::INTEGRATE_WITH_CONSENT);
    payload["files"] = json!(event_files(&work.integrated_files));
    payload["files_more"] = json!(
        work.integrated_files
            .len()
            .saturating_sub(tasks::FILE_LIMIT)
    );
    payload["detail"] = json!(tasks::bound(notice, tasks::DETAIL_LIMIT));
    events::append(core, work, &payload)
}
