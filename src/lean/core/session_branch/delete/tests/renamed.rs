//! A renamed state directory leaves view histories named after former paths.
use super::history::{antislop_references, bystanders, keep_names, register, view_reference};
use super::*;
use crate::hash;
use crate::lean::core::migration::{self, Budget};
use crate::lean::core::open::NO_REAPER;
use crate::lean::paths::RENAMED_FROM;
use crate::lean::store::TurnStatus;
use crate::lean::store::runtime_names::{CheckoutIdentity, Namespace};
use std::collections::BTreeMap;
use std::os::unix::ffi::OsStrExt;
use std::time::Duration;
use std::{fs, slice};

const DRAFT: &str = "draft.txt";

/// Stops the daemon, lets `between` change its state and starts on `state`.
fn restarted(fixture: Fixture, state: &Path, between: impl FnOnce()) -> Fixture {
    let Fixture {
        core,
        project,
        conversation,
        task,
        _directory,
    } = fixture;
    drop(core);
    between();
    Fixture {
        core: Core::open(state, config()).unwrap(),
        project,
        conversation,
        task,
        _directory,
    }
}

/// Renames the state directory the way a frontend does, before its start.
fn rename(former: &Path, current: &Path) {
    fs::rename(former, current).unwrap();
    fs::write(current.join(RENAMED_FROM), former.as_os_str().as_bytes()).unwrap();
}

/// Records an approved audit of the task's result and its delivery.
fn approve(fixture: &mut Fixture) {
    let (store, conversation) = (&fixture.core.store, &fixture.conversation);
    let plan = fixture.task.plan_id.clone();
    fixture.task.status = status::APPROVED.into();
    fixture.task.report = Some("Wrote the result.".into());
    store.update_task(&fixture.task).unwrap();
    store.test_completion(&fixture.task, "Wrote the result.");
    let scope = store.create_scope(conversation, "Result").unwrap();
    store
        .bind_plan_scope(conversation, &plan, &scope.id)
        .unwrap();
    let binding = fixture.core.final_audit_binding(conversation, &plan);
    let audit = json!({"plan":plan,"approved":true,"findings":[],"binding":binding.unwrap()});
    store
        .append_event(conversation, None, Some(&plan), "audit", &audit)
        .unwrap();
    let report = store
        .add_message(conversation, RUNTIME, "Approved")
        .unwrap();
    let turn = store
        .start_turn(
            conversation,
            ORCHESTRATOR,
            "fixture",
            report.seq,
            Some(&plan),
        )
        .unwrap();
    store.finish_turn(&turn.id, TurnStatus::Done, None).unwrap();
    store
        .add_message(conversation, ORCHESTRATOR, "audit status: complete")
        .unwrap();
}

/// Completes the session, which keeps the task's uncommitted file in a view
/// history and removes its checkouts.
fn complete(fixture: &mut Fixture) {
    fs::write(fixture.checkout().join(DRAFT), "draft\n").unwrap();
    approve(fixture);
    let phase = "UPDATE session_workflow SET phase='implementation' WHERE conversation_id=?1";
    let store = &fixture.core.store;
    store.db().execute(phase, [&fixture.conversation]).unwrap();
    fixture.core.finish_idle_sessions();
    let events = store.events_since(&fixture.conversation, 0, 1000).unwrap();
    assert!(events.iter().any(|event| event.kind == "session_completed"));
    assert!(!fixture.checkout().exists() && !fixture.session().exists());
}

/// New work after the completion, with the session's checkout and a task's.
fn go_on(fixture: &mut Fixture) {
    let core = &fixture.core;
    core.session_worktree(&fixture.conversation, &fixture.project)
        .unwrap();
    let spec = json!({"id":"t2","title":"More","checkout_name":"more-checkout"});
    let tasks = core.store.add_plan(&fixture.conversation, &[spec]);
    fixture.task = tasks.unwrap().remove(0);
    fixture.add_checkout();
}

/// The view histories from which the uncommitted file can be read.
fn holders(fixture: &Fixture) -> Vec<String> {
    let histories = git::view_history_commits(&fixture.project).unwrap();
    histories
        .into_keys()
        .filter(|reference| {
            let file = format!("{reference}:{DRAFT}");
            let found = git::git(&fixture.project, &["cat-file", "-e", &file]);
            found.unwrap().status.success()
        })
        .collect()
}

/// `refs/antislop` without the histories of the session under test, which had
/// views of `names` below each of `states`.
fn without_own(fixture: &Fixture, states: &[PathBuf], names: &[String]) -> String {
    let session = hash(fixture.conversation.as_bytes());
    let session = format!("refs/antislop/session-history/{session}/");
    let own: Vec<String> = states
        .iter()
        .flat_map(|state| names.iter().map(|name| state.join("worktrees").join(name)))
        .map(|path| git::view_snapshot_ref(&path))
        .collect();
    let listed = antislop_references(fixture);
    let others = listed.lines().filter(|line| {
        let reference = line.split(' ').next().unwrap();
        !reference.starts_with(&session) && !own.iter().any(|own| own == reference)
    });
    others.collect::<Vec<_>>().join("\n")
}

/// Deletes the session and expects only the second session's references and
/// nobody's to be left, below former directories and the current one.
fn assert_only_others_left(fixture: &Fixture, states: &[PathBuf], names: &[String], others: &str) {
    let expected = without_own(fixture, states, names);
    let copied = expected.lines().count() > others.lines().count();
    assert!(copied, "no history of the second session was copied");

    fixture.delete(true).unwrap();

    // The start also gave the second session a checkout, which stays.
    assert!(
        fixture
            .core
            .store
            .conversation(&fixture.conversation)
            .is_err()
    );
    assert_eq!(holders(fixture), Vec::<String>::new());
    assert_eq!(antislop_references(fixture), expected);
}

fn deleted_after_renames(renames: usize, goes_on: bool) {
    let mut fixture = Fixture::new();
    let others = bystanders(&fixture);
    let name = fixture.task.checkout.clone();
    complete(&mut fixture);
    if goes_on {
        go_on(&mut fixture);
    }
    let mut states = vec![fixture.core.state.clone()];
    for number in 0..renames {
        let former = fixture.core.state.clone();
        let current = former.with_file_name(format!("renamed-{number}"));
        fixture = restarted(fixture, &current, || rename(&former, &current));
        states.push(current);
    }
    assert!(holders(&fixture).contains(&view_reference(&fixture, &name)));

    assert_only_others_left(&fixture, &states, &[name], &others);
}

#[test]
fn a_completed_session_is_deleted_with_its_histories_after_renames() {
    NO_REAPER.set(true);
    for renames in [1, 2] {
        deleted_after_renames(renames, false);
    }
}

#[test]
fn a_session_that_went_on_is_deleted_with_its_histories_after_renames() {
    NO_REAPER.set(true);
    for renames in [1, 2] {
        deleted_after_renames(renames, true);
    }
}

/// A review view under an earlier version's name, which a start replaces.
fn former_view(fixture: &Fixture) -> (String, String) {
    let identity = CheckoutIdentity::view(&fixture.task.id, "review", 0, 1);
    let name = format!("{}-review-g0-1", fixture.task.id);
    let name = register(fixture, &identity, &name, true);
    (identity, name)
}

fn current_name(fixture: &Fixture, identity: &str) -> String {
    let store = &fixture.core.store;
    let found = store.runtime_name_of(Namespace::Checkout, identity);
    found.unwrap().unwrap().name
}

#[test]
fn histories_of_a_view_renamed_along_with_the_state_directory_go() {
    NO_REAPER.set(true);
    let fixture = Fixture::new();
    let others = bystanders(&fixture);
    let (identity, name) = former_view(&fixture);
    keep_names(&fixture, slice::from_ref(&name));
    let former = fixture.core.state.clone();
    let current = former.with_file_name("renamed");

    let fixture = restarted(fixture, &current, || rename(&former, &current));

    let renamed = current_name(&fixture, &identity);
    assert_ne!(renamed, name);
    let histories = git::view_history_commits(&fixture.project).unwrap();
    assert!(histories.contains_key(&view_reference(&fixture, &renamed)));
    assert_only_others_left(&fixture, &[former, current], &[name, renamed], &others);
}

/// Releases a view with an uncommitted file, which its history keeps.
fn removed_view(fixture: &Fixture) -> String {
    let (identity, name) = former_view(fixture);
    let path = fixture.core.state.join("worktrees").join(&name);
    let branch = format!("antislop/{name}");
    git::add_worktree(&fixture.project, &path, &branch, "HEAD").unwrap();
    fs::write(path.join(DRAFT), "draft\n").unwrap();
    let tasks = slice::from_ref(&fixture.task);
    let released =
        fixture
            .core
            .release_session_checkouts(&fixture.conversation, &fixture.project, tasks);
    assert!(released.unwrap() && !path.exists());
    identity
}

/// Stops the migration of a renamed state after `steps`; false when it
/// finished before that.
fn deleted_after_a_stop(steps: usize) -> bool {
    let fixture = Fixture::new();
    let identity = removed_view(&fixture);
    let former = fixture.core.state.clone();
    let current = former.with_file_name("renamed");
    let mut stopped = false;
    let fixture = restarted(fixture, &current, || {
        rename(&former, &current);
        let store = Store::open(&current.join("core.db")).unwrap();
        let budget = Budget {
            limit: Duration::from_secs(600),
            stop_after: Some(steps),
        };
        stopped = migration::run(&store, &current, budget).is_err();
    });
    let reference = view_reference(&fixture, &current_name(&fixture, &identity));
    assert!(holders(&fixture).contains(&reference), "step {steps}");

    fixture.delete(true).unwrap();

    fixture.assert_gone();
    assert_eq!(antislop_references(&fixture), "", "step {steps}");
    stopped
}

#[test]
fn a_history_survives_a_stop_at_any_step_and_goes_with_the_session() {
    NO_REAPER.set(true);
    let mut steps = 1;
    while deleted_after_a_stop(steps) {
        steps += 1;
    }
    assert!(steps > 6, "only {steps} steps");
}

fn read_files(directory: &Path, found: &mut BTreeMap<PathBuf, Vec<u8>>) {
    for entry in fs::read_dir(directory).unwrap() {
        let entry = entry.unwrap();
        let path = entry.path();
        if entry.file_type().unwrap().is_dir() {
            read_files(&path, found);
        } else if !entry.file_name().to_string_lossy().starts_with("core.db") {
            found.insert(path.clone(), fs::read(path).unwrap_or_default());
        }
    }
}

/// Everything a deletion changes: references and branches, checkouts, files
/// and, as the count of rows its connection has written, rows.
fn everything(fixture: &Fixture) -> (String, String, BTreeMap<PathBuf, Vec<u8>>, i64) {
    let git = |args: &[&str]| git::ok(&fixture.project, args).unwrap();
    let mut files = BTreeMap::new();
    read_files(&fixture.core.state, &mut files);
    let db = fixture.core.store.db();
    let written = db.query_row("SELECT total_changes()", [], |row| row.get(0));
    let checkouts = git(&["worktree", "list", "--porcelain"]);
    (git(&["for-each-ref"]), checkouts, files, written.unwrap())
}

/// A session with a view history and uncommitted work, on a start that could
/// not finish a rename because Git could not read the repository.
fn unfinished_rename() -> Fixture {
    let fixture = Fixture::new();
    removed_view(&fixture);
    fixture.add_checkout();
    fs::write(fixture.checkout().join(DRAFT), "draft\n").unwrap();
    let config = fixture.project.join(".git/config");
    let readable = fs::read(&config).unwrap();
    let former = fixture.core.state.clone();
    let current = former.with_file_name("renamed");
    let fixture = restarted(fixture, &current, || {
        rename(&former, &current);
        fs::write(&config, "[broken").unwrap();
    });
    fs::write(&config, readable).unwrap();
    assert!(current.join(RENAMED_FROM).exists());
    fixture
}

#[test]
fn an_unfinished_rename_refuses_the_deletion_until_a_start_finishes_it() {
    NO_REAPER.set(true);
    let fixture = unfinished_rename();
    let before = everything(&fixture);

    let error = fixture.delete(true).unwrap_err().to_string();

    assert_eq!(
        error,
        "the rename of the project state directory is not finished; restarting antislop \
         retries it, and the session can be deleted after that"
    );
    assert!(everything(&fixture) == before, "the refusal changed state");
    let current = fixture.core.state.clone();
    let fixture = restarted(fixture, &current, || {});
    assert!(!current.join(RENAMED_FROM).exists());
    fixture.delete(true).unwrap();
    fixture.assert_gone();
    assert_eq!(antislop_references(&fixture), "");
}
