use super::*;
use crate::hash;
use crate::lean::turn_result::validate_session_branch_name;
use names::{self, fit_branch};

mod legacy;

#[test]
fn a_branch_name_is_bounded_as_a_whole() {
    let longest = format!("feat/{}", "a".repeat(names::MAX - 5));
    assert!(validate_session_branch_name(&longest).is_ok());
    assert!(validate_session_branch_name(&format!("{longest}a")).is_err());
}

fn assert_compact_branch(branch: &str) {
    assert!(branch.len() <= names::MAX, "{branch}");
    assert!(names::is_compact(branch), "{branch}");
    assert!(!branch.contains("--") && !branch.ends_with('-'), "{branch}");
}

type Created = (String, PathBuf, String);

fn create(core: &Core, project: &Path, requested: Option<&str>, title: &str) -> Created {
    let conversation = core.start(project).unwrap();
    core.store
        .interview_summary(&conversation.id, title, 0)
        .unwrap();
    if let Some(requested) = requested {
        core.store
            .set_session_branch_name(&conversation.id, requested)
            .unwrap();
    }
    let tree = core.session_worktree(&conversation.id, project).unwrap();
    let branch = git::worktree_branch(&tree).unwrap();
    let name = tree.file_name().unwrap().to_str().unwrap();
    assert_eq!(name, &hash(conversation.id.as_bytes())[..12]);
    assert!(core.state.join(RECORDS).join(name).is_file());
    assert_compact_branch(&branch);
    (conversation.id, tree, branch)
}

fn longest_slug_sessions(core: &Core, project: &Path) -> [Created; 3] {
    let longest = format!("refactor/abcd{}-hi", "-efg".repeat(12));
    assert_eq!(longest.len(), names::MAX);
    let first = create(core, project, Some(&longest), "Longest");
    assert_eq!(first.2, longest);
    let numbered = create(core, project, Some(&longest), "Longest");
    assert_eq!(numbered.2, format!("refactor/abcd{}-2", "-efg".repeat(12)));
    for index in 3..=99 {
        let taken = fit_branch(&longest, &format!("-{index}"));
        if !git::branch_exists(project, &taken).unwrap() {
            git::ok(project, &["branch", &taken, "main"]).unwrap();
        }
    }
    let hexed = create(core, project, Some(&longest), "Longest");
    let (_, suffix) = hexed.2.rsplit_once('-').unwrap();
    assert_eq!(suffix.len(), 8, "{}", hexed.2);
    [first, numbered, hexed]
}

fn repeated_title_sessions(core: &Core, project: &Path) -> Vec<Created> {
    let title = "Investigate a8b470d0-ae3e-4833-a510-4b809fffd09a again";
    let digest = format!("Revert {}", hash("title"));
    [
        (title, "chore/investigate"),
        (title, "chore/investigate-2"),
        (digest.as_str(), "chore/revert"),
    ]
    .into_iter()
    .map(|(title, expected)| {
        let created = create(core, project, None, title);
        assert_eq!(created.2, expected);
        created
    })
    .collect()
}

fn assert_stable(core: &Core, project: &Path, sessions: &[Created]) {
    for (conversation, tree, branch) in sessions {
        assert_eq!(&core.session_worktree(conversation, project).unwrap(), tree);
        assert_eq!(&git::worktree_branch(tree).unwrap(), branch);
    }
}

#[test]
fn new_session_names_are_compact_distinct_and_stable_after_reopening() {
    let directory = tempfile::tempdir().unwrap();
    let project = directory.path().canonicalize().unwrap().join("project");
    repository(&project, "main");
    let state = directory.path().join("state");
    let core = Core::open(&state, config()).unwrap();
    let mut sessions = longest_slug_sessions(&core, &project).to_vec();
    sessions.extend(repeated_title_sessions(&core, &project));
    drop(core);

    let core = Core::open(&state, config()).unwrap();
    assert_stable(&core, &project, &sessions);
    let (conversation, _, branch) = &sessions[1];
    std::fs::remove_file(core.session_branch_path(conversation).unwrap()).unwrap();
    assert_stable(&core, &project, &sessions[1..2]);
    assert_eq!(
        &core.load_session_branch(conversation).unwrap().branch,
        branch
    );
}
