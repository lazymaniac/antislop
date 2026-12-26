//! Provider-backed correlation of a launched CLI with the session it wrote.

use serde_json::Value;
use std::fs::File;
use std::io::Read;
use std::path::Path;
use std::time::UNIX_EPOCH;

const MAX_ROLLOUT_BYTES: u64 = 8 * 1024 * 1024;

/// The Codex session that holds `turn`'s prompt. Codex names no session at
/// launch, but its rollout file records the working directory and every
/// prompt, and ours carries the unique turn id. With several matches none is
/// guessed.
pub(super) fn codex_session(
    home: &Path,
    cwd: &Path,
    turn: &str,
    since_ms: i64,
    claimed: &[String],
) -> Option<String> {
    let cwd = cwd.canonicalize().ok()?;
    let mut found = Vec::new();
    let mut directories = vec![(home.join("sessions"), 0)];
    while let Some((directory, depth)) = directories.pop() {
        for entry in std::fs::read_dir(directory).into_iter().flatten().flatten() {
            let path = entry.path();
            let Ok(metadata) = entry.metadata() else {
                continue;
            };
            if metadata.is_dir() {
                if depth < 3 {
                    directories.push((path, depth + 1));
                }
                continue;
            }
            let name = entry.file_name();
            let name = name.to_string_lossy();
            let recent = metadata.modified().is_ok_and(|at| {
                at.duration_since(UNIX_EPOCH)
                    .is_ok_and(|at| at.as_millis() as i64 >= since_ms - 1_000)
            });
            if name.starts_with("rollout-")
                && name.ends_with(".jsonl")
                && recent
                && let Some(id) = rollout_identity(&path, &cwd, turn)
                && !claimed.contains(&id)
                && !found.contains(&id)
            {
                found.push(id);
            }
        }
    }
    (found.len() == 1).then(|| found.remove(0))
}

fn rollout_identity(path: &Path, cwd: &Path, turn: &str) -> Option<String> {
    let mut text = Vec::new();
    File::open(path)
        .ok()?
        .take(MAX_ROLLOUT_BYTES)
        .read_to_end(&mut text)
        .ok()?;
    let text = String::from_utf8_lossy(&text);
    let meta: Value = serde_json::from_str(text.lines().next()?).ok()?;
    let payload = &meta["payload"];
    let same_directory = Path::new(payload["cwd"].as_str()?)
        .canonicalize()
        .ok()?
        .as_path()
        == cwd;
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
        let find = |claimed: &[String]| codex_session(directory.path(), &cwd, "turn-7", 0, claimed);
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
