//! Read-only descriptors for the configuration panel.
//!
//! The editor remains the owner of draft values.  These descriptors borrow
//! its fields and own only stable keys and presentation metadata, so a later
//! renderer can change without introducing a second draft model.

use super::{ConfigEditor, Field};
use std::collections::BTreeSet;
use std::path::Path;

/// Canonical configuration path used as a stable identity for a field.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct FieldKey(pub Vec<String>);

impl FieldKey {
    pub fn new(path: Vec<String>) -> Self {
        Self(path)
    }

    pub fn path(&self) -> &[String] {
        &self.0
    }

    pub fn dotted(&self) -> String {
        self.0.join(".")
    }
}

impl From<Vec<String>> for FieldKey {
    fn from(path: Vec<String>) -> Self {
        Self(path)
    }
}

impl From<&[String]> for FieldKey {
    fn from(path: &[String]) -> Self {
        Self(path.to_vec())
    }
}

impl From<&Field> for FieldKey {
    fn from(field: &Field) -> Self {
        Self(field.path.clone())
    }
}

impl AsRef<[String]> for FieldKey {
    fn as_ref(&self) -> &[String] {
        self.path()
    }
}

impl std::fmt::Display for FieldKey {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(&self.dotted())
    }
}

/// Whether a configuration file came from the global or project location.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Origin {
    Global,
    Project,
}

impl Origin {
    pub fn label(self) -> &'static str {
        match self {
            Self::Global => "global",
            Self::Project => "project",
        }
    }
}

pub type ConfigOrigin = Origin;

/// Basic and advanced presentation groups.  Grouping is metadata only; it
/// does not hide or reorder the underlying editor fields.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Group {
    Primary,
    Advanced,
}

pub type FieldGroup = Group;

/// A borrowed editable field and its friendly presentation metadata.
#[derive(Debug)]
pub struct FieldDescriptor<'a> {
    pub key: FieldKey,
    pub label: String,
    /// The provider, profile, or routing entry name, when this is an entry
    /// field.  It borrows the canonical path rather than copying draft text.
    pub entry: Option<&'a str>,
    pub field: &'a Field,
    pub group: Group,
    pub advanced: bool,
    pub editable: bool,
}

impl<'a> FieldDescriptor<'a> {
    pub fn path(&self) -> &'a [String] {
        self.field.path.as_slice()
    }

    /// Borrow the current draft text; no value is copied into the descriptor.
    pub fn value(&self) -> &'a str {
        &self.field.input.text
    }

    pub fn error(&self) -> Option<&'a str> {
        self.field.error.as_deref()
    }
}

pub type FieldView<'a> = FieldDescriptor<'a>;

/// A section containing borrowed field descriptors.  Known sections are
/// emitted even when their field list is empty, which keeps structural edit
/// affordances available after the last entry is removed from a draft.
#[derive(Debug)]
pub struct Section<'a> {
    pub key: String,
    pub label: String,
    pub group: Group,
    pub advanced: bool,
    pub empty: bool,
    pub fields: Vec<FieldDescriptor<'a>>,
}

impl<'a> Section<'a> {
    pub fn field(&self, key: &FieldKey) -> Option<&FieldDescriptor<'a>> {
        self.fields.iter().find(|field| &field.key == key)
    }
}

pub type SectionDescriptor<'a> = Section<'a>;

/// Application-managed values are visible to a panel without becoming
/// editable draft fields.  In particular, schema_version is not synthesized
/// into `ConfigEditor.fields` or exposed as an editable input.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ApplicationField {
    pub key: FieldKey,
    pub label: &'static str,
    pub editable: bool,
    pub managed_by: &'static str,
}

/// The complete read-only panel projection.
#[derive(Debug)]
pub struct Panel<'a> {
    pub origin: Origin,
    pub path: &'a str,
    pub sections: Vec<Section<'a>>,
    pub application_fields: Vec<ApplicationField>,
}

pub type PanelDescriptor<'a> = Panel<'a>;
pub type ConfigPanel<'a> = Panel<'a>;
pub type ConfigSection<'a> = Section<'a>;

impl<'a> Panel<'a> {
    pub fn section(&self, key: &str) -> Option<&Section<'a>> {
        self.sections.iter().find(|section| section.key == key)
    }

    /// Editable fields in their stable section/field order.
    pub fn fields(&self) -> impl Iterator<Item = &FieldDescriptor<'a>> {
        self.sections
            .iter()
            .flat_map(|section| section.fields.iter())
    }

    pub fn editable_fields(&self) -> impl Iterator<Item = &FieldDescriptor<'a>> {
        self.fields().filter(|field| field.editable)
    }

    pub fn application_field(&self, key: &FieldKey) -> Option<&ApplicationField> {
        self.application_fields
            .iter()
            .find(|field| &field.key == key)
    }

    pub fn title(&self) -> String {
        format!("Configuration ({}): {}", self.origin.label(), self.path)
    }
}

impl ConfigEditor {
    /// Project the current editor without changing or cloning its draft.
    pub fn panel(&self) -> Panel<'_> {
        let global = crate::lean::paths::config_dir()
            .ok()
            .map(|directory| directory.join("antislop.toml"));
        self.panel_with_global(global.as_deref())
    }

    /// Deterministic variant for renderers and tests that already know the
    /// global configuration path.
    pub fn panel_with_global(&self, global: Option<&Path>) -> Panel<'_> {
        let origin = if global == Some(Path::new(&self.path)) {
            Origin::Global
        } else {
            Origin::Project
        };
        let mut section_names = vec![
            "orchestrator".to_owned(),
            "policy".to_owned(),
            "profiles".to_owned(),
            "providers".to_owned(),
            "routing".to_owned(),
        ];
        // Unknown future sections are still projected rather than silently
        // dropping a leaf.  The schema currently rejects them, but keeping the
        // projection total makes the seam safe for subsequent schema work.
        for field in &self.fields {
            if field.path == ["schema_version"] {
                continue;
            }
            if let Some(name) = field.path.first()
                && !section_names.contains(name)
            {
                section_names.push(name.clone());
            }
        }

        let mut seen = BTreeSet::new();
        let sections = section_names
            .into_iter()
            .map(|name| {
                let fields = self
                    .fields
                    .iter()
                    .filter(|field| {
                        field.path.first().is_some_and(|section| section == &name)
                            && field.path != ["schema_version"]
                            && seen.insert(FieldKey::from(*field))
                    })
                    .map(|field| field_descriptor(field))
                    .collect::<Vec<_>>();
                let (label, group) = section_metadata(&name);
                Section {
                    empty: fields.is_empty(),
                    advanced: group == Group::Advanced,
                    key: name,
                    label,
                    group,
                    fields,
                }
            })
            .collect();

        Panel {
            origin,
            path: &self.path,
            sections,
            application_fields: vec![ApplicationField {
                key: FieldKey(vec!["schema_version".into()]),
                label: "Schema version (application managed)",
                editable: false,
                managed_by: "application",
            }],
        }
    }

    /// Alias for callers that name the projection after the view rather than
    /// the panel.  It has the same borrowed, read-only semantics.
    pub fn view(&self) -> Panel<'_> {
        self.panel()
    }
}

fn field_descriptor(field: &Field) -> FieldDescriptor<'_> {
    let section = field.path.first().map(String::as_str).unwrap_or_default();
    let leaf = field.path.last().map(String::as_str).unwrap_or_default();
    let group = if section == "routing"
        || matches!(leaf, "command" | "model")
        || section == "profiles" && leaf == "binary"
        || section == "policy" && leaf == "single_agent"
    {
        Group::Advanced
    } else {
        Group::Primary
    };
    FieldDescriptor {
        key: FieldKey::from(field),
        label: field_label(section, leaf),
        entry: (matches!(section, "providers" | "profiles" | "routing") && field.path.len() > 2)
            .then(|| field.path[1].as_str()),
        field,
        advanced: group == Group::Advanced,
        group,
        editable: true,
    }
}

fn section_metadata(name: &str) -> (String, Group) {
    let (label, group) = match name {
        "orchestrator" => ("Orchestrator", Group::Primary),
        "policy" => ("Policy", Group::Primary),
        "profiles" => ("Profiles", Group::Primary),
        "providers" => ("Providers", Group::Primary),
        "routing" => ("Routing", Group::Advanced),
        _ => return (friendly_name(name), Group::Primary),
    };
    (label.into(), group)
}

fn field_label(section: &str, leaf: &str) -> String {
    match (section, leaf) {
        ("orchestrator", "profile") => "Orchestrator profile".into(),
        ("policy", "local_commits") => "Local commits".into(),
        ("policy", "single_agent") => "Single agent".into(),
        ("providers", "binary") => "Provider binary".into(),
        ("providers", "args") => "Provider arguments".into(),
        ("providers", "command") => "Provider command override".into(),
        ("profiles", "provider") => "Provider".into(),
        ("profiles", "binary") => "Binary override".into(),
        ("profiles", "args") => "Profile arguments".into(),
        ("profiles", "command") => "Profile command override".into(),
        ("profiles", "model") => "Model override".into(),
        ("profiles", "effort") => "Reasoning effort".into(),
        ("routing", "executor") => "Executor profile".into(),
        ("routing", "reviewer") => "Reviewer profile".into(),
        _ => friendly_name(leaf),
    }
}

fn friendly_name(name: &str) -> String {
    let friendly = name.replace('_', " ");
    let mut characters = friendly.chars();
    match characters.next() {
        Some(first) => first.to_uppercase().collect::<String>() + characters.as_str(),
        None => String::new(),
    }
}
