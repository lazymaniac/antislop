//! Stages the working tree as the content of a commit. Tracked files are
//! updated even beneath ignored directories and only new files are named:
//! NUL path lists preserve literal filenames without OS argument limits.
//! Explicit artifacts are staged after this runtime exclusion.

use super::*;
use crate::lean::agent::clip_tail;
use crate::require;
use std::io::Write;
use std::process::{Output, Stdio};

/// Every source path: the project without the runtime's own directory.
pub(super) const SOURCE: [&str; 3] = ["--", ".", ":(top,exclude).antislop"];

struct Stage<'a> {
    dir: &'a Path,
    index: Option<&'a Path>,
    /// Add what Git can read instead of failing on the first file it cannot.
    tolerant: bool,
}

/// Stages every source change and fails when one file cannot be read.
pub(super) fn stage_source(dir: &Path, index: Option<&Path>) -> Result<()> {
    let stage = Stage {
        dir,
        index,
        tolerant: false,
    };
    stage.run().map(drop)
}

/// Stages what can be read into `index`; returns Git's errors for the rest.
pub(super) fn stage_readable(dir: &Path, index: &Path) -> Result<String> {
    let stage = Stage {
        dir,
        index: Some(index),
        tolerant: true,
    };
    stage.run()
}

impl Stage<'_> {
    fn run(&self) -> Result<String> {
        self.drop_runtime()?;
        let mut errors = self.update_tracked()?;
        errors.push_str(&self.add_new()?);
        Ok(errors)
    }

    fn command(&self) -> Command {
        let mut command = command(self.dir);
        if let Some(index) = self.index {
            command.env("GIT_INDEX_FILE", index);
        }
        if self.tolerant {
            command.env("LC_ALL", "C");
        }
        command
    }

    fn read(&self, args: &[&str]) -> Result<Vec<u8>> {
        let output = self.command().args(args).output()?;
        require(
            output.status.success(),
            &String::from_utf8_lossy(&output.stderr),
        )?;
        Ok(output.stdout)
    }

    fn drop_runtime(&self) -> Result<()> {
        let head = self
            .command()
            .args(["rev-parse", "--verify", "HEAD"])
            .output()?;
        let reset: &[&str] = if head.status.success() {
            &["reset", "-q", "HEAD", "--", ".antislop"]
        } else {
            &[
                "rm",
                "--cached",
                "-r",
                "--ignore-unmatch",
                "--",
                ".antislop",
            ]
        };
        self.read(reset).map(drop)
    }

    /// What tells whether `add --update` has a path to work on. Writers list
    /// the tracked ones. Git lists none of those below a folder whose path is
    /// as long as `.antislop` or longer, so a review lists the changed ones.
    fn updatable(&self) -> &'static [&'static str] {
        if self.tolerant {
            &["diff-files", "--name-only", "-z"]
        } else {
            &["ls-files", "--cached", "-z"]
        }
    }

    // Explicit tracked filenames can make `add --all` reject an ignored
    // ancestor directory. `--update` handles tracked edits and deletions
    // without re-adding ignored paths or recursing into new ignored files.
    fn update_tracked(&self) -> Result<String> {
        // With no tracked paths (including an unborn repository), a scoped
        // `add --update` fails instead of doing nothing.
        if self.read(&[self.updatable(), &SOURCE].concat())?.is_empty() {
            return Ok(String::new());
        }
        let mut add = vec!["add"];
        add.extend(self.ignore_errors());
        add.push("--update");
        add.extend(SOURCE);
        self.add(&add, None)
    }

    fn add_new(&self) -> Result<String> {
        let list: &[&str] = &["ls-files", "--others", "--exclude-standard", "-z"];
        let paths = self.read(&[list, &SOURCE].concat())?;
        if paths.is_empty() {
            return Ok(String::new());
        }
        let mut add = vec!["--literal-pathspecs", "add"];
        add.extend(self.ignore_errors());
        add.extend(["--all", "--pathspec-from-file=-", "--pathspec-file-nul"]);
        self.add(&add, Some(&paths))
    }

    fn ignore_errors(&self) -> Option<&'static str> {
        self.tolerant.then_some("--ignore-errors")
    }

    fn add(&self, args: &[&str], input: Option<&[u8]>) -> Result<String> {
        let mut child = self
            .command()
            .args(args)
            .stdin(input.map_or_else(Stdio::null, |_| Stdio::piped()))
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()?;
        let written = match (child.stdin.take(), input) {
            (Some(mut stdin), Some(input)) => stdin.write_all(input),
            _ => Ok(()),
        };
        let errors = self.added(&child.wait_with_output()?)?;
        written?;
        Ok(errors)
    }

    /// With `--ignore-errors`, 1 says that some files were left out.
    fn added(&self, output: &Output) -> Result<String> {
        let errors = String::from_utf8_lossy(&output.stderr);
        let left_out = self.tolerant && output.status.code() == Some(1);
        require(
            output.status.success() || left_out,
            &clip_tail(&errors, 8000),
        )?;
        Ok(errors.into_owned())
    }
}
