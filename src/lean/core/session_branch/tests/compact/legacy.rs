use super::*;
use std::os::unix::fs::PermissionsExt;

fn legacy_session(core: &Core, project: &Path, branch: &str) -> (Conversation, PathBuf) {
    let conversation = core
        .store
        .create_conversation(project.to_str().unwrap())
        .unwrap();
    let branch = branch.replace("{id}", &conversation.id);
    let tree = core
        .state
        .join(WORKTREES)
        .join(hash(conversation.id.as_bytes()));
    git::add_worktree(project, &tree, &branch, "main").unwrap();
    core.save_session_branch(
        &conversation.id,
        &SessionBranch {
            project: project.to_string_lossy().into_owned(),
            branch,
            worktree: tree.clone(),
        },
    )
    .unwrap();
    (conversation, tree)
}

fn record_completion(core: &Core, id: &str, branch: &str, completion: serde_json::Value) {
    for (kind, payload) in [
        ("session_started", json!({"branch": branch})),
        ("session_completed", completion),
    ] {
        core.store
            .append_event(id, None, None, kind, &payload)
            .unwrap();
    }
}

struct Completed {
    directory: tempfile::TempDir,
    project: PathBuf,
    id: String,
    former: String,
    branch: String,
    commit: String,
}

impl Completed {
    fn state(&self) -> PathBuf {
        self.directory.path().join("state")
    }

    fn new() -> Self {
        let directory = tempfile::tempdir().unwrap();
        let project = directory.path().canonicalize().unwrap().join("project");
        repository(&project, "main");
        let core = Core::open(&directory.path().join("state"), config()).unwrap();
        let (conversation, tree) = legacy_session(&core, &project, "antislop/session/done-{id}");
        let id = conversation.id;
        let former = format!("antislop/session/done-{id}");
        std::fs::write(tree.join("result.txt"), "result\n").unwrap();
        let commit = git::commit_all(&tree, git::CommitPurpose::TestFixture).unwrap();
        git::remove_worktree_keep_branch(&project, &tree).unwrap();
        let completion = json!({"key": "k", "project": project, "branch": former,
            "commit": commit, "summary": "Delivered.", "cleanup_complete": true});
        record_completion(&core, &id, &former, completion);
        let branch = format!("antislop/session-{}", &hash(id.as_bytes())[..12]);
        Self {
            directory,
            project,
            id,
            former,
            branch,
            commit,
        }
    }

    fn assert_fingerprint(&self, core: &Core) {
        assert_eq!(
            core.session_result_fingerprint(&self.id, &self.project)
                .unwrap(),
            git::tree_identity(&self.project, &self.commit).unwrap()
        );
    }

    fn assert_pull_request(&self, core: &Core) {
        let gh = self.directory.path().join("gh");
        let arguments = self.directory.path().join("gh-arguments");
        let script = format!(
            "#!/bin/sh\nprintf '%s\\n' \"$@\" > '{}'\n",
            arguments.display()
        );
        std::fs::write(&gh, script).unwrap();
        std::fs::set_permissions(&gh, std::fs::Permissions::from_mode(0o755)).unwrap();
        let pr = core
            .create_session_pr_with(&self.id, gh.to_str().unwrap())
            .unwrap();
        assert_eq!(pr["status"], "succeeded", "{pr}");
        let arguments = std::fs::read_to_string(arguments).unwrap();
        assert!(
            arguments.contains(&format!("--head\n{}\n", self.branch)),
            "{arguments}"
        );
    }

    fn assert_merge(&self, core: &std::sync::Arc<Core>) {
        let turn = core
            .store
            .start_turn(&self.id, ORCHESTRATOR, "fixture", 0, None)
            .unwrap();
        let merged = core
            .agent_tool(
                &self.id,
                ORCHESTRATOR,
                &turn.id,
                "merge_session_with_main",
                &json!({"turn": turn.id}),
            )
            .unwrap();
        assert_eq!(merged["status"], "succeeded", "{merged}");
        assert_eq!(
            std::fs::read_to_string(self.project.join("result.txt")).unwrap(),
            "result\n"
        );
    }

    fn assert_event_recovery(&self, core: &Core) {
        git::ok(&self.project, &["branch", &self.branch, &self.commit]).unwrap();
        let payload = json!({"branch": self.former});
        core.store
            .append_event(&self.id, None, None, "session_started", &payload)
            .unwrap();
        std::fs::remove_file(core.session_branch_path(&self.id).unwrap()).unwrap();
        let tree = core.session_worktree(&self.id, &self.project).unwrap();
        assert_eq!(git::worktree_branch(&tree).unwrap(), self.branch);
        assert!(!git::branch_exists(&self.project, &self.former).unwrap());
    }
}

#[test]
fn completed_legacy_session_resolves_its_renamed_branch() {
    let session = Completed::new();
    let core = Core::open(&session.state(), config()).unwrap();
    let record = core.load_session_branch(&session.id).unwrap();
    assert_eq!(record.branch, session.branch);
    assert!(!git::branch_exists(&session.project, &session.former).unwrap());
    session.assert_fingerprint(&core);
    session.assert_pull_request(&core);
    session.assert_merge(&core);

    git::ok(&session.project, &["branch", "-d", &session.branch]).unwrap();
    session.assert_fingerprint(&core);
    session.assert_event_recovery(&core);
}

struct Refused {
    _directory: tempfile::TempDir,
    root: PathBuf,
    project: PathBuf,
    id: String,
    branch: String,
    tree: PathBuf,
    compact: PathBuf,
}

impl Refused {
    fn new() -> Self {
        let directory = tempfile::tempdir().unwrap();
        let root = directory.path().canonicalize().unwrap();
        let project = root.join("project");
        repository(&project, "main");
        let core = Core::open(&root.join("state"), config()).unwrap();
        let (conversation, tree) = legacy_session(&core, &project, "antislop/session/work-{id}");
        let id = conversation.id;
        for user in [
            format!("antislop/session/theirs-{id}"),
            format!("feat/{}end", "very-long-".repeat(7)),
        ] {
            git::ok(&project, &["branch", &user, "main"]).unwrap();
        }
        let name = &hash(id.as_bytes())[..12];
        let compact = core.state.join(WORKTREES).join(name);
        Self {
            branch: format!("antislop/session/work-{id}"),
            _directory: directory,
            root,
            project,
            id,
            tree,
            compact,
        }
    }

    fn obstruct(&self, obstacle: &str) {
        let aside = self.root.join("aside");
        let project = &self.project;
        match obstacle {
            "upstream" => {
                let upstream = ["branch", "--set-upstream-to=main", &self.branch];
                git::ok(project, &upstream).unwrap();
            }
            "occupied" => std::fs::create_dir(&self.compact).unwrap(),
            "foreign" => {
                let foreign = self.root.join("foreign");
                repository(&foreign, "main");
                std::fs::rename(&self.tree, &aside).unwrap();
                git::add_worktree(&foreign, &self.tree, "foreign-checkout", "main").unwrap();
            }
            "symlink" => {
                std::fs::rename(&self.tree, &aside).unwrap();
                std::os::unix::fs::symlink(&aside, &self.tree).unwrap();
            }
            _ => {
                git::remove_worktree_keep_branch(project, &self.tree).unwrap();
                git::ok(project, &["branch", "-D", &self.branch]).unwrap();
            }
        }
    }

    fn assert_reported(&self, core: &Core, reported: &str) {
        let events = core.store.events_since(&self.id, 0, 100).unwrap();
        let found = events.iter().any(|event| {
            event.kind == "notice"
                && event.payload["text"]
                    .as_str()
                    .is_some_and(|text| text.contains(reported))
        });
        assert!(found, "{reported}: {events:?}");
        assert_eq!(
            core.load_session_branch(&self.id).unwrap().branch,
            self.branch
        );
    }

    fn assert_usable(&self, core: &Core, obstacle: &str) {
        let session = core.session_worktree(&self.id, &self.project);
        match obstacle {
            "upstream" => assert_eq!(session.unwrap(), self.compact),
            "occupied" | "symlink" => assert_eq!(session.unwrap(), self.tree),
            "foreign" => {
                let error = session.unwrap_err().to_string();
                assert!(error.contains("different project"), "{error}");
                let branch = git::worktree_branch(&self.tree).unwrap();
                assert_eq!(branch, "foreign-checkout");
            }
            _ => {
                let error = session.unwrap_err().to_string();
                assert!(error.contains("restore its Git ref"), "{error}");
            }
        }
    }
}

#[test]
fn refused_legacy_resources_are_left_intact_and_reported() {
    for (obstacle, reported) in [
        ("upstream", "has an upstream"),
        ("occupied", "is occupied"),
        ("foreign", "belongs to another repository"),
        ("symlink", "is a symlink"),
        ("missing-ref", "restore its Git ref"),
    ] {
        let session = Refused::new();
        session.obstruct(obstacle);
        let branches = git::branches(&session.project, "").unwrap();

        let core = Core::open(&session.root.join("state"), config()).unwrap();

        session.assert_reported(&core, reported);
        let now = git::branches(&session.project, "").unwrap();
        assert_eq!(now, branches, "{obstacle}");
        session.assert_usable(&core, obstacle);
        let now = git::branches(&session.project, "").unwrap();
        assert_eq!(now, branches, "{obstacle}");
    }
}
