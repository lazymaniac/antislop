//! Raw reads for measurements: untrimmed output and blob contents.

use super::*;
use crate::lean::agent::clip_tail;
use crate::{invalid, require};
use std::fs::File;
use std::io::{BufRead, BufReader, Read, Seek, Write};
use std::process::{Child, ChildStdout, Output, Stdio};
use std::string::FromUtf8Error;

fn text(output: Output, what: &str) -> Result<String> {
    let reason = String::from_utf8_lossy(&output.stderr).into_owned();
    require(
        output.status.success(),
        &format!("{what}: {}", clip_tail(&reason, 8000)),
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

/// Blobs read one at a time from a running `git cat-file --batch`. Each id is
/// sent only when its content is taken, so no writer can block. Dropping it
/// stops Git.
pub(in crate::lean) struct Blobs {
    dir: PathBuf,
    git: Child,
    answers: BufReader<ChildStdout>,
    /// What Git says went wrong. A file, since Git would block on a full pipe
    /// that nobody reads.
    errors: File,
}

impl Blobs {
    pub(in crate::lean) fn open(dir: &Path) -> Result<Self> {
        let errors = tempfile::tempfile()?;
        let mut git = command(dir)
            .args(["cat-file", "--batch"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(errors.try_clone()?)
            .spawn()?;
        let Some(stdout) = git.stdout.take() else {
            return Err(invalid("git cat-file: no pipes"));
        };
        Ok(Self {
            dir: dir.to_owned(),
            git,
            answers: BufReader::new(stdout),
            errors,
        })
    }

    /// The content of the blob `id`; `None` for a binary one.
    pub(in crate::lean) fn text(&mut self, id: &str) -> Result<Option<String>> {
        match self.content(id) {
            Some(content) => Ok(as_text(content)),
            None => Err(self.failure(id)),
        }
    }

    /// Fails when Git did.
    pub(in crate::lean) fn close(mut self) -> Result<()> {
        if self.git.wait()?.success() {
            return Ok(());
        }
        let dir = self.dir.display().to_string();
        Err(self.failure(&dir))
    }

    fn content(&mut self, id: &str) -> Option<Vec<u8>> {
        let request = format!("{id}\n");
        self.git
            .stdin
            .as_mut()?
            .write_all(request.as_bytes())
            .ok()?;
        let mut header = String::new();
        self.answers.read_line(&mut header).ok()?;
        let size: usize = header.trim_end().rsplit(' ').next()?.parse().ok()?;
        // Git ends the content with a line break of its own.
        let mut content = vec![0; size + 1];
        self.answers.read_exact(&mut content).ok()?;
        content.pop();
        Some(content)
    }

    /// Names what was not read and why, as far as Git tells.
    fn failure(&mut self, unread: &str) -> Error {
        let reason = self.reason().unwrap_or_else(|error| error.to_string());
        let unread = format!("git cat-file: cannot read {unread}");
        invalid(match reason.is_empty() {
            true => unread,
            false => format!("{unread}: {reason}"),
        })
    }

    /// What Git said until it ended, or how it ended when it failed silently.
    fn reason(&mut self) -> Result<String> {
        let status = self.git.wait()?;
        let mut said = Vec::new();
        self.errors.rewind()?;
        self.errors.read_to_end(&mut said)?;
        let said = clip_tail(&String::from_utf8_lossy(&said), 8000);
        let silent = said.is_empty() && !status.success();
        Ok(if silent { status.to_string() } else { said })
    }
}

impl Drop for Blobs {
    fn drop(&mut self) {
        // Errors only if Git is gone already, which is what is wanted.
        let _ = self.git.kill();
        let _ = self.git.wait();
    }
}

fn as_text(content: Vec<u8>) -> Option<String> {
    if content.contains(&0) {
        return None;
    }
    // Valid UTF-8 is taken over, so a large file is not held twice.
    let lossy = |error: FromUtf8Error| String::from_utf8_lossy(error.as_bytes()).into_owned();
    Some(String::from_utf8(content).unwrap_or_else(lossy))
}

/// Contents of blobs in the order asked, all held at once; `None` for a binary
/// one.
pub(in crate::lean) fn blob_texts(dir: &Path, ids: &[&str]) -> Result<Vec<Option<String>>> {
    let mut blobs = Blobs::open(dir)?;
    let texts = ids.iter().map(|id| blobs.text(id)).collect::<Result<_>>()?;
    blobs.close()?;
    Ok(texts)
}

#[cfg(test)]
mod tests;
