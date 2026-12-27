//! Files outside a sparse checkout are absent without being deleted.
use super::*;

use std::ffi::OsStr;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::symlink;

/// Edits inside and outside the sparse set, a directory turned into a link and
/// a new directory inside it.
fn session_changes(path: &Path) {
    for name in ["kept/file.txt", "away/file.txt"] {
        std::fs::write(path.join(name), lines(&[(1, "session")])).unwrap();
    }
    std::fs::write(path.join("away/new.txt"), "session\n").unwrap();
    std::fs::remove_dir_all(path.join("kept/data")).unwrap();
    symlink("file.txt", path.join("kept/data")).unwrap();
    std::fs::create_dir(path.join("kept/blocked")).unwrap();
    std::fs::write(path.join("kept/blocked/file.txt"), "session\n").unwrap();
}

/// The session edits `away/file.txt`, which the checkout of main leaves out.
fn sparse(local: impl FnOnce(&Path)) -> tempfile::TempDir {
    let directory = repo();
    let path = directory.path();
    let write = |name: &str, text: &str| {
        std::fs::create_dir_all(path.join(name).parent().unwrap()).unwrap();
        std::fs::write(path.join(name), text).unwrap();
    };
    for name in ["kept/file.txt", "away/file.txt", "kept/data/report.txt"] {
        write(name, &lines(&[]));
    }
    run(path, &["add", "."]);
    run(path, &["commit", "-m", "directories"]);
    branch_off(path, session_changes, |path| {
        run(path, &["sparse-checkout", "set", "kept"]);
        local(path);
    });
    directory
}

#[test]
fn a_clean_sparse_checkout_merges_a_file_it_leaves_out() {
    let directory = sparse(|_| {});
    let path = directory.path();

    let outcome = merge(path, BRANCH).unwrap();

    assert_eq!(outcome, merged(run(path, &["rev-parse", "main"])));
    assert_eq!(
        run(path, &["show", "HEAD:away/file.txt"]),
        lines(&[(1, "session")]).trim()
    );
    assert!(!path.join("away/file.txt").exists());
    assert_eq!(run(path, &["status", "--porcelain"]), "");
}

#[test]
fn a_local_edit_in_a_sparse_checkout_is_combined() {
    let directory = sparse(|path| {
        std::fs::write(path.join("kept/file.txt"), lines(&[(9, "local")])).unwrap();
    });
    let path = directory.path();

    let outcome = merge(path, BRANCH).unwrap();

    assert!(
        matches!(&outcome, SessionMergeOutcome::Succeeded { combined, .. } if combined == &["kept/file.txt"]),
        "{outcome:?}"
    );
    assert_eq!(
        read(path, "kept/file.txt"),
        lines(&[(1, "session"), (9, "local")])
    );
    assert!(!path.join("away/file.txt").exists());
}

#[test]
fn a_staged_change_to_a_left_out_file_is_backed_up() {
    let directory = sparse(|path| {
        let blob = run(path, &["hash-object", "-w", "base.txt"]);
        let entry = format!("100644,{blob},away/file.txt");
        run(path, &["update-index", "--cacheinfo", &entry]);
        run(path, &["update-index", "--skip-worktree", "away/file.txt"]);
    });
    let path = directory.path();

    let outcome = merge(path, BRANCH).unwrap();

    let SessionMergeOutcome::Succeeded {
        combined,
        backup: Some(backup),
        ..
    } = outcome
    else {
        panic!("expected the staged change to count, got {outcome:?}");
    };
    assert_eq!(combined, ["away/file.txt"]);
    assert_eq!(
        run(path, &["show", &format!("{backup}^2:away/file.txt")]),
        "base"
    );
}

#[test]
fn a_refused_update_keeps_left_out_files_off_the_disk() {
    let directory = sparse(|path| {
        let blob = run(path, &["hash-object", "-w", "base.txt"]);
        for name in ["away/file.txt", "away/new.txt"] {
            let entry = format!("100644,{blob},{name}");
            run(path, &["update-index", "--add", "--cacheinfo", &entry]);
            run(path, &["update-index", "--skip-worktree", name]);
        }
        // Git refuses to fast-forward during an unfinished merge.
        let head = run(path, &["rev-parse", "HEAD"]);
        std::fs::write(path.join(".git/MERGE_HEAD"), head).unwrap();
    });
    let path = directory.path();
    let state = || {
        (
            run(path, &["rev-parse", "main"]),
            run(path, &["status", "--porcelain"]),
            run(path, &["ls-files", "-t", "-s"]),
        )
    };
    let before = state();

    let outcome = merge(path, BRANCH).unwrap();

    assert!(
        matches!(&outcome, SessionMergeOutcome::Failed { details } if details.contains("MERGE_HEAD")),
        "{outcome:?}"
    );
    assert_eq!(state(), before);
    assert!(!path.join("away").exists());
    assert!(run(path, &["for-each-ref", LOCAL_CHANGES]).is_empty());
}

#[test]
fn a_sparse_checkout_keeps_the_users_files_in_the_way() {
    // Inside a directory the session replaces, and where it adds one.
    for name in ["kept/data/x.env", "kept/blocked"] {
        for ignored in [true, false] {
            let directory = sparse(|path| {
                if ignored {
                    exclude(path, name.rsplit('/').next().unwrap());
                }
                std::fs::write(path.join(name), "mine\n").unwrap();
            });
            let path = directory.path();
            let main = run(path, &["rev-parse", "main"]);

            let outcome = merge(path, BRANCH).unwrap();

            assert!(
                matches!(&outcome, SessionMergeOutcome::Failed { details } if details.ends_with(name)),
                "{outcome:?}"
            );
            assert_eq!(read(path, name), "mine\n");
            assert_eq!(run(path, &["rev-parse", "main"]), main);
        }
    }
}

#[test]
fn an_ignored_local_file_at_an_incoming_path_is_not_overwritten() {
    let directory = diverged(
        |path| std::fs::write(path.join("x.env"), "session\n").unwrap(),
        |path| {
            exclude(path, "x.env");
            std::fs::write(path.join("x.env"), "mine\n").unwrap();
        },
    );
    let path = directory.path();
    let main = run(path, &["rev-parse", "main"]);

    let outcome = merge(path, BRANCH).unwrap();

    assert_eq!(
        outcome,
        SessionMergeOutcome::Conflicts {
            checkout: scratch(path),
            files: vec!["x.env".into()],
            local_changes: true,
        }
    );
    assert_eq!(read(path, "x.env"), "mine\n");
    assert_eq!(run(path, &["rev-parse", "main"]), main);
}

/// The session only edits `away/file.txt`. The checkout of main marks it as
/// left out without being sparse, and has `replace` done where `away/` was.
fn marked_left_out(replace: impl FnOnce(&Path)) -> tempfile::TempDir {
    let directory = repo();
    let path = directory.path();
    std::fs::create_dir(path.join("away")).unwrap();
    std::fs::write(path.join("away/file.txt"), "main\n").unwrap();
    run(path, &["add", "."]);
    run(path, &["commit", "-m", "away"]);
    let edit = |path: &Path| std::fs::write(path.join("away/file.txt"), "session\n").unwrap();
    branch_off(path, edit, |path| {
        run(path, &["update-index", "--skip-worktree", "away/file.txt"]);
        std::fs::remove_dir_all(path.join("away")).unwrap();
        replace(&path.join("away"));
    });
    directory
}

#[test]
fn a_users_link_above_a_left_out_file_is_kept() {
    let outside = tempfile::tempdir().unwrap();
    let directory = marked_left_out(|away| symlink(outside.path(), away).unwrap());
    let path = directory.path();
    let main = run(path, &["rev-parse", "main"]);

    let result = merge(path, BRANCH);

    assert!(
        matches!(&result, Err(Error::Invalid(details)) if details.contains("beyond a symbolic link")),
        "{result:?}"
    );
    assert_eq!(
        std::fs::read_link(path.join("away")).unwrap(),
        outside.path()
    );
    assert_eq!(run(path, &["rev-parse", "main"]), main);
}

#[test]
fn a_users_file_above_a_left_out_file_is_kept() {
    let directory = marked_left_out(|away| std::fs::write(away, "mine\n").unwrap());
    let path = directory.path();
    let main = run(path, &["rev-parse", "main"]);

    let outcome = merge(path, BRANCH).unwrap();

    assert!(
        matches!(&outcome, SessionMergeOutcome::Failed { details } if details.contains("away/file.txt")),
        "{outcome:?}"
    );
    assert_eq!(read(path, "away"), "mine\n");
    assert_eq!(run(path, &["rev-parse", "main"]), main);
}

#[test]
fn an_unchanged_name_that_is_not_utf8_does_not_block_a_merge() {
    let directory = repo();
    let path = directory.path();
    // Not every file system can hold such a name, so the file stays off the disk.
    let name = OsStr::from_bytes(b"caf\xe9");
    let blob = run(path, &["rev-parse", "HEAD:base.txt"]);
    let mut entry = std::ffi::OsString::from(format!("100644,{blob},"));
    entry.push(name);
    let update = |args: &[&OsStr]| {
        let status = command(path).arg("update-index").args(args).status();
        assert!(status.unwrap().success());
    };
    update(&["--add".as_ref(), "--cacheinfo".as_ref(), &entry]);
    run(path, &["commit", "-m", "latin-1 name"]);
    update(&["--skip-worktree".as_ref(), name]);
    run(path, &["checkout", "-b", BRANCH]);
    std::fs::write(path.join("base.txt"), "session\n").unwrap();
    run(path, &["commit", "-am", "session"]);
    run(path, &["checkout", "main"]);
    assert_eq!(run(path, &["status", "--porcelain"]), "");

    let outcome = merge(path, BRANCH).unwrap();

    assert_eq!(outcome, merged(run(path, &["rev-parse", "main"])));
    assert_eq!(read(path, "base.txt"), "session\n");
}
