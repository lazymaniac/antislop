use super::*;
use crate::lean::git;
use crate::lean::store::runtime_names::CheckoutIdentity;

/// A directory that went away after its task ended is made again from the
/// commit git still has: a view from its retained commit, a worker's checkout
/// from its branch. Ownership comes from the recorded turn and the durable name
/// registry, never an arbitrary path or parsed name.
pub(super) fn restore_directory(core: &Core, context: &store::RunContext) -> Result<()> {
    let (task, round) = turn_scope(core, &context.turn_id)?
        .ok_or_else(|| invalid("the folder this agent worked in no longer exists"))?;
    let owner = core
        .store
        .task_by_id(&task)?
        .ok_or_else(|| invalid("the task for this view no longer exists"))?;
    require(
        core.store.plan_conversation(&owner.plan_id)? == context.conversation,
        "the view belongs to another conversation",
    )?;
    let generation: i64 = core.store.db().query_value(
        "SELECT generation FROM turn_inputs WHERE turn_id=?1",
        [&context.turn_id],
    )?;
    let name = context
        .cwd
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or_default();
    let directory = crate::lean::core::worktree::paths::worktree_directory(&core.state)?;
    let identity = core.store.checkout_identity(name)?;
    let is_view = matches!(&identity, Some(CheckoutIdentity::View {
        task: view_task,
        kind,
        generation: view_generation,
        round: view_round,
    }) if *view_task == task
        && *view_generation == generation
        && ((kind == "review" && *view_round == round)
            || (kind == "observation" && *view_round == 0)));
    let is_work = match &identity {
        Some(CheckoutIdentity::Task { plan, task: worked }) => {
            *plan == owner.plan_id && *worked == task
        }
        Some(CheckoutIdentity::Writer {
            task: worked,
            generation: worked_generation,
        }) => *worked == task && *worked_generation == generation,
        _ => false,
    };
    require(
        context.cwd.parent() == Some(directory.as_path()) && (is_view || is_work),
        "the folder this agent worked in no longer exists, and it was not a folder of its task",
    )?;
    let project = std::path::PathBuf::from(core.store.conversation(&context.conversation)?.project);
    if is_work {
        git::restore_work(&project, &context.cwd, &context.conversation)?;
    } else {
        git::restore_clean_view(&project, &context.cwd)?;
    }
    core.queue_worktree_cleanup(&task);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lean::Task;
    use crate::lean::store::runtime_names::{self, NameRequest, Namespace};
    use std::fs;
    use std::path::Path;

    fn allocate_view(
        store: &store::Store,
        task_id: &str,
        kind: &str,
        generation: i64,
        round: u32,
    ) -> String {
        let mut db = store.db();
        let tx = db.transaction().unwrap();
        let identity = CheckoutIdentity::view(task_id, kind, generation, round);
        let name = runtime_names::allocate(
            &tx,
            &NameRequest::new(Namespace::Checkout, &identity, Some(kind)),
        )
        .unwrap();
        tx.commit().unwrap();
        name
    }

    fn repository(root: &Path) -> (String, Arc<Core>) {
        crate::test_resources::git_output(root, &["init", "--quiet", "-b", "main"]);
        fs::write(root.join(".gitignore"), ".antislop/\n").unwrap();
        fs::write(root.join("data"), "original").unwrap();
        let commit = git::commit_all(root, git::CommitPurpose::TestFixture).unwrap();
        (commit, open(root))
    }

    fn open(root: &Path) -> Arc<Core> {
        Core::open_example(&root.join(".antislop"))
    }

    fn record_review(
        core: &Core,
        conversation: &str,
        task: &Task,
        cwd: &Path,
    ) -> store::RunContext {
        let role = format!("reviewer:{}", task.id);
        let turn = core
            .store
            .start_turn(conversation, &role, "codex", 0, Some(&task.plan_id))
            .unwrap();
        let context = store::RunContext {
            turn_id: turn.id.clone(),
            conversation: conversation.into(),
            role,
            provider: "codex".into(),
            profile: "fixture".into(),
            cwd: cwd.to_path_buf(),
            add_dirs: vec![],

            provider_thread_id: Some("fixture-session".into()),
            provider_session_id: None,
        };
        core.store.record_run_context(&context).unwrap();
        core.store
            .finish_turn(&turn.id, store::TurnStatus::Done, None)
            .unwrap();
        context
    }

    #[test]
    fn a_removed_view_is_restored_at_its_new_path_after_migration() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let (commit, core) = repository(&root);
        let conversation = core.store.test_conversation(&root);
        let mut task = core
            .store
            .add_plan(
                &conversation.id,
                &[serde_json::json!({"id":"analyze","title":"Analyze","acceptance_criteria":[{"id":"C1","text":"The task goal is verified"}],"goal":"Report","change_kind": "none", "kind":"analysis"})],
            )
            .unwrap()
            .remove(0);
        task.status = "approved".into();
        task.round = 1;
        core.store.update_task(&task).unwrap();
        let legacy = format!("{}-review-g0-1", task.id);
        let former = core.state.join("worktrees").join(&legacy);
        let branch = format!("antislop/{legacy}");
        git::add_worktree(&root, &former, &branch, &commit).unwrap();
        let context = record_review(&core, &conversation.id, &task, &former);
        git::remove_clean_view(&root, &former, &branch).unwrap();
        drop(core);

        let core = open(&root);

        let moved = core
            .store
            .run_context(&conversation.id, &context.turn_id)
            .unwrap()
            .unwrap();
        assert_ne!(moved.cwd, former);
        for path in [&former, &moved.cwd] {
            assert_eq!(
                git::ok(&root, &["rev-parse", &git::view_snapshot_ref(path)]).unwrap(),
                commit
            );
        }
        let graph = core.locks.graph();
        let restored = recorded_context(&core, &conversation.id, &context.turn_id).unwrap();
        assert_eq!(restored.cwd, moved.cwd);
        assert_eq!(
            fs::read_to_string(moved.cwd.join("data")).unwrap(),
            "original"
        );
        assert!(!former.exists());
        drop(graph);
    }

    #[test]
    fn removed_history_views_restore_only_for_the_recorded_owner_and_path() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let (commit, core) = repository(&root);
        let conversation = core.store.test_conversation(&root);
        let mut tasks = core
            .store
            .add_plan(
                &conversation.id,
                &[
                    serde_json::json!({"id":"analyze","title":"Analyze","acceptance_criteria":[{"id":"C1","text":"The task goal is verified"}],"goal":"Report","change_kind": "none", "kind":"analysis"}),
                    serde_json::json!({"id":"other","title":"Other","acceptance_criteria":[{"id":"C1","text":"The task goal is verified"}],"goal":"Report","change_kind": "none", "kind":"analysis"}),
                ],
            )
            .unwrap();
        let mut task = tasks.remove(0);
        let other = tasks.remove(0);
        task.status = "approved".into();
        task.round = 1;
        core.store.update_task(&task).unwrap();
        let name = allocate_view(&core.store, &task.id, "review", 0, 1);
        let path = core.state.join("worktrees").join(&name);
        let branch = format!("antislop/{name}");
        git::add_worktree(&root, &path, &branch, &commit).unwrap();
        let context = record_review(&core, &conversation.id, &task, &path);
        git::remove_clean_view(&root, &path, &branch).unwrap();

        // Wrong conversation, wrong parent directory, unregistered legacy-looking
        // name, wrong task, wrong generation, and wrong round must all be refused.
        let foreign = core.store.create_conversation("foreign").unwrap();
        let mut wrong = context.clone();
        wrong.conversation = foreign.id;
        assert!(restore_directory(&core, &wrong).is_err());

        wrong = context.clone();
        wrong.cwd = root.join(&name);
        assert!(restore_directory(&core, &wrong).is_err());

        wrong = context.clone();
        wrong.cwd = core
            .state
            .join("worktrees")
            .join(format!("{}-review-g0-1", task.id));
        assert!(restore_directory(&core, &wrong).is_err());

        for bad_name in [
            allocate_view(&core.store, &other.id, "review", 0, 1),
            allocate_view(&core.store, &task.id, "review", 1, 1),
            allocate_view(&core.store, &task.id, "review", 0, 2),
        ] {
            wrong = context.clone();
            wrong.cwd = core.state.join("worktrees").join(&bad_name);
            assert!(
                restore_directory(&core, &wrong).is_err(),
                "must reject mismatched view {bad_name}"
            );
        }

        assert!(!path.exists());
        fs::write(root.join("data"), "new primary data").unwrap();
        git::commit_all(&root, git::CommitPurpose::TestFixture).unwrap();
        let graph = core.locks.graph();
        let restored = recorded_context(&core, &conversation.id, &context.turn_id).unwrap();
        assert_eq!(restored, context);
        assert_eq!(fs::read_to_string(path.join("data")).unwrap(), "original");
        assert_eq!(git::head(&path).unwrap(), commit);
        drop(graph);
        let deadline = Instant::now() + Duration::from_secs(120);
        while path.exists() {
            core.drain_worktree_cleanup();
            assert!(
                Instant::now() < deadline,
                "restored history view was not cleaned"
            );
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(!path.exists());
        assert_eq!(
            fs::read_to_string(root.join("data")).unwrap(),
            "new primary data"
        );
    }
    /// An approved task with its recorded reviewer and the checkout both used.
    fn approved_work(core: &Core, root: &Path, commit: &str) -> (Task, store::RunContext) {
        let conversation = core.store.test_conversation(root);
        let plan = [
            serde_json::json!({"id":"write","title":"Write","acceptance_criteria":[{"id":"C1","text":"The task goal is verified"}],"goal":"Write","change_kind": "code", "kind":"implementation"}),
        ];
        let mut task = core
            .store
            .add_plan(&conversation.id, &plan)
            .unwrap()
            .remove(0);
        task.status = "approved".into();
        task.round = 1;
        core.store.update_task(&task).unwrap();
        let path = crate::lean::core::worktree::paths::worktree_path(&core.state, &task).unwrap();
        let branch = crate::lean::core::worktree::paths::branch(&task).unwrap();
        git::add_worktree(root, &path, &branch, commit).unwrap();
        fs::write(path.join("data"), "the worker's version").unwrap();
        git::commit_all(&path, git::CommitPurpose::TestFixture).unwrap();
        let context = record_review(core, &conversation.id, &task, &path);
        (task, context)
    }

    fn clean_up(core: &Core, task: &Task, path: &Path) {
        core.queue_worktree_cleanup(&task.id);
        let deadline = Instant::now() + Duration::from_secs(120);
        while path.exists() {
            core.drain_worktree_cleanup();
            assert!(Instant::now() < deadline, "the checkout was not removed");
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    #[test]
    fn the_checkout_of_finished_work_comes_back_while_its_session_is_open() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let (commit, core) = repository(&root);
        let (task, context) = approved_work(&core, &root, &commit);
        let branch = crate::lean::core::worktree::paths::branch(&task).unwrap();
        let reopened = || {
            let restored =
                recorded_context(&core, &context.conversation, &context.turn_id).unwrap();
            assert_eq!(restored, context);
            let text = fs::read_to_string(context.cwd.join("data")).unwrap();
            assert_eq!(text, "the worker's version");
        };

        // The approval removed the checkout and kept its branch.
        clean_up(&core, &task, &context.cwd);
        reopened();
        clean_up(&core, &task, &context.cwd);
        assert!(git::branch_exists(&root, &branch).unwrap());

        // The end of the session gave the branch up and kept its commit.
        let kept = git::session_history_ref(&context.conversation, &branch);
        git::ok(&root, &["update-ref", &kept, &branch]).unwrap();
        git::delete_branch(&root, &branch).unwrap();
        reopened();
        clean_up(&core, &task, &context.cwd);
        assert!(!git::branch_exists(&root, &branch).unwrap());
    }

    #[test]
    fn the_checkout_of_other_work_is_never_made() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let (commit, core) = repository(&root);
        let (task, context) = approved_work(&core, &root, &commit);
        let (other, _) = approved_work(&core, &root, &commit);
        let mut wrong = context.clone();
        wrong.cwd = crate::lean::core::worktree::paths::worktree_path(&core.state, &other).unwrap();
        clean_up(&core, &other, &wrong.cwd);

        assert!(restore_directory(&core, &wrong).is_err());

        assert!(!wrong.cwd.exists());
        assert!(context.cwd.exists());
        drop(task);
    }
}
