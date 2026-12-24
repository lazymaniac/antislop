use super::*;

struct Fixture {
    directory: tempfile::TempDir,
    core: Arc<Core>,
    project: PathBuf,
    worktree: PathBuf,
    base: String,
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
    let config = Config::from_toml(include_str!("../../../../../examples/antislop.toml")).unwrap();
    let core = Core::open(&directory.path().join("state"), config).unwrap();
    Fixture {
        directory,
        core,
        project,
        worktree,
        base,
    }
}

impl Fixture {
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
                &self.project,
                &self.worktree,
                base,
                result,
                &AtomicBool::new(false),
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
    assert!(text.contains("exit 1; it also fails on the task's base"));
    assert!(text.contains(&base_log.display().to_string()));

    // The shared baseline checkout moves to the next base.
    let next = fixture.verify(&command, &fixture.base, &result);
    assert_eq!(next.failures().count(), 1);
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
                &fixture.project,
                &fixture.worktree,
                &fixture.base,
                &result,
                &cancel,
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
    let deadline = std::time::Instant::now() + Duration::from_secs(5);
    // SAFETY: signal 0 only checks that the process exists.
    while unsafe { libc::kill(child, 0) } == 0 && std::time::Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(10));
    }
    assert_ne!(unsafe { libc::kill(child, 0) }, 0, "the child survived");
    let tree = git::tree_identity(&fixture.worktree, &result).unwrap();
    assert_eq!(fixture.core.recorded_check(&tree, &command).unwrap(), None);
}
