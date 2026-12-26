//! What a start does with reviews: it interrupts those that the previous
//! process left running and removes what belongs to no review any more.

use super::job::announce_progress;
use crate::lean::code_review::{Pin, Private};
use crate::lean::*;
use std::collections::BTreeSet;

const RESTARTED: &str = "the daemon restarted while this review ran";

impl Core {
    /// Returns the conversation and id of each review it interrupted.
    pub(in crate::lean::core) fn mark_running_reviews_interrupted(
        &self,
    ) -> Result<Vec<(String, String)>> {
        let interrupted = self.store.mark_running_reviews_interrupted(RESTARTED)?;
        for (conversation, review) in &interrupted {
            if let Err(error) = announce_progress(self, review) {
                self.notice(conversation, &format!("code review: {error}"));
            }
        }
        Ok(interrupted)
    }

    /// Removes the refs and checkout directories of reviews that no longer
    /// exist, and the private repositories of sessions without a review. A
    /// failure is reported and does not keep the runtime from opening.
    pub(in crate::lean::core) fn remove_review_leftovers(&self) {
        if let Err(error) = remove_leftovers(self) {
            eprintln!("antislop: leftovers of deleted code reviews were not removed: {error}");
        }
    }
}

fn remove_leftovers(core: &Core) -> Result<()> {
    let repositories = repositories(core)?;
    let mut found: BTreeSet<String> = Pin::reviews_on_disk(&core.state)?.into_iter().collect();
    for project in &repositories {
        found.extend(Pin::reviews_holding_refs(project)?);
    }
    let known = core.store.stored_review_ids()?;
    for review in found.difference(&known) {
        remove(core, &repositories, review)?;
    }
    let reviewing = core.store.sessions_with_reviews()?;
    Private::remove_all_but(&core.state, &reviewing)
}

/// The repositories this state has served, each of which may hold a ref.
fn repositories(core: &Core) -> Result<Vec<PathBuf>> {
    let projects = core.store.known_project_paths()?.into_iter();
    let projects = projects.map(PathBuf::from);
    let usable = projects.filter(|path| path.is_absolute() && git::is_repository(path));
    Ok(usable.collect())
}

fn remove(core: &Core, repositories: &[PathBuf], review: &str) -> Result<()> {
    let pin = |repository| Pin {
        repository,
        state: &core.state,
        review,
    };
    for project in repositories {
        pin(project).release()?;
    }
    pin(&core.state).remove_checkout_directories()
}
