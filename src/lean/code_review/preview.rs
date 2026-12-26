//! The scope each frontend was last shown. A start uses exactly this value,
//! because unreadable files cannot be worked out again from the commit. It
//! lives only in memory.

use super::{Resolved, Scope};
use crate::{Error, Result};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};

/// A resolved scope and what was asked for.
pub struct Preview {
    pub scope: Scope,
    pub resolved: Resolved,
}

/// The frontend's name, `None` for one without, and the project.
type Shown = (Option<String>, String);

#[derive(Default)]
pub struct Previews(Mutex<HashMap<Shown, Arc<Preview>>>);

impl Previews {
    pub fn keep(&self, client: Option<&str>, project: &str, preview: Preview) {
        let mut shown = self.0.lock().expect("review previews mutex");
        shown.insert(key(client, project), Arc::new(preview));
    }

    /// The preview of `client` for `project`, when it is the one of `scope`
    /// and `commit`.
    pub fn shown(
        &self,
        client: Option<&str>,
        project: &str,
        scope: &Scope,
        commit: &str,
    ) -> Result<Arc<Preview>> {
        let shown = self.0.lock().expect("review previews mutex");
        let found = shown.get(&key(client, project));
        let same = found.filter(|found| found.scope == *scope && found.resolved.commit == commit);
        same.cloned()
            .ok_or_else(|| Error::Invalid("check the scope again".into()))
    }
}

fn key(client: Option<&str>, project: &str) -> Shown {
    (client.map(str::to_owned), project.to_owned())
}
