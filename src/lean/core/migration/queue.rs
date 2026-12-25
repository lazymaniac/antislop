use super::*;

pub(super) enum Resource {
    Name(PendingName),
    Session(String),
}

fn resources(pending: Vec<PendingName>) -> Vec<Resource> {
    let mut sessions = BTreeSet::new();
    let mut resources = Vec::new();
    for pending in pending {
        if pending.namespace != Namespace::Session {
            resources.push(Resource::Name(pending));
            continue;
        }
        let conversation = pending
            .identity
            .strip_prefix(&session_branch_identity(""))
            .unwrap_or(&pending.identity)
            .to_owned();
        if sessions.insert(conversation.clone()) {
            resources.push(Resource::Session(conversation));
        }
    }
    resources
}

impl Migration<'_> {
    pub(super) fn settle_sessions(&mut self, reports: &mut Vec<Report>) -> Result<()> {
        for conversation in self.store.conversations()? {
            match self.settle_session(&conversation.id) {
                Ok(()) => {}
                Err(Failure::Interrupted) => return Err(interrupted()),
                Err(Failure::Refused(error)) => reports.push(Report {
                    conversation: Some(conversation.id),
                    text: format!(
                        "could not finish renaming this session's resources: {error}; the next \
                         start retries"
                    ),
                }),
            }
        }
        Ok(())
    }

    fn half_moved_first(&mut self) -> Result<Vec<(bool, Resource)>> {
        let mut pending = resources(self.store.pending_runtime_names()?);
        pending.retain(|resource| !self.waits_for_repair(resource));
        let mut queue: Vec<_> = pending
            .into_iter()
            .map(|resource| (self.half_moved(&resource).unwrap_or(false), resource))
            .collect();
        queue.sort_by_key(|(half_moved, _)| !half_moved);
        Ok(queue)
    }

    pub(super) fn attempt_all(
        &mut self,
        deadline: Instant,
        refusals: &mut Refusals,
    ) -> Result<Vec<Report>> {
        let queue = self.half_moved_first()?;
        for (index, (half_moved, resource)) in queue.iter().enumerate() {
            if !half_moved && Instant::now() >= deadline {
                return self.remaining(&queue[index..]);
            }
            self.attempt(resource, refusals)?;
        }
        Ok(Vec::new())
    }

    fn attempt(&mut self, resource: &Resource, refusals: &mut Refusals) -> Result<()> {
        let outcome = match resource {
            Resource::Name(pending) => self
                .migrate(pending)
                .map(|()| None)
                .map_err(|failure| (pending.clone(), failure)),
            Resource::Session(conversation) => self
                .migrate_session(conversation)
                .map_err(|failure| (self.session_resource(conversation), failure)),
        };
        let (pending, detail) = match outcome {
            Ok(None) => return Ok(()),
            Ok(Some((branch, reason))) => (branch, reason),
            Err((_, Failure::Interrupted)) => return Err(interrupted()),
            Err((pending, Failure::Refused(error))) => (pending, error.to_string()),
        };
        self.store.set_runtime_name_detail(&pending, &detail)?;
        let owner = self.conversation(resource)?;
        refusals
            .entry((owner, detail))
            .or_default()
            .push(pending.name);
        Ok(())
    }

    fn session_resource(&self, conversation: &str) -> PendingName {
        let name = self
            .store
            .runtime_name_of(Namespace::Session, conversation)
            .ok()
            .flatten()
            .map_or_else(|| conversation.to_owned(), |row| row.name);
        PendingName {
            namespace: Namespace::Session,
            identity: conversation.to_owned(),
            target: name.clone(),
            name,
        }
    }
}
