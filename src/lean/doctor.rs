//! Whether the configured CLIs can be launched, checked before a team starts
//! and on demand with `antislop doctor`; and `antislop init`, which writes a
//! first configuration from the CLIs that can.

use crate::config::{Config, Profile, ProfileChain, ProviderKind, RoleKind, WorkKind};
use crate::lean::launch;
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
    let problems = launch_problems(config, WorkKind::ALL);
    crate::require(problems.is_empty(), &problems.join("; "))
}

/// Why the routes of `kinds` cannot be launched; empty when each has a profile
/// that can. Each problem names the profiles that would launch.
pub(crate) fn launch_problems(
    config: &Config,
    kinds: impl IntoIterator<Item = WorkKind>,
) -> Vec<String> {
    let mut chains = BTreeSet::new();
    for kind in kinds {
        for role in [
            RoleKind::Orchestrator,
            RoleKind::Executor,
            RoleKind::Reviewer,
        ] {
            if let Ok(chain) = config.resolve_chain(kind, role) {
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
        "no configured profile can be launched; install a CLI or fix `binary`/`command`".to_owned()
    } else {
        format!(
            "profiles that can be launched: {}; route the work to one of them in the configuration",
            working.join(", ")
        )
    };
    problems
        .into_iter()
        .map(|problem| format!("{problem} ({hint})"))
        .collect()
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

/// A report on the configuration, state and every configured profile.
/// Returns whether every profile can be launched.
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
    writeln!(out, "config:  {}", config_path.display())?;
    match state {
        Some(state) => writeln!(out, "state:   {}", state.display())?,
        None => writeln!(out, "state:   none yet; the first chat creates it")?,
    }
    let config = match Config::load(config_path) {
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
        let provider = super::agent::name(config.profiles[name].provider);
        let users = config
            .profiles
            .iter()
            .filter(|(_, profile)| profile.fallback.contains(name))
            .map(|(user, _)| user.as_str())
            .collect::<Vec<_>>();
        let role = if users.is_empty() {
            String::new()
        } else {
            format!(" · fallback for {}", users.join(", "))
        };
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
                healthy = false;
                writeln!(out, "  ✗ {name} ({provider}): {problem}{role}")?;
            }
        }
    }
    // Not counted as unhealthy: see `launch_obstacle`.
    let gemini = |profile: &Profile| profile.provider == ProviderKind::Gemini;
    if config.profiles.values().any(gemini)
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

/// The CLIs `init` looks for, in the order it prefers them as workers.
const KNOWN: [(&str, ProviderKind); 6] = [
    ("codex", ProviderKind::Codex),
    ("claude", ProviderKind::Claude),
    ("gemini", ProviderKind::Gemini),
    ("agy", ProviderKind::Agy),
    ("opencode", ProviderKind::Opencode),
    ("pi", ProviderKind::Pi),
];

/// The part of the example that hands all reviews to a profile named `review`.
const REVIEW_BY_ANOTHER: &str = "\
# [routing.orchestration]
# reviewer = \"review\"
";

/// A configuration that sends work to `worker` and reviews to `reviewer`,
/// built from the documented example so routing and policy stay current.
fn initial_config(worker: &str, reviewer: &str) -> Result<String> {
    let template = crate::config::EXAMPLE_TOML;
    let providers_start = template
        .find("[providers.")
        .ok_or_else(|| crate::Error::Invalid("example configuration has no providers".into()))?;
    let providers_end = template
        .find("# Profiles select")
        .ok_or_else(|| crate::Error::Invalid("example configuration has no profiles".into()))?;
    let mut providers = String::new();
    for name in [worker, reviewer] {
        let table = format!("[providers.{name}]\nbinary = \"{name}\"\n\n");
        if !providers.contains(&table) {
            providers.push_str(&table);
        }
    }
    let mut text = format!(
        "# Written by `antislop init` from the CLIs found on PATH: {worker} works,\n\
         # {reviewer} reviews. See examples/antislop.toml in the antislop sources\n\
         # for every option; `antislop doctor` checks this file.\n"
    );
    let body = format!(
        "{}{providers}{}",
        &template[..providers_start],
        &template[providers_end..]
    );
    let separate_reviewer = worker != reviewer;
    let mut profile = "";
    let mut inserted_review_profile = false;
    for line in body.lines().skip_while(|line| line.starts_with('#')) {
        if let Some(name) = line
            .strip_prefix("[profiles.")
            .and_then(|rest| rest.strip_suffix(']'))
        {
            profile = name;
        } else if line.starts_with('[') {
            if separate_reviewer && !profile.is_empty() && !inserted_review_profile {
                text.push_str(&format!(
                    "[profiles.review]\nprovider = \"{reviewer}\"\neffort = \"high\"\n\n"
                ));
                inserted_review_profile = true;
            }
            profile = "";
        }
        let line = match line {
            line if !profile.is_empty() && line.starts_with("provider = ") => {
                format!("provider = \"{worker}\"")
            }
            // Model examples name other providers' models.
            line if !profile.is_empty() && line.starts_with("# model = ") => continue,
            line => line.to_owned(),
        };
        text.push_str(&line);
        text.push('\n');
    }
    if separate_reviewer {
        text = text.replace(REVIEW_BY_ANOTHER, &REVIEW_BY_ANOTHER.replace("# ", ""));
    }
    Config::from_toml(&text)?;
    Ok(text)
}

/// `antislop init`: writes `antislop.toml` in `project` for the CLIs found
/// on PATH. Refuses to replace an existing file unless `force`.
pub fn init(project: &Path, force: bool, out: &mut dyn std::io::Write) -> Result<PathBuf> {
    let path = project.join("antislop.toml");
    crate::require(
        force || !path.exists(),
        &format!(
            "{} already exists; edit it, or pass --force to replace it",
            path.display()
        ),
    )?;
    let found = KNOWN
        .iter()
        .filter(|(binary, _)| find_executable(Path::new(binary)).is_some())
        .collect::<Vec<_>>();
    let names = KNOWN.map(|(binary, _)| binary).join(", ");
    let (worker, _) = found.first().ok_or_else(|| {
        crate::Error::Invalid(format!(
            "none of {names} is on PATH; install one and log in first"
        ))
    })?;
    let (reviewer, _) = found.get(1).unwrap_or(&found[0]);
    std::fs::write(&path, initial_config(worker, reviewer)?)?;
    writeln!(out, "wrote {}", path.display())?;
    writeln!(out, "  {worker} orchestrates and works; {reviewer} reviews")?;
    for (name, provider, command) in [
        ("agy", ProviderKind::Agy, "antislop setup agy"),
        ("gemini", ProviderKind::Gemini, "sudo antislop setup gemini"),
    ] {
        if [*worker, *reviewer].contains(&name) && launch::setup_ready(provider).is_err() {
            writeln!(out, "  run `{command}` once so {name} can reach antislop")?;
        }
    }
    writeln!(out, "next: `antislop doctor`, then `antislop`")?;
    Ok(path)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs::{self, Permissions};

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
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&tool, std::fs::Permissions::from_mode(0o755)).unwrap();
        assert_eq!(find_executable(&tool), Some(tool.clone()));
        assert_eq!(find_executable(&dir.path().join("missing")), None);
        assert!(find_executable(Path::new("sh")).is_some());
        assert_eq!(find_executable(Path::new("antislop-no-such-cli")), None);
    }

    #[test]
    fn a_team_whose_cli_is_missing_is_refused_naming_the_profiles_that_launch() {
        let dir = tempfile::tempdir().unwrap();
        let codex = dir.path().join("codex");
        std::fs::write(&codex, "#!/bin/sh\n").unwrap();
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&codex, std::fs::Permissions::from_mode(0o755)).unwrap();
        let text = format!(
            "{}\n[profiles.working]\nprovider = \"codex\"\neffort = \"high\"\n",
            crate::config::EXAMPLE_TOML
                .replace(
                    "binary = \"codex\"",
                    &format!("binary = {:?}", codex.display().to_string()),
                )
                .replace(
                    "binary = \"agy\"",
                    &format!(
                        "binary = {:?}",
                        dir.path().join("agy").display().to_string()
                    ),
                )
        );
        let config = Config::from_toml(&text).unwrap();
        let problems = launch_problems(&config, [WorkKind::Implementation]);
        assert!(!problems.is_empty());
        assert!(
            problems.iter().all(
                |problem| problem.contains("is not an executable file or on PATH")
                    && problem.contains("profiles that can be launched: working")
            ),
            "{problems:?}"
        );
        let mut fixed = config.clone();
        for profile in fixed.profiles.values_mut() {
            profile.provider = ProviderKind::Codex;
        }
        assert!(launch_problems(&fixed, [WorkKind::Implementation]).is_empty());
    }

    #[test]
    fn a_chain_is_refused_only_when_none_of_its_profiles_can_launch() {
        let dir = tempfile::tempdir().unwrap();
        let base = initial_config("codex", "codex")
            .unwrap()
            .replace("binary = \"codex\"", "binary = \"sh\"")
            .replace(
                "[profiles.agent]\n",
                "[profiles.agent]\nfallback = [\"backup\"]\n",
            );
        let missing = |name: &str| {
            let path = dir.path().join(name).display().to_string();
            format!("binary = {path:?}\n")
        };
        let config = |backup: &str| {
            let text = format!(
                "{base}\n[profiles.backup]\nprovider = \"codex\"\neffort = \"high\"\n{backup}"
            );
            let mut config = Config::from_toml(&text).unwrap();
            config.profiles.get_mut("agent").unwrap().binary = Some(dir.path().join("no-main-cli"));
            config
        };

        let working = config("");
        assert_eq!(
            launch_problems(&working, [WorkKind::Implementation]),
            Vec::<String>::new()
        );
        preflight(&working).unwrap();

        let broken = config(&missing("no-backup-cli"));
        let problems = launch_problems(&broken, [WorkKind::Implementation]);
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
    fn doctor_reports_a_missing_fallback_cli() {
        let dir = tempfile::tempdir().unwrap();
        let codex = dir.path().join("codex");
        fs::write(&codex, "#!/bin/sh\necho 1.0\n").unwrap();
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&codex, Permissions::from_mode(0o755)).unwrap();
        let initial = initial_config("codex", "codex").unwrap().replace(
            "binary = \"codex\"",
            &format!("binary = {:?}", codex.display().to_string()),
        );
        let initial = initial.replace(
            "[profiles.agent]\n",
            "[profiles.agent]\nfallback = [\"backup\"]\n",
        );
        let path = dir.path().join("antislop.toml");
        let report_with_backup = |settings: &str| {
            let text = format!(
                "{initial}\n[profiles.backup]\nprovider = \"codex\"\neffort = \"high\"\n{settings}"
            );
            fs::write(&path, text).unwrap();
            let mut out = Vec::new();
            let healthy = report(dir.path(), &path, Some(dir.path()), &mut out).unwrap();
            (healthy, String::from_utf8(out).unwrap())
        };

        let (healthy, text) = report_with_backup("");
        assert!(healthy, "a warning is not a failure: {text}");
        assert!(text.contains("1.0 · fallback for agent\n"), "{text}");
        assert!(
            text.contains("! profiles.\"agent\".fallback[0]: \"backup\" is also on provider codex"),
            "{text}"
        );

        let missing = dir.path().join("antislop-no-such-cli");
        let (healthy, text) =
            report_with_backup(&format!("binary = {:?}\n", missing.display().to_string()));
        assert!(!healthy, "{text}");
        let problem = text
            .lines()
            .find(|line| line.contains("✗ backup"))
            .unwrap_or_else(|| panic!("{text}"));
        assert!(problem.contains("antislop-no-such-cli"), "{problem}");
        assert!(problem.ends_with(" · fallback for agent"), "{problem}");
    }

    #[test]
    fn the_initial_configuration_routes_work_and_review_to_the_cli_found() {
        for (worker, reviewer) in [
            ("codex", "claude"),
            ("claude", "claude"),
            ("gemini", "agy"),
            ("pi", "pi"),
        ] {
            let config = Config::from_toml(&initial_config(worker, reviewer).unwrap()).unwrap();
            let implementation = config
                .resolve(WorkKind::Implementation, RoleKind::Executor)
                .unwrap();
            let review = config
                .resolve(WorkKind::Implementation, RoleKind::Reviewer)
                .unwrap();
            assert_eq!(super::super::agent::name(implementation.provider), worker);
            assert_eq!(super::super::agent::name(review.provider), reviewer);
            assert_eq!(config.routing.is_empty(), worker == reviewer);
            assert_eq!(config.providers.len(), 1 + usize::from(worker != reviewer));
        }
    }
    #[test]
    fn pi_direct_and_wrapper_profiles_pass_launch_preflight() {
        let mut config = Config::from_toml(&initial_config("pi", "pi").unwrap()).unwrap();
        config.providers.get_mut(&ProviderKind::Pi).unwrap().binary = "sh".into();
        assert!(profile_command(&config, "agent").is_ok());
        assert!(preflight(&config).is_ok());
        config.providers.get_mut(&ProviderKind::Pi).unwrap().command =
            Some(crate::config::CommandLine(vec![
                "sh".into(),
                "launch".into(),
                "pi".into(),
            ]));
        assert!(profile_command(&config, "agent").is_ok());
        assert!(launch_problems(&config, [WorkKind::Implementation]).is_empty());
        assert!(preflight(&config).is_ok());
        config.providers.get_mut(&ProviderKind::Pi).unwrap().command =
            Some(crate::config::CommandLine(vec![
                "antislop-no-such-pi-wrapper".into(),
            ]));
        let error = preflight(&config).unwrap_err().to_string();
        assert!(error.contains("antislop-no-such-pi-wrapper"), "{error}");
        assert!(
            error.contains("not an executable file or on PATH"),
            "{error}"
        );
        assert!(KNOWN.contains(&("pi", ProviderKind::Pi)));
    }
}
