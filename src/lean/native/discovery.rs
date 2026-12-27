//! Provider-backed correlation of a launched CLI with the session it wrote.

use serde_json::Value;
use std::ffi::OsStr;
use std::fs::{File, Metadata};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

const MAX_ROLLOUT_BYTES: u64 = 8 * 1024 * 1024;

/// Where a turn ran. A rename of the state directory leaves `former`, which
/// Codex recorded and which no longer exists.
#[derive(Clone, Copy)]
pub(in crate::lean) struct TurnDirectory<'a> {
    pub(in crate::lean) current: &'a Path,
    pub(in crate::lean) former: Option<&'a Path>,
}

impl<'a> TurnDirectory<'a> {
    pub(in crate::lean) fn unmoved(current: &'a Path) -> Self {
        Self {
            current,
            former: None,
        }
    }
}

/// The Codex session that holds `turn`'s prompt. Codex names no session at
/// launch, but its rollout file records the working directory and every
/// prompt, and ours carries the unique turn id. With several matches none is
/// guessed.
pub(super) fn codex_session(
    home: &Path,
    ran_in: TurnDirectory<'_>,
    turn: &str,
    since_ms: i64,
    claimed: &[String],
) -> Option<String> {
    let current = ran_in.current.canonicalize().ok()?;
    let ran_in = TurnDirectory {
        current: &current,
        ..ran_in
    };
    let mut found = Vec::new();
    for path in recent_rollouts(home, since_ms) {
        if let Some(id) = rollout_identity(&path, ran_in, turn)
            && !claimed.contains(&id)
            && !found.contains(&id)
        {
            found.push(id);
        }
    }
    (found.len() == 1).then(|| found.remove(0))
}

/// Codex files its rollouts by date, three directories below `sessions`.
fn recent_rollouts(home: &Path, since_ms: i64) -> Vec<PathBuf> {
    let mut rollouts = Vec::new();
    let mut directories = vec![(home.join("sessions"), 0)];
    while let Some((directory, depth)) = directories.pop() {
        for entry in std::fs::read_dir(directory).into_iter().flatten().flatten() {
            let Ok(metadata) = entry.metadata() else {
                continue;
            };
            if is_recent_rollout(&entry.file_name(), &metadata, since_ms) {
                rollouts.push(entry.path());
            } else if metadata.is_dir() && depth < 3 {
                directories.push((entry.path(), depth + 1));
            }
        }
    }
    rollouts
}

fn is_recent_rollout(name: &OsStr, metadata: &Metadata, since_ms: i64) -> bool {
    let name = name.to_string_lossy();
    let recent = metadata.modified().is_ok_and(|at| {
        at.duration_since(UNIX_EPOCH)
            .is_ok_and(|at| at.as_millis() as i64 >= since_ms - 1_000)
    });
    !metadata.is_dir() && name.starts_with("rollout-") && name.ends_with(".jsonl") && recent
}

fn rollout_identity(path: &Path, ran_in: TurnDirectory<'_>, turn: &str) -> Option<String> {
    let mut text = Vec::new();
    File::open(path)
        .ok()?
        .take(MAX_ROLLOUT_BYTES)
        .read_to_end(&mut text)
        .ok()?;
    let text = String::from_utf8_lossy(&text);
    let meta: Value = serde_json::from_str(text.lines().next()?).ok()?;
    let payload = &meta["payload"];
    let recorded = Path::new(payload["cwd"].as_str()?);
    // The former directory is gone, so it cannot be resolved.
    let same_directory =
        ran_in.former == Some(recorded) || recorded.canonicalize().ok()? == ran_in.current;
    (meta["type"] == "session_meta" && same_directory && text.contains(turn))
        .then(|| payload["id"].as_str().map(str::to_owned))
        .flatten()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn parked_identity_late_rollout_needs_one_session_holding_the_turn() {
        let directory = tempfile::tempdir().unwrap();
        let cwd = directory.path().join("work");
        let sessions = directory.path().join("sessions/2026/01/02");
        std::fs::create_dir_all(&cwd).unwrap();
        std::fs::create_dir_all(&sessions).unwrap();
        let write = |name: &str, id: &str, at: &Path, prompt: &str| {
            let meta = json!({"type":"session_meta","payload":{"id":id,"cwd":at}});
            std::fs::write(
                sessions.join(format!("rollout-{name}.jsonl")),
                format!("{meta}\n{prompt}\n"),
            )
            .unwrap();
        };
        let ran_in = TurnDirectory::unmoved(&cwd);
        let find =
            |claimed: &[String]| codex_session(directory.path(), ran_in, "turn-7", 0, claimed);
        // Another directory and another turn are not ours, however recent.
        write("a", "elsewhere", directory.path(), "turn-7");
        write("b", "other-turn", &cwd, "turn-8");
        assert_eq!(find(&[]), None);
        write("c", "ours", &cwd, "turn-7");
        assert_eq!(find(&[]).as_deref(), Some("ours"));
        assert_eq!(find(&["ours".into()]), None);
        write("d", "also", &cwd, "turn-7");
        assert_eq!(find(&[]), None, "two candidates must not be guessed");
    }
}
