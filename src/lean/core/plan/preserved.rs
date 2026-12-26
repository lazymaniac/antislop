//! The approved tasks that a new plan repeats unchanged.

use crate::lean::tasks::TaskContract;
use crate::lean::*;
use std::collections::BTreeSet;

/// The ids of `specs` that repeat an approved task of `history` and are not to
/// be redone. Dependencies on generated tasks do not count as a change.
pub(super) fn unchanged_approved_ids(
    history: &[Task],
    specs: &[TaskContract],
    redo: &[String],
) -> BTreeSet<String> {
    let generated = generated_ids(history, specs);
    let normalize = |mut spec: TaskContract| {
        spec.depends_on.retain(|id| !generated.contains(id));
        spec
    };
    let approved: Vec<TaskContract> = history
        .iter()
        .filter(|task| task.status == status::APPROVED)
        .filter_map(|task| serde_json::from_value(task.spec.clone()).ok())
        .map(normalize)
        .collect();
    specs
        .iter()
        .filter(|spec| !redo.contains(&spec.id))
        .filter(|spec| approved.contains(&normalize((*spec).clone())))
        .map(|spec| spec.id.clone())
        .collect()
}

/// Options and gate tasks, which the runtime adds to a plan itself.
fn generated_ids(history: &[Task], specs: &[TaskContract]) -> BTreeSet<String> {
    let earlier = history
        .iter()
        .filter(|task| task.spec["quality_gate"] == true || task.spec["options_for"].is_string())
        .filter_map(|task| task.spec["id"].as_str().map(str::to_owned));
    let submitted = specs
        .iter()
        .filter(|spec| spec.quality_gate || spec.options_for.is_some())
        .map(|spec| spec.id.clone());
    earlier.chain(submitted).collect()
}
