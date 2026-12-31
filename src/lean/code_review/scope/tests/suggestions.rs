//! What can be chosen for each kind of scope, and that each of it resolves.

use super::super::suggest::{Offered, Suggestions, suggest};
use super::*;

fn offered(dir: &Path, offered: Offered) -> Vec<(String, String)> {
    let Suggestions { entries, more } = suggest(dir, offered).unwrap();
    assert!(!more);
    let entries = entries.into_iter();
    entries.map(|entry| (entry.value, entry.note)).collect()
}

fn values(entries: &[(String, String)]) -> Vec<&str> {
    entries.iter().map(|(value, _)| value.as_str()).collect()
}

fn note<'a>(entries: &'a [(String, String)], value: &str) -> &'a str {
    let found = entries.iter().find(|(found, _)| found == value);
    &found
        .unwrap_or_else(|| panic!("{value} is not in {entries:?}"))
        .1
}

#[test]
fn paths_name_the_files_a_review_covers_and_their_directories() {
    let dir = project();
    fs::remove_file(dir.path().join("docs/guide.md")).unwrap();
    write(dir.path(), "src/deep/er/x.rs", "fn x() {}\n");
    let found = offered(dir.path(), Offered::Paths);
    assert_eq!(
        values(&found),
        [
            "src/",
            ".gitignore",
            "image.bin",
            "made.rs",
            "neu ü.md",
            "src/deep/",
            "src/lib.rs",
            "src/staged.rs",
            "src/übung ç.rs",
            "src/deep/er/",
            "src/deep/er/x.rs",
        ]
    );
    assert_eq!(note(&found, "src/"), "4 files");
    assert_eq!(note(&found, "src/deep/"), "1 file");
    let directory = resolved(dir.path(), paths(&["src/deep/"]));
    assert_eq!(files(&directory), [("src/deep/er/x.rs", 1)]);
}

/// Each name leads to its file; what only a function body holds is no name to
/// look for.
#[test]
fn every_name_offered_leads_to_the_file_beside_it() {
    let dir = project();
    let root = dir.path();
    write(root, "a.rs", "impl A {\n    fn twice() {}\n}\n");
    write(root, "b.py", "LIMIT = 4\n\ndef twice():\n    LOCAL = 1\n");
    write(
        root,
        "c.ts",
        "function run() {\n  var inner = 1;\n}\nvar outer = 2;\n",
    );
    write(
        root,
        "tag.h",
        "typedef struct {\n  int w;\n} Tag, *TagRef;\n",
    );
    write(
        root,
        "x.go",
        "package d\n\nfunc Same() {}\n\ntype Same struct{}\n",
    );
    let found = offered(root, Offered::Symbols);
    let names = values(&found);
    for (name, place) in [
        ("helper", "src/lib.rs:3"),
        ("Config", "src/lib.rs:1"),
        ("two", "src/übung ç.rs:2"),
        ("LIMIT", "b.py:1"),
        ("outer", "c.ts:4"),
        ("Tag", "tag.h:3"),
        ("TagRef", "tag.h:3"),
        ("Same", "x.go:3"),
        ("a.rs:twice", "line 2"),
        ("b.py:twice", "line 3"),
    ] {
        assert_eq!(note(&found, name), place, "{name}");
    }
    for absent in ["twice", "LOCAL", "inner", "x"] {
        assert!(!names.contains(&absent), "{absent} in {names:?}");
    }
    for (name, place) in &found {
        let resolved = resolved(root, Scope::Symbol(name.clone()));
        let file = place
            .rsplit_once(':')
            .map_or(name.as_str(), |(file, _)| file);
        let file = file.strip_suffix(":twice").unwrap_or(file);
        assert_eq!(resolved.files[0].path, file, "{name}");
    }
}

#[test]
fn commits_come_newest_first_and_revisions_name_branches_and_tags_too() {
    let dir = project();
    let root = dir.path();
    run(root, &["branch", "topic/one", "HEAD^"]);
    run(root, &["tag", "-am", "first release", "v1", "HEAD^"]);
    let second = git::head(root).unwrap();
    run(root, &["update-ref", "refs/remotes/origin/main", &second]);
    run(
        root,
        &[
            "symbolic-ref",
            "refs/remotes/origin/HEAD",
            "refs/remotes/origin/main",
        ],
    );

    let commits = offered(root, Offered::Commits);
    let subjects = commits
        .iter()
        .map(|(_, note)| note.split(" · ").next().unwrap());
    assert_eq!(subjects.collect::<Vec<_>>(), ["second", "first"]);
    assert!(second.starts_with(&commits[0].0));

    let revisions = offered(root, Offered::Revisions);
    let names = values(&revisions);
    let mut before = vec!["HEAD", "main", "topic/one"];
    before.extend(["v1", "origin/main"]);
    let (references, rest) = names.split_at(before.len());
    let mut sorted = references.to_vec();
    sorted[1..3].sort_unstable();
    assert_eq!(sorted, before);
    assert_eq!(rest, values(&commits));
    assert!(note(&revisions, "v1").starts_with("tag · first release · "));
    assert!(note(&revisions, "origin/main").starts_with("remote branch · second · "));
    for name in names {
        resolved(root, Scope::Commit(name.into()));
    }
}

#[test]
fn a_repository_without_a_commit_says_so() {
    let dir = init();
    write(dir.path(), "a.rs", "fn a() {}\n");
    assert_eq!(values(&offered(dir.path(), Offered::Paths)), ["a.rs"]);
    let error = suggest(dir.path(), Offered::Commits)
        .unwrap_err()
        .to_string();
    assert!(error.contains("does not have any commits yet"), "{error}");
}

#[test]
fn what_does_not_fit_is_reported() {
    let dir = init();
    for name in ["a.rs", "b.rs", "c.rs"] {
        write(dir.path(), name, "");
    }
    let all = suggest(dir.path(), Offered::Paths).unwrap().entries;
    let bounded = super::super::suggest::bounded(all, 60);
    assert_eq!((bounded.entries.len(), bounded.more), (2, true));
}
