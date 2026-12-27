use super::state_subdirectory;
use std::fs;
use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::Path;
use tempfile::tempdir;

fn error(state: &Path, relative: &str) -> String {
    state_subdirectory(state, Path::new(relative))
        .unwrap_err()
        .to_string()
}

#[test]
fn a_moved_state_directory_is_reported_and_never_recreated() {
    let root = tempdir().unwrap();
    let state = root.path().join("moved-away");

    let message = error(&state, "inspection-cache/one");

    assert!(message.contains("state moved; reopen"), "{message}");
    assert!(!state.exists());
}

#[test]
fn every_level_is_created_private_and_reused() {
    let root = tempdir().unwrap();
    let relative = Path::new("inspection-cache/one");

    let made = state_subdirectory(root.path(), relative).unwrap();

    assert_eq!(made, root.path().join(relative));
    for directory in [made.as_path(), made.parent().unwrap()] {
        let mode = directory.metadata().unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o700);
    }
    assert_eq!(state_subdirectory(root.path(), relative).unwrap(), made);
}

#[test]
fn a_symlinked_level_is_refused() {
    let root = tempdir().unwrap();
    let elsewhere = tempdir().unwrap();
    symlink(elsewhere.path(), root.path().join("clipboard-images")).unwrap();

    error(root.path(), "clipboard-images/one");

    assert_eq!(fs::read_dir(elsewhere.path()).unwrap().count(), 0);
}
