//! Semantic validation for resolved runtime configuration.
//!
//! `issues` returns everything that is wrong, for frontends that show it by
//! field; `validate` stops at the first problem, for callers that only need a
//! configuration that works.

use super::{Config, Profile, ProviderKind, WorkKind, resolve_command};
use crate::{Error, Result};
use std::collections::BTreeMap;
use std::fmt;

/// One actionable configuration problem, located by its canonical TOML path.
///
/// `message` is for the user. The path lets a panel show the issue at its field
/// or section without parsing the message.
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
}

impl fmt::Display for ValidationIssue {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.message)
    }
}

impl std::error::Error for ValidationIssue {}

/// How many entries of each section the traversal visited.  The fail-fast
/// mode stops at the first issue, so these counts prove that later sections
/// were not traversed when an earlier one already failed.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub(crate) struct VisitCounts {
    pub providers: usize,
    pub profiles: usize,
    pub routing: usize,
    pub gate_routes: usize,
}

/// One shared traversal behind both the fail-fast and the full collection.
/// `fail_fast` stops the traversal at the first recorded issue; the full
/// mode keeps collecting every independent issue in deterministic order.
struct Collector {
    issues: Vec<ValidationIssue>,
    fail_fast: bool,
    counts: VisitCounts,
}

impl Collector {
    fn stopped(&self) -> bool {
        self.fail_fast && !self.issues.is_empty()
    }

    fn push(&mut self, path: Vec<String>, message: impl Into<String>) {
        if self.stopped() {
            return;
        }
        self.issues.push(ValidationIssue::new(path, message));
    }
}

pub(crate) fn collect_with_counts(
    config: &Config,
    fail_fast: bool,
) -> (Vec<ValidationIssue>, VisitCounts) {
    let mut collector = Collector {
        issues: Vec::new(),
        fail_fast,
        counts: VisitCounts::default(),
    };
    if config.schema_version != super::SCHEMA_VERSION {
        collector.push(
            vec!["schema_version".into()],
            "schema_version is unsupported; merge routing.refactoring and routing.static_analysis into routing.code_quality, merge routing.security and routing.performance into routing.security_performance, remove routing.integration, then set schema_version = 6",
        );
    }
    if !collector.stopped() && config.providers.is_empty() {
        collector.push(
            vec!["providers".into()],
            "providers is empty; add a [providers.<name>] table with a binary or command",
        );
    }
    if !collector.stopped() && config.profiles.is_empty() {
        collector.push(
            vec!["profiles".into()],
            "profiles is empty; add a [profiles.<name>] table with provider and effort",
        );
    }
    if !collector.stopped() {
        validate_providers(config, &mut collector);
    }
    if !collector.stopped() {
        validate_profiles(config, &mut collector);
    }
    if !collector.stopped() {
        validate_fallbacks(config, &mut collector);
    }
    if !collector.stopped() {
        validate_routing(config, &mut collector);
    }
    if !collector.stopped()
        && let Err(error) = super::review_risks::validate(config)
    {
        collector.push(vec!["review_risks".into()], error.to_string());
    }
    let commands = &config.verification.commands;
    if !commands.iter().all(|command| nonempty_text(command)) {
        collector.push(
            vec!["verification".into(), "commands".into()],
            "verification.commands: each command must be nonempty without control characters",
        );
    }
    if let Some((key, message)) = config.code_size.problem() {
        collector.push(
            vec!["code_size".into(), key.into()],
            format!("code_size.{key} {message}"),
        );
    }
    (collector.issues, collector.counts)
}

/// Collect all independent semantic problems in deterministic config order.
pub(crate) fn issues(config: &Config) -> Vec<ValidationIssue> {
    collect_with_counts(config, false).0
}

/// Fails with the first problem.
pub(super) fn validate(config: &Config) -> Result<()> {
    match collect_with_counts(config, true).0.into_iter().next() {
        Some(issue) => Err(Error::Invalid(issue.message)),
        None => Ok(()),
    }
}

fn validate_providers(config: &Config, collector: &mut Collector) {
    for (name, provider) in &config.providers {
        if collector.stopped() {
            return;
        }
        collector.counts.providers += 1;
        let key = provider_key(name);
        if let Some(cmd) = &provider.command {
            if !command_tokens_valid(cmd.0.as_slice()) {
                collector.push(
                    vec!["providers".into(), key.clone(), "command".into()],
                    format!(
                        "providers.{name:?}: provider command tokens must be nonempty without control characters; replace the invalid command tokens"
                    ),
                );
            }
        } else if !path_valid(&provider.binary) {
            collector.push(
                vec!["providers".into(), key.clone(), "binary".into()],
                format!(
                    "providers.{name:?}: provider binary must be a nonempty Unicode path without control characters; replace the invalid binary"
                ),
            );
        }
        if !collector.stopped() && !provider.args.iter().all(|arg| nonempty_text(arg)) {
            collector.push(
                vec!["providers".into(), key, "args".into()],
                format!(
                    "providers.{name:?}: provider args must be nonempty and contain no control characters; replace the invalid args"
                ),
            );
        }
    }
}

fn validate_profiles(config: &Config, collector: &mut Collector) {
    for (name, profile) in &config.profiles {
        if collector.stopped() {
            return;
        }
        collector.counts.profiles += 1;
        validate_profile(config, name, profile, collector);
    }
}

fn validate_profile(
    config: &Config,
    name: &str,
    profile: &super::Profile,
    collector: &mut Collector,
) {
    if !is_identifier(name) {
        collector.push(
            vec!["profiles".into(), name.into()],
            format!(
                "profiles.{name:?}: profile name is invalid; rename it using only letters, digits, underscores or hyphens"
            ),
        );
    }
    if collector.stopped() {
        return;
    }

    if profile
        .model
        .as_ref()
        .is_some_and(|model| !nonempty_text(model))
    {
        collector.push(
            vec!["profiles".into(), name.into(), "model".into()],
            format!(
                "profiles.{name:?}: model must be nonempty and contain no control characters; set a valid model name or remove model"
            ),
        );
    }
    if collector.stopped() {
        return;
    }
    let profile_binary_valid = profile
        .binary
        .as_ref()
        .is_none_or(|binary| path_valid(binary));
    if !profile_binary_valid {
        collector.push(
            vec!["profiles".into(), name.into(), "binary".into()],
            format!(
                "profiles.{name:?}: binary must be a nonempty Unicode path without control characters; replace binary with a valid executable path"
            ),
        );
    }
    if collector.stopped() {
        return;
    }
    let profile_command_valid = profile
        .command
        .as_ref()
        .is_none_or(|command| command_tokens_valid(command.0.as_slice()));
    if !profile_command_valid {
        collector.push(
            vec!["profiles".into(), name.into(), "command".into()],
            format!(
                "profiles.{name:?}: command tokens must be nonempty without control characters; provide an executable followed by valid arguments"
            ),
        );
    }
    if collector.stopped() {
        return;
    }
    if !profile.args.iter().all(|arg| nonempty_text(arg)) {
        collector.push(
            vec!["profiles".into(), name.into(), "args".into()],
            format!(
                "profiles.{name:?}: args must be nonempty and contain no control characters; remove or replace invalid arguments"
            ),
        );
    }
    if collector.stopped() {
        return;
    }

    let Some(provider) = config.providers.get(&profile.provider) else {
        collector.push(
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
        Ok((binary, _)) if !path_valid(&binary) => collector.push(
            selected_path,
            "resolved profile binary must be a nonempty Unicode path without control characters",
        ),
        Ok(_) => {}
        Err(error) => collector.push(selected_path, error.to_string()),
    }
}

fn fallback_path(name: &str) -> Vec<String> {
    vec!["profiles".into(), name.into(), "fallback".into()]
}

fn validate_fallbacks(config: &Config, collector: &mut Collector) {
    for (name, profile) in &config.profiles {
        for (index, entry) in profile.fallback.iter().enumerate() {
            let problem = if entry == name {
                "names its own profile; remove the entry".to_owned()
            } else if !config.profiles.contains_key(entry) {
                format!("{entry:?} is not a profile; set it to a name defined in [profiles.<name>]")
            } else if profile.fallback[..index].contains(entry) {
                format!("{entry:?} is already listed; remove the repeated entry")
            } else {
                continue;
            };
            collector.push(
                fallback_path(name),
                format!("profiles.{name:?}.fallback[{index}]: {problem}"),
            );
        }
    }
    if !collector.stopped() {
        validate_fallback_cycles(config, collector);
    }
}

enum Visit {
    OnPath,
    Expanded,
}

struct PathStep<'a> {
    profile: &'a str,
    next_entry: usize,
}

fn validate_fallback_cycles(config: &Config, collector: &mut Collector) {
    let mut visits = BTreeMap::<&str, Visit>::new();
    for root in config.profiles.keys() {
        if visits.contains_key(root.as_str()) {
            continue;
        }
        visits.insert(root, Visit::OnPath);
        let mut path = vec![PathStep {
            profile: root,
            next_entry: 0,
        }];
        while let Some(PathStep {
            profile: name,
            next_entry: index,
        }) = path.pop()
        {
            let fallback = &config.profiles[name].fallback;
            let Some(entry) = fallback.get(index) else {
                visits.insert(name, Visit::Expanded);
                continue;
            };
            path.push(PathStep {
                profile: name,
                next_entry: index + 1,
            });
            if entry == name
                || !config.profiles.contains_key(entry)
                || fallback[..index].contains(entry)
            {
                continue;
            }
            match visits.get(entry.as_str()) {
                None => {
                    visits.insert(entry, Visit::OnPath);
                    path.push(PathStep {
                        profile: entry,
                        next_entry: 0,
                    });
                }
                Some(Visit::OnPath) => {
                    let cycle = path
                        .iter()
                        .map(|step| step.profile)
                        .skip_while(|step| step != entry)
                        .chain([entry.as_str()])
                        .collect::<Vec<_>>()
                        .join(" -> ");
                    collector.push(
                        fallback_path(name),
                        format!(
                            "profiles.{name:?}.fallback[{index}]: fallback cycle {cycle}; remove one of these entries"
                        ),
                    );
                }
                Some(Visit::Expanded) => {}
            }
        }
    }
}

pub(crate) fn same_provider_warnings(
    name: &str,
    fallback: &[String],
    provider_of: impl Fn(&str) -> Option<ProviderKind>,
) -> Vec<ValidationIssue> {
    let Some(provider) = provider_of(name) else {
        return Vec::new();
    };
    fallback
        .iter()
        .enumerate()
        .filter(|(_, entry)| *entry != name && provider_of(entry) == Some(provider))
        .map(|(index, entry)| {
            ValidationIssue::new(
                fallback_path(name),
                format!(
                    "profiles.{name:?}.fallback[{index}]: {entry:?} is also on provider {}; it may share the same quota or login",
                    provider_key(&provider)
                ),
            )
        })
        .collect()
}

impl Config {
    pub fn warnings(&self) -> Vec<ValidationIssue> {
        let provider_of = |name: &str| self.profiles.get(name).map(|profile| profile.provider);
        let profiles = self.profiles.iter().flat_map(|(name, profile)| {
            let shared = same_provider_warnings(name, &profile.fallback, provider_of);
            shared.into_iter().chain(ignored_settings(name, profile))
        });
        let providers = self.providers.iter();
        let ignored = providers.filter_map(|(name, provider)| {
            let has_both = provider.command.is_some() && !provider.binary.as_os_str().is_empty();
            has_both.then(|| ignored_binary("providers", &provider_key(name)))
        });
        profiles.chain(ignored).collect()
    }
}

/// The settings of a profile that change nothing beside its other ones.
fn ignored_settings(name: &str, profile: &Profile) -> Vec<ValidationIssue> {
    let mut ignored = Vec::new();
    if profile.command.is_some() && profile.binary.is_some() {
        ignored.push(ignored_binary("profiles", name));
    }
    if profile.provider == ProviderKind::Gemini {
        ignored.push(ValidationIssue::new(
            ["profiles", name, "effort"],
            format!("profiles.{name:?}.effort changes nothing: Gemini has no effort setting"),
        ));
    }
    ignored
}

pub(crate) fn ignored_binary(table: &str, name: &str) -> ValidationIssue {
    ValidationIssue::new(
        [table, name, "binary"],
        format!("{table}.{name:?}.binary is not used, because command is set too; remove one"),
    )
}

fn validate_routing(config: &Config, collector: &mut Collector) {
    require_profile(
        config,
        collector,
        vec!["orchestrator".into(), "profile".into()],
        &config.orchestrator.profile,
    );
    if collector.stopped() {
        return;
    }
    for (kind, route) in &config.routing {
        if collector.stopped() {
            return;
        }
        collector.counts.routing += 1;
        let kind_name = crate::lean::tasks::work_kind_name(*kind).to_owned();
        if *kind == WorkKind::Orchestration && route.executor != config.orchestrator.profile {
            collector.push(
                vec!["routing".into(), kind_name.clone(), "executor".into()],
                "routing.orchestration.executor must match orchestrator.profile; set both fields to the same configured profile",
            );
        }
        if collector.stopped() {
            return;
        }
        require_profile(
            config,
            collector,
            vec!["routing".into(), kind_name.clone(), "executor".into()],
            &route.executor,
        );
        if collector.stopped() {
            return;
        }
        require_profile(
            config,
            collector,
            vec!["routing".into(), kind_name, "reviewer".into()],
            &route.reviewer,
        );
    }
    if collector.stopped() {
        return;
    }
    for kind in [WorkKind::Options, WorkKind::Planning] {
        if collector.stopped() {
            return;
        }
        if !config.routing.contains_key(&kind) {
            let kind_name = crate::lean::tasks::work_kind_name(kind).to_owned();
            let message = if kind == WorkKind::Options {
                "routing.options is required by rigor teams; \
                 add an options route with executor and reviewer profiles"
            } else {
                "routing.planning is required: the planner drafts every plan with its executor profile"
            };
            collector.push(vec!["routing".into(), kind_name], message);
        }
    }
    if !collector.stopped() {
        require_gate_routes(config, collector);
    }
}

fn require_gate_routes(config: &Config, collector: &mut Collector) {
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
        if collector.stopped() {
            return;
        }
        collector.counts.gate_routes += 1;
        if !config.routing.contains_key(&kind) {
            let name = crate::lean::tasks::work_kind_name(kind);
            collector.push(
                vec!["routing".into(), name.to_owned()],
                format!(
                    "rigor teams need {name} work; \
                     add a [routing.{name}] table with an executor and a reviewer"
                ),
            );
        }
    }
}

fn require_profile(config: &Config, collector: &mut Collector, path: Vec<String>, name: &str) {
    if !config.profiles.contains_key(name) {
        let dotted = path.join(".");
        collector.push(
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

pub(crate) fn command_tokens_valid(tokens: &[String]) -> bool {
    !tokens.is_empty() && tokens.iter().all(|arg| nonempty_text(arg))
}

pub(crate) fn string_list_valid(tokens: &[String]) -> bool {
    tokens.iter().all(|arg| nonempty_text(arg))
}

/// Parse a draft `args`/`command` field exactly as the editor emits it:
/// a JSON array of strings. An empty field means no tokens (the editor's
/// empty `args`/`command` representation); any other text that is not a
/// JSON string array is rejected rather than split on whitespace, so a
/// mid-edit or malformed draft can never resolve through a permissive
/// fallback.
pub(crate) fn string_array_from_text(text: &str) -> Option<Vec<String>> {
    if text.is_empty() {
        return Some(Vec::new());
    }
    serde_json::from_str::<Vec<String>>(text).ok()
}

pub(crate) fn path_valid(path: &std::path::Path) -> bool {
    path.to_str().is_some_and(nonempty_text)
}

fn is_identifier(value: &str) -> bool {
    !value.is_empty()
        && value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
}

pub(crate) fn nonempty_text(value: &str) -> bool {
    !value.trim().is_empty() && !value.chars().any(char::is_control)
}
