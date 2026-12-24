//! Semantic validation for resolved runtime configuration.

use super::{Config, WorkKind, resolve_command};
use crate::{Error, Result, require};

pub(super) fn validate(config: &Config) -> Result<()> {
    require(
        config.schema_version == super::SCHEMA_VERSION,
        "schema_version is unsupported; merge routing.refactoring and routing.static_analysis into routing.code_quality, merge routing.security and routing.performance into routing.security_performance, remove routing.integration, then set schema_version = 6",
    )?;
    require(
        !config.providers.is_empty(),
        "providers is empty; add a [providers.<name>] table with a binary or command",
    )?;
    require(
        !config.profiles.is_empty(),
        "profiles is empty; add a [profiles.<name>] table with provider and effort",
    )?;
    require(
        config
            .verification
            .commands
            .iter()
            .all(|command| nonempty_text(command)),
        "verification.commands: each command must be nonempty without control characters",
    )?;
    validate_providers(config)?;
    validate_profiles(config)?;
    validate_routing(config)
}

fn validate_providers(config: &Config) -> Result<()> {
    for (name, provider) in &config.providers {
        if let Some(cmd) = &provider.command {
            require(
                !cmd.0.is_empty() && cmd.0.iter().all(|arg| nonempty_text(arg)),
                &format!(
                    "providers.{name:?}: provider command tokens must be nonempty without control characters; replace the invalid command tokens"
                ),
            )?;
        } else {
            require(
                provider.binary.to_str().is_some_and(nonempty_text),
                &format!(
                    "providers.{name:?}: provider binary must be a nonempty Unicode path without control characters; replace the invalid binary"
                ),
            )?;
        }
        require(
            provider.args.iter().all(|arg| nonempty_text(arg)),
            &format!(
                "providers.{name:?}: provider args must be nonempty and contain no control characters; replace the invalid args"
            ),
        )?;
    }
    Ok(())
}

fn validate_profiles(config: &Config) -> Result<()> {
    for (name, profile) in &config.profiles {
        validate_profile(config, name, profile)?;
    }
    Ok(())
}

fn validate_profile(config: &Config, name: &str, profile: &super::Profile) -> Result<()> {
    validate_profile_name(name)?;
    validate_profile_values(name, profile)?;
    let provider = config.providers.get(&profile.provider).ok_or_else(|| {
        Error::Invalid(format!(
            "profiles.{name:?}.provider: profile refers to an unconfigured provider; \
             add the matching [providers.<name>] table or select a configured provider"
        ))
    })?;
    let (binary, _) = resolve_command(provider, profile)?;
    require(
        binary.to_str().is_some_and(nonempty_text),
        "resolved profile binary must be a nonempty Unicode path without control characters",
    )
}

fn validate_profile_name(name: &str) -> Result<()> {
    require(
        identifier(name),
        &format!(
            "profiles.{name:?}: profile name is invalid; rename it using only letters, digits, underscores or hyphens"
        ),
    )
}

fn validate_profile_values(name: &str, profile: &super::Profile) -> Result<()> {
    validate_model(name, profile)?;
    validate_profile_binary(name, profile)?;
    validate_profile_command(name, profile)?;
    require(
        profile.args.iter().all(|arg| nonempty_text(arg)),
        &format!(
            "profiles.{name:?}: args must be nonempty and contain no control characters; remove or replace invalid arguments"
        ),
    )
}

fn validate_model(name: &str, profile: &super::Profile) -> Result<()> {
    require(
        profile
            .model
            .as_ref()
            .is_none_or(|model| nonempty_text(model)),
        &format!(
            "profiles.{name:?}: model must be nonempty and contain no control characters; set a valid model name or remove model"
        ),
    )
}

fn validate_profile_binary(name: &str, profile: &super::Profile) -> Result<()> {
    if let Some(bin) = &profile.binary {
        require(
            bin.to_str().is_some_and(nonempty_text),
            &format!(
                "profiles.{name:?}: binary must be a nonempty Unicode path without control characters; replace binary with a valid executable path"
            ),
        )?;
    }
    Ok(())
}

fn validate_profile_command(name: &str, profile: &super::Profile) -> Result<()> {
    if let Some(cmd) = &profile.command {
        require(
            !cmd.0.is_empty() && cmd.0.iter().all(|arg| nonempty_text(arg)),
            &format!(
                "profiles.{name:?}: command tokens must be nonempty without control characters; provide an executable followed by valid arguments"
            ),
        )?;
    }
    Ok(())
}

fn validate_routing(config: &Config) -> Result<()> {
    require_profile(config, "orchestrator.profile", &config.orchestrator.profile)?;
    validate_routes(config)?;
    require(
        config.routing.contains_key(&WorkKind::Options),
        "routing.options is required by rigor teams; \
             add an options route with executor and reviewer profiles",
    )?;
    require(
        config.routing.contains_key(&WorkKind::Planning),
        "routing.planning is required: the planner drafts every plan with its executor profile",
    )?;
    require_gate_routes(config)
}

fn validate_routes(config: &Config) -> Result<()> {
    for (kind, route) in &config.routing {
        validate_orchestration_route(config, *kind, &route.executor)?;
        validate_route_profiles(config, *kind, &route.executor, &route.reviewer)?;
    }
    Ok(())
}

fn validate_orchestration_route(config: &Config, kind: WorkKind, executor: &str) -> Result<()> {
    if kind == WorkKind::Orchestration {
        require(
            executor == config.orchestrator.profile,
            "routing.orchestration.executor must match orchestrator.profile; set both fields to the same configured profile",
        )?;
    }
    Ok(())
}

fn validate_route_profiles(
    config: &Config,
    kind: WorkKind,
    executor: &str,
    reviewer: &str,
) -> Result<()> {
    let kind = crate::lean::tasks::work_kind_name(kind);
    require_profile(config, &format!("routing.{kind}.executor"), executor)?;
    require_profile(config, &format!("routing.{kind}.reviewer"), reviewer)
}

fn require_gate_routes(config: &Config) -> Result<()> {
    for kind in crate::lean::tasks::GATE_KINDS
        .into_iter()
        .chain(
            crate::lean::tasks::FEATURE_SPECIALISTS
                .iter()
                .map(|agent| agent.kind),
        )
        // Advisory kinds (e.g. ui_design) are consulted on demand and must not
        // require a `[routing.<kind>]` table in existing user configurations.
        .filter(|kind| !crate::lean::tasks::ADVISORY_PLANNING_KINDS.contains(kind))
    {
        require(
            config.routing.contains_key(&kind),
            &format!(
                "rigor teams require {kind:?} tasks, \
                     but there is no route for that work: add executor and reviewer profiles"
            ),
        )?;
    }
    Ok(())
}

fn require_profile(config: &Config, path: &str, name: &str) -> Result<()> {
    require(
        config.profiles.contains_key(name),
        &format!(
            "{path} refers to a missing profile; set it to a name defined in [profiles.<name>]"
        ),
    )
}

fn identifier(value: &str) -> bool {
    !value.is_empty()
        && value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
}

fn nonempty_text(value: &str) -> bool {
    !value.trim().is_empty() && !value.chars().any(char::is_control)
}
