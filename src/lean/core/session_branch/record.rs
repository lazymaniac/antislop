use crate::hash;
use crate::lean::paths::present;
use crate::lean::store::runtime_names::{self, NameRequest, Namespace};
use crate::lean::*;
use rusqlite::OptionalExtension;

pub(in crate::lean::core) const RECORDS: &str = "session-branches";
pub(in crate::lean::core) const WORKTREES: &str = "session-worktrees";
pub(in crate::lean::core) const MERGES: &str = "session-merges";

#[derive(Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub(in crate::lean::core) struct SessionBranch {
    pub(in crate::lean::core) project: String,
    pub(in crate::lean::core) branch: String,
    pub(in crate::lean::core) worktree: PathBuf,
}

pub(in crate::lean::core) fn session_name(
    store: &Store,
    state: &Path,
    conversation: &str,
) -> Result<String> {
    if let Some(row) = store.runtime_name_of(Namespace::Session, conversation)? {
        return Ok(row.name);
    }
    let legacy = hash(conversation.as_bytes());
    let found = has_session_resources(state, &legacy)?;
    let request = NameRequest::new(Namespace::Session, conversation, None);
    runtime_names::register(store, &request, &legacy, found)
}

pub(in crate::lean::core) fn has_session_resources(state: &Path, name: &str) -> Result<bool> {
    for directory in [RECORDS, WORKTREES, MERGES] {
        if present(&state.join(directory).join(name))? {
            return Ok(true);
        }
    }
    Ok(false)
}

pub(in crate::lean::core) fn is_legacy_session_branch(branch: &str, conversation: &str) -> bool {
    branch.starts_with("antislop/session/") && branch.ends_with(conversation)
}

pub(in crate::lean::core) fn read_record(path: &Path) -> Result<Option<SessionBranch>> {
    let text = match std::fs::read_to_string(path) {
        Ok(text) => text,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error.into()),
    };
    serde_json::from_str(&text).map(Some).map_err(|error| {
        Error::Invalid(format!(
            "invalid session branch record {}: {error}",
            path.display()
        ))
    })
}

pub(in crate::lean::core) fn latest_session_started(
    store: &Store,
    conversation: &str,
) -> Result<Option<String>> {
    Ok(store
        .db()
        .query_row(
            "SELECT json_extract(payload,'$.branch') FROM events WHERE conversation_id=?1 AND kind='session_started' ORDER BY seq DESC LIMIT 1",
            [conversation],
            |row| row.get(0),
        )
        .optional()?
        .flatten())
}

pub(in crate::lean::core) fn append_session_started(
    store: &Store,
    conversation: &str,
    branch: &str,
) -> Result<()> {
    store.append_event(
        conversation,
        None,
        None,
        "session_started",
        &json!({"branch": branch}),
    )?;
    Ok(())
}
