//! Whether the configured CLIs can be launched, checked before a team starts
//! and on demand with `antislop doctor`; and which of them the first start picks.

use crate::config::{
    Config, Profile, ProfileChain, ProfileUser, ProviderKind, RoleKind, Settings, WorkKind,
};
use crate::lean::tasks::work_kind_name;
use crate::lean::{agent, launch};
use crate::{Error, Result};
use std::collections::BTreeSet;
use std::iter;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

/// Where `binary` resolves: itself when it names a path, else the first
/// executable of that name on `PATH`.
pub(crate) fn find_executable(binary: &Path) -> Option<PathBuf> {
    let executable = |path: &Path| {
        use std::os::unix::fs::PermissionsExt;
        std::fs::metadata(path)
            .is_ok_and(|metadata| metadata.is_file() && metadata.permissions().mode() & 0o111 != 0)
    };
    if binary.components().count() > 1 {
        return executable(binary).then(|| binary.to_owned());
    }
    std::env::split_paths(&std::env::var_os("PATH")?)
        .map(|dir| dir.join(binary))
        .find(|path| executable(path))
}

/// Why a CLI cannot be launched.
pub(crate) enum LaunchObstacle {
    /// The command and what is wrong with it.
    Executable(String),
    /// The CLI's one-time setup is missing; its launch fails with this error.
    Setup(Error),
}

/// Where `binary` resolves, or why `provider`'s CLI cannot be launched with it.
/// The launch check and the switch to a fallback both ask this. The executable
/// comes first: a machine without the CLI usually lacks its setup too. `setup`
/// is [`launch::setup_ready`], a parameter because tests run with the
/// real checks skipped.
///
/// Gemini's setup is left out, so that single-profile Gemini configurations
/// which start today are not refused; the switch asks for it on top.
pub(crate) fn launch_obstacle(
    provider: ProviderKind,
    binary: &Path,
    setup: &dyn Fn(ProviderKind) -> Result<()>,
) -> std::result::Result<PathBuf, LaunchObstacle> {
    let resolved = find_executable(binary).ok_or_else(|| {
        LaunchObstacle::Executable(format!(
            "`{}`, which is not an executable file or on PATH",
            binary.display()
        ))
    })?;
    if provider == ProviderKind::Agy {
        setup(provider).map_err(LaunchObstacle::Setup)?;
    }
    Ok(resolved)
}

/// The command a profile launches, or why it cannot be launched.
fn profile_command(config: &Config, name: &str) -> std::result::Result<PathBuf, String> {
    let profile = config
        .profiles
        .get(name)
        .ok_or_else(|| format!("profile `{name}` is not configured"))?;
    let provider = config
        .providers
        .get(&profile.provider)
        .ok_or_else(|| format!("provider of profile `{name}` is not configured"))?;
    let (binary, _) =
        crate::config::resolve_command(provider, profile).map_err(|error| error.to_string())?;
    launch_obstacle(profile.provider, &binary, &launch::setup_ready).map_err(|obstacle| {
        match obstacle {
            LaunchObstacle::Executable(missing) => format!("profile `{name}` launches {missing}"),
            LaunchObstacle::Setup(error) => format!("profile `{name}`: {error}"),
        }
    })
}

fn chain_names(chain: ProfileChain) -> Vec<String> {
    iter::once(chain.primary)
        .chain(chain.fallbacks)
        .map(|resolved| resolved.profile)
        .collect()
}

fn chain_problem(config: &Config, chain: &[String]) -> Option<String> {
    chain
        .iter()
        .map(|name| profile_command(config, name).err())
        .collect::<Option<Vec<_>>>()
        .map(|problems| problems.join("; "))
}

pub(in crate::lean) fn preflight(config: &Config) -> Result<()> {
    let shipped = WorkKind::ALL.map(work_kind_name).into_iter();
    let agents = shipped.chain(config.agents.keys().map(String::as_str));
    let problems = launch_problems(config, agents);
    crate::require(problems.is_empty(), &problems.join("; "))
}

/// Why these agents cannot be launched; empty when each has a profile that can.
/// Each problem names the profiles that would launch.
pub(crate) fn launch_problems(
    config: &Config,
    agents: impl IntoIterator<Item = impl AsRef<str>>,
) -> Vec<String> {
    let mut chains = BTreeSet::new();
    for agent in agents {
        for role in [
            RoleKind::Orchestrator,
            RoleKind::Executor,
            RoleKind::Reviewer,
        ] {
            if let Ok(chain) = config.agent_chain(agent.as_ref(), role) {
                chains.insert(chain_names(chain));
            }
        }
    }
    let problems = chains
        .iter()
        .filter_map(|chain| chain_problem(config, chain))
        .collect::<Vec<_>>();
    if problems.is_empty() {
        return problems;
    }
    let working = config
        .profiles
        .keys()
        .filter(|name| profile_command(config, name).is_ok())
        .cloned()
        .collect::<Vec<_>>();
    let hint = if working.is_empty() {
        "no configured profile can be launched; install an agent CLI or correct its command in the settings (C)".to_owned()
    } else {
        format!(
            "profiles that can be launched: {}; choose one of them in the settings (C)",
            working.join(", ")
        )
    };
    problems
        .into_iter()
        .map(|problem| format!("{problem} ({hint})"))
        .collect()
}

/// Whether an agent CLI can work here.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Presence {
    /// What it says about its version.
    Ready(String),
    /// It is installed, but antislop cannot start it yet.
    NeedsSetup,
    Missing,
}

/// Looks for the CLI of every provider, in the order of preference.
pub(in crate::lean) fn look_for_programs(config: &Config) -> Vec<(ProviderKind, Presence)> {
    let look = |provider: ProviderKind| {
        let settings = config.providers.get(&provider);
        let command = settings.and_then(|settings| settings.command.split());
        let found = command.and_then(|(program, _)| find_executable(&program));
        let presence = match found {
            None => Presence::Missing,
            Some(_) if launch::setup_ready(provider).is_err() => Presence::NeedsSetup,
            Some(program) => Presence::Ready(version(&program)),
        };
        (provider, presence)
    };
    // Some of them take a second to tell their version.
    std::thread::scope(|scope| {
        let looking = PREFERRED.map(|provider| scope.spawn(move || look(provider)));
        let found = looking.into_iter().filter_map(|thread| thread.join().ok());
        found.collect()
    })
}

/// The first line `binary --version` prints, waiting at most a few seconds.
fn version(binary: &Path) -> String {
    let child = std::process::Command::new(binary)
        .arg("--version")
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn();
    let mut child = match child {
        Ok(child) => child,
        Err(error) => return format!("cannot run: {error}"),
    };
    let deadline = Instant::now() + Duration::from_secs(15);
    loop {
        match child.try_wait() {
            Ok(Some(_)) => break,
            Ok(None) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(50)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return "--version did not answer within 15 s".into();
            }
        }
    }
    let output = match child.wait_with_output() {
        Ok(output) => output,
        Err(error) => return format!("cannot read --version: {error}"),
    };
    let text = String::from_utf8_lossy(if output.stdout.is_empty() {
        &output.stderr
    } else {
        &output.stdout
    })
    .lines()
    .next()
    .unwrap_or_default()
    .trim()
    .to_owned();
    if text.is_empty() {
        format!("--version printed nothing ({})", output.status)
    } else {
        text
    }
}

/// What the report adds to a profile that nobody uses or others fall back to.
fn role_of(users: &[ProfileUser]) -> String {
    if users.is_empty() {
        return " · not used".into();
    }
    let falling = users.iter().filter_map(|user| match user {
        ProfileUser::Profile(name) => Some(name.as_str()),
        _ => None,
    });
    let falling: Vec<&str> = falling.collect();
    if falling.is_empty() {
        String::new()
    } else {
        format!(" · fallback for {}", falling.join(", "))
    }
}

/// A report on the settings, the state and every profile. Returns whether
/// every profile in use can be launched.
pub fn report(
    project: &Path,
    config_path: &Path,
    state: Option<&Path>,
    out: &mut dyn std::io::Write,
) -> Result<bool> {
    let executable = std::env::current_exe()?;
    writeln!(
        out,
        "antislop {} (build {})",
        env!("CARGO_PKG_VERSION"),
        super::daemon::build_identity(&executable)
            .map(|identity| identity.chars().take(12).collect::<String>())
            .unwrap_or_else(|error| format!("unknown: {error}"))
    )?;
    writeln!(out, "project: {}", project.display())?;
    writeln!(out, "settings: {}", config_path.display())?;
    match state {
        Some(state) => writeln!(out, "state:   {}", state.display())?,
        None => writeln!(out, "state:   none yet; the first chat creates it")?,
    }
    let config = match Settings::load(config_path, state).and_then(|settings| settings.config()) {
        Ok(config) => config,
        Err(error) => {
            writeln!(out, "✗ {error}")?;
            return Ok(false);
        }
    };
    writeln!(out, "profiles:")?;
    let mut healthy = true;
    let mut versions = std::collections::HashMap::new();
    for name in config.profiles.keys() {
        let provider = agent::name(config.profiles[name].provider);
        let users = config.users_of(name);
        let role = role_of(&users);
        match profile_command(&config, name) {
            Ok(binary) => writeln!(
                out,
                "  ✓ {name} ({provider}) {} · {}{role}",
                binary.display(),
                versions
                    .entry(binary.clone())
                    .or_insert_with(|| version(&binary))
            )?,
            Err(problem) => {
                healthy &= users.is_empty();
                writeln!(out, "  ✗ {name} ({provider}): {problem}{role}")?;
            }
        }
    }
    // Not counted as unhealthy: see `launch_obstacle`.
    let gemini = |(name, profile): (&String, &Profile)| {
        profile.provider == ProviderKind::Gemini && !config.users_of(name).is_empty()
    };
    if config.profiles.iter().any(gemini)
        && let Err(error) = launch::setup_ready(ProviderKind::Gemini)
    {
        writeln!(out, "  ! {error}")?;
    }
    for warning in config.warnings() {
        writeln!(out, "  ! {warning}")?;
    }
    writeln!(out, "orchestrator: {}", config.orchestrator.profile)?;
    Ok(healthy)
}

/// The agent CLIs in the order the first start prefers them.
pub(in crate::lean) const PREFERRED: [ProviderKind; 6] = [
    ProviderKind::Codex,
    ProviderKind::Claude,
    ProviderKind::Gemini,
    ProviderKind::Agy,
    ProviderKind::Opencode,
    ProviderKind::Pi,
];

/// The profiles worth offering: those whose CLI can be launched here, and those
/// in use.
pub(in crate::lean) fn usable_profiles(config: &Config) -> Vec<String> {
    let names = config.profiles.keys().cloned();
    let usable =
        |name: &String| profile_command(config, name).is_ok() || !config.users_of(name).is_empty();
    names.filter(usable).collect()
}

/// The shipped profile of the first agent CLI that can work here.
pub(in crate::lean) fn first_ready(config: &Config) -> Option<&'static str> {
    let ready = |provider: &ProviderKind| {
        let command = profile_command(config, agent::name(*provider));
        command.is_ok() && launch::setup_ready(*provider).is_ok()
    };
    PREFERRED.into_iter().find(ready).map(agent::name)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::{Profile, ProviderConfig};
    use std::fs::{self, Permissions};
    use std::os::unix::fs::PermissionsExt;

    #[test]
    fn only_agy_setup_is_part_of_the_launch_check_and_the_executable_comes_first() {
        let setup = |_| Err(Error::Invalid("not set up".into()));
        let absent = Path::new("antislop-no-such-cli");
        for provider in [ProviderKind::Agy, ProviderKind::Gemini] {
            let obstacle = launch_obstacle(provider, absent, &setup);
            assert!(
                matches!(obstacle, Err(LaunchObstacle::Executable(text)) if text.contains("antislop-no-such-cli"))
            );
        }
        let agy = launch_obstacle(ProviderKind::Agy, Path::new("sh"), &setup);
        assert!(
            matches!(agy, Err(LaunchObstacle::Setup(error)) if error.to_string() == "not set up")
        );
        assert!(launch_obstacle(ProviderKind::Gemini, Path::new("sh"), &setup).is_ok());
    }

    #[test]
    fn executables_resolve_by_path_or_on_path() {
        let dir = tempfile::tempdir().unwrap();
        let tool = dir.path().join("tool");
        std::fs::write(&tool, "#!/bin/sh\n").unwrap();
        assert_eq!(find_executable(&tool), None, "not executable yet");
        std::fs::set_permissions(&tool, std::fs::Permissions::from_mode(0o755)).unwrap();
        assert_eq!(find_executable(&tool), Some(tool.clone()));
        assert_eq!(find_executable(&dir.path().join("missing")), None);
        assert!(find_executable(Path::new("sh")).is_some());
        assert_eq!(find_executable(Path::new("antislop-no-such-cli")), None);
    }

    /// A CLI that answers with its version.
    fn cli(directory: &Path, name: &str) -> PathBuf {
        let program = directory.join(name);
        fs::write(&program, "#!/bin/sh\necho 1.0\n").unwrap();
        fs::set_permissions(&program, Permissions::from_mode(0o755)).unwrap();
        program
    }

    /// `agent` and its fallback `backup`, each with a program of its own.
    fn with_backup(main: PathBuf, backup: PathBuf) -> Config {
        let mut config = Config::running(ProviderKind::Codex, main.clone());
        for provider in config.providers.values_mut() {
            provider.command = main.clone().into();
        }
        let agent = config.profiles.get_mut("agent").unwrap();
        let backup = Profile {
            command: Some(backup.into()),
            ..agent.clone()
        };
        agent.fallback = vec!["backup".into()];
        config.profiles.insert("backup".into(), backup);
        config
    }

    #[test]
    fn a_team_whose_cli_is_missing_is_refused_naming_the_profiles_that_launch() {
        let dir = tempfile::tempdir().unwrap();
        let mut config = with_backup(dir.path().join("missing"), cli(dir.path(), "codex"));
        config.profiles.get_mut("agent").unwrap().fallback.clear();
        let problems = launch_problems(&config, ["implementation"]);
        assert!(!problems.is_empty());
        let names_both = |problem: &String| {
            problem.contains("is not an executable file or on PATH")
                && problem.contains("profiles that can be launched: backup")
        };
        assert!(problems.iter().all(names_both), "{problems:?}");
    }

    #[test]
    fn a_chain_is_refused_only_when_none_of_its_profiles_can_launch() {
        let dir = tempfile::tempdir().unwrap();
        let main = dir.path().join("no-main-cli");
        let working = with_backup(main.clone(), "sh".into());
        let problems = launch_problems(&working, ["implementation"]);
        assert_eq!(problems, Vec::<String>::new());
        preflight(&working).unwrap();

        let broken = with_backup(main, dir.path().join("no-backup-cli"));
        let problems = launch_problems(&broken, ["implementation"]);
        assert_eq!(problems.len(), 1, "{problems:?}");
        let error = preflight(&broken).unwrap_err().to_string();
        for text in [&problems[0], &error] {
            for tried in [
                "profile `agent` launches",
                "no-main-cli",
                "profile `backup` launches",
                "no-backup-cli",
            ] {
                assert!(text.contains(tried), "{tried}: {text}");
            }
        }
    }

    #[test]
    fn the_report_names_what_is_missing_among_the_profiles_in_use() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.toml");
        let codex = cli(dir.path(), "codex");
        let missing = dir.path().join("antislop-no-such-cli");
        let report = |backup: &Path| {
            let config = with_backup(codex.clone(), backup.into());
            fs::write(&path, toml::to_string(&config).unwrap()).unwrap();
            let mut out = Vec::new();
            let healthy = report(dir.path(), &path, Some(dir.path()), &mut out).unwrap();
            (healthy, String::from_utf8(out).unwrap())
        };
        let (healthy, text) = report(&codex);
        assert!(healthy, "a warning is not a failure: {text}");
        assert!(text.contains("1.0 · fallback for agent\n"), "{text}");
        assert!(
            text.contains("! profile agent: its fallback backup also runs"),
            "{text}"
        );

        let (healthy, text) = report(&missing);
        assert!(!healthy, "{text}");
        let problem = text.lines().find(|line| line.contains("✗ backup"));
        let problem = problem.unwrap_or_else(|| panic!("{text}"));
        assert!(problem.contains("antislop-no-such-cli"), "{problem}");
        assert!(problem.ends_with(" · fallback for agent"), "{problem}");
    }

    #[test]
    fn every_program_is_looked_for_and_the_first_ready_one_is_chosen() {
        let dir = tempfile::tempdir().unwrap();
        let mut config = Config::shipped().clone();
        for provider in config.providers.values_mut() {
            provider.command = dir.path().join("missing").into();
        }
        let found = look_for_programs(&config);
        assert_eq!(found.len(), 6);
        assert!(
            found
                .iter()
                .all(|(_, presence)| *presence == Presence::Missing)
        );
        assert_eq!(first_ready(&config), None);

        let pi = cli(dir.path(), "pi").into();
        config.providers.get_mut(&ProviderKind::Pi).unwrap().command = pi;
        let found = look_for_programs(&config);
        let ready = Presence::Ready("1.0".into());
        assert!(found.contains(&(ProviderKind::Pi, ready)), "{found:?}");
        assert_eq!(first_ready(&config), Some("pi"));
    }

    #[test]
    fn a_program_that_another_one_starts_passes_the_launch_check() {
        let mut config = Config::running(ProviderKind::Pi, "sh");
        assert!(preflight(&config).is_ok());
        let mut start = |command: &str| {
            let command = crate::config::CommandLine::typed(command).unwrap();
            config
                .providers
                .insert(ProviderKind::Pi, ProviderConfig { command });
            preflight(&config)
        };
        start("sh launch pi").unwrap();
        let error = start("antislop-no-such-pi-wrapper")
            .unwrap_err()
            .to_string();
        assert!(error.contains("antislop-no-such-pi-wrapper"), "{error}");
        assert!(
            error.contains("not an executable file or on PATH"),
            "{error}"
        );
    }
}
