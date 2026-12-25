use super::checkout::{Checkout, Found, branch_prefix, inspect};
use super::records::Records;
use super::*;
use std::slice;

enum Step {
    Worktree,
    Branch,
    Records(PathBuf),
}

impl Migration<'_> {
    pub(super) fn owner(&self, pending: &PendingName) -> Result<Option<String>> {
        if pending.namespace == Namespace::Plan {
            return self
                .store
                .runtime_conversation(Some(&pending.identity), None);
        }
        match CheckoutIdentity::decode(&pending.identity) {
            Some(CheckoutIdentity::Task { plan, .. } | CheckoutIdentity::Base { plan, .. }) => {
                self.store.runtime_conversation(Some(&plan), None)
            }
            Some(
                CheckoutIdentity::Writer { task, .. }
                | CheckoutIdentity::Resume { task, .. }
                | CheckoutIdentity::View { task, .. },
            ) => self.store.runtime_conversation(None, Some(&task)),
            None => Ok(None),
        }
    }

    pub(super) fn half_moved(&mut self, resource: &Resource) -> Result<bool> {
        let pending = match resource {
            Resource::Name(pending) => pending,
            Resource::Session(conversation) => return self.session_half_moved(conversation),
        };
        if let Some(records) = self.records(pending)
            && records.already_renamed()?
        {
            return Ok(true);
        }
        if pending.namespace != Namespace::Checkout {
            return Ok(false);
        }
        let directory = worktree_directory(self.state)?;
        if !present(&directory.join(&pending.name))? && present(&directory.join(&pending.target))? {
            return Ok(true);
        }
        let prefix = branch_prefix(&pending.identity)?;
        let conversation = self.owner(pending)?;
        let branches = &self.owning_repository(conversation.as_deref())?.branches;
        Ok(!branches.contains(&format!("{prefix}{}", pending.name))
            && branches.contains(&format!("{prefix}{}", pending.target)))
    }

    pub(super) fn migrate(&mut self, pending: &PendingName) -> std::result::Result<(), Failure> {
        let checkout = self.checkout(pending)?;
        let mut pending = pending.clone();
        if let Some(target) = checkout
            .as_ref()
            .and_then(|checkout| checkout.to.file_name()?.to_str())
        {
            pending.target = target.to_owned();
        }
        let records = self.records(&pending);
        let found = checkout.as_ref().map(inspect).transpose()?;
        let mut done = earlier_steps(found.as_ref(), records.as_ref())?;
        let result = self.complete(
            &pending,
            checkout.as_ref().zip(found),
            records.as_ref(),
            &mut done,
        );
        match result {
            Err(Failure::Refused(error)) => {
                Err(take_back(done, checkout.as_ref(), records.as_ref(), error).into())
            }
            result => result,
        }
    }

    fn complete(
        &mut self,
        pending: &PendingName,
        checkout: Option<(&Checkout, Found)>,
        records: Option<&Records>,
        done: &mut Vec<Step>,
    ) -> std::result::Result<(), Failure> {
        let source = records.map(Records::source).transpose()?.flatten();
        if let Some((checkout, found)) = &checkout {
            self.move_checkout(checkout, found, done)?;
        }
        if let Some((source, records)) = source.zip(records) {
            fs::rename(source, &records.to)?;
            done.push(Step::Records(source.to_owned()));
            self.completed_step()?;
        }
        let checkout = checkout.map(|(checkout, _)| checkout);
        if let Some(checkout) = checkout {
            self.keep_history(checkout)?;
        }
        self.commit(pending, checkout, records)?;
        self.completed_step()
    }

    fn move_checkout(
        &mut self,
        checkout: &Checkout,
        found: &Found,
        done: &mut Vec<Step>,
    ) -> std::result::Result<(), Failure> {
        if found.at_old {
            git::move_worktree(checkout.repository.root()?, &checkout.from, &checkout.to)?;
            done.push(Step::Worktree);
            self.completed_step()?;
        }
        if found.old_branch {
            git::rename_branch(checkout.repository.root()?, &checkout.old, &checkout.new)?;
            done.push(Step::Branch);
            self.completed_step()?;
        }
        Ok(())
    }

    fn keep_history(&mut self, checkout: &Checkout) -> std::result::Result<(), Failure> {
        let former = git::view_snapshot_ref(&checkout.from);
        if let Some(commit) = checkout.repository.histories.get(&former) {
            git::keep_view_history(checkout.repository.root()?, &checkout.to, commit)?;
            self.completed_step()?;
        }
        Ok(())
    }

    fn commit(
        &self,
        pending: &PendingName,
        checkout: Option<&Checkout>,
        records: Option<&Records>,
    ) -> Result<()> {
        let mut paths = Vec::new();
        if let Some(checkout) = checkout {
            paths.push((checkout.from.clone(), checkout.to.clone()));
        }
        if let Some(records) = records
            && present(&records.to)?
        {
            paths.extend(
                records
                    .sources
                    .iter()
                    .map(|source| (source.clone(), records.to.clone())),
            );
        }
        self.store.commit_runtime_move(&RuntimeMove {
            renames: slice::from_ref(pending),
            former_and_current_paths: &paths,
            former_and_current_branch: checkout
                .map(|checkout| (checkout.old.as_str(), checkout.new.as_str())),
            repository: checkout.and_then(|checkout| checkout.repository.identity.as_deref()),
        })
    }
}

fn earlier_steps(found: Option<&Found>, records: Option<&Records>) -> Result<Vec<Step>> {
    let mut done = Vec::new();
    if let Some(found) = found {
        if found.at_new {
            done.push(Step::Worktree);
        }
        if found.new_branch {
            done.push(Step::Branch);
        }
    }
    if let Some(records) = records
        && records.already_renamed()?
        && let Some(source) = records.sources.first()
    {
        done.push(Step::Records(source.clone()));
    }
    Ok(done)
}

fn take_back(
    done: Vec<Step>,
    checkout: Option<&Checkout>,
    records: Option<&Records>,
    error: Error,
) -> Error {
    taken_back(done, error, |step| {
        let undone = match step {
            Step::Worktree => checkout.map(|checkout| {
                git::move_worktree(checkout.repository.root()?, &checkout.to, &checkout.from)
            }),
            Step::Branch => checkout.map(|checkout| {
                git::rename_branch(checkout.repository.root()?, &checkout.new, &checkout.old)
            }),
            Step::Records(source) => records.map(|records| {
                require(!present(&source)?, &occupied(&source))?;
                Ok(fs::rename(&records.to, &source)?)
            }),
        };
        undone.unwrap_or(Ok(()))
    })
}

pub(super) fn taken_back<S>(
    done: Vec<S>,
    error: Error,
    mut undo: impl FnMut(S) -> Result<()>,
) -> Error {
    let mut message = error.to_string();
    for step in done.into_iter().rev() {
        if let Err(failed) = undo(step) {
            message = format!("{message}; it could not be moved back: {failed}");
        }
    }
    Error::Invalid(message)
}
