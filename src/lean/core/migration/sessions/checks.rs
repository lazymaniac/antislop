use super::*;

impl Migration<'_> {
    fn session_rows(&self, conversation: &str) -> Result<Rows> {
        let directories = self
            .store
            .runtime_name_of(Namespace::Session, conversation)?
            .ok_or_else(|| Error::Invalid(format!("session {conversation} is not registered")))?;
        Ok(Rows {
            directories,
            branch: self
                .store
                .runtime_name_of(Namespace::Session, &session_branch_identity(conversation))?
                .filter(|row| row.target.is_some()),
        })
    }

    fn places(&self, rows: &Rows) -> [Place; 3] {
        let from = &rows.directories.name;
        let to = rows.directories.target.as_ref().unwrap_or(from);
        [WORKTREES, MERGES, RECORDS].map(|directory| {
            let root = self.state.join(directory);
            Place {
                from: root.join(from),
                to: root.join(to),
            }
        })
    }

    pub(in crate::lean::core::migration) fn session_waits_for_repair(
        &self,
        conversation: &str,
    ) -> bool {
        self.session_rows(conversation).is_ok_and(|rows| {
            let [worktree, merge, _] = self.places(&rows);
            [worktree.from, worktree.to, merge.from, merge.to]
                .iter()
                .any(|path| self.store.repair_pending(path))
        })
    }

    pub(in crate::lean::core::migration) fn session_half_moved(
        &mut self,
        conversation: &str,
    ) -> Result<bool> {
        let rows = self.session_rows(conversation)?;
        let [worktree, merge, record] = self.places(&rows);
        if worktree.moved()? || merge.moved()? || record.moving() && present(&record.to)? {
            return Ok(true);
        }
        let Some(branch) = &rows.branch else {
            return Ok(false);
        };
        let project = match read_record(&record.from)? {
            Some(record) => record.project,
            None => self.store.conversation(conversation)?.project,
        };
        let branches = &self.project_repository(&project)?.branches;
        Ok(!branches.contains(&branch.name)
            && branch
                .target
                .as_ref()
                .is_some_and(|target| branches.contains(target)))
    }

    pub(super) fn check_session(&mut self, conversation: &str) -> Result<SessionMove> {
        let rows = self.session_rows(conversation)?;
        let places = self.places(&rows);
        require_safe_places(&places)?;
        let [worktree, merge, record] = places;
        let recorded = read_record(&record.from)?;
        let written = written_record(&record, recorded.is_some())?;
        let mut session = SessionMove {
            rows,
            repository: None,
            worktree,
            merge,
            record,
            recorded,
            written,
            rename: None,
            kept: None,
        };
        session.repository = self.session_repository(conversation, &session)?;
        self.check_branch(conversation, &mut session)?;
        check_checkouts(&session)?;
        check_new_record(&session)?;
        Ok(session)
    }

    fn session_repository(
        &mut self,
        conversation: &str,
        session: &SessionMove,
    ) -> Result<Option<Rc<Repository>>> {
        let directory = match session.worktree.existing()? {
            Some(directory) => Some(directory),
            None => session.merge.existing()?,
        };
        if directory.is_none() && session.rows.branch.is_none() {
            return Ok(None);
        }
        let project = match (&session.recorded, self.store.conversation(conversation)) {
            (Some(record), _) => Some(record.project.clone()),
            (None, Ok(conversation)) => Some(conversation.project),
            (None, Err(_)) => directory
                .map(git::worktree_project)
                .transpose()?
                .map(|project| project.to_string_lossy().into_owned()),
        };
        project
            .map(|project| self.project_repository(&project))
            .transpose()
    }

    fn check_branch(&self, conversation: &str, session: &mut SessionMove) -> Result<()> {
        let Some(row) = &session.rows.branch else {
            return Ok(());
        };
        let (Some(repository), Some(planned)) = (session.repository.clone(), row.target.clone())
        else {
            return Ok(());
        };
        let old = row.name.clone();
        let other = |record: &SessionBranch| record.branch != old && record.branch != planned;
        if session.recorded.as_ref().is_some_and(other) {
            return Ok(());
        }
        let new = self.free_target(conversation, session, planned)?;
        let due = repository.branches.contains(&old);
        let renamed = repository.branches.contains(&new);
        if !due && !renamed && self.completed(conversation, &old)? {
            return Ok(());
        }
        match kept_reason(session, &old, due, renamed)? {
            Some(reason) => session.kept = Some((old, reason)),
            None => session.rename = Some(Rename { old, new, due }),
        }
        Ok(())
    }

    fn free_target(
        &self,
        conversation: &str,
        session: &mut SessionMove,
        planned: String,
    ) -> Result<String> {
        let (Some(repository), Some(row)) = (&session.repository, &session.rows.branch) else {
            return Ok(planned);
        };
        let old = &row.name;
        if !repository.branches.contains(old) || !repository.branches.contains(&planned) {
            return Ok(planned);
        }
        require(
            !session.worktree.moved()?
                && !session.merge.moved()?
                && !session.rewritten_to(&planned),
            &format!("both {old} and {planned} exist; nothing was changed"),
        )?;
        let new = self.branch_target(conversation, old, repository)?;
        self.store
            .plan_runtime_rename(Namespace::Session, &row.identity, old, &new)?;
        if let Some(row) = &mut session.rows.branch {
            row.target = Some(new.clone());
        }
        Ok(new)
    }
}

fn require_safe_places(places: &[Place; 3]) -> Result<()> {
    for place in places {
        if let Some(root) = place.from.parent() {
            refuse_symlink(root)?;
        }
        refuse_symlink(&place.from)?;
        refuse_symlink(&place.to)?;
    }
    for place in &places[..2] {
        require(
            !(place.moving() && present(&place.from)? && present(&place.to)?),
            &occupied(&place.to),
        )?;
    }
    Ok(())
}

fn written_record(record: &Place, recorded: bool) -> Result<Option<SessionBranch>> {
    if !record.moving() || !present(&record.to)? {
        return Ok(None);
    }
    require(recorded, &occupied(&record.to))?;
    read_record(&record.to).map_err(|_| Error::Invalid(occupied(&record.to)))
}

fn kept_reason(
    session: &SessionMove,
    old: &str,
    due: bool,
    renamed: bool,
) -> Result<Option<String>> {
    let Some(repository) = &session.repository else {
        return Ok(None);
    };
    if !due {
        return Ok((!renamed).then(|| {
            format!(
                "persisted session integration branch {old} is missing; restore its Git ref \
                 before retrying"
            )
        }));
    }
    if has_upstream(repository.root()?, old)? {
        return Ok(Some(format!(
            "{old} has an upstream and so an external counterpart"
        )));
    }
    let worktree = &session.worktree;
    Ok(repository
        .checked_out
        .get(&format!("refs/heads/{old}"))
        .filter(|at| **at != worktree.from && **at != worktree.to)
        .map(|at| format!("{old} is checked out at {}", at.display())))
}

fn has_upstream(project: &Path, branch: &str) -> Result<bool> {
    let key = format!("branch.{branch}.merge");
    let found = git::git(project, &["config", "--get", &key])?;
    match found.status.code() {
        Some(0) => Ok(true),
        Some(1) => Ok(false),
        _ => Err(Error::Invalid(format!(
            "cannot read the upstream of {branch}: {}",
            String::from_utf8_lossy(&found.stderr).trim()
        ))),
    }
}

fn check_checkouts(session: &SessionMove) -> Result<()> {
    let Some(repository) = &session.repository else {
        return Ok(());
    };
    if let Some(directory) = session.merge.existing()? {
        require_repository(repository, directory)?;
    }
    let Some(directory) = session.worktree.existing()? else {
        return Ok(());
    };
    require_repository(repository, directory)?;
    let branch = checked_out_branch(directory)?;
    let Some(recorded) = &session.recorded else {
        return Ok(());
    };
    let renaming = session
        .rename
        .as_ref()
        .is_some_and(|rename| branch == rename.old || branch == rename.new);
    require(
        branch == recorded.branch || renaming,
        &format!(
            "{} is on branch {branch}, not {}",
            directory.display(),
            recorded.branch
        ),
    )
}

fn check_new_record(session: &SessionMove) -> Result<()> {
    let Some(recorded) = &session.recorded else {
        return Ok(());
    };
    let Place { from, to } = &session.worktree;
    require(
        recorded.worktree == *from || recorded.worktree == *to,
        "persisted session integration worktree path is invalid",
    )?;
    if !session.record.moving() {
        return Ok(());
    }
    let ours = session.written.as_ref().is_none_or(|written| {
        written.project == recorded.project
            && written.worktree == *to
            && (written.branch == recorded.branch
                || session.rename.as_ref().is_some_and(|rename| {
                    written.branch == rename.old || written.branch == rename.new
                }))
    });
    require(ours, &occupied(&session.record.to))
}
