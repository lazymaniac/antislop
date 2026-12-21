//! Shipped reviewer risks and the effective, project-overridden catalog.
//!
//! Only the immutable TOML shipped with the binary is cached. Project maps
//! are interpreted afresh so two configurations can never share mutable
//! effective state.

use super::{Config, RiskCheck, WorkKind};
use crate::{Error, Result};
use serde::Deserialize;
use std::collections::BTreeMap;
use std::sync::OnceLock;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ShippedCatalog {
    review_risks: BTreeMap<WorkKind, Vec<RiskCheck>>,
}

/// The immutable rows embedded in `review_risks.toml`, in source order per
/// kind. No project-specific effective catalog is cached here.
pub(crate) fn shipped() -> &'static BTreeMap<WorkKind, Vec<RiskCheck>> {
    static DEFAULTS: OnceLock<BTreeMap<WorkKind, Vec<RiskCheck>>> = OnceLock::new();
    DEFAULTS.get_or_init(|| {
        let catalog: ShippedCatalog = toml::from_str(include_str!("review_risks.toml"))
            .expect("the embedded review risk catalog must be valid TOML");
        catalog.review_risks
    })
}

/// Raw checks for one kind after applying the whole-list override rule.
pub(crate) fn effective(config: &Config, kind: WorkKind) -> Vec<RiskCheck> {
    if let Some(checks) = config.review_risks.get(&kind) {
        checks.clone()
    } else {
        shipped().get(&kind).cloned().unwrap_or_default()
    }
}

/// The original domain of a shipped ID. This remains known even when a
/// project disables or replaces that domain's list.
fn built_in_kind(id: &str) -> Option<WorkKind> {
    shipped()
        .iter()
        .find_map(|(kind, checks)| checks.iter().any(|check| check.id == id).then_some(*kind))
}

fn entry_path(kind: WorkKind, index: usize) -> String {
    format!(
        "review_risks.{}[{index}]",
        crate::lean::tasks::work_kind_name(kind)
    )
}

fn inherited_entry_path(kind: WorkKind, index: usize) -> String {
    format!(
        "shipped review_risks.{}[{index}] (inherited)",
        crate::lean::tasks::work_kind_name(kind)
    )
}

fn effective_entry_path(config: &Config, kind: WorkKind, index: usize) -> String {
    if config.review_risks.contains_key(&kind) {
        entry_path(kind, index)
    } else {
        inherited_entry_path(kind, index)
    }
}

fn catalog_error(path: &str, reason: &str, repair: &str) -> Error {
    Error::Invalid(format!(
        "invalid review risk catalog at {path}: {reason}; to fix: {repair}"
    ))
}

fn valid_id(id: &str) -> bool {
    id.strip_prefix('R').is_some_and(|digits| {
        !digits.is_empty() && digits.bytes().all(|byte| byte.is_ascii_digit())
    })
}

fn validate_check(check: &RiskCheck, path: &str) -> Result<()> {
    if !valid_id(&check.id) {
        return Err(catalog_error(
            &format!("{path}.id"),
            "risk IDs must be uppercase R followed by one or more ASCII digits",
            "replace the ID with a value such as R900",
        ));
    }
    for (field, value) in [("problem", &check.problem), ("detect", &check.detect)] {
        if value.trim().is_empty() || value.chars().any(char::is_control) {
            return Err(catalog_error(
                &format!("{path}.{field}"),
                "risk text must be nonblank and contain no control characters",
                &format!("enter a nonblank {field}"),
            ));
        }
    }
    Ok(())
}

/// Validate the effective catalog, including inherited rows. Built-in IDs
/// have a permanent owning domain: disabling that domain does not make its
/// IDs available for reassignment elsewhere.
pub(crate) fn validate(config: &Config) -> Result<()> {
    let mut locations: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for kind in WorkKind::ALL {
        for (index, check) in effective(config, kind).iter().enumerate() {
            let path = format!("{}.id", entry_path(kind, index));
            let path = if config.review_risks.contains_key(&kind) {
                path
            } else {
                format!("{path} (inherited shipped default)")
            };
            locations.entry(check.id.clone()).or_default().push(path);
        }
    }
    for kind in WorkKind::ALL {
        for (index, check) in effective(config, kind).iter().enumerate() {
            let check_path = effective_entry_path(config, kind, index);
            validate_check(check, &check_path)?;
            if let Some(original) = built_in_kind(&check.id)
                && original != kind
            {
                let duplicate = locations
                    .get(&check.id)
                    .filter(|paths| paths.len() > 1)
                    .map(|paths| format!("; duplicate locations: {}", paths.join(" and ")))
                    .unwrap_or_default();
                return Err(catalog_error(
                    &check_path,
                    &format!(
                        "built-in risk ID {id} belongs to {original_domain}; it cannot be reassigned{duplicate}",
                        id = check.id,
                        original_domain = crate::lean::tasks::work_kind_name(original)
                    ),
                    "keep the built-in ID in its original domain or choose a new risk ID",
                ));
            }
        }
    }
    for (id, paths) in locations {
        if paths.len() > 1 {
            return Err(catalog_error(
                &format!("review risk ID {id}"),
                &format!("duplicate effective risk ID at {}", paths.join(" and ")),
                "remove or rename one of the duplicate entries so every effective ID is unique",
            ));
        }
    }
    Ok(())
}
