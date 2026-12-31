use super::super::scope::tests::{commit, init, paths, resolved, run, write};
use super::super::{CheckStatus, FindingState, NewFinding, Origin, Resolved, Scope, Severity};
use super::{SizeReview, measure_sizes, size_review};
use crate::Result;
use crate::lean::code_size::{Limits, Rule};
use crate::lean::git;
use std::collections::HashSet;
use std::path::Path;
use tempfile::TempDir;

/// Small limits keep the planted violations short.
fn limits() -> Limits {
    Limits {
        max_function_lines: 7,
        max_file_lines: 10,
        max_nesting: 1,
        max_parameters: 2,
        max_branches: 2,
        ..Limits::default()
    }
}

const LONG: &str =
    "// long\nfn long() {\n    a();\n    b();\n    c();\n    d();\n    e();\n    f();\n}\n";
const DEEP: &str =
    "fn deep() {\n    if a {\n        if b {\n            c();\n        }\n    }\n}\n";
const FORKED: &str = "fn forked() {\n    if a {}\n    if b {}\n    if c {}\n}\n";
const WIDE: &str = "\n\nfn wide(a: u8, b: u8, c: u8) {}\n";
const SPACES: &str = "fn spaces() {}\nfn more() {} \n";

fn large() -> String {
    "const A: u8 = 0;\n".repeat(11)
}

/// One violation of each rule, each in a file of its own, and clean files.
fn planted() -> TempDir {
    let dir = init();
    let root = dir.path();
    write(root, "src/long.rs", LONG);
    write(root, "src/large.rs", &large());
    write(root, "src/nested/deep.rs", DEEP);
    write(root, "src/nested/forked.rs", FORKED);
    write(root, "src/nested/wide.rs", WIDE);
    write(root, "src/spaces.rs", SPACES);
    write(root, "src/clean.rs", "fn clean(a: u8) {}\n");
    write(root, "README.md", "a line \n");
    commit(root, "planted");
    dir
}

fn measure_and_review(dir: &Path, scope: &Resolved, limits: &Limits) -> Result<SizeReview> {
    let measured = measure_sizes(dir, scope, limits)?;
    size_review(dir, scope, measured.as_ref())
}

fn review(dir: &Path, scope: Scope) -> SizeReview {
    measure_and_review(dir, &resolved(dir, scope), &limits()).unwrap()
}

type At<'a> = (&'a str, &'a str, usize);

fn at(finding: &NewFinding) -> At<'_> {
    let path = finding.path.as_deref().unwrap();
    (finding.check.as_str(), path, finding.line.unwrap())
}

fn places(findings: &[NewFinding]) -> Vec<At<'_>> {
    let mut places: Vec<At<'_>> = findings.iter().map(at).collect();
    places.sort_by_key(|place| place.1);
    places
}

fn statuses(review: &SizeReview) -> Vec<CheckStatus> {
    review.checks.iter().map(|check| check.status).collect()
}

const RULES: usize = Rule::ALL.len();

const PLANTED: [At<'static>; RULES] = [
    ("size:file_lines", "src/large.rs", 1),
    ("size:function_lines", "src/long.rs", 2),
    ("size:nesting", "src/nested/deep.rs", 1),
    ("size:branches", "src/nested/forked.rs", 1),
    ("size:parameters", "src/nested/wide.rs", 3),
    ("size:trailing_spaces", "src/spaces.rs", 2),
];

#[test]
fn each_planted_violation_is_found_at_its_line() {
    let dir = planted();
    let found = review(dir.path(), Scope::Project);
    assert_eq!(places(&found.findings), PLANTED);
    assert_eq!(statuses(&found), [CheckStatus::Failed; RULES]);
    let checks: Vec<&str> = found.checks.iter().map(|c| c.check.as_str()).collect();
    let rules = Rule::ALL.map(|rule| format!("size:{}", rule.name()));
    assert_eq!(checks, rules);
    assert!(found.checks.iter().all(|check| check.note.is_empty()));
    assert_eq!(found.unmeasured, []);
}

#[test]
fn a_finding_says_what_was_measured_and_what_to_do() {
    let dir = planted();
    let found = review(dir.path(), paths(&["src/long.rs"]));
    let [finding] = &found.findings[..] else {
        panic!("{:?}", found.findings);
    };
    assert_eq!(finding.origin, Origin::Measured);
    assert_eq!(
        (finding.state, finding.severity),
        (FindingState::Open, Severity::Medium)
    );
    assert_eq!(finding.problem, "8 lines of code, at most 7");
    assert_eq!(finding.function.as_deref(), Some("long"));
    assert_eq!(finding.evidence, "Function `long`.");
    assert!(finding.suggestion.starts_with("Split the function"));
}

#[test]
fn oversized_tests_are_notes_that_fail_no_rule() {
    let dir = init();
    write(dir.path(), "tests/long.rs", LONG);
    commit(dir.path(), "test");
    let found = review(dir.path(), Scope::Project);
    let [note] = &found.findings[..] else {
        panic!("{:?}", found.findings);
    };
    assert_eq!(
        (note.state, note.severity),
        (FindingState::Note, Severity::Low)
    );
    assert_eq!(statuses(&found), [CheckStatus::Passed; RULES]);
}

#[test]
fn a_file_and_a_directory_get_the_project_result_for_their_paths() {
    let dir = planted();
    let all = review(dir.path(), Scope::Project).findings;
    for root in ["src/long.rs", "src/nested", "src/spaces.rs"] {
        let under = |finding: &&NewFinding| finding.path.as_ref().unwrap().starts_with(root);
        let expected: Vec<NewFinding> = all.iter().filter(under).cloned().collect();
        assert!(!expected.is_empty(), "{root}");
        assert_eq!(review(dir.path(), paths(&[root])).findings, expected);
    }
}

#[test]
fn a_project_in_a_folder_of_the_repository_is_named_from_there() {
    let dir = init();
    write(dir.path(), "project/a long name/long.rs", LONG);
    write(dir.path(), "outside.rs", LONG);
    commit(dir.path(), "nested");
    let found = review(&dir.path().join("project"), Scope::Project);
    assert_eq!(
        places(&found.findings),
        [("size:function_lines", "a long name/long.rs", 2)]
    );
}

#[test]
fn an_unchanged_oversized_function_counts_for_its_file_and_not_for_a_diff() {
    let dir = planted();
    let root = dir.path();
    write(root, "src/long.rs", &format!("{LONG}fn new() {{}}\n"));
    let diff = review(root, Scope::WorkingDiff);
    assert_eq!(diff.findings, []);
    assert_eq!(statuses(&diff), [CheckStatus::Passed; RULES]);
    let file = review(root, paths(&["src/long.rs"]));
    assert_eq!(places(&file.findings), [PLANTED[1]]);
}

#[test]
fn unread_files_are_named_under_the_rules_on_functions() {
    let dir = init();
    write(dir.path(), "open.rs", "const A: &str = \"never ends\n");
    commit(dir.path(), "open");
    let found = review(dir.path(), Scope::Project);
    assert_eq!(found.unmeasured[0].path, "open.rs");
    let note = "Functions not measured in open.rs: a text literal never ends";
    let notes: Vec<&str> = found.checks.iter().map(|c| c.note.as_str()).collect();
    assert_eq!(notes, [note, "", note, note, note, ""]);
}

#[test]
fn a_scope_without_source_code_is_not_applicable_unless_it_has_a_finding() {
    let dir = init();
    write(dir.path(), "README.md", "text \n");
    write(dir.path(), "data.toml", "a = 1\n");
    write(dir.path(), "LICENSE", "text\n");
    commit(dir.path(), "documents");
    let found = review(dir.path(), Scope::Project);
    let mut expected = [CheckStatus::NotApplicable; RULES];
    assert_eq!(statuses(&found), expected);
    assert_eq!(found.checks[0].note, "No file of the scope is source code.");

    write(dir.path(), "data.toml", "a = 1 \n");
    expected[RULES - 1] = CheckStatus::Failed;
    assert_eq!(statuses(&review(dir.path(), Scope::Project)), expected);

    write(dir.path(), "run", "#!/bin/sh\necho\n");
    let script = review(dir.path(), paths(&["run", "LICENSE"]));
    assert_eq!(statuses(&script), [CheckStatus::Passed; RULES]);
}

#[test]
fn switched_off_rules_measure_nothing() {
    let dir = planted();
    let off = Limits {
        off: Rule::ALL.to_vec(),
        ..limits()
    };
    let mut scope = resolved(dir.path(), Scope::Project);
    scope.commit = "not a commit".into();
    let found = measure_and_review(dir.path(), &scope, &off).unwrap();
    assert_eq!(statuses(&found), [CheckStatus::SwitchedOff; RULES]);
    assert_eq!((found.findings, found.unmeasured), (vec![], vec![]));
}

/// The project as it was at a commit, in a clone that leaves this one alone.
fn checked_out(commit: &str) -> TempDir {
    let dir = tempfile::tempdir().unwrap();
    let source = env!("CARGO_MANIFEST_DIR");
    let clone = ["clone", "--quiet", "--shared", "--no-checkout", source, "."];
    run(dir.path(), &clone);
    run(dir.path(), &["checkout", "--quiet", "--detach", commit]);
    assert!(git::is_clean(dir.path()));
    dir
}

#[test]
#[ignore = "needs the full Git history, which the CI checkout lacks"]
fn size_at_516da1118() {
    let dir = checked_out("516da1118");
    let scope = resolved(dir.path(), Scope::Project);
    let found = measure_and_review(dir.path(), &scope, &Limits::default()).unwrap();
    let open = |finding: &&NewFinding| finding.state == FindingState::Open;
    let failed: Vec<&NewFinding> = found.findings.iter().filter(open).collect();
    let files: HashSet<_> = failed.iter().map(|finding| &finding.path).collect();
    let per_rule = Rule::ALL.map(|rule| {
        let check = format!("size:{}", rule.name());
        let count = failed.iter().filter(|finding| finding.check == check);
        (rule.name(), count.count())
    });
    let notes = found.findings.len() - failed.len();
    println!(
        "516da1118: {} failed places in {} files, {notes} notes, {} unmeasured, {per_rule:?}",
        failed.len(),
        files.len(),
        found.unmeasured.len(),
    );
    assert_eq!((failed.len(), files.len()), (1213, 367));
}
