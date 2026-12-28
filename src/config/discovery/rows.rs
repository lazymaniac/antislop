//! Reads the models out of what a provider CLI prints when it is asked for
//! them. Every CLI mixes its rows with headings and messages for people, and
//! prints such a message instead of rows when it has no login. So only a line
//! with the exact shape of the rows of that CLI is a model.

use crate::config::ProviderKind;
use std::collections::HashSet;

/// Maximum length of one stdout line kept for parsing; longer lines are
/// drained and discarded, so a pathological line cannot grow memory.
const MAX_LINE_BYTES: usize = 16 * 1024;

/// Maximum distinct models retained from a listing; further candidates are
/// drained and discarded, keeping candidate storage bounded.
const MAX_MODELS: usize = 1024;

/// The models of one listing, taken from its output as it arrives. Storage
/// stays bounded: only distinct models and one line are kept.
pub(super) struct Rows {
    provider: ProviderKind,
    line: Vec<u8>,
    line_is_too_long: bool,
    /// Whether the heading above the rows of Pi was there.
    below_heading: bool,
    seen: HashSet<String>,
    /// The distinct models in the order of the listing.
    pub models: Vec<String>,
    /// The first line that is no model, such as why there is none.
    pub remark: Option<String>,
    /// Whether some output was not looked at.
    pub incomplete: bool,
}

impl Rows {
    pub fn new(provider: ProviderKind) -> Self {
        Self {
            provider,
            line: Vec::new(),
            line_is_too_long: false,
            below_heading: false,
            seen: HashSet::new(),
            models: Vec::new(),
            remark: None,
            incomplete: false,
        }
    }

    pub fn read(&mut self, output: &[u8]) {
        for &byte in output {
            if byte == b'\n' {
                self.end_line();
            } else if self.line.len() >= MAX_LINE_BYTES {
                self.line_is_too_long = true;
            } else {
                self.line.push(byte);
            }
        }
    }

    /// Takes the line at hand; the last one may have no line end.
    pub fn end_line(&mut self) {
        let line = std::mem::take(&mut self.line);
        if std::mem::take(&mut self.line_is_too_long) {
            self.incomplete = true;
            return;
        }
        let line = String::from_utf8_lossy(&line);
        let line = line.trim_end();
        match self.model(line) {
            Some(model) => self.keep(model),
            None if self.remark.is_none() && !line.is_empty() => self.remark = Some(line.into()),
            None => {}
        }
    }

    fn keep(&mut self, model: String) {
        if self.seen.contains(&model) {
            return;
        }
        if self.models.len() >= MAX_MODELS {
            self.incomplete = true;
            return;
        }
        self.seen.insert(model.clone());
        self.models.push(model);
    }

    fn model(&mut self, line: &str) -> Option<String> {
        match self.provider {
            ProviderKind::Gemini => named_in_brackets(line),
            ProviderKind::Pi => self.below_the_heading(line),
            ProviderKind::Opencode => (line.contains('/') && is_id(line)).then(|| line.into()),
            _ => first_column(line),
        }
    }

    /// `provider  model  context …` is the heading of a table with one model
    /// per row.
    fn below_the_heading(&mut self, line: &str) -> Option<String> {
        let mut words = line.split_whitespace();
        let (owner, model) = (words.next()?, words.next()?);
        if (owner, model) == ("provider", "model") {
            self.below_heading = true;
            return None;
        }
        let is_row = self.below_heading && is_id(owner) && is_id(model);
        is_row.then(|| format!("{owner}/{model}"))
    }
}

/// `id (name)`; an indented line describes the model above it.
fn named_in_brackets(line: &str) -> Option<String> {
    let (id, name) = line.split_once(" (")?;
    (name.ends_with(')') && is_id(id)).then(|| id.into())
}

/// The id alone, or before a tab or a wider gap; prose has single spaces.
fn first_column(line: &str) -> Option<String> {
    let id = line.split_whitespace().next()?;
    let rest = line.strip_prefix(id)?;
    let is_column = rest.is_empty() || rest.starts_with('\t') || rest.starts_with("  ");
    (is_column && is_id(id)).then(|| id.into())
}

fn is_id(text: &str) -> bool {
    let allowed = |letter: char| letter.is_ascii_alphanumeric() || "-_./:@+[]".contains(letter);
    text.starts_with(|letter: char| letter.is_ascii_alphanumeric())
        && text.ends_with(|letter: char| letter.is_ascii_alphanumeric() || letter == ']')
        && text.chars().all(allowed)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn listed(provider: ProviderKind, output: &str) -> Rows {
        let mut rows = Rows::new(provider);
        rows.read(output.as_bytes());
        rows.end_line();
        rows
    }

    #[test]
    fn a_message_instead_of_a_listing_is_no_model() {
        let messages = [
            (
                ProviderKind::Pi,
                "No models available. Use /login to log in.",
            ),
            (ProviderKind::Agy, "Please log in with `agy login` first."),
            (
                ProviderKind::Opencode,
                "No providers configured (see opencode.ai/docs)",
            ),
            (
                ProviderKind::Gemini,
                "Not logged in (run gemini once to log in)",
            ),
        ];
        for (provider, message) in messages {
            let rows = listed(provider, message);
            assert!(rows.models.is_empty(), "{provider:?}: {:?}", rows.models);
            assert_eq!(rows.remark.as_deref(), Some(message));
            assert!(!rows.incomplete);
        }
    }

    #[test]
    fn output_that_is_not_kept_makes_the_listing_incomplete() {
        let many = |count: usize| -> String {
            let models = (0..count).map(|number| format!("some/model-{number}\n"));
            models.collect()
        };
        let whole = listed(ProviderKind::Opencode, &many(MAX_MODELS));
        assert_eq!((whole.models.len(), whole.incomplete), (MAX_MODELS, false));
        let capped = listed(ProviderKind::Opencode, &many(MAX_MODELS + 1));
        assert_eq!((capped.models.len(), capped.incomplete), (MAX_MODELS, true));

        // The line would be a model if it were not cut off.
        let long = format!("some/{}\nsome/short", "x".repeat(MAX_LINE_BYTES));
        let rows = listed(ProviderKind::Opencode, &long);
        assert_eq!(rows.models, ["some/short"]);
        assert!(rows.incomplete);
    }
}
