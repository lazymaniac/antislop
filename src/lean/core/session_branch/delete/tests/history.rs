//! History references outlive checkouts, so records have to find them.
use super::*;
use crate::hash;
use crate::lean::core::plan::helpers::legacy_base_name;
use crate::lean::git::test_observation;
use crate::lean::store::runtime_moves::{PendingName, RuntimeMove};
use crate::lean::store::runtime_names::{self, CheckoutIdentity, NameRequest, Namespace};
use std::{fs, slice};

pub(super) fn view_reference(fixture: &Fixture, name: &str) -> String {
    git::view_snapshot_ref(&fixture.core.state.join("worktrees").join(name))
}

fn keep(fixture: &Fixture, reference: &str) {
    git::ok(&fixture.project, &["update-ref", reference, "HEAD"]).unwrap();
}

pub(super) fn keep_names(fixture: &Fixture, names: &[String]) {
    for name in names {
        keep(fixture, &view_reference(fixture, name));
    }
}

/// Registers a checkout of `identity`; `present` adopts `name` as an earlier
/// version's.
pub(super) fn register(fixture: &Fixture, identity: &str, name: &str, present: bool) -> String {
    let request = NameRequest::new(Namespace::Checkout, identity, Some("checkout"));
    runtime_names::register(&fixture.core.store, &request, name, present).unwrap()
}

pub(super) fn antislop_references(fixture: &Fixture) -> String {
    let format = "--format=%(refname) %(objectname)";
    git::ok(&fixture.project, &["for-each-ref", format, "refs/antislop"]).unwrap()
}

/// Gives another session, and nobody, references and returns what
/// `refs/antislop` then lists: what every deletion here has to leave.
pub(super) fn bystanders(fixture: &Fixture) -> String {
    let other = fixture.core.start(&fixture.project).unwrap().id;
    let spec = json!({"id":"t1","title":"Task","checkout_name":"other-checkout"});
    let task = fixture.core.store.add_plan(&other, &[spec]).unwrap();
    let identity = CheckoutIdentity::view(&task[0].id, "review", 0, 1);
    keep_names(
        fixture,
        &[
            task[0].checkout.clone(),
            register(fixture, &identity, "other-view", false),
            legacy_base_name(&task[0].plan_id, "t1"),
            format!("{}-g7", fixture.task.id),
        ],
    );
    let session = hash(other.as_bytes());
    keep(
        fixture,
        &format!("refs/antislop/session-history/{session}/old"),
    );
    keep(fixture, "refs/antislop/local-changes/kept");
    antislop_references(fixture)
}

#[test]
fn a_completed_session_is_deleted_with_the_history_of_its_checkouts() {
    let fixture = Fixture::new();
    let others = bystanders(&fixture);
    fs::write(fixture.checkout().join("draft.txt"), "draft\n").unwrap();
    let tasks = slice::from_ref(&fixture.task);
    let released =
        fixture
            .core
            .release_session_checkouts(&fixture.conversation, &fixture.project, tasks);
    assert!(released.unwrap() && !fixture.checkout().exists());
    let draft = format!(
        "{}:draft.txt",
        view_reference(&fixture, &fixture.task.checkout)
    );
    assert_eq!(
        git::ok(&fixture.project, &["show", &draft]).unwrap(),
        "draft"
    );

    fixture.delete(false).unwrap();

    fixture.assert_gone();
    assert_eq!(antislop_references(&fixture), others);
}

/// Gives the task's checkout a new name, up to the commit when `committed`,
/// with a history under both names and neither checkout nor branch left.
fn deleted_after_a_rename(committed: bool) {
    let fixture = Fixture::new();
    let others = bystanders(&fixture);
    let target = "compact-checkout".to_owned();
    let pending = PendingName {
        namespace: Namespace::Checkout,
        identity: CheckoutIdentity::task(&fixture.task.plan_id, &fixture.task.id),
        name: fixture.task.checkout.clone(),
        target,
    };
    rename(&fixture, &pending, committed);
    keep_names(&fixture, &[pending.name.clone(), pending.target.clone()]);
    let branch = format!("antislop/{}", pending.name);
    git::remove_worktree(&fixture.project, &fixture.checkout(), &branch).unwrap();
    assert!(!git::branch_exists(&fixture.project, &branch).unwrap());

    fixture.delete(false).unwrap();

    fixture.assert_gone();
    assert_eq!(antislop_references(&fixture), others);
}

fn rename(fixture: &Fixture, pending: &PendingName, committed: bool) {
    let store = &fixture.core.store;
    let PendingName {
        namespace,
        identity,
        name,
        target,
    } = pending;
    store
        .plan_runtime_rename(*namespace, identity, name, target)
        .unwrap();
    if committed {
        let record = RuntimeMove {
            renames: slice::from_ref(pending),
            former_and_current_paths: &[],
            former_and_current_branch: None,
            repository: None,
        };
        store.commit_runtime_move(&record).unwrap();
    }
}

#[test]
fn histories_at_the_former_and_the_new_name_of_a_migrated_checkout_go() {
    deleted_after_a_rename(true);
}

#[test]
fn histories_at_both_names_of_an_interrupted_migration_go() {
    deleted_after_a_rename(false);
}

#[test]
fn histories_of_views_old_writers_and_scratch_checkouts_go() {
    let fixture = Fixture::new();
    let others = bystanders(&fixture);
    let (plan, task) = (&fixture.task.plan_id, &fixture.task.id);
    let writer = format!("{task}-g0");
    let names = [
        (CheckoutIdentity::view(task, "review", 0, 1), "view", false),
        (CheckoutIdentity::writer(task, 0), writer.as_str(), true),
        (CheckoutIdentity::resume(task, 0), "resume", false),
        (CheckoutIdentity::base(plan, "other"), "base", false),
    ]
    .map(|(identity, name, present)| register(&fixture, &identity, name, present));
    keep_names(&fixture, &names);
    keep_names(&fixture, &[legacy_base_name(plan, "t1")]);

    fixture.delete(false).unwrap();

    fixture.assert_gone();
    assert_eq!(antislop_references(&fixture), others);
}

#[test]
fn a_history_git_cannot_delete_fails_the_deletion_until_it_can() {
    let fixture = Fixture::new();
    let others = bystanders(&fixture);
    let reference = view_reference(&fixture, &fixture.task.checkout);
    keep(&fixture, &reference);
    let lock = fixture
        .project
        .join(".git")
        .join(format!("{reference}.lock"));
    fs::write(&lock, "").unwrap();

    let error = fixture.delete(false).unwrap_err().to_string();

    assert!(error.contains(&reference), "{error}");
    assert!(
        fixture
            .core
            .store
            .conversation(&fixture.conversation)
            .is_ok()
    );
    assert!(!fixture.checkout().exists());
    fs::remove_file(lock).unwrap();
    fixture.delete(false).unwrap();
    fixture.assert_gone();
    assert_eq!(antislop_references(&fixture), others);
}

fn git_commands_of_deletion(views: u32) -> usize {
    let fixture = Fixture::new();
    for round in 0..views {
        let identity = CheckoutIdentity::view(&fixture.task.id, "review", 0, round);
        register(&fixture, &identity, &format!("view-{round}"), false);
    }
    test_observation::take();
    fixture.delete(false).unwrap();
    test_observation::take().commands
}

#[test]
fn names_without_a_history_cost_no_git_commands() {
    assert_eq!(git_commands_of_deletion(24), git_commands_of_deletion(1));
}
