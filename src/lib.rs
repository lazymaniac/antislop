// The protocol's `operations!` macro recurses once or twice per request.
#![recursion_limit = "256"]
pub mod config;
pub mod lean;
pub mod transport;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("{0}")]
    Invalid(String),
    #[error(transparent)]
    Io(#[from] std::io::Error),
    #[error(transparent)]
    Json(#[from] serde_json::Error),
    #[error("{}", sql_message(.0))]
    Sql(#[from] rusqlite::Error),
    #[error("cancelled while waiting for another change of the repository's worktrees")]
    Cancelled,
}

/// Agents and users see the cause, not a bare driver message.
fn sql_message(error: &rusqlite::Error) -> String {
    match error {
        rusqlite::Error::QueryReturnedNoRows => {
            "a record this step needs does not exist (any more); \
             read the current state again and retry"
                .into()
        }
        other => other.to_string(),
    }
}
pub type Result<T> = std::result::Result<T, Error>;

pub(crate) fn invalid(error: impl std::fmt::Display) -> Error {
    Error::Invalid(error.to_string())
}

pub fn require(condition: bool, message: &str) -> Result<()> {
    if condition {
        Ok(())
    } else {
        Err(Error::Invalid(message.into()))
    }
}

pub fn hash(bytes: impl AsRef<[u8]>) -> String {
    use sha2::{Digest, Sha256};
    digest_hex(&Sha256::digest(bytes.as_ref()))
}

fn digest_hex(digest: &[u8]) -> String {
    use std::fmt::Write;
    let mut hex = String::with_capacity(digest.len() * 2);
    for byte in digest {
        write!(hex, "{byte:02x}").expect("writing to a String cannot fail");
    }
    hex
}

pub(crate) fn hash_json(value: &(impl serde::Serialize + ?Sized)) -> Result<String> {
    Ok(hash(serde_json::to_vec(value)?))
}

pub fn id() -> String {
    uuid::Uuid::new_v4().to_string()
}

#[cfg(test)]
#[allow(dead_code)]
#[path = "../tests/support/resources.rs"]
mod test_resources;
