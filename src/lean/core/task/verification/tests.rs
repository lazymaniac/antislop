use super::*;
use std::fs;

mod baseline;
mod place;

struct Fixture {
    directory: tempfile::TempDir,
    core: Arc<Core>,
    project: PathBuf,
    worktree: PathBuf,
    base: String,
    steps: std::sync::Mutex<Vec<serde_json::Value>>,
}

fn fixture() -> Fixture {
    let directory = tempfile::tempdir().unwrap();
    let project = directory.path().join("project");
    std::fs::create_dir(&project).unwrap();
    git::ok(&project, &["init", "-q", "-b", "main"]).unwrap();
    std::fs::write(project.join("state.txt"), "good\n").unwrap();
    let base = git::commit_all(&project, git::CommitPurpose::TestFixture).unwrap();
    let worktree = directory.path().join("worker");
    git::add_worktree(&project, &worktree, "antislop/checked", &base).unwrap();
    let core = Core::open_example(&directory.path().join("state"));
    Fixture {
        directory,
        core,
        project,
        worktree,
        base,
        steps: Default::default(),
    }
}

impl Fixture {
    fn subject<'a>(&'a self, base: &'a str, result: &'a str) -> Subject<'a> {
        Subject {
            project: &self.project,
            worktree: Some(&self.worktree),
            base,
            result,
        }
    }

    /// The announced steps as `state` or `position/total@base`, then forgets them.
    fn steps(&self) -> Vec<String> {
        std::mem::take(&mut *self.steps.lock().unwrap())
            .iter()
            .map(|step| match step["state"].as_str().unwrap() {
                "running" => format!(
                    "{}/{} at_base={}",
                    step["position"], step["total"], step["at_base"]
                ),
                state => state.to_owned(),
            })
            .collect()
    }

    fn commit(&self, text: &str) -> String {
        std::fs::write(self.worktree.join("state.txt"), text).unwrap();
        git::commit_all(&self.worktree, git::CommitPurpose::TestFixture).unwrap()
    }

    /// Counts its runs outside the checkout and fails unless the file is good.
    fn command(&self) -> String {
        format!(
            "echo run >> '{}'; cat state.txt; grep -q good state.txt",
            self.directory.path().join("runs").display()
        )
    }

    fn runs(&self) -> usize {
        std::fs::read_to_string(self.directory.path().join("runs"))
            .unwrap_or_default()
            .lines()
            .count()
    }

    fn verify(&self, command: &str, base: &str, result: &str) -> Report {
        self.core
            .verify_result(
                &[command.to_owned()],
                self.subject(base, result),
                &AtomicBool::new(false),
                &|step| self.steps.lock().unwrap().push(step.payload("t1", "uuid")),
            )
            .unwrap()
            .unwrap()
    }
}

#[test]
fn a_passing_tree_is_checked_once_and_a_failure_is_checked_again() {
    let fixture = fixture();
    let command = fixture.command();
    let good = fixture.commit("good again\n");
    assert_eq!(
        fixture
            .verify(&command, &fixture.base, &good)
            .failures()
            .count(),
        0
    );
    fixture.verify(&command, &fixture.base, &good);
    assert_eq!(fixture.runs(), 1, "the same tree and command run once");

    let bad = fixture.commit("broken 👩‍💻\n");
    let report = fixture.verify(&command, &fixture.base, &bad);
    assert_eq!(report.failures().count(), 1);
    assert!(report.for_worker().contains("broken 👩‍💻"));
    assert!(report.for_worker().contains("exit 1"));
    assert_eq!(fixture.runs(), 3, "the failure and its baseline");
    fixture.verify(&command, &fixture.base, &bad);
    assert_eq!(
        fixture.runs(),
        4,
        "a failure may be flaky, its baseline is kept"
    );
}

#[test]
fn every_step_is_announced_and_a_known_result_is_not_a_step() {
    let fixture = fixture();
    let command = fixture.command();
    let good = fixture.commit("good again\n");
    let report = fixture.verify(&command, &fixture.base, &good);
    let announced = fixture.steps.lock().unwrap()[1]["log"].clone();
    assert_eq!(announced, json!(report.checks[0].log));
    assert_eq!(
        fixture.steps(),
        ["waiting", "1/1 at_base=false", "finished"]
    );
    fixture.verify(&command, &fixture.base, &good);
    assert_eq!(fixture.steps(), ["waiting", "finished"]);
    let bad = fixture.commit("broken\n");
    fixture.verify(&command, &fixture.base, &bad);
    assert_eq!(
        fixture.steps(),
        [
            "waiting",
            "1/1 at_base=false",
            "1/1 at_base=true",
            "finished"
        ]
    );
}

#[test]
fn a_failure_that_the_base_shares_goes_to_the_reviewer_with_both_logs() {
    let fixture = fixture();
    let command = fixture.command();
    let broken_base = fixture.commit("broken\n");
    let result = fixture.commit("still broken\n");
    let report = fixture.verify(&command, &broken_base, &result);
    assert_eq!(report.failures().count(), 0);
    let base_log = report.checks[0].base_failure.as_ref().unwrap();
    assert_eq!(std::fs::read_to_string(base_log).unwrap(), "broken\n");
    assert_eq!(
        std::fs::read_to_string(&report.checks[0].log).unwrap(),
        "still broken\n"
    );
    let text = report.for_reviewer();
    assert!(text.contains("exit 1; it also fails on the code before the change"));
    assert!(text.contains(&base_log.display().to_string()));

    // The shared baseline checkout moves to the next base.
    let next = fixture.verify(&command, &fixture.base, &result);
    assert_eq!(next.failures().count(), 1);
}

#[test]
fn a_commit_without_a_checkout_is_checked_where_the_baselines_are_built() {
    let fixture = fixture();
    let command = format!("pwd -P; {}", fixture.command());
    let result = fixture.commit("good again\n");
    let subject = Subject {
        worktree: None,
        ..fixture.subject(&fixture.base, &result)
    };
    let verify = || {
        let report = fixture.core.verify_result(
            std::slice::from_ref(&command),
            subject,
            &AtomicBool::new(false),
            &|_| (),
        );
        report.unwrap().unwrap()
    };
    let report = verify();
    assert!(report.checks[0].passed());
    let log = fs::read_to_string(&report.checks[0].log).unwrap();
    let baseline = fixture.core.baseline_path().canonicalize().unwrap();
    assert_eq!(log, format!("{}\ngood again\n", baseline.display()));
    verify();
    assert_eq!(fixture.runs(), 1, "the same code is not checked again");
}

#[test]
fn cancelling_ends_the_command_with_its_children_and_records_nothing() {
    let fixture = fixture();
    let result = fixture.commit("good again\n");
    let pid = fixture.directory.path().join("pid");
    let command = format!("sleep 600 & echo $! > '{}'; wait", pid.display());
    let cancel = AtomicBool::new(false);
    let outcome = std::thread::scope(|scope| {
        let running = scope.spawn(|| {
            fixture.core.verify_result(
                std::slice::from_ref(&command),
                fixture.subject(&fixture.base, &result),
                &cancel,
                &|_| (),
            )
        });
        while std::fs::read_to_string(&pid)
            .unwrap_or_default()
            .trim()
            .is_empty()
        {
            std::thread::sleep(Duration::from_millis(10));
        }
        cancel.store(true, Ordering::SeqCst);
        running.join().unwrap()
    });
    assert_eq!(outcome.unwrap(), None);
    let child: i32 = std::fs::read_to_string(&pid)
        .unwrap()
        .trim()
        .parse()
        .unwrap();
    let deadline = std::time::Instant::now() + Duration::from_secs(120);
    // SAFETY: signal 0 only checks that the process exists.
    while unsafe { libc::kill(child, 0) } == 0 && std::time::Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(10));
    }
    assert_ne!(unsafe { libc::kill(child, 0) }, 0, "the child survived");
    let tree = git::tree_identity(&fixture.worktree, &result).unwrap();
    assert_eq!(fixture.core.recorded_check(&tree, &command).unwrap(), None);
}

#[test]
fn a_baseline_deleted_by_hand_is_created_again() {
    let fixture = fixture();
    let command = fixture.command();
    let broken = fixture.commit("broken\n");
    let baseline = fixture.core.state.join("verification").join("baseline");
    let target = baseline.to_str().unwrap();
    fixture.verify(&command, &fixture.base, &broken);
    for (locked, text) in [(false, "unlocked\n"), (true, "locked\n")] {
        if locked {
            git::ok(&fixture.project, &["worktree", "lock", target]).unwrap();
        }
        fs::remove_dir_all(&baseline).unwrap();
        assert!(git::is_registered_worktree(&fixture.project, &baseline).unwrap());
        // A new tree and base, so that no recorded check answers for them.
        let base = fixture.commit(&format!("broken {text}"));
        let result = fixture.commit(&format!("still broken {text}"));

        let report = fixture.verify(&command, &base, &result);

        let at_base = report.checks[0].base_failure.as_ref().unwrap();
        assert_eq!(
            fs::read_to_string(at_base).unwrap(),
            format!("broken {text}")
        );
    }
}
