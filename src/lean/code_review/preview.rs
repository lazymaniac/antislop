//! What a request that starts work has to match: the scope each frontend was
//! last shown, because unreadable files cannot be worked out again from the
//! commit, and the last preview of a fix of each review, so that the fix takes
//! the groups the user saw. Both live only in memory.

use super::{CHECK_SCOPE_AGAIN, FixPreview, Resolved, Scope};
use crate::{Error, Result};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};

/// Why a fix is refused when what the user was shown is not there any more.
pub const PREVIEW_AGAIN: &str = "preview the fix again";

/// A resolved scope and what was asked for.
pub struct Preview {
    pub scope: Scope,
    pub resolved: Resolved,
}

/// The frontend's name, `None` for one without, and the repository that holds
/// the commit.
type Shown = (Option<String>, String);

#[derive(Default)]
pub struct Previews {
    scopes: Mutex<HashMap<Shown, Arc<Preview>>>,
    /// By the id of the review.
    fixes: Mutex<HashMap<String, Arc<FixPreview>>>,
}

impl Previews {
    pub fn keep(&self, client: Option<&str>, repository: &str, preview: Preview) {
        let mut shown = self.scopes.lock().expect("review previews mutex");
        shown.insert(key(client, repository), Arc::new(preview));
    }

    /// The preview of `client` for `repository`, when it is the one of `scope`
    /// and `commit`.
    pub fn shown(
        &self,
        client: Option<&str>,
        repository: &str,
        scope: &Scope,
        commit: &str,
    ) -> Result<Arc<Preview>> {
        let shown = self.scopes.lock().expect("review previews mutex");
        let found = shown.get(&key(client, repository));
        let same = found.filter(|found| found.scope == *scope && found.resolved.commit == commit);
        same.cloned()
            .ok_or_else(|| Error::Invalid(CHECK_SCOPE_AGAIN.into()))
    }

    pub fn keep_fix(&self, review: &str, preview: Arc<FixPreview>) {
        let mut shown = self.fixes.lock().expect("fix previews mutex");
        shown.insert(review.to_owned(), preview);
    }

    /// The last preview of a fix of `review`, when it is the one of `token`.
    pub fn fix_for(&self, review: &str, token: &str) -> Result<Arc<FixPreview>> {
        let shown = self.fixes.lock().expect("fix previews mutex");
        let same = shown.get(review).filter(|found| found.token == token);
        same.cloned()
            .ok_or_else(|| Error::Invalid(PREVIEW_AGAIN.into()))
    }
}

fn key(client: Option<&str>, repository: &str) -> Shown {
    (client.map(str::to_owned), repository.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fix(token: &str) -> Arc<FixPreview> {
        Arc::new(FixPreview {
            findings: Vec::new(),
            fixes: 0,
            rounds: 0,
            recommendation: None,
            start: "main".into(),
            replaces_plan: false,
            token: token.into(),
        })
    }

    #[test]
    fn only_the_last_preview_of_a_review_is_known() {
        let previews = Previews::default();
        assert!(previews.fix_for("review", "first").is_err());
        previews.keep_fix("review", fix("first"));
        assert_eq!(previews.fix_for("review", "first").unwrap(), fix("first"));
        previews.keep_fix("review", fix("second"));
        assert!(previews.fix_for("review", "first").is_err());
        assert!(previews.fix_for("other", "second").is_err());
    }
}
