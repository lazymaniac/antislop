//! Field-based configuration draft. Only a successful daemon reply marks it saved.
mod app;
mod discovery;
mod draft;
mod edit;
mod model;
mod render;
pub mod view;

use super::{InputBuffer, Theme, Update, UpdateSender, sanitize_single_line_paste};
use crate::config::{Config, ProviderKind, WorkKind};
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::{
    Frame,
    text::Line,
    widgets::{Clear, Paragraph},
};
use serde_json::Value;
use std::collections::BTreeMap;
use std::path::PathBuf;

pub use model::{ConfigEditor, DiscoveryFetch, Field};
pub use view::{
    ApplicationField, ConfigOrigin, FieldDescriptor, FieldKey, FieldView, Group, Origin, Panel,
    PanelDescriptor, Section, SectionDescriptor,
};

/// Spawn the bounded provider-CLI listing behind a queued discovery fetch.
pub fn spawn_discovery_fetch(fetch: DiscoveryFetch, updates: UpdateSender) {
    std::thread::spawn(move || {
        let result = crate::config::discover_models(
            &fetch.provider,
            &fetch.binary,
            &fetch.args,
            crate::config::DISCOVERY_TIMEOUT,
        );
        let _ = updates.send(Update::ModelCandidates {
            profile_path: fetch.profile_path,
            provider: fetch.provider,
            generation: fetch.generation,
            result,
        });
    });
}

#[cfg(test)]
mod tests;
