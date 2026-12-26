mod relocation;
mod scratch_names;
mod sessions;

use super::*;
use crate::config::Config;
use crate::lean::core::task::runtime;
use crate::lean::names;
use crate::lean::store::runtime_moves::rewrite_stored_paths;
use crate::lean::store::{RunContext, TurnStatus};
use rusqlite::params;
use serde_json::Value;
use std::cmp::Reverse;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::symlink;
use tempfile::TempDir;

fn config() -> Config {
    Config::from_toml(include_str!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/examples/antislop.toml"
    )))
    .unwrap()
}

const AMPLE: Budget = Budget {
    limit: Duration::from_secs(600),
    stop_after: None,
};

fn stop_after(steps: usize) -> Budget {
    Budget {
        stop_after: Some(steps),
        ..AMPLE
    }
}

const NO_TIME: Budget = Budget {
    limit: Duration::ZERO,
    stop_after: None,
};

#[derive(Clone, Debug)]
struct Row {
    namespace: String,
    identity: String,
    name: String,
    target: Option<String>,
    legacy: Option<String>,
    detail: Option<String>,
}

struct Fixture {
    _directory: TempDir,
    root: PathBuf,
    project: PathBuf,
    state: PathBuf,
    commit: String,
    conversation: String,
    plan: String,
    tasks: Vec<String>,
}

impl Fixture {
    fn new(tasks: usize) -> Self {
        let directory = tempfile::tempdir().unwrap();
        let root = directory.path().canonicalize().unwrap();
        let project = root.join("project");
        let state = root.join("state");
        fs::create_dir_all(&project).unwrap();
        daemon::private_directory(&state).unwrap();
        git::ok(&project, &["init", "--quiet", "-b", "main"]).unwrap();
        fs::write(project.join("data"), "original").unwrap();
        let commit = git::commit_all(&project, git::CommitPurpose::TestFixture).unwrap();
        let store = Store::open(&state.join("core.db")).unwrap();
        let conversation = store
            .create_conversation(project.to_str().unwrap())
            .unwrap()
            .id;
        let specs: Vec<Value> = (1..=tasks)
            .map(|number| {
                let depends: &[&str] = if number == 2 { &["t1"] } else { &[] };
                json!({
                    "id": format!("t{number}"), "title": "Task",
                    "checkout_name": format!("work-{number}"), "depends_on": depends,
                    "acceptance_criteria": [{"id": "C1", "text": "Verified"}],
                    "goal": "Report", "kind": "analysis", "change_kind": "none"
                })
            })
            .collect();
        let tasks = store.add_plan(&conversation, &specs).unwrap();
        Self {
            _directory: directory,
            plan: tasks[0].plan_id.clone(),
            tasks: tasks.into_iter().map(|task| task.id).collect(),
            root,
            project,
            state,
            commit,
            conversation,
        }
    }

    fn store(&self) -> Store {
        Store::open(&self.state.join("core.db")).unwrap()
    }

    fn worktree(&self, name: &str) -> PathBuf {
        self.state.join("worktrees").join(name)
    }

    fn add_checkout(&self, directory: &str, branch: &str) -> PathBuf {
        let path = self.worktree(directory);
        git::add_worktree(&self.project, &path, branch, &self.commit).unwrap();
        path
    }

    fn dirty(path: &Path) {
        fs::write(path.join("staged"), "staged").unwrap();
        git::ok(path, &["add", "staged"]).unwrap();
        fs::write(path.join("data"), "unstaged").unwrap();
        fs::write(path.join("untracked"), "untracked").unwrap();
    }

    fn long_name(&self, task: usize) -> String {
        format!("work-{}-{}", task + 1, hash(self.tasks[task].as_bytes()))
    }

    fn legacy_writer(&self, task: usize, name: &str) -> PathBuf {
        let identity = CheckoutIdentity::task(&self.plan, &self.tasks[task]);
        self.store()
            .db()
            .execute(
                "UPDATE runtime_names SET target=name,name=?2
                 WHERE namespace='checkout' AND identity=?1",
                params![identity, name],
            )
            .unwrap();
        self.add_checkout(name, &format!("antislop/{name}"))
    }

    fn set_integration_branch(&self, task: usize, branch: &str) {
        let store = self.store();
        let mut task = store.task_by_id(&self.tasks[task]).unwrap().unwrap();
        task.feedback = Some(json!({"integration": {"branch": branch}}));
        store.update_task(&task).unwrap();
    }

    fn record_run(&self, cwd: &Path, add_dirs: Vec<PathBuf>, session: Option<String>) -> String {
        let store = self.store();
        let role = format!("worker:{}", self.tasks[0]);
        let turn = store
            .start_turn(&self.conversation, &role, "codex", 0, Some(&self.plan))
            .unwrap();
        store
            .record_run_context(&RunContext {
                turn_id: turn.id.clone(),
                conversation: self.conversation.clone(),
                role,
                provider: "codex".into(),
                profile: "fixture".into(),
                cwd: cwd.to_path_buf(),
                add_dirs,
                provider_thread_id: None,
                provider_session_id: session.clone(),
            })
            .unwrap();
        if let Some(session) = session {
            store.set_session(&turn.id, &session).unwrap();
        }
        store.finish_turn(&turn.id, TurnStatus::Done, None).unwrap();
        turn.id
    }

    fn scenario() -> (Self, String) {
        let fixture = Self::new(2);
        let first = fixture.long_name(0);
        let writer = fixture.legacy_writer(0, &first);
        Self::dirty(&writer);
        fixture.set_integration_branch(0, &format!("antislop/{first}"));
        let scratch = fixture.state.join("task-state").join(&fixture.tasks[0]);
        let root = fixture.state.join("task-state");
        for path in [&root, &scratch, &scratch.join("g0")] {
            daemon::private_directory(path).unwrap();
        }
        fs::write(scratch.join("g0/notes"), "notes").unwrap();
        let turn = fixture.record_run(&writer, vec![scratch.join("g0")], None);
        let second = fixture.tasks[1].clone();
        Self::dirty(&fixture.legacy_writer(1, &second));
        let generation = format!("{second}-g1");
        Self::dirty(&fixture.add_checkout(&generation, &format!("antislop/{generation}")));
        let resume = format!("resume-{}-g1", fixture.tasks[0]);
        fixture.add_checkout(&resume, &format!("antislop/combine-{resume}"));
        fs::create_dir_all(fixture.state.join("plan-bases")).unwrap();
        fs::write(fixture.plan_base(&hash(fixture.plan.as_bytes())), "base").unwrap();
        fixture.removed_view();
        (fixture, turn)
    }

    fn view_name(&self) -> String {
        format!("{}-review-g0-1", self.tasks[0])
    }

    fn removed_view(&self) {
        let name = self.view_name();
        let branch = format!("antislop/{name}");
        let path = self.add_checkout(&name, &branch);
        self.record_run(&path, vec![], None);
        git::remove_clean_view(&self.project, &path, &branch).unwrap();
    }

    fn register_view(&self) {
        runtime_names::register(
            &self.store(),
            &NameRequest::new(
                Namespace::Checkout,
                &CheckoutIdentity::view(&self.tasks[0], "review", 0, 1),
                Some("review"),
            ),
            &self.view_name(),
            true,
        )
        .unwrap();
    }

    fn view_history(&self, name: &str) -> Option<String> {
        let reference = git::view_snapshot_ref(&self.worktree(name));
        git::view_history_commits(&self.project)
            .unwrap()
            .remove(&reference)
    }

    fn plan_base(&self, name: &str) -> PathBuf {
        self.state.join("plan-bases").join(name)
    }

    fn run(&self, budget: Budget) -> Result<Vec<Report>> {
        run(&self.store(), &self.state, budget)
    }

    fn migrate(&self) -> Vec<Report> {
        self.run(AMPLE).unwrap()
    }

    fn rows(&self) -> Vec<Row> {
        let store = self.store();
        let db = store.db();
        let mut statement = db
            .prepare(
                "SELECT namespace,identity,name,target,legacy,detail FROM runtime_names
                 WHERE namespace<>'session' ORDER BY identity",
            )
            .unwrap();
        statement
            .query_map([], |row| {
                Ok(Row {
                    namespace: row.get(0)?,
                    identity: row.get(1)?,
                    name: row.get(2)?,
                    target: row.get(3)?,
                    legacy: row.get(4)?,
                    detail: row.get(5)?,
                })
            })
            .unwrap()
            .collect::<std::result::Result<_, _>>()
            .unwrap()
    }

    fn row(&self, task: usize) -> Row {
        let identity = CheckoutIdentity::task(&self.plan, &self.tasks[task]);
        self.rows()
            .into_iter()
            .find(|row| row.identity == identity)
            .unwrap()
    }

    fn lines(&self, query: &str) -> Vec<String> {
        let store = self.store();
        let db = store.db();
        let mut statement = db.prepare(query).unwrap();
        statement
            .query_map([], |row| row.get(0))
            .unwrap()
            .collect::<std::result::Result<_, _>>()
            .unwrap()
    }

    fn files(directory: &Path) -> Vec<String> {
        fs::read_dir(directory)
            .map(|entries| {
                entries
                    .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
                    .collect()
            })
            .unwrap_or_default()
    }

    fn statuses(&self) -> BTreeMap<String, String> {
        self.rows()
            .into_iter()
            .filter(|row| row.namespace == "checkout" && self.worktree(&row.name).is_dir())
            .map(|row| {
                let status =
                    git::ok(&self.worktree(&row.name), &["status", "--porcelain"]).unwrap();
                (row.identity, status)
            })
            .collect()
    }

    fn snapshot(&self) -> BTreeSet<String> {
        let mut replace = vec![
            (self.plan.clone(), "<plan>".to_owned()),
            (self.commit.clone(), "<commit>".to_owned()),
            (
                self.root.to_string_lossy().into_owned(),
                "<root>".to_owned(),
            ),
        ];
        for (number, task) in self.tasks.iter().enumerate() {
            replace.push((task.clone(), format!("<task{number}>")));
        }
        for turn in self.lines("SELECT id FROM turns") {
            replace.push((turn, "<turn>".to_owned()));
        }
        let apply = |replace: &[(String, String)], line: &str| {
            replace.iter().fold(line.to_owned(), |line, (from, to)| {
                line.replace(from.as_str(), to)
            })
        };
        let rows = self.rows();
        let mut names = Vec::new();
        for row in &rows {
            let key = apply(&replace, &row.identity);
            names.push((row.name.clone(), format!("<name {key}>")));
            for (name, kind) in [(&row.target, "target"), (&row.legacy, "legacy")] {
                if let Some(name) = name {
                    names.push((name.clone(), format!("<{kind} {key}>")));
                }
            }
        }
        for (name, placeholder) in &names {
            replace.push((
                git::view_snapshot_ref(&self.worktree(name)),
                format!("<history of {placeholder}>"),
            ));
        }
        replace.extend(names);
        replace.sort_by_key(|(from, _)| Reverse(from.len()));

        let mut lines: Vec<String> = rows.iter().map(|row| format!("{row:?}")).collect();
        lines.extend(self.lines(
            "SELECT 'context '||cwd||' '||add_dirs FROM run_contexts
             UNION ALL SELECT 'moved '||turn_id||' '||former_cwd FROM moved_contexts
             UNION ALL SELECT 'move '||former||' '||current||' '||done FROM runtime_moves
             UNION ALL SELECT 'feedback '||feedback FROM tasks WHERE feedback IS NOT NULL",
        ));
        for directory in ["worktrees", "task-state", "plan-bases"] {
            for name in Self::files(&self.state.join(directory)) {
                lines.push(format!("{directory}/{name}"));
            }
        }
        for name in Self::files(&self.state.join("worktrees")) {
            let path = self.worktree(&name);
            let status = git::ok(&path, &["status", "--porcelain"]).unwrap();
            let branch = git::worktree_branch(&path).unwrap();
            lines.push(format!("checkout {name} {branch} {status}"));
        }
        let branches = git::ok(
            &self.project,
            &[
                "for-each-ref",
                "--format=%(refname) %(objectname)",
                "refs/heads/",
                "refs/antislop/view-history/",
            ],
        )
        .unwrap();
        lines.extend(branches.lines().map(str::to_owned));
        lines.iter().map(|line| apply(&replace, line)).collect()
    }
}

#[test]
fn legacy_checkouts_move_to_compact_names_with_their_work() {
    let (fixture, turn) = Fixture::scenario();
    let store = fixture.store();
    runtime_names::register(
        &store,
        &NameRequest::new(
            Namespace::Checkout,
            &CheckoutIdentity::writer(&fixture.tasks[1], 1),
            Some("work-2"),
        ),
        &format!("{}-g1", fixture.tasks[1]),
        true,
    )
    .unwrap();
    let before = fixture.statuses();
    assert_eq!(before.len(), 3);

    let reports = fixture.migrate();
    assert!(reports.is_empty(), "{reports:?}");

    let rows = fixture.rows();
    assert_eq!(rows.len(), 6);
    for row in &rows {
        assert!(row.target.is_none() && row.detail.is_none(), "{row:?}");
        assert!(row.legacy.as_ref().unwrap().len() > row.name.len());
    }
    let after = fixture.statuses();
    assert_eq!(after.len(), 4);
    for (identity, status) in &before {
        assert_eq!(&after[identity], status);
        assert!(status.contains("A  staged") && status.contains("?? untracked"));
    }
    let view = rows
        .iter()
        .find(|row| row.legacy.as_ref() == Some(&fixture.view_name()))
        .unwrap();
    for name in [&view.name, &fixture.view_name()] {
        assert_eq!(
            fixture.view_history(name).as_ref(),
            Some(&fixture.commit),
            "{name}"
        );
    }
    let names: BTreeSet<String> = rows
        .iter()
        .filter(|row| row.namespace == "checkout" && row.identity != view.identity)
        .map(|row| row.name.clone())
        .collect();
    assert_eq!(
        Fixture::files(&fixture.state.join("worktrees"))
            .into_iter()
            .collect::<BTreeSet<_>>(),
        names
    );
    let branches = git::branches(&fixture.project, "antislop/").unwrap();
    assert_eq!(branches.len(), 4);
    for branch in &branches {
        let name = branch.strip_prefix("antislop/").unwrap();
        assert!(names.contains(name.strip_prefix("combine-").unwrap_or(name)));
        assert_eq!(
            git::ok(&fixture.project, &["rev-parse", branch]).unwrap(),
            fixture.commit
        );
    }

    let first = fixture.row(0);
    let writer = fixture.worktree(&first.name);
    let scratch = fixture.state.join("task-state").join(&first.name);
    assert!(scratch.join("g0/notes").exists());
    assert!(fixture.plan_base(&rows_of(&rows, "plan").name).exists());
    let context = fixture
        .store()
        .run_context(&fixture.conversation, &turn)
        .unwrap()
        .unwrap();
    assert_eq!(context.cwd, writer);
    assert_eq!(context.add_dirs, [scratch.join("g0")]);
    let former = fixture.worktree(first.legacy.as_ref().unwrap());
    assert_eq!(
        fixture.store().turn_moved_from(&turn).unwrap().as_deref(),
        former.to_str()
    );
    let task = fixture
        .store()
        .task_by_id(&fixture.tasks[0])
        .unwrap()
        .unwrap();
    assert_eq!(task.checkout, first.name);
    assert_eq!(
        task.feedback.unwrap()["integration"]["branch"],
        format!("antislop/{}", first.name)
    );
    assert_eq!(
        fixture.lines("SELECT DISTINCT CAST(done AS TEXT) FROM runtime_moves"),
        ["1"]
    );

    let core = Core::open(&fixture.state, config()).unwrap();
    let sourced = |task: usize| {
        let task = core
            .store
            .task_by_id(&fixture.tasks[task])
            .unwrap()
            .unwrap();
        runtime::sources(&core, &task).unwrap()
    };
    let sources = sourced(1);
    assert_eq!(sources[0]["directory"], json!(scratch));
    assert_eq!(
        sources[0]["former_directory"],
        json!(fixture.state.join("task-state").join(&fixture.tasks[0]))
    );
}

fn rows_of<'a>(rows: &'a [Row], namespace: &str) -> &'a Row {
    rows.iter().find(|row| row.namespace == namespace).unwrap()
}

#[test]
fn every_interruption_point_resumes() {
    let (reference, _) = Fixture::scenario();
    reference.register_view();
    assert!(reference.migrate().is_empty());
    let expected = reference.snapshot();
    let mut stops = 0;
    let mut stopped_after_view_history = false;
    loop {
        let (fixture, _) = Fixture::scenario();
        fixture.register_view();
        let interrupted = fixture.run(stop_after(stops + 1));
        if interrupted.is_ok() {
            break;
        }
        stops += 1;
        stopped_after_view_history |= fixture.rows().iter().any(|row| {
            row.name == fixture.view_name()
                && fixture.view_history(row.target.as_ref().unwrap()).is_some()
        });
        assert!(fixture.migrate().is_empty(), "stopped after step {stops}");
        assert_eq!(fixture.snapshot(), expected, "stopped after step {stops}");
        assert!(fixture.migrate().is_empty());
        assert_eq!(fixture.snapshot(), expected, "a further run changed state");
    }
    assert!(stops >= 17, "only {stops} steps were interrupted");
    assert!(stopped_after_view_history);
}

struct Unsafe {
    reason: &'static str,
    cause: fn(&Fixture, &str),
    remove: fn(&Fixture, &str),
}

fn at(fixture: &Fixture, name: &str, args: &[&str]) {
    git::ok(&fixture.worktree(name), args).unwrap();
}

fn in_project(fixture: &Fixture, args: &[&str]) {
    git::ok(&fixture.project, args).unwrap();
}

fn target_of(fixture: &Fixture, name: &str) -> String {
    fixture
        .rows()
        .into_iter()
        .find(|row| row.name == name)
        .unwrap()
        .target
        .unwrap()
}

const UNSAFE: &[Unsafe] = &[
    Unsafe {
        reason: "locked",
        cause: |f, name| in_project(f, &["worktree", "lock", f.worktree(name).to_str().unwrap()]),
        remove: |f, name| {
            in_project(
                f,
                &["worktree", "unlock", f.worktree(name).to_str().unwrap()],
            )
        },
    },
    Unsafe {
        reason: "detached HEAD",
        cause: |f, name| at(f, name, &["checkout", "--quiet", "--detach"]),
        remove: |f, name| {
            at(
                f,
                name,
                &["checkout", "--quiet", &format!("antislop/{name}")],
            )
        },
    },
    Unsafe {
        reason: "is on branch elsewhere",
        cause: |f, name| at(f, name, &["checkout", "--quiet", "-b", "elsewhere"]),
        remove: |f, name| {
            at(
                f,
                name,
                &["checkout", "--quiet", &format!("antislop/{name}")],
            )
        },
    },
    Unsafe {
        reason: "is missing",
        cause: |f, name| {
            in_project(
                f,
                &["update-ref", "-d", &format!("refs/heads/antislop/{name}")],
            )
        },
        remove: |f, name| {
            in_project(
                f,
                &[
                    "update-ref",
                    &format!("refs/heads/antislop/{name}"),
                    &f.commit,
                ],
            )
        },
    },
    Unsafe {
        reason: "is a symlink",
        cause: |f, name| {
            let moved = f.root.join("elsewhere");
            fs::rename(f.worktree(name), &moved).unwrap();
            symlink(moved, f.worktree(name)).unwrap();
        },
        remove: |f, name| {
            fs::remove_file(f.worktree(name)).unwrap();
            fs::rename(f.root.join("elsewhere"), f.worktree(name)).unwrap();
        },
    },
    Unsafe {
        reason: "belongs to another repository",
        cause: |f, name| {
            let path = f.worktree(name);
            in_project(
                f,
                &["worktree", "remove", "--force", path.to_str().unwrap()],
            );
            let foreign = f.root.join("foreign");
            fs::create_dir(&foreign).unwrap();
            git::ok(&foreign, &["init", "--quiet", "-b", "main"]).unwrap();
            fs::write(foreign.join("data"), "foreign").unwrap();
            let commit = git::commit_all(&foreign, git::CommitPurpose::TestFixture).unwrap();
            git::add_worktree(&foreign, &path, &format!("antislop/{name}"), &commit).unwrap();
        },
        remove: |f, name| {
            let path = f.worktree(name);
            git::ok(
                &f.root.join("foreign"),
                &["worktree", "remove", path.to_str().unwrap()],
            )
            .unwrap();
            f.add_checkout(name, &format!("antislop/{name}"));
        },
    },
    Unsafe {
        reason: "is occupied",
        cause: |f, name| fs::create_dir(f.worktree(&target_of(f, name))).unwrap(),
        remove: |f, name| fs::remove_dir(f.worktree(&target_of(f, name))).unwrap(),
    },
    Unsafe {
        reason: "git branch -m",
        cause: |f, name| {
            let nested = format!("antislop/{}/nested", target_of(f, name));
            in_project(f, &["branch", &nested]);
        },
        remove: |f, name| {
            let nested = format!("antislop/{}/nested", target_of(f, name));
            in_project(f, &["branch", "-D", &nested]);
        },
    },
];

#[test]
fn unsafe_checkouts_keep_their_name_and_report_why() {
    for case in UNSAFE {
        let fixture = Fixture::new(2);
        let name = fixture.long_name(0);
        Fixture::dirty(&fixture.legacy_writer(0, &name));
        let other = fixture.long_name(1);
        fixture.legacy_writer(1, &other);
        (case.cause)(&fixture, &name);
        let target = target_of(&fixture, &name);

        let reports = fixture.migrate();

        let reason = case.reason;
        assert_eq!(reports.len(), 1, "{reason}: {reports:?}");
        assert_eq!(
            reports[0].conversation.as_deref(),
            Some(fixture.conversation.as_str())
        );
        assert!(reports[0].text.contains(reason), "{}", reports[0].text);
        assert!(reports[0].text.contains(&name));
        let row = fixture.row(0);
        assert_eq!((&row.name, &row.target), (&name, &Some(target.clone())));
        assert!(row.detail.unwrap().contains(reason));
        assert!(present(&fixture.worktree(&name)).unwrap(), "{reason}");
        let branches = git::branches(&fixture.project, "antislop/").unwrap();
        assert!(
            !branches.contains(&format!("antislop/{target}")),
            "{reason}"
        );
        assert_eq!(
            branches.contains(&format!("antislop/{name}")),
            reason != "is missing",
            "{reason}"
        );
        assert!(fixture.row(1).target.is_none(), "{reason}");

        (case.remove)(&fixture, &name);
        let reports = fixture.migrate();
        assert!(reports.is_empty(), "{reason}: {reports:?}");
        let row = fixture.row(0);
        assert_eq!(row.name, target);
        assert_eq!(
            git::worktree_branch(&fixture.worktree(&target)).unwrap(),
            format!("antislop/{target}")
        );
    }
}

#[test]
fn a_report_reaches_the_owning_conversation() {
    let fixture = Fixture::new(1);
    let name = fixture.long_name(0);
    fixture.legacy_writer(0, &name);
    in_project(
        &fixture,
        &[
            "worktree",
            "lock",
            fixture.worktree(&name).to_str().unwrap(),
        ],
    );

    let core = Core::open(&fixture.state, config()).unwrap();

    let events = core
        .store
        .events_since(&fixture.conversation, 0, 100)
        .unwrap();
    assert!(
        events.iter().any(|event| event.kind == "notice"
            && event.payload["text"].as_str().unwrap().contains(&name)),
        "{events:?}"
    );
    let task = core.store.task_by_id(&fixture.tasks[0]).unwrap().unwrap();
    assert_eq!(task.checkout, name);
}

#[test]
fn a_target_branch_is_widened_only_before_the_first_step() {
    let fixture = Fixture::new(1);
    let name = fixture.long_name(0);
    fixture.legacy_writer(0, &name);
    let planned = target_of(&fixture, &name);
    in_project(&fixture, &["branch", &format!("antislop/{planned}")]);

    assert!(fixture.migrate().is_empty());

    let row = fixture.row(0);
    assert_eq!(row.name.len(), planned.len() + 4);
    assert_eq!(row.legacy.as_ref(), Some(&name));

    let fixture = Fixture::new(1);
    let name = fixture.long_name(0);
    fixture.legacy_writer(0, &name);
    let planned = target_of(&fixture, &name);
    assert!(fixture.run(stop_after(2)).is_err());
    in_project(&fixture, &["branch", &format!("antislop/{name}")]);

    let reports = fixture.migrate();

    assert!(reports[0].text.contains("both"), "{}", reports[0].text);
    assert_eq!(fixture.row(0).target.as_ref(), Some(&planned));
    assert!(fixture.worktree(&planned).is_dir());
    assert_eq!(
        git::branches(&fixture.project, "antislop/").unwrap().len(),
        2
    );
}

#[test]
fn path_rewrite_covers_stored_paths_but_not_siblings() {
    let fixture = Fixture::new(1);
    let former = fixture.root.join("p");
    let sibling = fixture.root.join("p-2");
    let current = fixture.root.join("q");
    let session = |root: &Path| root.join("pi/sessions/s.jsonl");
    let moved = fixture.record_run(
        &former.join("work"),
        vec![former.clone(), sibling.clone()],
        Some(session(&former).to_string_lossy().into_owned()),
    );
    let beside = fixture.record_run(
        &sibling,
        vec![sibling.join("g0")],
        Some(session(&sibling).to_string_lossy().into_owned()),
    );
    let store = fixture.store();

    {
        let mut db = store.db();
        let tx = db.transaction().unwrap();
        rewrite_stored_paths(&tx, &former, &current).unwrap();
        tx.commit().unwrap();
    }

    let context = |turn: &str| {
        store
            .run_context(&fixture.conversation, turn)
            .unwrap()
            .unwrap()
    };
    let rewritten = context(&moved);
    assert_eq!(rewritten.cwd, current.join("work"));
    assert_eq!(rewritten.add_dirs, [current.clone(), sibling.clone()]);
    assert_eq!(
        rewritten.provider_session_id.as_deref(),
        session(&current).to_str()
    );
    assert_eq!(context(&beside).cwd, sibling);
    assert_eq!(context(&beside).add_dirs, [sibling.join("g0")]);
    let sessions = fixture.lines("SELECT session_id FROM turns ORDER BY rowid");
    assert_eq!(
        sessions,
        [session(&current), session(&sibling)].map(|path| path.to_string_lossy().into_owned())
    );
    assert!(store.turn_moved_from(&moved).unwrap().is_some());
    assert!(store.turn_moved_from(&beside).unwrap().is_none());
}

#[test]
fn a_zero_budget_leaves_every_resource_usable_and_counts_what_remains() {
    let (fixture, _) = Fixture::scenario();
    let before = Fixture::files(&fixture.state.join("worktrees"));

    let reports = fixture.run(NO_TIME).unwrap();

    assert_eq!(reports.len(), 1, "{reports:?}");
    assert_eq!(
        reports[0].conversation.as_deref(),
        Some(fixture.conversation.as_str())
    );
    assert!(reports[0].text.starts_with("6 runtime resources remain"));
    assert_eq!(Fixture::files(&fixture.state.join("worktrees")), before);
    for row in fixture.rows() {
        assert!(row.target.is_some() && row.legacy.is_none(), "{row:?}");
    }
    assert_eq!(fixture.statuses().len(), 4);
}

#[test]
fn a_migrated_session_can_be_deleted() {
    let (fixture, turn) = Fixture::scenario();
    assert!(fixture.migrate().is_empty());
    let store = fixture.store();
    assert!(store.turn_moved_from(&turn).unwrap().is_some());
    let reserved = fixture.rows().len();

    store.delete_session(&fixture.conversation).unwrap();

    assert!(
        fixture
            .lines("SELECT turn_id FROM moved_contexts")
            .is_empty()
    );
    assert_eq!(fixture.rows().len(), reserved);

    let (fixture, _) = Fixture::scenario();
    fixture.run(NO_TIME).unwrap();
    fixture
        .store()
        .delete_session(&fixture.conversation)
        .unwrap();
    let reports = fixture.migrate();
    assert_eq!(reports.len(), 1, "{reports:?}");
    assert!(reports[0].conversation.is_none());
    assert!(
        reports[0].text.contains("and 4 other runtime resources"),
        "{}",
        reports[0].text
    );

    let identity = project_identity(&fixture.project).unwrap();
    fixture
        .store()
        .record_project_identity(fixture.project.to_str().unwrap(), &identity)
        .unwrap();
    assert!(fixture.migrate().is_empty());
    assert!(fixture.rows().iter().all(|row| row.target.is_none()));
}

fn link_project(fixture: &Fixture) -> PathBuf {
    let linked = fixture.root.join("linked");
    git::add_worktree(&fixture.project, &linked, "linked", &fixture.commit).unwrap();
    let store = fixture.store();
    store
        .db()
        .execute(
            "UPDATE conversations SET project=?1",
            [linked.to_str().unwrap()],
        )
        .unwrap();
    record_identity(fixture, &linked);
    linked
}

fn record_identity(fixture: &Fixture, project: &Path) {
    let identity = project_identity(project).unwrap();
    fixture
        .store()
        .record_project_identity(project.to_str().unwrap(), &identity)
        .unwrap();
}

fn remove_linked(fixture: &Fixture, linked: &Path) {
    in_project(fixture, &["worktree", "remove", linked.to_str().unwrap()]);
}

#[test]
fn a_removed_linked_project_is_resolved_by_its_recorded_repository() {
    let fixture = Fixture::new(2);
    let linked = link_project(&fixture);
    record_identity(&fixture, &fixture.project);
    let name = fixture.long_name(0);
    Fixture::dirty(&fixture.legacy_writer(0, &name));
    let bare = fixture.long_name(1);
    let identity = CheckoutIdentity::task(&fixture.plan, &fixture.tasks[1]);
    fixture
        .store()
        .db()
        .execute(
            "UPDATE runtime_names SET target=name,name=?2 WHERE identity=?1",
            params![identity, bare],
        )
        .unwrap();
    let before = fixture.statuses();
    remove_linked(&fixture, &linked);

    let reports = fixture.migrate();

    assert!(reports.is_empty(), "{reports:?}");
    assert!(fixture.rows().iter().all(|row| row.target.is_none()));
    assert_eq!(fixture.statuses(), before);
}

#[test]
fn a_project_with_no_readable_repository_is_reported_once() {
    let fixture = Fixture::new(2);
    let linked = link_project(&fixture);
    for task in 0..2 {
        let name = fixture.long_name(task);
        fixture.legacy_writer(task, &name);
    }
    remove_linked(&fixture, &linked);

    let reports = fixture.migrate();

    assert_eq!(reports.len(), 1, "{reports:?}");
    assert_eq!(
        reports[0].conversation.as_deref(),
        Some(fixture.conversation.as_str())
    );
    assert!(reports[0].text.contains("is unavailable"));
    assert!(reports[0].text.contains("and 1 other runtime resources"));
    assert!(fixture.rows().iter().all(|row| row.detail.is_some()));

    record_identity(&fixture, &fixture.project);
    assert!(fixture.migrate().is_empty());
    assert!(fixture.rows().iter().all(|row| row.target.is_none()));
}

#[test]
fn a_symlinked_worktrees_root_is_reported_and_does_not_stop_startup() {
    let fixture = Fixture::new(1);
    let name = fixture.long_name(0);
    fixture.legacy_writer(0, &name);
    let worktrees = fixture.state.join("worktrees");
    let elsewhere = fixture.root.join("elsewhere");
    fs::rename(&worktrees, &elsewhere).unwrap();
    symlink(&elsewhere, &worktrees).unwrap();

    let core = Core::open(&fixture.state, config()).unwrap();

    let events = core
        .store
        .events_since(&fixture.conversation, 0, 100)
        .unwrap();
    assert!(
        events.iter().any(|event| event.kind == "notice"
            && event.payload["text"]
                .as_str()
                .is_some_and(|text| text.contains(&name) && text.contains("is a symlink"))),
        "{events:?}"
    );
    assert_eq!(Fixture::files(&elsewhere), std::slice::from_ref(&name));
    let reports = fixture.migrate();
    assert!(
        reports
            .iter()
            .any(|report| report.conversation.is_none()
                && report.text.contains("could not register")),
        "{reports:?}"
    );
    drop(core);

    fs::remove_file(&worktrees).unwrap();
    fs::rename(&elsewhere, &worktrees).unwrap();
    assert!(fixture.migrate().is_empty());
    assert!(fixture.row(0).target.is_none());
}

#[test]
fn a_resource_that_cannot_be_registered_does_not_stop_the_rest() {
    let fixture = Fixture::new(1);
    let name = fixture.long_name(0);
    fixture.legacy_writer(0, &name);
    let bases = fixture.state.join("plan-bases");
    fs::write(&bases, "not a directory").unwrap();

    let reports = fixture.migrate();

    assert_eq!(reports.len(), 1, "{reports:?}");
    assert!(reports[0].text.contains("could not register"));
    assert!(fixture.row(0).target.is_none());
}

#[test]
fn a_half_moved_resource_completes_whatever_the_budget() {
    for steps in 1..=3 {
        let fixture = Fixture::new(2);
        let refused = fixture.long_name(0);
        fixture.legacy_writer(0, &refused);
        in_project(
            &fixture,
            &[
                "worktree",
                "lock",
                fixture.worktree(&refused).to_str().unwrap(),
            ],
        );
        let half_moved = fixture.long_name(1);
        fixture.legacy_writer(1, &half_moved);
        let scratch = fixture.state.join("task-state").join(&fixture.tasks[1]);
        daemon::private_directory(&fixture.state.join("task-state")).unwrap();
        daemon::private_directory(&scratch).unwrap();
        assert!(fixture.run(stop_after(steps)).is_err());

        let reports = fixture.run(NO_TIME).unwrap();

        let row = fixture.row(1);
        assert!(row.target.is_none(), "stopped after step {steps}: {row:?}");
        assert_eq!(
            git::worktree_branch(&fixture.worktree(&row.name)).unwrap(),
            format!("antislop/{}", row.name)
        );
        assert!(fixture.state.join("task-state").join(&row.name).is_dir());
        assert_eq!(reports.len(), 1, "{reports:?}");
        assert!(reports[0].text.starts_with("1 runtime resources remain"));
    }
}

#[test]
fn a_half_renamed_branch_without_a_directory_completes_whatever_the_budget() {
    let fixture = Fixture::new(1);
    let name = fixture.long_name(0);
    let path = fixture.legacy_writer(0, &name);
    in_project(&fixture, &["worktree", "remove", path.to_str().unwrap()]);
    assert!(fixture.run(stop_after(1)).is_err());

    assert!(fixture.run(NO_TIME).unwrap().is_empty());

    let row = fixture.row(0);
    assert!(row.target.is_none(), "{row:?}");
    assert_eq!(
        git::branches(&fixture.project, "antislop/").unwrap(),
        [format!("antislop/{}", row.name)]
    );
}
