use super::*;
use crate::config::ValidationIssue;
use crate::config::validation::{ignored_binary, same_provider_warnings, string_array_from_text};
use std::cell::Cell;
use std::collections::HashMap;

/// Maximum distinct raw diagnostics retained per draft. Rendering and
/// reload/conflict failures keep the current reason actionable without
/// accumulating one unbounded string per distinct error.
pub const DIAGNOSTIC_HISTORY_LIMIT: usize = 4;

#[derive(Debug)]
pub struct Field {
    pub path: Vec<String>,
    pub input: InputBuffer,
    pub error: Option<String>,
    pub(super) choices: Vec<String>,
}

#[derive(Debug)]
pub struct ConfigEditor {
    pub fields: Vec<Field>,
    pub selected: usize,
    /// A card can be selected without a leaf when its last entry was deleted.
    /// `selected` remains the canonical leaf index whenever a leaf is active.
    pub(in crate::lean::tui) selected_section: Option<String>,
    pub path: String,
    pub status: String,
    pub pending: bool,
    pub visible: bool,
    pub conflict: bool,
    pub reload_requested: bool,
    /// Escape during an in-flight request hides the panel but must not let the
    /// reply replace the unsaved fields. The reply still clears `pending`.
    pub(in crate::lean::tui) preserve_on_reply: bool,
    pub base_source: String,
    /// Typed catalog retained for validation while the generic editor edits
    /// only routing/profile/provider/policy fields. Its TOML is patched only
    /// by an explicit TOML edit, never by an unrelated field save.
    pub review_risks: BTreeMap<WorkKind, Vec<crate::config::RiskCheck>>,
    /// Edited as TOML like `review_risks`.
    pub code_size: crate::lean::code_size::Limits,
    /// The exact TOML submitted for the in-flight save, stored when the save
    /// is issued so the reply can be verified against it without
    /// re-emitting (or mutating diagnostics on) the draft.
    pub(in crate::lean::tui) pending_source: Option<String>,
    /// Bounded history of distinct raw diagnostics (render, reload and
    /// conflict failures). `status` carries only the current reason or a
    /// bounded join of this history; older distinct errors never grow it
    /// without bound.
    pub(in crate::lean::tui) diagnostic_history: std::collections::VecDeque<String>,
    pub(in crate::lean::tui) baseline: BTreeMap<Vec<String>, String>,
    /// Structured draft diagnostics. Field errors remain available for the
    /// existing renderer and for callers which only need a leaf diagnostic.
    pub(in crate::lean::tui) issues: Vec<crate::config::ValidationIssue>,
    /// Section and entry diagnostics have no leaf to own them (for example a
    /// deleted route or an empty Providers card).
    pub(in crate::lean::tui) section_errors: BTreeMap<Vec<String>, String>,
    pub(in crate::lean::tui) held: bool,
    pub(super) adding: Option<(String, Vec<String>, usize)>,
    /// Latest model-discovery fetch for one profile entry. Deliberately
    /// independent of the `pending` latch: fields stay editable while a
    /// listing runs.
    pub(in crate::lean::tui) discovery: Option<DiscoveryState>,
    /// The open model picker overlay, distinct from the section `adding`
    /// overlay whose payload is section-addition specific.
    pub(in crate::lean::tui) model_picker: Option<ModelPicker>,
    pub(super) fallback_editor: Option<FallbackEditor>,
    /// Per-editor-session cache keyed by the full resolved target
    /// (provider, binary and merged args), so a listing fetched for one
    /// command is never reused for another.
    pub(super) model_cache: BTreeMap<DiscoveryTarget, crate::config::ModelListing>,
    /// The next fetch the frontend spawns outside the editor.
    pub(super) discovery_queue: Option<DiscoveryFetch>,
    /// The frontend must cancel live runs for this editor's project: set
    /// when the requested target is invalidated or the profile/provider
    /// behind it is removed, consumed by `App::config_key`.
    pub(super) pending_discovery_retirement: bool,
    /// Open compact-pager detail page, if any; `None` shows the field window.
    /// Canonical execution directory of the owning project, carried
    /// through every discovery target, cache entry, fetch and reply.
    /// Empty only for editor-only construction before the frontend
    /// supplies the owner; the frontend syncs it from the active
    /// project before handling keys.
    pub(in crate::lean::tui) owner_directory: PathBuf,
    pub(in crate::lean::tui) pager_detail: Option<DetailPage>,
    /// First wrapped detail line shown for the open page.
    pub(in crate::lean::tui) pager_scroll: Cell<usize>,
    /// Cached shared presentation order, keyed by structural stamp + field count.
    pub(super) presentation_cache: Option<(usize, usize, Vec<PresentationStop>)>,
    pub(super) presentation_stamp: usize,
}

/// Detail pages shown by the compact pager (and the full panel's right
/// pane). Opening a page never changes the draft or the field selection.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::lean::tui) enum DetailPage {
    Diagnostics,
    Source,
    Actions,
}

impl DetailPage {
    pub(in crate::lean::tui) fn next(self) -> Self {
        match self {
            Self::Diagnostics => Self::Source,
            Self::Source => Self::Actions,
            Self::Actions => Self::Diagnostics,
        }
    }
    pub(in crate::lean::tui) fn label(self) -> &'static str {
        match self {
            Self::Diagnostics => "Diagnostics",
            Self::Source => "Source",
            Self::Actions => "Actions",
        }
    }
}

/// One stop in the shared presentation order used by both rendering and
/// keyboard navigation. Built once per structural state and cached.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum PresentationStop {
    Field(usize),
    Card(String),
}

/// A profile entry's resolved launch target, following
/// `crate::config::resolve_command` precedence over draft text.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct DiscoveryTarget {
    pub provider: ProviderKind,
    pub binary: PathBuf,
    pub args: Vec<String>,
    /// Canonical owning project execution directory; part of the cache
    /// key and reply identity, so the same relative binary in two
    /// projects never shares a listing.
    pub workspace: PathBuf,
}

#[derive(Debug)]
pub(in crate::lean::tui) struct DiscoveryState {
    pub(in crate::lean::tui) generation: u64,
    pub(in crate::lean::tui) profile_path: Vec<String>,
    pub(in crate::lean::tui) target: DiscoveryTarget,
    pub(in crate::lean::tui) candidates: Vec<String>,
    /// Where `candidates` came from: the provider CLI or the built-in
    /// catalog fallback.
    pub(in crate::lean::tui) source: crate::config::ListingSource,
    /// The raw failure reason of the last fetch, for the status surface.
    pub(in crate::lean::tui) status: Option<String>,
    pub(in crate::lean::tui) inflight: bool,
}

#[derive(Debug)]
pub(in crate::lean::tui) struct ModelPicker {
    pub(in crate::lean::tui) profile_path: Vec<String>,
    pub(in crate::lean::tui) selected: usize,
}

#[derive(Debug)]
pub(super) struct FallbackEditor {
    pub(super) profile: String,
    pub(super) entries: Vec<String>,
    pub(super) selected: usize,
    pub(super) adding: Option<usize>,
    pub(super) note: Option<&'static str>,
}

/// A queued discovery fetch: everything the frontend thread needs to list
/// models and label the reply.
#[derive(Debug, Clone)]
pub struct DiscoveryFetch {
    /// State-directory identity of the owning project, filled in by the
    /// frontend when the fetch is spawned; empty in editor-only tests.
    pub project: String,
    /// Config file path of the owning editor, captured at queue time.
    pub editor_path: String,
    pub profile_path: Vec<String>,
    pub target: DiscoveryTarget,
    pub generation: u64,
}

impl Field {
    pub(super) fn belongs_to_entry(&self, section: &str, name: &str) -> bool {
        self.path.first().map(String::as_str) == Some(section)
            && self.path.get(1).map(String::as_str) == Some(name)
    }

    pub(super) fn is_profile_reference(&self) -> bool {
        let Some(section) = self.path.first().map(String::as_str) else {
            return false;
        };
        let Some(leaf) = self.path.last().map(String::as_str) else {
            return false;
        };
        (section == "orchestrator" && leaf == "profile")
            || (section == "routing" && matches!(leaf, "executor" | "reviewer"))
    }

    pub(super) fn is_fallback_list(&self) -> bool {
        matches!(&self.path[..], [section, _, leaf] if section == "profiles" && leaf == "fallback")
    }

    pub(super) fn is_boolean(&self) -> bool {
        matches!(
            self.path.last().map(String::as_str),
            Some("local_commits" | "single_agent")
        )
    }

    pub(super) fn value(&self) -> Result<Value, String> {
        value_from_text(&self.path, &self.input.text)
    }
}

/// Convert one editor leaf to its JSON representation. Enum leaves are
/// checked here as well as by serde so a bad provider or effort gets attached
/// to the exact field instead of becoming an unlocated deserialization error.
fn value_from_text(path: &[String], text: &str) -> Result<Value, String> {
    let key = path.last().ok_or("Missing field path")?.as_str();
    let value = match key {
        "args" | "command" | "commands" | "fallback" if !text.is_empty() => {
            serde_json::from_str::<Vec<String>>(text)
                .map(|v| serde_json::json!(v))
                .map_err(|e| format!(r#"JSON array of strings expected, e.g. ["a"]: {e}"#))?
        }
        "args" | "commands" | "fallback" => serde_json::json!([]),
        "local_commits" | "single_agent" => text
            .parse::<bool>()
            .map(Value::Bool)
            .map_err(|e| e.to_string())?,
        "command" | "model" if text.is_empty() => Value::Null,
        "binary" if text.is_empty() && path.first().map(String::as_str) == Some("profiles") => {
            Value::Null
        }
        _ => Value::String(text.to_owned()),
    };
    match key {
        "provider" => {
            serde_json::from_value::<ProviderKind>(value.clone()).map_err(|e| e.to_string())?;
        }
        "effort" => {
            serde_json::from_value::<crate::config::Effort>(value.clone())
                .map_err(|e| e.to_string())?;
        }
        _ => {}
    }
    Ok(value)
}

pub(super) fn toml_value(value: &Value) -> Result<toml_edit::Value, String> {
    match value {
        Value::String(s) => Ok(s.as_str().into()),
        Value::Bool(b) => Ok((*b).into()),
        Value::Number(n) => n
            .as_i64()
            .map(Into::into)
            .ok_or_else(|| "Integer exceeds TOML range".into()),
        Value::Array(values) => {
            let mut array = toml_edit::Array::new();
            for value in values {
                array.push(toml_value(value)?);
            }
            Ok(array.into())
        }
        _ => Err("Unsupported configuration value".into()),
    }
}

#[derive(Debug, thiserror::Error)]
enum KindNameError {
    #[error("unknown configuration kind")]
    Unknown(&'static [&'static str]),
    #[error("{0}")]
    Other(String),
}

impl serde::de::Error for KindNameError {
    fn custom<T: std::fmt::Display>(message: T) -> Self {
        Self::Other(message.to_string())
    }

    fn unknown_variant(_variant: &str, expected: &'static [&'static str]) -> Self {
        Self::Unknown(expected)
    }
}

pub(super) fn kind_names<T: serde::de::DeserializeOwned>() -> Result<Vec<String>, String> {
    // An empty name is invalid for configuration kinds. Serde's documented
    // unknown_variant error supplies the accepted names as structured data.
    match T::deserialize(serde::de::value::StrDeserializer::<KindNameError>::new("")) {
        Err(KindNameError::Unknown(names)) => Ok(names.iter().map(|name| (*name).into()).collect()),
        Err(error) => Err(format!("Cannot list configuration kinds: {error}")),
        Ok(_) => {
            Err("Cannot list configuration kinds: empty variant names are unsupported.".into())
        }
    }
}

impl ConfigEditor {
    pub fn new(source: &str, path: String) -> crate::Result<Self> {
        let config = Config::from_toml(source)?;
        let review_risks = config.review_risks.clone();
        let code_size = config.code_size.clone();
        let mut value = serde_json::to_value(config)?;
        for section in ["providers", "profiles"] {
            for entry in value[section].as_object_mut().unwrap().values_mut() {
                let table = entry.as_object_mut().unwrap();
                table.entry("binary").or_insert(Value::Null);
                table.entry("args").or_insert(serde_json::json!([]));
                table.entry("command").or_insert(Value::Null);
                if section == "profiles" {
                    table.entry("fallback").or_insert(serde_json::json!([]));
                }
            }
        }
        if value["verification"].is_null() {
            value["verification"] = serde_json::json!({"commands": []});
        }
        let mut editor = Self {
            fields: vec![],
            selected: 0,
            selected_section: None,
            path,
            status: String::new(),
            pending: false,
            visible: true,
            conflict: false,
            reload_requested: false,
            preserve_on_reply: false,
            base_source: source.into(),
            pending_source: None,
            diagnostic_history: std::collections::VecDeque::new(),
            review_risks,
            code_size,
            baseline: BTreeMap::new(),
            issues: vec![],
            section_errors: BTreeMap::new(),
            held: false,
            adding: None,
            discovery: None,
            model_picker: None,
            fallback_editor: None,
            model_cache: BTreeMap::new(),
            discovery_queue: None,
            pending_discovery_retirement: false,
            owner_directory: PathBuf::new(),
            pager_detail: None,
            pager_scroll: Cell::new(0),
            presentation_cache: None,
            presentation_stamp: 0,
        };
        editor
            .flatten(vec![], &value)
            .map_err(crate::Error::Invalid)?;
        editor.baseline = editor.inputs();
        Ok(editor)
    }

    /// Record the canonical execution directory of the owning project.
    /// Canonicalization failures keep the supplied absolute path so a
    /// not-yet-created or non-canonical spelling still identifies one
    /// owner; relative paths are never used as an execution directory.
    pub(in crate::lean::tui) fn set_owner_directory(&mut self, directory: &std::path::Path) {
        if directory.is_absolute() {
            let new_owner = directory
                .canonicalize()
                .unwrap_or_else(|_| directory.to_owned());
            if new_owner != self.owner_directory {
                // A previous owner makes this a drift, not a first sync:
                // cached listings for the old workspace are no longer
                // resolvable and any live run belongs to the old owner.
                let drifted = !self.owner_directory.as_os_str().is_empty()
                    && self
                        .discovery
                        .as_ref()
                        .is_some_and(|state| state.target.workspace != new_owner);
                self.owner_directory = new_owner;
                self.prune_model_cache();
                if drifted {
                    self.invalidate_discovery();
                }
            }
        }
    }

    pub(super) fn flatten(&mut self, path: Vec<String>, value: &Value) -> Result<(), String> {
        // The catalog is edited as TOML, not as generic scalar fields. Keep
        // its typed value for validation and leave its source untouched.
        if path == ["review_risks"] || path == ["code_size"] {
            return Ok(());
        }
        if let Some(table) = value.as_object() {
            self.flatten_table(&path, table)?;
        } else if path != ["schema_version"] {
            self.push_field(path, value)?;
        }
        Ok(())
    }

    fn flatten_table(
        &mut self,
        path: &[String],
        table: &serde_json::Map<String, Value>,
    ) -> Result<(), String> {
        for (key, value) in table {
            let mut child = path.to_vec();
            child.push(key.clone());
            self.flatten(child, value)?;
        }
        Ok(())
    }

    fn push_field(&mut self, path: Vec<String>, value: &Value) -> Result<(), String> {
        let key = path.last().unwrap().as_str();
        let choices = match key {
            "provider" => kind_names::<ProviderKind>()?,
            "effort" => strings(&["low", "medium", "high", "xhigh"]),
            _ if value.is_boolean() => strings(&["false", "true"]),
            _ => vec![],
        };
        self.fields.push(Field {
            path,
            input: InputBuffer::with_text(field_text(value)),
            error: None,
            choices,
        });
        Ok(())
    }

    pub fn inputs(&self) -> BTreeMap<Vec<String>, String> {
        self.fields
            .iter()
            .map(|f| (f.path.clone(), f.input.text.clone()))
            .collect()
    }

    fn name_and_text_of_profile_fields(
        &self,
        wanted: &'static str,
    ) -> impl Iterator<Item = (&str, &str)> {
        self.fields
            .iter()
            .filter_map(move |field| match &field.path[..] {
                [section, name, leaf] if section == "profiles" && leaf == wanted => {
                    Some((name.as_str(), field.input.text.as_str()))
                }
                _ => None,
            })
    }

    pub(super) fn provider_by_entry(&self) -> HashMap<&str, ProviderKind> {
        self.name_and_text_of_profile_fields("provider")
            .filter_map(|(name, text)| {
                let provider = serde_json::from_value(Value::String(text.to_owned())).ok()?;
                Some((name, provider))
            })
            .collect()
    }

    pub(super) fn draft_warnings(&self) -> Vec<ValidationIssue> {
        let providers = self.provider_by_entry();
        let shared = self
            .name_and_text_of_profile_fields("fallback")
            .filter_map(|(name, text)| Some((name, string_array_from_text(text)?)))
            .flat_map(|(name, fallback)| {
                same_provider_warnings(name, &fallback, |name| providers.get(name).copied())
            });
        shared.chain(self.ignored_binaries()).collect()
    }

    /// The `binary` fields beside a `command`, which is what is started.
    fn ignored_binaries(&self) -> impl Iterator<Item = ValidationIssue> {
        let is_set = |path: [&str; 3]| {
            let mut fields = self.fields.iter();
            fields.any(|field| field.path == path && !field.input.text.trim().is_empty())
        };
        self.fields.iter().filter_map(move |field| {
            let [table, name, leaf] = &field.path[..] else {
                return None;
            };
            let has_both = leaf == "binary"
                && is_set([table, name, "binary"])
                && is_set([table, name, "command"]);
            has_both.then(|| ignored_binary(table, name))
        })
    }

    pub(super) fn draft_entry_names(&self) -> impl Iterator<Item = &str> {
        self.name_and_text_of_profile_fields("provider")
            .map(|(name, _)| name)
    }

    /// Profile references are hybrid controls: Enter cycles configured
    /// profiles, while ordinary text editing still permits a custom reference
    /// so validation can report an unknown name without replacing the draft.
    pub(super) fn choices_for(&self, field: &Field) -> Vec<String> {
        if field.is_profile_reference() {
            self.draft_entry_names().map(str::to_owned).collect()
        } else {
            field.choices.clone()
        }
    }

    pub fn is_dirty(&self) -> bool {
        self.inputs() != self.baseline
    }

    pub fn from_reply(value: Value) -> Result<Self, String> {
        Self::from_reply_for(value, ConfigurationReplyOperation::GetConfig)
    }

    /// Parse a SetConfig response with the same operation-aware envelope
    /// validation used by GetConfig, but with the write's required status and
    /// warnings and their consistency rules.
    pub(in crate::lean::tui) fn from_save_reply(value: Value) -> Result<Self, String> {
        Self::from_reply_for(value, ConfigurationReplyOperation::SetConfig)
    }

    fn from_reply_for(
        value: Value,
        operation: ConfigurationReplyOperation,
    ) -> Result<Self, String> {
        // A failed reply can still contain valid-looking TOML/path fields.
        // Validate the envelope before deserializing those fields so it can
        // never be mistaken for a fresh configuration or a successful write.
        validate_config_envelope(&value, operation)?;
        #[derive(serde::Deserialize)]
        struct Reply {
            toml: String,
            path: String,
        }
        let reply: Reply = serde_json::from_value(value)
            .map_err(|e| format!("Invalid configuration reply: {e}"))?;
        if reply.path.is_empty() {
            return Err("Invalid configuration reply: empty path".into());
        }
        Self::new(&reply.toml, reply.path).map_err(|e| e.to_string())
    }

    /// Refresh clean drafts; preserve edits and block a save after an external
    /// change. An explicit reload is the only ordinary refresh which replaces
    /// a dirty draft. Escape during a request is different: it asks the reply
    /// to leave the draft untouched.
    /// Returns whether the fresh editor replaced this one (so callers can
    /// retire discovery runs owned by the discarded editor); a preserved
    /// dirty draft keeps its discovery state and returns `false`.
    pub fn refresh(&mut self, mut fresh: Self) -> bool {
        // A reply carries no owner; the replacement editor inherits the
        // editor it replaces so discovery keeps launching in the same
        // project even when the config file is global or custom.
        if fresh.owner_directory.as_os_str().is_empty() {
            fresh.owner_directory = self.owner_directory.clone();
        }
        fresh.visible = self.visible;
        if self.preserve_on_reply {
            self.pending = false;
            self.reload_requested = false;
            self.preserve_on_reply = false;
            self.conflict = self.base_source != fresh.base_source || self.path != fresh.path;
            self.status = if self.conflict {
                "Changed externally. Draft preserved; Ctrl+R explicitly reloads.".into()
            } else {
                "Request finished; unsaved draft preserved.".into()
            };
            return false;
        }
        if self.reload_requested || !self.is_dirty() {
            *self = fresh;
            true
        } else {
            self.pending = false;
            self.conflict = self.base_source != fresh.base_source || self.path != fresh.path;
            if self.conflict {
                self.status = "Changed externally. Ctrl+R: reload and discard this draft.".into();
            }
            false
        }
    }

    pub fn applied(&mut self, source: &str) {
        if let Ok(config) = Config::from_toml(source) {
            self.review_risks = config.review_risks;
            self.code_size = config.code_size;
        }
        self.base_source = source.into();
        self.baseline = self.inputs();
        self.conflict = false;
        self.reload_requested = false;
        self.preserve_on_reply = false;
        self.pending_source = None;
        self.diagnostic_history.clear();
        self.issues.clear();
        self.section_errors.clear();
        self.pager_detail = None;
        self.pager_scroll.set(0);
    }

    /// Retain one distinct raw diagnostic in the bounded history. The
    /// current `status` is recomposed from the history by the caller, so
    /// repeatedly supplying distinct errors cannot grow it without bound.
    pub(in crate::lean::tui) fn push_diagnostic_history(&mut self, message: &str) {
        if message.is_empty() || self.diagnostic_history.iter().any(|entry| entry == message) {
            return;
        }
        self.diagnostic_history.push_back(message.to_owned());
        while self.diagnostic_history.len() > DIAGNOSTIC_HISTORY_LIMIT {
            self.diagnostic_history.pop_front();
        }
    }

    /// Bounded join of the retained diagnostics, oldest first.
    pub(in crate::lean::tui) fn diagnostic_history_text(&self) -> String {
        self.diagnostic_history
            .iter()
            .cloned()
            .collect::<Vec<_>>()
            .join(" | ")
    }

    fn clear_validation(&mut self) {
        for field in &mut self.fields {
            field.error = None;
        }
        self.issues.clear();
        self.section_errors.clear();
    }

    /// Build a validation document while retaining every leaf's raw text.
    /// Invalid leaves use their loaded value (or a neutral placeholder for a
    /// newly added leaf) only for the semantic pass; they are never written
    /// back into the draft. This lets independent parse and semantic issues
    /// be reported together without hiding either one.
    pub(super) fn parse_draft(&mut self) -> Option<Value> {
        self.clear_validation();
        let mut root = serde_json::json!({
            "schema_version": crate::config::SCHEMA_VERSION,
            "profiles": {},
            "providers": {},
            "routing": {},
            "orchestrator": {},
            "policy": {}
        });
        let mut issues = Vec::new();
        for field in &mut self.fields {
            match field.value() {
                Ok(value) => insert_draft_value(&mut root, &field.path, value),
                Err(error) => {
                    field.error = Some(error.clone());
                    issues.push(crate::config::ValidationIssue::new(
                        field.path.clone(),
                        error,
                    ));
                    let fallback = self
                        .baseline
                        .get(&field.path)
                        .and_then(|text| value_from_text(&field.path, text).ok())
                        .unwrap_or_else(|| placeholder_value(&field.path, &field.choices));
                    insert_draft_value(&mut root, &field.path, fallback);
                }
            }
        }
        if !self.review_risks.is_empty() {
            match serde_json::to_value(&self.review_risks) {
                Ok(catalog) => root["review_risks"] = catalog,
                Err(error) => issues.push(crate::config::ValidationIssue::new(
                    ["review_risks"],
                    error.to_string(),
                )),
            }
        }
        if !self.code_size.is_default() {
            root["code_size"] = serde_json::json!(self.code_size);
        }
        self.issues = issues;
        Some(root)
    }

    pub(super) fn validate_draft(&mut self, value: Value) -> bool {
        match self.semantic_validation_issues(value) {
            Ok(issues) => self.record_issues(issues),
            Err(issue) => {
                // A leaf parse error is more precise than a secondary serde
                // error caused by the neutral validation placeholder.
                if self.issues.is_empty() {
                    self.record_issues(vec![issue]);
                }
            }
        }
        self.focus_first_issue();
        if self.issues.is_empty() {
            true
        } else {
            self.status = self.issues[0].message.clone();
            false
        }
    }

    fn semantic_validation_issues(
        &self,
        value: Value,
    ) -> Result<Vec<crate::config::ValidationIssue>, crate::config::ValidationIssue> {
        let config = serde_json::from_value::<Config>(value).map_err(|error| {
            let path = self
                .fields
                .get(self.selected)
                .map(|field| field.path.clone())
                .or_else(|| self.selected_section.clone().map(|section| vec![section]))
                .unwrap_or_default();
            crate::config::ValidationIssue::new(
                path,
                format!("Invalid configuration draft: {error}"),
            )
        })?;
        let mut issues = config.validation_issues();
        if self.removes_orchestration() {
            issues.insert(
                0,
                crate::config::ValidationIssue::new(
                    vec![String::from("routing"), String::from("orchestration")],
                    "Cannot remove routing.orchestration.",
                ),
            );
        }
        Ok(issues)
    }

    fn removes_orchestration(&self) -> bool {
        let existed = self.baseline.keys().any(|path| {
            path.first().map(String::as_str) == Some("routing")
                && path.get(1).map(String::as_str) == Some("orchestration")
        });
        existed
            && !self.fields.iter().any(|field| {
                field.path.first().map(String::as_str) == Some("routing")
                    && field.path.get(1).map(String::as_str) == Some("orchestration")
            })
    }

    fn record_issues(&mut self, issues: Vec<crate::config::ValidationIssue>) {
        // Build the field/section/entry index once for the whole
        // validation pass; per-issue rescans would make diagnostics
        // quadratic on large drafts. Duplicates are tracked once, in a set,
        // while distinct issues on the same field are all retained.
        let index = FieldIndex::build(&self.fields);
        let mut seen: std::collections::HashSet<(Vec<String>, String)> = self
            .issues
            .iter()
            .map(|issue| (issue.path.clone(), issue.message.clone()))
            .collect();
        for issue in issues {
            if !seen.insert((issue.path.clone(), issue.message.clone())) {
                continue;
            }
            let path = issue.path.clone();
            let message = issue.message.clone();
            self.issues.push(issue);
            if let Some(field) = index.exact(&path) {
                // Several semantic checks can legitimately reject the same
                // leaf (for example an orchestration mismatch and a missing
                // profile). Keep every raw message instead of silently
                // dropping all but the first one from the field-oriented
                // error surface.
                append_diagnostic(
                    self.fields[field].error.get_or_insert_with(String::new),
                    &message,
                );
                continue;
            }
            if !path.is_empty() {
                append_diagnostic(
                    self.section_errors.entry(path.clone()).or_default(),
                    &message,
                );
            }
            // Keep a leaf-level diagnostic for structural issues as well.
            // The structured path remains authoritative for focusing and
            // rendering; the proxy simply makes the existing field-error
            // surface useful.
            if let Some(field) = index.proxy(&path) {
                append_diagnostic(
                    self.fields[field].error.get_or_insert_with(String::new),
                    &message,
                );
            }
        }
    }

    fn focus_first_issue(&mut self) {
        let Some(issue) = self.issues.first().cloned() else {
            return;
        };
        let index = FieldIndex::build(&self.fields);
        if let Some(field) = index
            .exact(&issue.path)
            .or_else(|| index.proxy(&issue.path))
        {
            self.selected = field;
            self.selected_section = None;
            return;
        }
        if let Some(section) = issue.path.first() {
            // The proxy lookup already considered every field in this card.
            self.focus_empty_card(section.clone());
        }
    }
}

/// One-pass index over draft fields: exact leaf paths and the first field
/// under each path prefix (entry or section). Built once per validation so
/// issue association does not rescan the field list for every issue.
struct FieldIndex {
    exact: std::collections::HashMap<Vec<String>, usize>,
    prefix: std::collections::HashMap<Vec<String>, usize>,
}

impl FieldIndex {
    fn build(fields: &[Field]) -> Self {
        let mut exact = std::collections::HashMap::new();
        let mut prefix = std::collections::HashMap::new();
        for (position, field) in fields.iter().enumerate() {
            exact.entry(field.path.clone()).or_insert(position);
            for length in 1..=field.path.len() {
                prefix
                    .entry(field.path[..length].to_vec())
                    .or_insert(position);
            }
        }
        Self { exact, prefix }
    }

    fn exact(&self, path: &[String]) -> Option<usize> {
        self.exact.get(path).copied()
    }

    /// First field at or under `path`, else the first surviving field in the
    /// same section: a missing entry has no prefix of its own, yet its
    /// diagnostic still needs a visible field to mark.
    fn proxy(&self, path: &[String]) -> Option<usize> {
        self.prefix
            .get(path)
            .or_else(|| self.prefix.get(path.get(..1)?))
            .copied()
    }
}

/// Append a distinct diagnostic without discarding earlier messages for the
/// same field or section. Validation issues remain available in structured
/// form as well; this is the compatibility view used by the friendly cards.
fn append_diagnostic(error: &mut String, message: &str) {
    if error.is_empty() {
        *error = message.to_owned();
    } else if !error.split("; ").any(|existing| existing == message) {
        error.push_str("; ");
        error.push_str(message);
    }
}

fn insert_draft_value(root: &mut Value, path: &[String], value: Value) {
    let Some((leaf, parents)) = path.split_last() else {
        return;
    };
    let mut cursor = root;
    for component in parents {
        if !cursor.get(component).is_some_and(Value::is_object) {
            cursor[component] = serde_json::json!({});
        }
        cursor = &mut cursor[component];
    }
    cursor[leaf] = value;
}

fn placeholder_value(path: &[String], choices: &[String]) -> Value {
    let key = path.last().map(String::as_str).unwrap_or_default();
    match key {
        "local_commits" | "single_agent" => Value::Bool(false),
        "args" | "fallback" => serde_json::json!([]),
        "command" | "model" => Value::Null,
        "binary" if path.first().map(String::as_str) == Some("profiles") => Value::Null,
        "binary" if path.len() > 1 => Value::String(path[1].clone()),
        "provider" | "effort" => choices
            .first()
            .map(|choice| Value::String(choice.clone()))
            .unwrap_or_else(|| Value::String(String::new())),
        _ => Value::String(String::new()),
    }
}

fn strings(values: &[&str]) -> Vec<String> {
    values.iter().map(|value| (*value).into()).collect()
}

fn field_text(value: &Value) -> String {
    match value {
        Value::String(text) => text.clone(),
        Value::Null => String::new(),
        _ => value.to_string(),
    }
}
