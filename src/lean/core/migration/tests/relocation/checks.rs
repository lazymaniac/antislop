use super::*;
use crate::lean::core::task::verification::{Report as Checked, Subject};

fn worker(fixture: &Fixture, name: &str) -> PathBuf {
    let path = fixture.root.join(name);
    git::add_worktree(&fixture.project, &path, name, &fixture.commit).unwrap();
    path
}

fn commit(worker: &Path, data: &str) -> String {
    fs::write(worker.join("data"), data).unwrap();
    git::commit_all(worker, git::CommitPurpose::TestFixture).unwrap()
}

/// Runs one failing check, so that the base is checked too.
fn failing_check(core: &Core, fixture: &Fixture, worker: &Path) -> Checked {
    let base = git::head(worker).unwrap();
    let result = commit(worker, "broken");
    let subject = Subject {
        project: &fixture.project,
        worktree: worker,
        base: &base,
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

    let report = failing_check(&core, &fixture, &worker(&fixture, "worker"));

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

/// Checks a base that no check has seen and returns it.
fn assert_checks_base(core: &Core, fixture: &Fixture, label: &str) -> String {
    let worker = worker(fixture, label);
    let base = commit(&worker, label);
    let report = failing_check(core, fixture, &worker);
    let at_base = report.checks[0].base_failure.as_ref().unwrap();
    assert_eq!(fs::read_to_string(at_base).unwrap(), label);
    base
}

fn baseline(fixture: &Fixture) -> PathBuf {
    fixture.state.join("verification/baseline")
}

/// A renamed state directory whose baseline holds build output that Git ignores.
fn renamed_with_baseline() -> Fixture {
    let mut fixture = Fixture::new(1);
    let info = fixture.project.join(".git/info");
    fs::create_dir_all(&info).unwrap();
    fs::write(info.join("exclude"), "output\n").unwrap();
    let core = Core::open(&fixture.state, config()).unwrap();
    assert_checks_base(&core, &fixture, "first");
    fs::write(baseline(&fixture).join("output"), "built").unwrap();
    drop(core);
    rename_state(&mut fixture);
    fixture
}

fn assert_kept_output(fixture: &Fixture) {
    let output = baseline(fixture).join("output");
    assert_eq!(fs::read_to_string(output).unwrap(), "built");
}

fn assert_registered_in_place(fixture: &Fixture) {
    let path = baseline(fixture);
    assert_eq!(Path::new(&registered_at(&path)), path.join(".git"));
    assert!(pending(fixture).is_empty());
}

/// The notices about `verification` after the first `seen` ones.
fn reports_since(core: &Core, fixture: &Fixture, seen: usize) -> Vec<String> {
    let mut reports = notices(core, &fixture.conversation).split_off(seen);
    reports.retain(|text| text.contains("verification"));
    reports
}

#[test]
fn a_renamed_baseline_is_repaired_and_keeps_its_build_output() {
    let fixture = renamed_with_baseline();
    let core = Core::open(&fixture.state, config()).unwrap();
    prune_worktrees(&core.store, &fixture.project).unwrap();

    let base = assert_checks_base(&core, &fixture, "moved");

    assert_eq!(git::head(&baseline(&fixture)).unwrap(), base);
    assert_registered_in_place(&fixture);
    assert_kept_output(&fixture);
    assert!(reports_since(&core, &fixture, 0).is_empty());
}

#[test]
fn a_refused_baseline_repair_is_retried_while_checks_go_on() {
    let fixture = renamed_with_baseline();
    let path = baseline(&fixture);
    let gone = fixture.root.join("gone");
    git::add_worktree(&fixture.project, &gone, "gone", &fixture.commit).unwrap();
    fs::remove_dir_all(&gone).unwrap();
    refuse_repair(&path, true);
    let core = Core::open(&fixture.state, config()).unwrap();

    let reports = reports_since(&core, &fixture, 0);
    let named = format!("{} still needs its Git link repaired: ", path.display());
    assert_eq!(reports.len(), 1, "{reports:?}");
    assert!(reports[0].starts_with(&named), "{reports:?}");
    prune_worktrees(&core.store, &fixture.project).unwrap();
    assert!(admin(&path).join("index").exists(), "it was pruned");
    assert!(git::is_registered_worktree(&fixture.project, &gone).unwrap());
    let base = assert_checks_base(&core, &fixture, "pending");
    assert_eq!(git::head(&path).unwrap(), base);
    assert_eq!(pending(&fixture), [path.to_str().unwrap()]);
    drop(core);

    refuse_repair(&path, false);
    let core = Core::open(&fixture.state, config()).unwrap();

    assert_registered_in_place(&fixture);
    assert_kept_output(&fixture);
    drop(core);
}

#[test]
fn a_baseline_of_an_unreachable_repository_is_repaired_once_it_returns() {
    let fixture = renamed_with_baseline();
    let repository = fixture.project.join(".git");
    let away = fixture.root.join("away");
    fs::rename(&repository, &away).unwrap();

    fixture.migrate();

    let waited = baseline(&fixture).to_str().unwrap().to_owned();
    assert!(pending(&fixture).contains(&waited));
    fs::rename(&away, &repository).unwrap();
    fixture.migrate();
    assert_registered_in_place(&fixture);
    assert_kept_output(&fixture);
}

#[test]
fn a_removed_baseline_is_no_longer_waited_for() {
    for removed in ["verification", "verification/baseline"] {
        let fixture = renamed_with_baseline();
        let path = baseline(&fixture);
        let metadata = admin(&path);
        refuse_repair(&path, true);
        let core = Core::open(&fixture.state, config()).unwrap();
        assert_eq!(pending(&fixture), [path.to_str().unwrap()]);
        let seen = notices(&core, &fixture.conversation).len();
        drop(core);
        fs::remove_dir_all(fixture.state.join(removed)).unwrap();

        let core = Core::open(&fixture.state, config()).unwrap();

        assert!(pending(&fixture).is_empty(), "{removed}");
        assert!(reports_since(&core, &fixture, seen).is_empty());
        prune_worktrees(&core.store, &fixture.project).unwrap();
        assert!(!metadata.exists(), "pruning is still stopped");
    }
}

#[test]
fn a_baseline_without_git_metadata_is_not_reported_and_is_created_again() {
    let fixture = renamed_with_baseline();
    fs::remove_dir_all(admin(&baseline(&fixture))).unwrap();

    let core = Core::open(&fixture.state, config()).unwrap();

    assert!(reports_since(&core, &fixture, 0).is_empty());
    assert!(pending(&fixture).is_empty());
    assert_checks_base(&core, &fixture, "recreated");
}

#[test]
fn a_symlinked_verification_directory_is_not_looked_through() {
    for recorded in [false, true] {
        let fixture = renamed_with_baseline();
        let path = baseline(&fixture);
        if recorded {
            refuse_repair(&path, true);
            fixture.migrate();
            refuse_repair(&path, false);
        }
        let verification = fixture.state.join("verification");
        let target = fixture.root.join("elsewhere");
        fs::rename(&verification, &target).unwrap();
        symlink(&target, &verification).unwrap();
        let other = target.join("baseline");
        let registered = registered_at(&other);

        let reports = fixture.migrate();

        assert_eq!(fs::read_link(&verification).unwrap(), target);
        assert_eq!(registered_at(&other), registered);
        assert_kept_output(&fixture);
        let why = format!("{} is not a real directory", verification.display());
        let named = reports.iter().any(|report| report.text.contains(&why));
        assert_eq!(named, recorded, "{reports:?}");
        let waited: &[&str] = if recorded {
            &[path.to_str().unwrap()]
        } else {
            &[]
        };
        assert_eq!(pending(&fixture), waited);
        assert_eq!(reports.len(), usize::from(recorded), "{reports:?}");
    }
}
