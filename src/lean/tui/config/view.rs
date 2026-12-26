//! Read-only descriptors for the configuration panel.
//!
//! The editor remains the owner of draft values.  These descriptors borrow
//! its fields and own only stable keys and presentation metadata, so a later
//! renderer can change without introducing a second draft model.

use super::{ConfigEditor, Field};
#[cfg(test)]
use std::cell::Cell;
use std::collections::BTreeSet;
use std::path::{Component, Path};

#[cfg(test)]
thread_local! {
    pub(super) static FIELD_VISITS: Cell<usize> = const { Cell::new(0) };
}

fn visited<I: Iterator>(items: I) -> impl Iterator<Item = I::Item> {
    #[cfg(test)]
    let items = items.inspect(|_| FIELD_VISITS.set(FIELD_VISITS.get() + 1));
    items
}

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
    /// An explicit path which is neither the global nor the active project's
    /// canonical configuration.  Never guess that such a file is a project
    /// file just because it has a different name.
    Custom,
    /// A relative or otherwise unclassifiable path.
    Unknown,
}

impl Origin {
    pub fn label(self) -> &'static str {
        match self {
            Self::Global => "global",
            Self::Project => "project",
            Self::Custom => "custom",
            Self::Unknown => "unknown",
        }
    }
}

/// Basic and advanced presentation groups.  Grouping is metadata only; it
/// does not hide or reorder the underlying editor fields.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Group {
    Primary,
    Advanced,
}

/// A borrowed editable field and its friendly presentation metadata.
#[derive(Debug)]
pub struct FieldDescriptor<'a> {
    pub key: FieldKey,
    pub label: String,
    pub description: String,
    /// The provider, profile, or routing entry name, when this is an entry
    /// field.  It borrows the canonical path rather than copying draft text.
    pub entry: Option<&'a str>,
    pub field: &'a Field,
    /// Canonical index into `ConfigEditor.fields`.
    pub index: usize,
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

/// A section containing borrowed field descriptors.  Known sections are
/// emitted even when their field list is empty, which keeps structural edit
/// affordances available after the last entry is removed from a draft.
#[derive(Debug)]
pub struct Section<'a> {
    pub key: String,
    pub label: String,
    pub description: String,
    pub group: Group,
    pub advanced: bool,
    pub empty: bool,
    pub fields: Vec<FieldDescriptor<'a>>,
}

impl<'a> Section<'a> {
    pub fn field(&self, key: &FieldKey) -> Option<&FieldDescriptor<'a>> {
        self.fields.iter().find(|field| &field.key == key)
    }

    /// Fields in the same entry/primary/advanced order used by the renderer.
    /// Single pass: fields are bucketed by (first-seen entry, primary/advanced)
    /// with a hash index, so grouping is linear in the section size instead of
    /// rescanning the section for every entry and group. Each item carries the
    /// canonical field index so callers never re-search by path.
    pub(super) fn grouped_fields<'s>(
        &'s self,
    ) -> Vec<(Option<&'a str>, Group, &'s FieldDescriptor<'a>, usize)> {
        use std::collections::HashMap;
        type Bucket<'s, 'a> = (
            Vec<(&'s FieldDescriptor<'a>, usize)>,
            Vec<(&'s FieldDescriptor<'a>, usize)>,
        );
        let mut entry_order: Vec<Option<&'a str>> = Vec::new();
        let mut entry_index: HashMap<Option<&'a str>, usize> = HashMap::new();
        let mut buckets: Vec<Bucket<'s, 'a>> = Vec::new();
        for field in visited(self.fields.iter()) {
            let slot = *entry_index.entry(field.entry).or_insert_with(|| {
                entry_order.push(field.entry);
                buckets.push((Vec::new(), Vec::new()));
                entry_order.len() - 1
            });
            if field.advanced {
                buckets[slot].1.push((field, field.index));
            } else {
                buckets[slot].0.push((field, field.index));
            }
        }
        let mut grouped = Vec::with_capacity(self.fields.len());
        for (entry, (primary, advanced)) in entry_order.into_iter().zip(buckets) {
            for field in primary {
                grouped.push((entry, Group::Primary, field.0, field.1));
            }
            for field in advanced {
                grouped.push((entry, Group::Advanced, field.0, field.1));
            }
        }
        grouped
    }
}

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
        let project = std::env::current_dir().ok();
        self.panel_with_locations(global.as_deref(), project.as_deref())
    }

    /// Deterministic variant for renderers and tests that already know the
    /// global configuration path.  The current directory is the project
    /// context when no explicit project is supplied.
    pub fn panel_with_global(&self, global: Option<&Path>) -> Panel<'_> {
        let project = std::env::current_dir().ok();
        self.panel_with_locations(global, project.as_deref())
    }

    /// Project the editor using both canonical configuration locations.
    /// Paths outside those locations are deliberately labelled custom or
    /// unknown instead of being guessed to be project configuration.
    pub fn panel_with_locations(&self, global: Option<&Path>, project: Option<&Path>) -> Panel<'_> {
        let origin = config_origin(&self.path, global, project);
        let mut section_names = vec![
            "orchestrator".to_owned(),
            "policy".to_owned(),
            "profiles".to_owned(),
            "providers".to_owned(),
            "routing".to_owned(),
            "verification".to_owned(),
        ];
        // Unknown future sections are still projected rather than silently
        // dropping a leaf.  The schema currently rejects them, but keeping the
        // projection total makes the seam safe for subsequent schema work.
        for field in visited(self.fields.iter()) {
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
                let fields = visited(self.fields.iter())
                    .enumerate()
                    .filter(|(_, field)| {
                        field.path.first().is_some_and(|section| section == &name)
                            && field.path != ["schema_version"]
                            && seen.insert(FieldKey::from(*field))
                    })
                    .map(|(index, field)| field_descriptor(field, index))
                    .collect::<Vec<_>>();
                let (label, description, group) = section_metadata(&name);
                Section {
                    empty: fields.is_empty(),
                    advanced: group == Group::Advanced,
                    key: name,
                    label,
                    description,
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
}

fn field_descriptor(field: &Field, index: usize) -> FieldDescriptor<'_> {
    let section = field.path.first().map(String::as_str).unwrap_or_default();
    let leaf = field.path.last().map(String::as_str).unwrap_or_default();
    let base_label = field_label(section, leaf);
    let label = if section == "routing" && field.path.len() > 2 {
        format!("{}: {base_label}", friendly_name(&field.path[1]))
    } else if matches!(section, "profiles" | "providers") && field.path.len() > 2 {
        format!("{}: {base_label}", field.path[1])
    } else {
        base_label
    };
    let group = if section == "routing"
        || matches!(leaf, "command" | "model" | "fallback")
        || section == "profiles" && leaf == "binary"
        || section == "policy" && leaf == "single_agent"
    {
        Group::Advanced
    } else {
        Group::Primary
    };
    FieldDescriptor {
        key: FieldKey::from(field),
        label,
        description: field_description(section, leaf),
        entry: (matches!(section, "providers" | "profiles" | "routing") && field.path.len() > 2)
            .then(|| field.path[1].as_str()),
        field,
        index,
        advanced: group == Group::Advanced,
        group,
        editable: true,
    }
}

fn section_metadata(name: &str) -> (String, String, Group) {
    let (label, description, group) = match name {
        "orchestrator" => (
            "Orchestrator",
            "Profile used to coordinate this conversation.",
            Group::Primary,
        ),
        "policy" => (
            "Policy",
            "Delivery and agent execution policy.",
            Group::Primary,
        ),
        "profiles" => (
            "Profiles",
            "Reusable provider, model, and launch settings.",
            Group::Primary,
        ),
        "providers" => (
            "Providers",
            "CLI binaries and provider launch overrides.",
            Group::Primary,
        ),
        "routing" => (
            "Routing",
            "Executor and independent reviewer profiles for each work kind.",
            Group::Advanced,
        ),
        "verification" => (
            "Project checks",
            "Commands antislop runs on finished code before its review.",
            Group::Primary,
        ),
        _ => {
            return (
                friendly_name(name),
                "Additional configuration settings.".into(),
                Group::Primary,
            );
        }
    };
    (label.into(), description.into(), group)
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
        ("profiles", "fallback") => "Fallback profiles".into(),
        ("routing", "executor") => "Executor profile".into(),
        ("routing", "reviewer") => "Reviewer profile".into(),
        ("verification", "commands") => "Check commands".into(),
        _ => friendly_name(leaf),
    }
}

fn field_description(section: &str, leaf: &str) -> String {
    let description = match (section, leaf) {
        ("orchestrator", "profile") => "Choose a configured profile or type a profile name.",
        ("policy", "local_commits") => {
            "On/Off for local delivery commits; Enter cycles the choice."
        }
        ("policy", "single_agent") => {
            "On/Off for sequential local agent roles; Enter cycles the choice."
        }
        ("providers", "binary") => "Executable used to launch this provider.",
        ("providers", "args") => "Default arguments passed to this provider.",
        ("providers", "command") => {
            "Optional complete command override; empty uses normal resolution."
        }
        ("profiles", "provider") => "Choose a provider; Enter cycles the available choices.",
        ("profiles", "binary") => "Optional executable override; empty uses the provider default.",
        ("profiles", "args") => "Additional arguments merged into the launch command.",
        ("profiles", "command") => {
            "Optional complete command override; empty uses normal resolution."
        }
        ("profiles", "model") => "Optional model override; Ctrl+O discovers provider models.",
        ("profiles", "fallback") => "Profiles to try in order; Enter edits the list.",
        ("profiles", "effort") => "Choose low, medium, high, or xhigh; Enter cycles the choices.",
        ("routing", "executor") => {
            "Choose the profile that executes this work, or type a profile name."
        }
        ("routing", "reviewer") => {
            "Choose the independent reviewing profile, or type a profile name."
        }
        ("verification", "commands") => {
            "Shell commands as a JSON array, run in order; empty runs nothing."
        }
        _ => "Edit this setting; the canonical TOML draft is preserved on save.",
    };
    description.into()
}

fn config_origin(path: &str, global: Option<&Path>, project: Option<&Path>) -> Origin {
    let path = Path::new(path);
    // A relative path has no stable project/global identity.  In particular,
    // do not canonicalize it against the process cwd: an existing relative
    // path can otherwise be mistaken for the active project's file.
    if !path.is_absolute() {
        return Origin::Unknown;
    }
    // Canonicalization must not turn a noncanonical absolute spelling into a
    // project or global origin.  Such a path is explicitly custom instead.
    if !is_canonical_absolute(path) {
        return Origin::Custom;
    }
    if global.is_some_and(|candidate| same_path(path, candidate)) {
        Origin::Global
    } else if project.is_some_and(|directory| {
        is_canonical_absolute(directory) && same_path(path, &directory.join("antislop.toml"))
    }) {
        Origin::Project
    } else {
        Origin::Custom
    }
}

fn same_path(left: &Path, right: &Path) -> bool {
    // Do not canonicalize or compare normalized components here: an absolute
    // spelling with dot segments or repeated separators must not become an
    // alias for a known project or global configuration file.
    is_canonical_absolute(left)
        && is_canonical_absolute(right)
        && left.as_os_str() == right.as_os_str()
}

fn is_canonical_absolute(path: &Path) -> bool {
    if !path.is_absolute()
        || path
            .components()
            .any(|component| matches!(component, Component::CurDir | Component::ParentDir))
    {
        return false;
    }
    // Components normalize away `.` and repeated separators.  Compare the
    // original OS spelling as well, since Path equality alone would hide those
    // noncanonical spellings.
    let normalized = path.components().collect::<std::path::PathBuf>();
    path.as_os_str() == normalized.as_os_str()
}

pub(super) fn friendly_name(name: &str) -> String {
    let friendly = name.replace('_', " ");
    let mut characters = friendly.chars();
    match characters.next() {
        Some(first) => first.to_uppercase().collect::<String>() + characters.as_str(),
        None => String::new(),
    }
}
