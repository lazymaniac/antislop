//! Safe, actionable diagnostics for TOML deserialization failures.

use crate::Error;

pub(super) fn toml_error(source: &str, error: toml::de::Error) -> Error {
    let location = toml_location(source, &error);
    let risk_path = error
        .span()
        .and_then(|span| review_risks_path(source, span.start));
    // Never include TOML's source excerpt or invalid configuration values.
    let (reason, fix) = toml_diagnostic(error.message(), risk_path.as_deref());
    let context = risk_path
        .map(|path| format!("review risk catalog {path}: "))
        .unwrap_or_default();
    Error::Invalid(format!(
        "invalid TOML configuration{location}: {context}{reason}; to fix: {fix}"
    ))
}

/// Best-effort source path for a TOML error. Serde's error span gives the
/// precise line/column; the surrounding table supplies a stable, actionable
/// `review_risks` path without echoing the offending value.
fn review_risks_path(source: &str, offset: usize) -> Option<String> {
    let offset = offset.min(source.len());
    // `toml_edit::Document` retains source spans, unlike `DocumentMut`.
    // Walking the parsed document avoids having to reproduce TOML's lexical
    // rules for comments, quoted keys, dotted keys and inline tables.
    if let Ok(document) = source.parse::<toml_edit::Document<String>>() {
        let mut candidates = Vec::new();
        walk_table(
            document.as_table(),
            &mut Vec::new(),
            offset,
            &mut candidates,
        );
        return candidates
            .iter()
            .max_by_key(|path| path.len())
            .and_then(|path| catalog_path(path));
    }
    review_risks_path_fallback(source, offset)
}

#[derive(Clone)]
enum PathPart {
    Key(String),
    Index(usize),
}

fn walk_table(
    table: &dyn toml_edit::TableLike,
    path: &mut Vec<PathPart>,
    offset: usize,
    candidates: &mut Vec<Vec<PathPart>>,
) {
    for (name, _) in table.iter() {
        let Some((key, item)) = table.get_key_value(name) else {
            continue;
        };
        path.push(PathPart::Key(key.get().to_owned()));
        walk_item(item, key.span(), path, offset, candidates);
        path.pop();
    }
}

fn walk_item(
    item: &toml_edit::Item,
    key_span: Option<std::ops::Range<usize>>,
    path: &mut Vec<PathPart>,
    offset: usize,
    candidates: &mut Vec<Vec<PathPart>>,
) {
    match item {
        toml_edit::Item::Value(value) => {
            walk_value(value, key_span, path, offset, candidates);
        }
        toml_edit::Item::Table(table) => {
            record_path(path, item.span(), key_span, offset, candidates);
            walk_table(table, path, offset, candidates);
        }
        toml_edit::Item::ArrayOfTables(tables) => {
            record_path(path, item.span(), key_span.clone(), offset, candidates);
            for (index, table) in tables.iter().enumerate() {
                path.push(PathPart::Index(index));
                record_path(
                    path,
                    table.span(),
                    (index == 0).then_some(key_span.clone()).flatten(),
                    offset,
                    candidates,
                );
                walk_table(table, path, offset, candidates);
                path.pop();
            }
        }
        toml_edit::Item::None => {}
    }
}

fn walk_value(
    value: &toml_edit::Value,
    key_span: Option<std::ops::Range<usize>>,
    path: &mut Vec<PathPart>,
    offset: usize,
    candidates: &mut Vec<Vec<PathPart>>,
) {
    record_path(path, value.span(), key_span, offset, candidates);
    if let Some(array) = value.as_array() {
        for (index, child) in array.iter().enumerate() {
            path.push(PathPart::Index(index));
            walk_value(child, None, path, offset, candidates);
            path.pop();
        }
    } else if let Some(table) = value.as_inline_table() {
        walk_table(table, path, offset, candidates);
    }
}

fn record_path(
    path: &[PathPart],
    value_span: Option<std::ops::Range<usize>>,
    key_span: Option<std::ops::Range<usize>>,
    offset: usize,
    candidates: &mut Vec<Vec<PathPart>>,
) {
    if !matches!(path.first(), Some(PathPart::Key(key)) if key == "review_risks")
        || !(span_contains(value_span, offset) || span_contains(key_span, offset))
    {
        return;
    }
    candidates.push(path.to_vec());
}

fn span_contains(span: Option<std::ops::Range<usize>>, offset: usize) -> bool {
    span.is_some_and(|span| {
        span.start <= offset
            && (offset < span.end || (span.start == span.end && offset == span.start))
    })
}

fn catalog_path(path: &[PathPart]) -> Option<String> {
    let Some(PathPart::Key(root)) = path.first() else {
        return None;
    };
    if root != "review_risks" {
        return None;
    }
    let Some(PathPart::Key(kind)) = path.get(1) else {
        return Some("review_risks".into());
    };
    if !safe_kind_token(kind) {
        return Some("review_risks".into());
    }
    let mut result = format!("review_risks.{kind}");
    if let Some(PathPart::Index(index)) = path.get(2) {
        result.push_str(&format!("[{index}]"));
    }
    Some(result)
}

fn review_risks_path_fallback(source: &str, offset: usize) -> Option<String> {
    let mut current = None;
    let mut root_keys = false;
    let mut array_indexes = std::collections::BTreeMap::<String, usize>::new();
    let mut line_start = 0;
    for line in source.split_inclusive('\n') {
        if line_start > offset {
            break;
        }
        let trimmed = strip_trailing_comment(line.trim());
        if trimmed.starts_with('[') {
            current = review_risks_header(trimmed, &mut array_indexes);
            root_keys = current.as_deref() == Some("review_risks");
        } else if let Some((key, _)) = trimmed.split_once('=')
            && !key.trim().is_empty()
            && (root_keys || key.trim().starts_with("review_risks."))
        {
            let key = key.trim().trim_matches('"').trim_matches('\'');
            let kind = key.rsplit('.').next().unwrap_or(key);
            current = Some(if safe_kind_token(kind) {
                format!("review_risks.{kind}")
            } else {
                "review_risks".into()
            });
        }
        line_start += line.len();
    }
    current
}

fn strip_trailing_comment(text: &str) -> &str {
    // Table headers contain no string values, so a `#` begins a comment.
    text.split_once('#')
        .map_or(text, |(head, _)| head.trim_end())
}

fn review_risks_header(
    header: &str,
    array_indexes: &mut std::collections::BTreeMap<String, usize>,
) -> Option<String> {
    // Tolerate a missing closing bracket: the preceding line is still the
    // most useful catalog location for a syntax error on a later line.
    let (inner, array) = if let Some(inner) = header.strip_prefix("[[") {
        (inner.strip_suffix("]]").unwrap_or(inner), true)
    } else {
        (
            header
                .strip_prefix('[')?
                .strip_suffix(']')
                .unwrap_or(header.strip_prefix('[').unwrap_or(header)),
            false,
        )
    };
    let inner = inner.trim();
    if inner == "review_risks" {
        return Some("review_risks".into());
    }
    let kind = inner.strip_prefix("review_risks.")?.trim();
    if kind.is_empty() || kind.contains('.') {
        return None;
    }
    let kind = kind.trim_matches('"').trim_matches('\'');
    if !safe_kind_token(kind) {
        return Some("review_risks".into());
    }
    if array {
        let index = array_indexes.entry(kind.to_owned()).or_default();
        let current = *index;
        *index += 1;
        Some(format!("review_risks.{kind}[{current}]"))
    } else {
        Some(format!("review_risks.{kind}"))
    }
}

/// Whether a catalog path is inside the list of a kind there is, so that an
/// unknown word in it is a value of an entry.
fn of_known_kind(path: &str) -> bool {
    let kind = path.strip_prefix("review_risks.").unwrap_or(path);
    is_work_kind(kind.split('[').next().unwrap_or(kind))
}

fn is_work_kind(kind: &str) -> bool {
    serde_json::from_value::<super::WorkKind>(serde_json::Value::String(kind.to_owned())).is_ok()
}

fn safe_kind_token(kind: &str) -> bool {
    is_work_kind(kind)
        || matches!(
            kind,
            "context"
                | "refactoring"
                | "static_analysis"
                | "security"
                | "performance"
                | "integration"
        )
}

fn toml_location(source: &str, error: &toml::de::Error) -> String {
    error
        .span()
        .map(|span| {
            let mut offset = span.start.min(source.len());
            while !source.is_char_boundary(offset) {
                offset -= 1;
            }
            let prefix = &source[..offset];
            let line = prefix.bytes().filter(|byte| *byte == b'\n').count() + 1;
            let column = prefix.rsplit('\n').next().unwrap_or("").chars().count() + 1;
            format!(" at line {line}, column {column}")
        })
        .unwrap_or_default()
}

fn toml_diagnostic(message: &str, risk_path: Option<&str>) -> (String, &'static str) {
    if let Some(path) = risk_path
        && message.starts_with("unknown variant ")
    {
        if of_known_kind(path) {
            return unsupported_variant(message);
        }
        return (
            "unknown review risk work kind".into(),
            "replace the kind with a supported snake_case WorkKind such as ui_design, or remove the override",
        );
    }
    if message.starts_with("unknown field `required_gates`")
        || message.starts_with("unknown field `local_options`")
    {
        (
            "retired policy setting".into(),
            "remove policy.required_gates and policy.local_options, then set schema_version = 6; the selected rigor defines gates and options",
        )
    } else if [
        "unknown variant `context`",
        "unknown variant `refactoring`",
        "unknown variant `static_analysis`",
        "unknown variant `security`",
        "unknown variant `performance`",
        "unknown variant `integration`",
    ]
    .iter()
    .any(|prefix| message.starts_with(prefix))
    {
        (
            "retired routing work kind".into(),
            "merge routing.refactoring and routing.static_analysis into routing.code_quality, merge routing.security and routing.performance into routing.security_performance, remove routing.integration, then set schema_version = 6",
        )
    } else if message.starts_with("unknown field ") {
        (
            message.to_owned(),
            "remove the unknown field or use one of the listed fields",
        )
    } else if message.starts_with("missing field ") {
        (message.to_owned(), "add the required field to this table")
    } else if message.starts_with("unknown variant ") {
        unsupported_variant(message)
    } else if let Some((_, expected)) = message.split_once(", expected ") {
        expected_type(expected)
    } else if message.starts_with("duplicate ") {
        (
            "duplicate configuration key or table".to_owned(),
            "remove or merge the duplicate definition",
        )
    } else {
        syntax_diagnostic(message)
    }
}

fn unsupported_variant(message: &str) -> (String, &'static str) {
    let expectation = message.rsplit_once(", expected ").map_or_else(
        || "check the allowed values".to_owned(),
        |(_, expected)| format!("expected {expected}"),
    );
    (
        format!("unsupported value; {expectation}"),
        "replace the value with one of the allowed values",
    )
}

fn expected_type(expected: &str) -> (String, &'static str) {
    (
        format!("incorrect value or type; expected {expected}"),
        "use the expected TOML type or value",
    )
}

fn syntax_diagnostic(message: &str) -> (String, &'static str) {
    let mut quoted = false;
    let mut reason = String::new();
    for character in message.chars() {
        if character == '`' {
            quoted = !quoted;
            if quoted {
                reason.push_str("<token>");
            }
        } else if !quoted && !character.is_control() {
            reason.push(character);
        }
    }
    (
        format!("invalid TOML syntax: {reason}"),
        "check quotes, brackets, separators and key/value assignments at this location",
    )
}
