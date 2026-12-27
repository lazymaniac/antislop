//! Raw reads for measurements: untrimmed output and many blobs at once.

use super::*;
use std::io::{Read, Write};

fn text(output: std::process::Output, what: &str) -> Result<String> {
    let reason = String::from_utf8_lossy(&output.stderr).into_owned();
    crate::require(
        output.status.success(),
        &format!("{what}: {}", crate::lean::agent::clip_tail(&reason, 8000)),
    )?;
    Ok(String::from_utf8_lossy(&output.stdout).into_owned())
}

pub(in crate::lean) fn output_text(dir: &Path, args: &[&str]) -> Result<String> {
    text(git(dir, args)?, "git diff")
}

/// Output of `git diff --check`, which exits with 2 when it reports a line.
pub(in crate::lean) fn check_text(dir: &Path, args: &[&str]) -> Result<String> {
    let output = git(dir, args)?;
    if output.status.code() == Some(2) {
        return Ok(String::from_utf8_lossy(&output.stdout).into_owned());
    }
    text(output, "git diff --check")
}

/// The path from the repository root to `dir`, ending in `/`; empty at the root.
pub(in crate::lean) fn project_prefix(dir: &Path) -> Result<String> {
    ok(dir, &["rev-parse", "--show-prefix"])
}

/// Fails with what Git says when `dir` does not hold `commit`.
pub(in crate::lean) fn require_commit(dir: &Path, commit: &str) -> Result<()> {
    let object = format!("{commit}^{{commit}}");
    ok(dir, &["cat-file", "-e", &object]).map(drop)
}

/// Contents of blobs in the order asked; `None` for a binary one.
pub(in crate::lean) fn blob_texts(dir: &Path, ids: &[&str]) -> Result<Vec<Option<String>>> {
    let mut child = command(dir)
        .args(["cat-file", "--batch"])
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .spawn()?;
    let (stdin, stdout) = (child.stdin.take(), child.stdout.take());
    let (Some(mut stdin), Some(mut stdout)) = (stdin, stdout) else {
        return Err(Error::Invalid("git cat-file: no pipes".into()));
    };
    let request = ids.iter().map(|id| format!("{id}\n")).collect::<String>();
    let mut bytes = Vec::new();
    std::thread::scope(|scope| {
        scope.spawn(move || stdin.write_all(request.as_bytes()));
        stdout.read_to_end(&mut bytes)
    })?;
    crate::require(child.wait()?.success(), "git cat-file failed")?;
    let mut rest = bytes.as_slice();
    ids.iter().map(|id| next_blob(&mut rest, id)).collect()
}

fn next_blob(rest: &mut &[u8], id: &str) -> Result<Option<String>> {
    let missing = || Error::Invalid(format!("git cat-file: cannot read {id}"));
    let end = rest
        .iter()
        .position(|byte| *byte == b'\n')
        .ok_or_else(missing)?;
    let header = String::from_utf8_lossy(&rest[..end]);
    let size = header
        .rsplit(' ')
        .next()
        .and_then(|size| size.parse::<usize>().ok());
    let size = size.ok_or_else(missing)?;
    let blob = rest.get(end + 1..end + 1 + size).ok_or_else(missing)?;
    let text = (!blob.contains(&0)).then(|| String::from_utf8_lossy(blob).into_owned());
    *rest = rest.get(end + size + 2..).unwrap_or_default();
    Ok(text)
}
