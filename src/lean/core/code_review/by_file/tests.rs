use super::listing::{Titles, Wanted, page, titles};
use super::*;
use crate::config::{CodeReviewUse, WorkKind};
use crate::lean::code_review::{Check, Choices, PartFile, Scope, check_title};
use crate::lean::code_size::Limits;
use crate::lean::store::{PartKind, PartState, ReviewState};
use CheckStatus::{Failed, NotApplicable, NotReached, Passed};

fn part(position: u32, files: &[&str], checks: &[&str], reason: Option<&str>) -> ReviewPart {
    let whole = |path: &&str| PartFile {
        path: (*path).into(),
        first_line: 1,
        last_line: 9,
    };
    ReviewPart {
        position,
        kind: PartKind::Judged,
        files: files.iter().map(whole).collect(),
        checks: checks.iter().map(|check| (*check).into()).collect(),
        reviewer: None,
        state: PartState::Done,
        turn: None,
        reason: reason.map(str::to_owned),
        text: None,
        revision: 1,
    }
}

fn check(id: &str, source: Source, enabled: bool) -> Check {
    Check {
        id: id.into(),
        source,
        text: format!("text of {id}"),
        enabled,
        used: CodeReviewUse::All,
    }
}

/// R2 is switched off.
fn inventory() -> Vec<Check> {
    let work = WorkKind::Implementation;
    vec![
        check("size:nesting", Source::Size, true),
        check("R1", Source::Risk(work), true),
        check("R2", Source::Risk(work), false),
        check("R3", Source::Hygiene, true),
        check("cmd:1", Source::Command, true),
    ]
}

/// The size part lists both files; the second risk part never ran.
fn review() -> CodeReview {
    let size = ReviewPart {
        kind: PartKind::Size,
        ..part(0, &["a.rs", "b.rs"], &["size:nesting", "R2"], None)
    };
    let parts = vec![
        size,
        part(1, &["a.rs", "b.rs"], &["R1", "R3"], None),
        part(2, &["b.rs"], &["R1"], Some("stopped by you")),
        part(3, &[], &["cmd:1"], None),
    ];
    CodeReview {
        id: "review".into(),
        conversation: "c".into(),
        scope: Scope::Project,
        snapshot: "s".into(),
        base: None,
        state: ReviewState::Stopped,
        reason: None,
        paused: false,
        inventory: inventory(),
        limits: Limits::default(),
        choices: Choices::for_scope(&Scope::Project),
        revision: 1,
        created_ms: 0,
        updated_ms: 0,
        parts,
        results: Vec::new(),
        unanswered: Vec::new(),
    }
}

fn result(check: &str, part: u32, status: CheckStatus, note: &str) -> ((String, u32), CheckResult) {
    let saved = CheckResult {
        check: check.into(),
        status,
        note: note.into(),
    };
    ((check.into(), part), saved)
}

fn saved() -> PartResults {
    PartResults::from([
        result("size:nesting", 0, Failed, ""),
        result("R2", 0, CheckStatus::SwitchedOff, ""),
        result("R1", 1, Passed, ""),
        result("R3", 1, NotApplicable, "no comparison in these files"),
        result("cmd:1", 3, Failed, "exit status: 1"),
    ])
}

fn failing(check: &str, part: u32, path: Option<&str>) -> FailingPlace {
    FailingPlace {
        check: check.into(),
        part,
        path: path.map(str::to_owned),
        fixed: false,
    }
}

fn places() -> Vec<FailingPlace> {
    vec![
        failing("size:nesting", 0, Some("a.rs")),
        failing("size:nesting", 0, Some("a.rs")),
        failing("cmd:1", 3, Some("a.rs")),
        failing("cmd:1", 3, Some("outside.rs")),
    ]
}

fn shown(checks: &[FileCheck]) -> Vec<(&str, CheckStatus, u64)> {
    let checks = checks.iter();
    checks
        .map(|found| (found.check.as_str(), found.status, found.places))
        .collect()
}

#[test]
fn a_file_has_the_findings_in_it_and_passed_a_failure_elsewhere() {
    let review = review();
    let view = ByFile::new(&review, saved(), places());
    let first = view.checks("a.rs");
    // The switched off check belongs to no file.
    assert_eq!(
        shown(&first),
        [
            ("R1", Passed, 0),
            ("R3", NotApplicable, 0),
            ("cmd:1", Failed, 1),
            ("size:nesting", Failed, 2)
        ]
    );
    assert_eq!(first[1].note, "no comparison in these files");
    // The command failed elsewhere, so nothing says the file passed it.
    let second = view.checks("b.rs");
    assert_eq!(
        shown(&second),
        [
            ("R1", NotReached, 0),
            ("R3", NotApplicable, 0),
            ("size:nesting", Passed, 0)
        ]
    );
    // One of its two parts is missing.
    assert_eq!(second[0].note, "stopped by you");
}

#[test]
fn a_failure_without_a_place_passes_no_file() {
    let review = review();
    let mut found = places();
    found.push(failing("R1", 1, None));
    let mut results = saved();
    results.extend([result("R1", 1, Failed, "")]);
    let view = ByFile::new(&review, results, found);
    let first = view.checks("a.rs");
    assert_eq!(shown(&first)[0], ("R1", Failed, 0));
    assert_eq!(first[0].note, prompts::FAILURE_NAMES_NO_PLACE);
}

#[test]
fn files_left_counts_what_has_no_result_once_per_file() {
    let review = review();
    let left = ByFile::new(&review, saved(), places()).files_left();
    assert_eq!(left, BTreeMap::from([("R1", 1)]));
    let none = ByFile::new(&review, PartResults::new(), Vec::new()).files_left();
    let expected = BTreeMap::from([("R1", 2), ("R3", 2), ("size:nesting", 2)]);
    assert_eq!(none, expected);
}

#[test]
fn paths_are_paged_in_order() {
    let review = review();
    let view = ByFile::new(&review, saved(), places());
    assert_eq!(view.paths_after("").collect::<Vec<_>>(), ["a.rs", "b.rs"]);
    assert_eq!(view.paths_after("a.rs").collect::<Vec<_>>(), ["b.rs"]);
    assert_eq!(view.paths_after("b.rs").count(), 0);
}

#[test]
fn a_page_of_files_says_whether_more_follow() {
    let review = review();
    let view = ByFile::new(&review, saved(), places());
    let files = |after, limit, states| {
        let wanted = Wanted::new(states, "");
        let (files, more) = page(&view, &Titles::new(), (after, limit), &wanted);
        let paths = files.into_iter().map(|file| file.path);
        (paths.collect::<Vec<_>>(), more)
    };
    assert_eq!(files("", 1, vec![]), (vec!["a.rs".to_owned()], true));
    assert_eq!(files("a.rs", 1, vec![]), (vec!["b.rs".to_owned()], false));
    // Only the second file has a check that was not reached.
    let unreached = files("", 1, vec![NotReached]);
    assert_eq!(unreached, (vec!["b.rs".to_owned()], false));
}

#[test]
fn a_fixed_finding_keeps_the_file_failed_and_is_counted_apart() {
    let review = review();
    let gone = FailingPlace {
        fixed: true,
        ..failing("size:nesting", 0, Some("b.rs"))
    };
    let view = ByFile::new(&review, saved(), vec![gone]);
    let checks = view.checks("b.rs");
    let found = checks.iter().find(|found| found.check == "size:nesting");
    let found = found.unwrap();
    assert_eq!((found.status, found.places, found.fixed), (Failed, 0, 1));
}

#[test]
fn text_finds_a_gate_by_the_title_the_screen_shows() {
    let mut review = review();
    let gate = Source::Gate(WorkKind::SecurityPerformance);
    let id = "gate:security-performance-audit";
    review.inventory.push(check(id, gate, true));
    let found = vec![failing(id, 3, Some("a.rs"))];
    let view = ByFile::new(&review, saved(), found);
    let title = check_title(id, Some(gate), "");
    let wanted = Wanted::new(vec![], &title);
    let kept = wanted.keep("a.rs", view.checks("a.rs"), &titles(&review));
    assert_ne!(title, id);
    assert_eq!(kept.len(), 1, "{title}");
    assert_eq!(kept[0].check, id);
}

#[test]
fn state_and_text_choose_the_checks_of_a_file() {
    let review = review();
    let view = ByFile::new(&review, saved(), places());
    let names = titles(&review);
    let kept = |states: Vec<CheckStatus>, text: &str| {
        let wanted = Wanted::new(states, text);
        let found = wanted.keep("a.rs", view.checks("a.rs"), &names);
        let ids = found.into_iter().map(|found| found.check);
        ids.collect::<Vec<_>>()
    };
    assert_eq!(kept(vec![Failed], ""), ["cmd:1", "size:nesting"]);
    assert_eq!(kept(vec![], "NESTING"), ["size:nesting"]);
    assert_eq!(kept(vec![], "text of r3"), ["R3"]);
    assert_eq!(kept(vec![], "comparison"), ["R3"]);
    assert_eq!(kept(vec![Passed], "a.rs"), ["R1"]);
    assert_eq!(kept(vec![Passed], "nesting"), Vec::<String>::new());
}
