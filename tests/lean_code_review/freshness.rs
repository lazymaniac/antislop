//! Where the code of each marked finding is when a fix is previewed.

use crate::project::{LONG, Project, commit, commit_index, run, write};
use crate::support::contained_change;
use antislop::lean::code_review::{FixCheck, FixPreview, Freshness, Scope};
use antislop::lean::store::ReviewFinding;
use antislop::lean::tasks::AgentSet;
use std::collections::BTreeMap;
use std::fs::{self, File, Permissions};
use std::os::unix::fs::PermissionsExt;
use std::sync::Arc;

const DELETED: &str = "the file was deleted since the review";
const CHANGED: &str = "the code changed since the review";
const REPEATED: &str = "its lines occur more than once in the file and cannot be matched";

fn ready(line: usize) -> Freshness {
    Freshness::Ready { line: Some(line) }
}

fn outdated(reason: &'static str) -> Freshness {
    Freshness::Outdated { reason }
}

/// A project whose one command fails and names `places`.
pub fn naming(places: &[&str]) -> Project {
    let quoted: Vec<String> = places.iter().map(|place| format!("'{place}'")).collect();
    let command = format!("printf '%s\\n' {}; exit 1", quoted.join(" "));
    Project::with_commands(&[command])
}

/// Reviews the whole project and marks the findings `wanted` picks.
pub fn marked(project: &Project, wanted: impl Fn(&ReviewFinding) -> bool) -> String {
    let review = project.review(&Scope::Project).unwrap();
    mark_finished(project, review, wanted)
}

/// Waits for `review` to end and marks the `wanted` findings.
pub fn mark_finished(
    project: &Project,
    review: String,
    wanted: impl Fn(&ReviewFinding) -> bool,
) -> String {
    project.finished();
    let findings = project.findings(&review).into_iter().filter(wanted);
    let ids: Vec<String> = findings.map(|finding| finding.id).collect();
    let marking = project.core.mark_review_findings(&review, &ids, true);
    marking.unwrap();
    review
}

pub fn preview(project: &Project) -> Arc<FixPreview> {
    match project.core.preview_fix(&project.conversation).unwrap() {
        FixCheck::Shown(preview) => preview,
        FixCheck::Blocked(reason) => panic!("blocked: {reason}"),
    }
}

/// What the preview says about each marked finding, by check and path.
fn judged(project: &Project, review: &str) -> BTreeMap<String, Freshness> {
    let findings = project.findings(review);
    let named = |id: &str| {
        let finding = findings.iter().find(|finding| finding.id == id).unwrap();
        let path = finding.path.clone().unwrap_or_default();
        match finding.check.starts_with("size:") {
            true => format!("{} {path}", finding.check),
            false => path,
        }
    };
    let preview = preview(project);
    let judged = preview.findings.iter();
    judged
        .map(|found| (named(&found.id), found.freshness))
        .collect()
}

fn expected<const N: usize>(entries: [(&str, Freshness); N]) -> BTreeMap<String, Freshness> {
    let entries = entries.into_iter();
    entries.map(|(name, at)| (name.to_owned(), at)).collect()
}

fn command_finding(finding: &ReviewFinding) -> bool {
    finding.check.starts_with("cmd:")
}

fn commit_only(project: &Project, paths: &[&str]) {
    run(&project.root, &[&["add", "-A", "--"], paths].concat());
    commit_index(&project.root, &["-m", "later"]);
}

/// One file for each place the code of a finding can be. `dirty.rs` has
/// uncommitted content when it is reviewed.
fn reviewed_cases() -> (Project, String) {
    let project = naming(&[
        "src/same.rs:1: bad",
        "src/moved.rs:2: bad",
        "src/changed.rs:1: bad",
        "src/gone.rs:1: bad",
        "src/twice.rs:1: bad",
        "src/edited.rs:1: bad",
        "src/dirty.rs:1: bad",
    ]);
    let root = &project.root;
    write(root, "src/same.rs", "fn same() {}\n");
    write(root, "src/moved.rs", "// top\nfn moved() {}\n");
    write(root, "src/changed.rs", "fn changed() {}\n");
    write(root, "src/gone.rs", "fn gone() {}\n");
    write(root, "src/twice.rs", "dup();\nother();\ndup();\n");
    write(root, "src/edited.rs", "dup();\nother();\ndup();\n");
    write(root, "src/dirty.rs", "fn old() {}\n");
    commit(root, "cases");
    write(root, "src/edited.rs", "dup();\nother();\ndup();\nmore();\n");
    write(root, "src/dirty.rs", "fn uncommitted() {}\n");
    let review = marked(&project, command_finding);
    (project, review)
}

/// What `main` gets after the review.
fn change_main(project: &Project) {
    let root = &project.root;
    write(root, "src/moved.rs", "// new\n\n// top\nfn moved() {}\n");
    write(root, "src/changed.rs", "fn other() {}\n");
    fs::remove_file(root.join("src/gone.rs")).unwrap();
    write(root, "src/twice.rs", "dup();\nanother();\ndup();\n");
    let edited = ["moved", "changed", "gone", "twice"].map(|name| format!("src/{name}.rs"));
    commit_only(project, &edited.each_ref().map(String::as_str));
}

#[test]
fn lines_are_found_on_main_in_the_working_tree_or_nowhere() {
    let (project, review) = reviewed_cases();
    change_main(&project);
    let expected = expected([
        ("src/same.rs", ready(1)),
        ("src/moved.rs", ready(4)),
        ("src/changed.rs", outdated(CHANGED)),
        ("src/gone.rs", outdated(DELETED)),
        ("src/twice.rs", outdated(REPEATED)),
        ("src/edited.rs", outdated(REPEATED)),
        ("src/dirty.rs", Freshness::NotOnMain),
    ]);
    assert_eq!(judged(&project, &review), expected);
    let preview = preview(&project);
    assert_eq!(preview.fixes, 6);
    assert_eq!(
        preview.recommendation.as_ref().unwrap().agents,
        AgentSet::default()
    );
}

#[test]
fn code_of_a_feature_branch_is_not_on_main_while_it_is_checked_out() {
    let project = naming(&["src/feature.rs:1: bad"]);
    run(&project.root, &["checkout", "-qb", "feature"]);
    write(&project.root, "src/feature.rs", "fn feature() {}\n");
    commit(&project.root, "feature");
    let review = marked(&project, command_finding);

    let left_out = expected([("src/feature.rs", Freshness::NotOnMain)]);
    assert_eq!(judged(&project, &review), left_out);
    assert_eq!(preview(&project).fixes, 0);

    run(&project.root, &["checkout", "-q", "main"]);
    let gone = expected([("src/feature.rs", outdated(DELETED))]);
    assert_eq!(judged(&project, &review), gone);
}

#[test]
fn size_findings_are_matched_by_measuring_again() {
    let project = Project::new();
    write(&project.root, "src/later.rs", LONG);
    let review = marked(&project, |finding| finding.check.starts_with("size:"));
    let lines = "size:function_lines src/long.rs";
    let spaces = "size:trailing_spaces src/spaces.rs";
    let later = "size:function_lines src/later.rs";
    let before = expected([
        (lines, ready(1)),
        (spaces, ready(1)),
        (later, Freshness::NotOnMain),
    ]);
    assert_eq!(judged(&project, &review), before);
    let agents = preview(&project).recommendation.clone().unwrap().agents;
    assert_eq!(agents, contained_change());

    write(&project.root, "src/long.rs", &format!("// moved\n\n{LONG}"));
    write(&project.root, "src/spaces.rs", "fn spaces() {}\n");
    commit_only(&project, &["src/long.rs", "src/spaces.rs"]);

    let after = expected([
        (lines, ready(3)),
        (spaces, outdated(CHANGED)),
        (later, Freshness::NotOnMain),
    ]);
    assert_eq!(judged(&project, &review), after);
}

#[test]
fn a_command_finding_without_a_path_is_always_ready() {
    let project = Project::with_commands(&["echo broken; exit 1".into()]);
    marked(&project, command_finding);
    let preview = preview(&project);
    let judged: Vec<Freshness> = preview.findings.iter().map(|f| f.freshness).collect();
    assert_eq!(judged, [Freshness::Ready { line: None }]);
}

#[test]
fn without_a_local_main_the_preview_names_the_reason() {
    let project = Project::new();
    marked(&project, |_| true);
    run(&project.root, &["branch", "-m", "main", "trunk"]);
    let check = project.core.preview_fix(&project.conversation).unwrap();
    let FixCheck::Blocked(reason) = check else {
        panic!("{check:?}");
    };
    assert!(reason.contains("`main` does not exist"), "{reason}");
}

#[test]
fn a_marked_file_that_cannot_be_read_blocks_the_preview_with_its_error() {
    let project = naming(&["src/new.rs:1: bad"]);
    let new = project.root.join("src/new.rs");
    write(&project.root, "src/new.rs", "fn new() {}\n");
    marked(&project, command_finding);
    fs::set_permissions(&new, Permissions::from_mode(0o000)).unwrap();
    // Permissions do not stop root, so there is nothing to test then.
    if File::open(&new).is_ok() {
        return;
    }
    let check = project.core.preview_fix(&project.conversation).unwrap();
    fs::set_permissions(&new, Permissions::from_mode(0o644)).unwrap();
    let FixCheck::Blocked(reason) = check else {
        panic!("{check:?}");
    };
    assert!(reason.contains("src/new.rs"), "{reason}");
    assert!(reason.contains("Permission denied"), "{reason}");
}
