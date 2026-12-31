//! The manual, compiled into the program so that nobody has to look for it
//! elsewhere. The help of the app shows it page by page, and
//! `antislop help TOPIC` prints it.
//!
//! A topic is a Markdown file with a title, headings, paragraphs, lists and
//! indented samples.

use crate::lean::tui::theme::wrap;
use crate::{Error, Result};

pub struct Topic {
    /// What `antislop help` calls it.
    pub name: &'static str,
    text: &'static str,
}

/// A row of a topic that was laid out for a width.
#[derive(Debug, PartialEq, Eq)]
pub enum Row {
    Heading(String),
    Text(String),
    /// A line of a file, which keeps its form.
    Sample(String),
}

macro_rules! topics {
    ($($name:literal),+) => {
        &[$(Topic {
            name: $name,
            text: include_str!(concat!("guide/", $name, ".md")),
        }),+]
    };
}

/// In the order in which somebody new would read them.
pub const TOPICS: &[Topic] = topics![
    "start",
    "agents",
    "review",
    "fix",
    "security",
    "approvals",
    "settings",
    "checks",
    "fallback",
    "risks",
    "look"
];

/// Columns of a topic in a terminal without the app.
const PRINTED: usize = 80;
const SAMPLE: &str = "    ";

impl Topic {
    pub fn title(&self) -> &'static str {
        let first = self.text.lines().next().unwrap_or_default();
        first.trim_start_matches("# ")
    }

    /// The text below the title, wrapped to `width`.
    pub fn rows(&self, width: usize) -> Vec<Row> {
        let body = self.text.split_once("\n\n").map_or("", |(_, body)| body);
        let mut rows = Vec::new();
        for (index, block) in body.trim_end().split("\n\n").enumerate() {
            if index > 0 {
                rows.push(Row::Text(String::new()));
            }
            rows.extend(block_rows(block, width));
        }
        rows
    }
}

fn block_rows(block: &str, width: usize) -> Vec<Row> {
    let wrapped = |text: &str| {
        let rows = wrap(text, width).into_iter();
        rows.map(|row| row.trim_end().to_owned())
    };
    if let Some(heading) = block.strip_prefix("## ") {
        return wrapped(heading).map(Row::Heading).collect();
    }
    if block.starts_with(SAMPLE) {
        return block.lines().flat_map(wrapped).map(Row::Sample).collect();
    }
    // The file breaks its lines for whoever edits it.
    let mut parts: Vec<String> = Vec::new();
    for line in block.lines() {
        match parts.last_mut() {
            Some(part) if !line.starts_with("- ") => {
                part.push(' ');
                part.push_str(line.trim_start());
            }
            _ => parts.push(line.to_owned()),
        }
    }
    parts
        .iter()
        .flat_map(|part| wrapped(part))
        .map(Row::Text)
        .collect()
}

/// The names of all topics with their titles, one in each line.
pub fn contents() -> String {
    let entry = |topic: &Topic| format!("  {:<11}{}\n", topic.name, topic.title());
    TOPICS.iter().map(entry).collect()
}

/// The topic `name` as text for a terminal.
pub fn printed(name: &str) -> Result<String> {
    let topic = TOPICS.iter().find(|topic| topic.name == name);
    let topic = topic.ok_or_else(|| {
        let known = contents();
        Error::Invalid(format!("no help about {name:?}; there is:\n{known}"))
    })?;
    let mut text = format!("{}\n\n", topic.title().to_uppercase());
    for row in topic.rows(PRINTED) {
        let row = match row {
            Row::Heading(row) => row.to_uppercase(),
            Row::Text(row) | Row::Sample(row) => row,
        };
        text.push_str(&row);
        text.push('\n');
    }
    Ok(text)
}

#[cfg(test)]
mod tests;
