//! What a migrated copy of the old layout must look like.
//! The length bound covers generated names that agent tool calls show; Pi
//! launch files, activation logs, `session-content`, `inspection-cache` and
//! Git's `.git/worktrees` directories keep their names and are not checked.
use super::legacy_layout::{Legacy, antislop_branches, entries, history_ref};
use super::*;
use antislop::hash;

const DIRECTORIES: [&str; 6] = [
    "worktrees",
    "task-state",
    "plan-bases",
    "session-worktrees",
    "session-branches",
    "session-merges",
];

/// Every notice that reports a resource the migration did not finish.
pub(super) fn reports(state: &Path) -> Vec<String> {
    let text = "json_extract(payload,'$.text')";
    let sql = format!(
        "SELECT {text} FROM events WHERE kind='notice' AND ({text} LIKE '%renam%' \
         OR {text} LIKE '%their names%' OR {text} LIKE '%untouched%' OR {text} LIKE '%Git link%')"
    );
    query(state, &sql)
}

pub(super) fn pending(state: &Path) -> Vec<String> {
    query(
        state,
        "SELECT name FROM runtime_names WHERE target IS NOT NULL",
    )
}

/// The name the registry gave the resource formerly called `legacy`.
pub(super) fn renamed(state: &Path, legacy: &str) -> String {
    let sql = format!("SELECT name FROM runtime_names WHERE legacy='{legacy}'");
    let found = query(state, &sql);
    assert_eq!(found.len(), 1, "{legacy} was not renamed: {found:?}");
    found.into_iter().next().unwrap()
}

fn renamed_branch(state: &Path, branch: &str) -> String {
    if branch.starts_with("antislop/session/") {
        return renamed(state, branch);
    }
    let name = branch.strip_prefix("antislop/").unwrap();
    match name.strip_prefix("combine-") {
        Some(scratch) => format!("antislop/combine-{}", renamed(state, scratch)),
        None => format!("antislop/{}", renamed(state, name)),
    }
}

pub(super) fn assert_migrated(legacy: &Legacy, state: &Path) {
    assert_eq!(pending(state), Vec::<String>::new());
    assert_names(legacy, state);
    assert_branches(legacy, state);
    assert_work(legacy, state);
    assert_stored_paths(legacy, state);
    let session = renamed(state, &legacy.session_directory());
    let record = fs::read(state.join("session-branches").join(&session)).unwrap();
    let record: Value = serde_json::from_slice(&record).unwrap();
    let branch = renamed(state, &legacy.session_branch());
    assert_eq!(record["branch"], branch.as_str());
    let tree = state.join("session-worktrees").join(session);
    assert_eq!(record["worktree"], tree.to_str().unwrap());
    let checked_out = git(&tree, &["branch", "--show-current"]);
    assert_eq!(checked_out.trim(), branch);
}

fn assert_names(legacy: &Legacy, state: &Path) {
    let directory = state.file_name().unwrap().to_str().unwrap();
    assert_compact(directory, "state directory");
    for directory in DIRECTORIES {
        for name in entries(&state.join(directory)) {
            assert_compact(&name, directory);
        }
    }
    for branch in antislop_branches(&legacy.project).keys() {
        assert_compact(branch.strip_prefix("antislop/").unwrap(), "branch");
    }
    let [base, resume] = legacy.scratch();
    let stay = [legacy.checkout(0), base, resume, legacy.views()[0].clone()];
    let stay: BTreeSet<_> = stay.iter().map(|name| renamed(state, name)).collect();
    assert_eq!(entries(&state.join("worktrees")), stay, "after cleanup");
    let plan = renamed(state, &hash(&legacy.plan));
    assert_eq!(entries(&state.join("plan-bases")), BTreeSet::from([plan]));
}

/// Tips survive under the new names. The settled view is released: its branch
/// goes and its history ref keeps the commit.
fn assert_branches(legacy: &Legacy, state: &Path) {
    let now = antislop_branches(&legacy.project);
    let released = format!("antislop/{}", legacy.views()[1]);
    for (branch, tip) in &legacy.tips {
        assert!(!now.contains_key(branch), "{branch} is still there");
        let renamed = renamed_branch(state, branch);
        let expected = (*branch != released).then_some(tip);
        assert_eq!(now.get(&renamed), expected, "{branch} became {renamed}");
    }
    assert_eq!(now.len(), legacy.tips.len() - 1, "{now:?}");
    for view in legacy.views() {
        let path = state.join("worktrees").join(renamed(state, &view));
        let kept = git(&legacy.project, &["rev-parse", &history_ref(&path)]);
        assert_eq!(kept.trim(), legacy.tips[&format!("antislop/{view}")]);
    }
}

/// The uncommitted files of the unsettled task, wherever it is now.
pub(super) fn assert_uncommitted(checkout: &Path) {
    let status = git(checkout, &["status", "--porcelain"]);
    for line in ["A  staged", " M README.md", "?? untracked"] {
        assert!(status.lines().any(|found| found == line), "{status}");
    }
    for (file, text) in [("staged", "staged\n"), ("README.md", "unstaged\n")] {
        assert_eq!(fs::read_to_string(checkout.join(file)).unwrap(), text);
    }
}

fn assert_work(legacy: &Legacy, state: &Path) {
    let name = renamed(state, &legacy.checkout(0));
    assert_uncommitted(&state.join("worktrees").join(&name));
    let owner = state.join("task-state").join(&name);
    let cited = fs::read_to_string(owner.join("g0/cited/log")).unwrap();
    assert_eq!(cited, "evidence\n");
    let former = legacy.state.join("task-state").join(&legacy.tasks[0].id);
    let sql = format!(
        "SELECT current FROM runtime_moves WHERE former='{}'",
        former.display()
    );
    assert_eq!(
        query(state, &sql),
        [owner.to_str().unwrap()],
        "a citation of the first path must lead to the file"
    );
    assert_rows(legacy, state);
}

/// The registry row of each old checkout still belongs to its task, and the
/// report citing the first path is kept as written.
fn assert_rows(legacy: &Legacy, state: &Path) {
    for (index, task) in legacy.tasks.iter().enumerate() {
        let former = legacy.checkout(index);
        let sql = format!("SELECT identity FROM runtime_names WHERE legacy='{former}'");
        let owner = query(state, &sql);
        assert!(owner[0].contains(&task.id), "{former} belongs to {owner:?}");
    }
    let cited = &legacy.tasks[0].id;
    let sql = format!("SELECT report FROM tasks WHERE id='{cited}'");
    let former = legacy.state.join("task-state").join(cited);
    let report = format!("See {}", former.join("g0/cited/log").display());
    assert_eq!(query(state, &sql), [report]);
}

fn assert_stored_paths(legacy: &Legacy, state: &Path) {
    let former = legacy.state.to_str().unwrap();
    let worktrees = git(&legacy.project, &["worktree", "list", "--porcelain"]);
    let contexts = query(state, "SELECT cwd||add_dirs FROM run_contexts");
    assert!(!contexts.is_empty());
    let moved = query(state, "SELECT current FROM runtime_moves");
    assert!(!moved.is_empty());
    let mut names: Vec<_> = (0..2).map(|task| legacy.checkout(task)).collect();
    names.extend(legacy.tasks.iter().map(|task| task.id.clone()));
    names.extend([legacy.session_directory(), hash(&legacy.plan)]);
    for stored in contexts.iter().chain(&moved).chain([&worktrees]) {
        assert!(!stored.contains(former), "{stored}");
        for name in &names {
            assert!(!stored.contains(&format!("/{name}")), "{name} in {stored}");
        }
    }
}

/// Everything a later start must leave as it is.
pub(super) fn snapshot(legacy: &Legacy, state: &Path) -> Vec<String> {
    let project = &legacy.project;
    let mut found = durable_rows(state);
    found.push(git(
        project,
        &["for-each-ref", "refs/heads", "refs/antislop"],
    ));
    found.push(git(project, &["worktree", "list", "--porcelain"]));
    for directory in DIRECTORIES {
        found.push(format!("{:?}", entries(&state.join(directory))));
    }
    for sql in [
        "SELECT namespace||identity||name||coalesce(target,'')||coalesce(legacy,'') FROM runtime_names ORDER BY 1",
        "SELECT former||current||done FROM runtime_moves ORDER BY 1",
        "SELECT cwd||add_dirs FROM run_contexts ORDER BY turn_id",
    ] {
        found.extend(query(state, sql));
    }
    let checkout = renamed(state, &legacy.checkout(0));
    let checkout = state.join("worktrees").join(checkout);
    found.push(git(&checkout, &["status", "--porcelain"]));
    found.push(git(&checkout, &["diff", "--cached"]));
    let records = state.join("session-branches");
    for name in entries(&records) {
        found.push(fs::read_to_string(records.join(name)).unwrap());
    }
    found
}
