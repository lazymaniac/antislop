//! The references that keep a session's former work.
use super::*;
use crate::hash;
use crate::lean::core::plan::helpers::legacy_base_name;
use crate::lean::store::runtime_names::CheckoutIdentity;
use std::collections::BTreeSet;

impl Resources {
    /// These references outlive checkouts and branches, so they are found by
    /// what the records name, not by what is left on disk.
    pub(super) fn remove_history(&self, core: &Core, project: &Path) -> Result<()> {
        let existing = git::view_history_commits(project)?;
        let views = self.view_references(core)?;
        let views = views.into_iter().filter(|view| existing.contains_key(view));
        let session = format!(
            "refs/antislop/session-history/{}/",
            hash(self.conversation.as_bytes())
        );
        let listed = git::ok(project, &["for-each-ref", "--format=%(refname)", &session])?;
        for reference in views.chain(listed.lines().map(str::to_owned)) {
            git::ok(project, &["update-ref", "-d", &reference])?;
        }
        Ok(())
    }

    /// Where a view history of this session can be, whether or not one is.
    fn view_references(&self, core: &Core) -> Result<BTreeSet<String>> {
        let names = self.checkout_names(&core.store)?;
        let mut states = core.store.former_paths(&core.state)?;
        states.push(core.state.clone());
        let named = states.iter().flat_map(|state| {
            let directory = state.join("worktrees");
            names.iter().map(move |name| directory.join(name))
        });
        Ok(named
            .chain(self.paths().cloned())
            .map(|path| git::view_snapshot_ref(&path))
            .collect())
    }

    /// Every name a record gives a checkout of this session. An earlier
    /// version may have released a scratch base without registering it.
    fn checkout_names(&self, store: &Store) -> Result<BTreeSet<String>> {
        let mut names: BTreeSet<String> = self
            .tasks
            .iter()
            .filter_map(|task| Some(legacy_base_name(&task.plan_id, task.spec["id"].as_str()?)))
            .collect();
        for row in store.checkout_owners()? {
            if CheckoutIdentity::decode(&row.identity).is_some_and(|identity| self.owns(&identity))
            {
                names.extend(
                    [Some(row.name), row.target, row.legacy]
                        .into_iter()
                        .flatten(),
                );
            }
        }
        Ok(names)
    }

    fn owns(&self, identity: &CheckoutIdentity) -> bool {
        use CheckoutIdentity::{Base, Resume, View, Writer};
        let has_task = |id: &String| self.tasks.iter().any(|task| &task.id == id);
        match identity {
            CheckoutIdentity::Task { plan, task } => has_task(task) || self.plans.contains(plan),
            Writer { task, .. } | Resume { task, .. } | View { task, .. } => has_task(task),
            Base { plan, .. } => self.plans.contains(plan),
        }
    }
}
