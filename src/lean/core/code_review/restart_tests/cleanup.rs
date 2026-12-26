//! What opening removes: only the refs and checkouts of reviews that are gone.

use super::*;
use crate::lean::code_review::Pin;

/// A ref and a checkout as a review that no longer exists left them.
fn leftovers(fixture: &Fixture, head: &str) {
    let pin = |review| Pin {
        repository: &fixture.project,
        state: &fixture.core.state,
        review,
    };
    let both = pin("gone-both");
    both.keep(head).unwrap();
    both.checkout("head", head).unwrap();
    pin("gone-ref").keep(head).unwrap();
    std::fs::create_dir_all(checkouts(fixture, "gone-directory")).unwrap();
}

fn checkouts(fixture: &Fixture, name: &str) -> PathBuf {
    fixture.core.state.join("code-reviews").join(name)
}

fn refs(project: &Path) -> Vec<String> {
    let listed = git::ok(project, &["for-each-ref", "--format=%(refname)"]);
    listed.unwrap().lines().map(str::to_owned).collect()
}

/// Things beside the leftovers that opening must not touch.
fn bystanders(fixture: &Fixture, head: &str) -> Vec<PathBuf> {
    for name in ["refs/antislop/other/kept", "refs/heads/kept"] {
        git::ok(&fixture.project, &["update-ref", name, head]).unwrap();
    }
    let file = checkouts(fixture, "note");
    let foreign = checkouts(fixture, "Not_A_Review");
    let beside = fixture.core.state.join("beside");
    std::fs::write(&file, "kept").unwrap();
    std::fs::create_dir_all(&foreign).unwrap();
    std::fs::create_dir_all(&beside).unwrap();
    vec![file, foreign, beside]
}

#[test]
fn opening_removes_only_what_belongs_to_no_review() {
    let fixture = Fixture::new();
    let review = cut_off(&fixture, PartKind::Judged);
    let head = git::head(&fixture.project).unwrap();
    let kept = bystanders(&fixture, &head);
    let mut expected = refs(&fixture.project);
    leftovers(&fixture, &head);
    let existing = checkouts(&fixture, &review);
    assert!(existing.join("head/lib.rs").is_file());

    let fixture = reopen(fixture, Startup::Hold);

    expected.sort();
    assert_eq!(refs(&fixture.project), expected);
    for gone in ["gone-both", "gone-ref", "gone-directory"] {
        assert!(!checkouts(&fixture, gone).exists(), "{gone}");
    }
    assert!(existing.join("head/lib.rs").is_file());
    assert!(kept.iter().all(|path| path.exists()), "{kept:?}");
    let worktrees = git::ok(&fixture.project, &["worktree", "list", "--porcelain"]);
    let worktrees = worktrees.unwrap();
    assert!(!worktrees.contains("gone-both"), "{worktrees}");
    assert!(worktrees.contains(&review), "{worktrees}");
}
