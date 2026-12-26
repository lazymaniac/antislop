use super::*;
use crate::lean::core::task::verification::{Report as Checked, Subject};

/// Runs one failing check, so that the base is checked too.
fn failing_check(core: &Core, fixture: &Fixture) -> Checked {
    let worker = fixture.root.join("worker");
    git::add_worktree(&fixture.project, &worker, "worker", &fixture.commit).unwrap();
    fs::write(worker.join("data"), "broken").unwrap();
    let result = git::commit_all(&worker, git::CommitPurpose::TestFixture).unwrap();
    let subject = Subject {
        project: &fixture.project,
        worktree: &worker,
        base: &fixture.commit,
        result: &result,
    };
    core.verify_result(
        &["cat data; false".to_owned()],
        subject,
        &AtomicBool::new(false),
        &|_| (),
    )
    .unwrap()
    .unwrap()
}

#[test]
fn a_first_baseline_keeps_a_checkout_that_waits_for_repair() {
    let mut fixture = Fixture::new(1);
    let stuck = dirty_checkout(&fixture, "worktrees", "stuck");
    let before = work(&stuck);
    rename_state(&mut fixture);
    let stuck = fixture.worktree("stuck");
    refuse_repair(&stuck, true);
    let metadata = admin(&stuck);
    let core = Core::open(&fixture.state, config()).unwrap();

    let report = failing_check(&core, &fixture);

    let at_base = report.checks[0].base_failure.as_ref().unwrap();
    assert_eq!(fs::read_to_string(at_base).unwrap(), "original");
    assert_eq!(pending(&fixture), [stuck.to_str().unwrap()]);
    assert!(metadata.join("index").exists(), "the index was pruned");
    drop(core);

    refuse_repair(&stuck, false);
    let core = Core::open(&fixture.state, config()).unwrap();

    assert!(pending(&fixture).is_empty());
    assert_checkout(&stuck, &before);
    drop(core);
}
