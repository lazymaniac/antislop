//! Ends an agent CLI together with every process it started. A CLI may run a
//! command in its own process group, and a command it abandons is re-parented
//! to init, so neither the CLI's group nor parent links alone reach them. Each
//! CLI therefore carries a marker in its environment that its descendants
//! inherit; macOS hides the environment of its own platform binaries, so the
//! parent links still count.

use std::collections::HashMap;
use std::path::Path;
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

/// The environment variable that tags an agent CLI and its descendants.
pub(crate) const MARKER: &str = "ANTISLOP_AGENT";

pub(crate) const VALIDATOR_MARKER: &str = "ANTISLOP_VALIDATOR";

/// Validators have a separate durable ownership marker and receive SIGTERM
/// only. They never enter the ordinary agent cleanup's SIGKILL path.
pub(crate) fn validator_marker(state: &Path, operation: &str) -> String {
    format!(
        "{}#{}",
        crate::hash(state.to_string_lossy().as_bytes()),
        crate::hash(operation)
    )
}

pub(crate) fn terminate_validation_leftovers(state: &Path) {
    let prefix = format!(
        "{VALIDATOR_MARKER}={}#",
        crate::hash(state.to_string_lossy().as_bytes())
    );
    let table = processes();
    for pid in tagged(&table, &prefix) {
        if pid <= 1 || pid == std::process::id() as i32 {
            continue;
        }
        // SAFETY: this process carries the private runtime's validator marker.
        unsafe {
            if libc::getpgid(pid) == pid && libc::getpgid(0) != pid {
                libc::kill(-pid, libc::SIGTERM);
            }
            libc::kill(pid, libc::SIGTERM);
        }
    }
}

static NEXT: AtomicU64 = AtomicU64::new(0);

/// A marker unique to one CLI of the daemon owning `state`.
pub(crate) fn marker(state: &Path) -> String {
    let n = NEXT.fetch_add(1, Ordering::Relaxed);
    format!("{}#{}-{n}", state.display(), std::process::id())
}

/// Kills `root` itself, its descendants, and every process tagged with
/// `marker`, including the process group `root` leads. Discovery owns its
/// child end to end, so unlike `kill_descendants` this reaps the root too.
pub(crate) fn kill_tree(root: i32, marker: &str) {
    kill_group(root);
    kill_descendants(Some(root), marker);
    kill(&[root]);
}

pub(crate) fn kill_reaped(root: i32, marker: &str) {
    kill_group(root);
    kill_descendants(None, marker);
}

fn kill_group(root: i32) {
    // The root leads its own process group (discovery spawns with
    // `process_group(0)`), so killing the group reaches descendants that
    // were re-parented to init and whose environment the platform hides
    // from `ps` — parent links and tags alone cannot reach those.
    let own = std::process::id() as i32;
    if root > 1 && root != own {
        // SAFETY: signals only the group the owned child led; ESRCH is
        // harmless when the group already died with the root.
        unsafe {
            if libc::getpgid(0) != root {
                libc::kill(-root, libc::SIGKILL);
            }
        }
    }
}

/// Kills `root`'s descendants and every process tagged with `marker`;
/// `root` itself is left to its owner.
pub(crate) fn kill_descendants(root: Option<i32>, marker: &str) {
    let table = processes();
    let mut doomed = root.map_or_else(Vec::new, |pid| descendants(&table, pid));
    doomed.extend(tagged(&table, &format!("{MARKER}={marker} ")));
    kill(&doomed);
}

/// After a crash: kills what an earlier daemon owning `state` left running.
pub(crate) fn kill_leftovers(state: &Path) {
    // Markers name the canonical directory the daemon runs from.
    let state = state.canonicalize().unwrap_or_else(|_| state.to_path_buf());
    let table = processes();
    kill(&tagged(&table, &format!("{MARKER}={}#", state.display())));
}

struct Process {
    pid: i32,
    ppid: i32,
    /// Command line and, where the system shows it, environment.
    line: String,
}

/// Whether the current process listing contains `fragment` as whole words;
/// used to prove a discovery child and its descendants were reaped. Word
/// matching keeps `sleep 30` from matching an unrelated `sleep 300`.
#[cfg(test)]
pub(crate) fn listing_contains(fragment: &str) -> bool {
    let words: Vec<&str> = fragment.split_whitespace().collect();
    processes().iter().any(|process| {
        let line: Vec<&str> = process.line.split_whitespace().collect();
        line.windows(words.len()).any(|window| window == words)
    })
}

/// Whether a process under `root` is a shell that was given a command to run.
pub(crate) fn runs_a_shell_command(root: i32) -> bool {
    let table = listed(&["-A", "-ww", "-o", "pid=,ppid=,command="]);
    let family = descendants(&table, root);
    table
        .iter()
        .any(|process| family.contains(&process.pid) && is_shell_command(&process.line))
}

fn is_shell_command(line: &str) -> bool {
    let mut words = line.split_whitespace();
    let program = words.next().and_then(|path| path.rsplit('/').next());
    let is_shell =
        program.is_some_and(|name| ["sh", "bash", "zsh", "dash", "fish"].contains(&name));
    is_shell
        && words
            .take_while(|word| word.starts_with('-'))
            .any(|word| word.ends_with('c'))
}

/// The processor time that `root` and each of its descendants has used, by
/// process; `None` when the system does not tell.
pub(crate) fn processor_times(root: i32) -> Option<HashMap<i32, Duration>> {
    let table = listed(&["-A", "-o", "pid=,ppid=,time="]);
    let mut family = descendants(&table, root);
    family.push(root);
    let family = table.iter().filter(|process| family.contains(&process.pid));
    let times: Option<HashMap<_, _>> = family
        .map(|process| {
            let listed = || processor_time(process.line.trim());
            Some((process.pid, exact_time(process.pid).or_else(listed)?))
        })
        .collect();
    times.filter(|times| times.contains_key(&root))
}

/// `ps` tells only whole seconds on Linux, which hides the work of a build made
/// of many short processes; the kernel itself counts finer.
#[cfg(target_os = "linux")]
fn exact_time(process: i32) -> Option<Duration> {
    let stat = std::fs::read_to_string(format!("/proc/{process}/stat")).ok()?;
    // The name of the program comes before these fields and may hold spaces.
    let (_, fields) = stat.rsplit_once(')')?;
    let mut fields = fields.split_whitespace().skip(11);
    let mut ticks = || fields.next()?.parse::<u64>().ok();
    let used = ticks()? + ticks()?;
    // SAFETY: sysconf only reads a constant of the system.
    let in_a_second = u64::try_from(unsafe { libc::sysconf(libc::_SC_CLK_TCK) }).ok()?;
    Some(Duration::from_millis(
        (used * 1000).checked_div(in_a_second)?,
    ))
}

#[cfg(not(target_os = "linux"))]
fn exact_time(_: i32) -> Option<Duration> {
    None
}

/// Reads `[days-][hours:]minutes:seconds[.fraction]`.
fn processor_time(text: &str) -> Option<Duration> {
    let (days, time) = text.split_once('-').unwrap_or(("0", text));
    let mut seconds = 0.0;
    for field in time.split(':') {
        seconds = seconds * 60.0 + field.parse::<f64>().ok()?;
    }
    let days: f64 = days.parse().ok()?;
    Duration::try_from_secs_f64(days * 86_400.0 + seconds).ok()
}

fn processes() -> Vec<Process> {
    listed(listing())
}

fn listed(arguments: &[&str]) -> Vec<Process> {
    let Ok(output) = Command::new("ps").args(arguments).output() else {
        return Vec::new();
    };
    String::from_utf8_lossy(&output.stdout)
        .lines()
        .filter_map(parse)
        .collect()
}

#[cfg(target_os = "macos")]
fn listing() -> &'static [&'static str] {
    &["-A", "-E", "-ww", "-o", "pid=,ppid=,command="]
}

#[cfg(not(target_os = "macos"))]
fn listing() -> &'static [&'static str] {
    &["axeww", "-o", "pid=,ppid=,command="]
}

fn parse(line: &str) -> Option<Process> {
    let mut fields = line.trim_start().splitn(2, ' ');
    let pid = fields.next()?.parse().ok()?;
    let rest = fields.next()?.trim_start();
    let (ppid, command) = rest.split_once(' ').unwrap_or((rest, ""));
    Some(Process {
        pid,
        ppid: ppid.parse().ok()?,
        line: format!("{command} "),
    })
}

fn descendants(table: &[Process], root: i32) -> Vec<i32> {
    let mut found = vec![root];
    let mut next = 0;
    while next < found.len() {
        let parent = found[next];
        found.extend(table.iter().filter(|p| p.ppid == parent).map(|p| p.pid));
        next += 1;
    }
    found.split_off(1)
}

fn tagged(table: &[Process], needle: &str) -> Vec<i32> {
    table
        .iter()
        .filter(|p| p.line.contains(needle))
        .map(|p| p.pid)
        .collect()
}

/// SIGKILLs each process, and the group it leads, never this daemon's own.
fn kill(pids: &[i32]) {
    let own = std::process::id() as i32;
    // SAFETY: getpgid only reads the process table.
    let own_group = unsafe { libc::getpgid(0) };
    for &pid in pids.iter().filter(|&&pid| pid > 1 && pid != own) {
        // SAFETY: signals a process this daemon's CLI started, and the group
        // only when that process leads it.
        unsafe {
            let group = libc::getpgid(pid);
            if group == pid && group != own_group {
                libc::kill(-pid, libc::SIGKILL);
            }
            libc::kill(pid, libc::SIGKILL);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn processor_time_is_read_as_each_system_writes_it() {
        for (text, seconds) in [
            ("0:01.50", 1.5),
            ("75:02.25", 4502.25),
            ("01:02:03", 3723.0),
            ("2-01:00:00", 176_400.0),
        ] {
            let read = processor_time(text).map(|time| time.as_secs_f64());
            assert_eq!(read, Some(seconds), "{text}");
        }
        assert_eq!(processor_time("?"), None);
    }

    #[test]
    fn a_listing_line_gives_pid_parent_and_the_rest() {
        let p = parse("  412   1 python3 - ANTISLOP_AGENT=/s#9-0 HOME=/h").unwrap();
        assert_eq!((p.pid, p.ppid), (412, 1));
        assert!(p.line.contains("ANTISLOP_AGENT=/s#9-0 "));
    }

    #[test]
    fn sweeping_a_reaped_root_does_not_signal_its_pid() {
        use std::os::unix::process::ExitStatusExt;
        let mut bystander = Command::new("sleep").arg("30").spawn().unwrap();
        let pid = bystander.id() as i32;
        kill_reaped(pid, "reaped-root-test");
        // SAFETY: signals only the child spawned above, which is not reaped yet.
        unsafe { libc::kill(pid, libc::SIGTERM) };
        assert_eq!(bystander.wait().unwrap().signal(), Some(libc::SIGTERM));
    }

    #[test]
    fn descendants_follow_parent_links_through_every_generation() {
        let table: Vec<Process> = [(10, 1), (11, 10), (12, 11), (13, 1)]
            .into_iter()
            .map(|(pid, ppid)| Process {
                pid,
                ppid,
                line: String::new(),
            })
            .collect();
        assert_eq!(descendants(&table, 10), vec![11, 12]);
    }

    #[test]
    fn a_shell_with_a_command_is_told_from_other_processes() {
        for line in [
            "/bin/zsh -c source x && make",
            "sh -c make",
            "bash -lc make",
        ] {
            assert!(is_shell_command(line), "{line}");
        }
        for line in [
            "-zsh",
            "/bin/bash",
            "sh run.sh -c",
            "caffeinate -i -t 300",
            "node -c x",
        ] {
            assert!(!is_shell_command(line), "{line}");
        }
        let mut shell = Command::new("sh")
            .args(["-c", "sleep 60; true"])
            .spawn()
            .unwrap();
        assert!(runs_a_shell_command(std::process::id().cast_signed()));
        assert!(!runs_a_shell_command(shell.id().cast_signed()));
        kill_descendants(Some(shell.id().cast_signed()), "of no agent");
        shell.kill().unwrap();
        shell.wait().unwrap();
    }

    #[test]
    fn a_marker_matches_only_its_own_cli() {
        let table = vec![
            parse("20 1 python3 - ANTISLOP_AGENT=/s#9-1 X=1").unwrap(),
            parse("21 1 python3 - ANTISLOP_AGENT=/s#9-12 X=1").unwrap(),
        ];
        assert_eq!(tagged(&table, &format!("{MARKER}=/s#9-1 ")), vec![20]);
        assert_eq!(tagged(&table, &format!("{MARKER}=/s#")), vec![20, 21]);
    }

    #[test]
    fn an_abandoned_command_in_its_own_group_dies_with_its_cli() {
        let dir = tempfile::tempdir().unwrap();
        let marker = marker(dir.path());
        let pid_file = dir.path().join("pid");
        // The grandchild leads its own group and outlives the shell that
        // started it, as a command a CLI gave up on does.
        let mut shell = Command::new("python3")
            .args([
                "-c",
                "import os,subprocess,sys\n\
                 p=subprocess.Popen([sys.executable,'-c','import time;time.sleep(60)'],\
                 start_new_session=True)\nopen(sys.argv[1],'w').write(str(p.pid))",
            ])
            .arg(&pid_file)
            .env(MARKER, &marker)
            .spawn()
            .unwrap();
        shell.wait().unwrap();
        let orphan: i32 = std::fs::read_to_string(&pid_file).unwrap().parse().unwrap();
        // SAFETY: signal 0 only checks that the process exists.
        assert_eq!(unsafe { libc::kill(orphan, 0) }, 0);
        kill_descendants(None, &marker);
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(120);
        // SAFETY: as above.
        while unsafe { libc::kill(orphan, 0) } == 0 && std::time::Instant::now() < deadline {
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        assert_ne!(unsafe { libc::kill(orphan, 0) }, 0, "the orphan survived");
    }
}
