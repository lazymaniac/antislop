use crate::hash;
use crate::lean::core::plan::helpers::writer_base_scratch;
use crate::lean::paths::present;
use crate::lean::store::runtime_names::{self, NameRequest, Namespace};
use crate::lean::*;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

impl Core {
    pub(in crate::lean) fn plan_has_integrated_results(&self, plan_id: &str) -> Result<bool> {
        Ok(!self.plan_base_record(plan_id)?.landed.is_empty())
    }

    pub(in crate::lean) fn initial_plan_anchor(
        &self,
        plan_id: &str,
        project: &Path,
    ) -> Result<String> {
        let mut record = self.plan_base_record(plan_id)?;
        if let Some(base) = &record.base
            && git::tree_identity(project, base).is_ok()
        {
            return Ok(base.clone());
        }
        let base = if git::uncommitted(project)?.is_empty() {
            git::head(project)?
        } else {
            git::snapshot(project, git::CommitPurpose::WorkspaceSnapshot)?
        };
        record.base = Some(base.clone());
        self.save_plan_base_record(plan_id, &record)?;
        Ok(base)
    }

    pub(in crate::lean) fn writer_base(
        &self,
        plan_id: &str,
        spec: &TaskContract,
        project: &Path,
    ) -> Result<String> {
        let conversation = self.store.plan_conversation(plan_id)?;
        let operation = self.operation(&conversation)?;
        if let Some(task) = self.store.task_in_plan_by_id(plan_id, &spec.id)? {
            operation.bind_task(&task.id);
        }
        let source = self.locks.source(&conversation);
        let _source = mail::lock_cancellable(&source, &operation.cancel)
            .ok_or_else(|| Error::Invalid("writer allocation cancelled".into()))?;
        require(
            !operation.cancel.load(Ordering::SeqCst),
            "writer allocation cancelled",
        )?;
        let session_tree = self.session_worktree(&conversation, project)?;
        let onto = self.plan_base(plan_id, &session_tree)?;
        // A result that landed is in the project the base was taken from.
        let landed = self.plan_base_record(plan_id)?.landed;
        let changes = self.writer_dependency_changes(plan_id, spec, &landed)?;
        if changes.is_empty() {
            return Ok(onto);
        }
        let scratch =
            writer_base_scratch(&self.store, &self.state, &session_tree, plan_id, &spec.id)?;
        git::combine(&session_tree, &scratch, &onto, &changes).map_err(|error| {
            Error::Invalid(format!(
                "could not combine the results of {} for {}: {error}",
                spec.depends_on.join(", "),
                spec.id
            ))
        })
    }

    fn writer_dependency_changes(
        &self,
        plan_id: &str,
        spec: &TaskContract,
        landed: &[(String, String)],
    ) -> Result<Vec<(String, String)>> {
        Ok(self
            .dependency_tasks(plan_id, spec)?
            .into_iter()
            .filter(|task| {
                !landed
                    .iter()
                    .any(|(id, result)| *id == task.id && task.result.as_ref() == Some(result))
            })
            .filter_map(|task| Some((task.base?, task.result?)))
            .collect())
    }

    /// The commit every task of a plan starts from. A snapshot is a new commit
    /// each time, even of an unchanged tree, so tasks that snapshotted when
    /// they started disagreed about their baseline and kept asking which
    /// commit was authoritative. The first task of the plan fixes it; what the
    /// user changes later stays protected when results are integrated. A
    /// result of the plan landing in the project releases it: tasks starting
    /// afterwards begin from the project that holds that result, since the
    /// result of a conflict repair no longer applies to the old commit.
    fn plan_base(&self, plan_id: &str, project: &Path) -> Result<String> {
        self.initial_plan_anchor(plan_id, project)
    }

    #[cfg(test)]
    pub(in crate::lean) fn record_plan_landing(
        &self,
        plan_id: &str,
        task: &str,
        result: &str,
    ) -> Result<()> {
        self.save_landing(plan_id, task, result, None)
    }

    /// Records that a task's result landed in the project, which releases
    /// the plan's base. Called while integration is serialized.
    pub(in crate::lean) fn record_plan_landing_as(
        &self,
        task: &Task,
        result: &str,
        commit: Option<&str>,
    ) -> Result<()> {
        let landing = TaskLanding {
            generation: task.input_generation,
            round: task.round,
            commit: commit.map(str::to_owned),
        };
        self.save_landing(&task.plan_id, &task.id, result, Some(landing))
    }

    fn save_landing(
        &self,
        plan_id: &str,
        task: &str,
        result: &str,
        landing: Option<TaskLanding>,
    ) -> Result<()> {
        let mut record = self.plan_base_record(plan_id)?;
        record.base = None;
        record.landed.retain(|(id, _)| id != task);
        record.landed.push((task.to_owned(), result.to_owned()));
        match landing {
            Some(landing) => record.landings.insert(task.to_owned(), landing),
            None => record.landings.remove(task),
        };
        self.save_plan_base_record(plan_id, &record)
    }

    pub(in crate::lean) fn task_landing(
        &self,
        task: &Task,
    ) -> Result<Option<(String, Option<String>)>> {
        let mut record = self.plan_base_record(&task.plan_id)?;
        let Some(landing) = record.landings.remove(&task.id).filter(|landing| {
            landing.generation == task.input_generation && landing.round == task.round
        }) else {
            return Ok(None);
        };
        Ok(record
            .landed
            .into_iter()
            .rev()
            .find(|(id, _)| *id == task.id)
            .map(|(_, result)| (result, landing.commit)))
    }

    pub(in crate::lean) fn forget_task_landing(&self, task: &Task) -> Result<()> {
        let mut record = self.plan_base_record(&task.plan_id)?;
        if record.landings.remove(&task.id).is_some() {
            self.save_plan_base_record(&task.plan_id, &record)?;
        }
        Ok(())
    }

    pub(in crate::lean::core) fn plan_base_path(&self, plan_id: &str) -> Result<PathBuf> {
        let directory = self.state.join("plan-bases");
        let legacy = hash(plan_id.as_bytes());
        let name = runtime_names::register(
            &self.store,
            &NameRequest::new(Namespace::Plan, plan_id, None),
            &legacy,
            present(&directory.join(&legacy))?,
        )?;
        Ok(directory.join(name))
    }

    fn plan_base_record(&self, plan_id: &str) -> Result<PlanBase> {
        let path = self.plan_base_path(plan_id)?;
        let text = match std::fs::read_to_string(&path) {
            Ok(text) => text,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                return Ok(PlanBase::default());
            }
            Err(error) => return Err(error.into()),
        };
        serde_json::from_str(&text).map_err(|error| {
            Error::Invalid(format!("invalid plan base {}: {error}", path.display()))
        })
    }

    fn save_plan_base_record(&self, plan_id: &str, record: &PlanBase) -> Result<()> {
        let path = self.plan_base_path(plan_id)?;
        if let Some(directory) = path.parent() {
            std::fs::create_dir_all(directory)?;
        }
        use std::io::Write;
        let mut temporary =
            tempfile::NamedTempFile::new_in(path.parent().expect("plan base parent"))?;
        temporary.write_all(&serde_json::to_vec(record)?)?;
        temporary.as_file().sync_all()?;
        temporary.persist(&path).map_err(|error| error.error)?;
        Ok(())
    }
}

/// A plan's base commit and the task results that have landed since the
/// plan started, each as (task id, result commit).
#[derive(Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct PlanBase {
    #[serde(default)]
    base: Option<String>,
    #[serde(default)]
    landed: Vec<(String, String)>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    landings: BTreeMap<String, TaskLanding>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct TaskLanding {
    generation: i64,
    round: u32,
    commit: Option<String>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lean::core::plan::helpers::resume_scratch;
    use crate::lean::names::is_compact;
    use std::fs::{create_dir_all, read_dir, remove_file, write};
    use std::slice::from_ref;

    fn entries(directory: &Path) -> Vec<String> {
        let mut names: Vec<_> = read_dir(directory)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().into_string().unwrap())
            .collect();
        names.sort();
        names
    }

    fn assert_adopted(core: &Core, namespace: Namespace, legacy: &str) {
        let owner = core
            .store
            .runtime_name_owner(namespace, legacy)
            .unwrap()
            .unwrap();
        assert_eq!(owner.name, legacy);
        assert!(is_compact(owner.target.as_deref().unwrap()));
    }

    #[test]
    fn a_legacy_plan_base_record_is_read_and_updated_in_place() {
        let directory = tempfile::tempdir().unwrap();
        let config = Config::from_toml(include_str!("../../../../examples/antislop.toml")).unwrap();
        let core = Core::open(&directory.path().join("state"), config).unwrap();
        let records = core.state.join("plan-bases");
        create_dir_all(&records).unwrap();
        let legacy = hash("plan".as_bytes());
        write(
            records.join(&legacy),
            r#"{"base":null,"landed":[["first","one"]]}"#,
        )
        .unwrap();

        assert!(core.plan_has_integrated_results("plan").unwrap());
        core.record_plan_landing("plan", "second", "two").unwrap();

        assert_eq!(entries(&records), from_ref(&legacy));
        assert_eq!(core.plan_base_record("plan").unwrap().landed.len(), 2);
        assert_adopted(&core, Namespace::Plan, &legacy);
    }

    #[test]
    fn legacy_scratch_checkouts_and_branches_are_reused() {
        let project = tempfile::tempdir().unwrap();
        let root = project.path();
        git::ok(root, &["init", "--quiet", "-b", "main"]).unwrap();
        write(root.join("initial"), "initial").unwrap();
        let base = git::commit_all(root, git::CommitPurpose::TestFixture).unwrap();
        let state = tempfile::tempdir().unwrap();
        let config = Config::from_toml(include_str!("../../../../examples/antislop.toml")).unwrap();
        let core = Core::open(&state.path().join("state"), config).unwrap();
        let worktrees = core.state.join("worktrees");
        let task = "12345678-1111-4111-8111-111111111111";
        let combine = |spec: &str| format!("base-{}", hash(format!("4:plan{spec}").as_bytes()));

        // An interrupted combine and resume left their checkouts; another
        // combine left only its branch.
        let checkout = combine("checkout");
        let branch_only = combine("branch");
        let resume = format!("resume-{task}-g2");
        for name in [&checkout, &resume] {
            let branch = format!("antislop/combine-{name}");
            git::add_worktree(root, &worktrees.join(name), &branch, &base).unwrap();
        }
        git::ok(
            root,
            &["branch", &format!("antislop/combine-{branch_only}"), &base],
        )
        .unwrap();

        let scratch =
            |spec| writer_base_scratch(&core.store, &core.state, root, "plan", spec).unwrap();
        assert_eq!(scratch("checkout"), worktrees.join(&checkout));
        assert_eq!(scratch("branch"), worktrees.join(&branch_only));
        let resumed = resume_scratch(&core.store, &core.state, root, task, 2).unwrap();
        assert_eq!(resumed, worktrees.join(&resume));
        for name in [&checkout, &branch_only, &resume] {
            assert_adopted(&core, Namespace::Checkout, name);
        }

        // The leftovers are rebuilt under the same name and then removed.
        for path in [scratch("checkout"), scratch("branch"), resumed] {
            git::combine(root, &path, &base, &[]).unwrap();
        }
        assert!(entries(&worktrees).is_empty());
        assert!(git::branches(root, "antislop/").unwrap().is_empty());
        assert_eq!(scratch("checkout"), worktrees.join(&checkout));
    }

    #[test]
    fn a_leftover_scratch_branch_does_not_pin_a_stale_base() {
        let project = tempfile::tempdir().unwrap();
        let root = project.path();
        git::ok(root, &["init", "--quiet", "-b", "main"]).unwrap();
        write(root.join("initial"), "initial").unwrap();
        let stale = git::commit_all(root, git::CommitPurpose::TestFixture).unwrap();
        write(root.join("later"), "later").unwrap();
        let onto = git::commit_all(root, git::CommitPurpose::TestFixture).unwrap();
        let state = tempfile::tempdir().unwrap();
        git::ok(root, &["branch", "antislop/combine-base-leftover", &stale]).unwrap();
        let scratch = state.path().join("base-leftover");
        let lock = root.join(".git/packed-refs.lock");

        write(&lock, "").unwrap();
        let error = git::combine(root, &scratch, &onto, &[]).unwrap_err();
        assert!(error.to_string().contains("branch -D"), "{error}");
        assert!(!scratch.exists());

        remove_file(lock).unwrap();
        let combined = git::combine(root, &scratch, &onto, &[]).unwrap();

        assert_eq!(
            git::tree_identity(root, &combined).unwrap(),
            git::tree_identity(root, &onto).unwrap()
        );
    }

    #[test]
    fn a_failed_legacy_probe_registers_no_name() {
        let directory = tempfile::tempdir().unwrap();
        let config = Config::from_toml(include_str!("../../../../examples/antislop.toml")).unwrap();
        let core = Core::open(&directory.path().join("state"), config).unwrap();

        // A file where the records directory belongs fails the probe with
        // something other than a missing entry; outside a repository git
        // cannot say whether the scratch branch exists.
        write(core.state.join("plan-bases"), "").unwrap();
        assert!(core.plan_base_path("plan").is_err());
        let scratch =
            writer_base_scratch(&core.store, &core.state, directory.path(), "plan", "spec");
        assert!(scratch.is_err());

        let registered: i64 = core
            .store
            .db()
            .query_row("SELECT COUNT(*) FROM runtime_names", [], |row| row.get(0))
            .unwrap();
        assert_eq!(registered, 0);
    }

    #[test]
    fn old_or_corrupt_plan_base_is_reported_without_reinterpreting_it_as_a_commit() {
        let directory = tempfile::tempdir().unwrap();
        let config = Config::from_toml(include_str!("../../../../examples/antislop.toml")).unwrap();
        let core = Core::open(&directory.path().join("state"), config).unwrap();
        let path = core.plan_base_path("plan").unwrap();
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        for raw in ["0123456789012345678901234567890123456789", "{truncated"] {
            std::fs::write(&path, raw).unwrap();
            let error = core.plan_base_record("plan").err().unwrap().to_string();
            assert!(error.contains("invalid plan base"), "{error}");
            assert_eq!(std::fs::read_to_string(&path).unwrap(), raw);
        }
        core.save_plan_base_record(
            "plan",
            &PlanBase {
                base: Some("current".into()),
                landings: Default::default(),
                landed: vec![],
            },
        )
        .unwrap();
        assert_eq!(
            core.plan_base_record("plan").unwrap().base.as_deref(),
            Some("current")
        );
    }
}
