use super::discovery::{DiscoveryControl, ListingSource, discover_models};
use super::*;
use crate::lean::code_size::Rule;
use crate::lean::process_tree::{MARKER, listing_contains, marker};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::mpsc;
use std::time::{Duration, Instant};
use std::{env, fs, iter, thread};

impl Config {
    #[track_caller]
    pub(crate) fn example() -> Self {
        Self::from_toml(EXAMPLE_TOML).unwrap()
    }

    /// The example with `program` as its only agent, spoken to as `provider`.
    pub(crate) fn running(provider: ProviderKind, program: impl Into<PathBuf>) -> Self {
        let mut config = Self::example();
        let command = program.into().into();
        config
            .providers
            .insert(provider, ProviderConfig { command });
        config.edit("agent").provider = provider;
        config.profiles.retain(|name, _| name == "agent");
        config
    }

    fn every_route() -> Self {
        Self::from_toml(EVERY_ROUTE_TOML).unwrap()
    }

    /// The example with one more profile for each of `names`.
    fn with_profiles(names: &[&str]) -> Self {
        let mut config = Self::example();
        let profile = Profile {
            provider: ProviderKind::Codex,
            ..config.profiles["agent"].clone()
        };
        let more = names.iter().map(|name| ((*name).into(), profile.clone()));
        config.profiles.extend(more);
        config
    }

    fn edit(&mut self, name: &str) -> &mut Profile {
        self.profiles.get_mut(name).unwrap()
    }

    fn problem(&self) -> String {
        self.validate().unwrap_err().to_string()
    }
}

#[test]
fn effort_levels_reach_the_cli() {
    let mut config = Config::example();
    let efforts = [
        (Effort::Low, "low"),
        (Effort::Medium, "medium"),
        (Effort::High, "high"),
        (Effort::Xhigh, "xhigh"),
    ];
    for provider in Config::shipped().providers.keys().copied() {
        config.edit("agent").provider = provider;
        for (effort, name) in efforts {
            config.edit("agent").effort = effort;
            let resolved = config.resolve(WorkKind::Orchestration, RoleKind::Orchestrator);
            let passed = (provider != ProviderKind::Gemini).then_some(name);
            assert_eq!(resolved.unwrap().native_effort.as_deref(), passed);
        }
    }
}

/// The profiles that do and review a kind of work.
fn profiles_of(config: &Config, kind: WorkKind) -> [String; 2] {
    let worker = if kind == WorkKind::Orchestration {
        RoleKind::Orchestrator
    } else {
        RoleKind::Executor
    };
    [worker, RoleKind::Reviewer].map(|role| {
        let resolved = config.resolve(kind, role).unwrap();
        assert_eq!((resolved.work_kind, resolved.role), (kind, role));
        resolved.profile
    })
}

#[test]
fn work_without_a_table_goes_to_the_orchestrators_profile() {
    let config = Config::example();
    assert!(config.routing.is_empty());
    for kind in WorkKind::ALL {
        assert_eq!(profiles_of(&config, kind), ["agent", "agent"]);
    }
    let planner = config.resolve(WorkKind::Planning, RoleKind::Planner);
    assert_eq!(planner.unwrap().profile, "agent");
}

#[test]
fn a_table_changes_only_the_profiles_it_names() {
    let mut config = Config::with_profiles(&["review", "coder", "strict"]);
    for (kind, executor, reviewer) in [
        (WorkKind::Orchestration, None, Some("review")),
        (WorkKind::Implementation, Some("coder"), None),
        (WorkKind::Testing, None, Some("strict")),
        (WorkKind::Writing, None, None),
    ] {
        let [executor, reviewer] = [executor, reviewer].map(|name| name.map(str::to_owned));
        config.routing.insert(
            work_kind_name(kind).into(),
            RoleRouting { executor, reviewer },
        );
    }
    for kind in WorkKind::ALL {
        let expected = match kind {
            WorkKind::Implementation => ["coder", "review"],
            WorkKind::Testing => ["agent", "strict"],
            _ => ["agent", "review"],
        };
        assert_eq!(profiles_of(&config, kind), expected, "{kind:?}");
    }
}

#[test]
fn a_profile_starts_with_its_own_command_or_the_one_of_its_program() {
    let mut config = Config::with_profiles(&["local"]);
    config.edit("local").command = CommandLine::typed("omlx launch 'my model'");
    config.orchestrator.profile = "local".into();
    let started = |config: &Config| {
        let resolved = config.resolve(WorkKind::Testing, RoleKind::Reviewer);
        let resolved = resolved.unwrap();
        (resolved.binary, resolved.args)
    };
    let own = (
        PathBuf::from("omlx"),
        vec!["launch".into(), "my model".into()],
    );
    assert_eq!(started(&config), own);
    config.edit("local").command = None;
    assert_eq!(started(&config), (PathBuf::from("codex"), Vec::new()));
}

#[test]
fn a_command_is_read_as_it_is_shown() {
    for (text, words) in [
        ("pi", vec!["pi"]),
        ("  unsloth   start pi ", vec!["unsloth", "start", "pi"]),
        ("a 'b c' \"d'e\"", vec!["a", "b c", "d'e"]),
        ("pi --name ''", vec!["pi", "--name", ""]),
        ("", vec![]),
    ] {
        let command = CommandLine::typed(text).unwrap();
        assert_eq!(command.0, words);
        assert_eq!(CommandLine::typed(&command.to_string()), Some(command));
    }
    assert_eq!(CommandLine::typed("pi 'no end"), None);
}

#[test]
fn a_problem_names_the_setting_in_words() {
    type Break = fn(&mut Config);
    let cases: [(Break, &str); 10] = [
        (
            |config| {
                let codex = config.providers.get_mut(&ProviderKind::Codex).unwrap();
                codex.command.0.clear();
            },
            "command of codex: it must name at least a program",
        ),
        (
            |config| config.edit("agent").model = Some(" \n".into()),
            "profile agent: model: a text must not be empty",
        ),
        (
            |config| {
                config.providers.remove(&ProviderKind::Agy);
            },
            "no command is set for agy",
        ),
        (
            |config| {
                let agent = config.profiles["agent"].clone();
                config.profiles.insert("a b".into(), agent);
            },
            "profile a b: a name has only letters",
        ),
        (
            |config| config.orchestrator.profile = "ghost".into(),
            "the orchestrator uses the profile ghost, which does not exist",
        ),
        (
            |config| {
                let ghost = RoleRouting {
                    executor: Some("ghost".into()),
                    reviewer: None,
                };
                config.routing.insert("research".into(), ghost);
            },
            "research uses the profile ghost, which does not exist",
        ),
        (
            |config| {
                let blank = ProjectCommand {
                    run: " ".into(),
                    enabled: true,
                    when: CommandTime::default(),
                };
                config.commands.insert("001".into(), blank);
            },
            "project command: a text must not be empty",
        ),
        (
            |config| config.code_size.max_file_lines = 0,
            "max_file_lines must be at least 1",
        ),
        (
            |config| config.edit("agent").fallback = vec!["ghost".into()],
            "profile agent: its fallback ghost does not exist",
        ),
        (
            |config| config.edit("agent").fallback = vec!["b".into(), "b".into()],
            "profile agent: it names the fallback b twice",
        ),
    ];
    for (spoil, problem) in cases {
        let mut config = Config::with_profiles(&["b"]);
        config.validate().unwrap();
        spoil(&mut config);
        assert!(config.problem().contains(problem), "{}", config.problem());
    }
}

#[test]
fn a_profile_does_every_role_but_only_the_roles_of_its_work() {
    let config = Config::every_route();
    for (kind, role) in [
        (WorkKind::Implementation, RoleKind::Orchestrator),
        (WorkKind::Orchestration, RoleKind::Executor),
        (WorkKind::Orchestration, RoleKind::Planner),
        (WorkKind::Implementation, RoleKind::Planner),
    ] {
        assert!(config.resolve(kind, role).is_err());
    }
}

#[test]
fn ui_design_round_trips_through_serde_and_work_kind_names() {
    assert_eq!(
        serde_json::to_string(&WorkKind::UiDesign).unwrap(),
        "\"ui_design\""
    );
    assert_eq!(
        serde_json::from_str::<WorkKind>("\"ui_design\"").unwrap(),
        WorkKind::UiDesign
    );
    assert_eq!(
        crate::lean::tasks::work_kind_name(WorkKind::UiDesign),
        "ui_design"
    );
}

#[test]
fn the_planner_is_who_does_the_planning() {
    let mut config = Config::with_profiles(&["planner"]);
    let planning = RoleRouting {
        executor: Some("planner".into()),
        reviewer: None,
    };
    config.routing.insert("planning".into(), planning);
    let planner = config.resolve(WorkKind::Planning, RoleKind::Planner);
    let planner = planner.unwrap();
    assert_eq!(planner.profile, "planner");
    assert_eq!(planner.role, RoleKind::Planner);
    assert_eq!(planner.provider, ProviderKind::Codex);
}

#[test]
fn a_file_that_cannot_be_read_is_named() {
    let directory = tempfile::tempdir().unwrap();
    let broken = directory.path().join("broken.toml");
    fs::write(&broken, "[profiles").unwrap();
    let error = Config::load(&broken).unwrap_err().to_string();
    assert!(error.contains(broken.to_str().unwrap()), "{error}");
    let missing = Config::load(&directory.path().join("missing.toml"));
    assert_eq!(missing.unwrap(), Config::from_toml("").unwrap());
}

#[test]
fn only_commands_that_are_switched_on_run_and_in_order() {
    let command = |run: &str, enabled| ProjectCommand {
        run: run.into(),
        enabled,
        when: CommandTime::default(),
    };
    let mut config = Config::example();
    assert!(config.commands().is_empty(), "nothing runs unless asked");
    config.commands = [
        ("501".into(), command("make", true)),
        ("002".into(), command("cargo test", false)),
        ("001".into(), command("cargo fmt --check", true)),
    ]
    .into();
    config.validate().unwrap();
    assert_eq!(config.commands(), ["cargo fmt --check", "make"]);
}

#[test]
fn a_command_runs_after_every_task_unless_it_waits_for_the_end_of_the_plan() {
    let text = "[commands.1]\nrun = 'lint'\n[commands.2]\nrun = 'test'\nwhen = 'plan_end'\n\
                [commands.3]\nrun = 'slow'\nwhen = 'plan_end'\nenabled = false\n";
    let config = Config::from_toml(text).unwrap();
    assert_eq!(config.commands_at(CommandTime::EveryTask), ["lint"]);
    assert_eq!(config.commands_at(CommandTime::PlanEnd), ["test"]);
    assert_eq!(config.commands(), ["lint", "test"]);
}

#[test]
fn a_size_rule_is_switched_off_like_any_check_of_every_change() {
    let mut config = Config::example();
    assert!(config.limits().off.is_empty());
    config.code_size.max_function_lines = 50;
    let off = [(Rule::Nesting.check_id(), false)];
    config.checks.insert(EVERY_CHANGE.into(), off.into());
    let limits = config.limits();
    assert_eq!(limits.off, [Rule::Nesting]);
    assert_eq!(
        (limits.max_function_lines, limits.max_file_lines),
        (50, 299)
    );
}

/// Another process writes the script: Linux runs no file that is open for
/// writing, and a child that another test starts meanwhile would hold the file
/// open if this process wrote it.
fn discovery_script(directory: &Path, name: &str, body: &str) -> PathBuf {
    let path = directory.join(name);
    let written = Command::new("sh")
        .args([
            "-c",
            "printf '#!/bin/sh\\n%s' \"$1\" > \"$0\" && chmod 755 \"$0\"",
        ])
        .arg(&path)
        .arg(body)
        .status();
    assert!(written.unwrap().success());
    path
}

fn discovery_timeout() -> Duration {
    Duration::from_secs(10)
}

#[test]
fn discovery_parses_cli_output() {
    let dir = tempfile::tempdir().unwrap();
    let agy = discovery_script(
        dir.path(),
        "agy-models",
        "printf 'alpha-one\\tAlpha One\\nbeta-two\\tBeta Two\\n\\n'",
    );
    let listing = discover_models(&ProviderKind::Agy, &agy, &[], discovery_timeout(), None);
    assert_eq!(listing.models, ["alpha-one", "beta-two"]);
    assert_eq!(listing.source, ListingSource::Live);
    assert_eq!(listing.failure, None);
    let plain = discovery_script(
        dir.path(),
        "plain-models",
        "printf 'opencode/one\\nopencode/two\\n'",
    );
    let listing = discover_models(
        &ProviderKind::Opencode,
        &plain,
        &[],
        discovery_timeout(),
        None,
    );
    assert_eq!(listing.models, ["opencode/one", "opencode/two"]);
    assert_eq!(listing.source, ListingSource::Live);
    assert_eq!(listing.failure, None);
    let gemini = discovery_script(
        dir.path(),
        "gemini-models",
        "printf 'Available Models:\\n\\nauto (Auto)\\n  Description: picks a model\\ngemini-2.5-pro (gemini-2.5-pro)\\n'",
    );
    let listing = discover_models(
        &ProviderKind::Gemini,
        &gemini,
        &[],
        discovery_timeout(),
        None,
    );
    assert_eq!(listing.models, ["auto", "gemini-2.5-pro"]);
    assert_eq!(listing.source, ListingSource::Live);
    assert_eq!(listing.failure, None);
    let pi = discovery_script(
        dir.path(),
        "pi-models",
        "printf 'provider  model  context\\nomlx      mlx-community--Qwen4  1.0M\\n'",
    );
    let listing = discover_models(&ProviderKind::Pi, &pi, &[], discovery_timeout(), None);
    assert_eq!(listing.models, ["omlx/mlx-community--Qwen4"]);
    assert_eq!(listing.source, ListingSource::Live);
    assert_eq!(listing.failure, None);
}

#[test]
fn discovery_reports_raw_cli_error() {
    let dir = tempfile::tempdir().unwrap();
    let script = discovery_script(
        dir.path(),
        "broken-models",
        "echo listing exploded >&2; exit 1",
    );
    let listing = discover_models(&ProviderKind::Agy, &script, &[], discovery_timeout(), None);
    assert_eq!(listing.source, ListingSource::Catalog);
    assert_eq!(
        listing.failure.as_deref(),
        Some("broken-models failed (exit status: 1): listing exploded"),
        "the reason names the command, its outcome and what it said"
    );
    assert_eq!(
        listing.models,
        super::catalog::catalog_models(&ProviderKind::Agy)
    );
    let missing = dir.path().join("definitely-missing-binary");
    let listing = discover_models(&ProviderKind::Agy, &missing, &[], discovery_timeout(), None);
    assert!(
        listing
            .failure
            .as_deref()
            .is_some_and(|failure| failure.contains("definitely-missing-binary")),
        "{:?}",
        listing.failure
    );
    assert_eq!(listing.source, ListingSource::Catalog);
    assert!(!listing.models.is_empty());
}

#[test]
fn discovery_empty_listing_falls_back_to_catalog_with_reason() {
    let dir = tempfile::tempdir().unwrap();
    for (body, said) in [
        ("printf ''", ""),
        (
            "echo 'No models available. Use /login.'; echo 'no key' >&2",
            ": No models available. Use /login.; no key",
        ),
    ] {
        let script = discovery_script(dir.path(), "empty-models", body);
        let listing = discover_models(&ProviderKind::Pi, &script, &[], discovery_timeout(), None);
        assert_eq!(
            listing.failure,
            Some(format!("empty-models listed no models{said}"))
        );
        assert_eq!(listing.source, ListingSource::Catalog);
        assert_eq!(
            listing.models,
            super::catalog::catalog_models(&ProviderKind::Pi)
        );
    }
}

#[test]
fn model_discovery_creates_no_state_for_a_project_without_any() {
    let project = tempfile::tempdir().unwrap();
    let state = || crate::lean::paths::find_project_state(project.path()).unwrap();
    assert_eq!(state(), None);
    let script = discovery_script(project.path(), "list-models", "echo some-model\n");
    let listing = super::discovery::discover_models(
        &ProviderKind::Agy,
        &script,
        &[],
        discovery_timeout(),
        None,
    );
    assert_eq!(listing.source, super::discovery::ListingSource::Live);
    assert_eq!(state(), None);
}

#[test]
fn discovery_resolves_relative_binary_against_owner_directory() {
    let project_a = tempfile::tempdir().unwrap();
    let project_b = tempfile::tempdir().unwrap();
    let abs_dir = tempfile::tempdir().unwrap();
    fs::create_dir(project_a.path().join("bin")).unwrap();
    fs::create_dir(project_b.path().join("bin")).unwrap();
    discovery_script(project_a.path(), "wrapper", "printf 'a-dot-model\\n'");
    discovery_script(project_b.path(), "wrapper", "printf 'b-dot-model\\n'");
    discovery_script(
        &project_a.path().join("bin"),
        "wrapper",
        "printf 'a-sub-model\\n'",
    );
    discovery_script(
        &project_b.path().join("bin"),
        "wrapper",
        "printf 'b-sub-model\\n'",
    );
    let abs_wrapper = discovery_script(abs_dir.path(), "abs-wrapper", "printf 'abs-model\\n'");

    // Explicit `./name` resolves against each owning project independently.
    let listing = discover_models(
        &ProviderKind::Agy,
        Path::new("./wrapper"),
        &[],
        discovery_timeout(),
        Some(project_a.path()),
    );
    assert_eq!(listing.models, ["a-dot-model"]);
    assert_eq!(listing.source, ListingSource::Live);
    assert_eq!(listing.failure, None);

    let listing = discover_models(
        &ProviderKind::Agy,
        Path::new("./wrapper"),
        &[],
        discovery_timeout(),
        Some(project_b.path()),
    );
    assert_eq!(listing.models, ["b-dot-model"]);
    assert_eq!(listing.source, ListingSource::Live);
    assert_eq!(listing.failure, None);

    // Explicit `dir/name` likewise resolves against each owning project.
    let listing = discover_models(
        &ProviderKind::Agy,
        Path::new("bin/wrapper"),
        &[],
        discovery_timeout(),
        Some(project_a.path()),
    );
    assert_eq!(listing.models, ["a-sub-model"]);
    assert_eq!(listing.source, ListingSource::Live);
    assert_eq!(listing.failure, None);

    let listing = discover_models(
        &ProviderKind::Agy,
        Path::new("bin/wrapper"),
        &[],
        discovery_timeout(),
        Some(project_b.path()),
    );
    assert_eq!(listing.models, ["b-sub-model"]);
    assert_eq!(listing.source, ListingSource::Live);
    assert_eq!(listing.failure, None);

    // Without an owner directory, `./wrapper` cannot be found in the test crate cwd.
    let listing = discover_models(
        &ProviderKind::Agy,
        Path::new("./wrapper"),
        &[],
        discovery_timeout(),
        None,
    );
    assert_eq!(listing.source, ListingSource::Catalog);
    assert!(listing.failure.is_some());

    // An absolute path runs unchanged regardless of the owning project directory.
    let listing = discover_models(
        &ProviderKind::Agy,
        &abs_wrapper,
        &[],
        discovery_timeout(),
        Some(project_a.path()),
    );
    assert_eq!(listing.models, ["abs-model"]);
    assert_eq!(listing.source, ListingSource::Live);
    assert_eq!(listing.failure, None);
}

#[test]
fn discovery_runs_bare_provider_name_from_path_not_project_dir() {
    const CHILD_PROJECT: &str = "ANTISLOP_TEST_DISCOVERY_BARE_PROJECT";
    const CHILD_SENTINEL: &str = "ANTISLOP_TEST_DISCOVERY_BARE_SENTINEL";
    if let Some(project) = env::var_os(CHILD_PROJECT) {
        let sentinel = PathBuf::from(env::var_os(CHILD_SENTINEL).unwrap());
        let listing = discover_models(
            &ProviderKind::Opencode,
            Path::new("opencode"),
            &[],
            discovery_timeout(),
            Some(Path::new(&project)),
        );
        assert!(
            !sentinel.exists(),
            "project directory executable must not run for a bare provider name"
        );
        assert_eq!(listing.source, ListingSource::Live);
        assert_eq!(listing.failure, None);
        assert_eq!(listing.models, ["path-provider/model"]);
        return;
    }
    let root = tempfile::tempdir().unwrap();
    let project = root.path().join("project");
    let path_bin = root.path().join("path-bin");
    fs::create_dir(&project).unwrap();
    fs::create_dir(&path_bin).unwrap();
    let sentinel = root.path().join("project-ran.sentinel");
    let path_ran = root.path().join("path-ran.marker");
    discovery_script(
        &project,
        "opencode",
        &format!(
            "printf 'hijacked\\n' > {}\nprintf 'project-hijack/model\\n'",
            sentinel.display()
        ),
    );
    discovery_script(
        &path_bin,
        "opencode",
        &format!(
            "printf 'ok\\n' > {}\nprintf 'path-provider/model\\n'",
            path_ran.display()
        ),
    );
    let path = env::join_paths(
        iter::once(path_bin.clone())
            .chain(env::split_paths(&env::var_os("PATH").unwrap_or_default())),
    )
    .unwrap();
    // Run discovery in a child test process with the custom PATH so this test
    // never mutates the shared test process's PATH or races sibling tests.
    let output = Command::new(env::current_exe().unwrap())
        .args([
            "--exact",
            "config::tests::discovery_runs_bare_provider_name_from_path_not_project_dir",
            "--nocapture",
        ])
        .env(CHILD_PROJECT, &project)
        .env(CHILD_SENTINEL, &sentinel)
        .env("PATH", path)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "child failed:\nstdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(path_ran.exists(), "PATH executable did not run");
    assert!(
        !sentinel.exists(),
        "project directory executable ran instead of PATH"
    );
}

#[test]
fn catalog_covers_every_provider_kind_latest_first() {
    // The pinned latest-first content probed during planning; the pin fails
    // if an entry rotates out, is blanked or is reordered.
    let expected: &[(ProviderKind, &[&str])] = &[
        (
            ProviderKind::Claude,
            &[
                "fable",
                "claude-fable-5-2",
                "opus",
                "claude-opus-5-6",
                "sonnet",
                "claude-sonnet-5-6",
                "haiku",
                "claude-haiku-5-5",
            ],
        ),
        (
            ProviderKind::Codex,
            &[
                "gpt-6.3-astra",
                "gpt-6.2-astra",
                "gpt-6.2-sol",
                "gpt-6.1-terra",
                "gpt-6.1-sol",
                "gpt-6-astra",
                "gpt-6-sol",
                "gpt-6-luna",
                "gpt-5.6-luna",
            ],
        ),
        (
            ProviderKind::Gemini,
            &[
                "gemini-3.5-flash",
                "gemini-3.1-flash-lite",
                "gemini-2.5-pro",
                "auto",
            ],
        ),
        (
            ProviderKind::Agy,
            &[
                "gemini-4-neon-xhigh",
                "gemini-4-neon-high",
                "gemini-4-neon-medium",
                "gemini-4-neon-low",
                "gemini-4-carbon-high",
                "gemini-4-carbon-medium",
                "gemini-4-carbon-low",
                "gemini-helium-xhigh",
                "gemini-helium-high",
                "gemini-helium-medium",
                "gemini-helium-low",
                "gemini-4-hydrogen-xhigh",
                "gemini-4-hydrogen-high",
                "gemini-4-hydrogen-medium",
                "gemini-4-hydrogen-low",
                "gemini-pro-orchestrator-neon",
                "gemini-pro-orchestrator",
                "claude-opus-5-5-high",
                "claude-opus-5-5-medium",
                "claude-opus-5-5-low",
                "claude-sonnet-5-5-high",
                "claude-sonnet-5-5-medium",
                "claude-sonnet-5-5-low",
            ],
        ),
        (
            ProviderKind::Opencode,
            &[
                "opencode/big-pickle",
                "opencode/deepseek-v4.1-flash-free",
                "opencode/flint-v1.1-free",
                "opencode/hy4-flash-free",
                "opencode/iceman-free",
                "opencode/mimo-v2.6-flash-free",
                "opencode/muse-ember-1.1-free",
                "opencode/nemotron-3.5-lightning-free",
                "opencode/nemotron-3.5-super-vl-free",
                "opencode/subq-savant-1.4-free",
                "colibri/glm-5.3",
            ],
        ),
        (
            ProviderKind::Pi,
            &["omlx/NemoChonk-Nano-95B-A7B-Preview-oQ4e-mtp"],
        ),
    ];
    assert_eq!(expected.len(), 6, "every provider kind must be pinned");
    for (kind, models) in expected {
        let catalog = super::catalog::catalog_models(kind);
        assert_eq!(catalog, *models, "{kind:?} catalog is not the pinned list");
        assert!(!catalog.is_empty(), "{kind:?} catalog must not be empty");
        for model in catalog {
            assert!(
                !model.trim().is_empty() && !model.contains(char::is_whitespace),
                "{kind:?} catalog carries the blank or multi-word id {model:?}"
            );
        }
    }
}

#[test]
fn discover_models_returns_catalog_for_codex_and_claude_without_spawning() {
    // A nonexistent binary path: a spawn attempt could only produce a
    // failure note, so the clean catalog result proves no spawn happened.
    for (kind, expected) in [
        (
            ProviderKind::Codex,
            super::catalog::catalog_models(&ProviderKind::Codex),
        ),
        (
            ProviderKind::Claude,
            super::catalog::catalog_models(&ProviderKind::Claude),
        ),
    ] {
        let listing = discover_models(
            &kind,
            Path::new("/nonexistent"),
            &[],
            discovery_timeout(),
            None,
        );
        assert_eq!(listing.source, ListingSource::Catalog);
        assert_eq!(listing.failure, None, "{kind:?} must not report a failure");
        assert_eq!(listing.models, expected, "{kind:?} must list the catalog");
        assert!(!listing.models.is_empty());
    }
}

#[test]
fn discovery_kills_on_timeout() {
    let dir = tempfile::tempdir().unwrap();
    let tag = dir.path().join("tagged");
    // A unique sleep duration keeps the reap poll below from matching any
    // unrelated `sleep 30` process other suites spawn concurrently.
    const SLEEP: &str = "30.791";
    let script = discovery_script(
        dir.path(),
        "slow-models",
        &format!(
            "echo \"${{{}:-untagged}}\" > {}\nsleep {SLEEP}\n",
            MARKER,
            tag.display()
        ),
    );
    let start = Instant::now();
    let listing = discover_models(
        &ProviderKind::Agy,
        &script,
        &[],
        Duration::from_secs(8),
        None,
    );
    let error = listing.failure.unwrap_or_default();
    assert!(error.contains("timed out"), "{error}");
    assert_eq!(listing.source, ListingSource::Catalog);
    assert_eq!(
        listing.models,
        super::catalog::catalog_models(&ProviderKind::Agy)
    );
    assert!(start.elapsed() < Duration::from_secs(28));
    // The child ran tagged with the process_tree marker its descendants inherit.
    let tag = fs::read_to_string(&tag).unwrap();
    assert!(
        !tag.contains("untagged"),
        "child ran without {MARKER:?}: {tag}"
    );
    assert!(
        tag.contains('#'),
        "marker value is not runtime-scoped: {tag}"
    );
    // The killed child's uniquely-dated `sleep` descendant leaves the
    // process listing; the unique duration cannot collide with another
    // suite's plain `sleep 30` children.
    let fragment = format!("sleep {SLEEP}");
    let deadline = Instant::now() + Duration::from_secs(120);
    while listing_contains(&fragment) {
        assert!(Instant::now() < deadline, "discovery child was not reaped");
        thread::sleep(Duration::from_millis(50));
    }
}

#[test]
fn discovery_drains_both_pipes_above_capacity_and_dedups() {
    let dir = tempfile::tempdir().unwrap();
    // >64 KiB on both streams: a wait-before-drain would deadlock, and
    // duplicate lines must collapse in first-seen order.
    let script = discovery_script(
        dir.path(),
        "loud-models",
        "python3 -c \"import sys; [print('dup-model') for _ in range(10000)]; print('real-one'); [print('stderr noise ' * 8, file=sys.stderr) for _ in range(2000)]\"",
    );
    let start = Instant::now();
    let listing = discover_models(
        &ProviderKind::Agy,
        &script,
        &[],
        Duration::from_secs(60),
        None,
    );
    assert!(start.elapsed() < Duration::from_secs(60));
    assert_eq!(listing.source, ListingSource::Live);
    assert_eq!(listing.models, ["dup-model", "real-one"]);
    assert_eq!(listing.failure, None);
}

#[test]
fn discovery_pi_high_output_parses_and_large_line_is_bounded() {
    let dir = tempfile::tempdir().unwrap();
    let script = discovery_script(
        dir.path(),
        "pi-loud",
        "python3 -c \"print('provider model context'); print('omlx model-' + 'x' * 40000); [print('omlx model-a 1.0M') for _ in range(5000)]; print('omlx model-b 2.0M')\"",
    );
    let listing = discover_models(&ProviderKind::Pi, &script, &[], discovery_timeout(), None);
    assert_eq!(listing.source, ListingSource::Live);
    assert_eq!(listing.models, ["omlx/model-a", "omlx/model-b"]);
    let note = listing.failure.unwrap_or_default();
    assert!(note.contains("incomplete"), "{note}");
}

#[test]
fn discovery_failure_keeps_bounded_stderr_tail_with_truncation_note() {
    let dir = tempfile::tempdir().unwrap();
    let script = discovery_script(
        dir.path(),
        "loud-broken",
        "python3 -c \"import sys; [print('noise line ' + 'x'*100, file=sys.stderr) for _ in range(500)]; print('final actionable error', file=sys.stderr); sys.exit(1)\"",
    );
    let listing = discover_models(&ProviderKind::Agy, &script, &[], discovery_timeout(), None);
    assert_eq!(listing.source, ListingSource::Catalog);
    let failure = listing.failure.unwrap_or_default();
    assert!(failure.contains("[stderr truncated"), "{failure}");
    assert!(failure.contains("final actionable error"), "{failure}");
    assert!(
        failure.len() < 20_000,
        "failure must stay bounded: {}",
        failure.len()
    );
}

#[test]
fn discovery_child_exit_with_descendant_holding_pipe_returns_and_reaps() {
    let dir = tempfile::tempdir().unwrap();
    const SLEEP: &str = "30.987";
    // The background sleep inherits the stdout pipe; the child exits at
    // once, so a blocking reader join would hang on the descendant.
    let script = discovery_script(
        dir.path(),
        "orphan-pipe",
        &format!("sleep {SLEEP} &\nprintf 'held-model\\n'"),
    );
    let start = Instant::now();
    let listing = discover_models(
        &ProviderKind::Agy,
        &script,
        &[],
        Duration::from_secs(25),
        None,
    );
    assert!(
        start.elapsed() < Duration::from_secs(20),
        "blocked on descendant pipe"
    );
    assert_eq!(listing.source, ListingSource::Live);
    assert_eq!(listing.models, ["held-model"]);
    let deadline = Instant::now() + Duration::from_secs(120);
    while listing_contains(&format!("sleep {SLEEP}")) {
        assert!(
            Instant::now() < deadline,
            "descendant holding the pipe survived"
        );
        thread::sleep(Duration::from_millis(50));
    }
}

#[test]
fn a_listing_that_nobody_waits_for_ends_and_delivers_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let script = discovery_script(dir.path(), "cancel-me", "sleep 30.555");
    let (done, listing) = mpsc::channel();
    let run = DiscoveryRun::start(
        ProviderKind::Agy,
        (script, vec![]),
        Duration::from_secs(30),
        None,
        move |listing| done.send(listing).unwrap(),
    );
    thread::sleep(Duration::from_millis(300));
    drop(run);
    let end = listing.recv_timeout(Duration::from_secs(20));
    assert_eq!(end.unwrap_err(), mpsc::RecvTimeoutError::Disconnected);
    assert!(!listing_contains("sleep 30.555"));
}

#[test]
fn discovery_cancel_after_the_child_is_reaped_does_not_signal_its_pid() {
    let dir = tempfile::tempdir().unwrap();
    let marker = marker(dir.path());
    let mut bystander = Command::new("sleep").arg("30").spawn().unwrap();
    let mut exited = Command::new("true").spawn().unwrap();
    let control = DiscoveryControl::new();
    control.register(bystander.id() as i32, &marker);
    while control.try_wait(&mut exited).unwrap().is_none() {
        thread::sleep(Duration::from_millis(10));
    }
    control.kill();
    thread::sleep(Duration::from_millis(100));
    let survived = bystander.try_wait().unwrap().is_none();
    let _ = bystander.kill();
    let _ = bystander.wait();
    assert!(survived);
}

#[test]
fn discovery_completed_run_reaps_stragglers_and_forgets_the_child_pid() {
    let dir = tempfile::tempdir().unwrap();
    const SLEEP: &str = "30.246";
    let script = discovery_script(
        dir.path(),
        "straggler",
        &format!("sleep {SLEEP} >/dev/null 2>&1 &\nprintf 'done-model\\n'"),
    );
    let (done, listing) = mpsc::channel();
    let run = DiscoveryRun::start(
        ProviderKind::Agy,
        (script, vec![]),
        discovery_timeout(),
        None,
        move |listing| done.send(listing).unwrap(),
    );
    listing.recv_timeout(Duration::from_secs(120)).unwrap();
    assert!(!run.control.owns_child());
    let deadline = Instant::now() + Duration::from_secs(120);
    while listing_contains(&format!("sleep {SLEEP}")) {
        assert!(Instant::now() < deadline, "straggler survived completion");
        thread::sleep(Duration::from_millis(50));
    }
}

#[test]
fn discovery_marker_is_scoped_to_the_owning_project() {
    let dir = tempfile::tempdir().unwrap();
    let tag = dir.path().join("tagged");
    let script = discovery_script(
        dir.path(),
        "tagged-models",
        &format!(
            "echo \"${{{}:-untagged}}\" > {}\nprintf 'm\\n'",
            MARKER,
            tag.display()
        ),
    );
    let listing = discover_models(
        &ProviderKind::Agy,
        &script,
        &[],
        discovery_timeout(),
        Some(dir.path()),
    );
    assert_eq!(listing.source, ListingSource::Live);
    // Without a state directory no daemon serves the project; the marker then
    // names the project itself.
    let expected = (dir.path().canonicalize()).unwrap().display().to_string();
    let tag = fs::read_to_string(&tag).unwrap();
    assert!(
        tag.starts_with(&expected),
        "marker not project-scoped: {tag} vs {expected}"
    );
}

#[cfg(unix)]
#[test]
fn discovery_bounds_readers_when_detached_descendant_holds_or_writes_pipes() {
    struct PidGuard(Vec<i32>);
    impl Drop for PidGuard {
        fn drop(&mut self) {
            for &pid in &self.0 {
                unsafe {
                    libc::kill(pid, libc::SIGKILL);
                }
            }
        }
    }

    fn read_pid(path: &Path, listing: &ModelListing) -> i32 {
        let deadline = Instant::now() + Duration::from_secs(120);
        loop {
            if let Ok(text) = fs::read_to_string(path)
                && let Ok(pid) = text.trim().parse::<i32>()
            {
                return pid;
            }
            assert!(
                Instant::now() < deadline,
                "detached descendant never recorded its pid at {}: {listing:?}",
                path.display()
            );
            thread::sleep(Duration::from_millis(10));
        }
    }

    fn wait_file_text(path: &Path) -> String {
        let deadline = Instant::now() + Duration::from_secs(120);
        loop {
            if let Ok(text) = fs::read_to_string(path)
                && !text.is_empty()
            {
                return text;
            }
            assert!(
                Instant::now() < deadline,
                "timed out waiting for {}",
                path.display()
            );
            thread::sleep(Duration::from_millis(10));
        }
    }

    let timeout = Duration::from_secs(8);
    // Far apart, so a busy machine cannot be mistaken for waiting on the
    // descendant or on a CLI that was not stopped: both live for `lifetime`.
    let max_elapsed = timeout + Duration::from_secs(45);
    let lifetime = timeout + Duration::from_secs(90);

    // Helper that writes a wrapper script spawning a detached descendant
    // (own session via start_new_session=True, discovery marker removed)
    // that inherits stdout and stderr.
    let make_wrapper = |dir: &Path,
                        name: &str,
                        mode: &str,
                        pid_file: &Path,
                        probe_file: &Path,
                        status_file: &Path| {
        let script_py = dir.join(format!("{name}.py"));
        let py = format!(
            r#"import errno, os, signal, subprocess, sys, time

marker = {marker:?}
mode = {mode:?}
pid_file = {pid_file:?}
probe_file = {probe_file:?}
status_file = {status_file:?}
lifetime = {lifetime:?}

descendant = r'''
import errno, os, signal, sys, time
signal.signal(signal.SIGPIPE, signal.SIG_IGN)
mode = sys.argv[1]
probe_file = sys.argv[2]
status_file = sys.argv[3]
deadline = time.monotonic() + float(sys.argv[4])
if mode.endswith("_chatty"):
    stdout_closed = False
    stderr_closed = False
    while time.monotonic() < deadline and not (stdout_closed and stderr_closed):
        if not stdout_closed:
            try:
                os.write(1, b"   \n")
            except BrokenPipeError:
                stdout_closed = True
            except OSError as e:
                if e.errno == errno.EPIPE:
                    stdout_closed = True
                else:
                    raise
        if not stderr_closed:
            try:
                os.write(2, b"noise\n")
            except BrokenPipeError:
                stderr_closed = True
            except OSError as e:
                if e.errno == errno.EPIPE:
                    stderr_closed = True
                else:
                    raise
        time.sleep(0.005)
    with open(status_file, "w") as f:
        f.write(f"stdout_closed={{stdout_closed}} stderr_closed={{stderr_closed}}\n")
else:
    while time.monotonic() < deadline and not os.path.exists(probe_file):
        time.sleep(0.01)
    def is_closed(fd):
        try:
            os.write(fd, b"x")
            return False
        except BrokenPipeError:
            return True
        except OSError as e:
            return e.errno == errno.EPIPE
    sc = is_closed(1)
    ec = is_closed(2)
    with open(status_file, "w") as f:
        f.write(f"stdout_closed={{sc}} stderr_closed={{ec}}\n")
'''

if mode.startswith("exit0"):
    sys.stdout.write("detached-model-a\ndetached-model-b\n")
    sys.stdout.flush()

env = dict(os.environ)
env.pop(marker, None)
proc = subprocess.Popen(
    [sys.executable, "-c", descendant, mode, probe_file, status_file, lifetime],
    stdin=subprocess.DEVNULL,
    stdout=None,
    stderr=None,
    env=env,
    start_new_session=True,
)
with open(pid_file, "w") as f:
    f.write(str(proc.pid))

if mode.startswith("exit0"):
    sys.exit(0)
else:
    time.sleep(float(lifetime))
"#,
            marker = MARKER,
            mode = mode,
            pid_file = pid_file.to_str().unwrap(),
            probe_file = probe_file.to_str().unwrap(),
            status_file = status_file.to_str().unwrap(),
            lifetime = lifetime.as_secs().to_string(),
        );
        fs::write(&script_py, py).unwrap();
        discovery_script(
            dir,
            name,
            &format!("exec python3 '{}'\n", script_py.display()),
        )
    };

    let dir = tempfile::tempdir().unwrap();
    let mut guard = PidGuard(Vec::new());

    let mut run_case = |name: &str, mode: &str, expect_alive_probe: bool| {
        let pid_file = dir.path().join(format!("{name}.pid"));
        let probe_file = dir.path().join(format!("{name}.probe"));
        let status_file = dir.path().join(format!("{name}.status"));
        let wrapper = make_wrapper(dir.path(), name, mode, &pid_file, &probe_file, &status_file);
        let start = Instant::now();
        let listing = discover_models(&ProviderKind::Agy, &wrapper, &[], timeout, None);
        let elapsed = start.elapsed();
        let pid = read_pid(&pid_file, &listing);
        guard.0.push(pid);
        assert!(
            elapsed < max_elapsed,
            "{mode} overran deadline: elapsed={elapsed:?} >= bound={max_elapsed:?}"
        );
        if expect_alive_probe {
            // Discovery must not have killed the unowned detached descendant.
            assert_eq!(
                unsafe { libc::kill(pid, 0) },
                0,
                "{mode}: detached descendant should still be alive (not owned by discovery)"
            );
            fs::write(&probe_file, "probe").unwrap();
        }
        let status = wait_file_text(&status_file);
        assert_eq!(
            status.trim(),
            "stdout_closed=True stderr_closed=True",
            "{mode}: readers did not release pipe ends: {status}"
        );
        listing
    };

    // 1. Wrapper prints models and exits 0; quiet detached descendant holds stdout & stderr.
    let listing = run_case("exit0-quiet", "exit0_quiet", true);
    assert_eq!(listing.source, ListingSource::Live);
    assert_eq!(listing.models, ["detached-model-a", "detached-model-b"]);
    assert_eq!(listing.failure, None);

    // 2. Wrapper times out; quiet detached descendant holds stdout & stderr.
    let listing = run_case("timeout-quiet", "timeout_quiet", true);
    assert_eq!(listing.source, ListingSource::Catalog);
    assert!(
        listing
            .failure
            .as_deref()
            .is_some_and(|f| f.contains("timed out after 8s")),
        "expected raw timeout reason, got {:?}",
        listing.failure
    );

    // 3. Wrapper prints models and exits 0; chatty detached descendant keeps writing to stdout & stderr.
    let listing = run_case("exit0-chatty", "exit0_chatty", false);
    assert_eq!(listing.source, ListingSource::Live);
    assert_eq!(listing.models, ["detached-model-a", "detached-model-b"]);
    assert_eq!(listing.failure, None);

    // 4. Wrapper times out; chatty detached descendant keeps writing to stdout & stderr.
    let listing = run_case("timeout-chatty", "timeout_chatty", false);
    assert_eq!(listing.source, ListingSource::Catalog);
    assert!(
        listing
            .failure
            .as_deref()
            .is_some_and(|f| f.contains("timed out after 8s")),
        "expected raw timeout reason, got {:?}",
        listing.failure
    );
}

/// The example with these profiles, each with its fallbacks.
fn with_fallbacks(profiles: &[(&str, &[&str])]) -> Config {
    let names: Vec<&str> = profiles.iter().map(|(name, _)| *name).collect();
    let mut config = Config::with_profiles(&names);
    for (name, fallbacks) in profiles {
        let fallbacks = fallbacks.iter().map(|name| (*name).to_owned());
        config.edit(name).fallback = fallbacks.collect();
    }
    config
}

#[test]
fn fallbacks_that_come_back_are_refused_with_their_path() {
    let itself = with_fallbacks(&[("b", &["b"])]);
    assert!(
        itself
            .problem()
            .ends_with("its fallbacks come back to it: b → b")
    );
    let around = with_fallbacks(&[("b", &["c"]), ("c", &["d"]), ("d", &["b"])]);
    let problem = "profile b: its fallbacks come back to it: b → c → d → b";
    assert!(around.problem().ends_with(problem), "{}", around.problem());
}

#[test]
fn a_fallback_chain_is_depth_first_without_repeats() {
    let mut config = with_fallbacks(&[("b", &["d"]), ("c", &["d", "e"]), ("d", &[]), ("e", &[])]);
    config.edit("agent").fallback = vec!["b".into(), "c".into()];
    config.validate().unwrap();
    for role in [RoleKind::Executor, RoleKind::Reviewer] {
        let chain = config
            .resolve_chain(WorkKind::Implementation, role)
            .unwrap();
        assert_eq!(
            chain.primary,
            config.resolve(WorkKind::Implementation, role).unwrap()
        );
        let names: Vec<_> = chain.fallbacks.iter().map(|p| &p.profile).collect();
        assert_eq!(names, ["b", "d", "c", "e"]);
        assert!(chain.fallbacks.iter().all(|resolved| {
            resolved.work_kind == WorkKind::Implementation
                && resolved.role == role
                && resolved.provider == ProviderKind::Codex
                && resolved.binary == Path::new("codex")
        }));
    }
}

#[test]
fn what_works_only_in_part_is_warned_about() {
    let mut config = with_fallbacks(&[("b", &["c"]), ("c", &[])]);
    config.edit("agent").fallback = vec!["b".into()];
    config.validate().unwrap();
    let shared =
        "profile b: its fallback c also runs on codex, so it may share the same quota or login";
    assert_eq!(config.warnings(), [shared]);

    let mut config = Config::example();
    config.edit("agent").provider = ProviderKind::Gemini;
    let effort = "profile agent: Gemini has no setting for the effort";
    assert_eq!(config.warnings(), [effort]);
}
