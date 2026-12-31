use super::*;
use crate::lean::prompts;
mod gates;
pub use gates::*;

/// Leave room for collision suffixes when a writer already uses the limit.
pub(super) fn task_id_base(base: &str) -> std::borrow::Cow<'_, str> {
    if base.len() > 240 {
        format!("task-{}", crate::hash(base)).into()
    } else {
        base.into()
    }
}

fn reserve_task_id(base: &str, ids: &mut BTreeSet<String>) -> String {
    crate::lean::names::unique_id(&task_id_base(base), |id| ids.insert(id.to_owned()))
}

/// Remove the generated options tasks, but for those in `kept`.
pub fn without_options(mut tasks: Vec<TaskContract>, kept: &BTreeSet<String>) -> Vec<TaskContract> {
    let dropped: BTreeSet<_> = tasks
        .extract_if(.., |task| {
            let owner = task.options_for.as_ref();
            owner.is_some_and(|owner| !kept.contains(owner) && !kept.contains(&task.id))
        })
        .map(|task| task.id)
        .collect();
    for task in &mut tasks {
        task.depends_on.retain(|id| !dropped.contains(id));
    }
    tasks
}

/// Add a direct, read-only options prerequisite to each eligible writer.
/// Runtime-owned quality gates are excluded because their checks and repairs
/// are defined by the gate contract itself.
/// Input order is preserved; valid plans remain topologically ordered.
pub fn with_options(tasks: Vec<TaskContract>) -> Vec<TaskContract> {
    let previous: std::collections::BTreeMap<_, _> = tasks
        .iter()
        .filter_map(|t| {
            t.options_for
                .as_ref()
                .map(|target| (target.clone(), t.id.clone()))
        })
        .collect();
    let mut ids: BTreeSet<_> = tasks.iter().map(|task| task.id.clone()).collect();
    let mut result = Vec::new();
    for mut task in tasks.into_iter().filter(|t| t.options_for.is_none()) {
        // Only the owner's generated edge is replaced. Other tasks may
        // legitimately require this exact options result as authored input.
        if let Some(own_options) = previous.get(&task.id) {
            task.depends_on.retain(|id| id != own_options);
        }
        if eligible_for_options(&task) {
            let mut prerequisite = options_task(&task, &mut ids);
            if let Some(id) = previous.get(&task.id) {
                prerequisite.id = id.clone();
            }
            task.depends_on.push(prerequisite.id.clone());
            prerequisite.goal = options_goal(&task);
            result.push(prerequisite);
        }
        result.push(task);
    }
    result
}

/// Refresh runtime-owned prerequisites before validating/reviewing a merged graph.
pub fn refresh_existing_options(tasks: Vec<TaskContract>) -> Vec<TaskContract> {
    let mut ids = tasks.iter().map(|t| t.id.clone()).collect::<BTreeSet<_>>();
    let writers = tasks
        .iter()
        .filter(|task| task.options_for.is_none() && eligible_for_options(task))
        .map(|task| (task.id.as_str(), task))
        .collect::<HashMap<_, _>>();
    let old_ids = tasks
        .iter()
        .filter(|t| t.options_for.is_some())
        .map(|t| t.id.clone())
        .collect::<BTreeSet<_>>();
    let mut result = Vec::new();
    for task in &tasks {
        if let Some(owner) = &task.options_for {
            if let Some(writer) = writers.get(owner.as_str()) {
                let owner_contract = (*writer).clone();
                let mut writer = owner_contract.clone();
                writer.depends_on.retain(|id| id != &task.id);
                let mut updated = options_task(&writer, &mut ids);
                updated.id = task.id.clone();
                updated.goal = options_goal(&owner_contract);
                result.push(updated);
            }
        } else {
            result.push(task.clone());
        }
    }
    let remaining = result.iter().map(|t| t.id.clone()).collect::<BTreeSet<_>>();
    for task in &mut result {
        task.depends_on
            .retain(|id| !old_ids.contains(id) || remaining.contains(id));
    }
    result
}

fn eligible_for_options(task: &TaskContract) -> bool {
    task.changes_code()
        && !task.quality_gate
        && task
            .open_decisions
            .as_ref()
            .is_none_or(|decisions| !decisions.is_empty())
}

fn options_task(task: &TaskContract, ids: &mut BTreeSet<String>) -> TaskContract {
    let id = reserve_task_id(&format!("{}-options", task.id), ids);
    TaskContract {
        change_kind: ChangeKind::None,
        outputs: Vec::new(),
        delivery: None,
        deferred: task.deferred,
        quality_gate: false,
        options_for: Some(task.id.clone()),
        open_decisions: task.open_decisions.clone(),
        planning_inputs: task.planning_inputs.clone(),
        id,
        checkout_name: None,

        acceptance_criteria: task.acceptance_criteria.clone(),
        title: format!(prompts::template!(OPTIONS_TASK_TITLE), task.title),
        summary: Some(prompts::OPTIONS_TASK_SUMMARY.into()),
        goal: options_goal(task),
        section: Some(prompts::OPTIONS_SECTION_LABEL.into()),

        depends_on: task.depends_on.clone(),
        result_inputs: task.result_inputs.clone(),
        kind: WorkKind::Options,
        own_agent: None,
        reviewer: ReviewerSpec {
            summary: Some(prompts::OPTIONS_REVIEWER_SUMMARY.into()),
        },
    }
}

fn options_goal(task: &TaskContract) -> String {
    options_objective(&task.id)
}

fn options_objective(subject: &str) -> String {
    format!(prompts::template!(OPTIONS_GOAL), subject = subject)
}

pub(crate) fn same_contract(a: &TaskContract, b: &TaskContract) -> bool {
    a == b
}
