use crate::lean::*;

pub(in crate::lean) fn build<'a>(
    conversation: &'a str,
    task: &Task,
    role: String,
    profile: Result<ProfileChain>,
    cwd: &Path,
    add_dirs: Vec<PathBuf>,
    recovery_origin: Option<String>,
) -> TurnSetup<'a> {
    TurnSetup {
        add_dirs,
        recovery_origin,
        assignment: Some(store::WorkflowAssignment::for_task("task", &task.id)),
        review_generation: Some(task.input_generation),
        ..TurnSetup::for_round(
            conversation,
            task,
            task.round,
            role,
            profile,
            cwd.to_path_buf(),
        )
    }
}
