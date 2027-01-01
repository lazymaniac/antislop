//! Reviews with a dispatch of their own, which can hold a part or fail it.

mod asked;
mod hooks;
mod older;
mod refusals;
mod saving;
mod slot;
mod summary;

use super::desks::Desk;
use super::job::{Dispatch, Job};
use crate::config::{ProjectCommand, ProviderKind};
use crate::lean::code_review::{CheckResult, CheckStatus, Choices, Scope, resolve};
use crate::lean::store::{CodeReview, PartDone, PartKind, PartState, ReviewFinding};
use crate::lean::store::{ReviewPart, ReviewState};
use crate::lean::*;
use std::fs;
use std::sync::mpsc;
use std::time::Duration;
use tempfile::TempDir;

/// No agent can start under this name, so no test reaches a model.
pub(super) const NO_AGENT: &str = "/nonexistent/antislop-test-agent";

pub(super) struct Fixture {
    pub(super) _directory: TempDir,
    pub(super) project: PathBuf,
    pub(super) core: Arc<Core>,
    pub(super) conversation: String,
}

impl Fixture {
    /// A committed line with trailing spaces, and one command to check.
    pub(super) fn new() -> Self {
        let directory = tempfile::tempdir().unwrap();
        let project = directory.path().join("project");
        fs::create_dir(&project).unwrap();
        commit(&project);
        let mut config = Config::running(ProviderKind::Codex, NO_AGENT);
        let command = ProjectCommand {
            run: "true".into(),
            enabled: true,
            when: Default::default(),
        };
        config.commands.insert("check".into(), command);
        let core = Core::open(&directory.path().join("state"), config).unwrap();
        let conversation = core.store.create_conversation(project.to_str().unwrap());
        Self {
            conversation: conversation.unwrap().id,
            project,
            core,
            _directory: directory,
        }
    }

    pub(super) fn start(&self, dispatch: Dispatch) -> Result<String> {
        let resolved = resolve(&self.project, &Scope::Project)?;
        let how = (Choices::for_scope(&Scope::Project), dispatch);
        self.core
            .start_code_review_with(&self.conversation, &Scope::Project, &resolved, how)
    }

    pub(super) fn read(&self) -> CodeReview {
        let review = self.core.store.code_review(&self.conversation);
        review.unwrap().unwrap()
    }

    pub(super) fn findings(&self, review: &str) -> Vec<ReviewFinding> {
        let page = self.core.store.code_review_findings(review, (0, 0), 100);
        page.unwrap()
    }

    /// Waits for the job to leave the review slot and returns what it left.
    pub(super) fn finished(&self) -> CodeReview {
        wait_until(|| !self.core.activity.review_running(&self.conversation));
        self.read()
    }
}

fn commit(project: &Path) {
    fs::write(project.join("lib.rs"), "fn a() {} \n").unwrap();
    git::ok(project, &["init", "--quiet", "-b", "main"]).unwrap();
    commit_everything(project, "first");
}

pub(super) fn commit_everything(project: &Path, message: &str) {
    let identity = ["-c", "user.name=t", "-c", "user.email=t@t"];
    let commit = ["commit", "-qm", message];
    git::ok(project, &["add", "-A"]).unwrap();
    git::ok(project, &[&identity[..], &commit].concat()).unwrap();
}

#[track_caller]
pub(super) fn wait_until(done: impl FnMut() -> bool) {
    crate::test_resources::wait_for("the review did not get there", 5, done);
}

pub(super) fn passed(part: &ReviewPart) -> PartDone {
    let result = |check: &String| CheckResult {
        check: check.clone(),
        status: CheckStatus::Passed,
        note: String::new(),
    };
    PartDone {
        results: part.checks.iter().map(result).collect(),
        ..PartDone::default()
    }
}

/// Judged parts wait until the review is stopped, after telling where their
/// checkout is; the others pass.
fn holding() -> (Dispatch, mpsc::Receiver<PathBuf>) {
    let (entered, held) = mpsc::channel();
    let dispatch = move |job: &Job, part: &ReviewPart, _: &Desk| {
        if part.kind != PartKind::Judged {
            return Ok(passed(part));
        }
        // Every desk sends; the test reads the first only.
        let _ = entered.send(job.snapshot_checkout("head")?);
        wait_until(|| job.slot.was_stopped());
        Err(Error::Invalid("interrupted".into()))
    };
    (Arc::new(dispatch), held)
}

/// Notes the parts that run, each of which finds the checkout; those of the
/// `broken` kind fail.
pub(super) fn recording(broken: Option<PartKind>) -> (Dispatch, Arc<Mutex<Vec<u32>>>) {
    let ran = Arc::new(Mutex::new(Vec::new()));
    let seen = ran.clone();
    let dispatch = move |job: &Job, part: &ReviewPart, _: &Desk| {
        seen.lock().unwrap().push(part.position);
        assert!(job.snapshot_checkout("head")?.join("lib.rs").is_file());
        match Some(part.kind) == broken {
            true => Err(Error::Invalid("exit 101: broken".into())),
            false => Ok(passed(part)),
        }
    };
    (Arc::new(dispatch), ran)
}

pub(super) fn positions(review: &CodeReview, wanted: impl Fn(&ReviewPart) -> bool) -> Vec<u32> {
    let parts = review.parts.iter().filter(|part| wanted(part));
    parts.map(|part| part.position).collect()
}

pub(super) fn sorted(ran: &Mutex<Vec<u32>>) -> Vec<u32> {
    let mut ran = ran.lock().unwrap().clone();
    ran.sort_unstable();
    ran
}

/// The results of the checks that the parts of `kind` list.
fn results(review: &CodeReview, kind: PartKind) -> Vec<&CheckResult> {
    let parts = review.parts.iter().filter(|part| part.kind == kind);
    let checks: Vec<&String> = parts.flat_map(|part| &part.checks).collect();
    let results = review.results.iter();
    results
        .filter(|result| checks.contains(&&result.check))
        .collect()
}

/// Starts a review and holds its first judged part once every command and
/// gate part is done.
pub(super) fn held_review(fixture: &Fixture) -> (String, PathBuf) {
    let (dispatch, held) = holding();
    let review = fixture.start(dispatch).unwrap();
    let checkout = held.recv_timeout(Duration::from_secs(120)).unwrap();
    wait_until(|| {
        let parts = fixture.read().parts;
        let mut others = parts.iter().filter(|part| part.kind != PartKind::Judged);
        others.all(|part| part.state == PartState::Done)
    });
    (review, checkout)
}

fn assert_stopped(stopped: &CodeReview) {
    assert_eq!(stopped.state, ReviewState::Stopped);
    let judged = results(stopped, PartKind::Judged);
    assert!(!judged.is_empty());
    for result in judged {
        assert_eq!(result.status, CheckStatus::NotReached, "{result:?}");
        assert_eq!(result.note, "stopped by you");
    }
    for part in &stopped.parts {
        let expected = match part.kind {
            PartKind::Judged => (PartState::Interrupted, Some("stopped by you")),
            _ => (PartState::Done, None),
        };
        assert_eq!((part.state, part.reason.as_deref()), expected);
    }
}

/// As the desks do that wait for another one's checkout when the stop comes.
#[test]
fn a_stopped_review_makes_no_further_checkout() {
    let fixture = Fixture::new();
    let (entered, held) = mpsc::channel();
    let (asked, answers) = mpsc::channel();
    let dispatch = move |job: &Job, part: &ReviewPart, _: &Desk| {
        if part.kind != PartKind::Judged {
            return Ok(passed(part));
        }
        let _ = entered.send(());
        wait_until(|| job.slot.was_stopped());
        let made = [
            job.snapshot_checkout("late"),
            job.snapshot_checkout("gates"),
        ];
        let _ = asked.send(made.map(|checkout| checkout.is_ok()));
        Err(Error::Invalid("interrupted".into()))
    };
    let review = fixture.start(Arc::new(dispatch)).unwrap();
    held.recv_timeout(Duration::from_secs(120)).unwrap();

    fixture.core.stop_code_review(&review).unwrap();

    let made = answers.recv_timeout(Duration::from_secs(120)).unwrap();
    assert_eq!(made, [false, false]);
    assert_eq!(fixture.finished().state, ReviewState::Stopped);
}

#[test]
fn stopping_a_held_review_keeps_its_findings_and_marks_and_continue_runs_the_rest() {
    let fixture = Fixture::new();
    let (review, checkout) = held_review(&fixture);
    let found = fixture.findings(&review);
    assert_eq!(found[0].check, "size:trailing_spaces");
    let marked = [found[0].id.clone()];
    let store = &fixture.core.store;
    store
        .mark_code_review_findings(&review, &marked, true)
        .unwrap();
    let marked = fixture.findings(&review);
    assert!(checkout.join("lib.rs").is_file());

    fixture.core.stop_code_review(&review).unwrap();

    let stopped = fixture.finished();
    assert_stopped(&stopped);
    assert_eq!(fixture.findings(&review), marked);
    assert!(marked[0].marked);
    assert!(!checkout.exists());
    continue_the_rest(&fixture, &stopped, &marked);
}

fn continue_the_rest(fixture: &Fixture, stopped: &CodeReview, marked: &[ReviewFinding]) {
    let (dispatch, ran) = recording(None);
    let core = &fixture.core;
    core.continue_code_review_with(&stopped.id, dispatch)
        .unwrap();
    let complete = fixture.finished();
    assert_eq!(complete.state, ReviewState::Complete);
    let judged = positions(stopped, |part| part.kind == PartKind::Judged);
    assert_eq!(sorted(&ran), judged);
    assert!(
        complete
            .parts
            .iter()
            .all(|part| part.state == PartState::Done)
    );
    assert_eq!(fixture.findings(&stopped.id), marked);
    assert_nothing_missing(fixture, &stopped.id);
}

fn assert_nothing_missing(fixture: &Fixture, review: &str) {
    let again = fixture.core.continue_code_review(review).unwrap_err();
    assert_eq!(again.to_string(), "nothing is missing");
    let stop = fixture.core.stop_code_review(review).unwrap_err();
    assert_eq!(stop.to_string(), "this code review is not running");
}

#[test]
fn the_projects_commands_have_ended_before_an_agent_starts() {
    let fixture = Fixture::new();
    let kinds = Arc::new(Mutex::new(Vec::new()));
    let ended = kinds.clone();
    let dispatch = move |_: &Job, part: &ReviewPart, _: &Desk| {
        if part.kind == PartKind::Command {
            // Time enough for an agent that does not wait.
            std::thread::sleep(Duration::from_millis(300));
        }
        ended.lock().unwrap().push(part.kind);
        Ok(passed(part))
    };
    fixture.start(Arc::new(dispatch)).unwrap();
    assert_eq!(fixture.finished().state, ReviewState::Complete);
    let kinds = kinds.lock().unwrap();
    let commands = kinds.iter().filter(|kind| **kind == PartKind::Command);
    let commands = commands.count();
    assert!(commands > 0 && kinds.contains(&PartKind::Judged));
    assert!(
        kinds[..commands]
            .iter()
            .all(|kind| *kind == PartKind::Command)
    );
}

#[test]
fn a_complete_review_continues_only_its_failed_part() {
    let fixture = Fixture::new();
    let (dispatch, _) = recording(Some(PartKind::Command));
    let review = fixture.start(dispatch).unwrap();
    let complete = fixture.finished();
    assert_eq!(complete.state, ReviewState::Complete);
    let failed = positions(&complete, |part| part.state == PartState::Failed);
    let command = positions(&complete, |part| part.kind == PartKind::Command);
    assert_eq!(failed, command);
    let note = &results(&complete, PartKind::Command)[0].note;
    assert_eq!(note, "exit 101: broken");

    let (dispatch, ran) = recording(None);
    let core = &fixture.core;
    core.continue_code_review_with(&review, dispatch).unwrap();
    let continued = fixture.finished();
    assert_eq!(sorted(&ran), command);
    let command = results(&continued, PartKind::Command);
    assert_eq!(command[0].status, CheckStatus::Passed);
    assert_nothing_missing(&fixture, &review);
}

#[test]
fn cancelling_the_session_stops_its_review() {
    let fixture = Fixture::new();
    held_review(&fixture);
    let core = &fixture.core;
    assert!(core.busy());
    assert!(!core.is_idle(&fixture.conversation));

    core.cancel(&fixture.conversation);

    assert_stopped(&fixture.finished());
    assert!(!core.busy());
    assert!(core.is_idle(&fixture.conversation));
}
