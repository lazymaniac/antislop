//! Checking the findings of a fix session again after it ended.

#[path = "recheck/fixture.rs"]
pub mod fixture;

use crate::common;
use crate::project::{commit, run};
use antislop::lean::code_review::Outcome;
use antislop::lean::tasks::Team;
use fixture::{FILES, Fixture, moved, solved};
use rusqlite::Connection;
use std::fs;

const CANCELLED: &str = "the fix session was cancelled";
const STOPPED: &str = "the plan stopped before it was done; \
                       cancel or delete the fix session to release the finding";

/// Runs the fix to the end and returns its session.
pub fn fixed(fixture: &Fixture, team: Team) -> String {
    let session = fixture.planned(team);
    fixture.start(&session);
    fixture.settled();
    session
}

fn assert_all(fixture: &Fixture, outcome: Outcome, note: &str) {
    for found in fixture.outcomes() {
        assert_eq!(found, (Some(outcome), note.to_owned()));
    }
}

fn user_files_are_unchanged(fixture: &Fixture) {
    let root = &fixture.project.root;
    for (path, content) in FILES {
        assert_eq!(fs::read_to_string(root.join(path)).unwrap(), content);
    }
    assert_eq!(run(root, &["status", "--porcelain"]), "");
}

#[test]
fn findings_whose_problem_is_gone_end_as_fixed() {
    let fixture = Fixture::new(solved());

    let session = fixed(&fixture, Team::SmallChange);

    let completed = fixture.event(&session, "session_completed").unwrap();
    let branch = completed["branch"].as_str().unwrap();
    assert_all(&fixture, Outcome::Fixed, &format!("fixed on `{branch}`"));
    user_files_are_unchanged(&fixture);
    assert!(!fixture.checkouts().join("recheck").exists());
    let store = &fixture.project.core.store;
    let counts = store.code_review_finding_counts(&fixture.review).unwrap();
    // The command has a second finding.
    for (finding, fixed) in fixture.findings.iter().zip([1, 2, 1]) {
        assert_eq!(counts[&finding.check].get("fixed"), Some(&fixed));
        assert_eq!(counts[&finding.check].get("open"), None);
    }
}

#[test]
fn findings_whose_problem_stays_end_as_failing_and_can_be_marked_again() {
    let fixture = Fixture::new(moved());

    let session = fixed(&fixture, Team::SmallChange);

    let completed = fixture.event(&session, "session_completed").unwrap();
    let branch = completed["branch"].as_str().unwrap();
    let at = |place: &str| format!("still reported at {place} on `{branch}`");
    let notes = [
        at("src/long.rs:2"),
        at("src/cmd.rs:2"),
        format!("still there on `{branch}`"),
    ];
    let expected = notes.map(|note| (Some(Outcome::Failing), note));
    assert_eq!(fixture.outcomes(), expected);
    // Two findings of the command, one run of it.
    assert_eq!(fixture.runs(completed["commit"].as_str().unwrap()), 1);
    let ids: Vec<String> = fixture.findings.iter().map(|f| f.id.clone()).collect();
    let core = &fixture.project.core;
    core.mark_review_findings(&fixture.review, &ids, true)
        .unwrap();
}

/// The outcome and note of each finding of the command: the one told above its
/// place and the one told on its line.
fn command_outcomes(fixture: &Fixture) -> Vec<(Option<Outcome>, String)> {
    let rows = fixture.project.findings(&fixture.review).into_iter();
    let mut rows: Vec<_> = rows.filter(|row| row.check.starts_with("cmd:")).collect();
    rows.sort_by_key(|row| row.line);
    let store = &fixture.project.core.store;
    let detail = |id: &str| store.code_review_finding(&fixture.review, id).unwrap();
    let details = rows.iter().map(|row| detail(&row.id));
    details
        .map(|detail| {
            assert_eq!(detail.finding.path.as_deref(), Some("src/cmd.rs"));
            (detail.finding.outcome, detail.outcome_note)
        })
        .collect()
}

#[test]
fn a_problem_still_reported_with_dots_in_its_path_keeps_its_finding_failing() {
    let fixture = Fixture::with_dotted_places(moved());

    let session = fixed(&fixture, Team::SmallChange);

    let completed = fixture.event(&session, "session_completed").unwrap();
    let branch = completed["branch"].as_str().unwrap();
    let expected = [2, 4].map(|line| {
        let note = format!("still reported at src/cmd.rs:{line} on `{branch}`");
        (Some(Outcome::Failing), note)
    });
    assert_eq!(command_outcomes(&fixture), expected);
}

#[test]
fn a_problem_gone_from_a_path_with_dots_ends_its_finding_as_fixed() {
    let fixture = Fixture::with_dotted_places(solved());

    fixed(&fixture, Team::SmallChange);

    let outcomes = command_outcomes(&fixture).into_iter();
    let outcomes: Vec<_> = outcomes.map(|found| found.0).collect();
    assert_eq!(outcomes, [Some(Outcome::Fixed); 2]);
}

/// The other half of the rule: a session without final audit records no
/// completion, so the report of its approved tasks ends it.
#[test]
fn a_session_without_final_audit_is_checked_after_its_report_and_a_restart() {
    let mut writes = solved();
    writes["src/cmd.rs"] = moved()["src/cmd.rs"].clone();
    let fixture = Fixture::new(writes);
    let session = fixed(&fixture, Team::NoQualityGates);
    assert!(!fixture.has_event(&session, "session_completed"));
    let after_fix = fixture.outcomes();
    let outcomes = after_fix.each_ref().map(|found| found.0);
    let expected = [Outcome::Fixed, Outcome::Failing, Outcome::Fixed];
    assert_eq!(outcomes, expected.map(Some), "{after_fix:?}");
    let id = fixture.findings[0].id.clone();

    // As if the runtime ended right after the report.
    let project = fixture.project.restart_after(|state| {
        let sql = "UPDATE code_review_findings SET outcome='fixing',outcome_note='' WHERE id=?1";
        let database = Connection::open(state.join("core.db")).unwrap();
        database.execute(sql, [&id]).unwrap();
    });
    let fixture = Fixture { project, ..fixture };

    assert_eq!(fixture.settled(), after_fix);
    user_files_are_unchanged(&fixture);
}

/// Runs a fix that `control` keeps from its goal and waits for its findings to
/// say so.
fn stopped(control: &str, team: Team) -> (Fixture, String) {
    let fixture = Fixture::new(solved());
    fixture.set(control, "");
    let session = fixture.planned(team);
    fixture.start(&session);
    common::wait_until("the plan stops", || {
        let found = fixture.outcomes();
        found.iter().all(|found| found.1 == STOPPED)
    });
    assert!(fixture.all(Outcome::Fixing));
    (fixture, session)
}

fn stops_and_is_cancelled(control: &str, team: Team) {
    let (fixture, session) = stopped(control, team);

    fixture.project.core.cancel(&session);

    assert_all(&fixture, Outcome::Left, CANCELLED);
}

#[test]
fn a_stopped_plan_keeps_its_findings_until_the_session_is_cancelled() {
    stops_and_is_cancelled(".fail", Team::NoQualityGates);
}

#[test]
fn a_rejected_final_audit_says_how_to_release_the_findings() {
    stops_and_is_cancelled(".reject", Team::SmallChange);
}

#[test]
fn a_restart_during_the_final_audit_says_how_to_release_the_findings() {
    let (fixture, session) = stopped(".reject", Team::SmallChange);
    common::wait_until("the fix session is idle", || {
        fixture.project.core.is_idle(&session)
    });

    // As if the runtime ended while the auditor ran.
    let project = fixture.project.restart_after(|state| {
        let database = Connection::open(state.join("core.db")).unwrap();
        let unreported = "DELETE FROM events WHERE kind='plan_report_published';
            UPDATE code_review_findings SET outcome_note='';";
        database.execute_batch(unreported).unwrap();
    });
    let fixture = Fixture { project, ..fixture };

    // The start continues the audit, which ends as before.
    common::wait_until("the plan stopped again", || {
        fixture.has_event(&session, "plan_report_published")
            && fixture.project.core.is_idle(&session)
    });
    assert_all(&fixture, Outcome::Fixing, STOPPED);
}

#[test]
fn another_diagnostic_left_in_the_file_does_not_keep_a_finding_failing() {
    let mut writes = solved();
    writes["src/cmd.rs"] = "// fine\n// fine\n// BROKEN two\n".into();
    let fixture = Fixture::new(writes);

    fixed(&fixture, Team::SmallChange);

    assert!(fixture.all(Outcome::Fixed), "{:?}", fixture.outcomes());
}

#[test]
fn a_shutdown_that_cancels_every_session_releases_no_finding() {
    let fixture = Fixture::new(solved());
    let session = fixture.planned(Team::SmallChange);
    let state = fixture.project.directory.path().join("state");
    fs::write(state.join("stopped"), []).unwrap();

    fixture.project.core.cancel(&session);

    assert!(fixture.all(Outcome::Waiting));
}

#[test]
fn a_deleted_fix_session_leaves_its_findings() {
    let fixture = Fixture::new(solved());
    let session = fixture.planned(Team::SmallChange);
    assert!(fixture.all(Outcome::Waiting));

    fixture
        .project
        .core
        .delete_session(&session, false)
        .unwrap();

    assert_all(&fixture, Outcome::Left, "the fix session was deleted");
}

#[test]
fn a_deleted_fix_session_lists_its_settled_findings_again() {
    let fixture = Fixture::new(solved());
    let session = fixed(&fixture, Team::SmallChange);
    let core = &fixture.project.core;
    let listed = fixture.project.findings(&fixture.review).into_iter();
    let last = listed.map(|row| (row.revision, row.number)).max().unwrap();

    core.delete_session(&session, false).unwrap();

    let again = core.store.code_review_findings(&fixture.review, last, 100);
    let again = again.unwrap();
    let ids: Vec<&str> = again.iter().map(|row| row.id.as_str()).collect();
    for finding in &fixture.findings {
        assert!(ids.contains(&finding.id.as_str()), "{again:?}");
    }
    assert!(again.iter().all(|row| row.fix.is_none()), "{again:?}");
    assert!(fixture.all(Outcome::Fixed));
}

#[test]
fn a_file_that_was_gone_before_the_fix_leaves_its_finding() {
    let fixture = Fixture::new(solved());
    run(&fixture.project.root, &["rm", "-q", "src/judged.rs"]);
    commit(&fixture.project.root, "gone");

    fixed(&fixture, Team::SmallChange);

    let [size, command, judged] = fixture.outcomes();
    let reason = "the file was already gone before the fix";
    assert_eq!(judged, (Some(Outcome::Left), reason.to_owned()));
    assert_eq!(size.0, Some(Outcome::Fixed));
    assert_eq!(command.0, Some(Outcome::Fixed));
}

/// Only the finding whose recheck failed may be checked again.
fn assert_listed_as_unchecked(fixture: &Fixture, session: &str) {
    let store = &fixture.project.core.store;
    let page = store.code_review_findings(&fixture.review, (0, 0), 100);
    for row in page.unwrap() {
        let judged = row.id == fixture.findings[2].id;
        assert_eq!(row.unchecked, judged, "{row:?}");
        assert_eq!(row.fix.unwrap().conversation, session);
    }
}

#[test]
fn a_failing_recheck_leaves_its_finding_with_the_raw_error() {
    let fixture = Fixture::new(solved());
    fixture.set(".fail-recheck", "");

    let session = fixed(&fixture, Team::SmallChange);

    assert_listed_as_unchecked(&fixture, &session);
    let [size, command, judged] = fixture.outcomes();
    assert_eq!(judged.0, Some(Outcome::Left));
    assert!(
        judged.1.contains("the fixture fails this turn"),
        "{}",
        judged.1
    );
    assert_eq!(size.0, Some(Outcome::Fixed));
    assert_eq!(command.0, Some(Outcome::Fixed));
}

#[test]
fn a_resumed_session_takes_back_the_findings_no_newer_fix_took() {
    let fixture = Fixture::new(solved());
    fixture.set(".hold-fix", "");
    let older = fixture.planned(Team::SmallChange);
    fixture.start(&older);
    fixture.wait_for_all(Outcome::Fixing);
    let core = fixture.project.core.clone();
    core.cancel(&older);
    assert_all(&fixture, Outcome::Left, CANCELLED);
    common::wait_until("the cancelled plan ends", || core.is_idle(&older));

    // The judged finding goes to a newer fix, whose plan is not accepted.
    let taken = [fixture.findings[2].id.clone()];
    core.mark_review_findings(&fixture.review, &taken, true)
        .unwrap();
    fixture.planned(Team::SmallChange);
    let newer = fixture.outcomes()[2].clone();
    assert_eq!(newer, (Some(Outcome::Waiting), String::new()));

    fixture.start(&older);
    let [size, command, judged] = fixture.outcomes();
    assert_eq!([size.0, command.0], [Some(Outcome::Fixing); 2]);
    assert_eq!(judged, newer);
    fixture.unset(".hold-fix");
    common::wait_until("the older session's findings are fixed", || {
        let found = fixture.outcomes();
        found[..2]
            .iter()
            .all(|found| found.0 == Some(Outcome::Fixed))
    });
    assert_eq!(fixture.outcomes()[2], newer);
}
