use super::*;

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
    pub(in crate::lean::tui) baseline: BTreeMap<Vec<String>, String>,
    /// Structured draft diagnostics. Field errors remain available for the
    /// existing renderer and for callers which only need a leaf diagnostic.
    pub(in crate::lean::tui) issues: Vec<crate::config::ValidationIssue>,
    /// Section and entry diagnostics have no leaf to own them (for example a
    /// deleted route or an empty Providers card).
    pub(in crate::lean::tui) section_errors: BTreeMap<Vec<String>, String>,
    pub(super) adding: Option<(String, Vec<String>, usize)>,
    /// Latest model-discovery fetch for one profile entry. Deliberately
    /// independent of the `pending` latch: fields stay editable while a
    /// listing runs.
    pub(in crate::lean::tui) discovery: Option<DiscoveryState>,
    /// The open model picker overlay, distinct from the section `adding`
    /// overlay whose payload is section-addition specific.
    pub(in crate::lean::tui) model_picker: Option<ModelPicker>,
    /// Per-editor-session cache keyed by the full resolved target
    /// (provider, binary and merged args), so a listing fetched for one
    /// command is never reused for another.
    pub(super) model_cache: BTreeMap<DiscoveryTarget, crate::config::ModelListing>,
    /// Last resolved discovery target; a change re-fetches only after the
    /// picker was opened once, never per keystroke.
    pub(super) discovery_target: Option<DiscoveryTarget>,
    /// The next fetch the frontend spawns outside the editor.
    pub(super) discovery_queue: Option<DiscoveryFetch>,
}

/// A profile entry's resolved launch target, following
/// `crate::config::resolve_command` precedence over draft text.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct DiscoveryTarget {
    pub provider: ProviderKind,
    pub binary: PathBuf,
    pub args: Vec<String>,
}

#[derive(Debug)]
pub(in crate::lean::tui) struct DiscoveryState {
    pub(in crate::lean::tui) generation: u64,
    pub(in crate::lean::tui) profile_path: Vec<String>,
    pub(in crate::lean::tui) provider: ProviderKind,
    pub(in crate::lean::tui) binary: PathBuf,
    /// Merged launch args the listing was fetched with; part of the
    /// reply guard, not just the cache key.
    pub(in crate::lean::tui) args: Vec<String>,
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
    pub provider: ProviderKind,
    pub binary: PathBuf,
    pub args: Vec<String>,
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
        "args" | "command" if !text.is_empty() => serde_json::from_str::<Vec<String>>(text)
            .map(|v| serde_json::json!(v))
            .map_err(|e| e.to_string())?,
        "args" => serde_json::json!([]),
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
        let mut value = serde_json::to_value(config)?;
        for section in ["providers", "profiles"] {
            for entry in value[section].as_object_mut().unwrap().values_mut() {
                let table = entry.as_object_mut().unwrap();
                table.entry("binary").or_insert(Value::Null);
                table.entry("args").or_insert(serde_json::json!([]));
                table.entry("command").or_insert(Value::Null);
            }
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
            baseline: BTreeMap::new(),
            issues: vec![],
            section_errors: BTreeMap::new(),
            adding: None,
            discovery: None,
            model_picker: None,
            model_cache: BTreeMap::new(),
            discovery_target: None,
            discovery_queue: None,
        };
        editor
            .flatten(vec![], &value)
            .map_err(crate::Error::Invalid)?;
        editor.baseline = editor.inputs();
        Ok(editor)
    }

    pub(super) fn flatten(&mut self, path: Vec<String>, value: &Value) -> Result<(), String> {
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

    /// Profile references are hybrid controls: Enter cycles configured
    /// profiles, while ordinary text editing still permits a custom reference
    /// so validation can report an unknown name without replacing the draft.
    pub(super) fn choices_for(&self, field: &Field) -> Vec<String> {
        if field.is_profile_reference() {
            self.fields
                .iter()
                .filter(|candidate| {
                    candidate.path.len() == 3
                        && candidate.path[0] == "profiles"
                        && candidate.path[2] == "provider"
                })
                .map(|candidate| candidate.path[1].clone())
                .collect()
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
    pub fn refresh(&mut self, mut fresh: Self) {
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
            return;
        }
        if self.reload_requested || !self.is_dirty() {
            *self = fresh;
        } else {
            self.pending = false;
            self.conflict = self.base_source != fresh.base_source || self.path != fresh.path;
            if self.conflict {
                self.status = "Changed externally. Ctrl+R: reload and discard this draft.".into();
            }
        }
    }

    pub fn applied(&mut self, source: &str) {
        self.base_source = source.into();
        self.baseline = self.inputs();
        self.conflict = false;
        self.reload_requested = false;
        self.preserve_on_reply = false;
        self.issues.clear();
        self.section_errors.clear();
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
                    self.record_issue(issue);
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
        let mut issues = match config.validate_with_issues() {
            Ok(()) => Vec::new(),
            Err(issues) => issues,
        };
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
        for issue in issues {
            self.record_issue(issue);
        }
    }

    fn record_issue(&mut self, issue: crate::config::ValidationIssue) {
        if self.issues.contains(&issue) {
            return;
        }
        let path = issue.path.clone();
        let message = issue.message.clone();
        let exact = self.fields.iter().position(|field| field.path == path);
        self.issues.push(issue);
        if let Some(index) = exact {
            // Several semantic checks can legitimately reject the same leaf
            // (for example an orchestration mismatch and a missing profile).
            // Keep every raw message instead of silently dropping all but the
            // first one from the field-oriented error surface.
            append_diagnostic(
                self.fields[index].error.get_or_insert_with(String::new),
                &message,
            );
            return;
        }
        if !path.is_empty() {
            append_diagnostic(
                self.section_errors.entry(path.clone()).or_default(),
                &message,
            );
        }
        // Keep a leaf-level diagnostic for structural issues as well. The
        // structured path remains authoritative for focusing and rendering;
        // the proxy simply makes the existing field-error surface useful.
        if let Some(index) = self.proxy_field_index(&path) {
            append_diagnostic(
                self.fields[index].error.get_or_insert_with(String::new),
                &message,
            );
        }
    }

    fn proxy_field_index(&self, path: &[String]) -> Option<usize> {
        let in_section = |field: &Field| {
            path.first()
                .is_some_and(|section| field.path.first() == Some(section))
        };
        let in_entry = |field: &Field| {
            path.len() > 1 && field.path.len() >= path.len() && field.path.starts_with(path)
        };
        self.fields
            .iter()
            .position(in_entry)
            .or_else(|| self.fields.iter().position(in_section))
    }

    fn focus_first_issue(&mut self) {
        let Some(issue) = self.issues.first().cloned() else {
            return;
        };
        if let Some(index) = self
            .fields
            .iter()
            .position(|field| field.path == issue.path)
            .or_else(|| self.proxy_field_index(&issue.path))
        {
            self.selected = index;
            self.selected_section = None;
            return;
        }
        if let Some(section) = issue.path.first() {
            if let Some(index) = self
                .fields
                .iter()
                .position(|field| field.path.first() == Some(section))
            {
                self.selected = index;
                self.selected_section = None;
            } else {
                self.focus_empty_card(section.clone());
            }
        }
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
        "args" => serde_json::json!([]),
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
