//! The history block of a session that has no earlier context.
use super::prompt_helpers::format_message;
use crate::lean::agent_tools::turn_inputs::{ReadFor, TurnInputs};
use crate::lean::prompts;
use crate::lean::*;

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
            || self
                .scope
                .is_some_and(|scope| self.in_scope(scope, message))
    }

    fn in_scope(&self, scope: &str, message: &Message) -> bool {
        let entry = format!(
            prompts::template!(SCOPE_MESSAGE),
            message.author, message.seq, message.text
        );
        scope.contains(&entry)
            || message.author == ORCHESTRATOR
                && message.text == self.requirements
                && scope.contains(self.requirements)
    }

    /// The draft each plan document renders: the longest, then latest, draft
    /// it holds, as a shorter one may be part of a longer one.
    fn drafts(&self, history: &[Message]) -> Vec<u64> {
        let drafted = |document: &str| {
            history
                .iter()
                .filter(|message| message.author == PLANNER_DRAFT)
                .filter(|message| renders(document, &message.text))
                .max_by_key(|message| (message.text.len(), message.seq))
                .map(|message| message.seq)
        };
        self.documents
            .iter()
            .filter_map(|(_, _, document)| drafted(document))
            .collect()
    }
}

/// Whether `draft` stands in `document` as whole paragraphs.
fn renders(document: &str, draft: &str) -> bool {
    format!("\n\n{document}\n\n").contains(&format!("\n\n{}\n\n", draft.trim()))
}

/// Appends what was asked and answered before, without what `shown` holds.
pub(super) fn append_history(
    history: &[Message],
    shown: &Shown<'_>,
    prompt: &mut String,
    inputs: &mut TurnInputs,
) {
    let drafts = shown.drafts(history);
    let entries = history
        .iter()
        .filter(|message| !drafts.contains(&message.seq) && !shown.shows(message))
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
