use crate::hash;
use crate::lean::core::worktree::paths::task_path_component;
use crate::lean::names::is_sha256_hex;
use crate::lean::paths::present;
use crate::lean::store::runtime_names::{self, CheckoutIdentity, NameRequest, Namespace};
use crate::lean::*;

/// Combine scratch checkout for one plan and spec (`worktrees/base-<digest>`).
/// The length-framed identity keeps untrusted IDs out of paths and stops one
/// plan/spec pair from aliasing another.
pub(in crate::lean) fn writer_base_scratch(
    store: &Store,
    state: &Path,
    project: &Path,
    plan_id: &str,
    spec_id: &str,
) -> Result<PathBuf> {
    scratch_checkout(
        store,
        state,
        project,
        &CheckoutIdentity::base(plan_id, spec_id),
        &legacy_base_name(plan_id, spec_id),
        "base",
    )
}

pub(in crate::lean) fn legacy_base_name(plan_id: &str, spec_id: &str) -> String {
    let key = format!("{}:{plan_id}{spec_id}", plan_id.len());
    format!("base-{}", hash(key.as_bytes()))
}

pub(in crate::lean) fn is_legacy_base_name(name: &str) -> bool {
    name.strip_prefix("base-").is_some_and(is_sha256_hex)
}

/// Checkpoint resume scratch checkout for one task generation.
pub(in crate::lean) fn resume_scratch(
    store: &Store,
    state: &Path,
    project: &Path,
    task_id: &str,
    generation: i64,
) -> Result<PathBuf> {
    scratch_checkout(
        store,
        state,
        project,
        &CheckoutIdentity::resume(task_id, generation),
        &format!("resume-{}-g{generation}", task_path_component(task_id)?),
        "resume",
    )
}

/// The registered scratch checkout of `identity`. A checkout directory or
/// `combine-` branch already present under `legacy` is adopted, so it is
/// reused and no second copy is made beside it.
fn scratch_checkout(
    store: &Store,
    state: &Path,
    project: &Path,
    identity: &str,
    legacy: &str,
    label: &str,
) -> Result<PathBuf> {
    let worktrees = state.join("worktrees");
    let exists = present(&worktrees.join(legacy))?
        || git::branch_exists(project, &format!("antislop/combine-{legacy}"))?;
    let request = NameRequest::new(Namespace::Checkout, identity, Some(label));
    let name = runtime_names::register(store, &request, legacy, exists)?;
    Ok(worktrees.join(name))
}

/// Apply the selected rigor's generated tasks; configuration has no overrides.
#[cfg(test)]
pub(in crate::lean) fn finalize_plan(specs: Vec<TaskContract>) -> Vec<TaskContract> {
    finalize_team_plan(specs, tasks::Team::Feature)
}

pub(in crate::lean) fn finalize_team_plan(
    specs: Vec<TaskContract>,
    team: tasks::Team,
) -> Vec<TaskContract> {
    if team == tasks::Team::NoQualityGates {
        return tasks::finalize_no_quality_gates(specs);
    }
    let specs = if team == tasks::Team::Feature {
        tasks::with_feature_gates(specs)
    } else {
        tasks::with_team_gates(specs, team)
    };
    if team.options() {
        tasks::with_options(specs)
    } else {
        tasks::without_options(specs)
    }
}
