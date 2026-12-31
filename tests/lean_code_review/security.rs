//! A security review from its start to the plan of its upgrades, played by the
//! fixture CLI.

use crate::freshness::preview;
use crate::judged::fixture::{Agents, status};
use antislop::lean::code_review::{CheckStatus, Choices, FindingState, Scope, Topic};
use antislop::lean::store::{CodeReview, PartKind, PartState, ReviewFinding};
use antislop::lean::tasks::{AgentSet, OptionalAgent};
use std::collections::BTreeSet;

const DEPENDENCIES: [&str; 3] = ["D001", "D002", "D003"];

/// Two package managers, one of which has a manifest with a problem.
fn project() -> Agents {
    let files = [
        (".gitignore", "target/\n"),
        ("Cargo.toml", "[dependencies]\nold = \"1\" # PLANTED\n"),
        ("src/a.rs", "fn a() {}\n// PLANTED\n"),
        ("web/package.json", "{}\n"),
    ];
    let files = files.map(|(path, content)| (path, content.to_owned()));
    Agents::new(&files, false)
}

fn reviewed(agents: &Agents, topic: Topic) -> CodeReview {
    let choices = Choices::usual(&Scope::Project, topic);
    agents.reviewed_with(&Scope::Project, choices)
}

/// The checks and the files of each part that asks about dependencies.
fn dependency_parts(review: &CodeReview) -> Vec<(Vec<String>, Vec<String>)> {
    let parts = review.parts.iter().filter(|part| {
        part.kind == PartKind::Gate && part.checks.iter().any(|check| check.starts_with('D'))
    });
    let parts = parts.map(|part| {
        let files = part.files.iter().map(|file| file.path.clone());
        (part.checks.clone(), files.collect())
    });
    parts.collect()
}

fn marked(findings: &[ReviewFinding]) -> BTreeSet<&str> {
    let marked = findings.iter().filter(|finding| finding.marked);
    marked.map(|finding| finding.check.as_str()).collect()
}

#[test]
fn outdated_dependencies_are_marked_and_their_fix_is_an_upgrade() {
    let agents = project();
    let review = reviewed(&agents, Topic::Security);

    assert_eq!(review.choices.topic, Topic::Security);
    let expected = ["Cargo.toml", "web/package.json"].iter().flat_map(|path| {
        DEPENDENCIES.map(|check| (vec![check.to_owned()], vec![(*path).to_owned()]))
    });
    assert_eq!(dependency_parts(&review), expected.collect::<Vec<_>>());
    assert!(
        review
            .parts
            .iter()
            .all(|part| part.kind != PartKind::Command)
    );

    let findings = agents.project.findings(&review.id);
    assert_eq!(marked(&findings), BTreeSet::from(["D001", "D002"]));
    let kept: Vec<&ReviewFinding> = findings
        .iter()
        .filter(|finding| finding.state == FindingState::Open)
        .collect();
    let weaknesses = kept.iter().filter(|finding| finding.check.starts_with('S'));
    assert_eq!(weaknesses.count(), 1, "found, but not marked");
    for check in DEPENDENCIES {
        assert_eq!(status(&review, check), CheckStatus::Failed);
        let own = kept.iter().filter(|finding| finding.check == check);
        let paths: Vec<_> = own.map(|finding| finding.path.as_deref()).collect();
        assert_eq!(paths, [Some("Cargo.toml")], "{check}");
    }
    assert_upgrade_is_planned(&agents);
}

/// The fix starts in the same session with the marks as they were set.
fn assert_upgrade_is_planned(agents: &Agents) {
    let project = &agents.project;
    let shown = preview(project);
    assert_eq!(shown.fixes, 2);
    let advised = shown.recommendation.as_ref().unwrap();
    let all = AgentSet::default();
    assert_eq!(
        advised.agents,
        all.without(&OptionalAgent::SecurityPerformance)
    );
    let core = &project.core;
    let session = core
        .fix_findings(&project.conversation, &shown.token, advised.agents.clone())
        .unwrap();
    assert_eq!(session, project.conversation);
    let confirmed = core.store.workflow(&session).unwrap().summary;
    assert!(confirmed.contains("newest stable release"), "{confirmed}");
}

#[test]
fn a_registry_that_does_not_answer_leaves_only_its_question_open() {
    let agents = project();
    agents.set(".notrun", "D002 web/package.json\n");
    let review = reviewed(&agents, Topic::Security);

    assert_eq!(status(&review, "D001"), CheckStatus::Failed);
    let failed = review
        .parts
        .iter()
        .filter(|part| part.state == PartState::Failed);
    let failed: Vec<&str> = failed.map(|part| part.checks[0].as_str()).collect();
    assert_eq!(failed, ["D002"]);

    agents.unset(".notrun");
    let core = &agents.project.core;
    core.continue_code_review(&review.id).unwrap();
    let continued = agents.finished();
    let done = |part: &antislop::lean::store::ReviewPart| part.state == PartState::Done;
    assert!(continued.parts.iter().all(done));
}

#[test]
fn quality_and_security_are_reviewed_in_one_go() {
    let agents = project();
    let review = reviewed(&agents, Topic::Both);

    assert_eq!(review.choices.topic, Topic::Both, "told from its checks");
    let asked: Vec<&str> = review.results.iter().map(|it| it.check.as_str()).collect();
    let once: BTreeSet<&str> = asked.iter().copied().collect();
    assert_eq!(asked.len(), once.len(), "a check has one result");
    for check in [
        "size:function_lines",
        "H003",
        "S001",
        "gate:security",
        "D001",
    ] {
        assert!(once.contains(check), "{check} is missing");
    }
    assert!(!once.contains("R052"), "S003 asks about injection");
    assert_eq!(dependency_parts(&review).len(), 2 * DEPENDENCIES.len());
    let findings = agents.project.findings(&review.id);
    let marked = marked(&findings);
    assert!(marked.is_superset(&BTreeSet::from(["D001", "D002"])));
}
