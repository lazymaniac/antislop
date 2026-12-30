//! A reviewed project with a size, a command and a judged finding, all marked,
//! and the fixture CLI that fixes them.

use crate::common;
use crate::freshness::{mark_finished, preview};
use crate::project::{LONG, Project, control_file};
use antislop::config::{Config, WorkKind};
use antislop::lean::code_review::{Outcome, Scope};
use antislop::lean::store::{ReviewFinding, ReviewState};
use antislop::lean::tasks::AgentSet;
use serde_json::{Value, json};
use std::fs;
use std::path::{Path, PathBuf};

/// Fails while `src/cmd.rs` is broken, with one diagnostic for each word after
/// BROKEN, in the shape a compiler uses: the message above the place.
const COMMAND: &str = r#"awk '/BROKEN/ {for (i = 3; i <= NF; i++) printf "error: %s\n  --> src/cmd.rs:%d:1\n", $i, NR; bad = 1} END {exit bad}' src/cmd.rs"#;

/// Like [`COMMAND`] for a path with `..`: the word `two` is told on the line of
/// its place, the others above a line that holds only the place.
const DOTTED: &str = r#"awk '/BROKEN/ {for (i = 3; i <= NF; i++) if ($i == "two") printf "src/../src/./cmd.rs:%d:1: two\n", NR; else printf "error: %s\n  --> src/../src/./cmd.rs:%d:1\n", $i, NR; bad = 1} END {exit bad}' src/cmd.rs"#;

pub const FILES: [(&str, &str); 3] = [
    ("src/long.rs", LONG),
    ("src/cmd.rs", "// BROKEN one\n// fine\n// BROKEN two\n"),
    ("src/judged.rs", "// PLANTED\n"),
];

/// What the writer leaves when it solves every problem.
pub fn solved() -> Value {
    json!({
        "src/long.rs": "fn long() {\n    one();\n}\n",
        "src/cmd.rs": "// fine\n",
        "src/judged.rs": "// fine\n",
    })
}

/// What the writer leaves when every problem stays, one line further down and
/// after another diagnostic of the command at its place.
pub fn moved() -> Value {
    json!({
        "src/long.rs": format!("// moved\n{LONG}"),
        "src/cmd.rs": "// moved\n// BROKEN other one\n// fine\n// BROKEN two\n",
        "src/judged.rs": "// moved\n// PLANTED\n",
    })
}

pub struct Fixture {
    pub project: Project,
    pub cli: PathBuf,
    pub review: String,
    /// The size, the command and the judged finding. A second finding of the
    /// command, in its file, is marked with them.
    pub findings: [ReviewFinding; 3],
}

impl Fixture {
    pub fn new(writes: Value) -> Self {
        Self::marked(installed(COMMAND), writes)
    }

    /// Like [`Fixture::new`], with a command that names its places with `..`.
    pub fn with_dotted_places(writes: Value) -> Self {
        Self::marked(installed(DOTTED), writes)
    }

    fn marked((project, cli): (Project, PathBuf), writes: Value) -> Self {
        let review = reviewed(&project, &cli, &Scope::Project);
        let review = mark_finished(&project, review, to_mark);
        Self::of(project, cli, review, writes)
    }

    /// Like [`Fixture::new`], with a review of the commit, which gets a
    /// summary; `control` steers it from the start.
    pub fn of_commit(writes: Value, control: &str) -> Self {
        let (project, cli) = installed(COMMAND);
        fs::write(control_file(&cli, control), "").unwrap();
        let commit = Scope::Commit("HEAD".into());
        let review = reviewed(&project, &cli, &commit);
        let review = mark_finished(&project, review, to_mark);
        Self::of(project, cli, review, writes)
    }

    /// Like [`Fixture::new`], with a review that still runs: its gate agent
    /// waits until `.hold-gate` is gone.
    pub fn running(writes: Value) -> Self {
        let (project, cli) = installed(COMMAND);
        fs::write(control_file(&cli, ".hold-gate"), "").unwrap();
        let review = reviewed(&project, &cli, &Scope::Project);
        let found = || project.findings(&review).into_iter().filter(to_mark);
        common::wait_until("the other parts report", || found().count() == 4);
        let ids: Vec<String> = found().map(|finding| finding.id).collect();
        let marking = project.core.mark_review_findings(&review, &ids, true);
        marking.unwrap();
        Self::of(project, cli, review, writes)
    }

    fn of(project: Project, cli: PathBuf, review: String, writes: Value) -> Self {
        let mut found = project.findings(&review);
        found.retain(|finding| wanted(finding).is_some());
        found.sort_by_key(wanted);
        let count = found.len();
        let findings = found.try_into();
        let findings = findings.unwrap_or_else(|_| panic!("{count} findings, not three"));
        let fixture = Self {
            project,
            cli,
            review,
            findings,
        };
        fixture.set(".fix", &writes.to_string());
        fixture
    }

    fn file(&self, suffix: &str) -> PathBuf {
        control_file(&self.cli, suffix)
    }

    /// How many agents have started to check a finding again.
    pub fn rechecks(&self) -> usize {
        self.logged(".rechecks")
    }

    /// How many agents have started to write a summary.
    pub fn summaries(&self) -> usize {
        self.logged(".summaries")
    }

    fn logged(&self, suffix: &str) -> usize {
        let log = fs::read_to_string(self.file(suffix));
        log.unwrap_or_default().lines().count()
    }

    /// Steers the fixture CLI; see its source.
    pub fn set(&self, control: &str, content: &str) {
        fs::write(self.file(control), content).unwrap();
    }

    pub fn unset(&self, control: &str) {
        fs::remove_file(self.file(control)).unwrap();
    }

    /// Starts a fix of the marked findings and waits for its plan. Returns the
    /// session of the fix, which is that of the review.
    pub fn planned(&self, agents: AgentSet) -> String {
        let core = &self.project.core;
        let conversation = &self.project.conversation;
        let before = self.events(conversation, "plan_proposed").len();
        let token = preview(&self.project).token.clone();
        let session = core.fix_findings(conversation, &token, agents).unwrap();
        assert_eq!(&session, conversation);
        common::wait_until("the plan is proposed", || {
            let proposed = self.events(&session, "plan_proposed").len() > before;
            proposed && (core.is_idle(&session) || self.reviewing())
        });
        session
    }

    /// Whether parts of the review still run.
    fn reviewing(&self) -> bool {
        let review = self
            .project
            .core
            .store
            .code_review(&self.project.conversation);
        review.unwrap().unwrap().state == ReviewState::Running
    }

    /// Accepts the plan, or resumes it.
    pub fn start(&self, session: &str) {
        let core = &self.project.core;
        let plan = core.store.latest_plan(session).unwrap();
        core.resume_plan(session, &plan[0].plan_id).unwrap();
    }

    pub fn has_event(&self, session: &str, kind: &str) -> bool {
        self.event(session, kind).is_some()
    }

    /// The newest event of this kind.
    pub fn event(&self, session: &str, kind: &str) -> Option<Value> {
        self.events(session, kind).pop()
    }

    fn events(&self, session: &str, kind: &str) -> Vec<Value> {
        let events = self.project.core.store.events_since(session, 0, 10_000);
        let events = events.unwrap().into_iter();
        let found = events.filter(|event| event.kind == kind);
        found.map(|event| event.payload).collect()
    }

    /// The outcome and note of each of the three findings.
    pub fn outcomes(&self) -> [(Option<Outcome>, String); 3] {
        let store = &self.project.core.store;
        self.findings.each_ref().map(|finding| {
            let detail = store.code_review_finding(&self.review, &finding.id);
            let detail = detail.unwrap();
            (detail.finding.outcome, detail.outcome_note)
        })
    }

    pub fn all(&self, outcome: Outcome) -> bool {
        self.outcomes().iter().all(|found| found.0 == Some(outcome))
    }

    pub fn wait_for_all(&self, outcome: Outcome) {
        let what = format!("every finding is {outcome:?}");
        common::wait_until(&what, || self.all(outcome));
    }

    /// Waits for every finding to have its final outcome and for the recheck
    /// to leave the review's session.
    pub fn settled(&self) -> [(Option<Outcome>, String); 3] {
        use Outcome::{Failing, Fixed, Left};
        common::wait_until("every finding is settled", || {
            let outcomes = self.outcomes();
            let settled =
                |found: &(Option<Outcome>, String)| matches!(found.0, Some(Fixed | Failing | Left));
            outcomes.iter().all(settled) && self.project.core.is_idle(&self.project.conversation)
        });
        self.outcomes()
    }

    /// Waits until the recheck of one finding has ended and the session is idle.
    pub fn settled_as(&self, finding: usize, outcome: Outcome) {
        common::wait_until("the finding is settled", || {
            self.outcomes()[finding].0 == Some(outcome)
                && self.project.core.is_idle(&self.project.conversation)
        });
    }

    /// How often the command ran on `commit` in the checkout of checks.
    pub fn runs(&self, commit: &str) -> usize {
        let log = fs::read_to_string(self.file(".runs")).unwrap();
        let runs = log.lines().filter(|run| run.ends_with(commit));
        runs.filter(|run| run.contains("verification/baseline"))
            .count()
    }

    pub fn checkouts(&self) -> PathBuf {
        let state = self.project.directory.path().join("state");
        state.join("code-reviews").join(&self.review)
    }
}

fn installed(command: &str) -> (Project, PathBuf) {
    let mut cli = PathBuf::new();
    let project = Project::holding(&FILES, |directory| {
        cli = directory.join("codex");
        common::install_probe_cli(&cli, include_str!("agents.py"));
        config(&cli, command)
    });
    (project, cli)
}

/// Starts a review whose judged finding is saved after those of the command.
/// Their two tracks run side by side, and findings are checked again in the
/// order they were saved.
fn reviewed(project: &Project, cli: &Path, scope: &Scope) -> String {
    let hold = control_file(cli, ".hold-risk");
    fs::write(&hold, "").unwrap();
    let review = project.review(scope).unwrap();
    common::wait_until("the command reports", || {
        let mut found = project.findings(&review).into_iter();
        found.any(|finding| finding.check.starts_with("cmd:"))
    });
    fs::remove_file(hold).unwrap();
    review
}

/// The three findings and the second one of the command.
fn to_mark(finding: &ReviewFinding) -> bool {
    wanted(finding).is_some() || finding.check.starts_with("cmd:")
}

/// The place of a finding the tests follow among [`Fixture::findings`].
fn wanted(finding: &ReviewFinding) -> Option<usize> {
    let path = finding.path.as_deref()?;
    let check = &finding.check;
    match path {
        "src/long.rs" if check.starts_with("size:") => Some(0),
        "src/cmd.rs" if check.starts_with("cmd:") && finding.line == Some(1) => Some(1),
        "src/judged.rs" if check == "R900" => Some(2),
        _ => None,
    }
}

/// One risk check besides the usual ones, and short functions only.
fn config(cli: &Path, command: &str) -> Config {
    let base = common::fixture_config_toml(cli, None);
    let text = format!("{base}\n[code_size]\nmax_function_lines = 3\n");
    let mut config = Config::from_toml(&text).unwrap();
    let none = WorkKind::ALL.map(|kind| (kind, Vec::new()));
    config.review_risks = none.into();
    let risk = json!([{"id": "R900", "problem": "A planted problem.", "detect": "Read."}]);
    let risk = serde_json::from_value(risk).unwrap();
    config.review_risks.insert(WorkKind::Implementation, risk);
    let log = cli.with_extension("runs");
    let logged = format!(
        "echo \"$(pwd) $(git rev-parse HEAD)\" >> '{}'; {command}",
        log.display()
    );
    config.verification.commands = vec![logged];
    config
}
