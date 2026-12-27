//! Hooks that only a commit holds, in a repository whose `core.hooksPath` is
//! relative, so that git looks for them in the checkout it works on.

use super::*;
use std::fs;
use std::os::unix::fs::PermissionsExt;

pub(super) const HOOKS: [&str; 3] = [
    "post-checkout",
    "post-index-change",
    "reference-transaction",
];
pub(super) const HOOKS_PATH: &str = ".husky/_";

/// Commits the hooks on a branch of their own, away from the checked-out one.
/// Each leaves a file of its name in `ran`. The commit ignores `target/`.
pub(crate) fn commit_hooks(project: &Path, ran: &Path) -> String {
    let run = |args: &[&str]| ok(project, args).unwrap();
    let start = session_branch(project).unwrap();
    run(&["switch", "--quiet", "-c", "hooked"]);
    write_hooks(&project.join(HOOKS_PATH), ran);
    fs::write(project.join(".gitignore"), "target/\n").unwrap();
    run(&["add", "-A"]);
    let identity = ["-c", "user.name=t", "-c", "user.email=t@t"];
    run(&[&identity[..], &["commit", "-qm", "hooks"]].concat());
    let commit = head(project).unwrap();
    run(&["switch", "--quiet", &start]);
    run(&["config", "core.hooksPath", HOOKS_PATH]);
    commit
}

fn write_hooks(directory: &Path, ran: &Path) {
    fs::create_dir_all(directory).unwrap();
    for name in HOOKS {
        let hook = directory.join(name);
        let script = format!("#!/bin/sh\ntouch '{}'\n", ran.join(name).display());
        fs::write(&hook, script).unwrap();
        fs::set_permissions(&hook, fs::Permissions::from_mode(0o755)).unwrap();
    }
}

/// The hooks that left their file in `ran`.
pub(crate) fn hooks_run(ran: &Path) -> Vec<String> {
    let entries = fs::read_dir(ran).unwrap();
    let names = entries.map(|entry| entry.unwrap().file_name().into_string().unwrap());
    let mut names: Vec<String> = names.collect();
    names.sort();
    names
}
