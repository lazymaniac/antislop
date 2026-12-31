use super::*;
use crate::config::{EVERY_CHANGE, RoleKind, WorkKind};
use std::fs;
use std::path::PathBuf;
use tempfile::TempDir;

impl Settings {
    /// Settings that mean the same on every computer: no agent CLI is
    /// installed, `agent` does all the work, and `names` could.
    pub(crate) fn with_profiles(names: &[&str]) -> Self {
        let mut changes = vec![Change::set(&["orchestrator", "profile"], "agent")];
        for provider in ["agy", "claude", "codex", "gemini", "opencode", "pi"] {
            let missing = vec!["antislop-no-such-cli"];
            changes.push(Change::set(&["providers", provider, "command"], missing));
        }
        for name in ["agent"].iter().chain(names) {
            let profile = [("provider", "codex"), ("effort", "high")];
            let set = |(key, value)| Change::set(&["profiles", name, key], value);
            changes.extend(profile.map(set));
            changes.push(Change::set(&["profiles", name, "command"], vec!["sh"]));
        }
        let mut settings = Self::default();
        settings.apply(Scope::Shared, &changes).unwrap();
        settings
    }
}

/// The settings of a user with one project.
struct Kept {
    directory: TempDir,
}

impl Kept {
    fn new() -> Self {
        Self {
            directory: tempfile::tempdir().unwrap(),
        }
    }

    fn shared(&self) -> PathBuf {
        self.directory.path().join(SETTINGS_FILE)
    }

    fn state(&self) -> PathBuf {
        self.directory.path().join("state")
    }

    fn change(&self, scope: Scope, changes: &[Change]) -> Result<Settings> {
        Settings::change(&self.shared(), Some(&self.state()), scope, changes)
    }

    fn load(&self) -> Settings {
        Settings::load(&self.shared(), Some(&self.state())).unwrap()
    }
}

fn path(keys: &[&str]) -> Vec<String> {
    Change::reset(keys).path
}

fn worker(settings: &Settings) -> String {
    let config = settings.config().unwrap();
    let worker = config.resolve(WorkKind::Implementation, RoleKind::Executor);
    worker.unwrap().profile
}

const WORKER: [&str; 3] = ["routing", "implementation", "executor"];

#[test]
fn a_user_without_a_file_gets_the_shipped_settings() {
    let kept = Kept::new();
    assert_eq!(kept.load(), Settings::default());
    let config = kept.load().config().unwrap();
    assert_eq!(&config, Config::shipped());
    assert_eq!((config.providers.len(), config.profiles.len()), (6, 6));
    assert!(!kept.shared().exists(), "reading writes nothing");
}

#[test]
fn a_project_differs_from_the_shared_settings_until_it_takes_them_back() {
    let kept = Kept::new();
    let shared = [Change::set(&WORKER, "codex")];
    assert_eq!(
        worker(&kept.change(Scope::Shared, &shared).unwrap()),
        "codex"
    );
    let project = [Change::set(&WORKER, "pi")];
    let settings = kept.change(Scope::Project, &project).unwrap();
    assert_eq!(worker(&settings), "pi");
    assert!(settings.sets(Scope::Project, &path(&WORKER)));
    assert_eq!(kept.load(), settings, "both are in their files");

    let others = Settings::load(&kept.shared(), None).unwrap();
    assert_eq!(worker(&others), "codex", "other projects do not notice");

    let settings = kept
        .change(Scope::Project, &[Change::reset(&WORKER)])
        .unwrap();
    assert_eq!(worker(&settings), "codex");
    assert!(settings.project.is_empty(), "no empty table is left");
}

#[test]
fn only_what_differs_is_written() {
    let kept = Kept::new();
    let switch = Change::set(&["checks", EVERY_CHANGE, "H004"], false);
    kept.change(Scope::Shared, &[switch]).unwrap();
    let written = fs::read_to_string(kept.shared()).unwrap();
    assert_eq!(written, "[checks.every_change]\nH004 = false\n");
}

#[test]
fn a_change_that_nothing_could_run_with_leaves_the_file_alone() {
    let kept = Kept::new();
    let good = Change::set(&WORKER, "codex");
    kept.change(Scope::Shared, &[good]).unwrap();
    let before = fs::read(kept.shared()).unwrap();
    for (bad, problem) in [
        (Change::set(&WORKER, "ghost"), "ghost, which does not exist"),
        (Change::set(&["policy", "typo"], true), "unknown field"),
        (Change::set(&["orchestrator"], 1), "invalid type"),
        (
            Change::set(&["routing", "implementation", "executor", "name"], "pi"),
            "executor has no parts",
        ),
        (Change::set(&[], 1), "needs a path"),
    ] {
        let error = kept.change(Scope::Shared, &[bad]).unwrap_err().to_string();
        assert!(error.contains(problem), "{error}");
        assert_eq!(fs::read(kept.shared()).unwrap(), before);
    }
}

#[test]
fn a_deleted_profile_gives_the_project_back_to_the_shared_choice() {
    let kept = Kept::new();
    let profile = ["profiles", "mine", "provider"];
    let new = [
        Change::set(&profile, "pi"),
        Change::set(&["profiles", "mine", "effort"], "low"),
    ];
    kept.change(Scope::Shared, &new).unwrap();
    let settings = kept.change(Scope::Project, &[Change::set(&WORKER, "mine")]);
    assert_eq!(worker(&settings.unwrap()), "mine");

    // Another project deletes it, without knowing about this one.
    let gone = [Change::reset(&profile[..2])];
    Settings::change(&kept.shared(), None, Scope::Shared, &gone).unwrap();
    assert_eq!(worker(&kept.load()), "claude");
}

#[test]
fn an_exception_for_something_deleted_is_forgotten() {
    let kept = Kept::new();
    let command = Change::set(&["commands", "001", "run"], "make check");
    kept.change(Scope::Shared, &[command]).unwrap();
    let off = Change::set(&["commands", "001", "enabled"], false);
    let settings = kept.change(Scope::Project, &[off]).unwrap();
    assert!(settings.config().unwrap().commands().is_empty());

    let gone = Change::reset(&["commands", "001"]);
    let settings = kept.change(Scope::Shared, &[gone]).unwrap();
    assert!(settings.config().unwrap().commands.is_empty());
}

#[test]
fn an_agent_needs_a_task_and_a_name_that_nothing_else_has() {
    let kept = Kept::new();
    let add = |name: &str, task: &str| {
        let task = Change::set(&["agents", name, "task"], task);
        kept.change(Scope::Project, &[task])
    };
    for (name, task) in [
        ("Menus", " "),
        ("testing", "Look."),
        ("a.b", "Look."),
        (" Menus", "Look."),
    ] {
        assert!(add(name, task).is_err(), "{name:?} {task:?}");
    }
    let settings = add("Menus", "Look.").unwrap();
    assert_eq!(settings.config().unwrap().agents.len(), 1);
}

#[test]
fn what_the_user_added_has_nothing_to_fall_back_to() {
    let mut settings = Settings::default();
    let command = ["commands", "001", "run"];
    let shared = [Change::set(&command, "make")];
    settings.apply(Scope::Shared, &shared).unwrap();
    let command = path(&command);
    assert!(settings.sets(Scope::Shared, &command));
    assert!(!settings.falls_back(Scope::Shared, &command));
    assert!(settings.falls_back(Scope::Project, &command));
    assert!(settings.needs(Scope::Shared, &command));
    assert!(!settings.needs(Scope::Project, &command));
    let orchestrator = path(&["orchestrator", "profile"]);
    assert!(settings.falls_back(Scope::Shared, &orchestrator));
    assert!(!settings.sets(Scope::Shared, &orchestrator));
}

#[test]
fn changes_made_at_once_are_all_kept() {
    let kept = Kept::new();
    std::thread::scope(|scope| {
        for number in 1..=8 {
            let kept = &kept;
            scope.spawn(move || {
                let id = format!("{number:03}");
                let command = Change::set(&["commands", &id, "run"], "make");
                kept.change(Scope::Shared, &[command]).unwrap();
            });
        }
    });
    assert_eq!(kept.load().config().unwrap().commands().len(), 8);
}

#[test]
fn a_broken_file_is_named() {
    let kept = Kept::new();
    fs::write(kept.shared(), "[profiles").unwrap();
    let error = Settings::load(&kept.shared(), None)
        .unwrap_err()
        .to_string();
    assert!(error.contains(kept.shared().to_str().unwrap()), "{error}");
}
