//! The user's files come back when `main` cannot move.
use super::*;
use std::fs;
use std::os::unix::fs::PermissionsExt;

/// Runs `action` while `directory` has the permissions `denied`.
pub(super) fn with_mode<T>(directory: &Path, denied: u32, action: impl FnOnce() -> T) -> T {
    let mode = |mode| fs::set_permissions(directory, fs::Permissions::from_mode(mode));
    mode(denied).unwrap();
    let result = action();
    mode(0o700).unwrap();
    result
}

/// What keeps `main` from moving.
#[derive(Clone, Copy, Debug)]
enum Obstacle {
    /// `locked/new.txt` cannot be set aside, after the files before it were.
    Locked,
    /// Git refuses the fast-forward, after every file was set aside.
    Untracked,
}

fn add_files(path: &Path) {
    fs::create_dir(path.join("locked")).unwrap();
    for name in ["a.txt", "b.txt", "locked/new.txt"] {
        fs::write(path.join(name), format!("{name}\n")).unwrap();
    }
}

/// The session's files are also new in the checkout of main, where `a.txt` and
/// `lines.txt` are staged with other content than they have on disk.
fn fixture(obstacle: Obstacle) -> tempfile::TempDir {
    let session = |path: &Path| {
        add_files(path);
        fs::write(path.join("lines.txt"), lines(&[(1, "session")])).unwrap();
        fs::create_dir(path.join("blocked")).unwrap();
        fs::write(path.join("blocked/file.txt"), "session\n").unwrap();
    };
    diverged(session, |path| {
        add_files(path);
        fs::write(path.join("a.txt"), "staged\n").unwrap();
        fs::write(path.join("lines.txt"), lines(&[(9, "staged")])).unwrap();
        run(path, &["add", "--all"]);
        fs::write(path.join("a.txt"), "a.txt\n").unwrap();
        fs::write(path.join("lines.txt"), lines(&[(9, "local")])).unwrap();
        if matches!(obstacle, Obstacle::Untracked) {
            fs::write(path.join("blocked"), "mine\n").unwrap();
        }
    })
}

fn merge_against(obstacle: Obstacle, path: &Path) -> Result<SessionMergeOutcome> {
    match obstacle {
        Obstacle::Locked => with_mode(&path.join("locked"), 0o500, || merge(path, BRANCH)),
        Obstacle::Untracked => merge(path, BRANCH),
    }
}

/// `main`, the status, and the staged and unstaged content.
pub(super) fn state(path: &Path) -> [String; 4] {
    [
        &["rev-parse", "main"][..],
        &["status", "--porcelain", "-uall"],
        &["diff", "--cached"],
        &["diff"],
    ]
    .map(|arguments| run(path, arguments))
}

pub(super) fn backups(path: &Path) -> String {
    run(
        path,
        &["for-each-ref", "--format=%(refname)", LOCAL_CHANGES],
    )
}

/// Git fails on the files matching `pattern` when `clean` or `smudge` fails.
fn require_filter(path: &Path, pattern: &str, clean: &str, smudge: &str) {
    let settings = [("clean", clean), ("smudge", smudge), ("required", "true")];
    for (name, value) in settings {
        run(path, &["config", &format!("filter.picky.{name}"), value]);
    }
    fs::create_dir_all(path.join(".git/info")).unwrap();
    let attributes = format!("{pattern} filter=picky\n");
    fs::write(path.join(".git/info/attributes"), attributes).unwrap();
}

fn assert_put_back(obstacle: Obstacle, path: &Path) -> String {
    let before = state(path);

    let outcome = merge_against(obstacle, path).unwrap();

    let SessionMergeOutcome::Failed { details } = outcome else {
        panic!("{obstacle:?}: {outcome:?}");
    };
    assert_eq!(state(path), before, "{obstacle:?}: {details}");
    assert_eq!(backups(path), "");
    details
}

#[test]
fn every_file_comes_back_as_it_was() {
    let locked = fixture(Obstacle::Locked);
    let untracked = fixture(Obstacle::Untracked);

    let refused = assert_put_back(Obstacle::Locked, locked.path());
    let blocked = assert_put_back(Obstacle::Untracked, untracked.path());

    let file = locked.path().join("locked/new.txt");
    let named = format!("cannot remove {}: Permission denied", file.display());
    assert!(refused.starts_with(&named), "{refused}");
    assert!(blocked.contains("blocked"), "{blocked}");
}

#[test]
fn files_come_back_when_they_cannot_be_compared_at_first() {
    let directory = fixture(Obstacle::Locked);
    let path = directory.path();
    require_filter(path, "locked/new.txt", "test -e a.txt && cat", "cat");

    assert_put_back(Obstacle::Locked, path);
}

#[test]
fn a_file_that_cannot_come_back_is_named_with_the_backup() {
    let cases = [
        (Obstacle::Locked, "cannot remove "),
        (Obstacle::Untracked, "git merge --ff-only "),
    ];
    for (obstacle, original) in cases {
        let directory = fixture(obstacle);
        let path = directory.path();
        let refuse = "text=$(cat); test \"$text\" != a.txt && echo \"$text\"";
        require_filter(path, "*.txt", "cat", refuse);
        let [main, _, staged, _] = state(path);

        let error = merge_against(obstacle, path).unwrap_err().to_string();

        let backup = backups(path);
        assert!(!backup.is_empty(), "{obstacle:?}: {error}");
        assert!(error.starts_with(original), "{error}");
        assert!(error.ends_with(&format!("kept in {backup}")), "{error}");
        assert!(error.contains("could not be put back: a.txt ("), "{error}");
        assert!(error.contains("main has not moved"), "{error}");
        assert_eq!(run(path, &["show", &format!("{backup}:a.txt")]), "a.txt");
        assert_eq!(run(path, &["rev-parse", "main"]), main);
        assert_eq!(run(path, &["diff", "--cached"]), staged, "{obstacle:?}");
        assert!(!path.join("a.txt").exists());
        assert_eq!(read(path, "b.txt"), "b.txt\n");
        assert_eq!(read(path, "lines.txt"), lines(&[(9, "local")]));
        assert_eq!(read(path, "locked/new.txt"), "locked/new.txt\n");
    }
}

#[test]
fn a_backup_that_cannot_be_deleted_is_reported_with_the_failure() {
    let directory = fixture(Obstacle::Locked);
    let path = directory.path();
    let hook = path.join(".git/hooks/reference-transaction");
    let refuse = format!(
        "#!/bin/sh\n! {{ test $1 = prepared && grep -q ' {} {LOCAL_CHANGES}'; }}\n",
        "0".repeat(40)
    );
    fs::create_dir_all(hook.parent().unwrap()).unwrap();
    fs::write(&hook, refuse).unwrap();
    fs::set_permissions(&hook, fs::Permissions::from_mode(0o755)).unwrap();
    let before = state(path);

    let error = merge_against(Obstacle::Locked, path)
        .unwrap_err()
        .to_string();

    let kept = format!("their backup {} could not be deleted", backups(path));
    assert!(error.starts_with("cannot remove "), "{error}");
    assert!(
        error.contains("your uncommitted changes are back"),
        "{error}"
    );
    assert!(error.contains(&kept), "{error}");
    assert_eq!(state(path), before);
}
