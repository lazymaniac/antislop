//! The separate migrations on one old state, through a client and its daemon.
use super::checks::{assert_migrated, assert_uncommitted, pending, renamed, reports, snapshot};
use super::legacy_layout::{Legacy, antislop_branches, history_ref};
use super::*;
use antislop::lean::daemon::{ConversationRequest, SessionRequest};
use std::slice;

const LONG_PROJECT: &str =
    "very-long-project-directory-basename-that-exceeds-sixty-four-bytes-1234567890";
const DEFERRED: &str = "remain to be renamed";
const STARTS: usize = 20;

fn old_state() -> (Renaming, Legacy) {
    assert!(LONG_PROJECT.len() > names::MAX);
    let fixture = Renaming::new(LONG_PROJECT);
    let legacy = Legacy::build(&fixture);
    (fixture, legacy)
}

/// Opens the project as the frontend does and starts its daemon.
fn start(fixture: &Renaming) -> (PathBuf, common::DaemonStateGuard, Client) {
    let opened = paths::open_project_state(&fixture.project).unwrap();
    assert_eq!(opened.notice, None);
    let daemon = common::DaemonStateGuard(opened.path.clone());
    let client = fixture.connect(&opened.path);
    daemon_pid(&client);
    (opened.path, daemon, client)
}

fn restart(fixture: &Renaming, state: &Path) -> Client {
    assert!(Client::stop(state, true).unwrap());
    released(state);
    let opened = paths::open_project_state(&fixture.project).unwrap();
    assert_eq!((opened.path.as_path(), opened.notice), (state, None));
    let client = fixture.connect(state);
    daemon_pid(&client);
    client
}

fn refusals(state: &Path) -> Vec<String> {
    let mut found = reports(state);
    found.retain(|report| !report.contains(DEFERRED));
    found.dedup();
    found
}

fn finish_deferred(fixture: &Renaming, state: &Path, mut client: Client, blocked: usize) -> Client {
    for _ in 1..STARTS {
        if pending(state).len() <= blocked && refusals(state).len() >= blocked {
            break;
        }
        let reported = reports(state);
        let deferred = reported.iter().any(|report| report.contains(DEFERRED));
        assert!(deferred, "{:?} {reported:?}", pending(state));
        client = restart(fixture, state);
    }
    client
}

fn delete(client: &Client, state: &Path, conversation: &str) {
    let request = SessionRequest::DeleteSession {
        conversation: conversation.to_owned(),
        discard: true,
    };
    client.call(&Request::Session(request)).unwrap();
    for sql in [
        "SELECT id FROM conversations",
        "SELECT id FROM tasks",
        "SELECT text FROM messages",
    ] {
        assert_eq!(query(state, sql), Vec::<String>::new(), "{sql}");
    }
}

fn view_histories(project: &Path) -> Vec<String> {
    let format = "--format=%(refname)";
    let listed = git(
        project,
        &["for-each-ref", format, "refs/antislop/view-history"],
    );
    listed.lines().map(str::to_owned).collect()
}

/// Deletes the session, which has histories below the former and the current
/// state directory. Only the one of a path outside it stays.
fn delete_with_histories(legacy: &Legacy, state: &Path, client: &Client) {
    let kept = view_histories(&legacy.project);
    for view in legacy.views() {
        let former = legacy.state.join("worktrees").join(&view);
        let current = state.join("worktrees").join(renamed(state, &view));
        for path in [former, current] {
            assert!(kept.contains(&history_ref(&path)), "{}", path.display());
        }
    }
    let outside = history_ref(&legacy.project.join("outside"));
    git(&legacy.project, &["update-ref", &outside, "HEAD"]);

    delete(client, state, &legacy.conversation);

    assert_eq!(view_histories(&legacy.project), [outside]);
}

#[test]
fn a_combined_old_layout_migrates_once_and_its_session_can_be_deleted() {
    let _exclusive = exclusive();
    let (fixture, legacy) = old_state();
    assert_eq!(legacy.state.file_name().unwrap().len(), 64);
    let rows = durable_rows(&legacy.state);

    let (state, _daemon, client) = start(&fixture);
    finish_deferred(&fixture, &state, client, 0);

    assert!(!legacy.state.exists());
    assert_eq!(fixture.databases(), slice::from_ref(&state));
    assert_migrated(&legacy, &state);
    assert_eq!(refusals(&state), Vec::<String>::new());
    let now = durable_rows(&state);
    assert!(
        rows.iter().all(|row| now.contains(row)),
        "{rows:#?} {now:#?}"
    );
    let migrated = snapshot(&legacy, &state);
    let client = restart(&fixture, &state);
    assert_eq!(snapshot(&legacy, &state), migrated);
    delete_with_histories(&legacy, &state, &client);
    restart(&fixture, &state);
    assert_eq!(pending(&state), Vec::<String>::new());
    assert_eq!(fixture.databases(), [state]);
}

/// The locked task keeps its old names and remains a working checkout.
fn assert_blocked(legacy: &Legacy, state: &Path, client: &Client) {
    let name = legacy.checkout(0);
    assert_eq!(pending(state), slice::from_ref(&name));
    let checkout = state.join("worktrees").join(&name);
    assert_uncommitted(&checkout);
    let branch = format!("antislop/{name}");
    assert_eq!(
        antislop_branches(&legacy.project)[&branch],
        legacy.tips[&branch]
    );
    let owner = state.join("task-state").join(&legacy.tasks[0].id);
    assert!(owner.join("g0/cited/log").is_file());
    let request = ConversationRequest::Diff {
        conversation: legacy.conversation.clone(),
        plan: legacy.plan.clone(),
        id: legacy.tasks[0].id.clone(),
    };
    let diff = client.call(&Request::Conversation(request)).unwrap();
    assert!(diff.to_string().contains("staged"), "{diff}");
    let reported = refusals(state);
    assert_eq!(reported.len(), 1, "{reported:?}");
    assert!(reported[0].contains(&name), "{reported:?}");
    assert!(reported[0].contains("keeps its name"), "{reported:?}");
}

#[test]
fn a_locked_worktree_waits_while_the_rest_migrates() {
    let _exclusive = exclusive();
    let (fixture, legacy) = old_state();
    let locked = legacy.state.join("worktrees").join(legacy.checkout(0));
    git(
        &legacy.project,
        &["worktree", "lock", locked.to_str().unwrap()],
    );

    let (state, _daemon, client) = start(&fixture);
    let client = finish_deferred(&fixture, &state, client, 1);

    assert_blocked(&legacy, &state, &client);
    let others = antislop_branches(&legacy.project);
    let blocked = format!("antislop/{}", legacy.checkout(0));
    for branch in others.keys().filter(|branch| **branch != blocked) {
        assert_compact(branch.strip_prefix("antislop/").unwrap(), "branch");
    }
    let locked = state.join("worktrees").join(legacy.checkout(0));
    git(
        &legacy.project,
        &["worktree", "unlock", locked.to_str().unwrap()],
    );
    let client = restart(&fixture, &state);
    finish_deferred(&fixture, &state, client, 0);
    assert_migrated(&legacy, &state);
}
