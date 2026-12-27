//! The checkouts of a review run no hook of the reviewed commit.

use super::*;
use crate::lean::git::hook_fixture::{commit_hooks, hooks_run};
use std::path::Path;

/// Changes a tracked file, leaves a new one and builds an ignored one.
fn work_in(checkout: &Path) {
    fs::write(checkout.join("lib.rs"), "fn changed() {}\n").unwrap();
    fs::write(checkout.join("new.rs"), "fn new() {}\n").unwrap();
    fs::create_dir_all(checkout.join("target")).unwrap();
    fs::write(checkout.join("target/built"), "output\n").unwrap();
}

/// What the checkout holds besides `commit`, ignored files included.
fn besides(checkout: &Path, commit: &str) -> String {
    assert_eq!(git::head(checkout).unwrap(), commit);
    let status = [
        "status",
        "--porcelain",
        "--untracked-files=all",
        "--ignored",
    ];
    git::ok(checkout, &status).unwrap()
}

#[test]
fn the_checkouts_of_a_review_are_made_and_reused_without_a_hook_of_the_commit() {
    let (fixture, ran) = (Fixture::new(), tempfile::tempdir().unwrap());
    let commit = commit_hooks(&fixture.project, ran.path());
    let pin = fixture.core.review_pin(&fixture.project, "hooked");
    let commands = || fixture.core.baseline_checkout(&fixture.project, &commit);
    pin.keep(&commit).unwrap();

    let agents = pin.checkout("head", &commit).unwrap();
    work_in(&agents);
    assert_eq!(pin.checkout("head", &commit).unwrap(), agents);
    assert_eq!(besides(&agents, &commit), "");
    let gates = pin.checkout_keeping_ignored("gates", &commit).unwrap();
    work_in(&gates);
    assert_eq!(
        pin.checkout_keeping_ignored("gates", &commit).unwrap(),
        gates
    );
    assert_eq!(besides(&gates, &commit), "!! target/built");
    let baseline = commands().unwrap();
    work_in(&baseline);
    assert_eq!(commands().unwrap(), baseline);
    assert_eq!(besides(&baseline, &commit), "!! target/built");

    assert_eq!(hooks_run(ran.path()), [""; 0]);
}
