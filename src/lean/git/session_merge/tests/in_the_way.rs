//! The session writes a path where Git drops the user's files without refusing.
use super::replaced::{add_file, assert_kept, from_main};
use super::*;
use std::collections::BTreeMap;
use std::ffi::OsString;
use std::fs;

fn stage(path: &Path, name: &str) {
    add_file(path, name);
    run(path, &["add", "--all"]);
}

fn file_for_directory(path: &Path) {
    fs::remove_dir_all(path.join("d")).unwrap();
    stage(path, "d");
}

#[test]
fn a_staged_file_is_kept() {
    type Change = fn(&Path);
    let cases: [(Change, Change, &str); 5] = [
        (
            |path| add_file(path, "g"),
            |path| stage(path, "g/mine"),
            "g/mine",
        ),
        (file_for_directory, |path| stage(path, "d/mine"), "d/mine"),
        (|path| add_file(path, "g/new"), |path| stage(path, "g"), "g"),
        (|path| add_file(path, "d/new"), file_for_directory, "d"),
        (
            |path| add_file(path, "g"),
            |path| {
                stage(path, "g/mine");
                fs::remove_dir_all(path.join("g")).unwrap();
            },
            "g/mine",
        ),
    ];
    for (session, user, named) in cases {
        let directory = from_main(session, user);
        assert_kept(directory.path(), named, |path| merge(path, BRANCH));
    }
}

#[test]
fn a_staged_file_beside_an_added_one_does_not_stop_the_merge() {
    let directory = from_main(|path| add_file(path, "g/new"), |path| stage(path, "g/mine"));
    let path = directory.path();

    let outcome = merge(path, BRANCH).unwrap();

    assert_eq!(outcome, merged(run(path, &["rev-parse", "main"])));
    assert_eq!(run(path, &["status", "--porcelain"]), "A  g/mine");
}

/// Whether the disk takes `BASE.TXT` for `base.txt`.
fn ignores_case(path: &Path) -> bool {
    path.join("BASE.TXT").exists()
}

#[test]
fn a_file_in_a_directory_of_another_case_is_kept() {
    let delete = |path: &Path| fs::remove_file(path.join("f")).unwrap();
    let untracked = |path: &Path| {
        delete(path);
        add_file(path, "F/mine.txt");
    };
    let staged = |path: &Path| {
        untracked(path);
        run(path, &["add", "F/mine.txt"]);
    };
    for user in [&untracked as &dyn Fn(&Path), &staged] {
        let directory = from_main(delete, user);
        if ignores_case(directory.path()) {
            assert_kept(directory.path(), "F/mine.txt", |path| merge(path, BRANCH));
        }
    }
}

#[test]
fn a_staged_file_in_the_way_in_another_case_is_kept() {
    let directory = from_main(|path| add_file(path, "g"), |path| stage(path, "G/mine"));
    if ignores_case(directory.path()) {
        assert_kept(directory.path(), "G/mine", |path| merge(path, BRANCH));
    }
}

/// Main has a submodule at `d/s`. The session puts a file at `replaced`, and
/// `user` changes the submodule.
fn submodule(replaced: &str, user: impl FnOnce(&Path)) -> tempfile::TempDir {
    let source = repo();
    let directory = repo();
    let path = directory.path();
    let url = source.path().to_str().unwrap();
    let allow = ["-c", "protocol.file.allow=always", "submodule"];
    let add = [&allow[..], &["add", "--quiet", url, "d/s"]].concat();
    run(path, &add);
    run(path, &["commit", "-m", "submodule"]);
    let session = |path: &Path| {
        fs::remove_dir_all(path.join(replaced)).unwrap();
        add_file(path, replaced);
    };
    branch_off(path, session, |path| {
        let update = [&allow[..], &["update", "--quiet", "--init"]].concat();
        run(path, &update);
        user(&path.join("d/s"));
    });
    directory
}

fn git_directory(submodule: &Path) -> PathBuf {
    run(submodule, &["rev-parse", "--absolute-git-dir"]).into()
}

/// The repository is in the submodule, not below `.git/modules`.
fn own_repository(submodule: &Path) {
    let repository = git_directory(submodule);
    fs::remove_file(submodule.join(".git")).unwrap();
    fs::rename(repository, submodule.join(".git")).unwrap();
    run(
        submodule,
        &["--work-tree=.", "config", "--unset", "core.worktree"],
    );
}

fn not_initialised(submodule: &Path) {
    fs::remove_dir_all(submodule).unwrap();
    fs::create_dir(submodule).unwrap();
}

/// The names in the submodule, with the content of those that are files.
fn entries(path: &Path) -> BTreeMap<OsString, Option<Vec<u8>>> {
    fs::read_dir(path.join("d/s"))
        .unwrap()
        .map(|entry| entry.unwrap())
        .map(|entry| (entry.file_name(), fs::read(entry.path()).ok()))
        .collect()
}

fn assert_submodule_kept(replaced: &str, user: fn(&Path)) {
    let directory = submodule(replaced, user);
    let before = entries(directory.path());
    assert_kept(directory.path(), "d/s/", |path| merge(path, BRANCH));
    assert_eq!(entries(directory.path()), before);
}

fn untracked(submodule: &Path) {
    add_file(submodule, "mine.txt");
}

fn edited(submodule: &Path) {
    fs::write(submodule.join("base.txt"), "edited\n").unwrap();
}

#[test]
fn a_submodule_with_an_untracked_file_is_kept() {
    for replaced in ["d/s", "d"] {
        assert_submodule_kept(replaced, untracked);
    }
}

#[test]
fn a_submodule_with_an_ignored_file_is_kept() {
    assert_submodule_kept("d/s", |submodule| {
        let info = git_directory(submodule).join("info");
        fs::create_dir_all(&info).unwrap();
        fs::write(info.join("exclude"), "mine.txt\n").unwrap();
        untracked(submodule);
    });
}

#[test]
fn a_submodule_with_an_edited_file_is_kept() {
    assert_submodule_kept("d/s", edited);
}

#[test]
fn a_submodule_with_a_staged_file_is_kept() {
    assert_submodule_kept("d/s", |submodule| {
        edited(submodule);
        run(submodule, &["add", "--all"]);
    });
}

#[test]
fn a_submodule_that_holds_its_repository_is_kept() {
    assert_submodule_kept("d/s", own_repository);
}

#[test]
fn a_submodule_that_is_not_initialised_is_kept_with_its_files() {
    assert_submodule_kept("d/s", |submodule| {
        not_initialised(submodule);
        untracked(submodule);
    });
}

#[test]
fn a_submodule_that_cannot_be_read_is_kept() {
    assert_submodule_kept("d/s", |submodule| {
        fs::write(git_directory(submodule).join("index"), "broken").unwrap();
        // Otherwise Git itself stops at the submodule before the merge starts.
        let project = submodule.ancestors().nth(2).unwrap();
        run(project, &["config", "diff.ignoreSubmodules", "all"]);
    });
}

#[test]
fn a_submodule_without_work_of_the_user_does_not_stop_the_merge() {
    for user in [not_initialised, |_: &Path| {}] {
        let directory = submodule("d/s", user);
        let path = directory.path();

        let outcome = merge(path, BRANCH).unwrap();

        assert_eq!(outcome, merged(run(path, &["rev-parse", "main"])));
        assert_eq!(read(path, "d/s"), "d/s\n");
    }
}
