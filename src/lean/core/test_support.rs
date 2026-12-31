//! Fixtures and reads that the tests of several core modules share.
use super::*;
use crate::lean::paths::RENAMED_FROM;
use crate::lean::store::TurnStatus;
use std::fs;
use std::os::unix::ffi::OsStrExt;

/// Renames a stopped daemon's state directory the way a frontend does.
pub(super) fn rename_state(former: &Path, current: &Path) {
    fs::rename(former, current).unwrap();
    fs::write(current.join(RENAMED_FROM), former.as_os_str().as_bytes()).unwrap();
}

/// Every file below `directory`, also below its subdirectories.
pub(super) fn files_below(directory: &Path) -> Vec<PathBuf> {
    let mut found = Vec::new();
    for entry in fs::read_dir(directory).unwrap() {
        let entry = entry.unwrap();
        if entry.file_type().unwrap().is_dir() {
            found.extend(files_below(&entry.path()));
        } else {
            found.push(entry.path());
        }
    }
    found
}

impl Core {
    #[track_caller]
    pub(in crate::lean) fn open_example(state: &Path) -> Arc<Self> {
        Self::open(state, Config::example()).unwrap()
    }

    /// One conversation in an otherwise empty example state next to the fixture files.
    #[track_caller]
    pub(in crate::lean) fn example_session() -> (tempfile::TempDir, Arc<Self>, String) {
        let directory = tempfile::tempdir().unwrap();
        let core = Self::open_example(&directory.path().join("state"));
        let id = core.store.test_conversation(directory.path()).id;
        (directory, core, id)
    }

    pub(in crate::lean) fn test_spec(
        &self,
        provider: crate::config::ProviderKind,
        binary: PathBuf,
        cwd: PathBuf,
    ) -> agent::Spec {
        agent::Spec {
            provider,
            binary,
            cwd,
            runtime: self.state.clone(),
            args: Vec::new(),
            model: None,
            effort: None,
            add_dirs: Vec::new(),
            resume: None,
        }
    }

    /// Completes `task` with `report`, records an approved final audit of the
    /// result as it is now, and delivers that audit.
    pub(super) fn test_approval(&self, task: &mut Task, report: &str) {
        let (store, plan) = (&self.store, task.plan_id.clone());
        let conversation = store.plan_conversation(&plan).unwrap();
        task.status = status::APPROVED.into();
        task.report = Some(report.into());
        store.update_task(task).unwrap();
        store.test_completion(task, report);
        let scope = store.create_scope(&conversation, "Result").unwrap();
        store
            .bind_plan_scope(&conversation, &plan, &scope.id)
            .unwrap();
        let binding = self.final_audit_binding(&conversation, &plan).unwrap();
        let audit = json!({"plan":plan,"approved":true,"findings":[],"binding":binding});
        store
            .append_event(&conversation, None, Some(&plan), "audit", &audit)
            .unwrap();
        self.deliver_audit(&conversation, &plan);
    }

    fn deliver_audit(&self, conversation: &str, plan: &str) {
        let store = &self.store;
        let report = store
            .add_message(conversation, RUNTIME, "## Independent audit\nApproved")
            .unwrap();
        let turn = store
            .start_turn(
                conversation,
                ORCHESTRATOR,
                "fixture",
                report.seq,
                Some(plan),
            )
            .unwrap();
        store.finish_turn(&turn.id, TurnStatus::Done, None).unwrap();
        let answer = "audit status: complete - all requirements verified";
        store
            .add_message(conversation, ORCHESTRATOR, answer)
            .unwrap();
    }
}
