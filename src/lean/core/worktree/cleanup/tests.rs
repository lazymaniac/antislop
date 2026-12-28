use super::*;
use crate::lean::core::task::runtime;
use crate::lean::core::worktree::legacy::adopt_existing_checkouts;
use crate::lean::core::worktree::paths::{branch, release_settled_views, worktree_path};
use crate::lean::store::runtime_names::{self, NameRequest, Namespace};
use rusqlite::params;
use std::fs;
use std::os::unix::fs::symlink;
use std::process::Command;

pub(super) fn fixture() -> (tempfile::TempDir, Arc<Core>, String, Vec<Task>, String) {
    let directory = tempfile::tempdir().unwrap();
    let root = directory.path().canonicalize().unwrap();
    assert!(
        std::process::Command::new("git")
            .args(["init", "--quiet", "-b", "main"])
            .current_dir(&root)
            .status()
            .unwrap()
            .success()
    );
    std::fs::write(root.join(".gitignore"), ".antislop/\ncache/\n").unwrap();
    std::fs::write(root.join("initial"), "initial").unwrap();
    let commit = git::commit_all(&root, git::CommitPurpose::TestFixture).unwrap();
    let config = Config::from_toml(include_str!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/examples/antislop.toml"
    )))
    .unwrap();
    let core = Core::open(&root.join(".antislop"), config).unwrap();
    let conversation = core
        .store
        .create_conversation(root.to_str().unwrap())
        .unwrap()
        .id;
    let tasks = core
        .store
        .add_plan(
            &conversation,
            &[
                json!({"id":"analysis","title":"Analysis","acceptance_criteria":[{"id":"C1","text":"The task goal is verified"}],"goal":"Report","change_kind": "none", "kind":"analysis"}),
                json!({"id":"other","title":"Other","acceptance_criteria":[{"id":"C1","text":"The task goal is verified"}],"goal":"Other","change_kind": "none", "kind":"analysis"}),
            ],
        )
        .unwrap();
    (directory, core, conversation, tasks, commit)
}

fn drain_until(core: &Core, done: impl Fn() -> bool) {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(120);
    loop {
        core.drain_worktree_cleanup();
        if done() {
            return;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "worktree cleanup did not finish"
        );
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
}

fn allocate_view(
    core: &Core,
    task: &Task,
    kind: &str,
    generation: i64,
    round: u32,
    commit: &str,
) -> (String, PathBuf) {
    let root = PathBuf::from(
        core.store
            .conversation(&core.store.plan_conversation(&task.plan_id).unwrap())
            .unwrap()
            .project,
    );
    let name = {
        let mut db = core.store.db();
        let tx = db.transaction().unwrap();
        let identity = CheckoutIdentity::view(&task.id, kind, generation, round);
        let name = runtime_names::allocate(
            &tx,
            &NameRequest::new(Namespace::Checkout, &identity, Some(kind)),
        )
        .unwrap();
        tx.commit().unwrap();
        name
    };
    let path = core.state.join("worktrees").join(&name);
    git::add_worktree(&root, &path, &format!("antislop/{name}"), commit).unwrap();
    (name, path)
}

fn legacy_checkout(core: &Core, task: &Task, suffix: &str, commit: &str) -> PathBuf {
    let root = PathBuf::from(
        core.store
            .conversation(&core.store.plan_conversation(&task.plan_id).unwrap())
            .unwrap()
            .project,
    );
    let name = format!("{}-{suffix}", task.id);
    let path = core.state.join("worktrees").join(&name);
    git::add_worktree(&root, &path, &format!("antislop/{name}"), commit).unwrap();
    path
}

#[test]
fn approved_tasks_release_clean_views_and_keep_dirty_and_other_task_views() {
    let (_directory, core, conversation, tasks, commit) = fixture();
    let root = PathBuf::from(core.store.conversation(&conversation).unwrap().project);
    let mut task = tasks[0].clone();
    let (clean_name, clean) = allocate_view(&core, &task, "observation", 0, 0, &commit);
    let (_, dirty) = allocate_view(&core, &task, "review", 0, 1, &commit);
    let (_, other) = allocate_view(&core, &tasks[1], "observation", 0, 0, &commit);
    std::fs::write(dirty.join("unsaved"), "preserve this work").unwrap();
    let head = git::head(&root).unwrap();
    let index = std::fs::read(root.join(".git/index")).unwrap();
    let pin = core.try_pin_worktree(&clean).unwrap();
    let second_pin = core.try_pin_worktree(&clean).unwrap();
    core.set_status(&conversation, &mut task, status::APPROVED)
        .unwrap();
    core.drain_worktree_cleanup();
    assert!(
        clean.exists(),
        "a restoring native session pins its checkout"
    );
    drop(pin);
    core.drain_worktree_cleanup();
    assert!(clean.exists(), "all native pins must be released first");
    drop(second_pin);
    drain_until(&core, || !clean.exists());
    assert!(!clean.exists());
    assert!(dirty.exists() && other.exists());
    assert_eq!(
        std::fs::read_to_string(dirty.join("unsaved")).unwrap(),
        "preserve this work"
    );
    assert!(
        !git::branches(&root, "antislop/")
            .unwrap()
            .contains(&format!("antislop/{clean_name}"))
    );
    assert_eq!(git::head(&root).unwrap(), head);
    assert_eq!(std::fs::read(root.join(".git/index")).unwrap(), index);
    // The exact committed view survives cleanup and aggressive Git GC.
    assert!(
        std::process::Command::new("git")
            .args(["gc", "--prune=now", "--quiet"])
            .current_dir(&root)
            .status()
            .unwrap()
            .success()
    );
    git::restore_clean_view(&root, &clean).unwrap();
    assert_eq!(git::head(&clean).unwrap(), commit);
}

#[test]
fn old_generations_are_cleaned_after_execution_without_losing_writer_commits() {
    let (_directory, core, conversation, tasks, commit) = fixture();
    let task = &tasks[0];
    let (_, dirty) = allocate_view(&core, task, "observation", 1, 0, &commit);
    std::fs::write(dirty.join("unsaved"), "unsaved").unwrap();
    let stable = worktree_path(&core.state, task).unwrap();
    git::add_worktree(
        &PathBuf::from(core.store.conversation(&conversation).unwrap().project),
        &stable,
        &branch(task).unwrap(),
        &commit,
    )
    .unwrap();
    std::fs::write(stable.join("user-edit"), "preserve across inputs").unwrap();
    let (_, old_view) = allocate_view(&core, task, "review", 0, 1, &commit);
    let (_, current_view) = allocate_view(&core, task, "observation", 2, 0, &commit);
    let _run = core
        .store
        .create_scope(&conversation, "Changed inputs")
        .unwrap();
    core.store
        .db()
        .execute(
            "UPDATE task_inputs SET generation=2 WHERE task_id=?1",
            rusqlite::params![task.id],
        )
        .unwrap();
    core.activity.task_cancels.lock().unwrap().insert(
        task.id.clone(),
        (conversation.clone(), Arc::new(AtomicBool::new(false))),
    );
    let after = core.store.task_by_id(&task.id).unwrap().unwrap();
    core.cancel_changed_task_inputs(std::slice::from_ref(task), std::slice::from_ref(&after));
    core.drain_worktree_cleanup();
    assert!(old_view.exists(), "active task directories are retained");
    core.activity.task_cancels.lock().unwrap().remove(&task.id);
    drain_until(&core, || !old_view.exists());
    assert!(!old_view.exists());
    assert!(dirty.exists() && current_view.exists() && stable.exists());
    assert_eq!(
        std::fs::read_to_string(stable.join("user-edit")).unwrap(),
        "preserve across inputs"
    );
}

#[test]
fn cleanup_preserves_a_checkout_reassigned_to_a_user_branch() {
    let (_directory, core, conversation, tasks, commit) = fixture();
    let mut task = tasks[0].clone();
    let (_, path) = allocate_view(&core, &task, "observation", 0, 0, &commit);
    assert!(
        std::process::Command::new("git")
            .args(["switch", "--quiet", "-c", "user-work"])
            .current_dir(&path)
            .status()
            .unwrap()
            .success()
    );
    core.set_status(&conversation, &mut task, status::APPROVED)
        .unwrap();
    core.drain_worktree_cleanup();
    assert!(path.exists());
    assert_eq!(git::worktree_branch(&path).unwrap(), "user-work");
}

#[test]
fn cleanup_does_not_follow_a_worktree_directory_symlink_into_another_repository() {
    let (_directory, core, conversation, tasks, _commit) = fixture();
    let external = tempfile::tempdir().unwrap();
    let root = external.path().canonicalize().unwrap();
    assert!(
        std::process::Command::new("git")
            .args(["init", "--quiet", "-b", "main"])
            .current_dir(&root)
            .status()
            .unwrap()
            .success()
    );
    std::fs::write(root.join("precious"), "foreign data").unwrap();
    let base = git::commit_all(&root, git::CommitPurpose::TestFixture).unwrap();
    let name = format!("{}-observation-g0", tasks[0].id);
    let foreign = root.join("views").join(&name);
    git::add_worktree(&root, &foreign, &format!("antislop/{name}"), &base).unwrap();
    std::os::unix::fs::symlink(root.join("views"), core.state.join("worktrees")).unwrap();
    let mut task = tasks[0].clone();
    core.set_status(&conversation, &mut task, status::APPROVED)
        .unwrap();
    core.drain_worktree_cleanup();
    assert!(foreign.exists());
    assert_eq!(
        std::fs::read_to_string(foreign.join("precious")).unwrap(),
        "foreign data"
    );
}

#[test]
fn old_writer_contracts_protect_uncommitted_ignored_artifacts() {
    let (_directory, core, conversation, tasks, commit) = fixture();
    let task = &tasks[0];
    let writer = legacy_checkout(&core, task, "g0", &commit);
    adopt_existing_checkouts(&core.store, &core.state).unwrap();
    std::fs::create_dir(writer.join(".antislop")).unwrap();
    std::fs::write(writer.join(".antislop/report.md"), "uncommitted report").unwrap();
    assert!(git::is_clean(&writer), "the report is ignored by Git");
    let previous = json!({"id":"analysis","outputs":[".antislop/report.md"]});
    core.store
        .db()
        .execute(
            "INSERT INTO task_contracts(task_id,version,spec) VALUES(?1,17,?2)",
            rusqlite::params![task.id, previous.to_string()],
        )
        .unwrap();
    let _run = core
        .store
        .create_scope(&conversation, "New inputs")
        .unwrap();
    core.store
        .db()
        .execute(
            "UPDATE task_inputs SET generation=1 WHERE task_id=?1",
            rusqlite::params![task.id],
        )
        .unwrap();
    core.queue_worktree_cleanup(&task.id);
    core.drain_worktree_cleanup();
    assert_eq!(
        std::fs::read_to_string(writer.join(".antislop/report.md")).unwrap(),
        "uncommitted report"
    );
}

#[test]
fn deferred_old_round_views_are_released_even_when_the_task_stalls() {
    let (_directory, core, conversation, tasks, commit) = fixture();
    let mut task = tasks[0].clone();
    task.round = 2;
    core.store.update_task(&task).unwrap();
    let (_, old) = allocate_view(&core, &task, "review", 0, 1, &commit);
    let (_, current) = allocate_view(&core, &task, "review", 0, 2, &commit);
    let (_, observation) = allocate_view(&core, &task, "observation", 0, 0, &commit);
    let pin = core.try_pin_worktree(&old).unwrap();
    core.set_status(&conversation, &mut task, status::COORDINATING)
        .unwrap();
    core.drain_worktree_cleanup();
    assert!(old.exists());
    drop(pin);
    drain_until(&core, || !old.exists());
    assert!(
        current.exists() && observation.exists(),
        "a stalled task retains its current views"
    );
}

#[test]
fn view_cleanup_holds_only_its_checkout_lease_during_external_work() {
    let (_directory, core, _conversation, tasks, commit) = fixture();
    let task = &tasks[0];
    let (_, path) = allocate_view(&core, task, "observation", 0, 0, &commit);
    let (entered_tx, entered_rx) = std::sync::mpsc::channel();
    let (continue_tx, continue_rx) = std::sync::mpsc::channel();
    let cleanup_core = core.clone();
    let cleanup_id = task.id.clone();
    let cleanup = std::thread::spawn(move || {
        cleanup_core.release_task_views_with_hook(&cleanup_id, None, || {
            entered_tx.send(()).unwrap();
            continue_rx.recv().unwrap();
        });
    });

    entered_rx.recv().unwrap();
    let _graph = core.locks.graph_updates.try_lock().unwrap();
    let mut unrelated = tasks[1].clone();
    unrelated.report = Some("independent graph update".into());
    core.store.update_task(&unrelated).unwrap();
    drop(_graph);
    assert!(core.try_lease_worktree(&path).is_none());
    continue_tx.send(()).unwrap();
    cleanup.join().unwrap();
    assert!(!path.exists());
}

#[test]
fn deferred_cleanup_reservation_serializes_checkout_reuse_without_graph_locking() {
    let (_directory, core, _conversation, tasks, commit) = fixture();
    let task = &tasks[0];
    let (name, path) = allocate_view(&core, task, "observation", 0, 0, &commit);
    let _run = core
        .store
        .create_scope(
            &core.store.plan_conversation(&task.plan_id).unwrap(),
            "new inputs",
        )
        .unwrap();
    core.store
        .db()
        .execute(
            "UPDATE task_inputs SET generation=1 WHERE task_id=?1",
            rusqlite::params![task.id],
        )
        .unwrap();
    let (entered_tx, entered_rx) = std::sync::mpsc::channel();
    let (continue_tx, continue_rx) = std::sync::mpsc::channel();
    let cleanup_core = core.clone();
    let cleanup_id = task.id.clone();
    let cleanup = std::thread::spawn(move || {
        cleanup_core
            .cleanup_task_worktrees_with_hook(&cleanup_id, || {
                entered_tx.send(()).unwrap();
                continue_rx.recv().unwrap();
            })
            .unwrap()
    });

    entered_rx.recv().unwrap();
    assert!(core.locks.graph_updates.try_lock().is_ok());
    assert!(core.try_lease_worktree(&path).is_none());
    continue_tx.send(()).unwrap();
    assert!(cleanup.join().unwrap());
    assert!(!path.exists());

    let reuse = core.lease_worktree(&path);
    git::add_worktree(
        &PathBuf::from(
            core.store
                .conversation(&core.store.plan_conversation(&task.plan_id).unwrap())
                .unwrap()
                .project,
        ),
        &path,
        &format!("antislop/{name}"),
        &commit,
    )
    .unwrap();
    assert!(path.exists());
    drop(reuse);
}

#[test]
fn retired_checkouts_leave_no_ignored_files_behind() {
    let (_directory, core, conversation, tasks, commit) = fixture();
    let mut task = tasks[0].clone();
    let writer = worktree_path(&core.state, &task).unwrap();
    git::add_worktree(
        &PathBuf::from(core.store.conversation(&conversation).unwrap().project),
        &writer,
        &branch(&task).unwrap(),
        &commit,
    )
    .unwrap();
    let (_, view) = allocate_view(&core, &task, "observation", 0, 0, &commit);
    for path in [&writer, &view] {
        // A tagged build cache, an untagged one and other ignored state.
        let tag = "Signature: 8a477f597d28d172789f06886806bc55\n# cache\n";
        std::fs::create_dir_all(path.join("target/debug")).unwrap();
        std::fs::write(path.join("target/CACHEDIR.TAG"), tag).unwrap();
        std::fs::create_dir_all(path.join("benchmark/__pycache__")).unwrap();
        std::fs::write(path.join("benchmark/__pycache__/run.pyc"), "pyc").unwrap();
        std::fs::create_dir_all(path.join(".antislop/qualification")).unwrap();
        std::fs::write(path.join(".antislop/qualification/journal"), "j").unwrap();
        std::fs::write(
            path.join(".gitignore"),
            "target/\n__pycache__/\n.antislop/\n",
        )
        .unwrap();
        git::git(path, &["add", ".gitignore"]).unwrap();
        git::commit_all(path, git::CommitPurpose::TestFixture).unwrap();
        assert!(git::is_clean(path), "Git ignores all of them");
    }
    core.set_status(&conversation, &mut task, "superseded")
        .unwrap();
    core.drain_worktree_cleanup();
    drain_until(&core, || !writer.exists() && !view.exists());
    crate::lean::core::worktree::paths::release_settled_views(&core.store, &core.state).unwrap();
    assert_eq!(
        core.store.task_by_id(&task.id).unwrap().unwrap().status,
        "superseded"
    );
}

#[test]
fn durable_runtime_survives_checkout_cleanup_and_is_discovered_by_successor() {
    let (_directory, core, conversation, tasks, commit) = fixture();
    let mut source = tasks[0].clone();
    let writer = worktree_path(&core.state, &source).unwrap();
    git::add_worktree(
        &PathBuf::from(core.store.conversation(&conversation).unwrap().project),
        &writer,
        &branch(&source).unwrap(),
        &commit,
    )
    .unwrap();
    let runtime = runtime::directory(&core.store, &core.state, &source).unwrap();
    for file in ["journal", "snapshot", "training.json"] {
        std::fs::write(runtime.join(file), file).unwrap();
    }
    core.store.db().execute("INSERT INTO task_resume_results(task_id,generation,source_task,result_turn) VALUES(?1,0,?2,NULL)", rusqlite::params![tasks[1].id,source.id]).unwrap();
    core.set_status(&conversation, &mut source, "superseded")
        .unwrap();
    drain_until(&core, || !writer.exists());
    crate::lean::core::worktree::paths::release_settled_views(&core.store, &core.state).unwrap();
    let handoff = runtime::sources(&core, &tasks[1]).unwrap();
    assert_eq!(handoff.len(), 1);
    assert_eq!(handoff[0]["task"], source.id);
    assert_eq!(handoff[0]["available"], true);
    assert_eq!(
        handoff[0]["directory"],
        runtime.parent().unwrap().to_string_lossy().as_ref()
    );
    source.input_generation += 1;
    let next = runtime::directory(&core.store, &core.state, &source).unwrap();
    assert_ne!(runtime, next);
    for file in ["journal", "snapshot", "training.json"] {
        assert_eq!(std::fs::read_to_string(runtime.join(file)).unwrap(), file);
    }
}

#[test]
fn approval_keeps_only_the_runtime_generation_that_produced_the_result() {
    let (directory, core, conversation, tasks, _commit) = fixture();
    let mut task = tasks[0].clone();
    let _run = core.store.create_scope(&conversation, "inputs").unwrap();
    core.store
        .db()
        .execute(
            "UPDATE task_inputs SET generation=1 WHERE task_id=?1",
            rusqlite::params![&task.id],
        )
        .unwrap();
    let owner = core.state.join("task-state").join(&task.id);
    let other = runtime::directory(&core.store, &core.state, &tasks[1]).unwrap();
    let outside = directory.path().join("outside");
    std::fs::create_dir_all(&outside).unwrap();
    for name in ["g0/run-1", "g1/run-2", "g1/copy/target", "notes"] {
        std::fs::create_dir_all(owner.join(name)).unwrap();
    }
    std::fs::write(owner.join("g1/measurements.txt"), "loose").unwrap();
    task.report = Some("The copy is gone; the results are in g1/run-2.".into());
    std::os::unix::fs::symlink(&outside, owner.join("g2")).unwrap();
    task.input_generation = 1;

    core.set_status(&conversation, &mut task, status::WORKING)
        .unwrap();
    core.drain_worktree_cleanup();
    assert!(
        owner.join("g0/run-1").is_dir(),
        "a running task keeps every generation"
    );
    assert!(owner.join("g1/copy").is_dir());

    core.set_status(&conversation, &mut task, status::APPROVED)
        .unwrap();
    drain_until(&core, || {
        !owner.join("g0").exists() && !owner.join("g1/copy").exists()
    });
    assert!(owner.join("g1/run-2").is_dir(), "the report cites it");
    assert!(owner.join("g1/measurements.txt").is_file());
    assert!(owner.join("notes").is_dir() && owner.join("g2").is_symlink());
    assert!(outside.is_dir() && other.is_dir());
}

#[test]
fn a_start_sweeps_only_the_tasks_that_were_approved_before_it() {
    let (_directory, core, _conversation, tasks, _commit) = fixture();
    let copies = [&tasks[0], &tasks[1]].map(|task| {
        let runtime = runtime::directory(&core.store, &core.state, task).unwrap();
        std::fs::create_dir_all(runtime.join("copy/target")).unwrap();
        runtime.join("copy")
    });
    let mut approved = tasks[0].clone();
    approved.status = status::APPROVED.into();
    core.store.update_task(&approved).unwrap();

    core.sweep_approved_tasks();

    assert!(!copies[0].exists());
    assert!(copies[1].is_dir(), "an unfinished task keeps its files");
}

#[test]
fn registry_cleanup_handles_compact_and_legacy_names_and_leaves_unregistered_foreign_and_symlinks_untouched()
 {
    let (_directory, core, conversation, tasks, commit) = fixture();
    let root = PathBuf::from(core.store.conversation(&conversation).unwrap().project);
    let mut compact_task = tasks[0].clone();
    let mut legacy_task = tasks[1].clone();

    // Give legacy_task a legacy-style registered name via update (simulating backfilled task).
    let legacy_writer_name = format!(
        "legacy-fix-{}",
        crate::hash(format!("{}:{}", legacy_task.plan_id, legacy_task.id))
    );
    core.store
        .db()
        .execute(
            "UPDATE runtime_names SET name=?1, target=?2 WHERE namespace='checkout' AND identity=?3",
            params![
                legacy_writer_name,
                legacy_task.checkout,
                CheckoutIdentity::task(&legacy_task.plan_id, &legacy_task.id),
            ],
        )
        .unwrap();
    legacy_task = core.store.task_by_id(&legacy_task.id).unwrap().unwrap();
    assert_eq!(legacy_task.checkout, legacy_writer_name);

    // Compact settled writer (clean) + compact settled view (clean) + compact dirty view.
    let compact_writer = worktree_path(&core.state, &compact_task).unwrap();
    let compact_writer_branch = branch(&compact_task).unwrap();
    git::add_worktree(&root, &compact_writer, &compact_writer_branch, &commit).unwrap();
    let (compact_view_name, compact_view) =
        allocate_view(&core, &compact_task, "observation", 0, 0, &commit);
    let (compact_dirty_view_name, compact_dirty_view) =
        allocate_view(&core, &compact_task, "review", 0, 1, &commit);
    fs::write(compact_dirty_view.join("dirty.txt"), "keep").unwrap();

    // Legacy settled writer (clean) + legacy settled view (clean) + legacy dirty writer (-g0).
    let legacy_writer = worktree_path(&core.state, &legacy_task).unwrap();
    let legacy_writer_branch = branch(&legacy_task).unwrap();
    git::add_worktree(&root, &legacy_writer, &legacy_writer_branch, &commit).unwrap();
    let legacy_view = legacy_checkout(&core, &legacy_task, "observation-g0", &commit);
    let legacy_dirty_writer = legacy_checkout(&core, &legacy_task, "g0", &commit);
    fs::write(legacy_dirty_writer.join("unsaved.txt"), "keep").unwrap();

    // Unregistered directory and branch (including one that looks like a view for a missing task).
    let unregistered_name = "unregistered-checkout";
    let unregistered = core.state.join("worktrees").join(unregistered_name);
    git::add_worktree(
        &root,
        &unregistered,
        &format!("antislop/{unregistered_name}"),
        &commit,
    )
    .unwrap();
    let unknown_task_view_name = "99999999-9999-4999-8999-999999999999-observation-g0";
    let unknown_task_view = core.state.join("worktrees").join(unknown_task_view_name);
    git::add_worktree(
        &root,
        &unknown_task_view,
        &format!("antislop/{unknown_task_view_name}"),
        &commit,
    )
    .unwrap();

    // Symlinked entry using a registered view name.
    let symlink_target = tempfile::tempdir().unwrap();
    let symlink_name = {
        let mut db = core.store.db();
        let tx = db.transaction().unwrap();
        let identity = CheckoutIdentity::view(&compact_task.id, "observation", 5, 0);
        let name = runtime_names::allocate(
            &tx,
            &NameRequest::new(Namespace::Checkout, &identity, Some("observation")),
        )
        .unwrap();
        tx.commit().unwrap();
        name
    };
    let symlink_entry = core.state.join("worktrees").join(&symlink_name);
    symlink(symlink_target.path(), &symlink_entry).unwrap();

    // Foreign-repo worktree placed under a registered view name.
    let foreign_repo = tempfile::tempdir().unwrap();
    let foreign_root = foreign_repo.path().canonicalize().unwrap();
    assert!(
        Command::new("git")
            .args(["init", "--quiet", "-b", "main"])
            .current_dir(&foreign_root)
            .status()
            .unwrap()
            .success()
    );
    fs::write(foreign_root.join("precious"), "foreign").unwrap();
    let foreign_base = git::commit_all(&foreign_root, git::CommitPurpose::TestFixture).unwrap();
    let foreign_view_name = {
        let mut db = core.store.db();
        let tx = db.transaction().unwrap();
        let identity = CheckoutIdentity::view(&compact_task.id, "observation", 6, 0);
        let name = runtime_names::allocate(
            &tx,
            &NameRequest::new(Namespace::Checkout, &identity, Some("observation")),
        )
        .unwrap();
        tx.commit().unwrap();
        name
    };
    let foreign_entry = core.state.join("worktrees").join(&foreign_view_name);
    git::add_worktree(
        &foreign_root,
        &foreign_entry,
        &format!("antislop/{foreign_view_name}"),
        &foreign_base,
    )
    .unwrap();

    // Mark both tasks approved and run startup-style adoption + release.
    for task in [&mut compact_task, &mut legacy_task] {
        task.status = status::APPROVED.into();
        core.store.update_task(task).unwrap();
    }
    release_settled_views(&core.store, &core.state).unwrap();

    // Clean writers (compact and legacy) removed, branches kept.
    assert!(!compact_writer.exists());
    assert!(!legacy_writer.exists());
    let branches = git::branches(&root, "antislop/").unwrap();
    assert!(branches.contains(&compact_writer_branch));
    assert!(branches.contains(&legacy_writer_branch));

    // Clean settled views (compact and legacy) and their branches removed.
    assert!(!compact_view.exists());
    assert!(!legacy_view.exists());
    assert!(!branches.contains(&format!("antislop/{compact_view_name}")));
    assert!(!branches.contains(&format!("antislop/{}-observation-g0", legacy_task.id)));

    // Dirty checkouts stay.
    assert!(compact_dirty_view.exists());
    assert!(branches.contains(&format!("antislop/{compact_dirty_view_name}")));
    assert!(legacy_dirty_writer.exists());

    // Unregistered, unknown-task, symlinked, and foreign entries are untouched.
    assert!(unregistered.exists());
    assert!(branches.contains(&format!("antislop/{unregistered_name}")));
    assert!(unknown_task_view.exists());
    assert!(branches.contains(&format!("antislop/{unknown_task_view_name}")));
    assert!(
        fs::symlink_metadata(&symlink_entry)
            .unwrap()
            .file_type()
            .is_symlink()
    );
    assert!(symlink_target.path().exists());
    assert!(foreign_entry.exists());
    assert_eq!(
        fs::read_to_string(foreign_entry.join("precious")).unwrap(),
        "foreign"
    );

    // A view of a registered task whose session was deleted is still released.
    let deleted_conversation = core
        .store
        .create_conversation(root.to_str().unwrap())
        .unwrap()
        .id;
    let deleted_task = core
        .store
        .add_plan(
            &deleted_conversation,
            &[json!({"id":"gone","title":"Gone","acceptance_criteria":[{"id":"C1","text":"ok"}],"goal":"g","change_kind":"none","kind":"analysis"})],
        )
        .unwrap()
        .remove(0);
    let (deleted_view_name, deleted_view) =
        allocate_view(&core, &deleted_task, "observation", 0, 0, &commit);
    core.store.delete_session(&deleted_conversation).unwrap();
    release_settled_views(&core.store, &core.state).unwrap();
    assert!(!deleted_view.exists());
    assert!(
        !git::branches(&root, "antislop/")
            .unwrap()
            .contains(&format!("antislop/{deleted_view_name}"))
    );
}
