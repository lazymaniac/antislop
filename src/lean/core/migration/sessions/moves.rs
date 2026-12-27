use super::*;

impl SessionMove {
    pub(super) fn earlier_steps(&self) -> Result<Vec<Step>> {
        let mut done = Vec::new();
        if self.worktree.moved()? {
            done.push(Step::Worktree);
        }
        if self.merge.moved()? {
            done.push(Step::Merge);
        }
        if self.rename.as_ref().is_some_and(|rename| !rename.due) {
            done.push(Step::Branch);
        }
        let rewritten = if self.record.moving() {
            present(&self.record.to)?
        } else {
            self.rename
                .as_ref()
                .is_some_and(|rename| self.rewritten_to(&rename.new))
        };
        if rewritten {
            done.push(Step::Record);
        }
        Ok(done)
    }

    fn moved_paths(&self) -> Vec<(PathBuf, PathBuf)> {
        [&self.worktree, &self.merge, &self.record]
            .into_iter()
            .filter(|place| place.moving())
            .map(|place| (place.from.clone(), place.to.clone()))
            .collect()
    }

    pub(super) fn undo(&self, step: Step) -> Result<()> {
        match step {
            Step::Worktree => {
                git::move_worktree(self.root()?, &self.worktree.to, &self.worktree.from)
            }
            Step::Merge => git::move_worktree(self.root()?, &self.merge.to, &self.merge.from),
            Step::Branch => match &self.rename {
                Some(rename) => git::rename_branch(self.root()?, &rename.new, &rename.old),
                None => Ok(()),
            },
            Step::Record if self.record.moving() => Ok(fs::remove_file(&self.record.to)?),
            Step::Record => match (&self.recorded, &self.rename) {
                (Some(recorded), Some(rename)) => {
                    let former = SessionBranch {
                        branch: rename.old.clone(),
                        ..recorded.clone()
                    };
                    write_record(&self.record.to, &former)
                }
                _ => Ok(()),
            },
        }
    }
}

fn write_record(path: &Path, record: &SessionBranch) -> Result<()> {
    let (Some(directory), Some(name)) = (
        path.parent(),
        path.file_name().and_then(|name| name.to_str()),
    ) else {
        return Err(Error::Invalid("invalid session record path".into()));
    };
    write_synced(directory, name, &serde_json::to_vec(record)?)?;
    sync_directory(directory)
}

impl Migration<'_> {
    pub(super) fn move_session(
        &mut self,
        conversation: &str,
        session: &SessionMove,
        done: &mut Vec<Step>,
    ) -> std::result::Result<(), Failure> {
        self.move_checkouts(session, done)?;
        if let Some(rename) = session.rename.as_ref().filter(|rename| rename.due) {
            git::rename_branch(session.root()?, &rename.old, &rename.new)?;
            done.push(Step::Branch);
            self.completed_step()?;
        }
        if let Some(expected) = session.expected_record()
            && read_record(&session.record.to)?.as_ref() != Some(&expected)
        {
            write_record(&session.record.to, &expected)?;
            done.push(Step::Record);
            self.completed_step()?;
        }
        self.commit_session(conversation, session)
    }

    fn move_checkouts(
        &mut self,
        session: &SessionMove,
        done: &mut Vec<Step>,
    ) -> std::result::Result<(), Failure> {
        for (place, step) in [
            (&session.worktree, Step::Worktree),
            (&session.merge, Step::Merge),
        ] {
            if place.moving() && present(&place.from)? {
                git::move_worktree(session.root()?, &place.from, &place.to)?;
                done.push(step);
                self.completed_step()?;
            }
        }
        Ok(())
    }

    fn commit_session(
        &mut self,
        conversation: &str,
        session: &SessionMove,
    ) -> std::result::Result<(), Failure> {
        let renames: Vec<PendingName> = session
            .rows
            .pending()
            .into_iter()
            .filter(|pending| pending.identity == conversation || session.rename.is_some())
            .collect();
        if renames.is_empty() {
            return Ok(());
        }
        self.store.commit_runtime_move(&RuntimeMove {
            renames: &renames,
            former_and_current_paths: &session.moved_paths(),
            former_and_current_branch: session
                .rename
                .as_ref()
                .map(|rename| (rename.old.as_str(), rename.new.as_str())),
            repository: session
                .repository
                .as_deref()
                .and_then(|repository| repository.identity.as_deref()),
        })?;
        self.completed_step()
    }
}
