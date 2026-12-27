//! The user has a file where main has a directory, or the reverse.
use super::restore::{backups, state, with_mode};
use super::*;
use std::fs;

/// How the user replaced something, and the file a merge must not lose.
type Case = (fn(&Path), &'static str);

const FILE_FOR_DIRECTORY: [Case; 4] = [
    (untracked_file, "d"),
    (staged_file, "d"),
    (staged_and_edited_file, "d"),
    (only_staged_file, "d"),
];
const DIRECTORY_FOR_FILE: [Case; 5] = [
    (untracked_directory, "f/mine.txt"),
    (ignored_directory, "f/secret.env"),
    (only_staged_directory, "f/mine.txt"),
    (repository, "f/"),
    (nested_repository, "f/nested/"),
];

pub(super) fn add_file(path: &Path, name: &str) {
    let file = path.join(name);
    fs::create_dir_all(file.parent().unwrap()).unwrap();
    fs::write(file, format!("{name}\n")).unwrap();
}

fn untracked_file(path: &Path) {
    fs::remove_dir_all(path.join("d")).unwrap();
    add_file(path, "d");
}

fn staged_file(path: &Path) {
    untracked_file(path);
    run(path, &["add", "--all"]);
}

fn staged_and_edited_file(path: &Path) {
    staged_file(path);
    fs::write(path.join("d"), "newer\n").unwrap();
}

/// The directory is back on disk, so only the index holds the file.
fn only_staged_file(path: &Path) {
    staged_file(path);
    fs::remove_file(path.join("d")).unwrap();
    add_file(path, "d/x");
}

fn untracked_directory(path: &Path) {
    fs::remove_file(path.join("f")).unwrap();
    add_file(path, "f/mine.txt");
}

fn ignored_directory(path: &Path) {
    exclude(path, "secret.env");
    fs::remove_file(path.join("f")).unwrap();
    add_file(path, "f/secret.env");
}

/// The file is back on disk, so only the index holds the directory.
fn only_staged_directory(path: &Path) {
    untracked_directory(path);
    run(path, &["add", "--all"]);
    fs::remove_dir_all(path.join("f")).unwrap();
    add_file(path, "f");
}

fn repository(path: &Path) {
    untracked_directory(path);
    run(&path.join("f"), &["init"]);
}

fn nested_repository(path: &Path) {
    fs::remove_file(path.join("f")).unwrap();
    add_file(path, "f/nested/mine.txt");
    run(&path.join("f/nested"), &["init"]);
}

/// Main has `d/x` and `f`; `session` and `user` start from there.
pub(super) fn from_main(
    session: impl FnOnce(&Path),
    user: impl FnOnce(&Path),
) -> tempfile::TempDir {
    let directory = repo();
    let path = directory.path();
    add_file(path, "d/x");
    add_file(path, "f");
    run(path, &["add", "."]);
    run(path, &["commit", "-m", "directory and file"]);
    branch_off(path, session, user);
    directory
}

/// The session's `locked/new.txt` is also staged in the checkout of main,
/// where `replace` acts for the user.
fn fixture(session: impl FnOnce(&Path), replace: impl FnOnce(&Path)) -> tempfile::TempDir {
    let session = |path: &Path| {
        session(path);
        add_file(path, "locked/new.txt");
        add_file(path, "blocked/file.txt");
    };
    from_main(session, |path| {
        add_file(path, "locked/new.txt");
        run(path, &["add", "."]);
        replace(path);
    })
}

fn delete_both(path: &Path) {
    fs::remove_dir_all(path.join("d")).unwrap();
    fs::remove_file(path.join("f")).unwrap();
}

fn contents(path: &Path) -> [Option<Vec<u8>>; 6] {
    [
        "d",
        "d/x",
        "f",
        "f/mine.txt",
        "f/secret.env",
        "f/nested/mine.txt",
    ]
    .map(|name| fs::read(path.join(name)).ok())
}

fn assert_refused(
    session: impl FnOnce(&Path),
    (replace, named): Case,
    merge: impl FnOnce(&Path) -> Result<SessionMergeOutcome>,
) {
    let directory = fixture(session, replace);
    assert_kept(directory.path(), named, merge);
}

/// The `merge` names a file and leaves everything as it was.
pub(super) fn assert_kept(
    path: &Path,
    named: &str,
    merge: impl FnOnce(&Path) -> Result<SessionMergeOutcome>,
) {
    let before = (state(path), contents(path));

    let outcome = merge(path).unwrap();

    let SessionMergeOutcome::Failed { details } = outcome else {
        panic!("{named}: {outcome:?}");
    };
    assert_eq!((state(path), contents(path)), before, "{details}");
    assert!(details.contains("unstage"), "{details}");
    assert!(details.ends_with(&format!(": {named}")), "{details}");
    assert_eq!(backups(path), "");
}

#[test]
fn a_file_in_place_of_a_directory_is_kept() {
    for case in FILE_FOR_DIRECTORY {
        assert_refused(delete_both, case, |path| merge(path, BRANCH));
    }
}

#[test]
fn a_directory_in_place_of_a_file_is_kept() {
    for case in DIRECTORY_FOR_FILE {
        assert_refused(delete_both, case, |path| merge(path, BRANCH));
    }
}

#[test]
fn both_are_kept_when_the_local_files_cannot_be_set_aside() {
    for case in [FILE_FOR_DIRECTORY[1], DIRECTORY_FOR_FILE[2]] {
        assert_refused(delete_both, case, |path| {
            with_mode(&path.join("locked"), 0o500, || merge(path, BRANCH))
        });
    }
}

#[test]
fn both_are_kept_when_git_refuses_the_update() {
    for case in [FILE_FOR_DIRECTORY[0], DIRECTORY_FOR_FILE[0]] {
        assert_refused(delete_both, case, |path| {
            add_file(path, "blocked");
            let outcome = merge(path, BRANCH);
            fs::remove_file(path.join("blocked")).unwrap();
            outcome
        });
    }
}

#[test]
fn both_are_named_before_a_conflict_is_reported() {
    let edit = |path: &Path| {
        fs::write(path.join("d/x"), "session\n").unwrap();
        fs::write(path.join("f"), "session\n").unwrap();
    };
    for case in [FILE_FOR_DIRECTORY[0], DIRECTORY_FOR_FILE[0]] {
        assert_refused(edit, case, |path| merge(path, BRANCH));
    }
}

fn assert_merged(session: impl FnOnce(&Path), replace: impl FnOnce(&Path)) -> tempfile::TempDir {
    let directory = fixture(session, replace);
    let outcome = merge(directory.path(), BRANCH).unwrap();
    assert!(
        matches!(outcome, SessionMergeOutcome::Succeeded { .. }),
        "{outcome:?}"
    );
    directory
}

#[test]
fn neither_stops_a_session_that_leaves_the_path_alone() {
    let directory = assert_merged(
        |_| {},
        |path| {
            staged_file(path);
            untracked_directory(path);
        },
    );
    assert_eq!(read(directory.path(), "d"), "d\n");
    assert_eq!(read(directory.path(), "f/mine.txt"), "f/mine.txt\n");
}

#[test]
fn an_empty_directory_does_not_stop_the_merge() {
    assert_merged(delete_both, |path| {
        fs::remove_file(path.join("f")).unwrap();
        fs::create_dir(path.join("f")).unwrap();
    });
}

/// Such a file is set aside and put back like any other local file.
#[test]
fn a_file_the_session_adds_as_well_does_not_stop_the_merge() {
    let directory = assert_merged(untracked_directory, untracked_directory);
    assert_eq!(read(directory.path(), "f/mine.txt"), "f/mine.txt\n");
}

#[test]
fn a_submodule_moved_by_the_session_and_the_user_does_not_stop_the_merge() {
    let source = repo();
    let first = run(source.path(), &["rev-parse", "HEAD"]);
    run(source.path(), &["commit", "--allow-empty", "-m", "second"]);
    let directory = repo();
    let path = directory.path();
    let submodule = path.join("s");
    let url = source.path().to_str().unwrap();
    run(path, &["clone", "--quiet", url, "s"]);
    run(&submodule, &["checkout", "--quiet", &first]);
    run(path, &["add", "s"]);
    run(path, &["commit", "-m", "submodule"]);
    let second = |_: &Path| {
        run(&submodule, &["checkout", "--quiet", "main"]);
    };
    branch_off(path, second, |_| add_file(&submodule, "mine.txt"));

    let outcome = merge(path, BRANCH).unwrap();

    assert!(
        matches!(&outcome, SessionMergeOutcome::Succeeded { combined, .. } if combined == &["s"]),
        "{outcome:?}"
    );
    assert_eq!(read(path, "s/mine.txt"), "mine.txt\n");
}
