//! Model discovery for the draft: command resolution from field texts, the
//! picker's queued fetches and the delivery guard for discovery replies.

use super::model::{DiscoveryFetch, DiscoveryState, DiscoveryTarget, ModelPicker};
use super::*;

impl ConfigEditor {
    /// The selected profile entry's resolved launch target, applying the
    /// same precedence as `crate::config::resolve_command`: profile command,
    /// profile binary, provider command, provider binary, with merged
    /// arguments. Mid-edit or invalid drafts yield `None` so free text and
    /// saving keep working.
    pub(in crate::lean::tui) fn profile_target(&self, name: &str) -> Option<DiscoveryTarget> {
        let provider = provider_from_text(self.field_text(&["profiles", name, "provider"])?)?;
        let profile_args = text_list(self.field_text(&["profiles", name, "args"])?)?;
        if let Some(command) = self.field_text(&["profiles", name, "command"])
            && !command.trim().is_empty()
        {
            let tokens = command_tokens(command)?;
            let mut args = tokens[1..].to_vec();
            args.extend(profile_args);
            return Some(DiscoveryTarget {
                provider,
                binary: PathBuf::from(&tokens[0]),
                args,
            });
        }
        if let Some(binary) = self.field_text(&["profiles", name, "binary"])
            && !binary.trim().is_empty()
        {
            return Some(DiscoveryTarget {
                provider,
                binary: PathBuf::from(binary),
                args: profile_args,
            });
        }
        // The configuration key spelling of the provider kind.
        let kind = serde_json::to_value(provider)
            .ok()?
            .as_str()
            .unwrap_or_default()
            .to_owned();
        if let Some(command) = self.field_text(&["providers", &kind, "command"])
            && !command.trim().is_empty()
        {
            let tokens = command_tokens(command)?;
            let mut args = tokens[1..].to_vec();
            args.extend(text_list(self.field_text(&[
                "providers",
                &kind,
                "args",
            ])?)?);
            args.extend(profile_args);
            return Some(DiscoveryTarget {
                provider,
                binary: PathBuf::from(&tokens[0]),
                args,
            });
        }
        let binary = self.field_text(&["providers", &kind, "binary"])?;
        if binary.trim().is_empty() {
            return None;
        }
        let mut args = text_list(self.field_text(&["providers", &kind, "args"])?)?;
        args.extend(profile_args);
        Some(DiscoveryTarget {
            provider,
            binary: PathBuf::from(binary),
            args,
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
    /// listing. A cached failure is a no-op with the raw note; a mid-edit
    /// draft cannot resolve and says so.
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
        let cached = self
            .model_cache
            .get(&(target.provider, target.binary.clone()))
            .cloned();
        match cached {
            Some(Ok(candidates)) if !candidates.is_empty() => {
                self.discovery = Some(DiscoveryState {
                    generation: self
                        .discovery
                        .as_ref()
                        .map_or(1, |state| state.generation + 1),
                    profile_path,
                    provider: target.provider,
                    binary: target.binary.clone(),
                    candidates,
                    status: None,
                    inflight: false,
                });
                self.discovery_target = Some(target);
                self.model_picker = Some(ModelPicker {
                    profile_path: vec!["profiles".to_owned(), name],
                    selected: 0,
                });
                return;
            }
            Some(Err(error)) => {
                self.status = error;
                return;
            }
            _ => {}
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
    pub fn take_discovery_fetch(&mut self) -> Option<DiscoveryFetch> {
        self.discovery_queue.take()
    }

    /// Re-fetch when the provider or binary field moved away from the last
    /// fetched target. Only after the picker ran once, and never on plain
    /// text insertion, so typing never spawns a listing per keystroke.
    pub(in crate::lean::tui) fn refetch_after_navigation(&mut self, text_edit: bool) {
        if text_edit || self.discovery_target.is_none() {
            return;
        }
        let Some(field) = self.fields.get(self.selected) else {
            return;
        };
        if field.path[0] != "profiles" || field.path.len() != 3 {
            return;
        }
        if !matches!(field.path[2].as_str(), "provider" | "binary") {
            return;
        }
        let name = field.path[1].clone();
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
        let generation = self
            .discovery
            .as_ref()
            .map_or(1, |state| state.generation + 1);
        self.discovery = Some(DiscoveryState {
            generation,
            profile_path: profile_path.clone(),
            provider: target.provider,
            binary: target.binary.clone(),
            candidates: vec![],
            status: None,
            inflight: true,
        });
        self.discovery_target = Some(target.clone());
        self.discovery_queue = Some(DiscoveryFetch {
            profile_path,
            provider: target.provider,
            binary: target.binary,
            args: target.args,
            generation,
        });
    }

    /// Apply one discovery reply. Returns false — leaving text, picker and
    /// status untouched — for a stale generation, a moved profile entry or a
    /// switched provider. Results land in the cache and the open picker;
    /// they never write into a field's input.
    pub(in crate::lean::tui) fn deliver_model_candidates(
        &mut self,
        profile_path: Vec<String>,
        provider: ProviderKind,
        generation: u64,
        result: std::result::Result<Vec<String>, String>,
    ) -> bool {
        let Some(discovery) = self.discovery.as_ref() else {
            return false;
        };
        if discovery.generation != generation
            || discovery.profile_path != profile_path
            || discovery.provider != provider
        {
            return false;
        }
        let name = discovery.profile_path.get(1).cloned();
        let Some(name) = name else {
            return false;
        };
        let current_provider = self
            .fields
            .iter()
            .find(|field| {
                field.path.len() == 3
                    && field.path[0] == "profiles"
                    && field.path[1] == name
                    && field.path[2] == "provider"
            })
            .map(|field| field.input.text.clone());
        if current_provider.as_deref().and_then(provider_from_text) != Some(provider) {
            return false;
        }
        let binary = discovery.binary.clone();
        self.model_cache.insert((provider, binary), result.clone());
        let discovery = self.discovery.as_mut().expect("checked above");
        discovery.inflight = false;
        match result {
            Ok(candidates) => {
                discovery.candidates = candidates;
                discovery.status = None;
            }
            Err(error) => {
                discovery.candidates = vec![];
                discovery.status = Some(error);
            }
        }
        if self.model_picker.is_some() {
            let discovery = self.discovery.as_ref().expect("just set");
            self.status = discovery.status.clone().unwrap_or_else(|| {
                if discovery.candidates.is_empty() {
                    "No models reported by the provider CLI.".into()
                } else {
                    String::new()
                }
            });
            if let Some(picker) = &mut self.model_picker {
                picker.selected = picker
                    .selected
                    .min(discovery.candidates.len().saturating_sub(1));
            }
        }
        true
    }

    #[cfg(test)]
    pub(in crate::lean::tui) fn capture_model_picker(&mut self, candidates: Vec<String>) {
        if let Some(index) = self.fields.iter().position(|field| {
            field.path[0] == "profiles" && field.path.last().map(String::as_str) == Some("model")
        }) {
            self.selected = index;
        }
        let profile_path = vec!["profiles".to_owned(), "capture".to_owned()];
        self.model_picker = Some(ModelPicker {
            profile_path: profile_path.clone(),
            selected: 0,
        });
        self.discovery = Some(DiscoveryState {
            generation: 1,
            profile_path,
            provider: ProviderKind::Agy,
            binary: PathBuf::from("capture"),
            candidates,
            status: None,
            inflight: false,
        });
    }

    #[cfg(test)]
    pub(in crate::lean::tui) fn capture_discovery_error(&mut self, error: &str) {
        if let Some(index) = self.fields.iter().position(|field| {
            field.path[0] == "profiles" && field.path.last().map(String::as_str) == Some("model")
        }) {
            self.selected = index;
        }
        self.discovery = Some(DiscoveryState {
            generation: 1,
            profile_path: vec!["profiles".to_owned(), "capture".to_owned()],
            provider: ProviderKind::Agy,
            binary: PathBuf::from("capture"),
            candidates: vec![],
            status: Some(error.to_owned()),
            inflight: false,
        });
    }
}

/// A draft provider name, which the field holds unquoted.
fn provider_from_text(text: &str) -> Option<ProviderKind> {
    serde_json::from_value(Value::String(text.to_owned())).ok()
}

/// A draft `args` or provider list: the JSON array the field normally holds,
/// or whitespace-separated tokens while the draft is being typed.
fn text_list(text: &str) -> Option<Vec<String>> {
    if text.trim().is_empty() {
        return Some(vec![]);
    }
    if let Ok(list) = serde_json::from_str::<Vec<String>>(text) {
        return Some(list);
    }
    Some(text.split_whitespace().map(str::to_owned).collect())
}

/// A draft `command`: an executable followed by arguments, as a JSON array
/// or a whitespace-separated string; an empty command cannot resolve.
fn command_tokens(text: &str) -> Option<Vec<String>> {
    let tokens = text_list(text)?;
    (!tokens.is_empty()).then_some(tokens)
}
