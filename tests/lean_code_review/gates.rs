//! The quality gates in a real review, played by the fixture CLI.

use crate::common;
use crate::judged::fixture::{Agents, Mark, result, status};
use crate::project::{run, write};
use crate::runner::repository_state;
use antislop::config::WorkKind;
use antislop::lean::code_review::{CheckStatus, FindingState, Scope};
use antislop::lean::store::{CodeReview, PartKind, PartState, ReviewPart};
use antislop::lean::tasks::work_kind_name;
use std::collections::BTreeSet;

const PROJECT_TESTER: &str = "code-reviewer:project";
const GATES: [&str; 3] = [
    "gate:code-quality",
    "gate:review-testing",
    "gate:security-performance-audit",
];
/// A command that the shell cannot run, so it has no result.
const MISSING: &str = "no-such-tool-xyz";
/// Changes a file and leaves a new one in its checkout.
const WRITES: &str = "echo done >> src/a.rs && touch made-by-command";

fn planted_files() -> Vec<(&'static str, String)> {
    vec![
        (".gitignore", "target/\n".into()),
        ("other/b.rs", "// PLANTED\n".into()),
        ("src/a.rs", "fn a() {}\n// PLANTED\n".into()),
    ]
}

fn gate_parts(review: &CodeReview) -> Vec<&ReviewPart> {
    let parts = review.parts.iter();
    parts.filter(|part| part.kind == PartKind::Gate).collect()
}

fn gate_marks(agents: &Agents) -> Vec<Mark> {
    let marks = agents.marks().into_iter();
    marks
        .filter(|mark| mark.event == "start" && mark.lane == "gate")
        .collect()
}

/// Every gate finding with its path and state.
fn gate_findings(agents: &Agents, review: &str) -> BTreeSet<(String, String, bool)> {
    let findings = agents.project.findings(review).into_iter();
    let gates = findings.filter(|finding| finding.check.starts_with("gate:"));
    gates
        .map(|finding| {
            assert_ne!(finding.state, FindingState::Candidate);
            let inside = finding.state == FindingState::Open;
            assert!(inside || finding.state == FindingState::Outside);
            (finding.check, finding.path.unwrap(), inside)
        })
        .collect()
}

#[test]
fn gates_confirm_findings_inside_the_scope_and_outside_it() {
    let agents = Agents::new(&planted_files(), false);
    let review = agents.reviewed(&Scope::Paths(vec!["src/a.rs".into()]));

    let expected = GATES.iter().flat_map(|gate| {
        [("src/a.rs", true), ("other/b.rs", false)]
            .map(|(path, inside)| (gate.to_string(), path.to_owned(), inside))
    });
    assert_eq!(gate_findings(&agents, &review.id), expected.collect());
    for gate in GATES {
        assert_eq!(status(&review, gate), CheckStatus::Failed);
    }
    assert_own_turns_and_reviewers(&agents, &review);
}

/// One check and one confirm turn for each gate, one gate after another, by the
/// same two agents with the reviewer of the gate's work kind.
fn assert_own_turns_and_reviewers(agents: &Agents, review: &CodeReview) {
    let parts = gate_parts(review);
    let expected = parts
        .iter()
        .flat_map(|_| [PROJECT_TESTER, "code-verifier:project"]);
    let marks = gate_marks(agents);
    let ran: Vec<&str> = marks.iter().map(|mark| mark.role.as_str()).collect();
    assert_eq!(ran, expected.collect::<Vec<_>>());
    let project = &agents.project;
    let kinds = [
        WorkKind::CodeQuality,
        WorkKind::Testing,
        WorkKind::SecurityPerformance,
    ];
    for (part, kind) in parts.iter().zip(kinds) {
        let reviewer = project.config.routing[work_kind_name(kind)]
            .reviewer
            .as_ref();
        assert_eq!(part.reviewer.as_ref().map(|used| &used.profile), reviewer);
    }
}

#[test]
fn a_gate_that_cannot_run_is_not_reached_with_its_reason_and_runs_again() {
    let agents = Agents::new(&[("src/a.rs", "fn a() {}\n".into())], false);
    agents.set(".notrun", "gate:review-testing\n");
    let review = agents.reviewed(&Scope::Project);

    let unrun = result(&review, "gate:review-testing");
    assert_eq!(unrun.status, CheckStatus::NotReached, "{unrun:?}");
    assert_eq!(unrun.note, "cargo: command not found");
    let part = gate_parts(&review)[1];
    assert_eq!(part.state, PartState::Failed);
    assert_eq!(part.reason.as_deref(), Some("cargo: command not found"));
    for gate in [GATES[0], GATES[2]] {
        assert_eq!(status(&review, gate), CheckStatus::Passed);
    }
    let before = gate_marks(&agents).len();

    agents.unset(".notrun");
    agents
        .project
        .core
        .continue_code_review(&review.id)
        .unwrap();
    let continued = agents.finished();

    assert_eq!(
        status(&continued, "gate:review-testing"),
        CheckStatus::Passed
    );
    let again = gate_marks(&agents).split_off(before);
    let again: Vec<&str> = again.iter().map(|mark| mark.role.as_str()).collect();
    assert_eq!(again, [PROJECT_TESTER]);
}

/// A project with commands, one of which writes into its checkout and one of
/// which cannot run, and uncommitted work that the review must not touch.
fn writing_project() -> Agents {
    let agents = Agents::configured(&planted_files(), |config| {
        common::run_commands(config, &[WRITES, "true", MISSING]);
    });
    write(&agents.project.root, "src/staged.rs", "fn staged() {}\n");
    run(&agents.project.root, &["add", "src/staged.rs"]);
    write(&agents.project.root, "src/a.rs", "fn a() {}\n// edited\n");
    agents
}

#[test]
fn commands_and_gates_write_into_their_checkouts_and_leave_the_project_alone() {
    let agents = writing_project();
    let before = repository_state(&agents.project.root);

    let review = agents.reviewed(&Scope::Project);

    assert_eq!(repository_state(&agents.project.root), before);
    assert_gate_checkout(&agents, &review);
}

/// Each agent of a gate found the reviewed commit restored, with what earlier
/// ones built, and was told what the commands found and which did not run.
fn assert_gate_checkout(agents: &Agents, review: &CodeReview) {
    let marks = gate_marks(agents);
    assert_eq!(marks.len(), 6);
    let checkout = format!("code-reviews/{}/gates", review.id);
    let told = [
        "Project commands that already ran".to_owned(),
        format!("- `{WRITES}`: passed. "),
        "- `true`: passed. ".to_owned(),
        "Project commands that did not run to a result".to_owned(),
        format!("- `{MISSING}`: not_reached. "),
    ];
    for (earlier, mark) in marks.iter().enumerate() {
        assert!(mark.checkout.ends_with(&checkout), "{mark:?}");
        assert!(!mark.dirty, "{mark:?}");
        assert_eq!(mark.built.len(), earlier, "{mark:?}");
        if mark.role == PROJECT_TESTER {
            for (line, start) in mark.told.iter().zip(&told) {
                assert!(line.starts_with(start), "{line}");
            }
            assert!(mark.told.len() >= told.len(), "{mark:?}");
        }
    }
    let state = agents.project.directory.path().join("state");
    assert!(!state.join(&checkout).exists());
}
