//! What the author and the reviewer of a change read about its size.

use super::{Effect, Place, Report, Rule, Unmeasured};
use crate::lean::prompts;
use crate::{Result, invalid};
use serde::Deserialize;
use serde_json::Value;

/// A place the author keeps over a limit, and why.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(in crate::lean) struct Exception {
    place: String,
    reason: String,
}

impl Exception {
    pub(in crate::lean) fn list(value: &Value) -> Result<Vec<Self>> {
        if value.is_null() {
            return Ok(Vec::new());
        }
        let exceptions: Vec<Self> = serde_json::from_value(value.clone())
            .map_err(|error| invalid(format!("size_exceptions: {error}")))?;
        let unexplained = exceptions
            .iter()
            .find(|entry| entry.reason.trim().is_empty());
        match unexplained {
            Some(entry) => Err(invalid(format!(
                "size_exceptions: {} needs a reason",
                entry.place
            ))),
            None => Ok(exceptions),
        }
    }
}

impl Rule {
    pub fn name(self) -> &'static str {
        match self {
            Self::FunctionLines => "function_lines",
            Self::FileLines => "file_lines",
            Self::Nesting => "nesting",
            Self::Parameters => "parameters",
            Self::Branches => "branches",
            Self::TrailingSpaces => "trailing_spaces",
        }
    }
}

impl Place {
    /// Names the place in an exception; a line number would move with edits.
    fn key(&self) -> String {
        let function = self.function.as_deref().map(|name| format!(":{name}"));
        let function = function.unwrap_or_default();
        format!("{}{function}:{}", self.path, self.rule.name())
    }

    pub(in crate::lean) fn describe(&self) -> String {
        let measured = self.against_limit();
        format!("- `{}` (line {}): {measured}", self.key(), self.line)
    }

    /// The value against its limit, and what it was before the change.
    pub(in crate::lean) fn against_limit(&self) -> String {
        let (value, limit) = (self.value, self.limit);
        let measured = match self.rule {
            Rule::FunctionLines | Rule::FileLines => {
                format!("{value} lines of code, at most {limit}")
            }
            Rule::Nesting => format!("nesting {value}, at most {limit}"),
            Rule::Parameters => format!("{value} parameters, at most {limit}"),
            Rule::Branches => format!("{value} branches, at most {limit}"),
            Rule::TrailingSpaces => "spaces or tabs at the end of the line".to_owned(),
        };
        let base = self.base.map(|base| format!(", {base} before the change"));
        let base = base.unwrap_or_default();
        format!("{measured}{base}")
    }
}

/// Tells the author what to fix, unless every place has an exception.
pub(in crate::lean) fn refusal(report: &Report, exceptions: &[Exception]) -> Option<String> {
    let excused = |place: &&Place| exceptions.iter().any(|entry| entry.place == place.key());
    let open: Vec<String> = to_fix(report)
        .filter(|place| !excused(place))
        .map(Place::describe)
        .collect();
    (!open.is_empty()).then(|| {
        format!(
            prompts::template!(SIZE_REFUSAL),
            count = open.len(),
            places = open.join("\n"),
            unknown = unknown(report, exceptions)
        )
    })
}

fn unknown(report: &Report, exceptions: &[Exception]) -> String {
    let known = |entry: &&Exception| to_fix(report).any(|place| place.key() == entry.place);
    let names = exceptions.iter().filter(|entry| !known(entry));
    let names: Vec<&str> = names.map(|entry| entry.place.as_str()).collect();
    if names.is_empty() {
        return String::new();
    }
    format!(
        prompts::template!(SIZE_UNKNOWN_EXCEPTIONS),
        names = names.join(", ")
    )
}

/// Adds the exceptions still needed to the report the reviewer reads.
pub(in crate::lean) fn with_exceptions(
    text: &str,
    report: &Report,
    exceptions: &[Exception],
) -> String {
    let needed = |entry: &&Exception| to_fix(report).any(|place| place.key() == entry.place);
    let lines: Vec<String> = exceptions
        .iter()
        .filter(needed)
        .map(|entry| format!("- `{}`: {}", entry.place, entry.reason.trim()))
        .collect();
    if lines.is_empty() {
        return text.to_owned();
    }
    let label = prompts::SIZE_EXCEPTIONS_LABEL;
    format!("{text}\n\n{label}:\n{}", lines.join("\n"))
}

/// The measurement as the reviewer of the change reads it.
pub(in crate::lean) fn note(report: &Report) -> String {
    let over: Vec<String> = to_fix(report).map(Place::describe).collect();
    let mut note = if over.is_empty() {
        prompts::SIZE_WITHIN_LIMITS.to_owned()
    } else {
        format!(
            prompts::template!(SIZE_OVER_LIMITS),
            places = over.join("\n")
        )
    };
    let other = report.places.len() - over.len();
    if other > 0 {
        note += &format!(prompts::template!(SIZE_OTHER_PLACES), count = other);
    }
    note += &unmeasured_text(report.unmeasured.iter()).unwrap_or_default();
    note
}

/// The files that the reader has to measure itself, if there is any.
pub(in crate::lean) fn unmeasured_text<'a>(
    files: impl Iterator<Item = &'a Unmeasured>,
) -> Option<String> {
    let unread: Vec<String> = files
        .map(|file| format!("- {}: {}", file.path, file.reason))
        .collect();
    (!unread.is_empty()).then(|| {
        format!(
            prompts::template!(SIZE_UNMEASURED),
            files = unread.join("\n")
        )
    })
}

fn to_fix(report: &Report) -> impl Iterator<Item = &Place> {
    let places = report.places.iter();
    places.filter(|place| place.effect == Effect::Fix)
}
