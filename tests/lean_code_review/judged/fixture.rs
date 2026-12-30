//! A project with two judged lanes, and the fixture CLI that plays the agents.

use crate::common;
use crate::project::{Project, control_file};
use antislop::config::{Config, WorkKind};
use antislop::lean::code_review::{CheckResult, CheckStatus, Choices, Origin, Scope, resolve};
use antislop::lean::store::{
    CodeReview, FindingDetail, PartKind, PartState, ReviewPart, ReviewState,
};
use serde::Deserialize;
use serde_json::json;
use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

/// A file of this much fills a part by itself.
const BIG: usize = 40_000;

/// What the fixture saw when an agent started or was about to answer.
#[derive(Clone, Debug, Deserialize)]
pub struct Mark {
    pub event: String,
    pub role: String,
    pub lane: String,
    pub files: Vec<String>,
    /// Agent CLIs that were alive, this one included.
    pub alive: usize,
    /// Whether the checkout had a change.
    pub dirty: bool,
    /// The ignored build output that was in the checkout.
    pub built: Vec<String>,
    /// Whether the prompt leaves out what the conversation holds already.
    pub goes_on: bool,
    /// Whether the CLI was started in an earlier conversation.
    pub resumed: bool,
    pub checkout: String,
    /// The results of commands that the prompt names.
    pub told: Vec<String>,
}

pub struct Agents {
    pub project: Project,
    cli: PathBuf,
}

/// A source line that fills a part, with or without a planted problem.
pub fn big(planted: bool) -> String {
    let word = if planted { "PLANTED" } else { "" };
    format!("// {word} {}\n", "x".repeat(BIG))
}

impl Agents {
    pub fn new(files: &[(&str, String)], single_agent: bool) -> Self {
        Self::configured(files, |config| config.policy.single_agent = single_agent)
    }

    pub fn configured(files: &[(&str, String)], adjust: impl FnOnce(&mut Config)) -> Self {
        Self::opened(files, adjust, true)
    }

    pub fn opened(files: &[(&str, String)], adjust: impl FnOnce(&mut Config), git: bool) -> Self {
        let files: Vec<(&str, &str)> = files.iter().map(|(p, c)| (*p, c.as_str())).collect();
        let mut cli = PathBuf::new();
        let configure = |directory: &Path| {
            cli = directory.join("codex");
            common::install_probe_cli(&cli, include_str!("checker.py"));
            let mut config = config(&cli);
            adjust(&mut config);
            config
        };
        let project = Project::opened(&files, configure, git);
        Self { project, cli }
    }

    pub fn start(&self) -> String {
        self.project.start(&self.project.resolved()).unwrap()
    }

    /// Starts a review of the project with this many reviewers.
    pub fn start_with(&self, reviewers: u32) -> String {
        let project = &self.project;
        let (scope, choices) = (Scope::Project, chosen(reviewers));
        let core = &project.core;
        let started =
            core.start_code_review(&project.conversation, &scope, &project.resolved(), choices);
        started.unwrap()
    }

    /// Reviews `scope` to its end.
    pub fn reviewed(&self, scope: &Scope) -> CodeReview {
        self.reviewed_with(scope, Choices::for_scope(scope))
    }

    pub fn reviewed_with(&self, scope: &Scope, choices: Choices) -> CodeReview {
        let project = &self.project;
        let resolved = resolve(&project.root, scope).unwrap();
        let core = &project.core;
        let started = core.start_code_review(&project.conversation, scope, &resolved, choices);
        started.unwrap();
        let finished = self.finished();
        assert_eq!(finished.state, ReviewState::Complete);
        finished
    }

    /// Ends the daemon and starts it again on the same state.
    pub fn restart(self) -> Self {
        let project = self.project.restart();
        Self { project, ..self }
    }

    fn file(&self, suffix: &str) -> PathBuf {
        control_file(&self.cli, suffix)
    }

    /// Steers the fixture; see its source.
    pub fn set(&self, control: &str, content: &str) {
        fs::write(self.file(control), content).unwrap();
    }

    pub fn unset(&self, control: &str) {
        fs::remove_file(self.file(control)).unwrap();
    }

    pub fn marks(&self) -> Vec<Mark> {
        let text = fs::read_to_string(self.file(".marks")).unwrap_or_default();
        let complete = text.lines().filter(|line| line.ends_with('}'));
        complete
            .map(|line| serde_json::from_str(line).unwrap())
            .collect()
    }

    pub fn wait_for_starts(&self, what: &str, done: impl Fn(&[Mark]) -> bool) {
        common::wait_until(what, || done(&starts(&self.marks())));
    }

    pub fn read(&self) -> CodeReview {
        let store = &self.project.core.store;
        let review = store.code_review(&self.project.conversation);
        review.unwrap().unwrap()
    }

    pub fn finished(&self) -> CodeReview {
        // One wait for each part that ends, so that many parts on a loaded
        // machine are not taken for a hung review.
        let mut ended = 0;
        while !self.project.core.is_idle(&self.project.conversation) {
            common::wait_until("another part ends", || {
                let idle = self.project.core.is_idle(&self.project.conversation);
                idle || self.ended() > ended
            });
            ended = self.ended();
        }
        let review = self.project.finished();
        let directory = self.project.directory.path().file_name().unwrap();
        let shim = format!("{}/codex.shim.py", directory.to_string_lossy());
        common::wait_until("every agent CLI ends", || !running(&shim));
        review
    }

    fn ended(&self) -> usize {
        let open = [PartState::Pending, PartState::Running];
        let parts = self.read().parts.into_iter();
        parts.filter(|part| !open.contains(&part.state)).count()
    }

    /// The findings of the check agents, not of gates, with their whole texts.
    pub fn judged_findings(&self, review: &str) -> Vec<FindingDetail> {
        let store = &self.project.core.store;
        let findings = self.project.findings(review).into_iter();
        let judged = findings.filter(|finding| {
            finding.origin == Origin::Judged && !finding.check.starts_with("gate:")
        });
        judged
            .map(|finding| store.code_review_finding(review, &finding.id).unwrap())
            .collect()
    }
}

/// The choices of a project's review with this many reviewers.
pub fn chosen(reviewers: u32) -> Choices {
    Choices {
        reviewers,
        ..Choices::for_scope(&Scope::Project)
    }
}

/// Whether a process has `command` in its command line.
fn running(command: &str) -> bool {
    let listed = Command::new("ps")
        .args(["-axww", "-o", "command="])
        .output();
    String::from_utf8_lossy(&listed.unwrap().stdout).contains(command)
}

/// The starts of check and confirm agents; gates are left out.
pub fn starts(marks: &[Mark]) -> Vec<Mark> {
    let starts = marks
        .iter()
        .filter(|mark| mark.event == "start" && mark.lane != "gate");
    starts.cloned().collect()
}

/// Which agent ran on which file, such as `check risk src/a.rs`.
pub fn ran(marks: &[Mark]) -> BTreeSet<String> {
    let name = |mark: Mark| {
        let kind = match mark.role.starts_with("code-reviewer:") {
            true => "check",
            false => "confirm",
        };
        format!("{kind} {} {}", mark.lane, mark.files.join(" "))
    };
    starts(marks).into_iter().map(name).collect()
}

pub fn judged_parts(review: &CodeReview) -> Vec<&ReviewPart> {
    let parts = review.parts.iter();
    parts.filter(|part| part.kind == PartKind::Judged).collect()
}

pub fn result<'a>(review: &'a CodeReview, check: &str) -> &'a CheckResult {
    let mut results = review.results.iter();
    results.find(|result| result.check == check).unwrap()
}

pub fn status(review: &CodeReview, check: &str) -> CheckStatus {
    result(review, check).status
}

/// One risk check for the first lane, and the hygiene checks, judged by a
/// second profile, for the other: two portions of the same files.
fn config(cli: &Path) -> Config {
    let base = common::fixture_config_toml(cli, None).replace(
        "[routing.code_quality]\nexecutor = \"agent\"\nreviewer = \"agent\"",
        "[routing.code_quality]\nexecutor = \"agent\"\nreviewer = \"second\"",
    );
    let second = "[profiles.second]\nprovider = \"codex\"\neffort = \"low\"";
    let mut config = Config::from_toml(&format!("{base}\n{second}\n")).unwrap();
    let none = WorkKind::ALL.map(|kind| (kind, Vec::new()));
    config.review_risks = none.into();
    let risk = json!(
        [{"id": "R900", "problem": "A planted problem.", "detect": "Read the file."}]
    );
    let risk = serde_json::from_value(risk).unwrap();
    config.review_risks.insert(WorkKind::Implementation, risk);
    config
}
