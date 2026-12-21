//! Model discovery for the draft: command resolution from field texts, the
//! picker's queued fetches and the delivery guard for discovery replies.

use super::model::{DiscoveryFetch, DiscoveryState, DiscoveryTarget, ModelPicker};
use super::*;
use crate::config::{Profile, ProviderConfig};
use std::sync::atomic::{AtomicU64, Ordering};

impl ConfigEditor {
    /// The selected profile entry's resolved launch target, applying the
    /// same precedence as `crate::config::resolve_command`: profile command,
    /// profile binary, provider command, provider binary, with merged
    /// arguments. Only fields actually used by the selected launch are
    /// validated, with the authoritative JSON-array grammar and the
    /// semantic rules in `crate::config::validation` (nonempty tokens
    /// without control characters, valid binary paths, a configured
    /// provider). Malformed arrays, whitespace-only or control-character
    /// tokens, and invalid provider references yield `None` so no fetch is
    /// queued; free text and saving keep working. The canonical owning
    /// project directory is carried in the target.
    pub(in crate::lean::tui) fn profile_target(&self, name: &str) -> Option<DiscoveryTarget> {
        let provider = provider_from_text(self.field_text(&["profiles", name, "provider"])?)?;
        let kind = serde_json::to_value(provider)
            .ok()?
            .as_str()
            .unwrap_or_default()
            .to_owned();
        // The provider must be configured, even when a profile override
        // supplies the launch command: runtime resolution looks it up
        // first and validation rejects unconfigured providers.
        if !self.fields.iter().any(|field| {
            field.path.len() == 3 && field.path[0] == "providers" && field.path[1] == kind
        }) {
            return None;
        }
        let profile_args = valid_args(self.field_text(&["profiles", name, "args"])?)?;
        let profile_command = self.field_text(&["profiles", name, "command"])?;
        let profile_binary = self.field_text(&["profiles", name, "binary"])?;
        let (provider_config, profile) = if !profile_command.is_empty() {
            let command = valid_command(profile_command)?;
            (
                ProviderConfig {
                    binary: PathBuf::new(),
                    args: vec![],
                    command: None,
                },
                Profile {
                    provider,
                    binary: None,
                    args: profile_args,
                    command: Some(crate::config::CommandLine(command)),
                    model: None,
                    effort: crate::config::Effort::High,
                },
            )
        } else if !profile_binary.is_empty() {
            if !crate::config::validation::path_valid(std::path::Path::new(profile_binary)) {
                return None;
            }
            (
                ProviderConfig {
                    binary: PathBuf::new(),
                    args: vec![],
                    command: None,
                },
                Profile {
                    provider,
                    binary: Some(PathBuf::from(profile_binary)),
                    args: profile_args,
                    command: None,
                    model: None,
                    effort: crate::config::Effort::High,
                },
            )
        } else {
            let provider_command = self.field_text(&["providers", &kind, "command"])?;
            let provider_args = valid_args(self.field_text(&["providers", &kind, "args"])?)?;
            if !provider_command.is_empty() {
                let command = valid_command(provider_command)?;
                (
                    ProviderConfig {
                        binary: PathBuf::new(),
                        args: provider_args,
                        command: Some(crate::config::CommandLine(command)),
                    },
                    Profile {
                        provider,
                        binary: None,
                        args: profile_args,
                        command: None,
                        model: None,
                        effort: crate::config::Effort::High,
                    },
                )
            } else {
                let provider_binary = self.field_text(&["providers", &kind, "binary"])?;
                if !crate::config::validation::path_valid(std::path::Path::new(provider_binary)) {
                    return None;
                }
                (
                    ProviderConfig {
                        binary: PathBuf::from(provider_binary),
                        args: provider_args,
                        command: None,
                    },
                    Profile {
                        provider,
                        binary: None,
                        args: profile_args,
                        command: None,
                        model: None,
                        effort: crate::config::Effort::High,
                    },
                )
            }
        };
        let (binary, args) = crate::config::resolve_command(&provider_config, &profile).ok()?;
        if !crate::config::validation::path_valid(&binary)
            || !crate::config::validation::string_list_valid(&args)
        {
            return None;
        }
        Some(DiscoveryTarget {
            provider,
            binary,
            args,
            workspace: self.owner_directory.clone(),
        })
    }

    fn field_text(&self, path: &[&str]) -> Option<&str> {
        self.fields
            .iter()
            .find(|field| {
                field.path.len() == path.len()
                    && field
                        .path
                        .iter()
                        .zip(path)
                        .all(|(component, expected)| component == expected)
            })
            .map(|field| field.input.text.as_str())
    }

    /// Ctrl+O on a model field: open the picker for the entry's provider
    /// listing. A cached listing — live or the catalog fallback — reopens
    /// with its raw failure note; a mid-edit draft cannot resolve and says so.
    pub(in crate::lean::tui) fn open_model_picker(&mut self) {
        let Some(field) = self.fields.get(self.selected) else {
            return;
        };
        if field.path[0] != "profiles" || field.path.len() != 3 || field.path[2] != "model" {
            return;
        }
        let name = field.path[1].clone();
        let profile_path = vec!["profiles".to_owned(), name.clone()];
        let Some(target) = self.profile_target(&name) else {
            self.status =
                "Cannot discover models: complete the profile and provider fields first.".into();
            return;
        };
        let cached = self.model_cache.get(&target).cloned();
        // After the catalog fallback an empty candidate list is impossible
        // for every provider kind (the catalog tests pin non-empty per kind);
        // the empty branch stays defensive only.
        if let Some(cached) = cached.filter(|listing| !listing.models.is_empty()) {
            let generation = next_discovery_generation();
            self.discovery = Some(DiscoveryState {
                generation,
                profile_path: profile_path.clone(),
                provider: target.provider,
                binary: target.binary.clone(),
                args: target.args.clone(),
                workspace: target.workspace.clone(),
                candidates: cached.models,
                source: cached.source,
                status: cached.failure,
                inflight: false,
            });
            self.discovery_target = Some(target);
            self.model_picker = Some(ModelPicker {
                profile_path,
                selected: 0,
            });
            return;
        }
        self.model_picker = Some(ModelPicker {
            profile_path: profile_path.clone(),
            selected: 0,
        });
        self.status = "Discovering models...".into();
        self.queue_discovery(target, profile_path);
    }

    /// The next queued fetch; the frontend spawns it and delivers the reply
    /// back through [`ConfigEditor::deliver_model_candidates`].
    pub(in crate::lean::tui) fn take_discovery_fetch(&mut self) -> Option<DiscoveryFetch> {
        self.discovery_queue.take()
    }

    /// Re-fetch when the resolved target for the discovered profile moved
    /// away from the last fetched one — provider, binary, command or args,
    /// whether edited on the profile or its provider entry. Only after the
    /// picker ran once, and never on plain text insertion, so typing never
    /// spawns a listing per keystroke; the first navigation key after an
    /// edit picks up the change. An invalid target queues nothing.
    pub(in crate::lean::tui) fn refetch_after_navigation(&mut self, text_edit: bool) {
        if text_edit || self.discovery_target.is_none() {
            return;
        }
        let Some(name) = self
            .discovery
            .as_ref()
            .and_then(|state| state.profile_path.get(1))
            .cloned()
        else {
            return;
        };
        let Some(target) = self.profile_target(&name) else {
            return;
        };
        if self
            .discovery_target
            .as_ref()
            .is_some_and(|last| *last != target)
        {
            self.queue_discovery(target, vec!["profiles".into(), name]);
        }
    }

    fn queue_discovery(&mut self, target: DiscoveryTarget, profile_path: Vec<String>) {
        let generation = next_discovery_generation();
        self.discovery = Some(DiscoveryState {
            generation,
            profile_path: profile_path.clone(),
            provider: target.provider,
            binary: target.binary.clone(),
            args: target.args.clone(),
            workspace: target.workspace.clone(),
            candidates: vec![],
            source: crate::config::ListingSource::Live,
            status: None,
            inflight: true,
        });
        self.discovery_target = Some(target.clone());
        self.discovery_queue = Some(DiscoveryFetch {
            // The frontend fills `project` at spawn; the editor identity
            // is its config file path, fixed for the fetch's lifetime.
            project: String::new(),
            editor_path: self.path.clone(),
            profile_path,
            provider: target.provider,
            binary: target.binary,
            args: target.args,
            workspace: target.workspace,
            generation,
        });
    }

    /// Apply one discovery reply. Returns false — leaving text, picker and
    /// status untouched — for a stale generation, a moved profile entry, a
    /// reply from another editor, or any target drift: the reply's
    /// provider/binary/args/workspace must match both the in-flight state
    /// and the target the draft resolves to now (so a provider, binary,
    /// command, args or owner edit made while the listing ran discards it).
    /// Results land in the cache under the full target and in the open
    /// picker; they never write into a field's input.
    pub(in crate::lean::tui) fn deliver_model_candidates(
        &mut self,
        profile_path: Vec<String>,
        target: DiscoveryTarget,
        editor_path: &str,
        generation: u64,
        listing: crate::config::ModelListing,
    ) -> bool {
        if !editor_path.is_empty() && editor_path != self.path {
            return false;
        }
        let Some(discovery) = self.discovery.as_ref() else {
            return false;
        };
        if discovery.generation != generation || discovery.profile_path != profile_path {
            return false;
        }
        let in_flight = DiscoveryTarget {
            provider: discovery.provider,
            binary: discovery.binary.clone(),
            args: discovery.args.clone(),
            workspace: discovery.workspace.clone(),
        };
        if in_flight != target {
            return false;
        }
        let Some(name) = discovery.profile_path.get(1).cloned() else {
            return false;
        };
        if self.profile_target(&name).as_ref() != Some(&target) {
            return false;
        }
        self.model_cache.insert(target, listing.clone());
        let discovery = self.discovery.as_mut().expect("checked above");
        discovery.inflight = false;
        discovery.candidates = listing.models;
        discovery.source = listing.source;
        discovery.status = listing.failure;
        if self.model_picker.is_some() {
            let discovery = self.discovery.as_ref().expect("just set");
            // Defensive only: the config crate synthesizes the empty-listing
            // note into `failure`, so a picked-up listing never arrives here
            // with neither candidates nor a reason.
            self.status = discovery.status.clone().unwrap_or_default();
            if let Some(picker) = &mut self.model_picker {
                picker.selected = picker
                    .selected
                    .min(discovery.candidates.len().saturating_sub(1));
            }
        }
        true
    }

    /// A finished discovery state on the first model field, optionally with
    /// the picker open over its candidates.
    #[cfg(test)]
    pub(in crate::lean::tui) fn capture_discovery(
        &mut self,
        open_picker: bool,
        source: crate::config::ListingSource,
        candidates: Vec<String>,
        status: Option<String>,
    ) {
        if let Some(index) = self.fields.iter().position(|field| {
            field.path[0] == "profiles" && field.path.last().map(String::as_str) == Some("model")
        }) {
            self.selected = index;
        }
        let profile_path = vec!["profiles".to_owned(), "capture".to_owned()];
        if open_picker {
            self.model_picker = Some(ModelPicker {
                profile_path: profile_path.clone(),
                selected: 0,
            });
        }
        self.discovery = Some(DiscoveryState {
            generation: 1,
            profile_path,
            provider: ProviderKind::Agy,
            binary: PathBuf::from("capture"),
            args: vec![],
            workspace: self.owner_directory.clone(),
            candidates,
            source,
            status,
            inflight: false,
        });
    }
}

/// Generations stay unique even when a refresh replaces the entire editor.
fn next_discovery_generation() -> u64 {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    NEXT.fetch_add(1, Ordering::Relaxed)
}

/// A draft provider name, which the field holds unquoted.
fn provider_from_text(text: &str) -> Option<ProviderKind> {
    serde_json::from_value(Value::String(text.to_owned())).ok()
}

/// Parse a draft `args` field with the authoritative grammar and
/// semantic rules: a JSON string array whose tokens are all nonempty
/// without control characters. Empty text means no arguments.
fn valid_args(text: &str) -> Option<Vec<String>> {
    let args = crate::config::validation::string_array_from_text(text)?;
    crate::config::validation::string_list_valid(&args).then_some(args)
}

/// Parse a draft `command` field: a nonempty JSON string array whose
/// tokens are all nonempty without control characters.
fn valid_command(text: &str) -> Option<Vec<String>> {
    let tokens = crate::config::validation::string_array_from_text(text)?;
    crate::config::validation::command_tokens_valid(&tokens).then_some(tokens)
}
