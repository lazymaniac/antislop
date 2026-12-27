//! The history block of a session that has no earlier context.
use super::prompt_helpers::format_message;
use crate::lean::agent_tools::turn_inputs::{ReadFor, TurnInputs};
use crate::lean::prompts;
use crate::lean::*;
use std::cmp::Reverse;
use std::collections::{HashMap, HashSet};

/// What the other sections of a prompt show of the history. Each is matched
/// as that message or document, never by its words turning up elsewhere.
#[derive(Default)]
pub(super) struct Shown<'a> {
    /// The scope section, which lists messages by number.
    pub scope: Option<&'a str>,
    /// The confirmed requirements, which the orchestrator also answered with.
    pub requirements: &'a str,
    /// The referenced plan documents.
    pub documents: &'a [(String, Vec<u64>, String)],
    /// The answer shown as the retained execution decision.
    pub decision: Option<&'a str>,
    /// The plan report shown as the recorded task results.
    pub report: Option<u64>,
}

impl Shown<'_> {
    fn shows(&self, message: &Message) -> bool {
        self.report == Some(message.seq)
            || message.author == "user" && self.decision == Some(message.text.as_str())
    }

    /// The messages the scope section shows: those it lists, and the answer
    /// that became the confirmed requirements it holds.
    fn scoped(&self, history: &[Message]) -> HashSet<u64> {
        let Some(scope) = self.scope else {
            return HashSet::new();
        };
        let listed = listed(scope, history);
        let confirmed = scope.contains(self.requirements);
        history
            .iter()
            .filter(|message| {
                listed.contains(&message.seq)
                    || confirmed
                        && message.author == ORCHESTRATOR
                        && message.text == self.requirements
            })
            .map(|message| message.seq)
            .collect()
    }

    /// The draft each plan document renders: the longest, then latest, draft
    /// it holds, as a shorter one may be part of a longer one.
    fn drafts(&self, history: &[Message]) -> Vec<u64> {
        let mut drafts = history
            .iter()
            .filter(|message| message.author == PLANNER_DRAFT)
            .collect::<Vec<_>>();
        drafts.sort_by_key(|draft| Reverse((draft.text.len(), draft.seq)));
        self.documents
            .iter()
            .filter_map(|(_, _, document)| {
                let padded = format!("\n\n{document}\n\n");
                let rendered = drafts.iter().find(|draft| renders(&padded, &draft.text));
                rendered.map(|draft| draft.seq)
            })
            .collect()
    }
}

/// The messages whose complete entry stands in `scope`. Message text may read
/// like an entry, so every line is looked up, those inside a found entry too.
fn listed(scope: &str, history: &[Message]) -> HashSet<u64> {
    let messages = history
        .iter()
        .map(|message| (entry_header(message), message))
        .collect::<HashMap<_, _>>();
    scope
        .match_indices('\n')
        .filter_map(|(start, _)| {
            let end = start + 1 + scope[start + 1..].find('\n')? + 1;
            let message = messages.get(&scope[start..end])?;
            let after = scope[end..].strip_prefix(&message.text)?;
            after.starts_with('\n').then_some(message.seq)
        })
        .collect()
}

/// What the scope entry of `message` begins with, up to its text. No author
/// has a line break, so this is one line between two breaks.
fn entry_header(message: &Message) -> String {
    let (author, seq) = (&message.author, message.seq);
    let mut header = format!(prompts::template!(SCOPE_MESSAGE), author, seq, "");
    // The entry of an empty text still ends in the line break after the text.
    header.pop();
    header
}

/// Whether `draft` stands as whole paragraphs in a document `padded` with a
/// blank line on either side.
fn renders(padded: &str, draft: &str) -> bool {
    padded.contains(&format!("\n\n{}\n\n", draft.trim()))
}

/// Appends what was asked and answered before, without what `shown` holds.
pub(super) fn append_history(
    history: &[Message],
    shown: &Shown<'_>,
    prompt: &mut String,
    inputs: &mut TurnInputs,
) {
    let drafts = shown.drafts(history);
    let scoped = shown.scoped(history);
    let entries = history
        .iter()
        .filter(|message| !drafts.contains(&message.seq) && !scoped.contains(&message.seq))
        .filter(|message| !shown.shows(message))
        .map(history_entry)
        .collect::<Vec<_>>()
        .join("\n\n");
    if !entries.is_empty() {
        let label = prompts::HANDLED_MESSAGES_LABEL;
        prompt.push_str("\n\n");
        prompt.push_str(&inputs.block(label, &entries, ReadFor::Reference));
    }
}

/// An entry of the history, which names the author of every message.
fn history_entry(message: &Message) -> String {
    let entry = format_message(message);
    if entry == message.text {
        format!(prompts::template!(AUTHORED_MESSAGE), message.author, entry)
    } else {
        entry
    }
}

#[cfg(test)]
#[path = "handled/tests.rs"]
mod tests;
