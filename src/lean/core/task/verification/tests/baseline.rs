use super::*;
use crate::lean::code_review::Private;
use crate::lean::git::worktree_lock::{hold_worktrees, wait_until, worktree_waiters};
use crate::lean::store::runtime_moves::Relocation;
use std::os::unix::fs::symlink;

#[path = "baseline/denied.rs"]
mod denied;

fn baseline_of(state: &Path) -> PathBuf {
    state.canonicalize().unwrap().join("verification/baseline")
}

/// Runs a check that fails on a new base and result, so that the base is checked.
fn check_base(fixture: &Fixture, label: &str) -> Result<Option<Report>> {
    let base = fixture.commit(&format!("broken base {label}\n"));
    let result = fixture.commit(&format!("broken result {label}\n"));
    fixture.core.verify_result(
        &[fixture.command()],
        fixture.subject(&base, &result),
        &AtomicBool::new(false),
        &|_| (),
    )
}

fn assert_checks_base(fixture: &Fixture, label: &str) {
    let report = check_base(fixture, label).unwrap().unwrap();
    let log = report.checks[0].base_failure.as_ref().unwrap();
    let checked = fs::read_to_string(log).unwrap();
    assert_eq!(checked, format!("broken base {label}\n"));
}

fn with_baseline() -> (Fixture, PathBuf) {
    let fixture = fixture();
    assert_checks_base(&fixture, "first");
    let baseline = baseline_of(&fixture.core.state);
    (fixture, baseline)
}

/// Ignores `pattern` in every checkout of the project.
fn ignore(fixture: &Fixture, pattern: &str) {
    let info = fixture.project.join(".git/info");
    fs::create_dir_all(&info).unwrap();
    fs::write(info.join("exclude"), pattern).unwrap();
}

/// Prunes while the baseline is away, which drops its entry.
fn prune_without(fixture: &Fixture, baseline: &Path) {
    let away = fixture.directory.path().join("away");
    fs::rename(baseline, &away).unwrap();
    git::ok(&fixture.project, &["worktree", "prune"]).unwrap();
    assert!(!fixture.project.join(".git/worktrees/baseline").exists());
    fs::rename(&away, baseline).unwrap();
}

/// A user's worktree with staged work.
fn worktree_of_user(fixture: &Fixture, name: &str) -> PathBuf {
    let path = fixture.directory.path().join("mine").join(name);
    git::add_worktree(&fixture.project, &path, "mine", &fixture.base).unwrap();
    fs::write(path.join("staged"), "staged").unwrap();
    git::ok(&path, &["add", "staged"]).unwrap();
    path
}

fn work(path: &Path) -> Vec<String> {
    [
        &["symbolic-ref", "HEAD"][..],
        &["rev-parse", "HEAD"],
        &["diff", "--cached"],
    ]
    .iter()
    .map(|args| git::ok(path, args).unwrap())
    .collect()
}

/// Every path at and below `path` with its content, without following symlinks.
fn content(path: &Path) -> Vec<(PathBuf, Vec<u8>)> {
    let metadata = fs::symlink_metadata(path).unwrap();
    if metadata.is_symlink() {
        let target = fs::read_link(path).unwrap();
        return vec![(path.into(), target.into_os_string().into_encoded_bytes())];
    }
    if metadata.is_file() {
        return vec![(path.into(), fs::read(path).unwrap())];
    }
    let entries = fs::read_dir(path).unwrap();
    let mut paths: Vec<_> = entries.map(|entry| entry.unwrap().path()).collect();
    paths.sort();
    let mut all = vec![(path.to_path_buf(), Vec::new())];
    all.extend(paths.iter().flat_map(|path| content(path)));
    all
}

/// The check names `refused` and leaves `kept` as it is; without `refused` the
/// next check continues.
fn assert_refused(fixture: &Fixture, refused: &Path, why: &str, kept: &Path) {
    let before = (content(refused), content(kept), git::head(kept).ok());
    let error = check_base(fixture, "refused").unwrap_err().to_string();
    let named = format!("left {} untouched: ", refused.display());
    assert!(error.contains(&named), "{error}");
    assert!(error.contains(why), "{error}");
    assert!(error.contains("Move or remove it"), "{error}");
    let after = (content(refused), content(kept), git::head(kept).ok());
    assert_eq!(after, before);
    if fs::symlink_metadata(refused).unwrap().is_dir() {
        fs::remove_dir_all(refused).unwrap();
    } else {
        fs::remove_file(refused).unwrap();
    }
    assert_checks_base(fixture, "cleared");
}

/// A fixture whose `verification` directory has no baseline yet.
fn empty_place() -> (Fixture, PathBuf) {
    let fixture = fixture();
    let baseline = baseline_of(&fixture.core.state);
    fs::create_dir_all(baseline.parent().unwrap()).unwrap();
    (fixture, baseline)
}

#[test]
fn a_pruned_baseline_is_created_again_and_then_reused_with_its_build_output() {
    let (fixture, baseline) = with_baseline();
    prune_without(&fixture, &baseline);

    assert_checks_base(&fixture, "recreated");

    ignore(&fixture, "build/\n");
    fs::create_dir(baseline.join("build")).unwrap();
    fs::write(baseline.join("build/output"), "built").unwrap();
    assert_checks_base(&fixture, "reused");
    assert!(baseline.join("build/output").exists());
}

#[test]
fn a_cancelled_wait_for_the_worktree_lock_ends_the_check() {
    let fixture = fixture();
    let cancel = Arc::new(AtomicBool::new(false));
    let held = hold_worktrees(&fixture.project);

    let report = std::thread::scope(|scope| {
        let checking =
            scope.spawn(|| git::cancelled_by(&cancel, || check_base(&fixture, "cancelled")));
        wait_until("the check does not wait", || {
            worktree_waiters(&fixture.project) == 1
        });
        cancel.store(true, Ordering::SeqCst);
        checking.join().unwrap().unwrap()
    });

    assert!(report.is_none());
    assert!(!baseline_of(&fixture.core.state).exists());
    drop(held);
    assert_checks_base(&fixture, "later");
}

#[test]
fn a_worktree_that_took_over_the_entry_keeps_its_work() {
    let (fixture, baseline) = with_baseline();
    prune_without(&fixture, &baseline);
    let other = worktree_of_user(&fixture, "baseline");
    assert!(
        fs::read_to_string(baseline.join(".git")).unwrap()
            == fs::read_to_string(other.join(".git")).unwrap()
    );
    let before = work(&other);

    assert_checks_base(&fixture, "recreated");

    assert_eq!(work(&other), before);
    assert_checks_base(&fixture, "reused");
}

#[test]
fn a_symlink_or_a_file_at_the_baseline_is_left_alone() {
    let (fixture, baseline) = empty_place();
    let other = worktree_of_user(&fixture, "other");
    symlink(&other, &baseline).unwrap();
    assert_refused(&fixture, &baseline, "it is a symlink", &other);
    fs::remove_dir_all(&baseline).unwrap();

    fs::write(&baseline, "a file").unwrap();
    assert_refused(&fixture, &baseline, "it is not a directory", &baseline);
}

#[test]
fn a_symlinked_verification_directory_is_left_alone() {
    let fixture = fixture();
    let elsewhere = fixture.directory.path().join("elsewhere");
    let other = elsewhere.join("baseline");
    git::add_worktree(&fixture.project, &other, "other", &fixture.base).unwrap();
    let verification = fixture
        .core
        .state
        .canonicalize()
        .unwrap()
        .join("verification");
    symlink(&elsewhere, &verification).unwrap();

    assert_refused(&fixture, &verification, "it is a symlink", &other);
}

#[test]
fn another_repository_at_the_baseline_is_left_alone() {
    let (fixture, baseline) = empty_place();
    fs::create_dir(&baseline).unwrap();
    git::ok(&baseline, &["init", "-q"]).unwrap();
    fs::write(baseline.join("own"), "own").unwrap();
    git::commit_all(&baseline, git::CommitPurpose::TestFixture).unwrap();
    assert_refused(&fixture, &baseline, "it has no .git file", &baseline);
    fs::remove_dir_all(&baseline).unwrap();

    let repository = fixture.directory.path().join("separate");
    fs::create_dir(&repository).unwrap();
    git::ok(&repository, &["init", "-q"]).unwrap();
    fs::write(repository.join("own"), "own").unwrap();
    let commit = git::commit_all(&repository, git::CommitPurpose::TestFixture).unwrap();
    git::add_worktree(&repository, &baseline, "separate", &commit).unwrap();
    let entry = repository.canonicalize().unwrap().join(".git/worktrees");
    let entry = entry.join("baseline");
    let why = format!("its .git file leads to {}, which is not", entry.display());
    assert_refused(&fixture, &baseline, &why, &baseline);
}

/// A review of the project before it had a Git repository made the baseline.
#[test]
fn a_baseline_of_a_private_review_repository_is_replaced() {
    for deleted in [false, true] {
        let (fixture, baseline) = empty_place();
        let unversioned = tempfile::tempdir().unwrap();
        let state = fixture.core.state.canonicalize().unwrap();
        let private = Private::of(&state, "session");
        private.create(unversioned.path()).unwrap();
        git::add_detached(private.path(), &baseline, "HEAD").unwrap();
        if deleted {
            private.discard().unwrap();
        }

        assert_checks_base(&fixture, "project");

        assert_eq!(private.exists(), !deleted);
    }
}

#[test]
fn a_directory_without_a_git_file_is_left_alone() {
    let (fixture, baseline) = empty_place();
    fs::create_dir(&baseline).unwrap();
    fs::write(baseline.join("notes"), "notes").unwrap();

    assert_refused(&fixture, &baseline, "it has no .git file", &baseline);
}

#[test]
fn a_users_worktree_moved_to_the_baseline_is_left_alone() {
    for pruned in [false, true] {
        let (fixture, baseline) = empty_place();
        let mine = worktree_of_user(&fixture, "other");
        fs::rename(&mine, &baseline).unwrap();
        let why = if pruned {
            git::ok(&fixture.project, &["worktree", "prune"]).unwrap();
            "Git no longer registers it".to_owned()
        } else {
            let root = fixture.directory.path().canonicalize().unwrap();
            format!(
                "Git registers its worktree at {}",
                root.join("mine/other").display()
            )
        };

        assert_refused(&fixture, &baseline, &why, &baseline);
    }
}

#[test]
fn an_interrupted_removal_is_finished_by_the_next_check() {
    let (fixture, baseline) = with_baseline();
    for left in [Some(".git"), None] {
        prune_without(&fixture, &baseline);
        for entry in fs::read_dir(&baseline).unwrap() {
            let entry = entry.unwrap();
            if Some(entry.file_name().to_str().unwrap()) != left {
                fs::remove_file(entry.path()).unwrap();
            }
        }
        assert_eq!(
            fs::read_dir(&baseline).unwrap().count(),
            usize::from(left.is_some())
        );

        assert_checks_base(&fixture, left.unwrap_or("empty"));
    }
}

/// Renames the state directory without the marker a rename by antislop leaves.
fn move_state(fixture: Fixture) -> (Fixture, PathBuf) {
    let Fixture {
        directory,
        core,
        project,
        worktree,
        base,
        steps,
    } = fixture;
    drop(core);
    let former = baseline_of(&directory.path().join("state"));
    let moved = directory.path().join("moved");
    fs::rename(directory.path().join("state"), &moved).unwrap();
    let config = Config::from_toml(include_str!("../../../../../../examples/antislop.toml"));
    let core = Core::open(&moved, config.unwrap()).unwrap();
    let fixture = Fixture {
        directory,
        core,
        project,
        worktree,
        base,
        steps,
    };
    (fixture, former)
}

#[test]
fn a_state_directory_moved_by_hand_keeps_its_baseline() {
    let (fixture, baseline) = with_baseline();
    ignore(&fixture, "output\n");
    fs::write(baseline.join("output"), "built").unwrap();

    let (fixture, former) = move_state(fixture);

    assert_checks_base(&fixture, "moved");
    let baseline = baseline_of(&fixture.core.state);
    assert_eq!(
        fs::read_to_string(baseline.join("output")).unwrap(),
        "built"
    );
    assert!(!former.exists());
}

#[test]
fn a_former_path_that_is_taken_again_is_allowed_while_recorded() {
    let (fixture, _) = with_baseline();
    let (fixture, former) = move_state(fixture);
    fs::create_dir_all(&former).unwrap();
    let baseline = baseline_of(&fixture.core.state);
    let error = check_base(&fixture, "unrecorded").unwrap_err().to_string();
    assert!(error.contains("Git registers its worktree at"), "{error}");
    let relocation = Relocation {
        former: former.parent().unwrap().parent().unwrap(),
        current: baseline.parent().unwrap().parent().unwrap(),
        repairs: std::slice::from_ref(&baseline),
        moved: &[],
    };
    fixture.core.store.record_relocation(&relocation).unwrap();

    assert_checks_base(&fixture, "recorded");
}

#[test]
fn an_entry_left_by_a_deleted_worktree_is_reported_until_a_prune() {
    let (fixture, baseline) = with_baseline();
    prune_without(&fixture, &baseline);
    let other = worktree_of_user(&fixture, "baseline");
    fs::remove_dir_all(&other).unwrap();
    let before = content(&baseline);

    let error = check_base(&fixture, "taken").unwrap_err().to_string();

    assert!(error.contains(&baseline.display().to_string()), "{error}");
    assert!(error.contains("Git registers its worktree at"), "{error}");
    assert_eq!(content(&baseline), before);
    git::ok(&fixture.project, &["worktree", "prune"]).unwrap();
    assert_checks_base(&fixture, "pruned");
}

#[test]
fn build_output_is_reused_until_it_is_too_large() {
    let (fixture, baseline) = with_baseline();
    ignore(&fixture, "build/\n");
    let output = baseline.join("build/output");
    fs::create_dir(output.parent().unwrap()).unwrap();
    fs::write(&output, "small").unwrap();
    assert_checks_base(&fixture, "small");
    assert!(output.exists());

    // Sparse: it has the size and takes no space.
    let file = fs::File::create(&output).unwrap();
    file.set_len(10_000_000_001).unwrap();
    assert_checks_base(&fixture, "large");
    assert!(!output.exists());
    assert!(baseline.join("state.txt").exists());
}
