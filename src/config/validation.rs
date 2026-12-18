//! Semantic validation for resolved runtime configuration.
//!
//! Validation exposes structured issues for frontends while `validate` keeps
//! the original fail-fast `Result` contract for runtime callers.

use super::{Config, ProviderKind, WorkKind, resolve_command};
use crate::{Error, Result};
use std::fmt;

/// One actionable configuration problem, located by its canonical TOML path.
///
/// `message` retains the established user-facing diagnostic text.  The path
/// is structured so a panel can associate an issue with a field or section
/// without parsing the message.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ValidationIssue {
    pub path: Vec<String>,
    pub message: String,
}

impl ValidationIssue {
    pub fn new<I, S>(path: I, message: impl Into<String>) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        Self {
            path: path.into_iter().map(Into::into).collect(),
            message: message.into(),
        }
    }

    pub fn dotted_path(&self) -> String {
        self.path.join(".")
    }
}

impl fmt::Display for ValidationIssue {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.message)
    }
}

impl std::error::Error for ValidationIssue {}

pub type ConfigValidationIssue = ValidationIssue;

/// Collect all independent semantic problems in deterministic config order.
pub(crate) fn issues(config: &Config) -> Vec<ValidationIssue> {
    let mut issues = Vec::new();
    if config.schema_version != super::SCHEMA_VERSION {
        push(
            &mut issues,
            vec!["schema_version".into()],
            "schema_version is unsupported; merge routing.refactoring and routing.static_analysis into routing.code_quality, merge routing.security and routing.performance into routing.security_performance, remove routing.integration, then set schema_version = 6",
        );
    }
    if config.providers.is_empty() {
        push(
            &mut issues,
            vec!["providers".into()],
            "providers is empty; add a [providers.<name>] table with a binary or command",
        );
    }
    if config.profiles.is_empty() {
        push(
            &mut issues,
            vec!["profiles".into()],
            "profiles is empty; add a [profiles.<name>] table with provider and effort",
        );
    }
    validate_providers(config, &mut issues);
    validate_profiles(config, &mut issues);
    validate_routing(config, &mut issues);
    issues
}

/// Compatibility wrapper: existing callers still receive the first error as
/// `Error::Invalid`, while new callers can request the complete issue list.
pub(super) fn validate(config: &Config) -> Result<()> {
    match issues(config).into_iter().next() {
        Some(issue) => Err(Error::Invalid(issue.message)),
        None => Ok(()),
    }
}

fn push(issues: &mut Vec<ValidationIssue>, path: Vec<String>, message: impl Into<String>) {
    issues.push(ValidationIssue::new(path, message));
}

fn validate_providers(config: &Config, issues: &mut Vec<ValidationIssue>) {
    for (name, provider) in &config.providers {
        let key = provider_key(name);
        if let Some(cmd) = &provider.command {
            if !command_tokens_valid(cmd.0.as_slice()) {
                push(
                    issues,
                    vec!["providers".into(), key.clone(), "command".into()],
                    format!(
                        "providers.{name:?}: provider command tokens must be nonempty without control characters; replace the invalid command tokens"
                    ),
                );
            }
        } else if !path_valid(&provider.binary) {
            push(
                issues,
                vec!["providers".into(), key.clone(), "binary".into()],
                format!(
                    "providers.{name:?}: provider binary must be a nonempty Unicode path without control characters; replace the invalid binary"
                ),
            );
        }
        if !provider.args.iter().all(|arg| nonempty_text(arg)) {
            push(
                issues,
                vec!["providers".into(), key, "args".into()],
                format!(
                    "providers.{name:?}: provider args must be nonempty and contain no control characters; replace the invalid args"
                ),
            );
        }
    }
}

fn validate_profiles(config: &Config, issues: &mut Vec<ValidationIssue>) {
    for (name, profile) in &config.profiles {
        validate_profile(config, name, profile, issues);
    }
}

fn validate_profile(
    config: &Config,
    name: &str,
    profile: &super::Profile,
    issues: &mut Vec<ValidationIssue>,
) {
    if !identifier(name) {
        push(
            issues,
            vec!["profiles".into(), name.into()],
            format!(
                "profiles.{name:?}: profile name is invalid; rename it using only letters, digits, underscores or hyphens"
            ),
        );
    }

    if profile
        .model
        .as_ref()
        .is_some_and(|model| !nonempty_text(model))
    {
        push(
            issues,
            vec!["profiles".into(), name.into(), "model".into()],
            format!(
                "profiles.{name:?}: model must be nonempty and contain no control characters; set a valid model name or remove model"
            ),
        );
    }
    let profile_binary_valid = profile
        .binary
        .as_ref()
        .is_none_or(|binary| path_valid(binary));
    if !profile_binary_valid {
        push(
            issues,
            vec!["profiles".into(), name.into(), "binary".into()],
            format!(
                "profiles.{name:?}: binary must be a nonempty Unicode path without control characters; replace binary with a valid executable path"
            ),
        );
    }
    let profile_command_valid = profile
        .command
        .as_ref()
        .is_none_or(|command| command_tokens_valid(command.0.as_slice()));
    if !profile_command_valid {
        push(
            issues,
            vec!["profiles".into(), name.into(), "command".into()],
            format!(
                "profiles.{name:?}: command tokens must be nonempty without control characters; provide an executable followed by valid arguments"
            ),
        );
    }
    if !profile.args.iter().all(|arg| nonempty_text(arg)) {
        push(
            issues,
            vec!["profiles".into(), name.into(), "args".into()],
            format!(
                "profiles.{name:?}: args must be nonempty and contain no control characters; remove or replace invalid arguments"
            ),
        );
    }

    let Some(provider) = config.providers.get(&profile.provider) else {
        push(
            issues,
            vec!["profiles".into(), name.into(), "provider".into()],
            format!(
                "profiles.{name:?}.provider: profile refers to an unconfigured provider; \
                 add the matching [providers.<name>] table or select a configured provider"
            ),
        );
        return;
    };

    // Resolve only when the selected launch command is structurally valid.
    // Invalid command/binary fields already have their own precise issues;
    // avoiding a second resolution error prevents duplicate diagnostics.
    let provider_command_valid = provider
        .command
        .as_ref()
        .is_none_or(|command| command_tokens_valid(command.0.as_slice()));
    let provider_binary_valid = path_valid(&provider.binary);
    let selected_valid = if profile.command.is_some() {
        profile_command_valid
    } else if profile.binary.is_some() {
        profile_binary_valid
    } else if provider.command.is_some() {
        provider_command_valid
    } else {
        provider_binary_valid
    };
    if !selected_valid {
        return;
    }

    let selected_path = if profile.command.is_some() {
        vec!["profiles".into(), name.into(), "command".into()]
    } else if profile.binary.is_some() {
        vec!["profiles".into(), name.into(), "binary".into()]
    } else if provider.command.is_some() {
        vec![
            "providers".into(),
            provider_key(&profile.provider),
            "command".into(),
        ]
    } else {
        vec![
            "providers".into(),
            provider_key(&profile.provider),
            "binary".into(),
        ]
    };
    match resolve_command(provider, profile) {
        Ok((binary, _)) if !path_valid(&binary) => push(
            issues,
            selected_path,
            "resolved profile binary must be a nonempty Unicode path without control characters",
        ),
        Ok(_) => {}
        Err(error) => push(issues, selected_path, error.to_string()),
    }
}

fn validate_routing(config: &Config, issues: &mut Vec<ValidationIssue>) {
    require_profile(
        config,
        issues,
        vec!["orchestrator".into(), "profile".into()],
        &config.orchestrator.profile,
    );
    for (kind, route) in &config.routing {
        let kind_name = crate::lean::tasks::work_kind_name(*kind).to_owned();
        if *kind == WorkKind::Orchestration && route.executor != config.orchestrator.profile {
            push(
                issues,
                vec!["routing".into(), kind_name.clone(), "executor".into()],
                "routing.orchestration.executor must match orchestrator.profile; set both fields to the same configured profile",
            );
        }
        require_profile(
            config,
            issues,
            vec!["routing".into(), kind_name.clone(), "executor".into()],
            &route.executor,
        );
        require_profile(
            config,
            issues,
            vec!["routing".into(), kind_name, "reviewer".into()],
            &route.reviewer,
        );
    }
    for kind in [WorkKind::Options, WorkKind::Planning] {
        if !config.routing.contains_key(&kind) {
            let kind_name = crate::lean::tasks::work_kind_name(kind).to_owned();
            let message = if kind == WorkKind::Options {
                "routing.options is required by rigor teams; \
                 add an options route with executor and reviewer profiles"
            } else {
                "routing.planning is required: the planner drafts every plan with its executor profile"
            };
            push(issues, vec!["routing".into(), kind_name], message);
        }
    }
    require_gate_routes(config, issues);
}

fn require_gate_routes(config: &Config, issues: &mut Vec<ValidationIssue>) {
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
        if !config.routing.contains_key(&kind) {
            push(
                issues,
                vec![
                    "routing".into(),
                    crate::lean::tasks::work_kind_name(kind).to_owned(),
                ],
                format!(
                    "rigor teams require {kind:?} tasks, \
                     but there is no route for that work: add executor and reviewer profiles"
                ),
            );
        }
    }
}

fn require_profile(
    config: &Config,
    issues: &mut Vec<ValidationIssue>,
    path: Vec<String>,
    name: &str,
) {
    if !config.profiles.contains_key(name) {
        let dotted = path.join(".");
        push(
            issues,
            path,
            format!(
                "{dotted} refers to a missing profile; set it to a name defined in [profiles.<name>]"
            ),
        );
    }
}

fn provider_key(name: &ProviderKind) -> String {
    serde_json::to_value(name)
        .ok()
        .and_then(|value| value.as_str().map(str::to_owned))
        .unwrap_or_else(|| format!("{name:?}"))
}

fn command_tokens_valid(tokens: &[String]) -> bool {
    !tokens.is_empty() && tokens.iter().all(|arg| nonempty_text(arg))
}

fn path_valid(path: &std::path::Path) -> bool {
    path.to_str().is_some_and(nonempty_text)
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
