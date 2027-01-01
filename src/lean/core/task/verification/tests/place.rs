//! Where the command of a check runs.

use super::*;

/// Says where it runs, then needs `file`.
fn needs(file: &str) -> String {
    format!("pwd -P; cat {file}")
}

fn log_of(report: &Report) -> String {
    fs::read_to_string(&report.checks[0].log).unwrap()
}

fn place(path: &Path) -> String {
    format!("{}\n", path.canonicalize().unwrap().display())
}

/// Git ignores `built` in every checkout.
fn with_ignored() -> Fixture {
    let fixture = fixture();
    fs::write(fixture.worktree.join(".gitignore"), "built\n").unwrap();
    let base = fixture.commit("good base\n");
    Fixture { base, ..fixture }
}

#[test]
fn a_check_finds_what_the_check_of_another_task_has_built() {
    let fixture = with_ignored();
    let command = "pwd -P; cat built; echo library >> built; true";
    let commits = ["good one\n", "good two\n"].map(|text| fixture.commit(text));

    fixture.verify(command, &fixture.base, &commits[0]);
    let second = fixture.verify(command, &fixture.base, &commits[1]);

    let shared = place(&fixture.core.baseline_path());
    assert_eq!(log_of(&second), format!("{shared}library\n"));
    assert!(!fixture.worktree.join("built").exists());
}

#[test]
fn a_command_that_needs_what_only_the_worker_has_runs_in_its_checkout() {
    let fixture = with_ignored();
    fs::write(fixture.worktree.join("built"), "installed\n").unwrap();
    let own = format!("{}installed\n", place(&fixture.worktree));
    let result = fixture.commit("good one\n");

    let report = fixture.verify(&needs("built"), &fixture.base, &result);

    assert!(report.checks[0].passed(), "{report:?}");
    assert_eq!(log_of(&report), own);
    let steps = fixture.steps();
    let (shared, base) = ("1/1 at_base=false", "1/1 at_base=true");
    assert_eq!(steps, ["waiting", shared, base, shared, "finished"]);

    // It is known to fail elsewhere, so it runs there at once.
    let result = fixture.commit("good two\n");
    let report = fixture.verify(&needs("built"), &fixture.base, &result);
    assert_eq!(log_of(&report), own);
    assert_eq!(fixture.steps(), ["waiting", shared, "finished"]);
}

#[test]
fn a_checkout_of_the_baselines_that_cannot_be_used_keeps_no_good_result_back() {
    let fixture = fixture();
    let foreign = fixture.core.baseline_path().join("foreign");
    fs::create_dir_all(foreign.parent().unwrap()).unwrap();
    fs::write(&foreign, "work").unwrap();
    let result = fixture.commit("good\n");

    let report = fixture.verify(&needs("state.txt"), &fixture.base, &result);

    assert_eq!(
        log_of(&report),
        format!("{}good\n", place(&fixture.worktree))
    );
    assert_eq!(fs::read_to_string(&foreign).unwrap(), "work");
}

#[test]
fn a_check_lets_an_agent_that_waits_for_the_build_output_go_first() {
    let fixture = fixture();
    let first = fixture.commit("good one\n");
    fixture.verify(&needs("state.txt"), &fixture.base, &first);
    let second = fixture.commit("good two\n");
    let agent = fs::File::open(fixture.core.baseline_path()).unwrap();
    agent.lock_shared().unwrap();
    std::thread::scope(|scope| {
        let check = scope.spawn(|| fixture.verify(&needs("state.txt"), &fixture.base, &second));
        std::thread::sleep(Duration::from_millis(600));
        assert!(!check.is_finished());
        agent.unlock().unwrap();
        assert!(check.join().unwrap().checks[0].passed());
    });
}
