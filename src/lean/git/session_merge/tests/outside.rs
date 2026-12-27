//! A merge never removes anything through a link the session or user put in
//! the way.
use super::restore::with_mode;
use super::*;

use std::os::unix::fs::symlink;

/// A directory outside any repository with a `report.txt` of its own.
fn outside() -> tempfile::TempDir {
    let outside = tempfile::tempdir().unwrap();
    std::fs::write(outside.path().join("report.txt"), "outside\n").unwrap();
    outside
}

/// `data/` is a directory on main and a link to `target` on the session.
fn linked_away(
    target: &Path,
    session: impl FnOnce(&Path),
    local: impl FnOnce(&Path),
) -> tempfile::TempDir {
    let directory = repo();
    let path = directory.path();
    std::fs::create_dir(path.join("data")).unwrap();
    std::fs::write(path.join("data/report.txt"), "report\n").unwrap();
    std::fs::write(path.join("data/staged.txt"), "staged\n").unwrap();
    std::fs::write(path.join("lines.txt"), lines(&[])).unwrap();
    run(path, &["add", "."]);
    run(path, &["commit", "-m", "data"]);
    branch_off(
        path,
        |path| {
            std::fs::remove_dir_all(path.join("data")).unwrap();
            symlink(target, path.join("data")).unwrap();
            session(path);
        },
        local,
    );
    directory
}

/// Rename `data/` with a plain move, or delete it, without committing.
fn take_data_away(path: &Path, renamed: bool) {
    if renamed {
        std::fs::rename(path.join("data"), path.join("kept")).unwrap();
    } else {
        std::fs::remove_dir_all(path.join("data")).unwrap();
    }
}

#[test]
fn a_directory_replaced_by_a_link_leaves_the_linked_files_alone() {
    for renamed in [true, false] {
        let outside = outside();
        let directory = linked_away(outside.path(), |_| {}, |path| take_data_away(path, renamed));
        let path = directory.path();

        let outcome = merge(path, BRANCH).unwrap();

        assert!(
            matches!(outcome, SessionMergeOutcome::Succeeded { .. }),
            "{outcome:?}"
        );
        assert_eq!(read(outside.path(), "report.txt"), "outside\n");
        assert_eq!(
            std::fs::read_link(path.join("data")).unwrap(),
            outside.path()
        );
        if renamed {
            assert_eq!(read(path, "kept/report.txt"), "report\n");
            assert_eq!(read(path, "kept/staged.txt"), "staged\n");
        }
    }
}

#[test]
fn a_directory_replaced_by_a_link_merges_into_a_clean_checkout() {
    let outside = outside();
    let directory = linked_away(outside.path(), |_| {}, |_| {});
    let path = directory.path();

    let outcome = merge(path, BRANCH).unwrap();

    assert_eq!(outcome, merged(run(path, &["rev-parse", "main"])));
    assert_eq!(
        run(path, &["rev-parse", "HEAD^2"]),
        run(path, &["rev-parse", BRANCH])
    );
    assert_eq!(
        std::fs::read_link(path.join("data")).unwrap(),
        outside.path()
    );
    assert_eq!(run(path, &["status", "--porcelain"]), "");
    assert!(run(path, &["for-each-ref", LOCAL_CHANGES]).is_empty());
}

#[test]
fn a_replaced_directory_holding_the_users_own_file_is_kept() {
    for ignored in [true, false] {
        let outside = outside();
        let directory = linked_away(
            outside.path(),
            |_| {},
            |path| {
                if ignored {
                    exclude(path, "x.env");
                }
                std::fs::write(path.join("data/x.env"), "mine\n").unwrap();
            },
        );
        let path = directory.path();
        let main = run(path, &["rev-parse", "main"]);

        let outcome = merge(path, BRANCH).unwrap();

        assert!(
            matches!(&outcome, SessionMergeOutcome::Failed { details } if details.contains("data")),
            "{outcome:?}"
        );
        assert_eq!(read(path, "data/x.env"), "mine\n");
        assert_eq!(read(path, "data/report.txt"), "report\n");
        assert_eq!(run(path, &["rev-parse", "main"]), main);
    }
}

fn add_blocked(path: &Path) {
    std::fs::write(path.join("lines.txt"), lines(&[(1, "session")])).unwrap();
    std::fs::create_dir(path.join("blocked")).unwrap();
    std::fs::write(path.join("blocked/file.txt"), "session\n").unwrap();
}

/// Staged and unstaged edits, `data/` deleted partly in each, and an untracked
/// file where the session adds a directory.
fn edit_delete_and_block(path: &Path) {
    std::fs::write(path.join("lines.txt"), lines(&[(9, "staged")])).unwrap();
    run(path, &["add", "lines.txt"]);
    std::fs::write(path.join("lines.txt"), lines(&[(9, "local")])).unwrap();
    run(path, &["rm", "--quiet", "data/staged.txt"]);
    std::fs::remove_dir_all(path.join("data")).unwrap();
    std::fs::write(path.join("blocked"), "mine\n").unwrap();
}

#[test]
fn a_refused_update_restores_a_deleted_directory() {
    let outside = outside();
    let directory = linked_away(outside.path(), add_blocked, edit_delete_and_block);
    let path = directory.path();
    let state = || {
        (
            run(path, &["rev-parse", "main"]),
            run(path, &["status", "--porcelain"]),
            run(path, &["diff", "--cached"]),
            read(path, "lines.txt"),
        )
    };
    let before = state();

    let outcome = merge(path, BRANCH).unwrap();

    assert!(
        matches!(&outcome, SessionMergeOutcome::Failed { details } if details.contains("blocked")),
        "{outcome:?}"
    );
    assert_eq!(state(), before);
    assert!(!path.join("data/report.txt").exists());
    assert!(!path.join("data/staged.txt").exists());
    assert_eq!(read(outside.path(), "report.txt"), "outside\n");
}

#[test]
fn a_deleted_file_the_session_turned_into_a_directory_merges() {
    let directory = diverged(
        |path| {
            std::fs::remove_file(path.join("other.txt")).unwrap();
            std::fs::create_dir(path.join("other.txt")).unwrap();
            std::fs::write(path.join("other.txt/inner"), "session\n").unwrap();
        },
        |path| std::fs::remove_file(path.join("other.txt")).unwrap(),
    );
    let path = directory.path();

    let outcome = merge(path, BRANCH).unwrap();

    assert!(
        matches!(outcome, SessionMergeOutcome::Succeeded { .. }),
        "{outcome:?}"
    );
    assert_eq!(read(path, "other.txt/inner"), "session\n");
}

#[test]
fn removal_leaves_what_is_not_a_file_below_real_directories() {
    let outside = outside();
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path();
    symlink(outside.path(), path.join("link")).unwrap();
    std::fs::write(path.join("file"), "file\n").unwrap();
    std::fs::create_dir(path.join("directory")).unwrap();

    for name in [
        "missing",
        "missing/report.txt",
        "link/report.txt",
        "file/report.txt",
        "directory",
    ] {
        Parent::remove_files(path, &[name.into()]).unwrap();
    }

    assert_eq!(read(outside.path(), "report.txt"), "outside\n");
    assert_eq!(read(path, "file"), "file\n");
    assert!(path.join("directory").is_dir());
    Parent::remove_files(path, &["file".into(), "link".into()]).unwrap();
    assert!(!path.join("file").exists());
    assert!(path.join("link").symlink_metadata().is_err());
    assert!(outside.path().is_dir());
}

#[test]
fn removal_refuses_every_path_when_one_is_not_below_the_root() {
    let outside = outside();
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path();
    std::fs::write(path.join("file"), "file\n").unwrap();
    let absolute = outside.path().join("report.txt");
    let upward = Path::new("..")
        .join(outside.path().file_name().unwrap())
        .join("report.txt");

    for name in [absolute, upward, PathBuf::new()] {
        let name = name.to_str().unwrap().to_owned();
        let result = Parent::remove_files(path, &["file".into(), name.clone()]);

        let error = result.unwrap_err().to_string();
        let expected = format!("cannot remove {name:?}: it is not below {}", path.display());
        assert_eq!(error, expected);
        assert_eq!(read(path, "file"), "file\n");
        assert_eq!(read(outside.path(), "report.txt"), "outside\n");
    }
}

/// A checkout of main that was moved, with a link left at its recorded path.
/// Returns where its files are now.
fn move_main_behind_a_link(project: &Path, directory: &Path) -> PathBuf {
    let recorded = directory.join("checkout");
    let moved = directory.join("moved");
    let recorded_text = recorded.to_string_lossy();
    run(
        project,
        &["worktree", "add", "--quiet", &recorded_text, "main"],
    );
    std::fs::rename(&recorded, &moved).unwrap();
    symlink(&moved, &recorded).unwrap();
    moved
}

#[test]
fn a_checkout_reached_through_a_link_merges_its_staged_file() {
    let directory = repo();
    let path = directory.path();
    let add = |path: &Path| std::fs::write(path.join("new.txt"), "new\n").unwrap();
    branch_off(path, add, |path| {
        run(path, &["checkout", "-b", "user-work"]);
    });
    let elsewhere = tempfile::tempdir().unwrap();
    let checkout = move_main_behind_a_link(path, elsewhere.path());
    add(&checkout);
    run(&checkout, &["add", "new.txt"]);

    let outcome = merge(path, BRANCH).unwrap();

    assert!(
        matches!(outcome, SessionMergeOutcome::Succeeded { .. }),
        "{outcome:?}"
    );
    assert_eq!(read(&checkout, "new.txt"), "new\n");
    assert_eq!(run(&checkout, &["status", "--porcelain"]), "");
}

#[test]
fn removal_reports_a_permission_error_with_the_file() {
    let directory = tempfile::tempdir().unwrap();
    let locked = directory.path().join("locked");
    std::fs::create_dir(&locked).unwrap();
    std::fs::write(locked.join("file"), "file\n").unwrap();
    // Without write permission the file cannot be unlinked; without search
    // permission it cannot be reached.
    for denied in [0o500, 0o000] {
        let remove = || Parent::remove_files(directory.path(), &["locked/file".into()]);
        let result = with_mode(&locked, denied, remove);

        let error = result.unwrap_err().to_string();
        let file = locked.join("file");
        let named = format!("cannot remove {}: Permission denied", file.display());
        assert!(error.starts_with(&named), "{error}");
        assert_eq!(read(&locked, "file"), "file\n");
    }
}
