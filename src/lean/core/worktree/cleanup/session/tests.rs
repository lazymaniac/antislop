use super::super::allocations::allocations;
use super::super::tests::fixture;
use super::*;
use crate::lean::core::plan::helpers::{legacy_base_name, writer_base_scratch};
use crate::lean::core::worktree::paths::{worktree_branch, worktree_path};
use crate::lean::git::test_observation;

fn project_of(core: &Core, conversation: &str) -> PathBuf {
    PathBuf::from(core.store.conversation(conversation).unwrap().project)
}

fn registry_rows(core: &Core) -> Vec<String> {
    core.store
        .db()
        .prepare("SELECT json_array(namespace,identity,name,target,legacy) FROM runtime_names ORDER BY 1")
        .unwrap()
        .query_map([], |row| row.get(0))
        .unwrap()
        .collect::<std::result::Result<_, _>>()
        .unwrap()
}

fn git_commands_of_cleanup(core: &Core, conversation: &str, tasks: &[Task]) -> usize {
    let project = project_of(core, conversation);
    test_observation::take();
    assert!(
        core.release_session_checkouts(conversation, &project, tasks)
            .unwrap()
    );
    test_observation::take().commands
}

#[test]
fn tasks_without_a_scratch_checkout_cost_no_git_commands_and_register_nothing() {
    let (_directory, core, conversation, _, commit) = fixture();
    let specs: Vec<_> = (0..12)
        .map(|n| json!({"id":format!("t{n}"),"title":"Task","acceptance_criteria":[{"id":"C1","text":"ok"}],"goal":"g","change_kind":"none","kind":"analysis"}))
        .collect();
    let tasks = core.store.add_plan(&conversation, &specs).unwrap();
    let unknown = core.state.join("worktrees/unknown");
    let project = project_of(&core, &conversation);
    git::add_worktree(&project, &unknown, "antislop/unknown", &commit).unwrap();
    let rows = registry_rows(&core);

    let few = git_commands_of_cleanup(&core, &conversation, &tasks[..1]);
    let many = git_commands_of_cleanup(&core, &conversation, &tasks);
    let repeated = git_commands_of_cleanup(&core, &conversation, &tasks);

    assert_eq!((many, repeated), (few, few));
    assert_eq!(registry_rows(&core), rows);
    assert!(unknown.exists());
}

/// A scratch checkout on its `combine-` branch under `name`.
fn add_scratch(core: &Core, project: &Path, name: &str, commit: &str) -> (PathBuf, String) {
    let path = worktree_directory(&core.state).unwrap().join(name);
    let branch = format!("antislop/combine-{name}");
    git::add_worktree(project, &path, &branch, commit).unwrap();
    (path, branch)
}

fn assert_released(conversation: &str, project: &Path, scratch: &(PathBuf, String), commit: &str) {
    let (path, branch) = scratch;
    assert!(!path.exists());
    assert!(!git::branch_exists(project, branch).unwrap());
    let view = hash(path.as_os_str().as_encoded_bytes());
    let session = hash(conversation.as_bytes());
    for history in [
        format!("refs/antislop/view-history/{view}"),
        format!(
            "refs/antislop/session-history/{session}/{}",
            hash(branch.as_bytes())
        ),
    ] {
        // The view history is a snapshot commit of the checkout, so compare content.
        assert_eq!(
            git::tree_identity(project, &history).unwrap(),
            git::tree_identity(project, commit).unwrap(),
            "{history}"
        );
    }
}

#[test]
fn registered_and_legacy_scratch_checkouts_are_released_with_history() {
    let (_directory, core, conversation, tasks, commit) = fixture();
    let project = project_of(&core, &conversation);
    let registered = writer_base_scratch(
        &core.store,
        &core.state,
        &project,
        &tasks[0].plan_id,
        "analysis",
    )
    .unwrap();
    let registered = registered.file_name().unwrap().to_str().unwrap();
    let registered = add_scratch(&core, &project, registered, &commit);
    let legacy = legacy_base_name(&tasks[1].plan_id, "other");
    let legacy = add_scratch(&core, &project, &legacy, &commit);
    let rows = registry_rows(&core);

    assert!(
        core.release_session_checkouts(&conversation, &project, &tasks)
            .unwrap()
    );

    assert_released(&conversation, &project, &registered, &commit);
    assert_released(&conversation, &project, &legacy, &commit);
    assert_eq!(registry_rows(&core), rows);
}

#[test]
fn cleanup_and_deletion_agree_on_what_a_task_owns() {
    let (_directory, core, conversation, tasks, commit) = fixture();
    let project = project_of(&core, &conversation);
    let path = worktree_path(&core.state, &tasks[0]).unwrap();
    let branch = worktree_branch(&core.state, &tasks[0]).unwrap();
    git::add_worktree(&project, &path, &branch, &commit).unwrap();
    let similar = format!("antislop/{branch}");
    git::ok(&project, &["branch", &similar, &commit]).unwrap();

    let deleted = allocations(&core.store, &core.state, Some(&project), &tasks).unwrap();
    let cleaned = core.release_session_checkouts(&conversation, &project, &tasks);

    let deleted: Vec<_> = deleted.iter().map(|own| (&own.path, &own.branch)).collect();
    assert_eq!(deleted, [(&path, &branch)]);
    assert!(cleaned.unwrap());
    assert!(!path.exists());
    assert!(!git::branch_exists(&project, &branch).unwrap());
    assert!(git::branch_exists(&project, &similar).unwrap());
}
