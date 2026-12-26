use super::*;

impl Migration<'_> {
    pub(super) fn adopt(&mut self) -> BTreeSet<String> {
        let mut failures = BTreeSet::new();
        let mut candidates = noted(&mut failures, checkout_directories(self.state));
        let mut projects: BTreeSet<String> =
            noted(&mut failures, self.store.conversation_projects())
                .into_iter()
                .collect();
        projects.extend(noted(&mut failures, self.store.recorded_projects()).into_keys());
        for project in projects {
            let Ok(repository) = self.repository(&project) else {
                continue;
            };
            candidates.extend(
                branch_checkout_names(&repository.branches)
                    .map(|name| name.strip_prefix("combine-").unwrap_or(name).to_owned()),
            );
        }
        candidates.extend(noted(&mut failures, self.views_with_retained_history()));
        let bases = noted(&mut failures, self.legacy_base_identities(&candidates));
        for name in &candidates {
            noted(&mut failures, self.adopt_scratch(name, &bases));
        }
        for plan in noted(&mut failures, self.store.plan_ids()) {
            noted(&mut failures, self.adopt_plan_base(&plan));
        }
        noted(&mut failures, adopt_checkouts(self.store, candidates));
        self.adopt_sessions(&mut failures);
        failures
    }

    fn views_with_retained_history(&mut self) -> Result<Vec<String>> {
        let directory = worktree_directory(self.state)?;
        let mut names = Vec::new();
        for (project, cwd) in self.store.run_directories()? {
            if cwd.parent() != Some(directory.as_path()) || present(&cwd)? {
                continue;
            }
            let retained = self.project_repository(&project).is_ok_and(|repository| {
                repository
                    .histories
                    .contains_key(&git::view_snapshot_ref(&cwd))
            });
            if retained && let Some(name) = cwd.file_name().and_then(|name| name.to_str()) {
                names.push(name.to_owned());
            }
        }
        Ok(names)
    }

    /// Empty unless a candidate needs it, because it reads every task specification.
    fn legacy_base_identities(
        &self,
        candidates: &BTreeSet<String>,
    ) -> Result<BTreeMap<String, String>> {
        if !self.has_unowned_base(candidates)? {
            return Ok(BTreeMap::new());
        }
        Ok(self
            .store
            .plan_spec_ids()?
            .iter()
            .map(|(plan, spec)| {
                (
                    legacy_base_name(plan, spec),
                    CheckoutIdentity::base(plan, spec),
                )
            })
            .collect())
    }

    fn has_unowned_base(&self, candidates: &BTreeSet<String>) -> Result<bool> {
        for name in candidates.iter().filter(|name| is_legacy_base_name(name)) {
            let owner = self.store.runtime_name_owner(Namespace::Checkout, name)?;
            if owner.is_none() {
                return Ok(true);
            }
        }
        Ok(false)
    }

    fn adopt_scratch(&self, name: &str, bases: &BTreeMap<String, String>) -> Result<()> {
        let (identity, label) = if let Some(identity) = bases.get(name) {
            (identity.clone(), "base")
        } else if let Some(identity) = self.resume_identity(name)? {
            (identity, "resume")
        } else {
            return Ok(());
        };
        let request = NameRequest::new(Namespace::Checkout, &identity, Some(label));
        self.adopt_name(&request, name)
    }

    fn resume_identity(&self, name: &str) -> Result<Option<String>> {
        let Some((task, generation)) = name
            .strip_prefix("resume-")
            .and_then(|rest| rest.rsplit_once("-g"))
        else {
            return Ok(None);
        };
        let Ok(generation) = generation.parse() else {
            return Ok(None);
        };
        Ok(self
            .store
            .runtime_conversation(None, Some(task))?
            .map(|_| CheckoutIdentity::resume(task, generation)))
    }

    fn adopt_plan_base(&self, plan: &str) -> Result<()> {
        let legacy = hash(plan.as_bytes());
        if present(&self.state.join("plan-bases").join(&legacy))? {
            self.adopt_name(&NameRequest::new(Namespace::Plan, plan, None), &legacy)?;
        }
        Ok(())
    }

    fn adopt_name(&self, request: &NameRequest<'_>, name: &str) -> Result<()> {
        let owner = self.store.runtime_name_owner(request.namespace, name)?;
        if owner.is_none() {
            runtime_names::register(self.store, request, name, true)?;
        }
        Ok(())
    }
}
