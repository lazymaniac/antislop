use super::*;
use crate::lean::core::plan::helpers::{resume_scratch, writer_base_scratch};
use crate::lean::core::task::runtime;
use crate::lean::core::worktree::paths::*;
use crate::lean::names::is_compact;
use crate::lean::store::runtime_names::{self, CheckoutIdentity, NameRequest, Namespace};
use rusqlite::params;
use std::collections::BTreeSet;
use std::fs;
use std::process::Command;
use uuid::Uuid;

#[test]
fn task_path_components_reject_unsafe_database_ids() {
    for id in [
        "",
        "short",
        "../escape",
        "safe/escape",
        r"safe\escape",
        ".",
        "..",
        "safe..id",
        "abcdefgh.",
        "abcdefghé",
        "🦀🦀🦀",
        "abcdefgh\0",
    ] {
        let error = task_path_component(id).unwrap_err();
        assert!(error.to_string().contains("invalid task ID"), "{id:?}");
    }
}

#[test]
fn task_branches_validate_ids_and_distinguish_shared_prefixes() {
    let mut task: Task = serde_json::from_value(json!({
        "id": "12345678-1234-4234-8234-123456789abc", "plan_id": "plan", "spec": {}, "status": "pending",
        "round": 0, "report": null, "verdict": null, "base": null,
        "result": null
    }))
    .unwrap();
    // Empty or invalid registered checkout names are always rejected, never guessed.
    for bad in [
        "",
        "combine-base-aaaaaaaaaaaa",
        "bad/escape",
        "bad..id",
        "🦀",
    ] {
        task.checkout = bad.to_owned();
        assert!(branch(&task).is_err(), "{bad:?}");
        assert!(worktree_path(Path::new("state"), &task).is_err(), "{bad:?}");
    }

    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(&dir.path().join("core.db")).unwrap();
    let conversation = store
        .create_conversation(dir.path().to_str().unwrap())
        .unwrap()
        .id;
    let state = Path::new("state");

    // Equal checkout_name labels in the same plan get distinct compact worktrees and branches.
    let writer_spec = |id: &str, label: &str| {
        json!({
            "id": id,
            "title": id,
            "checkout_name": label,
            "acceptance_criteria": [{"id": "C1", "text": "ok"}],
            "goal": "g",
            "change_kind": "code",
            "kind": "implementation",
            "reviewer": {"summary": "r"}
        })
    };
    let same_label = store
        .add_plan(
            &conversation,
            &[
                writer_spec("t1", "same-label"),
                writer_spec("t2", "same-label"),
            ],
        )
        .unwrap();
    assert_ne!(
        branch(&same_label[0]).unwrap(),
        branch(&same_label[1]).unwrap()
    );
    assert_ne!(
        worktree_path(state, &same_label[0]).unwrap(),
        worktree_path(state, &same_label[1]).unwrap()
    );
    let mut bumped = same_label[0].clone();
    bumped.input_generation += 1;
    assert_eq!(branch(&same_label[0]).unwrap(), branch(&bumped).unwrap());
    assert_eq!(
        worktree_path(state, &same_label[0]).unwrap(),
        worktree_path(state, &bumped).unwrap()
    );

    // Shared task-ID prefixes and the same task ID in two different plans each
    // produce distinct compact worktrees and branches.
    let (prefix_a, prefix_b, same_id_plan2) = {
        let mut db = store.db();
        let tx = db.transaction().unwrap();
        let spec = writer_spec("t", "shared");
        let a = runtime_names::allocate_task(
            &tx,
            "plan-1",
            "12345678-1111-4111-8111-111111111111",
            &spec,
        )
        .unwrap();
        let b = runtime_names::allocate_task(
            &tx,
            "plan-1",
            "12345678-2222-4222-8222-222222222222",
            &spec,
        )
        .unwrap();
        let c = runtime_names::allocate_task(
            &tx,
            "plan-2",
            "12345678-1111-4111-8111-111111111111",
            &spec,
        )
        .unwrap();
        tx.commit().unwrap();
        (a, b, c)
    };
    let mut t_a = same_label[0].clone();
    t_a.checkout = prefix_a;
    let mut t_b = same_label[0].clone();
    t_b.checkout = prefix_b;
    let mut t_c = same_label[0].clone();
    t_c.checkout = same_id_plan2;
    let branches: BTreeSet<_> = [&t_a, &t_b, &t_c]
        .into_iter()
        .map(|t| branch(t).unwrap())
        .collect();
    let paths: BTreeSet<_> = [&t_a, &t_b, &t_c]
        .into_iter()
        .map(|t| worktree_path(state, t).unwrap())
        .collect();
    assert_eq!(branches.len(), 3);
    assert_eq!(paths.len(), 3);
}

#[test]
fn worktrees_bind_stable_task_identity_and_reject_foreign_branches() {
    let project = tempfile::tempdir().unwrap();
    let root = project.path();
    assert!(
        std::process::Command::new("git")
            .args(["init", "--quiet", "-b", "main"])
            .current_dir(root)
            .status()
            .unwrap()
            .success()
    );
    std::fs::write(root.join("initial"), "initial").unwrap();
    let base = git::commit_all(root, git::CommitPurpose::TestFixture).unwrap();
    let mut task: Task = serde_json::from_value(json!({
        "id": "12345678-1111-4111-8111-111111111111", "plan_id": "plan",
        "spec": {}, "status": "pending", "round": 0, "report": null,
        "verdict": null, "base": null, "result": null
    }))
    .unwrap();
    task.checkout = "task-111111111111".into();
    let state = root.join(".antislop");
    let path = worktree_path(&state, &task).unwrap();
    let owner_branch = branch(&task).unwrap();
    git::add_worktree(root, &path, &owner_branch, &base).unwrap();
    let actual = worktree_branch(&state, &task).unwrap();
    assert_eq!(actual, owner_branch);
    git::add_worktree(root, &path, &actual, &base).unwrap();
    assert_eq!(git::worktree_branch(&path).unwrap(), owner_branch);
    // A second task sharing the prefix gets its own branch and worktree.
    task.id = "12345678-2222-4222-8222-222222222222".into();
    task.checkout = "task-222222222222".into();
    let other = worktree_path(&state, &task).unwrap();
    let unique = worktree_branch(&state, &task).unwrap();
    git::add_worktree(root, &other, &unique, &base).unwrap();
    git::remove_worktree(root, &path, &actual).unwrap();
    assert_eq!(git::worktree_branch(&other).unwrap(), unique);
    assert!(git::add_worktree(root, &path, &unique, &base).is_err());
    assert_eq!(git::head(&other).unwrap(), base);
    git::remove_worktree_keep_branch(root, &other).unwrap();
    git::add_worktree(root, &other, &unique, &base).unwrap();
    assert_eq!(git::worktree_branch(&other).unwrap(), unique);
    std::fs::write(other.join("initial"), "changed").unwrap();
    let changed = git::commit_all(&other, git::CommitPurpose::TestFixture).unwrap();
    git::remove_worktree_keep_branch(root, &other).unwrap();
    // A clean checkout can be removed while its branch keeps later commits.
    // Reattaching after the requested base changes must preserve the branch tip.
    git::add_worktree(root, &other, &unique, &base).unwrap();
    assert_eq!(git::head(&other).unwrap(), changed);
    git::remove_worktree_keep_branch(root, &other).unwrap();
    git::add_worktree(root, &other, &unique, &changed).unwrap();
    assert_eq!(git::head(&other).unwrap(), changed);
    // A switched worktree must neither resume nor delete an unrelated branch.
    assert!(
        std::process::Command::new("git")
            .args(["checkout", "--quiet", "-b", "foreign-user-branch"])
            .current_dir(&other)
            .status()
            .unwrap()
            .success()
    );
    assert!(
        worktree_branch(&state, &task)
            .unwrap_err()
            .to_string()
            .contains("expected")
    );
    assert!(git::add_worktree(root, &other, &unique, &changed).is_err());
    assert!(git::remove_worktree(root, &other, &unique).is_err());
    assert!(other.exists());
    assert_eq!(git::worktree_branch(&other).unwrap(), "foreign-user-branch");
    assert_eq!(git::head(&other).unwrap(), changed);
    let preserved = std::process::Command::new("git")
        .args(["rev-parse", "--verify", &format!("refs/heads/{unique}")])
        .current_dir(root)
        .output()
        .unwrap();
    assert!(preserved.status.success());
    assert_eq!(String::from_utf8(preserved.stdout).unwrap().trim(), changed);
    assert!(
        std::process::Command::new("git")
            .args(["checkout", "--quiet", "--detach"])
            .current_dir(&other)
            .status()
            .unwrap()
            .success()
    );
    assert!(worktree_branch(&state, &task).is_err());
    std::fs::create_dir(&path).unwrap();
    assert!(git::worktree_branch(&path).is_err());
}

#[test]
fn add_worktree_rejects_existing_checkout_from_another_project() {
    let first = tempfile::tempdir().unwrap();
    let second = tempfile::tempdir().unwrap();
    for root in [first.path(), second.path()] {
        assert!(
            std::process::Command::new("git")
                .args(["init", "--quiet", "-b", "main"])
                .current_dir(root)
                .status()
                .unwrap()
                .success()
        );
        std::fs::write(root.join("file"), "content").unwrap();
        git::commit_all(root, git::CommitPurpose::TestFixture).unwrap();
    }
    let occupied = first.path().join("occupied");
    let foreign_base = git::head(second.path()).unwrap();
    git::add_worktree(second.path(), &occupied, "antislop/foreign", &foreign_base).unwrap();

    let error =
        git::add_worktree(first.path(), &occupied, "antislop/foreign", &foreign_base).unwrap_err();
    assert!(error.to_string().contains("different project"));
    assert_eq!(
        git::worktree_project(&occupied)
            .unwrap()
            .canonicalize()
            .unwrap(),
        second.path().canonicalize().unwrap()
    );
    assert_eq!(git::worktree_branch(&occupied).unwrap(), "antislop/foreign");
}

#[test]
fn task_path_components_preserve_uuid_and_full_path_identity() {
    let id = Uuid::new_v4().to_string();
    assert_eq!(task_path_component(&id).unwrap(), id);
    let root = Path::new(".antislop/worktrees");
    let path = root.join(task_path_component(&id).unwrap());
    assert_eq!(path.parent(), Some(root));
    assert_eq!(path.file_name().unwrap().to_str(), Some(id.as_str()));
    // Path validation must not collapse tasks sharing a branch prefix.
    let first = "12345678-1111-4111-8111-111111111111";
    let second = "12345678-2222-4222-8222-222222222222";
    assert_ne!(
        root.join(task_path_component(first).unwrap()),
        root.join(task_path_component(second).unwrap())
    );
}

#[test]
fn scratch_paths_contain_untrusted_ids_and_distinguish_pairs() {
    let dir = tempfile::tempdir().unwrap();
    let state = dir.path().join("state");
    fs::create_dir_all(&state).unwrap();
    git::ok(dir.path(), &["init", "--quiet"]).unwrap();
    let store = Store::open(&state.join("core.db")).unwrap();
    let scratch = |plan: &str, spec: &str| {
        writer_base_scratch(&store, &state, dir.path(), plan, spec).unwrap()
    };
    for id in ["../../escape", "/tmp/escape", r"a\b", "", "W1", "a..b"] {
        let path = scratch("../../plan", id);
        assert_eq!(path.parent(), Some(state.join("worktrees").as_path()));
        assert!(
            path.file_name()
                .unwrap()
                .to_str()
                .unwrap()
                .starts_with("base-")
        );
    }
    assert_ne!(scratch("a-b", "c"), scratch("a", "b-c"));
    assert_ne!(scratch("p", "W1"), scratch("p", "w1"));
}

#[test]
fn runtime_names_are_compact_distinct_and_stable_after_reopening() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let state = root.join("state");
    assert!(
        Command::new("git")
            .args(["init", "--quiet", "-b", "main"])
            .current_dir(root)
            .status()
            .unwrap()
            .success()
    );
    fs::write(root.join("initial"), "initial").unwrap();
    git::commit_all(root, git::CommitPurpose::TestFixture).unwrap();
    let config = Config::from_toml(include_str!("../../examples/antislop.toml")).unwrap();
    let core = Core::open(&state, config.clone()).unwrap();
    let conversation = core.start(root).unwrap().id;
    let spec = json!({
        "id": "writer", "title": "Writer", "checkout_name": "fix-auth",
        "acceptance_criteria": [{"id": "C1", "text": "ok"}], "goal": "g",
        "change_kind": "code", "kind": "implementation", "reviewer": {"summary": "r"}
    });
    let mut task = core
        .store
        .add_plan(&conversation, &[spec])
        .unwrap()
        .remove(0);
    let plans = [task.plan_id.clone(), Uuid::new_v4().to_string()];

    let names = |core: &Core, task: &mut Task| {
        let mut paths = Vec::new();
        for plan in &plans {
            for spec in ["writer", "other"] {
                paths.push(writer_base_scratch(&core.store, &state, root, plan, spec).unwrap());
            }
            core.initial_plan_anchor(plan, root).unwrap();
        }
        for generation in [0, 1] {
            paths.push(resume_scratch(&core.store, &state, root, &task.id, generation).unwrap());
            task.input_generation = generation;
            paths.push(runtime::directory(&core.store, &state, task).unwrap());
        }
        paths
    };
    let before = names(&core, &mut task);
    assert_eq!(before.iter().collect::<BTreeSet<_>>().len(), before.len());

    for path in &before {
        let parts: Vec<_> = path
            .strip_prefix(&state)
            .unwrap()
            .iter()
            .map(|part| part.to_str().unwrap())
            .collect();
        assert!(parts.iter().all(|part| is_compact(part)), "{parts:?}");
        if parts[0] == "worktrees" {
            assert!(is_compact(&format!("combine-{}", parts[1])), "{parts:?}");
        }
    }
    let records = || {
        fs::read_dir(state.join("plan-bases"))
            .unwrap()
            .map(|entry| entry.unwrap().file_name().into_string().unwrap())
            .collect::<BTreeSet<_>>()
    };
    let recorded = records();
    assert_eq!(recorded.len(), plans.len());
    assert!(
        recorded
            .iter()
            .all(|name| name.len() == 12 && name.bytes().all(|b| b.is_ascii_hexdigit())),
        "{recorded:?}"
    );

    drop(core);
    let reopened = Core::open(&state, config).unwrap();
    assert_eq!(names(&reopened, &mut task), before);
    assert_eq!(records(), recorded);
}

#[test]
fn a_task_keeps_only_its_current_view_and_settling_removes_the_rest() {
    let project = tempfile::tempdir().unwrap();
    let root = project.path();
    assert!(
        std::process::Command::new("git")
            .args(["init", "--quiet", "-b", "main"])
            .current_dir(root)
            .status()
            .unwrap()
            .success()
    );
    std::fs::write(root.join("initial"), "initial").unwrap();
    let base = git::commit_all(root, git::CommitPurpose::TestFixture).unwrap();
    let state = root.join(".antislop");
    fs::create_dir_all(&state).unwrap();
    let store = Store::open(&state.join("core.db")).unwrap();
    let task = "12345678-1111-4111-8111-111111111111";
    let other = "12345678-2222-4222-8222-222222222222";
    let view = |owner: &str, kind: &str, generation: i64, round: u32| {
        let name = {
            let mut db = store.db();
            let tx = db.transaction().unwrap();
            let identity = CheckoutIdentity::view(owner, kind, generation, round);
            let name = runtime_names::allocate(
                &tx,
                &NameRequest::new(Namespace::Checkout, &identity, Some(kind)),
            )
            .unwrap();
            tx.commit().unwrap();
            name
        };
        let path = state.join("worktrees").join(&name);
        git::add_worktree(root, &path, &format!("antislop/{name}"), &base).unwrap();
        (name, path)
    };
    let (_, observed) = view(task, "observation", 0, 0);
    let (first_name, first) = view(task, "review", 0, 1);
    let (current_name, current) = view(task, "review", 0, 2);
    let (_, foreign) = view(other, "review", 0, 1);
    let writer_name = format!("{task}-g0");
    let writer = state.join("worktrees").join(&writer_name);
    git::add_worktree(root, &writer, &format!("antislop/{writer_name}"), &base).unwrap();
    let branch_exists = |name: &str| {
        std::process::Command::new("git")
            .args([
                "rev-parse",
                "--verify",
                "--quiet",
                &format!("refs/heads/antislop/{name}"),
            ])
            .current_dir(root)
            .output()
            .unwrap()
            .status
            .success()
    };

    let (_, next_observation) = view(task, "observation", 1, 0);
    release_views(&store, &state, task, Some(&current)).unwrap();
    assert!(!first.exists());
    assert!(!branch_exists(&first_name));
    assert!(current.exists() && foreign.exists() && writer.exists());
    assert!(
        observed.exists(),
        "a new review leaves the worker's checkout"
    );
    release_views(&store, &state, task, Some(&next_observation)).unwrap();
    assert!(!observed.exists() && current.exists() && next_observation.exists());

    release_views(&store, &state, task, None).unwrap();
    assert!(!current.exists() && !branch_exists(&current_name));
    assert!(
        foreign.exists() && writer.exists(),
        "only the task's views go"
    );
}

#[test]
fn a_restart_releases_the_views_and_branches_of_settled_tasks_only() {
    let project = tempfile::tempdir().unwrap();
    let root = project.path().canonicalize().unwrap();
    assert!(
        std::process::Command::new("git")
            .args(["init", "--quiet", "-b", "main"])
            .current_dir(&root)
            .status()
            .unwrap()
            .success()
    );
    std::fs::write(root.join("initial"), "initial").unwrap();
    let base = git::commit_all(&root, git::CommitPurpose::TestFixture).unwrap();
    let state = root.join(".antislop");
    fs::create_dir_all(&state).unwrap();
    let store = Store::open(&state.join("core.db")).unwrap();
    let conversation = store
        .create_conversation(root.to_str().unwrap())
        .unwrap()
        .id;
    let task = |id: &str| json!({"id":id,"title":id,"acceptance_criteria":[{"id":"C1","text":"The task goal is verified"}],"goal":"g","change_kind": "none", "kind":"context","reviewer":{"summary": "f"}});
    let mut tasks = store
        .add_plan(&conversation, &[task("old"), task("open")])
        .unwrap();
    tasks[0].status = "stale".into();
    tasks[1].status = "coordinating".into();
    for task in &tasks {
        store.update_task(task).unwrap();
    }
    let view = |name: String| {
        let path = state.join("worktrees").join(&name);
        git::add_worktree(&root, &path, &format!("antislop/{name}"), &base).unwrap();
        path
    };
    let stale = view(format!("{}-review-g0-1", tasks[0].id));
    let open = view(format!("{}-review-g0-1", tasks[1].id));
    let orphan = format!("antislop/{}-observation-g0", tasks[0].id);
    git::add_worktree(&root, &state.join("worktrees").join("gone"), &orphan, &base).unwrap();
    git::remove_worktree_keep_branch(&root, &state.join("worktrees").join("gone")).unwrap();

    let left = view(format!("{}-g0", tasks[0].id));
    let current = view(format!("{}-g0", tasks[1].id));
    let dirty = view(format!("{}-g1", tasks[0].id));
    std::fs::write(dirty.join("draft"), "unsaved").unwrap();

    release_settled_views(&store, &state).unwrap();
    assert!(!stale.exists());
    assert!(open.exists(), "a task that may still run keeps its view");
    assert!(
        !left.exists(),
        "a clean checkout of a task that will not run goes"
    );
    assert!(
        current.exists(),
        "the generation a task may continue in stays"
    );
    assert!(dirty.exists(), "uncommitted work is never discarded");
    let branches = git::branches(&root, "antislop/").unwrap();
    assert_eq!(
        branches,
        [
            format!("antislop/{}-g0", tasks[0].id),
            format!("antislop/{}-g1", tasks[0].id),
            format!("antislop/{}-g0", tasks[1].id),
            format!("antislop/{}-review-g0-1", tasks[1].id),
        ]
        .into_iter()
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect::<Vec<_>>()
    );
}

#[test]
fn legacy_generation_writer_checkouts_are_adopted_and_released_by_generation() {
    let project = tempfile::tempdir().unwrap();
    let root = project.path().canonicalize().unwrap();
    assert!(
        Command::new("git")
            .args(["init", "--quiet", "-b", "main"])
            .current_dir(&root)
            .status()
            .unwrap()
            .success()
    );
    fs::write(root.join("initial"), "initial").unwrap();
    let base = git::commit_all(&root, git::CommitPurpose::TestFixture).unwrap();
    let state = root.join(".antislop");
    fs::create_dir_all(&state).unwrap();
    let store = Store::open(&state.join("core.db")).unwrap();
    let conversation = store
        .create_conversation(root.to_str().unwrap())
        .unwrap()
        .id;
    let spec = json!({
        "id": "writer",
        "title": "Writer",
        "checkout_name": "fix-auth",
        "acceptance_criteria": [{"id": "C1", "text": "ok"}],
        "goal": "g",
        "change_kind": "code",
        "kind": "implementation",
        "reviewer": {"summary": "r"}
    });
    let mut task = store.add_plan(&conversation, &[spec]).unwrap().remove(0);
    task.status = status::COORDINATING.into();
    store.update_task(&task).unwrap();
    let _scope = store.create_scope(&conversation, "gen 2").unwrap();
    store
        .db()
        .execute(
            "UPDATE task_inputs SET generation=2 WHERE task_id=?1",
            params![task.id],
        )
        .unwrap();

    let add = |name: &str| {
        let path = state.join("worktrees").join(name);
        git::add_worktree(&root, &path, &format!("antislop/{name}"), &base).unwrap();
        path
    };
    let older_clean_name = format!("{}-g0", task.id);
    let older_dirty_name = format!("{}-g1", task.id);
    let current_name = format!("{}-g2", task.id);
    let resume_name = format!("resume-{}-g0", task.id);
    let missing_name = "99999999-9999-4999-8999-999999999999-g0";

    let older_clean = add(&older_clean_name);
    let older_dirty = add(&older_dirty_name);
    fs::write(older_dirty.join("draft.txt"), "unsaved").unwrap();
    let current = add(&current_name);
    let resume = add(&resume_name);
    let missing = add(missing_name);

    release_settled_views(&store, &state).unwrap();

    // Adopted as writer:<task>:<generation> with compact targets.
    for (name, generation) in [
        (&older_clean_name, 0_i64),
        (&older_dirty_name, 1_i64),
        (&current_name, 2_i64),
    ] {
        let owner = store
            .runtime_name_owner(Namespace::Checkout, name)
            .unwrap()
            .expect("legacy writer checkout adopted");
        assert_eq!(
            CheckoutIdentity::decode(&owner.identity),
            Some(CheckoutIdentity::Writer {
                task: task.id.clone(),
                generation,
            })
        );
        assert!(names::is_compact(owner.target.as_deref().unwrap()));
    }

    // Resume scratch and unknown task are neither adopted nor removed.
    assert!(
        store
            .runtime_name_owner(Namespace::Checkout, &resume_name)
            .unwrap()
            .is_none()
    );
    assert!(
        store
            .runtime_name_owner(Namespace::Checkout, missing_name)
            .unwrap()
            .is_none()
    );

    // Clean older generation is released with its branch kept; current, dirty,
    // resume scratch, and unknown task stay.
    assert!(!older_clean.exists());
    assert!(older_dirty.exists());
    assert!(current.exists());
    assert!(resume.exists());
    assert!(missing.exists());

    let branches = git::branches(&root, "antislop/").unwrap();
    for name in [
        &older_clean_name,
        &older_dirty_name,
        &current_name,
        &resume_name,
        &missing_name.to_owned(),
    ] {
        assert!(
            branches.contains(&format!("antislop/{name}")),
            "branch for {name} must be kept"
        );
    }
}
