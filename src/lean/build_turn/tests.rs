use super::*;
use crate::lean::code_review::Pin;
use crate::lean::git;
use std::fs;
use std::path::Path;
use std::sync::mpsc::{RecvTimeoutError, channel};
use std::time::Instant;
use tempfile::TempDir;

const SOON: Duration = Duration::from_secs(30);
const REVIEWER: &str = "code-reviews/review-1/reviewer-1";
const WORKER: &str = "worktrees/repair-it-1";
const BASELINE: &str = "verification/baseline";

fn write(root: &Path, path: &str, text: &str) {
    let path = root.join(path);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, text).unwrap();
}

fn read(root: &Path, path: &str) -> String {
    fs::read_to_string(root.join(path)).unwrap()
}

/// A state directory with a built baseline and the checkouts of a reviewer and of
/// the worker of a task.
fn state() -> TempDir {
    let directory = tempfile::tempdir().unwrap();
    let project = directory.path().join("project");
    fs::create_dir(&project).unwrap();
    let run = |args: &[&str]| git::ok(&project, args).unwrap();
    run(&["init", "--quiet"]);
    run(&["config", "user.name", "t"]);
    run(&["config", "user.email", "t@t"]);
    write(&project, ".gitignore", "out/\n*.log\n");
    write(&project, "src/main.c", "int main;\n");
    run(&["add", "."]);
    run(&["commit", "--quiet", "-m", "first"]);
    for checkout in [BASELINE, REVIEWER, WORKER] {
        let path = directory.path().join(checkout);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        git::add_detached(&project, &path, "HEAD").unwrap();
    }
    let baseline = directory.path().join(BASELINE);
    write(&baseline, "out/deep/library", "built");
    write(&baseline, "src/build.log", "told");
    write(&baseline, "left-behind", "not ignored");
    std::os::unix::fs::symlink("deep/library", baseline.join("out/link")).unwrap();
    directory
}

/// Gives the checkout around `directory` its build output.
fn give_output(directory: &Path) -> Result<()> {
    let own = AgentCheckout::around(directory).expect("a checkout of an agent");
    own.supply(&own.checkout)
}

/// Whether copies share their disk blocks where the tests run. They do not on
/// ext4, for example, and then no output is copied.
fn shares_blocks(state: &TempDir) -> bool {
    let (from, to) = (state.path().join("block"), state.path().join("shared"));
    fs::write(&from, "block").unwrap();
    copy::clone_file(&from, &to).is_ok()
}

/// Asserts that a checkout gets a reason and no output, not even a part of it.
fn gets_nothing(state: &TempDir) {
    let reviewer = state.path().join(REVIEWER);
    let before = modified(&reviewer, "src/main.c");
    let reason = give_output(&reviewer).unwrap_err().to_string();
    assert!(reason.contains(BASELINE), "{reason}");
    assert!(git::ignored(&reviewer).unwrap().is_empty());
    let changed = git::ok(&reviewer, &["status", "--porcelain"]).unwrap();
    assert_eq!(changed, "");
    assert_eq!(modified(&reviewer, "src/main.c"), before);
}

fn modified(root: &Path, path: &str) -> std::time::SystemTime {
    root.join(path).metadata().unwrap().modified().unwrap()
}

#[test]
fn a_reviewers_checkout_gets_the_build_output_and_builds_the_project_itself_again() {
    let state = state();
    if !shares_blocks(&state) {
        return gets_nothing(&state);
    }
    let (baseline, reviewer) = (state.path().join(BASELINE), state.path().join(REVIEWER));
    write(&reviewer, "src/tried.c", "int tried;\n");

    give_output(&reviewer.join("src")).unwrap();

    assert_eq!(read(&reviewer, "out/deep/library"), "built");
    assert_eq!(read(&reviewer, "out/link"), "built");
    assert_eq!(read(&reviewer, "src/build.log"), "told");
    assert!(!reviewer.join("left-behind").exists());
    let built = modified(&baseline, "out/deep/library");
    assert_eq!(modified(&reviewer, "out/deep/library"), built);
    for source in ["src/main.c", "src/tried.c"] {
        assert!(modified(&reviewer, source) > built, "{source}");
    }
    let changed = git::ok(&reviewer, &["status", "--porcelain"]).unwrap();
    assert_eq!(changed, "?? src/tried.c");

    // Putting the checkout back leaves the other files as they are, so that the
    // next turn does not build them again.
    let source = modified(&reviewer, "src/main.c");
    git::reset_to_commit(&reviewer, "HEAD").unwrap();
    assert_eq!(modified(&reviewer, "src/main.c"), source);
    assert!(!reviewer.join("src/tried.c").exists());
}

#[test]
fn what_a_checkout_has_built_itself_stays() {
    let state = state();
    let reviewer = state.path().join(REVIEWER);
    write(&reviewer, "out/own", "mine");
    if !shares_blocks(&state) {
        give_output(&reviewer).unwrap_err();
        assert_eq!(read(&reviewer, "out/own"), "mine");
        return;
    }
    let source = modified(&reviewer, "src/main.c");
    give_output(&reviewer).unwrap();
    assert!(!reviewer.join("out/deep").exists());
    assert_eq!(read(&reviewer, "src/build.log"), "told");
    // Nothing is left to copy, so nothing is made newer once more.
    let renewed = modified(&reviewer, "src/main.c");
    assert!(renewed > source);
    give_output(&reviewer).unwrap();
    assert_eq!(modified(&reviewer, "src/main.c"), renewed);
    assert_eq!(read(&reviewer, "out/own"), "mine");
}

#[test]
fn a_checkout_without_a_baseline_gets_nothing() {
    let state = state();
    // A project without commands of its own has no baseline.
    fs::remove_dir_all(state.path().join(BASELINE)).unwrap();
    give_output(&state.path().join(REVIEWER)).unwrap();
}

#[test]
fn only_a_checkout_without_output_waits_for_the_projects_own_commands() {
    let state = state();
    let shares_blocks = shares_blocks(&state);
    let reviewer = state.path().join(REVIEWER);
    let commands = File::open(state.path().join("verification")).unwrap();
    commands.lock().unwrap();
    let (told, copied) = channel();
    thread::scope(|scope| {
        scope.spawn(|| told.send(give_output(&reviewer).is_ok()).unwrap());
        let early = copied.recv_timeout(WAIT * 3);
        assert_eq!(early, Err(RecvTimeoutError::Timeout));
        assert!(!reviewer.join("out").exists());
        commands.unlock().unwrap();
        assert_eq!(copied.recv_timeout(SOON), Ok(shares_blocks));
    });
    if !shares_blocks {
        return;
    }
    assert_eq!(read(&reviewer, "out/deep/library"), "built");

    commands.lock().unwrap();
    fs::remove_file(reviewer.join("src/build.log")).unwrap();
    give_output(&reviewer).unwrap();
    assert!(!reviewer.join("src/build.log").exists());
}

#[test]
fn a_command_waits_until_a_place_is_free() {
    let directory = tempfile::tempdir().unwrap();
    let places = Places {
        directory: directory.path().to_owned(),
        count: 2,
    };
    let (first, _second) = (places.take().unwrap(), places.take().unwrap());
    assert!(places.free().unwrap().is_none());
    let started = Instant::now();
    thread::scope(|scope| {
        let third = scope.spawn(|| places.take().unwrap());
        thread::sleep(WAIT * 2);
        assert!(!third.is_finished());
        drop(first);
        third.join().unwrap();
    });
    assert!(started.elapsed() < SOON);
}

/// Runs `script` in the only place and hands `watch` a way to ask whether that
/// place is free.
fn while_attended<T>(script: &str, watch: impl FnOnce(&dyn Fn() -> bool) -> T) -> T {
    let directory = tempfile::tempdir().unwrap();
    let places = || Places {
        directory: directory.path().to_owned(),
        count: 1,
    };
    let turn = Turn::wait(places()).unwrap();
    let mut child = Command::new("sh").args(["-c", script]).spawn().unwrap();
    let id = child.id().cast_signed();
    thread::scope(|scope| {
        let attended = scope.spawn(|| attend(&mut child, Some(turn), Duration::from_secs(1), None));
        let seen = watch(&|| places().free().unwrap().is_some());
        assert!(!attended.is_finished());
        process_tree::kill_descendants(Some(id), "of no agent");
        // SAFETY: the child is not reaped before `attend` returns.
        unsafe { libc::kill(id, libc::SIGKILL) };
        assert_eq!(attended.join().unwrap().unwrap().code(), None);
        seen
    })
}

/// Whether the place becomes free, or taken, within `limit`.
fn becomes(is_free: &dyn Fn() -> bool, free: bool, limit: Duration) -> bool {
    let started = Instant::now();
    while started.elapsed() < limit {
        // Asking takes the place for a moment, so the command gets time between.
        thread::sleep(POLL * 2);
        if is_free() == free {
            return true;
        }
    }
    false
}

#[test]
fn a_command_that_only_waits_leaves_its_place_and_one_that_works_keeps_it() {
    while_attended("sleep 60; true", |is_free| {
        assert!(becomes(is_free, true, SOON));
    });
    // The work is done by a process that the command started.
    while_attended("(while :; do :; done) & wait", |is_free| {
        assert!(!becomes(is_free, true, Duration::from_secs(5)));
    });
}

#[test]
fn a_command_that_works_again_takes_a_place_again() {
    let directory = tempfile::tempdir().unwrap();
    let go = directory.path().join("go");
    let script = format!(
        "until [ -e '{}' ]; do sleep 2; done; while :; do :; done",
        go.display()
    );
    while_attended(&script, |is_free| {
        assert!(becomes(is_free, true, SOON));
        fs::write(&go, "").unwrap();
        assert!(becomes(is_free, false, SOON));
        assert!(!becomes(is_free, true, Duration::from_secs(3)));
    });
}

#[test]
fn a_command_of_a_review_is_stopped_with_all_it_started_at_its_limit() {
    let directory = tempfile::tempdir().unwrap();
    let late = directory.path().join("late");
    let script = format!("(sleep 3; : > '{}') & wait", late.display());
    let mut child = Command::new("sh").args(["-c", &script]).spawn().unwrap();
    let limit = Some(Duration::from_millis(300));
    let status = attend(&mut child, None, Duration::from_secs(1), limit).unwrap();
    assert_eq!(status.code(), None);
    thread::sleep(Duration::from_secs(4));
    assert!(!late.exists());
}

#[test]
fn a_workers_checkout_gets_the_build_output_and_stays_the_place_of_its_commands() {
    let state = state();
    let worker = state.path().join(WORKER);
    let own = AgentCheckout::around(&worker).unwrap();
    assert_eq!(runs_in(&own, "make test"), None);
    if !shares_blocks(&state) {
        return;
    }
    give_output(&worker).unwrap();
    assert_eq!(read(&worker, "out/deep/library"), "built");
}

#[test]
fn a_worker_builds_on_its_own_when_the_projects_commands_take_too_long() {
    let state = state();
    let root = state.path().canonicalize().unwrap();
    let commands = File::open(root.join("verification")).unwrap();
    commands.lock().unwrap();
    copy::give_output(&root.join(WORKER), &root, WAIT).unwrap();
    assert!(!root.join(WORKER).join("out").exists());
}

#[test]
fn who_waits_for_the_build_output_comes_before_the_next_command_of_the_project() {
    let state = state();
    let root = state.path().canonicalize().unwrap();
    let commands = File::open(root.join("verification")).unwrap();
    let next = File::open(root.join(BASELINE)).unwrap();
    commands.lock().unwrap();
    thread::scope(|scope| {
        let waiting = scope.spawn(|| give_output(&root.join(WORKER)).is_ok());
        let started = Instant::now();
        while next.try_lock().is_ok() && started.elapsed() < SOON {
            next.unlock().unwrap();
            thread::sleep(POLL);
        }
        assert!(next.try_lock().is_err());
        commands.unlock().unwrap();
        assert_eq!(waiting.join().unwrap(), shares_blocks(&state));
    });
    next.try_lock().unwrap();
}

#[test]
fn only_a_checkout_of_a_review_or_a_task_is_one() {
    let state = state();
    let around = |place: &str| AgentCheckout::around(&state.path().join(place));
    let own = around(&format!("{REVIEWER}/src")).unwrap();
    assert_eq!(own.review(), Some("review-1"));
    assert_eq!(around(WORKER).unwrap().review(), None);
    for other in ["project", BASELINE] {
        assert!(around(other).is_none());
    }
}

/// The state of [`state`] with its commit held for the review, and the checkout
/// of the agent.
fn reviewed() -> (TempDir, AgentCheckout) {
    let state = state();
    let project = state.path().join("project");
    let commit = git::head(&project).unwrap();
    let root = state.path().canonicalize().unwrap();
    let pin = Pin {
        repository: &project,
        state: &root,
        review: "review-1",
    };
    pin.keep(&commit).unwrap();
    let own = AgentCheckout::around(&root.join(REVIEWER)).unwrap();
    (state, own)
}

fn words(command: &str) -> Vec<String> {
    command.split(' ').map(str::to_owned).collect()
}

/// Two checkouts at most, and no wait for the first.
const AT_ONCE: Supply = Supply {
    most: 2,
    patience: Duration::ZERO,
};

/// The name of the checkout in which `command` runs, which is given back.
fn runs_in(own: &AgentCheckout, command: &str) -> Option<String> {
    let built = built::take(own, &words(command), AT_ONCE).unwrap()?;
    let name = built.checkout.file_name().unwrap();
    Some(name.to_str().unwrap().to_owned())
}

#[test]
fn a_command_of_an_agent_that_changed_nothing_runs_where_the_commit_is_built() {
    let (_state, own) = reviewed();
    let first = built::take(&own, &words("make test"), AT_ONCE)
        .unwrap()
        .unwrap();
    let inside = first.directory(&own, &own.checkout.join("src"));
    assert!(inside.ends_with("code-reviews/review-1/built-1/src"));
    write(&first.checkout, "out/program", "built");
    // Who comes while it is taken gets the next one, as long as there is one.
    let second = built::take(&own, &words("make test"), AT_ONCE)
        .unwrap()
        .unwrap();
    assert!(second.checkout.ends_with("built-2"));
    assert_eq!(runs_in(&own, "make test"), None);
    let source = modified(&first.checkout, "src/main.c");
    let checkout = first.checkout.clone();
    drop((first, second));

    // The output is still there, and no file looks newer than it.
    assert_eq!(runs_in(&own, "make test").as_deref(), Some("built-1"));
    assert_eq!(read(&checkout, "out/program"), "built");
    assert_eq!(modified(&checkout, "src/main.c"), source);
}

#[test]
fn a_command_waits_where_the_commit_is_built_instead_of_building_it_again() {
    let (_state, own) = reviewed();
    let first = built::take(&own, &words("make"), AT_ONCE).unwrap().unwrap();
    let checkout = first.checkout.clone();
    let patient = Supply {
        patience: SOON,
        ..AT_ONCE
    };
    thread::scope(|scope| {
        let second = scope.spawn(|| built::take(&own, &words("make"), patient));
        thread::sleep(Duration::from_millis(500));
        assert!(!second.is_finished());
        drop(first);
        let second = second.join().unwrap().unwrap().unwrap();
        assert_eq!(second.checkout, checkout);
    });
    assert!(!checkout.with_file_name("built-2").exists());
}

#[test]
fn what_a_command_changes_in_the_built_checkout_is_put_back() {
    let (_state, own) = reviewed();
    let built = built::take(&own, &words("make"), AT_ONCE).unwrap().unwrap();
    let checkout = built.checkout.clone();
    write(&checkout, "src/main.c", "changed");
    write(&checkout, "src/new.c", "new");
    drop(built);
    assert_eq!(runs_in(&own, "make").as_deref(), Some("built-1"));
    assert_eq!(read(&checkout, "src/main.c"), "int main;\n");
    assert!(!checkout.join("src/new.c").exists());
}

#[test]
fn a_command_of_an_agent_that_changed_something_runs_in_its_own_checkout() {
    let (_state, own) = reviewed();
    write(&own.checkout, "src/new.c", "int tried;\n");
    assert_eq!(runs_in(&own, "make"), None);
    fs::remove_file(own.checkout.join("src/new.c")).unwrap();
    assert!(runs_in(&own, "make").is_some());

    write(&own.checkout, "src/main.c", "int tried;\n");
    assert_eq!(runs_in(&own, "make"), None);
    // A change that the agent committed is one as well.
    git::ok(
        &own.checkout,
        &["commit", "--quiet", "--all", "-m", "tried"],
    )
    .unwrap();
    assert_eq!(runs_in(&own, "make"), None);
}

#[test]
fn a_command_that_names_its_checkout_runs_there() {
    let (_state, own) = reviewed();
    let here = own.checkout.join("src/main.c");
    assert_eq!(runs_in(&own, &format!("cc {}", here.display())), None);
}
