use super::*;

/// Explicit artifact outputs can have any file format and live in ignored
/// directories, including runtime state. Hidden names are valid; traversal,
/// repository metadata and runtime internals are not.
pub(crate) fn validate_artifact_output(output: &str) -> Result<()> {
    let path = std::path::Path::new(output);
    let parts: Vec<_> = output.split('/').collect();
    crate::require(
        !output.is_empty()
            && path
                .components()
                .all(|part| matches!(part, std::path::Component::Normal(_)))
            && parts
                .iter()
                .all(|part| !part.is_empty() && !matches!(*part, "." | ".."))
            && !output.contains(['*', '?', '['])
            && !output.chars().any(char::is_control),
        &format!("outputs must be explicit relative file paths: {output}"),
    )?;
    crate::require(
        !parts.iter().any(|part| {
            [".git", ".hg", ".svn"]
                .iter()
                .any(|name| part.eq_ignore_ascii_case(name))
        }) && !(parts
            .first()
            .is_some_and(|part| part.eq_ignore_ascii_case(".antislop"))
            && parts.get(1).is_some_and(|part| {
                [
                    "worktrees",
                    "sessions",
                    "content",
                    "sources",
                    "locks",
                    "core.db",
                    "core.db-wal",
                    "core.db-shm",
                    "core.lock",
                    "core.sock",
                    "daemon.log",
                    "stopped",
                ]
                .iter()
                .any(|name| part.eq_ignore_ascii_case(name))
            })),
        &format!(
            "artifact output cannot replace repository metadata or runtime internals: {output}"
        ),
    )
}
