use super::*;
use crate::lean::git;
use crate::lean::store::runtime_names::{CheckoutIdentity, Namespace};

/// A removed read-only view can be reconstructed from its exact retained Git
/// commit. Ownership comes from the recorded turn and the durable name
/// registry, never an arbitrary path or parsed name.
pub(super) fn restore_view_directory(core: &Core, context: &store::RunContext) -> Result<()> {
    let (task, round) = turn_scope(core, &context.turn_id)?
        .ok_or_else(|| invalid("no task owns this session directory"))?;
    let owner = core
        .store
        .task_by_id(&task)?
        .ok_or_else(|| invalid("the task for this view no longer exists"))?;
    require(
        core.store.plan_conversation(&owner.plan_id)? == context.conversation,
        "the view belongs to another conversation",
    )?;
    let generation: i64 = core.store.db().query_row(
        "SELECT generation FROM turn_inputs WHERE turn_id=?1",
        [&context.turn_id],
        |row| row.get(0),
    )?;
    let name = context
        .cwd
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or_default();
    let directory = crate::lean::core::worktree::paths::worktree_directory(&core.state)?;
    let matches_view = core
        .store
        .runtime_name_owner(Namespace::Checkout, name)?
        .and_then(|record| CheckoutIdentity::decode(&record.identity))
        .is_some_and(|identity| match identity {
            CheckoutIdentity::View {
                task: view_task,
                kind,
                generation: view_generation,
                round: view_round,
            } => {
                view_task == task
                    && view_generation == generation
                    && ((kind == "review" && view_round == round)
                        || (kind == "observation" && view_round == 0))
            }
            _ => false,
        });
    require(
        context.cwd.parent() == Some(directory.as_path()) && matches_view,
        "the session directory is not a retained task view",
    )?;
    let project = std::path::PathBuf::from(core.store.conversation(&context.conversation)?.project);
    git::restore_clean_view(&project, &context.cwd)?;
    core.queue_worktree_cleanup(&task);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lean::Task;
    use crate::lean::store::runtime_names;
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
        let name =
            runtime_names::allocate(&tx, Namespace::Checkout, &identity, Some(kind)).unwrap();
        tx.commit().unwrap();
        name
    }

    fn repository(root: &Path) -> (String, Arc<Core>) {
        assert!(
            std::process::Command::new("git")
                .args(["init", "--quiet", "-b", "main"])
                .current_dir(root)
                .status()
                .unwrap()
                .success()
        );
        fs::write(root.join(".gitignore"), ".antislop/\n").unwrap();
        fs::write(root.join("data"), "original").unwrap();
        let commit = git::commit_all(root, git::CommitPurpose::TestFixture).unwrap();
        (commit, open(root))
    }

    fn open(root: &Path) -> Arc<Core> {
        let config = crate::config::Config::from_toml(include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/examples/antislop.toml"
        )))
        .unwrap();
        Core::open(&root.join(".antislop"), config).unwrap()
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
        let conversation = core
            .store
            .create_conversation(root.to_str().unwrap())
            .unwrap();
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
        let conversation = core
            .store
            .create_conversation(root.to_str().unwrap())
            .unwrap();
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
        assert!(restore_view_directory(&core, &wrong).is_err());

        wrong = context.clone();
        wrong.cwd = root.join(&name);
        assert!(restore_view_directory(&core, &wrong).is_err());

        wrong = context.clone();
        wrong.cwd = core
            .state
            .join("worktrees")
            .join(format!("{}-review-g0-1", task.id));
        assert!(restore_view_directory(&core, &wrong).is_err());

        for bad_name in [
            allocate_view(&core.store, &other.id, "review", 0, 1),
            allocate_view(&core.store, &task.id, "review", 1, 1),
            allocate_view(&core.store, &task.id, "review", 0, 2),
        ] {
            wrong = context.clone();
            wrong.cwd = core.state.join("worktrees").join(&bad_name);
            assert!(
                restore_view_directory(&core, &wrong).is_err(),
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
        let deadline = Instant::now() + Duration::from_secs(5);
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
}
