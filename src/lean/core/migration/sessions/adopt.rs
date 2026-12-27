use super::*;

struct Owned {
    project: String,
    branch: String,
    recorded: bool,
}

impl Migration<'_> {
    pub(in crate::lean::core::migration) fn adopt_sessions(
        &mut self,
        failures: &mut BTreeSet<String>,
    ) {
        for conversation in noted(failures, self.store.conversations()) {
            noted(failures, self.adopt_session(&conversation));
        }
    }

    fn adopt_session(&mut self, conversation: &Conversation) -> Result<()> {
        let id = &conversation.id;
        let started = latest_session_started(self.store, id)?
            .filter(|branch| is_legacy_session_branch(branch, id));
        let registered = self.store.runtime_name_of(Namespace::Session, id)?;
        if registered.is_none()
            && started.is_none()
            && !has_session_resources(self.state, &hash(id.as_bytes()))?
        {
            return Ok(());
        }
        let name = session_name(self.store, self.state, id)?;
        let identity = session_branch_identity(id);
        let planned = self.store.runtime_name_of(Namespace::Session, &identity)?;
        if planned.is_some() {
            return Ok(());
        }
        match self.owned_branch(conversation, &name, started)? {
            Some(owned) if !names::is_compact(&owned.branch) => {
                self.plan_branch(id, &identity, &owned)
            }
            _ => Ok(()),
        }
    }

    fn owned_branch(
        &self,
        conversation: &Conversation,
        name: &str,
        started: Option<String>,
    ) -> Result<Option<Owned>> {
        Ok(match read_record(&self.state.join(RECORDS).join(name))? {
            Some(record) => Some(Owned {
                project: record.project,
                branch: record.branch,
                recorded: true,
            }),
            None => started.map(|branch| Owned {
                project: conversation.project.clone(),
                branch,
                recorded: false,
            }),
        })
    }

    fn plan_branch(&mut self, conversation: &str, identity: &str, owned: &Owned) -> Result<()> {
        let Ok(repository) = self.project_repository(&owned.project) else {
            return Ok(());
        };
        let branch = &owned.branch;
        if repository.root.is_none()
            || self.started_later_elsewhere(conversation, branch)?
            || !repository.branches.contains(branch)
                && (!owned.recorded || self.completed(conversation, branch)?)
        {
            return Ok(());
        }
        let target = self.branch_target(conversation, branch, &repository)?;
        self.store
            .plan_runtime_rename(Namespace::Session, identity, branch, &target)
    }

    fn started_later_elsewhere(&self, conversation: &str, branch: &str) -> Result<bool> {
        Ok(self.store.db().query_row(
            "SELECT EXISTS(SELECT 1 FROM events WHERE conversation_id<>?1 AND kind='session_started' AND json_extract(payload,'$.branch')=?2 AND seq>(SELECT coalesce(max(seq),0) FROM events WHERE conversation_id=?1 AND kind='session_started' AND json_extract(payload,'$.branch')=?2))",
            [conversation, branch],
            |row| row.get(0),
        )?)
    }

    pub(super) fn completed(&self, conversation: &str, branch: &str) -> Result<bool> {
        Ok(self.store.db().query_row(
            "SELECT EXISTS(SELECT 1 FROM events WHERE conversation_id=?1 AND kind='session_completed' AND json_extract(payload,'$.branch')=?2 AND json_extract(payload,'$.cleanup_complete')=1)",
            [conversation, branch],
            |row| row.get(0),
        )?)
    }

    pub(super) fn branch_target(
        &self,
        conversation: &str,
        branch: &str,
        repository: &Repository,
    ) -> Result<String> {
        let digest = hash(conversation.as_bytes());
        for width in names::WIDTHS {
            let suffix = &digest[..width];
            let target = if branch.starts_with("antislop/session/") {
                format!("antislop/session-{suffix}")
            } else {
                names::fit_branch(branch, &format!("-{suffix}"))
            };
            let owner = self.store.runtime_name_owner(Namespace::Session, &target)?;
            if !repository.branches.contains(&target) && owner.is_none() {
                return Ok(target);
            }
        }
        Err(Error::Invalid(format!("no free compact name for {branch}")))
    }

    pub(in crate::lean::core::migration) fn settle_session(
        &mut self,
        conversation: &str,
    ) -> std::result::Result<(), Failure> {
        self.remove_former_record(conversation)?;
        self.announce_branch(conversation)
    }

    fn remove_former_record(&mut self, conversation: &str) -> std::result::Result<(), Failure> {
        let row = self
            .store
            .runtime_name_of(Namespace::Session, conversation)?;
        let Some((former, current)) = row.and_then(|row| Some((row.legacy?, row.name))) else {
            return Ok(());
        };
        let records = self.state.join(RECORDS);
        let former = records.join(former);
        if present(&former)? && present(&records.join(current))? {
            fs::remove_file(former)?;
            sync_directory(&records)?;
            self.completed_step()?;
        }
        Ok(())
    }

    fn announce_branch(&mut self, conversation: &str) -> std::result::Result<(), Failure> {
        if let Some((former, current)) = self.store.renamed_session_branch(conversation)?
            && self.store.conversation(conversation).is_ok()
            && latest_session_started(self.store, conversation)?
                .is_none_or(|branch| branch == former)
        {
            append_session_started(self.store, conversation, &current)?;
            self.completed_step()?;
        }
        Ok(())
    }

    pub(in crate::lean::core::migration) fn session_of_directory(
        &self,
        name: &str,
    ) -> Option<String> {
        if let Ok(Some(owner)) = self.store.runtime_name_owner(Namespace::Session, name) {
            return Some(owner.identity);
        }
        self.store
            .conversations()
            .ok()?
            .into_iter()
            .find(|conversation| hash(conversation.id.as_bytes()) == name)
            .map(|conversation| conversation.id)
    }
}
