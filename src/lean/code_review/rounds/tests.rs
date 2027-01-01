use super::*;
use crate::lean::code_review::{FindingState, Freshness, Origin, Severity};

pub(in crate::lean::code_review) fn finding(
    number: u32,
    severity: Severity,
    path: &str,
) -> ReviewFinding {
    ReviewFinding {
        id: format!("id{number}"),
        number,
        part: 0,
        check: "R001".into(),
        origin: Origin::Judged,
        severity,
        state: FindingState::Open,
        path: (!path.is_empty()).then(|| path.to_owned()),
        line: Some(1),
        end_line: None,
        function: None,
        problem: "problem".into(),
        marked: true,
        outcome: None,
        outcome_note: String::new(),
        fix: None,
        unchecked: false,
        also: Vec::new(),
        revision: 1,
    }
}

fn many(from: u32, count: u32, severity: Severity, path: &str) -> Vec<ReviewFinding> {
    let numbers = from..from + count;
    numbers.map(|n| finding(n, severity, path)).collect()
}

fn numbers(findings: &[ReviewFinding]) -> Vec<Vec<u32>> {
    let rounds = rounds(&findings.iter().collect::<Vec<_>>());
    let numbers = |round: &Vec<&ReviewFinding>| round.iter().map(|one| one.number).collect();
    rounds.iter().map(numbers).collect()
}

#[test]
fn the_files_with_the_worst_findings_come_first_and_stay_whole() {
    let findings = [
        finding(1, Severity::Low, "b.rs"),
        finding(2, Severity::Medium, "a.rs"),
        finding(3, Severity::Critical, "b.rs"),
        finding(4, Severity::Medium, ""),
    ];
    assert_eq!(numbers(&findings), [[3, 1, 4, 2]]);
}

#[test]
fn a_file_that_no_longer_fits_waits_whole_for_the_next_round() {
    let mut findings = many(1, 60, Severity::High, "a.rs");
    findings.extend(many(61, 60, Severity::High, "b.rs"));
    let rounds = numbers(&findings);
    assert_eq!(rounds, [Vec::from_iter(1..=60), Vec::from_iter(61..=120)]);
}

#[test]
fn a_file_with_more_than_a_round_takes_is_split_by_severity() {
    let mut findings = many(1, 100, Severity::Low, "a.rs");
    findings.push(finding(101, Severity::High, "a.rs"));
    let rounds = numbers(&findings);
    assert_eq!(rounds.iter().map(Vec::len).collect::<Vec<_>>(), [ROUND, 1]);
    assert_eq!((rounds[0][0], rounds[1][0]), (101, 100));
}

#[test]
fn nothing_marked_makes_no_round() {
    assert!(rounds(&[]).is_empty());
}

#[test]
fn a_round_leaves_out_what_is_not_where_a_fix_starts() {
    let marked = [
        finding(1, Severity::High, "a.rs"),
        finding(2, Severity::High, "b.rs"),
    ];
    let at = |number: u32, freshness| PreviewedFinding {
        id: format!("id{number}"),
        number,
        freshness,
    };
    let away = at(1, Freshness::NotOnMain);
    let previewed = [away, at(2, Freshness::Ready { line: None })];
    let round = next_round(&marked, &previewed).unwrap();
    assert_eq!(round, [&marked[1]]);
    assert_eq!(next_round(&marked, &previewed[..1]), None);
}
