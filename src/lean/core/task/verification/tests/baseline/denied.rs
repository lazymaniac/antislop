//! The baseline's place cannot be changed.
use super::*;
use std::os::unix::fs::PermissionsExt;

fn set_mode(path: &Path, mode: u32) {
    fs::set_permissions(path, fs::Permissions::from_mode(mode)).unwrap();
}

#[test]
fn a_removal_that_fails_keeps_the_git_file_for_the_next_check() {
    let (fixture, baseline) = with_baseline();
    prune_without(&fixture, &baseline);
    let locked = baseline.join("locked");
    fs::create_dir(&locked).unwrap();
    fs::write(locked.join("output"), "built").unwrap();
    set_mode(&locked, 0o500);

    let error = check_base(&fixture, "stopped").unwrap_err().to_string();

    let named = format!("could not remove {}: ", locked.display());
    assert!(error.contains(&named), "{error}");
    assert!(baseline.join(".git").is_file());
    set_mode(&locked, 0o700);
    assert_checks_base(&fixture, "continued");
}

#[test]
fn a_verification_directory_that_cannot_be_created_is_named() {
    let fixture = fixture();
    let state = fixture.core.state.clone();
    set_mode(&state, 0o500);
    let result = fixture
        .core
        .baseline_checkout(&fixture.project, &fixture.base);
    set_mode(&state, 0o700);

    let error = result.unwrap_err().to_string();
    let verification = state.join("verification");
    let named = format!("could not create {}: ", verification.display());
    assert!(error.contains(&named), "{error}");
}
