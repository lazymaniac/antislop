//! Raw reads for measurements: untrimmed output and blob contents.

use super::*;
use std::io::{BufRead, BufReader, Read, Write};
use std::process::{Child, ChildStdout, Stdio};
use std::string::FromUtf8Error;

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

/// Blobs read one at a time from a running `git cat-file --batch`. Each id is
/// sent only when its content is taken, so no writer can block. Dropping it
/// stops Git.
pub(in crate::lean) struct Blobs {
    git: Child,
    answers: BufReader<ChildStdout>,
}

impl Blobs {
    pub(in crate::lean) fn open(dir: &Path) -> Result<Self> {
        let mut git = command(dir)
            .args(["cat-file", "--batch"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()?;
        let Some(stdout) = git.stdout.take() else {
            return Err(Error::Invalid("git cat-file: no pipes".into()));
        };
        let answers = BufReader::new(stdout);
        Ok(Self { git, answers })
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
        self.exit()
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

    /// A failing Git explains a missing answer better than the id does.
    fn failure(&mut self, id: &str) -> Error {
        let missing = Error::Invalid(format!("git cat-file: cannot read {id}"));
        self.exit().err().unwrap_or(missing)
    }

    /// Closes Git's input and waits for it to end.
    fn exit(&mut self) -> Result<()> {
        crate::require(self.git.wait()?.success(), "git cat-file failed")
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
