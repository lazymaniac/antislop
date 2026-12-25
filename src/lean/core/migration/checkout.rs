use super::*;

pub(super) struct Checkout {
    pub(super) from: PathBuf,
    pub(super) to: PathBuf,
    pub(super) old: String,
    pub(super) new: String,
    pub(super) repository: Rc<Repository>,
}

pub(super) struct Found {
    pub(super) at_old: bool,
    pub(super) at_new: bool,
    pub(super) old_branch: bool,
    pub(super) new_branch: bool,
}

pub(super) fn branch_prefix(identity: &str) -> Result<&'static str> {
    match CheckoutIdentity::decode(identity) {
        Some(CheckoutIdentity::Base { .. } | CheckoutIdentity::Resume { .. }) => {
            Ok("antislop/combine-")
        }
        Some(_) => Ok("antislop/"),
        None => Err(Error::Invalid("unreadable registry identity".into())),
    }
}

pub(super) fn occupied(path: &Path) -> String {
    format!("the new path {} is occupied", path.display())
}

pub(super) fn refuse_symlink(path: &Path) -> Result<()> {
    require(
        !fs::symlink_metadata(path).is_ok_and(|metadata| metadata.file_type().is_symlink()),
        &format!("{} is a symlink", path.display()),
    )
}

impl Migration<'_> {
    pub(super) fn checkout(&mut self, pending: &PendingName) -> Result<Option<Checkout>> {
        if pending.namespace != Namespace::Checkout {
            return Ok(None);
        }
        let prefix = branch_prefix(&pending.identity)?;
        let conversation = self.owner(pending)?;
        let repository = self.owning_repository(conversation.as_deref())?;
        let directory = worktree_directory(self.state)?;
        let target = self.unused_target(pending, prefix, &directory, &repository.branches)?;
        Ok(Some(Checkout {
            from: directory.join(&pending.name),
            to: directory.join(&target),
            old: format!("{prefix}{}", pending.name),
            new: format!("{prefix}{target}"),
            repository,
        }))
    }

    fn unused_target(
        &self,
        pending: &PendingName,
        prefix: &str,
        directory: &Path,
        branches: &BTreeSet<String>,
    ) -> Result<String> {
        let taken = |name: &str| branches.contains(&format!("{prefix}{name}"));
        if !taken(&pending.name)
            || !taken(&pending.target)
            || present(&directory.join(&pending.target))?
        {
            return Ok(pending.target.clone());
        }
        runtime_names::retarget(self.store, pending.namespace, &pending.identity, |name| {
            Ok(taken(name) || present(&directory.join(name))?)
        })
    }
}

pub(super) fn inspect(checkout: &Checkout) -> Result<Found> {
    let Checkout { from, to, old, .. } = checkout;
    refuse_symlink(from)?;
    refuse_symlink(to)?;
    let found = Found {
        at_old: present(from)?,
        at_new: present(to)?,
        old_branch: checkout.repository.branches.contains(old),
        new_branch: checkout.repository.branches.contains(&checkout.new),
    };
    require(!(found.at_old && found.at_new), &occupied(to))?;
    require(
        !(found.old_branch && found.new_branch),
        &format!("both {old} and {} exist; nothing was changed", checkout.new),
    )?;
    if found.at_old || found.at_new {
        inspect_directory(checkout, if found.at_old { from } else { to })?;
    }
    require_not_checked_out_elsewhere(checkout)?;
    Ok(found)
}

fn require_not_checked_out_elsewhere(checkout: &Checkout) -> Result<()> {
    let Checkout { from, to, old, .. } = checkout;
    let checked_out = &checkout.repository.checked_out;
    match checked_out.get(&format!("refs/heads/{old}")) {
        Some(at) => require(
            at == from || at == to,
            &format!("{old} is checked out at {}", at.display()),
        ),
        None => Ok(()),
    }
}

fn inspect_directory(checkout: &Checkout, directory: &Path) -> Result<()> {
    require_repository(&checkout.repository, directory)?;
    let shown = directory.display();
    let branch = checked_out_branch(directory)?;
    require(
        branch == checkout.old || branch == checkout.new,
        &format!("{shown} is on branch {branch}, not {}", checkout.old),
    )?;
    require(
        checkout.repository.branches.contains(&branch),
        &format!("branch {branch} of {shown} is missing"),
    )
}
