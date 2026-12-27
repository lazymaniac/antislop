use super::*;
use std::fs;
use tempfile::tempdir;

#[test]
fn leftover_session_files_are_committed_to_the_session_branch_once() {
    let directory = tempdir().unwrap();
    let project = directory.path().join("project");
    repository(&project, "main");
    let core = Core::open(&directory.path().join("state"), config()).unwrap();
    let conversation = started_session(&core, &project).id;
    let tree = core.session_worktree(&conversation, &project).unwrap();
    let branch = git::worktree_branch(&tree).unwrap();
    let main = git::head(&project).unwrap();
    fs::write(tree.join("result.txt"), "uncommitted result\n").unwrap();

    core.preserve_session_result(&conversation).unwrap();

    let tip = git::head(&tree).unwrap();
    assert_ne!(tip, main);
    assert_eq!(
        git_output(&project, &["show", &format!("{branch}:result.txt")]),
        "uncommitted result"
    );
    assert!(git::is_clean(&tree));
    assert_eq!(git::head(&project).unwrap(), main);

    core.preserve_session_result(&conversation).unwrap();
    assert_eq!(git::head(&tree).unwrap(), tip);
}

#[test]
fn preserving_creates_no_branch_and_no_checkout() {
    let directory = tempdir().unwrap();
    let project = directory.path().join("project");
    repository(&project, "main");
    let core = Core::open(&directory.path().join("state"), config()).unwrap();
    let conversation = started_session(&core, &project).id;

    core.preserve_session_result(&conversation).unwrap();
    assert_eq!(git::branches(&project, "").unwrap(), vec!["main"]);

    let tree = core.session_worktree(&conversation, &project).unwrap();
    git::ok(&project, &["worktree", "remove", &tree.to_string_lossy()]).unwrap();
    core.preserve_session_result(&conversation).unwrap();
    assert!(!tree.exists());
}
