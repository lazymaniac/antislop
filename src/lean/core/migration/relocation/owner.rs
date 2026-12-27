//! Whose repository a checkout belongs to is decided before Git runs in it:
//! `git status` runs programs that the repository's configuration names.
use super::link::used_by_git;
use super::*;
use crate::lean::paths::repository_identity;

impl Migration<'_> {
    /// `examine`, refused for a checkout Git would take to another repository.
    /// `Current` and `Former` name the repository Git would use.
    pub(super) fn examine_own(&self, checkout: &Path, former: &Path) -> Result<Link> {
        let Some(used) = used_by_git(checkout) else {
            return Ok(match examine(checkout, former) {
                Link::Foreign(why) => Link::Foreign(why),
                _ => Link::Unreachable,
            });
        };
        let identity = repository_identity(&used.repository);
        if !used.keeps_to_its_repository() || !self.own_repositories()?.contains(&identity) {
            let why = "its .git file leads to another repository";
            return Ok(Link::Foreign(why.into()));
        }
        Ok(match examine(checkout, former) {
            Link::Current(_) => Link::Current(used.repository),
            Link::Former(_) => Link::Former(used.repository),
            link => link,
        })
    }

    /// The recorded repositories, and those of conversations' projects for
    /// which none is recorded.
    fn own_repositories(&self) -> Result<&BTreeSet<String>> {
        if let Some(own) = self.own_repositories.get() {
            return Ok(own);
        }
        let recorded = self.store.recorded_projects()?;
        let unrecorded = self
            .store
            .conversation_projects()?
            .into_iter()
            .filter(|project| !recorded.contains_key(project))
            .filter_map(|project| project_identity(Path::new(&project)).ok());
        let own = unrecorded.chain(recorded.values().cloned()).collect();
        Ok(self.own_repositories.get_or_init(|| own))
    }
}
