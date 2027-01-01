//! Unreadable files, and what resolving and pinning leave behind.

use super::*;
use crate::hash;
use crate::lean::code_review::scope::Pin;
use std::collections::BTreeMap;
use std::fs::{File, Permissions};
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::path::PathBuf;
use tempfile::TempDir;

fn mode(path: &Path, mode: u32) {
    fs::set_permissions(path, Permissions::from_mode(mode)).unwrap();
}

/// Permissions do not stop root, so there is nothing to test then.
fn permissions_hold(dir: &Path) -> bool {
    let probe = dir.join(".git/probe");
    fs::write(&probe, "x").unwrap();
    mode(&probe, 0o000);
    let holds = File::open(&probe).is_err();
    fs::remove_file(probe).unwrap();
    holds
}

fn unreadable(resolved: &Resolved) -> Vec<&str> {
    let skipped = resolved.skipped.iter().filter(|skip| skip.unreadable);
    for skip in skipped.clone() {
        assert!(skip.reason.contains("Permission denied"), "{skip:?}");
    }
    assert!(skipped.clone().all(|skip| {
        let listed = resolved.files.iter();
        !listed.map(|file| &file.path).any(|path| *path == skip.path)
    }));
    skipped.map(|skip| skip.path.as_str()).collect()
}

#[test]
fn unreadable_files_are_skipped_with_the_raw_error() {
    let dir = project();
    let root = dir.path();
    if !permissions_hold(root) {
        return;
    }
    mode(&root.join("src/lib.rs"), 0o000);
    mode(&root.join("neu ü.md"), 0o000);
    let both = ["neu ü.md", "src/lib.rs"];
    let all = resolved(root, Scope::Project);
    assert_eq!(unreadable(&all), both);
    assert_eq!(all.files.len(), 4);
    let diff = resolved(root, Scope::WorkingDiff);
    assert_eq!(unreadable(&diff), both);
    let source = resolved(root, paths(&["src"]));
    assert_eq!(unreadable(&source), ["src/lib.rs"]);
    let error = refusal(root, paths(&["neu ü.md"]));
    assert!(error.contains("neu ü.md: error: open("), "{error}");
    let error = refusal(root, Scope::Symbol("helper".into()));
    assert!(error.contains("src/lib.rs: error: open("), "{error}");
    let writer = git::snapshot(root, git::CommitPurpose::TestFixture);
    let writer = writer.unwrap_err().to_string();
    assert!(writer.contains("unable to index file"), "{writer}");
}

#[test]
fn a_locked_directory_is_reported_with_the_files_in_it() {
    let dir = project();
    let root = dir.path();
    if !permissions_hold(root) {
        return;
    }
    write(root, "docs/draft.md", "new\n");
    mode(&root.join("docs"), 0o000);
    let all = resolve(root, &Scope::Project);
    let inside = resolve(root, &paths(&["docs/draft.md", "src"]));
    mode(&root.join("docs"), 0o755);
    assert_eq!(unreadable(&all.unwrap()), ["docs/", "docs/guide.md"]);
    assert_eq!(unreadable(&inside.unwrap()), ["docs/"]);
}

/// A project in `folder`, with unreadable entries and a draft in a locked
/// directory.
fn below_the_root(folder: &str) -> (TempDir, PathBuf) {
    let dir = init();
    let app = dir.path().join(folder);
    write(&app, "docs/guide.md", GUIDE);
    write(&app, "src/a.rs", "fn a() {}\n");
    write(&app, "top.txt", "top\n");
    commit(dir.path(), "app");
    write(&app, "docs/draft.md", "new\n");
    write(&app, "top.txt", "changed\n");
    (dir, app)
}

#[test]
fn a_project_below_the_root_reports_unreadable_entries_as_its_own_paths() {
    for folder in ["app", "frontend-app"] {
        reports_its_own_paths(folder);
    }
}

fn reports_its_own_paths(folder: &str) {
    let (dir, app) = below_the_root(folder);
    if !permissions_hold(dir.path()) {
        return;
    }
    mode(&app.join("docs"), 0o000);
    mode(&app.join("top.txt"), 0o000);
    let all = resolve(&app, &Scope::Project);
    let inside = resolve(&app, &paths(&["docs/draft.md", "src"]));
    let docs = resolve(&app, &paths(&["docs", "src"]));
    mode(&app.join("docs"), 0o755);
    let all = all.unwrap();
    assert_eq!(unreadable(&all), ["docs/", "docs/guide.md", "top.txt"]);
    let raw = &all.skipped[2].reason;
    let named = format!("unable to index file '{folder}/top.txt'");
    assert!(raw.contains(&named), "{raw}");
    assert_eq!(unreadable(&inside.unwrap()), ["docs/"]);
    assert_eq!(unreadable(&docs.unwrap()), ["docs/", "docs/guide.md"]);
}

#[test]
fn a_project_in_a_folder_with_a_long_name_takes_uncommitted_changes() {
    for folder in ["frontend-app", "проект"] {
        let dir = init();
        let below = dir.path().join(folder);
        write(&below, "a.rs", "fn a() {}\n");
        commit(dir.path(), "app");
        write(&below, "a.rs", "fn a() {}\nfn changed() {}\n");
        for scope in [Scope::Project, Scope::WorkingDiff] {
            assert_eq!(files(&resolved(&below, scope)), [("a.rs", 2)], "{folder}");
        }
        let found = resolved(&below, Scope::Symbol("changed".into()));
        assert_eq!(files(&found), [("a.rs", 2)], "{folder}");
        write(&below, "new.rs", "fn new() {}\n");
        let diff = resolved(&below, Scope::WorkingDiff);
        assert_eq!(files(&diff), [("a.rs", 2), ("new.rs", 1)], "{folder}");
    }
}

#[test]
fn a_missing_or_half_made_checkout_is_made_again_and_released() {
    let (dir, state_dir) = (project(), tempfile::tempdir().unwrap());
    let root = dir.path();
    let pin = Pin {
        repository: root,
        state: state_dir.path(),
        review: "review-2",
    };
    let commit = git::head(root).unwrap();
    let path = pin.checkout("head", &commit).unwrap();
    fs::remove_dir_all(&path).unwrap();
    assert_eq!(pin.checkout("head", &commit).unwrap(), path);
    let target = path.to_str().unwrap();
    run(
        root,
        &["worktree", "lock", "--reason", "initializing", target],
    );
    fs::remove_file(path.join("src/lib.rs")).unwrap();
    pin.checkout("head", &commit).unwrap();
    assert!(path.join("src/lib.rs").is_file());
    run(root, &["worktree", "lock", target]);
    fs::remove_dir_all(state_dir.path().join("code-reviews/review-2")).unwrap();
    pin.release().unwrap();
    let worktrees = run(root, &["worktree", "list", "--porcelain"]);
    assert_eq!(worktrees.matches("worktree ").count(), 1, "{worktrees}");
}

#[test]
fn a_changed_checkout_is_put_back() {
    let (dir, state_dir) = (project(), tempfile::tempdir().unwrap());
    let root = dir.path();
    let pin = Pin {
        repository: root,
        state: state_dir.path(),
        review: "review-3",
    };
    let commit = git::head(root).unwrap();
    let path = pin.checkout("head", &commit).unwrap();
    let source = fs::read(path.join("src/lib.rs")).unwrap();
    let changes: [&dyn Fn(); 5] = [
        &|| write(&path, "left-behind", "by an agent\n"),
        &|| write(&path, "src/lib.rs", "changed\n"),
        &|| {
            run(&path, &["update-index", "--assume-unchanged", "src/lib.rs"]);
            write(&path, "src/lib.rs", "hidden\n");
        },
        &|| drop(run(&path, &["checkout", "--quiet", "HEAD^"])),
        &|| drop(run(&path, &["switch", "--quiet", "-c", "of-an-agent"])),
    ];
    for change in changes {
        change();
        pin.checkout("head", &commit).unwrap();
        assert!(!path.join("left-behind").exists());
        assert_eq!(fs::read(path.join("src/lib.rs")).unwrap(), source);
        assert_eq!(git::head(&path).unwrap(), commit);
        assert_eq!(run(&path, &["branch", "--show-current"]).trim(), "");
    }
}

#[test]
fn a_shared_checkout_is_put_back_and_never_made_again() {
    let (dir, state_dir) = (project(), tempfile::tempdir().unwrap());
    let pin = Pin {
        repository: dir.path(),
        state: state_dir.path(),
        review: "review-5",
    };
    let commit = git::head(dir.path()).unwrap();
    let path = pin.shared_checkout("reviewers", &commit).unwrap();
    let made = path.metadata().unwrap().ino();
    let source = fs::read(path.join("src/lib.rs")).unwrap();
    write(&path, "left-behind", "by an agent\n");
    write(&path, "src/lib.rs", "changed\n");
    let lock = git::ok(&path, &["rev-parse", "--git-path", "index.lock"]).unwrap();
    fs::write(path.join(&lock), "").unwrap();

    assert_eq!(pin.shared_checkout("reviewers", &commit).unwrap(), path);

    assert!(!path.join("left-behind").exists());
    assert!(!path.join(lock).exists());
    assert_eq!(fs::read(path.join("src/lib.rs")).unwrap(), source);
    assert_eq!(path.metadata().unwrap().ino(), made);
}

#[test]
fn build_output_stays_in_a_checkout_until_it_is_too_large() {
    let (dir, state_dir) = (project(), tempfile::tempdir().unwrap());
    let root = dir.path();
    write(root, ".gitignore", "build/\n");
    run(root, &["add", ".gitignore"]);
    run(
        root,
        &["commit", "--quiet", "-m", "ignore the build output"],
    );
    let pin = Pin {
        repository: root,
        state: state_dir.path(),
        review: "review-4",
    };
    let commit = git::head(root).unwrap();
    let path = pin.checkout("head", &commit).unwrap();
    write(&path, "build/output", "small");
    write(&path, "src/lib.rs", "changed\n");
    pin.checkout("head", &commit).unwrap();
    assert!(path.join("build/output").exists());
    assert_ne!(fs::read(path.join("src/lib.rs")).unwrap(), b"changed\n");

    // However large it is, only a full disk is a reason to delete it. This one is
    // sparse: it has the size and takes no space.
    let output = fs::File::create(path.join("build/output")).unwrap();
    output.set_len(100_000_000_000).unwrap();
    pin.checkout("head", &commit).unwrap();
    assert!(path.join("build/output").exists());
    git::keep_room(&path, u64::MAX).unwrap();
    assert!(!path.join("build/output").exists());
    assert!(path.join("src/lib.rs").exists());
}

fn hashes(dir: &Path, found: &mut BTreeMap<PathBuf, String>) {
    for entry in fs::read_dir(dir).unwrap() {
        let entry = entry.unwrap();
        let (path, kind) = (entry.path(), entry.file_type().unwrap());
        if kind.is_dir() && entry.file_name() != ".git" {
            hashes(&path, found);
        } else if kind.is_file() {
            let content = fs::read(&path).unwrap();
            found.insert(path, hash(content));
        }
    }
}

/// Status, HEAD, branch, index and every file.
fn state(root: &Path) -> (Vec<String>, BTreeMap<PathBuf, String>) {
    let mut files = BTreeMap::new();
    hashes(root, &mut files);
    let index = fs::read(root.join(".git/index")).unwrap();
    let git = [
        run(root, &["status", "--porcelain"]),
        git::head(root).unwrap(),
        run(root, &["symbolic-ref", "HEAD"]),
        hash(index),
    ];
    (git.to_vec(), files)
}

#[test]
fn pinning_survives_collection_and_leaves_the_user_untouched() {
    let (dir, state_dir) = (project(), tempfile::tempdir().unwrap());
    let root = dir.path();
    let before = state(root);
    let diff = resolved(root, Scope::WorkingDiff);
    let range = Scope::Range {
        from: "HEAD^".into(),
        to: "HEAD".into(),
    };
    let symbol = Scope::Symbol("helper".into());
    let commit = Scope::Commit("HEAD".into());
    for scope in [Scope::Project, paths(&["src"]), symbol, commit, range] {
        resolved(root, scope);
    }
    let pin = Pin {
        repository: root,
        state: state_dir.path(),
        review: "review-1",
    };
    pin.keep(&diff.commit).unwrap();
    run(root, &["gc", "--quiet", "--prune=now"]);
    let base = diff.base.as_deref().unwrap();
    let checkouts = [("base", base), ("head", &diff.commit), ("work", base)]
        .map(|(name, commit)| pin.checkout(name, commit).unwrap());
    assert_eq!(
        checkouts[1],
        state_dir.path().join("code-reviews/review-1/head")
    );
    assert_eq!(git::head(&checkouts[1]).unwrap(), diff.commit);
    assert!(git::worktree_branch(&checkouts[1]).is_err(), "detached");
    assert!(checkouts[1].join("neu ü.md").is_file());
    assert_eq!(pin.checkout("head", &diff.commit).unwrap(), checkouts[1]);
    assert!(pin.checkout("../out", base).is_err());
    assert_eq!(state(root), before);
    write(&checkouts[2], "scratch.txt", "left by a check\n");
    pin.release().unwrap();
    pin.release().unwrap();
    assert!(!state_dir.path().join("code-reviews/review-1").exists());
    let refs = run(root, &["for-each-ref", "refs/antislop/code-review"]);
    assert_eq!(refs, "");
    let worktrees = run(root, &["worktree", "list", "--porcelain"]);
    assert_eq!(worktrees.matches("worktree ").count(), 1, "{worktrees}");
    assert_eq!(state(root), before);
}
