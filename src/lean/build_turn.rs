//! `antislop __build COMMAND`, by which agents build and test the project.
//!
//! Many agents work at the same time, in checkouts of their own. If each built
//! the whole project there, and all of them at once, the computer would run out
//! of memory. So a command waits for one of a few *places*, of which each lets one
//! command run. A command that has started and only waits itself, such
//! as a test that hangs, leaves its place to the next one, and takes one again
//! when it works on. A command that only formats the code waits for none.
//!
//! The command of an agent of a code review that has changed nothing runs in a
//! checkout where the commit is built already. Who has changed something, and every
//! agent of a task, builds in the own checkout, and gets the output of the *baseline*
//! for it, in which antislop runs the project's own commands.

mod built;
mod copy;
mod formatting;
#[cfg(test)]
mod tests;

use crate::lean::{daemon, paths, process_tree, terminal};
use crate::{Result, invalid};
use built::{Built, Supply};
use copy::AgentCheckout;
use formatting::only_formats;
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
/// A command keeps its place if it uses a hundredth of a processor in such a
/// time. On a busy computer one that works gets hardly more.
const WORKS_WITHIN: Duration = Duration::from_secs(10);
const WORKING_SHARE: u32 = 100;
/// How long an agent of a review may run one command. The project's commands have
/// run before, so what it still needs is a few tests and, on a busy computer, a
/// slow build. Only its whole test suite takes longer.
pub(crate) const REVIEW_LIMIT: Duration = Duration::from_secs(30 * 60);
/// How long a command waits where the commit is built before the commit is built
/// in one more checkout. A build takes minutes.
const PATIENCE: Duration = Duration::from_secs(10 * 60);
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
    let prepared = match std::env::var_os(HAS_PLACE) {
        None if !only_formats(command) => Prepared::new(&mut child, command)?,
        _ => Prepared::default(),
    };
    let mut child = child
        .spawn()
        .map_err(|error| invalid(format!("could not start {program}: {error}")))?;
    let status = attend(&mut child, prepared.turn, WORKS_WITHIN, prepared.limit)?;
    drop(prepared.built);
    // As a shell reports a command that a signal ended.
    let signal = || 128 + status.signal().unwrap_or_default();
    Ok(status.code().unwrap_or_else(signal))
}

/// What a command has while it runs.
#[derive(Default)]
struct Prepared {
    turn: Option<Turn>,
    limit: Option<Duration>,
    built: Option<Built>,
}

impl Prepared {
    /// Has the command of an agent start where it finds its build output, and
    /// waits for a place.
    fn new(child: &mut Command, command: &[String]) -> Result<Self> {
        let directory = std::env::current_dir()?;
        let own = AgentCheckout::around(&directory);
        let built = own.as_ref().and_then(|own| prepare(own, command));
        if let (Some(own), Some(built)) = (&own, &built) {
            let directory = built.directory(own, &directory);
            child.env("PWD", &directory).current_dir(directory);
        }
        let turn = Places::of_this_computer().and_then(Turn::wait);
        let turn = turn.inspect_err(|error| {
            tell(&format!("this command does not wait for others: {error}"));
        });
        Ok(Self {
            turn: turn.ok(),
            limit: own.and_then(|own| own.review().map(|_| REVIEW_LIMIT)),
            built,
        })
    }
}

/// Chooses where a command of an agent runs, and puts the build output there.
/// `None` is the agent's own checkout.
fn prepare(own: &AgentCheckout, command: &[String]) -> Option<Built> {
    let supply = Supply {
        most: places(),
        patience: PATIENCE,
    };
    let built = built::take(own, command, supply).unwrap_or_else(|error| {
        tell(&format!("the commit is not built for all agents: {error}"));
        None
    });
    let checkout = built.as_ref().map_or(&own.checkout, |built| {
        let place = built.checkout.display();
        tell(&format!(
            "nothing is changed here, so this runs in {place}, where the same commit is built"
        ));
        &built.checkout
    });
    if let Err(error) = own.supply(checkout) {
        tell(&format!("no build output was copied: {error}"));
    }
    built
}

/// How many builds this computer can run at once.
fn places() -> usize {
    let processors = thread::available_parallelism().map_or(1, usize::from);
    (processors / PROCESSORS_PER_PLACE).max(1)
}

/// Waits for the end of `child`, which keeps its place only while it works and is
/// stopped after `limit`.
fn attend(
    child: &mut Child,
    mut turn: Option<Turn>,
    within: Duration,
    limit: Option<Duration>,
) -> Result<ExitStatus> {
    let root = child.id().cast_signed();
    let started = Instant::now();
    let (mut looked, mut before) = (started, HashMap::new());
    loop {
        if let Some(status) = child.try_wait()? {
            return Ok(status);
        }
        if let Some(limit) = limit.filter(|limit| started.elapsed() >= *limit) {
            return stop(child, limit);
        }
        if let Some(turn) = &mut turn {
            turn.take_again()?;
            if looked.elapsed() >= within {
                // Without an answer it goes on as before.
                if let Some(now) = process_tree::processor_times(root) {
                    turn.works(used_since(&before, &now) >= within / WORKING_SHARE);
                    before = now;
                }
                looked = Instant::now();
            }
        }
        thread::sleep(POLL);
    }
}

fn stop(child: &mut Child, limit: Duration) -> Result<ExitStatus> {
    process_tree::kill_tree(child.id().cast_signed(), "of no agent");
    let minutes = limit.as_secs() / 60;
    tell(&format!(
        "this command was stopped after {minutes} minutes. The project's commands have run on \
         this commit already; use their results, and run single tests only"
    ));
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

/// The place of one command.
struct Turn {
    places: Places,
    place: Option<File>,
    works: bool,
}

impl Turn {
    /// Waits for a place.
    fn wait(places: Places) -> Result<Self> {
        let place = Some(places.take()?);
        Ok(Self {
            places,
            place,
            works: true,
        })
    }

    fn works(&mut self, works: bool) {
        self.works = works;
        if !works {
            self.place = None;
        }
    }

    /// A command that works again runs on meanwhile, but what starts after it
    /// has to wait. It looks more often than those, so that it is the first.
    fn take_again(&mut self) -> Result<()> {
        if self.works && self.place.is_none() {
            self.place = self.places.free()?;
        }
        Ok(())
    }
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
        let count = places();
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
