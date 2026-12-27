use super::*;
use crate::lean::core::open::NO_REAPER;
use crate::lean::core::worktree::paths::{
    branch, prune_worktrees, release_settled_views, worktree_path,
};
use crate::lean::paths::RENAMED_FROM;
use crate::lean::store::{Conversation, Message};
use std::os::unix::fs::PermissionsExt;
use std::thread;
use std::time::{Instant, UNIX_EPOCH};

mod batched;
mod checks;
mod citations;
mod path_columns;
mod redirected;

const STARTS: usize = 20;

fn rename_state(fixture: &mut Fixture) -> PathBuf {
    let former = fixture.state.clone();
    let current = fixture.root.join("renamed");
    fs::rename(&former, &current).unwrap();
    fs::write(current.join(RENAMED_FROM), former.as_os_str().as_bytes()).unwrap();
    fixture.state = current;
    former
}

fn dirty_checkout(fixture: &Fixture, directory: &str, name: &str) -> PathBuf {
    let path = fixture.state.join(directory).join(name);
    let branch = format!("antislop/{directory}-{name}");
    git::add_worktree(&fixture.project, &path, &branch, &fixture.commit).unwrap();
    Fixture::dirty(&path);
    path
}

fn compact(conversation: &str) -> String {
    hash(conversation.as_bytes())[..12].to_owned()
}

fn checkout_to_repair(fixture: &Fixture, directory: &str, name: &str) -> (PathBuf, Vec<String>) {
    let path = dirty_checkout(fixture, directory, name);
    let kept = if directory.starts_with("session-") {
        compact(&fixture.conversation)
    } else {
        name.to_owned()
    };
    (Path::new(directory).join(kept), work(&path))
}

fn work(path: &Path) -> Vec<String> {
    let mut work: Vec<String> = [
        &["rev-parse", "HEAD"][..],
        &["diff", "--cached"],
        &["status", "--porcelain"],
    ]
    .iter()
    .map(|args| git::ok(path, args).unwrap())
    .collect();
    for file in ["staged", "data", "untracked"] {
        work.push(fs::read_to_string(path.join(file)).unwrap());
    }
    work
}

fn admin(path: &Path) -> PathBuf {
    let link = fs::read_to_string(path.join(".git")).unwrap();
    link.trim_end().strip_prefix("gitdir: ").unwrap().into()
}

fn registered_at(path: &Path) -> String {
    fs::read_to_string(admin(path).join("gitdir"))
        .unwrap()
        .trim_end()
        .to_owned()
}

fn refuse_repair(path: &Path, refuse: bool) {
    let mode = if refuse { 0o400 } else { 0o600 };
    fs::set_permissions(admin(path).join("gitdir"), fs::Permissions::from_mode(mode)).unwrap();
}

fn pending(fixture: &Fixture) -> Vec<String> {
    fixture.lines("SELECT current FROM runtime_moves WHERE done=0 ORDER BY current")
}

fn assert_checkout(path: &Path, before: &[String]) {
    assert_eq!(work(path), before, "{}", path.display());
    assert_eq!(Path::new(&registered_at(path)), path.join(".git"));
}

fn notices(core: &Core, conversation: &str) -> Vec<String> {
    core.store
        .events_since(conversation, 0, 1000)
        .unwrap()
        .into_iter()
        .filter(|event| event.kind == "notice")
        .filter_map(|event| event.payload["text"].as_str().map(str::to_owned))
        .collect()
}

struct Renamed {
    fixture: Fixture,
    former: PathBuf,
    checkouts: Vec<(PathBuf, Vec<String>)>,
    turn: String,
}

impl Renamed {
    fn new() -> Self {
        let mut fixture = Fixture::new(1);
        let session = hash(fixture.conversation.as_bytes());
        let checkouts: Vec<_> = [
            ("worktrees", "one"),
            ("session-worktrees", &session),
            ("session-merges", &session),
            ("verification", "baseline"),
        ]
        .into_iter()
        .map(|(directory, name)| checkout_to_repair(&fixture, directory, name))
        .collect();
        fs::create_dir_all(fixture.state.join("session-branches")).unwrap();
        fs::write(
            fixture.state.join("session-branches").join(&session),
            serde_json::to_vec(&json!({
                "project": fixture.project,
                "branch": format!("antislop/session-worktrees-{session}"),
                "worktree": fixture.state.join("session-worktrees").join(&session),
            }))
            .unwrap(),
        )
        .unwrap();
        fs::create_dir_all(fixture.state.join("task-state/scratch")).unwrap();
        git::keep_view_history(&fixture.project, &fixture.worktree("gone"), &fixture.commit)
            .unwrap();
        runtime_names::register(
            &fixture.store(),
            &NameRequest::new(
                Namespace::Checkout,
                &CheckoutIdentity::view(&fixture.tasks[0], "audit", 0, 1),
                Some("audit"),
            ),
            "gone",
            true,
        )
        .unwrap();
        fixture.removed_view();
        let turn = fixture.record_run(&fixture.worktree("one"), vec![], None);
        fixture
            .store()
            .db()
            .execute(
                "INSERT INTO runtime_activations(id,executable,build,project,config,launch_path,
                 state,signature,generation,config_revision,log,created_ms)
                 VALUES('a','a','a','a','a','a','applied','a',0,'a',?1,0)",
                [fixture.state.join("activation-logs/a").to_str().unwrap()],
            )
            .unwrap();
        let former = rename_state(&mut fixture);
        Self {
            fixture,
            former,
            checkouts,
            turn,
        }
    }

    fn assert_repaired(&self) {
        let Self {
            fixture,
            former,
            checkouts,
            turn,
        } = self;
        let state = &fixture.state;
        for (relative, before) in checkouts {
            assert_checkout(&state.join(relative), before);
        }
        assert!(pending(fixture).is_empty());
        assert!(!state.join(RENAMED_FROM).exists());
        let session = compact(&fixture.conversation);
        let record: Value = serde_json::from_slice(
            &fs::read(state.join("session-branches").join(&session)).unwrap(),
        )
        .unwrap();
        assert_eq!(
            record["worktree"],
            json!(state.join("session-worktrees").join(&session))
        );
        assert_eq!(record.as_object().unwrap().len(), 3);
        for name in ["one", "gone", &fixture.view_name()] {
            assert_eq!(
                fixture.view_history(name).as_ref(),
                (name != "one").then_some(&fixture.commit),
                "{name}"
            );
        }
        let context = fixture
            .store()
            .run_context(&fixture.conversation, turn)
            .unwrap()
            .unwrap();
        assert_eq!(context.cwd, fixture.worktree("one"));
        assert_eq!(
            fixture.lines("SELECT log FROM runtime_activations"),
            [state.join("activation-logs/a").to_str().unwrap()]
        );
        let former = former.to_str().unwrap();
        assert_eq!(
            fixture.lines(&format!(
                "SELECT current FROM runtime_moves WHERE former='{former}/task-state/scratch'"
            )),
            [state.join("task-state/scratch").to_str().unwrap()]
        );
    }

    /// Each directory holds one checkout, renamed or not.
    fn assert_intact(&self) {
        for (relative, before) in &self.checkouts {
            let directory = self.fixture.state.join(relative.parent().unwrap());
            let names = Fixture::files(&directory);
            assert_eq!(names.len(), 1, "{names:?}");
            assert_checkout(&directory.join(&names[0]), before);
        }
    }

    /// Repair has no time budget, unlike renaming, and a start that leaves
    /// names behind says so. Returns whether none are left.
    fn check_start(&self, reported: &[String]) -> bool {
        assert!(pending(&self.fixture).is_empty());
        self.assert_intact();
        let names = self.fixture.store().pending_runtime_names().unwrap();
        let deferred = reported
            .iter()
            .any(|text| text.contains("remain to be renamed"));
        assert!(names.is_empty() || deferred, "{reported:?}");
        names.is_empty()
    }

    fn start_until_renamed(&self) {
        let mut seen = 0;
        for _ in 0..STARTS {
            let core = Core::open(&self.fixture.state, config()).unwrap();
            let reported = notices(&core, &self.fixture.conversation).split_off(seen);
            seen += reported.len();
            if self.check_start(&reported) {
                return;
            }
        }
        panic!("names are left after {STARTS} starts");
    }
}

#[test]
fn repair_precedes_prune_after_an_interrupted_rename() {
    for defer_first in [false, true] {
        let renamed = Renamed::new();
        if defer_first {
            let reports = renamed.fixture.run(NO_TIME).unwrap();
            let reported: Vec<_> = reports.into_iter().map(|report| report.text).collect();
            assert!(!renamed.check_start(&reported), "nothing was deferred");
        }
        renamed.start_until_renamed();
        renamed.assert_repaired();
        let project = &renamed.fixture.project;
        git::ok(project, &["worktree", "prune"]).unwrap();
        renamed.assert_repaired();
    }
}

#[test]
fn every_relocation_interruption_point_resumes() {
    let mut stops = 0;
    loop {
        let renamed = Renamed::new();
        if renamed.fixture.run(stop_after(stops + 1)).is_ok() {
            renamed.assert_repaired();
            break;
        }
        stops += 1;
        renamed.fixture.migrate();
        renamed.assert_repaired();
        renamed.fixture.migrate();
        renamed.assert_repaired();
    }
    assert!(stops >= 6, "only {stops} steps were interrupted");
}

#[test]
fn a_broken_worktree_does_not_block_startup() {
    let mut fixture = Fixture::new(1);
    let valid = dirty_checkout(&fixture, "worktrees", "valid");
    let before = work(&valid);
    let broken = dirty_checkout(&fixture, "worktrees", "broken");
    fs::write(broken.join(".git"), "nonsense").unwrap();
    let foreign = fixture.worktree("foreign");
    fs::create_dir(&foreign).unwrap();
    git::ok(&foreign, &["init", "--quiet"]).unwrap();
    let elsewhere = fixture.root.join("elsewhere");
    git::add_worktree(&fixture.project, &elsewhere, "elsewhere", &fixture.commit).unwrap();
    symlink(&elsewhere, fixture.worktree("link")).unwrap();
    rename_state(&mut fixture);

    let core = Core::open(&fixture.state, config()).unwrap();

    let valid = fixture.worktree("valid");
    assert_checkout(&valid, &before);
    assert!(pending(&fixture).is_empty());
    let notices = notices(&core, &fixture.conversation);
    for (name, why) in [
        ("broken", "its .git file is broken"),
        ("foreign", "it has no .git file"),
        ("link", "it is a symlink"),
    ] {
        let path = fixture.worktree(name);
        let shown = format!("left {} untouched: {why}", path.display());
        assert!(notices.contains(&shown), "{shown}: {notices:?}");
    }
    assert_eq!(
        fs::read_to_string(fixture.worktree("broken").join(".git")).unwrap(),
        "nonsense"
    );
    assert!(fixture.worktree("broken").join("untracked").exists());
    assert!(fixture.worktree("foreign").join(".git").is_dir());
    assert!(
        fixture
            .worktree("link")
            .symlink_metadata()
            .unwrap()
            .file_type()
            .is_symlink()
    );
    assert_eq!(
        Path::new(&registered_at(&elsewhere)),
        elsewhere.join(".git")
    );
}

fn finished_session(core: &Arc<Core>, project: &Path, write: impl FnOnce(&Path)) -> Conversation {
    let conversation = core.start(project).unwrap();
    let id = &conversation.id;
    core.activity.finishing.lock().unwrap().insert(id.clone());
    let worktree = core.session_worktree(id, project).unwrap();
    let spec = json!({
        "id": "write", "title": "Write result", "goal": "Write result",
        "kind": "implementation", "change_kind": "code",
        "acceptance_criteria": [{"id": "C1", "text": "The result is written"}]
    });
    let mut task = core.store.add_plan(id, &[spec]).unwrap().remove(0);
    task.status = status::APPROVED.into();
    task.report = Some("Wrote the result.".into());
    core.store.update_task(&task).unwrap();
    core.store.test_completion(&task, "Wrote the result.");
    let scope = core.store.create_scope(id, "Write result").unwrap();
    core.store
        .bind_plan_scope(id, &task.plan_id, &scope.id)
        .unwrap();
    write(&worktree);
    let binding = core.final_audit_binding(id, &task.plan_id).unwrap();
    core.store
        .append_event(
            id,
            None,
            Some(&task.plan_id),
            "audit",
            &json!({"plan": task.plan_id, "approved": true, "findings": [], "binding": binding}),
        )
        .unwrap();
    let report: Message = core
        .store
        .add_message(id, RUNTIME, "## Independent audit\nApproved")
        .unwrap();
    let turn = core
        .store
        .start_turn(id, ORCHESTRATOR, "fixture", report.seq, Some(&task.plan_id))
        .unwrap();
    core.store
        .finish_turn(&turn.id, TurnStatus::Done, None)
        .unwrap();
    core.store
        .add_message(id, ORCHESTRATOR, "audit status: complete")
        .unwrap();
    core.store
        .db()
        .execute(
            "UPDATE session_workflow SET phase='implementation' WHERE conversation_id=?1",
            [id],
        )
        .unwrap();
    conversation
}

fn result_file(name: &str) -> impl FnOnce(&Path) {
    move |worktree| fs::write(worktree.join(name), name).unwrap()
}

fn events_of(core: &Core, conversation: &Conversation, kind: &str) -> Vec<Value> {
    core.store
        .events_since(&conversation.id, 0, 1000)
        .unwrap()
        .into_iter()
        .filter(|event| event.kind == kind)
        .map(|event| serde_json::to_value(event).unwrap())
        .collect()
}

fn finish(core: &Arc<Core>, conversation: &Conversation) {
    let id = &conversation.id;
    core.activity.finishing.lock().unwrap().remove(id);
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        core.finish_idle_sessions();
        let events = core.store.events_since(id, 0, 1000).unwrap();
        if events.iter().any(|event| event.kind == "session_completed") {
            return;
        }
        assert!(Instant::now() < deadline, "{events:?}");
        thread::sleep(Duration::from_millis(20));
    }
}

fn merge(core: &Arc<Core>, conversation: &Conversation) -> Value {
    let messages = core.store.messages_after(&conversation.id, 0).unwrap();
    let read = messages.last().map_or(0, |message| message.seq);
    let turn = core
        .store
        .start_turn(&conversation.id, ORCHESTRATOR, "fixture", read, None)
        .unwrap();
    let result = core
        .agent_tool(
            &conversation.id,
            ORCHESTRATOR,
            &turn.id,
            "merge_session_with_main",
            &json!({"turn": turn.id}),
        )
        .unwrap();
    core.store
        .finish_turn(&turn.id, TurnStatus::Done, None)
        .unwrap();
    result
}

#[test]
fn a_pending_repair_outlasts_startup_cleanup_and_other_sessions() {
    let mut fixture = Fixture::new(1);
    let stuck = dirty_checkout(&fixture, "worktrees", "stuck");
    let before = work(&stuck);
    rename_state(&mut fixture);
    let stuck = fixture.worktree("stuck");
    refuse_repair(&stuck, true);
    let metadata = admin(&stuck);

    let core = Core::open(&fixture.state, config()).unwrap();

    let shown = notices(&core, &fixture.conversation);
    let notice = shown
        .iter()
        .find(|text| text.contains("still needs its Git link repaired"))
        .unwrap();
    assert!(notice.contains(stuck.to_str().unwrap()), "{notice}");
    assert!(notice.contains("Permission denied"), "{notice}");
    let kept = || {
        assert_eq!(pending(&fixture), [stuck.to_str().unwrap()]);
        assert!(metadata.join("index").exists(), "the index was pruned");
    };
    kept();
    let first = finished_session(&core, &fixture.project, result_file("first"));
    finish(&core, &first);
    kept();
    let second = finished_session(&core, &fixture.project, result_file("second"));
    finish(&core, &second);
    kept();
    for session in [&first, &second] {
        let result = merge(&core, session);
        assert_eq!(result["status"], "succeeded", "{result}");
        kept();
    }
    drop(core);

    refuse_repair(&stuck, false);
    let core = Core::open(&fixture.state, config()).unwrap();

    assert!(pending(&fixture).is_empty());
    assert_checkout(&stuck, &before);
    drop(core);
}

#[test]
fn an_unavailable_repository_blocks_pruning_until_it_returns_or_the_checkout_goes() {
    for restore in [true, false] {
        let mut fixture = Fixture::new(1);
        let stuck = dirty_checkout(&fixture, "worktrees", "stuck");
        let before = work(&stuck);
        let other = fixture.root.join("other");
        git::ok(
            &fixture.root,
            &[
                "clone",
                "--quiet",
                fixture.project.to_str().unwrap(),
                "other",
            ],
        )
        .unwrap();
        let gone = fixture.root.join("gone");
        git::add_worktree(&other, &gone, "gone", &fixture.commit).unwrap();
        fs::remove_dir_all(&gone).unwrap();
        rename_state(&mut fixture);
        let stuck = fixture.worktree("stuck");
        let repository = fixture.project.join(".git");
        let away = fixture.root.join("away");
        fs::rename(&repository, &away).unwrap();
        let prunes = |fixture: &Fixture| {
            let store = fixture.store();
            prune_worktrees(&store, &other).unwrap();
            !git::is_registered_worktree(&other, &gone).unwrap()
        };

        let reports = fixture.migrate();

        let notice = &reports
            .iter()
            .find(|report| report.text.contains("still needs its Git link repaired"))
            .unwrap()
            .text;
        for expected in [
            stuck.to_str().unwrap(),
            "restore its repository",
            "or remove",
            "antislop never removes it",
        ] {
            assert!(notice.contains(expected), "{notice}");
        }
        assert_eq!(pending(&fixture), [stuck.to_str().unwrap()]);
        assert!(!prunes(&fixture), "an unknown repository blocks pruning");

        if restore {
            fs::rename(&away, &repository).unwrap();
            fixture.migrate();
            assert_checkout(&stuck, &before);
        } else {
            fs::remove_dir_all(&stuck).unwrap();
            fixture.migrate();
        }
        assert!(pending(&fixture).is_empty());
        assert!(prunes(&fixture));
    }
}

#[test]
fn a_pending_merge_checkout_is_reported_and_left_alone() {
    let mut fixture = Fixture::new(1);
    let core = Core::open(&fixture.state, config()).unwrap();
    let done = finished_session(&core, &fixture.project, result_file("done"));
    finish(&core, &done);
    drop(core);
    let session = compact(&done.id);
    dirty_checkout(&fixture, "session-merges", &session);
    rename_state(&mut fixture);
    let scratch = fixture.state.join("session-merges").join(&session);
    refuse_repair(&scratch, true);
    let before = work(&scratch);
    let core = Core::open(&fixture.state, config()).unwrap();

    let result = merge(&core, &done);

    assert_eq!(result["status"], "failed", "{result}");
    let details = result["details"].as_str().unwrap();
    assert!(details.contains(scratch.to_str().unwrap()), "{details}");
    assert!(details.contains("waits for its Git link"), "{details}");
    assert_eq!(work(&scratch), before);
}

fn session_branch(fixture: &Fixture, session: &Conversation) -> String {
    let record = fixture
        .state
        .join("session-branches")
        .join(compact(&session.id));
    let record: Value = serde_json::from_slice(&fs::read(record).unwrap()).unwrap();
    record["branch"].as_str().unwrap().to_owned()
}

fn pending_session_checkout(audited: bool) -> (Fixture, Conversation, PathBuf) {
    let mut fixture = Fixture::new(1);
    let core = Core::open(&fixture.state, config()).unwrap();
    let session = finished_session(&core, &fixture.project, |worktree| {
        if audited {
            Fixture::dirty(worktree);
        }
    });
    drop(core);
    let relative = Path::new("session-worktrees").join(compact(&session.id));
    if !audited {
        Fixture::dirty(&fixture.state.join(&relative));
    }
    rename_state(&mut fixture);
    let checkout = fixture.state.join(relative);
    refuse_repair(&checkout, true);
    (fixture, session, checkout)
}

#[test]
fn a_pending_session_checkout_holds_back_its_session_until_repaired() {
    NO_REAPER.set(true);
    let (fixture, session, checkout) = pending_session_checkout(true);
    let id = &session.id;
    let branch = session_branch(&fixture, &session);
    let tip = || git::ok(&fixture.project, &["rev-parse", &branch]).unwrap();
    let (before, former_tip) = (work(&checkout), tip());
    let core = Core::open(&fixture.state, config()).unwrap();
    core.activity.finishing.lock().unwrap().remove(id);
    let untouched = || {
        assert_eq!(
            (work(&checkout), tip()),
            (before.clone(), former_tip.clone())
        );
        for kind in ["session_finalizing", "session_completed"] {
            assert!(events_of(&core, &session, kind).is_empty(), "{kind}");
        }
    };
    let actionable = |text: &str| {
        for expected in [
            checkout.to_str().unwrap(),
            "restore its repository",
            "or remove",
            "restart antislop",
        ] {
            assert!(text.contains(expected), "{expected}: {text}");
        }
    };
    assert!(!core.frontend_idle(id, u64::MAX).unwrap(), "no notice yet");

    core.finish_idle_sessions();
    core.finish_idle_sessions();

    let notices = events_of(&core, &session, "session_cleanup_pending");
    assert_eq!(notices.len(), 1, "{notices:?}");
    actionable(notices[0]["payload"]["text"].as_str().unwrap());
    untouched();
    let seq = notices[0]["seq"].as_u64().unwrap();
    assert!(!core.frontend_idle(id, seq - 1).unwrap(), "not yet printed");
    assert!(core.frontend_idle(id, seq).unwrap());
    assert!(core.is_idle(id), "the daemon can stop while it waits");
    core.store
        .append_event(
            id,
            None,
            None,
            "workflow",
            &json!({"phase":"implementation"}),
        )
        .unwrap();
    assert!(!core.frontend_idle(id, u64::MAX).unwrap(), "a new goal");
    core.finish_idle_sessions();
    let notices = events_of(&core, &session, "session_cleanup_pending");
    assert_eq!(notices.len(), 2, "{notices:?}");

    let result = merge(&core, &session);

    assert_eq!(result["status"], "failed", "{result}");
    actionable(result["details"].as_str().unwrap());
    untouched();
    drop(core);

    refuse_repair(&checkout, false);
    let core = Core::open(&fixture.state, config()).unwrap();
    finish(&core, &session);

    for (file, contents) in [
        ("staged", "staged"),
        ("data", "unstaged"),
        ("untracked", "untracked"),
    ] {
        let committed = git::ok(&fixture.project, &["show", &format!("{branch}:{file}")]);
        assert_eq!(committed.unwrap(), contents);
    }
    assert!(!checkout.exists());
}

#[test]
fn a_removed_session_checkout_completes_only_what_was_audited() {
    NO_REAPER.set(true);
    for audited in [false, true] {
        let (fixture, session, checkout) = pending_session_checkout(audited);
        let branch = session_branch(&fixture, &session);
        let tip = || git::ok(&fixture.project, &["rev-parse", &branch]).unwrap();
        let former_tip = tip();
        drop(Core::open(&fixture.state, config()).unwrap());
        fs::remove_dir_all(&checkout).unwrap();

        let core = Core::open(&fixture.state, config()).unwrap();

        assert!(pending(&fixture).is_empty());
        if audited {
            core.activity.finishing.lock().unwrap().remove(&session.id);
            core.finish_idle_sessions();
            assert!(events_of(&core, &session, "session_completed").is_empty());
            let notices = events_of(&core, &session, "session_cleanup_pending");
            let notice = notices.last().unwrap()["payload"]["text"].as_str().unwrap();
            assert!(
                notice.contains("final audit no longer matches the current result"),
                "{notice}"
            );
            assert_eq!(
                core.session_worktree(&session.id, &fixture.project)
                    .unwrap(),
                checkout
            );
            assert_eq!(git::worktree_branch(&checkout).unwrap(), branch);
        } else {
            finish(&core, &session);
        }
        assert_eq!(tip(), former_tip);
    }
}

#[test]
fn a_pending_task_checkout_is_kept_while_its_session_finishes() {
    let mut fixture = Fixture::new(1);
    let core = Core::open(&fixture.state, config()).unwrap();
    let session = finished_session(&core, &fixture.project, result_file("result"));
    let task = core.store.latest_plan(&session.id).unwrap().remove(0);
    let writer = worktree_path(&core.state, &task).unwrap();
    let writer_branch = branch(&task).unwrap();
    git::add_worktree(&fixture.project, &writer, &writer_branch, &fixture.commit).unwrap();
    let view_name = "view";
    let identity = CheckoutIdentity::view(&task.id, "review", 0, 1);
    runtime_names::register(
        &core.store,
        &NameRequest::new(Namespace::Checkout, &identity, Some("review")),
        view_name,
        true,
    )
    .unwrap();
    let view = core.state.join("worktrees").join(view_name);
    let view_branch = format!("antislop/{view_name}");
    git::add_worktree(&fixture.project, &view, &view_branch, &fixture.commit).unwrap();
    drop(core);
    let relative =
        [writer, view].map(|path| path.strip_prefix(&fixture.state).unwrap().to_path_buf());
    rename_state(&mut fixture);
    let checkouts = relative.map(|relative| fixture.state.join(relative));
    for checkout in &checkouts {
        refuse_repair(checkout, true);
    }
    let kept = || {
        let histories = git::view_history_commits(&fixture.project).unwrap();
        assert!(
            !histories.contains_key(&git::view_snapshot_ref(&checkouts[1])),
            "cleanup started to release the view"
        );
        assert_eq!(pending(&fixture).len(), 2);
        for checkout in &checkouts {
            assert!(admin(checkout).join("index").exists(), "it was pruned");
        }
        for branch in [&writer_branch, &view_branch] {
            assert!(git::branch_exists(&fixture.project, branch).unwrap());
        }
    };

    let core = Core::open(&fixture.state, config()).unwrap();
    kept();
    release_settled_views(&core.store, &core.state).unwrap();
    finish(&core, &session);
    kept();
    core.queue_worktree_cleanup(&task.id);
    core.drain_worktree_cleanup();
    kept();
}

#[test]
fn runtime_git_never_prunes_worktrees_while_collecting_garbage() {
    let fixture = Fixture::new(1);
    let moved = fixture.root.join("moved");
    git::add_worktree(&fixture.project, &moved, "moved", &fixture.commit).unwrap();
    let metadata = admin(&moved);
    fs::remove_dir_all(&moved).unwrap();
    let long_ago = UNIX_EPOCH + Duration::from_secs(1);
    for entry in fs::read_dir(&metadata).unwrap() {
        let path = entry.unwrap().path();
        if path.is_file() {
            let file = fs::File::options().write(true).open(path).unwrap();
            file.set_modified(long_ago).unwrap();
        }
    }

    git::ok(&fixture.project, &["-c", "gc.auto=1", "gc", "--quiet"]).unwrap();

    assert!(metadata.join("index").exists(), "the index was pruned");
}

#[test]
fn an_unreadable_git_link_keeps_its_checkout_pending() {
    let mut fixture = Fixture::new(1);
    let locked = dirty_checkout(&fixture, "worktrees", "locked");
    let before = work(&locked);
    rename_state(&mut fixture);
    let locked = fixture.worktree("locked");
    let link = |mode| {
        fs::set_permissions(locked.join(".git"), fs::Permissions::from_mode(mode)).unwrap();
    };
    link(0o000);

    fixture.migrate();

    assert_eq!(pending(&fixture), [locked.to_str().unwrap()]);
    link(0o644);
    fixture.migrate();
    assert!(pending(&fixture).is_empty());
    assert_eq!(work(&locked), before);
}

#[test]
fn view_histories_wait_for_a_repository_git_cannot_read() {
    let mut fixture = Fixture::new(1);
    let view = fixture.view_name();
    git::keep_view_history(&fixture.project, &fixture.worktree(&view), &fixture.commit).unwrap();
    fixture.removed_view();
    let deleted = fixture.root.join("deleted/project");
    fixture
        .store()
        .create_conversation(deleted.to_str().unwrap())
        .unwrap();
    rename_state(&mut fixture);
    let config = fixture.project.join(".git/config");
    let readable = fs::read(&config).unwrap();
    fs::write(&config, "[broken").unwrap();

    let reports = fixture.migrate();

    let expected = format!(
        "the view histories of {} could not be copied",
        fixture.project.display()
    );
    assert!(
        reports.iter().any(|report| report.text.contains(&expected)),
        "{reports:?}"
    );
    assert!(fixture.state.join(RENAMED_FROM).exists());
    fs::write(&config, readable).unwrap();
    fixture.migrate();
    assert!(!fixture.state.join(RENAMED_FROM).exists());
    assert_eq!(fixture.view_history(&view), Some(fixture.commit.clone()));
}
