//! Field-based configuration draft. Only a successful daemon reply marks it saved.
mod app;
mod discovery;
mod draft;
mod edit;
mod fallback;
mod model;
mod render;
pub mod view;

use super::{InputBuffer, Theme, Update, UpdateSender, sanitize_single_line_paste};
use crate::config::{Config, ProviderKind, WorkKind};
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::{
    Frame,
    widgets::{Clear, Paragraph},
};
use serde_json::Value;
use std::collections::BTreeMap;
use std::path::PathBuf;

pub(super) use draft::with_routing;
pub use model::{ConfigEditor, DIAGNOSTIC_HISTORY_LIMIT, DiscoveryFetch, DiscoveryTarget, Field};
pub use view::{ApplicationField, FieldDescriptor, FieldKey, Group, Origin, Panel, Section};

/// What the user reads once the daemon has saved a configuration.
pub(super) fn saved_status(reply: &Value) -> String {
    let warnings = &reply["warnings"];
    if warnings.as_array().is_some_and(|list| !list.is_empty()) {
        format!("Applied live with warnings: {warnings}")
    } else {
        "Saved and applied live.".into()
    }
}

/// The daemon envelope differs between the legacy read response and the
/// write response. Keep the operation in one validator so a read cannot be
/// mistaken for a successful write (or vice versa) when fields are malformed.
#[derive(Clone, Copy, PartialEq, Eq)]
enum ConfigurationReplyOperation {
    GetConfig,
    SetConfig,
}

impl ConfigurationReplyOperation {
    fn label(self) -> &'static str {
        match self {
            Self::GetConfig => "configuration",
            Self::SetConfig => "SetConfig",
        }
    }

    fn requires_status(self) -> bool {
        self == Self::SetConfig
    }

    fn requires_warnings(self) -> bool {
        self == Self::SetConfig
    }
}

/// Extract the daemon's actionable detail without discarding it behind a
/// generic deserialization error. Configuration replies have used several
/// detail keys over their lifetime, so accept all of them when reporting an
/// unsuccessful or malformed reply.
fn configuration_reply_detail(value: &Value) -> Option<String> {
    let details = ["error", "details", "message", "reason"]
        .iter()
        .filter_map(|key| value.get(*key))
        .filter_map(|value| match value {
            Value::String(detail) if detail.is_empty() => None,
            Value::String(detail) => Some(detail.clone()),
            Value::Null => None,
            value => Some(value.to_string()),
        })
        .collect::<Vec<_>>();
    (!details.is_empty()).then(|| details.join(" | "))
}

/// A non-null detail is significant when a legacy read has no status. In
/// particular, an error-only object must not be accepted merely because it
/// also contains plausible TOML and path fields. Null detail fields are normal
/// in envelopes and do not make an otherwise valid legacy response fail.
fn configuration_reply_has_detail(value: &Value) -> bool {
    ["error", "details", "message", "reason"]
        .iter()
        .any(|key| value.get(*key).is_some_and(|value| !value.is_null()))
}

/// Add the raw daemon detail to every envelope diagnostic, including errors
/// which are detected before a status can be read.
fn configuration_reply_error(message: String, value: &Value) -> String {
    let Some(detail) = configuration_reply_detail(value) else {
        return message;
    };
    if message.contains(&detail) {
        message
    } else {
        format!("{message}: {detail}")
    }
}

/// Validate the optional warnings payload shared by configuration replies.
/// GetConfig does not require warnings, while SetConfig requires the array;
/// when present, both operations reject null, non-array, and malformed entries
/// instead of silently treating them as a clean result.
fn configuration_warnings<'a>(
    value: &'a Value,
    operation: &str,
    required: bool,
) -> Result<Option<&'a Vec<Value>>, String> {
    let warnings = match value.get("warnings") {
        None if required => {
            return Err(format!(
                "Invalid configuration reply: missing {operation} warnings"
            ));
        }
        None => return Ok(None),
        Some(Value::Null) => {
            return Err(format!(
                "Invalid configuration reply: null {operation} warnings"
            ));
        }
        Some(Value::Array(warnings)) => warnings,
        Some(_) => {
            return Err(format!(
                "Invalid configuration reply: non-array {operation} warnings"
            ));
        }
    };
    for (index, warning) in warnings.iter().enumerate() {
        let Some(warning) = warning.as_object() else {
            return Err(format!(
                "Invalid configuration reply: non-object {operation} warning at index {index}"
            ));
        };
        if !warning
            .get("stage")
            .and_then(Value::as_str)
            .is_some_and(|stage| !stage.is_empty())
        {
            return Err(format!(
                "Invalid configuration reply: missing or invalid {operation} warning stage at index {index}"
            ));
        }
        if !warning.get("message").is_some_and(Value::is_string) {
            return Err(format!(
                "Invalid configuration reply: missing or non-string {operation} warning message at index {index}"
            ));
        }
    }
    Ok(Some(warnings))
}

fn validate_configuration_reply_inner(
    value: &Value,
    operation: ConfigurationReplyOperation,
) -> Result<(), String> {
    let operation_name = operation.label();
    let status = match value.get("status") {
        None if operation.requires_status() => {
            return Err(format!(
                "Invalid configuration reply: missing {operation_name} status"
            ));
        }
        None => {
            if configuration_reply_has_detail(value) {
                return Err(
                    "Invalid configuration reply: configuration reply has an error detail without a status"
                        .into(),
                );
            }
            // Legacy GetConfig responses have no status or warnings. If a
            // caller supplies warnings without a status, still validate their
            // shape rather than ignoring a malformed payload.
            configuration_warnings(value, operation_name, false)?;
            return Ok(());
        }
        Some(Value::Null) => {
            return Err(format!(
                "Invalid configuration reply: null {operation_name} status"
            ));
        }
        Some(Value::String(status)) if status.is_empty() => {
            return Err(format!(
                "Invalid configuration reply: empty {operation_name} status"
            ));
        }
        Some(Value::String(status)) => status.clone(),
        Some(_) => {
            return Err(format!(
                "Invalid configuration reply: non-string {operation_name} status"
            ));
        }
    };
    if !matches!(status.as_str(), "applied" | "applied_with_warnings") {
        return Err(format!(
            "Invalid configuration reply: {operation_name} status {status:?}"
        ));
    }
    // A successful status accompanied by an error/detail is contradictory;
    // never use its TOML to replace a draft.
    if configuration_reply_has_detail(value) {
        return Err(format!(
            "Invalid configuration reply: {operation_name} status {status:?} has an error detail"
        ));
    }
    let warnings = configuration_warnings(value, operation_name, operation.requires_warnings())?;
    let warning_count = warnings.map_or(0, Vec::len);
    match status.as_str() {
        "applied" if warning_count != 0 => {
            return Err(format!(
                "Invalid configuration reply: applied {operation_name} status with non-empty warnings"
            ));
        }
        "applied_with_warnings" if warning_count == 0 => {
            return Err(format!(
                "Invalid configuration reply: empty {operation_name} warnings for applied_with_warnings"
            ));
        }
        _ => {}
    }
    Ok(())
}

/// Validate the complete status/warnings envelope for one operation. The raw
/// detail is appended even when status itself is missing, null, empty, or not
/// a string, so an actionable daemon reason is not lost to an early return.
fn validate_config_envelope(
    value: &Value,
    operation: ConfigurationReplyOperation,
) -> Result<(), String> {
    validate_configuration_reply_inner(value, operation)
        .map_err(|error| configuration_reply_error(error, value))
}

const CONFLICT_PREFIX: &str = "Conflict: ";
const RELOAD_HINT: &str = "Ctrl+R: reload and discard this draft";

/// Compose the external-edit recovery surface without adding another public
/// editor API. Child config modules use this helper for rendering and draft
/// emission; the state module reuses `source()` to apply the same rule. The
/// prefix marks a latched diagnostic in `status`, avoiding another editor field.
pub(super) fn conflict_status(editor: &ConfigEditor) -> String {
    let guidance = format!("Configuration changed externally. {RELOAD_HINT}.");
    let diagnostic = editor.status.as_str();
    if diagnostic.is_empty() {
        guidance
    } else if diagnostic.contains(&guidance) {
        diagnostic.into()
    } else {
        format!("{diagnostic} | {guidance}")
    }
}

/// Spawn the bounded provider-CLI listing behind a queued discovery fetch.
/// The returned run is registered (its control created before the worker
/// thread launches) and must be retained by the caller: dropping it
/// cancels the listing and kills its child. The frontend stores it on
/// `App` so quit and shutdown can retire it.
pub(in crate::lean::tui) fn spawn_discovery_fetch(
    fetch: DiscoveryFetch,
    updates: UpdateSender,
) -> crate::config::DiscoveryRun {
    let control = std::sync::Arc::new(crate::config::DiscoveryControl::new());
    let workspace = &fetch.target.workspace;
    let directory = (!workspace.as_os_str().is_empty()).then(|| workspace.clone());
    crate::config::DiscoveryRun::start(
        control,
        fetch.target.provider,
        fetch.target.binary.clone(),
        fetch.target.args.clone(),
        crate::config::DISCOVERY_TIMEOUT,
        directory,
        move |result| {
            let _ = updates.send(Update::ModelCandidates {
                project: fetch.project,
                editor_path: fetch.editor_path,
                profile_path: fetch.profile_path,
                target: fetch.target,
                generation: fetch.generation,
                result,
            });
        },
    )
}

impl ConfigEditor {
    /// The active card, including an empty card with no selectable leaf.
    /// Private to the config module and its renderer/editor children.
    fn active_card(&self) -> String {
        if let Some(section) = &self.selected_section {
            return section.clone();
        }
        self.fields
            .get(self.selected)
            .and_then(|field| field.path.first())
            .cloned()
            .or_else(|| {
                self.fields
                    .first()
                    .and_then(|field| field.path.first())
                    .cloned()
            })
            .unwrap_or_else(|| "orchestrator".into())
    }

    fn focus_empty_card(&mut self, section: String) {
        self.selected_section = Some(section);
        self.selected = 0;
    }
}

#[cfg(test)]
mod tests;
#[cfg(test)]
pub(super) use tests::{field_index, log_count, logging_wrapper, model_index};
