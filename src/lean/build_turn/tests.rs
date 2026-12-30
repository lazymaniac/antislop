use super::*;
use crate::lean::git;
use std::fs;
use std::path::Path;
use std::sync::mpsc::{RecvTimeoutError, channel};
use std::time::Instant;
use tempfile::TempDir;

const SOON: Duration = Duration::from_secs(30);
const REVIEWER: &str = "code-reviews/review-1/reviewer-1";
const BASELINE: &str = "verification/baseline";

fn write(root: &Path, path: &str, text: &str) {
    let path = root.join(path);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, text).unwrap();
}

fn read(root: &Path, path: &str) -> String {
    fs::read_to_string(root.join(path)).unwrap()
}

/// A state directory with a built baseline and the checkout of a reviewer.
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
    for checkout in [BASELINE, REVIEWER] {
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
    let reason = copy::give_output(&reviewer).unwrap_err().to_string();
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

    copy::give_output(&reviewer.join("src")).unwrap();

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
}

#[test]
fn what_a_checkout_has_built_itself_stays() {
    let state = state();
    let reviewer = state.path().join(REVIEWER);
    write(&reviewer, "out/own", "mine");
    if !shares_blocks(&state) {
        copy::give_output(&reviewer).unwrap_err();
        assert_eq!(read(&reviewer, "out/own"), "mine");
        return;
    }
    let source = modified(&reviewer, "src/main.c");
    copy::give_output(&reviewer).unwrap();
    assert!(!reviewer.join("out/deep").exists());
    assert_eq!(read(&reviewer, "src/build.log"), "told");
    // Nothing is left to copy, so nothing is made newer once more.
    let renewed = modified(&reviewer, "src/main.c");
    assert!(renewed > source);
    copy::give_output(&reviewer).unwrap();
    assert_eq!(modified(&reviewer, "src/main.c"), renewed);
    assert_eq!(read(&reviewer, "out/own"), "mine");
}

#[test]
fn other_directories_get_nothing() {
    let state = state();
    let project = state.path().join("project");
    copy::give_output(&project).unwrap();
    assert!(!project.join("out").exists());
    let outside = tempfile::tempdir().unwrap();
    copy::give_output(outside.path()).unwrap();
    // A project without commands of its own has no baseline.
    fs::remove_dir_all(state.path().join(BASELINE)).unwrap();
    copy::give_output(&state.path().join(REVIEWER)).unwrap();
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
        scope.spawn(|| told.send(copy::give_output(&reviewer).is_ok()).unwrap());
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
    copy::give_output(&reviewer).unwrap();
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

/// Whether a place gets free while `script` still runs.
fn leaves_its_place(script: &str) -> bool {
    let directory = tempfile::tempdir().unwrap();
    let places = Places {
        directory: directory.path().to_owned(),
        count: 1,
    };
    let place = places.take().unwrap();
    let mut child = Command::new("sh").args(["-c", script]).spawn().unwrap();
    let id = child.id().cast_signed();
    thread::scope(|scope| {
        let attended = scope.spawn(|| attend(&mut child, Some(place), Duration::from_secs(1)));
        let started = Instant::now();
        let mut left = false;
        while !left && started.elapsed() < Duration::from_secs(5) {
            thread::sleep(POLL);
            left = places.free().unwrap().is_some();
        }
        assert!(!attended.is_finished());
        process_tree::kill_descendants(Some(id), "of no agent");
        // SAFETY: the child is not reaped before `attend` returns.
        unsafe { libc::kill(id, libc::SIGKILL) };
        assert_eq!(attended.join().unwrap().unwrap().code(), None);
        left
    })
}

#[test]
fn a_command_that_only_waits_leaves_its_place_and_one_that_works_keeps_it() {
    assert!(leaves_its_place("sleep 60; true"));
    // The work is done by a process that the command started.
    assert!(!leaves_its_place("(while :; do :; done) & wait"));
}
