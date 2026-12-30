use super::model::toml_value;
use super::*;
use crate::config::RoleRouting;
use toml_edit::{Array, RawString};
impl ConfigEditor {
    pub fn source(&mut self) -> Option<String> {
        if self.conflict {
            // The state boundary combines newer reload errors into `status`
            // and then calls `source`; preserve that raw status while adding
            // the explicit reload guidance.
            self.status = conflict_status(self);
            return None;
        }
        let value = self.parse_draft()?;
        if !self.validate_draft(value) {
            return None;
        }
        match self.emit_draft() {
            Ok(source) => Some(source),
            Err((path, error)) => {
                if let Some(index) = self.fields.iter().position(|field| field.path == path) {
                    self.fields[index].error = Some(error.clone());
                    self.selected = index;
                    self.selected_section = None;
                }
                self.status = error;
                None
            }
        }
    }

    /// Patch the loaded document so unrelated TOML comments and formatting survive.
    fn emit_draft(&self) -> Result<String, (Vec<String>, String)> {
        let mut doc = self
            .base_source
            .parse::<toml_edit::DocumentMut>()
            .map_err(|error| (vec![], error.to_string()))?;
        self.remove_missing_entries(&mut doc);
        for field in &self.fields {
            self.patch_field(&mut doc, field)?;
        }
        Ok(doc.to_string())
    }

    fn remove_missing_entries(&self, doc: &mut toml_edit::DocumentMut) {
        for section in ["profiles", "providers", "routing"] {
            if let Some(entries) = doc
                .get_mut(section)
                .and_then(|item| item.as_table_like_mut())
            {
                let removed: Vec<String> = entries
                    .iter()
                    .map(|(name, _)| name.to_owned())
                    .filter(|name| {
                        !self
                            .fields
                            .iter()
                            .any(|field| field.belongs_to_entry(section, name))
                    })
                    .collect();
                for name in removed {
                    entries.remove(&name);
                }
            }
        }
    }

    fn patch_field(
        &self,
        doc: &mut toml_edit::DocumentMut,
        field: &Field,
    ) -> Result<(), (Vec<String>, String)> {
        if self.baseline.get(&field.path) == Some(&field.input.text) {
            return Ok(());
        }
        let value = field.value().map_err(|error| (field.path.clone(), error))?;
        let cursor = locate_field(doc.as_item_mut(), &field.path);
        write_field(cursor, field.path.last().unwrap(), value)
            .map_err(|error| (field.path.clone(), error))?;
        Ok(())
    }
}

/// `source` with the profiles of `wanted` where they differ from `saved`.
pub(in crate::lean::tui) fn with_routing(
    source: &str,
    saved: &BTreeMap<WorkKind, RoleRouting>,
    wanted: &BTreeMap<WorkKind, RoleRouting>,
) -> Result<String, String> {
    let mut doc = source
        .parse::<toml_edit::DocumentMut>()
        .map_err(|error| error.to_string())?;
    for kind in WorkKind::ALL {
        let [old, new] = [saved, wanted].map(|routes| routes.get(&kind).cloned());
        if old == new {
            continue;
        }
        let name = crate::lean::tasks::work_kind_name(kind);
        let Some(new) = new else {
            doc["routing"].as_table_like_mut().map(|it| it.remove(name));
            continue;
        };
        for (role, profile) in [("executor", new.executor), ("reviewer", new.reviewer)] {
            let path = ["routing", name, role].map(str::to_owned);
            let table = locate_field(doc.as_item_mut(), &path);
            write_field(table, role, profile.map_or(Value::Null, Value::String))?;
        }
    }
    Ok(doc.to_string())
}

fn locate_field<'a>(
    mut cursor: &'a mut toml_edit::Item,
    path: &[String],
) -> &'a mut toml_edit::Item {
    for component in &path[..path.len().saturating_sub(1)] {
        if cursor.get(component).is_none() {
            let mut table = toml_edit::Table::new();
            // No `[routing]` line above the first `[routing.<kind>]`.
            table.set_implicit(true);
            cursor[component] = toml_edit::Item::Table(table);
        }
        cursor = &mut cursor[component];
    }
    cursor
}

fn write_field(cursor: &mut toml_edit::Item, key: &str, value: Value) -> Result<(), String> {
    if value.is_null() {
        if let Some(table) = cursor.as_table_like_mut() {
            table.remove(key);
        }
        return Ok(());
    }
    let mut replacement = toml_value(&value)?;
    if let Some(existing) = cursor.get(key).and_then(|item| item.as_value()) {
        *replacement.decor_mut() = existing.decor().clone();
        if key == "fallback"
            && let Some(old) = existing.as_array()
            && let Some(new) = replacement.as_array_mut()
        {
            keep_entry_comments(old, new);
        }
    }
    cursor[key] = toml_edit::Item::Value(replacement);
    Ok(())
}

fn keep_entry_comments(old: &Array, new: &mut Array) {
    fn text(raw: Option<&RawString>) -> &str {
        raw.and_then(RawString::as_str).unwrap_or_default()
    }
    fn split_at_line_end(gap: &str) -> (&str, &str) {
        gap.split_once('\n').unwrap_or(("", gap))
    }
    let suffixes = old.iter().map(|value| text(value.decor().suffix()));
    let prefixes = old.iter().map(|value| text(value.decor().prefix()));
    let gaps: Vec<String> = [""]
        .into_iter()
        .chain(suffixes)
        .zip(prefixes.chain([text(Some(old.trailing()))]))
        .map(|(before_comma, after_comma)| format!("{before_comma}{after_comma}"))
        .collect();
    if !gaps.iter().any(|gap| gap.contains('#')) {
        return;
    }
    let opening = split_at_line_end(&gaps[0]).0;
    let closing = split_at_line_end(&gaps[old.len()]).1;
    let comments_by_name: BTreeMap<&str, (&str, &str)> = old
        .iter()
        .zip(gaps.windows(2))
        .filter_map(|(value, pair)| {
            let above = split_at_line_end(&pair[0]).1;
            let beside = split_at_line_end(&pair[1]).0;
            Some((value.as_str()?, (above, beside)))
        })
        .collect();
    let indent = gaps
        .iter()
        .find_map(|gap| gap.rsplit_once('\n'))
        .map_or("", |(_, indent)| indent);
    let mut ending = opening;
    for value in new.iter_mut() {
        let (above, beside) = value
            .as_str()
            .and_then(|name| comments_by_name.get(name))
            .copied()
            .unwrap_or_default();
        let comment_lines = &above[..above.rfind('\n').map_or(0, |at| at + 1)];
        value
            .decor_mut()
            .set_prefix(format!("{ending}\n{comment_lines}{indent}"));
        ending = beside;
    }
    new.set_trailing(format!("{ending}\n{closing}"));
    new.set_trailing_comma(!new.is_empty());
}
