use crate::lean::*;
pub(in crate::lean) fn planning_scope_context(
    core: &Core,
    conversation: &str,
    plan: Option<&str>,
    confirmed_scope: &str,
) -> Result<Option<String>> {
    let latest;
    let plan = match plan {
        Some(plan) => Some(plan),
        // The latest plan is of what the session did before the fix.
        None if core.store.fix_awaits_plan(conversation)? => None,
        None => {
            latest = core.store.latest_plan(conversation)?;
            latest.first().map(|task| task.plan_id.as_str())
        }
    };
    let scope = plan
        .map(|plan| core.store.plan_scope_id(plan))
        .transpose()?
        .flatten();
    let mut text = match &scope {
        Some(id) => core.store.scope_sources(conversation, id)?,
        None => String::new(),
    };
    let additional = core
        .store
        .additional_source_context(conversation, scope.as_deref())?;
    if scope.is_none() && !additional.is_empty() && !confirmed_scope.trim().is_empty() {
        text.push_str(confirmed_scope);
        text.push('\n');
    }
    text.push_str(&additional);
    Ok((!text.is_empty()).then_some(text))
}

pub(super) fn plan_snapshot(
    core: &Core,
    graph: &[Task],
    base_revision: Option<i64>,
) -> Result<String> {
    let checkpoints = base_revision
        .and(graph.first())
        .map(|task| {
            let conversation = core.store.plan_conversation(&task.plan_id)?;
            core.store
                .unfinished_checkpoints(&conversation, &task.plan_id)
        })
        .transpose()?
        .unwrap_or_default();
    let states = graph.iter().map(|task| {
        let waiting_request = task.feedback.as_ref().and_then(|feedback| feedback["waiting_request"].as_str());
        let recovery = if task.status == status::WAITING && let Some(request) = waiting_request {
            let conversation = core.store.plan_conversation(&task.plan_id)?;
            core.store.agent_answer_recovery(&conversation, request)?
        } else {
            None
        };
        Ok::<_, Error>(json!({
        "task":task.spec["id"], "summary":task.spec["summary"].as_str().or(task.spec["title"].as_str()), "depends_on":task.spec["depends_on"], "runtime_id":task.id, "status":task.status, "round":task.round, "input_generation":task.input_generation, "deferred":task.spec["deferred"] == true,
        "reason":task.current_reason().map(|text| tasks::bound(text, 2000)),
        "waiting_request":waiting_request,"answer_recovery":recovery,
    }))}).collect::<Result<Vec<_>>>()?;
    Ok(crate::lean::prompt_context::untrusted(
        crate::lean::prompts::CURRENT_PLAN_INDEX_LABEL,
        &crate::lean::prompt_context::markdown(
            &json!({"plan":graph.first().map(|task|&task.plan_id),"base_revision":base_revision,"task_states":states,"unfinished_checkpoints":checkpoints}),
        ),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn first_plan_with_an_attachment_keeps_the_confirmed_scope() {
        let (_dir, core, conversation) = crate::lean::agent_tools::tests::core();
        let source = core
            .store
            .register_source(&conversation, "Attached source body")
            .unwrap();
        let scope = planning_scope_context(
            &core,
            &conversation,
            None,
            "Confirmed behavior and acceptance criteria",
        )
        .unwrap()
        .unwrap();
        assert!(scope.contains("Confirmed behavior and acceptance criteria"));
        assert!(scope.contains(&source.id));
        assert!(!scope.contains("Attached source body"));
    }

    #[test]
    fn a_turn_bound_to_the_accepted_plan_gets_its_scope() {
        let (_dir, core, conversation) = crate::lean::agent_tools::tests::core();
        let spec = json!({"id":"inspect", "title":"Inspect", "goal":"Check", "kind":"analysis",
            "change_kind":"none", "acceptance_criteria":[{"id":"C1","text":"Check the behavior"}]});
        let add = |summary: &str| {
            let plan = core
                .store
                .add_plan(&conversation, std::slice::from_ref(&spec))
                .unwrap()
                .remove(0)
                .plan_id;
            let scope = core.store.create_scope(&conversation, summary).unwrap();
            core.store
                .bind_plan_scope(&conversation, &plan, &scope.id)
                .unwrap();
            plan
        };
        let accepted = add("Accepted scope for running tasks");
        add("Scope of newer draft");
        let text = planning_scope_context(&core, &conversation, Some(&accepted), "")
            .unwrap()
            .unwrap();
        assert!(text.contains("Accepted scope for running tasks"));
        assert!(!text.contains("Scope of newer draft"));
    }
}
