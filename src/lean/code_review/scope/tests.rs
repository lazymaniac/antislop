//! Each scope on a repository with staged, changed, new, ignored and
//! Unicode-named files.

mod safety;
mod suggestions;
mod symbols;

use super::{Resolved, Scope, resolve};
use crate::lean::git;
use std::fs;
use std::io::Write;
use std::os::unix::fs::symlink;
use std::path::Path;
use std::process::{Command, Stdio};
use tempfile::TempDir;

const LIB: &str = "pub struct Config;\n\npub fn helper() {}\n";
const GUIDE: &str = "# Guide\ntext\n";

pub(in crate::lean::code_review) fn run(dir: &Path, args: &[&str]) -> String {
    git::ok(dir, args).unwrap()
}

pub(in crate::lean::code_review) fn write(dir: &Path, path: &str, content: &str) {
    let path = dir.join(path);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, content).unwrap();
}

pub(in crate::lean::code_review) fn commit(dir: &Path, message: &str) -> String {
    run(dir, &["add", "-A"]);
    run(dir, &["commit", "-qm", message]);
    git::head(dir).unwrap()
}

pub(in crate::lean::code_review) fn init() -> TempDir {
    let dir = tempfile::tempdir().unwrap();
    run(dir.path(), &["init", "--quiet", "-b", "main"]);
    run(dir.path(), &["config", "user.name", "t"]);
    run(dir.path(), &["config", "user.email", "t@t"]);
    dir
}

/// Two commits, then a staged, a changed, a new and an ignored file.
fn project() -> TempDir {
    let dir = init();
    let root = dir.path();
    write(root, ".gitignore", "*.log\n");
    write(root, "src/lib.rs", LIB);
    write(root, "src/übung ç.rs", "fn one() {}\n");
    commit(root, "first");
    write(root, "docs/guide.md", GUIDE);
    write(root, "vendor/dep.js", "x\n");
    write(root, "made.rs", "// @generated\n");
    write(root, "image.bin", "a\0b");
    symlink("src/lib.rs", root.join("link.rs")).unwrap();
    let first = git::head(root).unwrap();
    let module = format!("160000,{first},module");
    run(root, &["update-index", "--add", "--cacheinfo", &module]);
    fs::create_dir(root.join("module")).unwrap();
    commit(root, "second");
    write(root, "src/staged.rs", "fn staged() {}\n");
    run(root, &["add", "src/staged.rs"]);
    write(root, "src/übung ç.rs", "fn one() {}\nfn two() {}\n");
    write(root, "neu ü.md", "new\n");
    write(root, "trace.log", "ignored\n");
    dir
}

pub(in crate::lean::code_review) fn resolved(dir: &Path, scope: Scope) -> Resolved {
    resolve(dir, &scope).unwrap()
}

fn files(resolved: &Resolved) -> Vec<(&str, usize)> {
    let files = resolved.files.iter();
    files.map(|file| (file.path.as_str(), file.lines)).collect()
}

fn skipped(resolved: &Resolved) -> Vec<(&str, &str)> {
    let skipped = resolved.skipped.iter();
    skipped
        .map(|skip| (skip.path.as_str(), skip.reason.as_str()))
        .collect()
}

pub(in crate::lean::code_review) fn paths(paths: &[&str]) -> Scope {
    Scope::Paths(paths.iter().map(|path| (*path).to_owned()).collect())
}

fn refusal(dir: &Path, scope: Scope) -> String {
    resolve(dir, &scope).unwrap_err().to_string()
}

#[test]
fn project_holds_every_text_file_of_the_working_tree() {
    let dir = project();
    let all = resolved(dir.path(), Scope::Project);
    assert_eq!(
        files(&all),
        [
            (".gitignore", 1),
            ("docs/guide.md", 2),
            ("neu ü.md", 1),
            ("src/lib.rs", 3),
            ("src/staged.rs", 1),
            ("src/übung ç.rs", 2),
        ]
    );
    assert_eq!(
        skipped(&all),
        [
            ("image.bin", "binary file"),
            ("link.rs", "symlink"),
            ("made.rs", "generated file"),
            ("module", "submodule"),
            ("vendor/dep.js", "vendored file"),
        ]
    );
    assert_eq!((all.lines, all.base.as_deref()), (10, None));
    assert_eq!(all.files[1].bytes, GUIDE.len() as u64);
    assert!(all.skipped.iter().all(|skip| !skip.unreadable));
}

#[test]
fn a_file_that_only_forbids_edits_is_reviewed() {
    let dir = init();
    let risks = "src/config/review_risks.toml";
    write(
        dir.path(),
        risks,
        include_str!("../../../config/review_risks.toml"),
    );
    write(
        dir.path(),
        "Cargo.lock",
        include_str!("../../../../Cargo.lock"),
    );
    commit(dir.path(), "a");
    let found = resolved(dir.path(), paths(&["src/config", "Cargo.lock"]));
    let reviewed: Vec<&str> = found.files.iter().map(|file| file.path.as_str()).collect();
    assert_eq!(reviewed, [risks]);
    assert_eq!(skipped(&found), [("Cargo.lock", "generated file")]);
}

#[test]
fn paths_take_files_and_directories() {
    let dir = project();
    let some = resolved(dir.path(), paths(&["docs/", "./src/../src/lib.rs"]));
    assert_eq!(files(&some), [("docs/guide.md", 2), ("src/lib.rs", 3)]);
    assert_eq!((some.lines, some.base, some.skipped.len()), (5, None, 0));
    let source = resolved(dir.path(), paths(&["src"]));
    assert_eq!((source.files.len(), source.lines), (3, 6));
    let whole = resolved(dir.path(), paths(&["."]));
    assert_eq!(whole.files.len(), 6);
}

#[test]
fn a_symbol_takes_the_file_that_declares_it() {
    let dir = project();
    for name in ["helper", "Config"] {
        let found = resolved(dir.path(), Scope::Symbol(name.into()));
        assert_eq!(files(&found), [("src/lib.rs", 3)], "{name}");
        assert_eq!((found.base, found.skipped.len()), (None, 0));
    }
    let new = resolved(dir.path(), Scope::Symbol("two".into()));
    assert_eq!(files(&new), [("src/übung ç.rs", 2)]);
}

#[test]
fn commits_and_ranges_take_what_they_changed() {
    let dir = project();
    let root = dir.path();
    let second = git::head(root).unwrap();
    let first = run(root, &["rev-parse", "HEAD^"]);
    let one = resolved(root, Scope::Commit("HEAD".into()));
    assert_eq!((&one.commit, one.base.as_ref()), (&second, Some(&first)));
    assert_eq!(files(&one), [("docs/guide.md", 2)]);
    assert_eq!(one.skipped.len(), 5);
    let initial = resolved(root, Scope::Commit(first.clone()));
    assert_eq!(initial.base, None);
    assert_eq!((initial.files.len(), initial.lines), (3, 5));
    let range = resolved(
        root,
        Scope::Range {
            from: "HEAD^".into(),
            to: "HEAD".into(),
        },
    );
    assert_eq!(range, one);
}

#[test]
fn a_missing_parent_is_refused_instead_of_taken_for_none() {
    let dir = project();
    let shallow = tempfile::tempdir().unwrap();
    let source = format!("file://{}", dir.path().display());
    let target = shallow.path().to_str().unwrap();
    run(
        dir.path(),
        &["clone", "--quiet", "--depth", "1", &source, target],
    );
    let error = refusal(shallow.path(), Scope::Commit("HEAD".into()));
    assert!(
        error.contains("is missing, as in a shallow clone"),
        "{error}"
    );
}

#[test]
fn a_path_that_is_not_utf8_is_an_error() {
    let dir = project();
    let root = dir.path();
    let blob = run(root, &["rev-parse", "HEAD:src/lib.rs"]);
    let mut entry = format!("100644 {blob}\tbad").into_bytes();
    entry.extend(b"\xff.rs\0");
    let mut add = Command::new("git")
        .args(["-C", root.to_str().unwrap()])
        .args(["update-index", "-z", "--index-info"])
        .stdin(Stdio::piped())
        .spawn()
        .unwrap();
    add.stdin.take().unwrap().write_all(&entry).unwrap();
    assert!(add.wait().unwrap().success());
    run(root, &["commit", "-qm", "odd name"]);
    let error = refusal(root, Scope::Commit("HEAD".into()));
    assert!(error.contains("git paths: invalid utf-8"), "{error}");
}

#[test]
fn the_working_diff_takes_uncommitted_changes() {
    let dir = project();
    let diff = resolved(dir.path(), Scope::WorkingDiff);
    assert_eq!(diff.base, Some(git::head(dir.path()).unwrap()));
    assert_eq!(
        files(&diff),
        [("neu ü.md", 1), ("src/staged.rs", 1), ("src/übung ç.rs", 2)]
    );
    assert_eq!((diff.lines, diff.skipped.len()), (4, 0));
}

#[test]
fn a_project_below_the_repository_root_resolves_relative_to_itself() {
    let dir = project();
    let below = dir.path().join("src");
    let diff = resolved(&below, Scope::WorkingDiff);
    assert_eq!(files(&diff), [("staged.rs", 1), ("übung ç.rs", 2)]);
}

#[test]
fn empty_and_unmatched_scopes_name_the_scope_and_the_reason() {
    let dir = project();
    let cases = [
        (paths(&[]), "paths []: no path is given"),
        (paths(&["nope"]), "path `nope` matches no file"),
        (paths(&["trace.log"]), "path `trace.log` matches no file"),
        (paths(&["src", ""]), "path `` is not inside the project"),
        (paths(&["image.bin"]), "image.bin: binary file"),
        (Scope::Symbol(" ".into()), "symbol ` `: no name is given"),
        (
            Scope::Symbol("absent".into()),
            "symbol `absent`: no function",
        ),
        (Scope::Commit("nothing".into()), "commit `nothing`: git"),
        (
            Scope::Range {
                from: "HEAD".into(),
                to: "HEAD".into(),
            },
            "range `HEAD..HEAD`: no file is changed",
        ),
    ];
    for (scope, expected) in cases {
        let error = refusal(dir.path(), scope);
        assert!(error.starts_with("review scope "), "{error}");
        assert!(error.contains(expected), "{error}");
    }
    let clean = init();
    write(clean.path(), "a.rs", "fn a() {}\n");
    commit(clean.path(), "a");
    let error = refusal(clean.path(), Scope::WorkingDiff);
    assert_eq!(error, "review scope working diff: no file is changed");
}

#[test]
fn paths_that_leave_the_project_are_refused() {
    let dir = project();
    for path in ["../x", "/etc/passwd", "src/../../x"] {
        let error = refusal(dir.path(), paths(&[path]));
        let expected = format!("path `{path}` is not inside the project");
        assert!(error.contains(&expected), "{error}");
        assert!(error.contains(&format!("paths [{path}]")), "{error}");
    }
}

#[test]
fn an_ambiguous_symbol_lists_every_match_and_takes_one_with_its_file() {
    let dir = project();
    write(dir.path(), "a.rs", "fn twice() {}\n");
    write(dir.path(), "b.py", "# twice\n\ndef twice():\n    pass\n");
    write(dir.path(), "c.ts", "type Twice = 1;\n// class Twice\n");
    write(dir.path(), "d.go", "package d\ntype Twice struct{}\n");
    let error = refusal(dir.path(), Scope::Symbol("twice".into()));
    assert!(error.starts_with("review scope symbol `twice`:"), "{error}");
    assert!(error.ends_with("path:\n  a.rs:1\n  b.py:3"), "{error}");
    let error = refusal(dir.path(), Scope::Symbol("Twice".into()));
    assert!(error.ends_with("path:\n  c.ts:1\n  d.go:2"), "{error}");
    let one = resolved(dir.path(), Scope::Symbol("b.py:twice".into()));
    assert_eq!(one.files[0].path, "b.py");
}
