//! Whose repository a checkout belongs to is decided before Git runs in it:
//! `git status` runs programs that the repository's configuration names.
use super::link::{leads_elsewhere, used_by_git};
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
        if !used.keeps_to_its_repository() || !self.is_recorded(&used.repository)? {
            return Ok(Link::Foreign(leads_elsewhere(&used.directory)));
        }
        Ok(match examine(checkout, former) {
            Link::Current(_) => Link::Current(used.repository),
            Link::Former(_) => Link::Former(used.repository),
            link => link,
        })
    }

    /// A project's repository is recorded before its first conversation is.
    fn is_recorded(&self, repository: &Path) -> Result<bool> {
        let identity = repository_identity(repository);
        let mut recorded = self.store.recorded_projects()?.into_values();
        Ok(recorded.any(|recorded| recorded == identity))
    }
}
