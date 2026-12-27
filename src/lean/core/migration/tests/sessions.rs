use super::*;

mod later;
mod refusals;

const LONG_BRANCH: &str = "refactor/a-very-long-session-title-that-keeps-going-until-it-is-sixty";

struct Legacy {
    conversation: String,
    digest: String,
    branch: String,
    tip: String,
}

impl Legacy {
    fn add(fixture: &Fixture, conversation: &str, branch: &str) -> Self {
        let digest = hash(conversation.as_bytes());
        let worktree = fixture.state.join("session-worktrees").join(&digest);
        git::add_worktree(&fixture.project, &worktree, branch, &fixture.commit).unwrap();
        fs::write(worktree.join("result"), conversation).unwrap();
        let tip = git::commit_all(&worktree, git::CommitPurpose::TestFixture).unwrap();
        Fixture::dirty(&worktree);
        let session = Self {
            conversation: conversation.to_owned(),
            digest,
            branch: branch.to_owned(),
            tip,
        };
        session.write_record(fixture);
        fixture
            .store()
            .append_event(
                conversation,
                None,
                None,
                "session_started",
                &json!({"branch": branch}),
            )
            .unwrap();
        session
    }

    fn write_record(&self, fixture: &Fixture) {
        let records = fixture.state.join("session-branches");
        fs::create_dir_all(&records).unwrap();
        fs::write(
            records.join(&self.digest),
            serde_json::to_vec(&json!({
                "project": fixture.project,
                "branch": self.branch,
                "worktree": fixture.state.join("session-worktrees").join(&self.digest),
            }))
            .unwrap(),
        )
        .unwrap();
    }

    fn first(fixture: &Fixture) -> Self {
        let branch = format!("antislop/session/project-{}", fixture.conversation);
        Self::add(fixture, &fixture.conversation, &branch)
    }

    fn compact(&self) -> &str {
        &self.digest[..12]
    }

    fn new_branch(&self) -> String {
        if self.branch.starts_with("antislop/session/") {
            format!("antislop/session-{}", self.compact())
        } else {
            names::fit_branch(&self.branch, &format!("-{}", self.compact()))
        }
    }

    fn path(&self, fixture: &Fixture, directory: &str, name: &str) -> PathBuf {
        fixture.state.join(directory).join(name)
    }

    fn worktree(&self, fixture: &Fixture, name: &str) -> PathBuf {
        self.path(fixture, "session-worktrees", name)
    }

    fn record(&self, fixture: &Fixture, name: &str) -> Value {
        let path = self.path(fixture, "session-branches", name);
        serde_json::from_slice(&fs::read(path).unwrap()).unwrap()
    }

    fn work(&self, path: &Path) -> Vec<String> {
        [
            "rev-parse HEAD",
            "diff --cached",
            "diff",
            "status --porcelain",
        ]
        .iter()
        .map(|command| git::ok(path, &command.split(' ').collect::<Vec<_>>()).unwrap_or_default())
        .collect()
    }

    fn started(&self, fixture: &Fixture) -> Vec<String> {
        fixture.lines(&format!(
            "SELECT json_extract(payload,'$.branch') FROM events
             WHERE kind='session_started' AND conversation_id='{}' ORDER BY seq",
            self.conversation
        ))
    }

    fn assert_moved(&self, fixture: &Fixture, work: &[String], branch: &str) {
        let name = self.compact();
        for directory in ["session-worktrees", "session-branches"] {
            assert!(!present(&self.path(fixture, directory, &self.digest)).unwrap());
        }
        let worktree = self.worktree(fixture, name);
        assert_eq!(self.work(&worktree), work);
        assert_eq!(
            fs::read_to_string(worktree.join("untracked")).unwrap(),
            "untracked"
        );
        assert_eq!(git::worktree_branch(&worktree).unwrap(), branch);
        assert_eq!(
            git::ok(&fixture.project, &["rev-parse", branch]).unwrap(),
            self.tip
        );
        assert_eq!(
            self.record(fixture, name),
            json!({"project": fixture.project, "branch": branch, "worktree": worktree})
        );
    }
}

fn session_rows(fixture: &Fixture) -> Vec<String> {
    fixture.lines(
        "SELECT identity||' '||name||' '||coalesce(target,'-')||' '||coalesce(legacy,'-')
         FROM runtime_names WHERE namespace='session' ORDER BY identity",
    )
}

fn state_of(fixture: &Fixture) -> Vec<String> {
    let mut lines = session_rows(fixture);
    for directory in ["session-worktrees", "session-merges", "session-branches"] {
        let mut names = Fixture::files(&fixture.state.join(directory));
        names.sort();
        for name in names {
            let path = fixture.state.join(directory).join(&name);
            let contents = fs::read_to_string(&path).unwrap_or_default();
            lines.push(format!("{directory}/{name} {contents}"));
        }
    }
    lines.push(
        git::ok(
            &fixture.project,
            &["for-each-ref", "--format=%(refname) %(objectname)"],
        )
        .unwrap(),
    );
    lines.extend(fixture.lines("SELECT kind||payload FROM events ORDER BY seq"));
    lines
}

fn two_sessions() -> (Fixture, [Legacy; 2], PathBuf, String) {
    let fixture = Fixture::new(1);
    let first = Legacy::first(&fixture);
    let other = fixture
        .store()
        .create_conversation(fixture.project.to_str().unwrap())
        .unwrap()
        .id;
    assert!(LONG_BRANCH.len() > names::MAX);
    let second = Legacy::add(&fixture, &other, LONG_BRANCH);
    let merge = fixture.state.join("session-merges").join(&first.digest);
    fs::create_dir_all(merge.parent().unwrap()).unwrap();
    git::ok(
        &fixture.project,
        &[
            "worktree",
            "add",
            "--quiet",
            "--detach",
            merge.to_str().unwrap(),
            &fixture.commit,
        ],
    )
    .unwrap();
    Fixture::dirty(&merge);
    let turn = fixture.record_run(&first.worktree(&fixture, &first.digest), vec![], None);
    (fixture, [first, second], merge, turn)
}

struct Before {
    worktrees: [Vec<String>; 2],
    merge: Vec<String>,
}

impl Before {
    fn of(fixture: &Fixture, sessions: &[Legacy; 2], merge: &Path) -> Self {
        Self {
            worktrees: sessions
                .each_ref()
                .map(|session| session.work(&session.worktree(fixture, &session.digest))),
            merge: sessions[0].work(merge),
        }
    }
}

fn assert_branches_moved(fixture: &Fixture, sessions: &[Legacy; 2], before: &Before, stop: usize) {
    for (session, work) in sessions.iter().zip(&before.worktrees) {
        let branch = session.new_branch();
        assert!(branch.len() <= names::MAX && names::is_compact(&branch));
        session.assert_moved(fixture, work, &branch);
        assert!(!git::branch_exists(&fixture.project, &session.branch).unwrap());
        assert_eq!(
            session.started(fixture),
            [session.branch.clone(), branch],
            "stop {stop}"
        );
    }
}

fn assert_records_moved(fixture: &Fixture, first: &Legacy, merge: &Path, turn: &str) {
    assert!(!present(merge).unwrap());
    let context = fixture
        .store()
        .run_context(&first.conversation, turn)
        .unwrap()
        .unwrap();
    assert_eq!(context.cwd, first.worktree(fixture, first.compact()));
    assert_eq!(
        fixture.lines("SELECT DISTINCT CAST(done AS TEXT) FROM runtime_moves"),
        ["1"]
    );
    for row in fixture.rows() {
        assert!(row.target.is_none() && row.detail.is_none(), "{row:?}");
    }
}

fn migrate_with_a_stop(stop: usize) -> bool {
    let (fixture, sessions, merge, turn) = two_sessions();
    let before = Before::of(&fixture, &sessions, &merge);

    let interrupted = fixture.run(stop_after(stop)).is_err();
    if interrupted {
        let reports = fixture.run(AMPLE).unwrap();
        assert!(reports.is_empty(), "stop {stop}: {reports:?}");
    }

    assert_branches_moved(&fixture, &sessions, &before, stop);
    let first = &sessions[0];
    let moved = fixture.state.join("session-merges").join(first.compact());
    assert_eq!(first.work(&moved), before.merge);
    assert_records_moved(&fixture, first, &merge, &turn);

    let settled = state_of(&fixture);
    assert!(fixture.migrate().is_empty());
    assert_eq!(state_of(&fixture), settled, "stop {stop}");
    interrupted
}

#[test]
fn legacy_sessions_move_to_compact_names_and_resume_after_any_interruption() {
    let mut stops = 0;
    while migrate_with_a_stop(stops + 1) {
        stops += 1;
    }
    assert!(stops >= 10, "only {stops} steps were interrupted");
}
