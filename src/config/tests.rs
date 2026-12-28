use super::discovery::{ListingSource, discover_models};
use super::*;
use crate::Error;
use crate::lean::process_tree::{MARKER, listing_contains, marker};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};
use std::{env, fs, iter, thread};

#[test]
fn configuration_errors_explain_location_and_repair_without_values() {
    let example = include_str!("../../examples/antislop.toml");
    for (source, expected, repair) in [
        (
            example.replace("effort = \"high\"", "effort = \"secret-value\""),
            "unsupported value",
            "allowed values",
        ),
        (
            example.replace("[policy]", "[policy]\nunknown_setting = \"secret-value\""),
            "unknown field `unknown_setting`",
            "remove the unknown field",
        ),
        (
            example.replace("local_commits = true", "local_commits = \"secret-value\""),
            "incorrect value or type",
            "expected a boolean",
        ),
    ] {
        let error = Config::from_toml(&source).unwrap_err().to_string();
        assert!(error.contains(expected), "{error}");
        assert!(error.contains(repair), "{error}");
        assert!(!error.contains("secret-value"), "{error}");
    }
    let error = Config::from_toml("schema_version = [")
        .unwrap_err()
        .to_string();
    assert!(error.contains("line 1, column"), "{error}");
    assert!(error.contains("to fix:"), "{error}");
}

#[test]
fn effort_levels_reach_the_cli() {
    let example = include_str!("../../examples/antislop.toml");
    for (name, expected) in [
        ("low", "low"),
        ("medium", "medium"),
        ("high", "high"),
        ("xhigh", "xhigh"),
    ] {
        let config = Config::from_toml(
            &example.replace("effort = \"high\"", &format!("effort = \"{name}\"")),
        )
        .unwrap();
        for provider in [
            ProviderKind::Codex,
            ProviderKind::Agy,
            ProviderKind::Claude,
            ProviderKind::Opencode,
            ProviderKind::Gemini,
            ProviderKind::Pi,
        ] {
            let mut config = config.clone();
            let provider_config = config.providers[&ProviderKind::Codex].clone();
            config.providers.insert(provider, provider_config);
            config.profiles.get_mut("agent").unwrap().provider = provider;
            let resolved = config
                .resolve(WorkKind::Orchestration, RoleKind::Orchestrator)
                .unwrap();
            assert_eq!(
                resolved.native_effort.as_deref(),
                (provider != ProviderKind::Gemini).then_some(expected)
            );
            assert_eq!(serde_json::to_value(resolved.effort).unwrap(), expected);
        }
    }
    assert!(Config::from_toml(&example.replace("effort = \"high\"", "effort = \"typo\"")).is_err());
}

#[test]
fn the_example_routes_every_kind_to_a_worker_and_a_reviewer() {
    let text = include_str!("../../examples/antislop.toml");
    let config = Config::from_toml(text).unwrap();
    for kind in config
        .routing
        .keys()
        .filter(|kind| **kind != WorkKind::Orchestration)
    {
        assert_eq!(
            config.resolve(*kind, RoleKind::Executor).unwrap().work_kind,
            *kind
        );
        let reviewer = config.resolve(*kind, RoleKind::Reviewer).unwrap();
        assert_eq!(reviewer.role, RoleKind::Reviewer);
    }
    let orchestrator = config
        .resolve(WorkKind::Orchestration, RoleKind::Orchestrator)
        .unwrap();
    assert_eq!(orchestrator.provider, ProviderKind::Agy);
    assert_eq!(orchestrator.profile, "agent");
    assert_eq!(orchestrator.native_effort.as_deref(), Some("high"));
    assert_eq!(config.profiles.len(), 1);
    assert_eq!(config.providers.len(), 6);

    let repo_config = Config::from_toml(include_str!("../../antislop.toml")).unwrap();
    // Which profiles and providers it names is the maintainer's choice; that
    // every kind of work resolves to a worker and a reviewer is not.
    assert_eq!(
        repo_config.routing.keys().collect::<Vec<_>>(),
        config.routing.keys().collect::<Vec<_>>()
    );
    for kind in repo_config.routing.keys() {
        if *kind == WorkKind::Orchestration {
            repo_config.resolve(*kind, RoleKind::Orchestrator).unwrap();
        } else {
            repo_config.resolve(*kind, RoleKind::Executor).unwrap();
            repo_config.resolve(*kind, RoleKind::Reviewer).unwrap();
        }
    }
}

#[test]
fn profile_command_supports_platform_launchers_for_workers_and_reviewers() {
    let text = format!(
        "{}\n\
         [profiles.execution]\nprovider = \"codex\"\ncommand = \"omlx launch codex\"\neffort = \"high\"\n\
         [profiles.review]\nprovider = \"codex\"\ncommand = [\"ollama\", \"launch\", \"codex\"]\neffort = \"medium\"\n",
        include_str!("../../examples/antislop.toml").replace(
            "[routing.implementation]\nexecutor = \"agent\"\nreviewer = \"agent\"",
            "[routing.implementation]\nexecutor = \"execution\"\nreviewer = \"review\"",
        )
    );
    let config = Config::from_toml(&text).unwrap();
    let orchestrator = config
        .resolve(WorkKind::Orchestration, RoleKind::Orchestrator)
        .unwrap();
    assert_eq!(orchestrator.binary, PathBuf::from("agy"));
    assert!(orchestrator.args.is_empty());

    let worker = config
        .resolve(WorkKind::Implementation, RoleKind::Executor)
        .unwrap();
    assert_eq!(worker.provider, ProviderKind::Codex);
    assert_eq!(worker.binary, PathBuf::from("omlx"));
    assert_eq!(worker.args, vec!["launch", "codex"]);
    assert_eq!(worker.native_effort.as_deref(), Some("high"));

    let reviewer = config
        .resolve(WorkKind::Implementation, RoleKind::Reviewer)
        .unwrap();
    assert_eq!(reviewer.provider, ProviderKind::Codex);
    assert_eq!(reviewer.binary, PathBuf::from("ollama"));
    assert_eq!(reviewer.args, vec!["launch", "codex"]);
    assert_eq!(reviewer.native_effort.as_deref(), Some("medium"));
}

#[test]
fn command_resolution_preserves_precedence_and_argument_order() {
    let provider = ProviderConfig {
        binary: PathBuf::from("provider"),
        args: vec!["provider-arg".into()],
        command: None,
    };
    let mut profile = Profile {
        fallback: vec![],
        provider: ProviderKind::Pi,
        binary: None,
        args: vec!["profile-arg".into()],
        command: None,
        model: None,
        effort: Effort::High,
    };
    assert_eq!(
        resolve_command(&provider, &profile).unwrap(),
        (
            PathBuf::from("provider"),
            vec!["provider-arg".into(), "profile-arg".into()]
        )
    );

    let provider = ProviderConfig {
        command: Some(CommandLine(vec!["provider-wrapper".into(), "base".into()])),
        ..provider
    };
    assert_eq!(
        resolve_command(&provider, &profile).unwrap(),
        (
            PathBuf::from("provider-wrapper"),
            vec!["base".into(), "provider-arg".into(), "profile-arg".into()]
        )
    );

    profile.binary = Some(PathBuf::from("profile-binary"));
    assert_eq!(
        resolve_command(&provider, &profile).unwrap(),
        (PathBuf::from("profile-binary"), vec!["profile-arg".into()])
    );

    profile.command = Some(CommandLine(vec![
        "profile-wrapper".into(),
        "command".into(),
    ]));
    assert_eq!(
        resolve_command(&provider, &profile).unwrap(),
        (
            PathBuf::from("profile-wrapper"),
            vec!["command".into(), "profile-arg".into()]
        )
    );
}

#[test]
fn a_route_to_a_missing_profile_is_rejected() {
    let mut config = Config::from_toml(include_str!("../../examples/antislop.toml")).unwrap();
    config
        .routing
        .get_mut(&WorkKind::Research)
        .unwrap()
        .executor = "nobody".into();
    assert!(config.validate().is_err());
}

#[test]
fn validation_issues_have_precise_paths_and_the_wrapper_remains_compatible() {
    let mut config = Config::from_toml(include_str!("../../examples/antislop.toml")).unwrap();
    config
        .providers
        .get_mut(&ProviderKind::Codex)
        .unwrap()
        .binary = PathBuf::from("");
    config.profiles.get_mut("agent").unwrap().model = Some(" \n".into());
    config
        .routing
        .get_mut(&WorkKind::Research)
        .unwrap()
        .reviewer = "missing-reviewer".into();

    let issues = config.validation_issues();
    let has_issue = |path: &[&str], message: &str| {
        issues.iter().any(|issue| {
            issue
                .path
                .iter()
                .map(String::as_str)
                .eq(path.iter().copied())
                && issue.message.contains(message)
        })
    };
    assert!(has_issue(
        &["providers", "codex", "binary"],
        "provider binary must be a nonempty Unicode path"
    ));
    assert!(has_issue(
        &["profiles", "agent", "model"],
        "model must be nonempty"
    ));
    assert!(has_issue(
        &["routing", "research", "reviewer"],
        "routing.research.reviewer refers to a missing profile"
    ));

    let compatibility = config.validate().unwrap_err().to_string();
    assert_eq!(compatibility, issues[0].message);
    assert!(compatibility.contains("provider binary"));
}

#[test]
fn validation_issues_locate_missing_sections_and_routes() {
    let mut config = Config::from_toml(include_str!("../../examples/antislop.toml")).unwrap();
    config.providers.clear();
    config.profiles.clear();
    config.routing.remove(&WorkKind::Options);
    config.routing.remove(&WorkKind::Planning);

    let issues = config.validation_issues();
    for path in [
        vec!["providers"],
        vec!["profiles"],
        vec!["routing", "options"],
        vec!["routing", "planning"],
    ] {
        let path = path.into_iter().map(str::to_owned).collect::<Vec<_>>();
        assert!(
            issues.iter().any(|issue| issue.path == path),
            "missing section issue for {path:?} in {issues:?}"
        );
    }
}

#[test]
fn fail_fast_validation_stops_at_the_first_issue_and_matches_full_collection() {
    let mut config = Config::from_toml(include_str!("../../examples/antislop.toml")).unwrap();
    // Several independent failures, in traversal order: provider binary,
    // profile model, then a routing reviewer.
    config
        .providers
        .get_mut(&ProviderKind::Codex)
        .unwrap()
        .binary = PathBuf::from("");
    config
        .providers
        .get_mut(&ProviderKind::Claude)
        .unwrap()
        .binary = PathBuf::from("");
    config.profiles.get_mut("agent").unwrap().model = Some(" \n".into());
    config
        .routing
        .get_mut(&WorkKind::Research)
        .unwrap()
        .reviewer = "missing-reviewer".into();

    let (first, counts) = crate::config::validation::collect_with_counts(&config, true);
    assert_eq!(
        first.len(),
        1,
        "fail-fast collects exactly one issue: {first:?}"
    );
    assert_eq!(first[0].path.len(), 3);
    assert_eq!(first[0].path[0], "providers");
    assert_eq!(first[0].path[2], "binary");
    assert!(
        first[0].message.contains("provider binary"),
        "{}",
        first[0].message
    );
    // A provider failed before the remaining providers, so no profile,
    // routing or gate-route entry was visited.
    assert!(counts.providers < config.providers.len(), "{counts:?}");
    assert_eq!(counts.profiles, 0, "{counts:?}");
    assert_eq!(counts.routing, 0, "{counts:?}");
    assert_eq!(counts.gate_routes, 0, "{counts:?}");
    // The compatibility wrapper returns the same first error.
    assert_eq!(config.validate().unwrap_err().to_string(), first[0].message);

    // Full collection visits everything and preserves deterministic order.
    let (all, full_counts) = crate::config::validation::collect_with_counts(&config, false);
    assert!(all.len() >= 4, "{all:?}");
    assert_eq!(all[0], first[0]);
    assert_eq!(full_counts.providers, config.providers.len());
    assert_eq!(full_counts.profiles, config.profiles.len());
    assert_eq!(full_counts.routing, config.routing.len());
    assert!(full_counts.gate_routes > 0);
    assert_eq!(all, config.validation_issues());
}

#[test]
fn fail_fast_validation_skips_later_sections_for_a_schema_failure() {
    let mut config = Config::from_toml(include_str!("../../examples/antislop.toml")).unwrap();
    config.schema_version = 5;
    config.providers.clear();
    let (first, counts) = crate::config::validation::collect_with_counts(&config, true);
    assert_eq!(first.len(), 1);
    assert_eq!(first[0].path, vec!["schema_version"]);
    assert_eq!(counts, crate::config::validation::VisitCounts::default());
    let all = config.validation_issues();
    assert_eq!(all[0], first[0]);
    assert!(all.len() > 1);
}

#[test]
fn routing_assigns_a_shared_profile_to_different_work_kinds_and_roles() {
    let mut config = Config::from_toml(include_str!("../../examples/antislop.toml")).unwrap();
    let mut shared = config.profiles["agent"].clone();
    shared.provider = ProviderKind::Pi;
    config.providers.insert(
        ProviderKind::Pi,
        ProviderConfig {
            binary: "pi".into(),
            args: vec![],
            command: None,
        },
    );
    config.profiles = BTreeMap::from([("shared".into(), shared)]);
    config.orchestrator.profile = "shared".into();
    for route in config.routing.values_mut() {
        route.executor = "shared".into();
        route.reviewer = "shared".into();
    }
    config.validate().unwrap();
    for kind in config.routing.keys().copied() {
        let worker_role = if kind == WorkKind::Orchestration {
            RoleKind::Orchestrator
        } else {
            RoleKind::Executor
        };
        for role in [worker_role, RoleKind::Reviewer] {
            let resolved = config.resolve(kind, role).unwrap();
            assert_eq!(resolved.profile, "shared");
            assert_eq!(resolved.provider, ProviderKind::Pi);
            assert_eq!(resolved.work_kind, kind);
            assert_eq!(resolved.role, role);
        }
    }
    // Profile reuse must not introduce implicit routes or invalid roles.
    assert!(
        config
            .resolve(WorkKind::Implementation, RoleKind::Orchestrator)
            .is_err()
    );
    assert!(
        config
            .resolve(WorkKind::Orchestration, RoleKind::Executor)
            .is_err()
    );
    config.routing.remove(&WorkKind::Research);
    assert!(
        config
            .resolve(WorkKind::Research, RoleKind::Executor)
            .is_err()
    );
    assert!(
        config
            .resolve(WorkKind::Research, RoleKind::Reviewer)
            .is_err()
    );
}

#[test]
fn assignments_still_require_existing_profiles_and_consistent_orchestration() {
    let original = Config::from_toml(include_str!("../../examples/antislop.toml")).unwrap();
    let mut config = original.clone();
    config.orchestrator.profile = "missing".into();
    assert!(config.validate().is_err());

    let mut config = original.clone();
    config
        .routing
        .get_mut(&WorkKind::Research)
        .unwrap()
        .reviewer = "missing".into();
    assert!(config.validate().is_err());

    let mut config = original;
    let other = config.profiles["agent"].clone();
    config.profiles.insert("other".into(), other);
    config
        .routing
        .get_mut(&WorkKind::Orchestration)
        .unwrap()
        .executor = "other".into();
    let error = config.validate().unwrap_err().to_string();
    assert!(
        error.contains("routing.orchestration.executor must match orchestrator.profile"),
        "{error}"
    );
}

#[test]
fn obsolete_configuration_is_rejected_without_echoing_values() {
    let example = include_str!("../../examples/antislop.toml");
    for (header, field) in [
        ("[providers.codex]", "isolation = \"read_only\""),
        ("[providers.codex]", "isolation_levels = [\"read_only\"]"),
        ("[providers.codex]", "managed_home = \"/secret/home\""),
        ("[providers.codex]", "effort_map = { high = \"secret\" }"),
        ("[profiles.agent]", "native_effort = \"secret\""),
        ("[profiles.agent]", "work_kinds = [\"orchestration\"]"),
        ("[profiles.agent]", "roles = [\"orchestrator\"]"),
        ("[policy]", "revision = 1"),
        ("[policy]", "local_checks = true"),
        ("[orchestrator]", "review_checks_per_part = 24"),
        ("", "role_providers = { executor = [\"agy\"] }"),
    ] {
        let source = if header.is_empty() {
            format!("{field}\n{example}")
        } else {
            example.replace(header, &format!("{header}\n{field}"))
        };
        let error = Config::from_toml(&source).unwrap_err().to_string();
        assert!(
            error.contains("invalid TOML configuration"),
            "{field}: {error}"
        );
        assert!(!error.contains("secret"), "{error}");
    }
    for effort in ["light", "standard", "deep"] {
        assert!(
            Config::from_toml(
                &example.replace("effort = \"high\"", &format!("effort = \"{effort}\""))
            )
            .is_err()
        );
    }
    assert!(Config::from_toml(&format!("{example}\n[workspace]\nmode = \"in-place\"\n")).is_err());
}

#[test]
fn required_rigor_routes_are_always_validated() {
    let source = include_str!("../../examples/antislop.toml");
    for kind in [
        WorkKind::Options,
        WorkKind::Analysis,
        WorkKind::Architecture,
        WorkKind::CodeQuality,
        WorkKind::Testing,
        WorkKind::SecurityPerformance,
    ] {
        let mut config = Config::from_toml(source).unwrap();
        config.routing.remove(&kind);
        assert!(config.validate().is_err(), "accepted missing {kind:?}");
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
fn advisory_ui_design_requires_no_routing_entry() {
    // Example-shaped configurations never carried [routing.ui_design]; the
    // advisory exemption keeps them valid across the upgrade.
    let mut config = Config::from_toml(include_str!("../../examples/antislop.toml")).unwrap();
    config.routing.remove(&WorkKind::UiDesign);
    assert!(!config.routing.contains_key(&WorkKind::UiDesign));
    config.validate().unwrap();
    // An on-demand ui_design consult resolves the research route's executor.
    let research_executor = config.routing[&WorkKind::Research].executor.clone();
    let resolved = config
        .resolve(WorkKind::UiDesign, RoleKind::Executor)
        .unwrap();
    assert_eq!(resolved.profile, research_executor);
    assert_eq!(resolved.work_kind, WorkKind::UiDesign);
}

#[test]
fn the_planner_resolves_the_planning_executor_and_nothing_else() {
    let mut config = Config::from_toml(include_str!("../../examples/antislop.toml")).unwrap();
    let planner_profile = config.profiles["agent"].clone();
    config
        .profiles
        .insert("planner_profile".into(), planner_profile);
    config
        .routing
        .get_mut(&WorkKind::Planning)
        .unwrap()
        .executor = "planner_profile".into();
    let planner = config
        .resolve(WorkKind::Planning, RoleKind::Planner)
        .unwrap();
    assert_eq!(planner.profile, "planner_profile");
    assert_eq!(planner.role, RoleKind::Planner);
    let provider = config.providers[&ProviderKind::Codex].clone();
    config.providers.insert(ProviderKind::Pi, provider);
    config.profiles.get_mut("planner_profile").unwrap().provider = ProviderKind::Pi;
    assert_eq!(
        config
            .resolve(WorkKind::Planning, RoleKind::Planner)
            .unwrap()
            .provider,
        ProviderKind::Pi
    );
    for kind in [WorkKind::Orchestration, WorkKind::Implementation] {
        assert!(config.resolve(kind, RoleKind::Planner).is_err());
    }
    config.routing.remove(&WorkKind::Planning);
    assert!(config.validate().is_err());
    assert!(
        config
            .resolve(WorkKind::Planning, RoleKind::Planner)
            .is_err()
    );
}

#[test]
fn retired_policy_fields_and_routing_kinds_are_rejected_with_migration_instructions() {
    let source = include_str!("../../examples/antislop.toml");
    for field in ["required_gates", "local_options"] {
        let text = source.replace("[policy]", &format!("[policy]\n{field} = false"));
        let error = Config::from_toml(&text).unwrap_err().to_string();
        assert!(
            error.contains("remove policy.required_gates") && error.contains("schema_version = 6"),
            "{error}"
        );
    }
    for retired in [
        "refactoring",
        "static_analysis",
        "security",
        "performance",
        "integration",
    ] {
        let text = format!(
            "{source}\n[routing.{retired}]\nexecutor = \"execution\"\nreviewer = \"review\"\n"
        );
        let error = Config::from_toml(&text).unwrap_err().to_string();
        assert!(
            error.contains("routing.code_quality")
                && error.contains("routing.security_performance")
                && error.contains("schema_version = 6"),
            "{retired}: {error}"
        );
    }
    let error = Config::from_toml(&source.replace("schema_version = 6", "schema_version = 5"))
        .unwrap_err()
        .to_string();
    assert!(error.contains("schema_version = 6"), "{error}");
}

#[test]
fn load_and_resolve_preserve_file_error_context_and_role_selection() {
    let fixture = crate::test_resources::tempdir();
    let path = fixture.path().join("antislop.toml");
    fs::write(&path, include_str!("../../examples/antislop.toml")).unwrap();
    let loaded = Config::load(&path).unwrap();
    let executor = loaded
        .resolve(WorkKind::Implementation, RoleKind::Executor)
        .unwrap();
    assert_eq!(executor.profile, "agent");
    assert_eq!(executor.role, RoleKind::Executor);
    let reviewer = loaded
        .resolve(WorkKind::Implementation, RoleKind::Reviewer)
        .unwrap();
    assert_eq!(reviewer.profile, "agent");
    assert_eq!(reviewer.role, RoleKind::Reviewer);

    let invalid = fixture.path().join("invalid.toml");
    fs::write(&invalid, "schema_version = [").unwrap();
    let error = Config::load(&invalid).unwrap_err().to_string();
    assert!(error.contains(invalid.to_str().unwrap()), "{error}");
    assert!(error.contains("line 1, column"), "{error}");
    assert!(error.contains("to fix:"), "{error}");

    let error = Config::load(&fixture.path().join("missing-config-test.toml"));
    assert!(matches!(error, Err(Error::Io(error)) if error.kind() == std::io::ErrorKind::NotFound));
}

#[test]
fn previous_configuration_schemas_are_rejected_without_a_fallback() {
    for version in [2, 3, 4, 5] {
        let source = include_str!("../../examples/antislop.toml")
            .replace("schema_version = 6", &format!("schema_version = {version}"));
        let error = Config::from_toml(&source).unwrap_err().to_string();
        assert!(error.contains("schema_version = 6"), "{error}");
    }
}

#[test]
fn removed_permission_and_execution_budget_settings_are_rejected() {
    let source = include_str!("../../examples/antislop.toml");
    for setting in [
        r#"mode = "supervised""#,
        "unrestricted = true",
        "local_write = true",
        "max_parallel = 4",
        "max_tasks = 100",
    ] {
        let candidate = source.replace("[policy]", &format!("[policy]\n{setting}"));
        assert!(
            Config::from_toml(&candidate)
                .unwrap_err()
                .to_string()
                .contains("unknown field"),
            "{setting}"
        );
    }
}

#[test]
fn legacy_context_route_is_rejected_with_migration_guidance() {
    let text = format!(
        "{}\n[routing.context]\nexecutor = \"deleted-context-agent\"\nreviewer = \"deleted-reviewer\"\n",
        include_str!("../../examples/antislop.toml")
    );
    let error = Config::from_toml(&text).unwrap_err().to_string();
    assert!(error.contains("retired routing work kind"), "{error}");
    // The same word elsewhere is only a wrong value.
    let text = include_str!("../../examples/antislop.toml")
        .replace("provider = \"agy\"", "provider = \"security\"");
    let error = Config::from_toml(&text).unwrap_err().to_string();
    assert!(error.contains("unsupported value; expected"), "{error}");
}

#[test]
fn a_configuration_error_tells_a_wrong_value_from_wrong_toml() {
    let example = include_str!("../../examples/antislop.toml");
    let message = |text: &str| Config::from_toml(text).unwrap_err().to_string();
    let command = message(&example.replace("binary = \"agy\"", "command = 5"));
    assert!(
        command.contains("command must be a string or an array of strings"),
        "{command}"
    );
    let effort = message(&example.replace("effort = \"high\"", "effort = [\"a, expected b\"]"));
    assert!(
        !effort.contains("syntax") && !effort.contains("a, "),
        "{effort}"
    );
    let syntax = message(&example.replace("effort = \"high\"", "effort = \"high"));
    assert!(syntax.contains("invalid TOML syntax"), "{syntax}");
}

#[test]
fn a_syntax_error_names_the_risk_list_it_is_in_and_no_other() {
    let example = include_str!("../../examples/antislop.toml");
    let message = |before: &str| {
        let text = format!("{before}\n{example}");
        Config::from_toml(&text).unwrap_err().to_string()
    };
    let inside = message("review_risks.analysis = [\n  { id = \"R900\", problem = \"SECRET },\n]");
    assert!(inside.contains("review_risks.analysis"), "{inside}");
    assert!(!inside.contains("SECRET"), "{inside}");
    let after = message("review_risks.analysis = []\nlocal = \"SECRET");
    assert!(after.contains("invalid TOML syntax"), "{after}");
    assert!(
        !after.contains("review_risks") && !after.contains("SECRET"),
        "{after}"
    );
}

#[test]
fn an_unreadable_configuration_file_is_named() {
    let missing = tempfile::tempdir().unwrap().path().join("antislop.toml");
    let error = Config::load(&missing).unwrap_err().to_string();
    assert!(error.contains(&missing.display().to_string()), "{error}");
}

#[test]
fn settings_that_change_nothing_are_warned_about() {
    let source = include_str!("../../examples/antislop.toml").replace(
        "provider = \"agy\"",
        "provider = \"gemini\"\nbinary = \"one\"\ncommand = \"two\"",
    );
    let source = source.replace(
        "[providers.gemini]",
        "[providers.gemini]\ncommand = \"three\"",
    );
    let config = Config::from_toml(&source).unwrap();
    let warned: Vec<String> = config
        .warnings()
        .into_iter()
        .map(|warning| warning.path.join("."))
        .collect();
    assert_eq!(
        warned,
        [
            "profiles.agent.binary",
            "profiles.agent.effort",
            "providers.gemini.binary"
        ]
    );
}

#[test]
fn work_that_nobody_is_configured_for_names_the_table_to_add() {
    let example = Config::from_toml(include_str!("../../examples/antislop.toml")).unwrap();
    let mut config = example;
    config.routing.remove(&WorkKind::SecurityPerformance);
    let error = config
        .resolve(WorkKind::SecurityPerformance, RoleKind::Executor)
        .unwrap_err()
        .to_string();
    assert!(error.contains("[routing.security_performance]"), "{error}");
}

#[test]
fn pi_commands_round_trip_without_reinterpreting_wrapper_tokens() {
    let example = include_str!("../../examples/antislop.toml")
        .replace("provider = \"agy\"", "provider = \"pi\"");
    for (command, binary, prefix) in [
        (r#""pi""#, "pi", vec![]),
        (r#""unsloth start pi""#, "unsloth", vec!["start", "pi"]),
        (
            r#"["unsloth", "launch", "pi"]"#,
            "unsloth",
            vec!["launch", "pi"],
        ),
    ] {
        let source = example
            .replacen(
                "binary = \"pi\"",
                &format!("command = {command}\nargs = [\"--custom\", \"wartość ze spacjami 👩‍💻\"]"),
                1,
            )
            .replace(
                "[profiles.agent]",
                "[profiles.agent]\nargs = [\"profile-tail\"]\nmodel = \"provider/model\"",
            );
        let config = Config::from_toml(&source).unwrap();
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("pi.toml");
        fs::write(&path, &source).unwrap();
        assert_eq!(Config::load(&path).unwrap(), config);
        let saved = serde_json::to_value(&config).unwrap();
        let loaded: Config = serde_json::from_value(saved).unwrap();
        loaded.validate().unwrap();
        assert_eq!(config, loaded);
        let resolved = loaded
            .resolve(WorkKind::Orchestration, RoleKind::Orchestrator)
            .unwrap();
        assert_eq!(resolved.provider, ProviderKind::Pi);
        assert_eq!(resolved.binary, PathBuf::from(binary));
        let mut expected = prefix;
        expected.extend(["--custom", "wartość ze spacjami 👩‍💻", "profile-tail"]);
        assert_eq!(resolved.args, expected);
        assert_eq!(resolved.model.as_deref(), Some("provider/model"));
    }
}

#[test]
fn pi_invalid_settings_keep_existing_configuration_diagnostics() {
    let example = include_str!("../../examples/antislop.toml")
        .replace("provider = \"agy\"", "provider = \"pi\"");
    for (before, after, expected) in [
        (
            "binary = \"pi\"",
            "command = []",
            "command tokens must be nonempty",
        ),
        (
            "effort = \"high\"",
            "effort = \"secret-value\"",
            "allowed values",
        ),
        (
            "[profiles.agent]",
            "[profiles.agent]\nmodel = \"\"",
            "model must be nonempty",
        ),
    ] {
        let error = Config::from_toml(&example.replace(before, after))
            .unwrap_err()
            .to_string();
        assert!(error.contains(expected), "{error}");
        assert!(!error.contains("secret-value"), "{error}");
    }
}

#[test]
fn single_agent_is_optional_and_rejects_non_boolean_values() {
    let example = include_str!("../../examples/antislop.toml");
    let legacy = example.replace("single_agent = false", "");
    assert!(!Config::from_toml(&legacy).unwrap().policy.single_agent);
    let serial = example.replace("single_agent = false", "single_agent = true");
    let config = Config::from_toml(&serial).unwrap();
    assert!(config.policy.single_agent);
    assert_eq!(
        serde_json::from_value::<Config>(serde_json::to_value(&config).unwrap()).unwrap(),
        config
    );
    let error = Config::from_toml(&example.replace("single_agent = false", "single_agent = 1"))
        .unwrap_err()
        .to_string();
    assert!(error.contains("expected a boolean"), "{error}");
}

fn discovery_script(directory: &Path, name: &str, body: &str) -> PathBuf {
    let path = directory.join(name);
    fs::write(&path, format!("#!/bin/sh\n{body}")).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
    }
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
fn discovery_cancellation_kills_child_and_delivers_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let script = discovery_script(dir.path(), "cancel-me", "sleep 30.555");
    let delivered = Arc::new(AtomicBool::new(false));
    let delivered2 = delivered.clone();
    let control = Arc::new(DiscoveryControl::new());
    let mut run = DiscoveryRun::start(
        control.clone(),
        ProviderKind::Agy,
        script,
        vec![],
        Duration::from_secs(30),
        None,
        move |_listing| {
            delivered2.store(true, Ordering::SeqCst);
        },
    );
    thread::sleep(Duration::from_millis(300));
    let start = Instant::now();
    assert!(run.shutdown(Duration::from_secs(20)));
    assert!(start.elapsed() < Duration::from_secs(25));
    assert!(!delivered.load(Ordering::SeqCst));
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
    let control = Arc::new(DiscoveryControl::new());
    let run = DiscoveryRun::start(
        control.clone(),
        ProviderKind::Agy,
        script,
        vec![],
        discovery_timeout(),
        None,
        |_listing| {},
    );
    let deadline = Instant::now() + Duration::from_secs(120);
    while !run.is_finished() {
        assert!(Instant::now() < deadline, "discovery never finished");
        thread::sleep(Duration::from_millis(20));
    }
    assert!(!control.owns_child());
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

    fn read_pid(path: &Path) -> i32 {
        let deadline = Instant::now() + Duration::from_secs(120);
        loop {
            if let Ok(text) = fs::read_to_string(path)
                && let Ok(pid) = text.trim().parse::<i32>()
            {
                return pid;
            }
            assert!(
                Instant::now() < deadline,
                "detached descendant never recorded its pid at {}",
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
        let pid = read_pid(&pid_file);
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

fn example_with_fallbacks(agent_list: &str, codex_profiles: &[(&str, &str)]) -> String {
    let mut text = include_str!("../../examples/antislop.toml").replace(
        "[profiles.agent]\n",
        &format!("[profiles.agent]\nfallback = {agent_list}\n"),
    );
    for (name, fallback) in codex_profiles {
        text.push_str(&format!(
            "\n[profiles.{name}]\nprovider = \"codex\"\neffort = \"high\"\nfallback = {fallback}\n"
        ));
    }
    text
}

#[test]
fn bad_fallback_entries_are_rejected_on_load_naming_the_entry() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("antislop.toml");
    for (list, others, entry, problem) in [
        (
            r#"["ghost"]"#,
            vec![],
            r#"profiles."agent".fallback[0]"#,
            r#""ghost" is not a profile"#,
        ),
        (
            r#"["agent"]"#,
            vec![],
            r#"profiles."agent".fallback[0]"#,
            "names its own profile",
        ),
        (
            r#"["b", "b"]"#,
            vec![("b", "[]")],
            r#"profiles."agent".fallback[1]"#,
            r#""b" is already listed"#,
        ),
        (
            r#"["b"]"#,
            vec![("b", r#"["agent"]"#)],
            r#"profiles."b".fallback[0]"#,
            "fallback cycle agent -> b -> agent",
        ),
    ] {
        fs::write(&path, example_with_fallbacks(list, &others)).unwrap();
        let error = Config::load(&path).unwrap_err().to_string();
        assert!(error.contains(&format!("{entry}: {problem}")), "{error}");
    }
}

#[test]
fn a_fallback_cycle_is_reported_once_with_its_path() {
    let mut config = Config::from_toml(&example_with_fallbacks(
        r#"["b", "c"]"#,
        &[("b", "[]"), ("c", "[]"), ("d", "[]")],
    ))
    .unwrap();
    for (name, next) in [("b", "c"), ("c", "d"), ("d", "b")] {
        config.profiles.get_mut(name).unwrap().fallback = vec![next.into()];
    }
    let issues = config.validation_issues();
    assert_eq!(issues.len(), 1, "{issues:?}");
    assert_eq!(issues[0].path, ["profiles", "d", "fallback"]);
    assert_eq!(
        issues[0].message,
        r#"profiles."d".fallback[0]: fallback cycle b -> c -> d -> b; remove one of these entries"#
    );
    let chain = config.resolve_chain(WorkKind::Implementation, RoleKind::Executor);
    assert_eq!(chain.unwrap_err().to_string(), issues[0].message);
}

#[test]
fn a_fallback_chain_is_depth_first_without_repeats() {
    let config = Config::from_toml(&example_with_fallbacks(
        r#"["b", "c"]"#,
        &[
            ("b", r#"["d"]"#),
            ("c", r#"["d", "e"]"#),
            ("d", "[]"),
            ("e", "[]"),
        ],
    ))
    .unwrap();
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
fn a_version_6_file_without_fallback_loads_and_serializes_as_before() {
    let config = Config::from_toml(include_str!("../../examples/antislop.toml")).unwrap();
    assert_eq!(config.schema_version, 6);
    let serialized = serde_json::to_string(&config).unwrap();
    assert!(!serialized.contains("fallback"), "{serialized}");
    let resolved = config
        .resolve(WorkKind::Implementation, RoleKind::Executor)
        .unwrap();
    assert_eq!(
        config
            .resolve_chain(WorkKind::Implementation, RoleKind::Executor)
            .unwrap(),
        ProfileChain::from(resolved)
    );
}

#[test]
fn a_same_provider_fallback_warns_without_blocking_the_load() {
    let config = Config::from_toml(&example_with_fallbacks(
        r#"["b"]"#,
        &[("b", r#"["c"]"#), ("c", "[]")],
    ))
    .unwrap();
    assert!(config.validation_issues().is_empty());
    let warnings = config.warnings();
    assert_eq!(warnings.len(), 1, "{warnings:?}");
    assert_eq!(warnings[0].path, ["profiles", "b", "fallback"]);
    assert_eq!(
        warnings[0].message,
        r#"profiles."b".fallback[0]: "c" is also on provider codex; it may share the same quota or login"#
    );
}

#[test]
fn code_size_limits_are_optional_and_checked() {
    let source = include_str!("../../examples/antislop.toml");
    let read = |extra: &str| Config::from_toml(&format!("{source}\n{extra}"));
    let default = read("").unwrap();
    assert!(default.code_size.enabled);
    assert!(
        !serde_json::to_string(&default)
            .unwrap()
            .contains("code_size")
    );

    let changed = read("[code_size]\nmax_function_lines = 50\n").unwrap();
    assert_eq!(changed.code_size.max_function_lines, 50);
    assert_eq!(changed.code_size.max_file_lines, 299);
    for (line, problem) in [
        (
            "max_file_lines = 0",
            "code_size.max_file_lines must be at least 1",
        ),
        (
            "exclude = [\" \"]",
            "code_size.exclude must not contain a blank pattern",
        ),
        ("max_lines = 3", "unknown field"),
    ] {
        let error = read(&format!("[code_size]\n{line}\n")).unwrap_err();
        assert!(error.to_string().contains(problem), "{error}");
    }
}

#[test]
fn verification_commands_are_optional_and_never_blank() {
    let source = include_str!("../../examples/antislop.toml");
    assert!(
        Config::from_toml(source).unwrap().verification.is_empty(),
        "nothing runs unless the project asks for it"
    );
    let configured = |commands: &str| {
        Config::from_toml(&format!(
            "{source}\n[verification]\ncommands = {commands}\n"
        ))
    };
    assert_eq!(
        configured(r#"["cargo test", "cargo fmt --check"]"#)
            .unwrap()
            .verification
            .commands,
        ["cargo test", "cargo fmt --check"]
    );
    let error = configured(r#"[" "]"#).unwrap_err().to_string();
    assert!(error.contains("verification.commands"), "{error}");
}
