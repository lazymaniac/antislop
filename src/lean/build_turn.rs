//! `antislop __build COMMAND`, by which the agents of a code review build and
//! test the project.
//!
//! Many agents work at the same time, in checkouts of their own. If each built
//! the whole project there, and all of them at once, the computer would run out
//! of memory. So the project is built once, by the project's own commands that
//! antislop runs in the *baseline*, a checkout that no agent works in. This
//! command first copies that build output into the checkout of the agent. Then
//! it waits for one of a few *places*, of which each lets one command run. A
//! command that has started and only waits itself, such as a test that hangs,
//! leaves its place to the next one.

mod copy;
#[cfg(test)]
mod tests;

use crate::lean::{daemon, paths, process_tree, terminal};
use crate::{Result, invalid};
use std::collections::HashMap;
use std::fs::File;
use std::os::unix::process::ExitStatusExt;
use std::path::PathBuf;
use std::process::{Child, Command, ExitStatus};
use std::thread;
use std::time::{Duration, Instant};

/// Set for a command that has a place, so that what it starts by this same way
/// waits for no second one.
const HAS_PLACE: &str = "ANTISLOP_BUILD_PLACE";
const WAIT: Duration = Duration::from_millis(200);
/// How often a command that runs is asked whether it has ended.
const POLL: Duration = Duration::from_millis(50);
/// A command keeps its place if it uses a tenth of a processor in such a time.
const WORKS_WITHIN: Duration = Duration::from_secs(10);
/// One build uses several processors, and memory for each of them.
const PROCESSORS_PER_PLACE: usize = 4;

/// What agents put before a command.
pub(crate) fn prefix() -> String {
    let program = std::env::current_exe();
    let program = program.map_or_else(|_| "antislop".into(), |path| path.display().to_string());
    format!("'{}' __build", program.replace('\'', r"'\''"))
}

/// Runs `command` and returns its exit code. What goes wrong before it starts
/// is told and does not keep it from running.
pub fn run(command: &[String]) -> Result<i32> {
    let (program, arguments) = command
        .split_first()
        .ok_or_else(|| invalid("usage: antislop __build COMMAND [ARGUMENTS]"))?;
    let mut child = Command::new(program);
    child.args(arguments).env(HAS_PLACE, "1");
    let mut place = None;
    if std::env::var_os(HAS_PLACE).is_none() {
        if let Err(error) = copy::give_output(&std::env::current_dir()?) {
            tell(&format!("no build output was copied: {error}"));
        }
        match Places::of_this_computer().and_then(|places| places.take()) {
            Ok(taken) => place = Some(taken),
            Err(error) => tell(&format!("this command does not wait for others: {error}")),
        }
    }
    let mut child = child
        .spawn()
        .map_err(|error| invalid(format!("could not start {program}: {error}")))?;
    let status = attend(&mut child, place, WORKS_WITHIN)?;
    // As a shell reports a command that a signal ended.
    let signal = || 128 + status.signal().unwrap_or_default();
    Ok(status.code().unwrap_or_else(signal))
}

/// Waits for the end of `child`, which keeps `place` only while it works.
fn attend(child: &mut Child, mut place: Option<File>, within: Duration) -> Result<ExitStatus> {
    let root = child.id().cast_signed();
    let mut before = HashMap::new();
    while place.is_some() {
        let asked = Instant::now();
        while asked.elapsed() < within {
            if let Some(status) = child.try_wait()? {
                return Ok(status);
            }
            thread::sleep(POLL);
        }
        // Without an answer it is taken to work.
        if let Some(now) = process_tree::processor_times(root) {
            if used_since(&before, &now) < within / 10 {
                place = None;
            }
            before = now;
        }
    }
    Ok(child.wait()?)
}

/// The processor time used between two looks at the same command. A process
/// that has ended meanwhile no longer counts.
fn used_since(before: &HashMap<i32, Duration>, now: &HashMap<i32, Duration>) -> Duration {
    let used = now.iter().map(|(process, time)| {
        let earlier = before.get(process).copied().unwrap_or_default();
        time.saturating_sub(earlier)
    });
    used.sum()
}

fn tell(what: &str) {
    eprintln!("antislop: {what}");
}

/// The places of the user's agents, in all projects. Each is a file; who has
/// its lock has the place, and loses it at the latest when the process ends.
struct Places {
    directory: PathBuf,
    count: usize,
}

impl Places {
    fn of_this_computer() -> Result<Self> {
        let directory = terminal::shared_temporary()?.join("builds");
        daemon::private_directory(&directory)?;
        let processors = thread::available_parallelism().map_or(1, usize::from);
        let count = (processors / PROCESSORS_PER_PLACE).max(1);
        Ok(Self { directory, count })
    }

    /// Waits for a free place, which the caller has until it drops the file.
    fn take(&self) -> Result<File> {
        if let Some(place) = self.free()? {
            return Ok(place);
        }
        tell("waiting until one of the other builds on this computer ends");
        loop {
            thread::sleep(WAIT);
            if let Some(place) = self.free()? {
                return Ok(place);
            }
        }
    }

    fn free(&self) -> Result<Option<File>> {
        for number in 1..=self.count {
            let place = paths::open_lock(&self.directory.join(number.to_string()))?;
            if paths::try_lock(&place) {
                return Ok(Some(place));
            }
        }
        Ok(None)
    }
}
