//! Rewrites a state the current runtime wrote into the layout used before
//! compact names: identities spelled out in full and no name registry.
use super::*;
use antislop::hash;
use rusqlite::{Connection, params_from_iter};

pub(super) struct Legacy {
    pub(super) project: PathBuf,
    /// The state directory keyed by the 64-hex project identity.
    pub(super) state: PathBuf,
    pub(super) conversation: String,
    pub(super) plan: String,
    /// The first task stays unsettled, the second one is approved.
    pub(super) tasks: [Task; 2],
    /// Every `antislop/` branch of the old layout and its tip.
    pub(super) tips: BTreeMap<String, String>,
}

pub(super) fn history_ref(checkout: &Path) -> String {
    let digest = hash(checkout.as_os_str().as_bytes());
    format!("refs/antislop/view-history/{digest}")
}

pub(super) fn entries(directory: &Path) -> BTreeSet<String> {
    let Ok(listed) = fs::read_dir(directory) else {
        return BTreeSet::new();
    };
    listed
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .collect()
}

pub(super) fn antislop_branches(project: &Path) -> BTreeMap<String, String> {
    let format = "--format=%(refname:short) %(objectname)";
    git(project, &["for-each-ref", format, "refs/heads/antislop"])
        .lines()
        .map(|line| line.split_once(' ').unwrap())
        .map(|(branch, tip)| (branch.to_owned(), tip.to_owned()))
        .collect()
}

fn execute(state: &Path, sql: &str, values: &[&str]) {
    let db = Connection::open(state.join("core.db")).unwrap();
    db.execute(sql, params_from_iter(values)).unwrap();
}

fn only_entry(directory: &Path) -> String {
    let found = entries(directory);
    assert_eq!(found.len(), 1, "{found:?} in {}", directory.display());
    found.into_iter().next().unwrap()
}

impl Legacy {
    /// `<label>-<64 hex>`, the checkout and branch name of a task.
    pub(super) fn checkout(&self, task: usize) -> String {
        let task = &self.tasks[task];
        let digest = hash(format!("{}:{}", self.plan, task.id));
        format!("{}-{digest}", task.spec["checkout_name"].as_str().unwrap())
    }

    pub(super) fn writer(&self) -> String {
        format!("{}-g0", self.tasks[0].id)
    }

    /// The `base-` and `resume-` scratch checkouts.
    pub(super) fn scratch(&self) -> [String; 2] {
        let key = format!("{}:{}t1", self.plan.len(), self.plan);
        [
            format!("base-{}", hash(key)),
            format!("resume-{}-g0", self.tasks[0].id),
        ]
    }

    /// A review view of the unsettled task and one of the approved task.
    pub(super) fn views(&self) -> [String; 2] {
        [
            format!("{}-review-g1-1", self.tasks[0].id),
            format!("{}-review-g0-1", self.tasks[1].id),
        ]
    }

    pub(super) fn session_directory(&self) -> String {
        hash(&self.conversation)
    }

    pub(super) fn session_branch(&self) -> String {
        format!("antislop/session/work-{}", self.conversation)
    }

    fn path(&self, directory: &str, name: &str) -> PathBuf {
        self.state.join(directory).join(name)
    }

    pub(super) fn build(fixture: &Renaming) -> Self {
        let state = fixture.legacy_state();
        let config = fixture.config.clone();
        let (core, conversation, plan) = blocked_writers(&state, &fixture.project, config);
        let mut tasks = core.store.plan(&plan).unwrap();
        tasks.retain(is_writer);
        tasks.sort_by_key(|task| task.spec["goal"].as_str().unwrap().to_owned());
        drop(core);
        released(&state);
        let mut legacy = Self {
            project: fixture.project.clone(),
            state,
            conversation,
            plan,
            tasks: tasks.try_into().ok().unwrap(),
            tips: BTreeMap::new(),
        };
        legacy.rewrite();
        legacy.tips = antislop_branches(&legacy.project);
        legacy
    }

    fn rewrite(&self) {
        self.task_checkouts();
        self.extra_checkouts();
        self.plan_base();
        self.session();
        self.task_outcomes();
        execute(&self.state, "DELETE FROM runtime_names", &[]);
    }

    /// Points recorded run directories at the old path.
    fn repoint(&self, from: &Path, to: &Path) {
        let sql = "UPDATE run_contexts SET cwd=replace(cwd,?1,?2),add_dirs=replace(add_dirs,?1,?2)";
        let paths = [from.to_str().unwrap(), to.to_str().unwrap()];
        execute(&self.state, sql, &paths);
    }

    fn move_checkout(&self, directory: &str, from: &str, to: &str) {
        let (from, to) = (self.path(directory, from), self.path(directory, to));
        let paths = [from.to_str().unwrap(), to.to_str().unwrap()];
        git(&self.project, &["worktree", "move", paths[0], paths[1]]);
        self.repoint(&from, &to);
    }

    fn rename_records(&self, directory: &str, from: &str, to: &str) {
        let (from, to) = (self.path(directory, from), self.path(directory, to));
        fs::rename(&from, &to).unwrap();
        self.repoint(&from, &to);
    }

    fn task_checkouts(&self) {
        for (index, task) in self.tasks.iter().enumerate() {
            let name = self.checkout(index);
            self.move_checkout("worktrees", &task.checkout, &name);
            let branch = format!("antislop/{name}");
            let former = support::task_branch(task);
            git(&self.project, &["branch", "-m", &former, &branch]);
            self.rename_records("task-state", &task.checkout, &task.id);
        }
    }

    fn add_checkout(&self, name: &str, branch: &str) {
        let path = self.path("worktrees", name);
        let shown = path.to_str().unwrap();
        git(
            &self.project,
            &["worktree", "add", "-q", "-b", branch, shown, "main"],
        );
        fs::write(path.join("kept"), name).unwrap();
        git(&path, &["add", "kept"]);
        git(&path, &["commit", "-q", "-m", "kept"]);
    }

    fn extra_checkouts(&self) {
        let writer = self.writer();
        self.add_checkout(&writer, &format!("antislop/{writer}"));
        for name in self.scratch() {
            self.add_checkout(&name, &format!("antislop/combine-{name}"));
        }
        for name in self.views() {
            let branch = format!("antislop/{name}");
            self.add_checkout(&name, &branch);
            let history = history_ref(&self.path("worktrees", &name));
            git(&self.project, &["update-ref", &history, &branch]);
        }
    }

    fn plan_base(&self) {
        let compact = only_entry(&self.state.join("plan-bases"));
        self.rename_records("plan-bases", &compact, &hash(&self.plan));
    }

    fn session(&self) {
        let records = self.state.join("session-branches");
        let compact = only_entry(&records);
        let text = fs::read(records.join(&compact)).unwrap();
        let mut record: Value = serde_json::from_slice(&text).unwrap();
        let (former, branch) = (record["branch"].as_str().unwrap(), self.session_branch());
        git(&self.project, &["branch", "-m", former, &branch]);
        let name = self.session_directory();
        self.move_checkout("session-worktrees", &compact, &name);
        record["branch"] = branch.clone().into();
        record["worktree"] = self.path("session-worktrees", &name).to_str().into();
        fs::write(records.join(&name), record.to_string()).unwrap();
        fs::remove_file(records.join(compact)).unwrap();
        let sql = "UPDATE events SET payload=json_set(payload,'$.branch',?1) WHERE kind='session_started'";
        execute(&self.state, sql, &[&branch]);
    }

    /// Leaves the first task with uncommitted work, a cited runtime file and a
    /// later input generation, and approves the second one with a clean tree.
    fn task_outcomes(&self) {
        let [unsettled, approved] = &self.tasks;
        dirty(&self.path("worktrees", &self.checkout(0)));
        let clean = self.path("worktrees", &self.checkout(1));
        git(&clean, &["add", "-A"]);
        git(&clean, &["commit", "-q", "--allow-empty", "-m", "two"]);
        let cited = self.path("task-state", &unsettled.id).join("g0/cited/log");
        fs::create_dir_all(cited.parent().unwrap()).unwrap();
        fs::write(&cited, "evidence\n").unwrap();
        let report = format!("See {}", cited.display());
        let sql = "UPDATE tasks SET report=?2 WHERE id=?1";
        execute(&self.state, sql, &[&unsettled.id, &report]);
        let sql = "INSERT OR REPLACE INTO task_inputs(task_id,generation) VALUES(?1,1)";
        execute(&self.state, sql, &[&unsettled.id]);
        let sql = "UPDATE tasks SET status='approved' WHERE id=?1";
        execute(&self.state, sql, &[&approved.id]);
    }
}
