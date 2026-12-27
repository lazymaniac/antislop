//! The whole texts of one finding, read when it is opened.

use super::Finding;
use crate::lean::tui::sanitize::sanitize;
use serde::Deserialize;

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct FindingText {
    pub id: String,
    pub revision: u64,
    pub problem: String,
    pub evidence: String,
    pub suggestion: String,
    /// What became of its fix, in full.
    #[serde(default)]
    pub outcome_note: String,
}

impl FindingText {
    fn cleaned(mut self) -> Self {
        let texts = [
            &mut self.problem,
            &mut self.evidence,
            &mut self.suggestion,
            &mut self.outcome_note,
        ];
        for text in texts {
            *text = sanitize(text);
        }
        self
    }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Detail {
    /// Opened with Enter; below 90 columns it replaces the list.
    pub open: bool,
    /// Beside the list, the keys scroll the detail.
    pub focus: bool,
    pub scroll: usize,
    pub text: Option<FindingText>,
    /// The finding whose texts are asked for.
    asked: Option<String>,
    /// The finding whose texts could not be read, and why.
    pub failed: Option<(String, String)>,
}

impl Detail {
    /// The finding to read for the shown one; one request at a time.
    pub fn follow(&mut self, shown: &Finding) -> Option<String> {
        let held = self.text.as_ref();
        let current =
            held.is_some_and(|text| text.id == shown.id && text.revision >= shown.revision);
        let failed = self.failed.as_ref().is_some_and(|(id, _)| *id == shown.id);
        if self.asked.is_some() || current || failed {
            return None;
        }
        self.asked = Some(shown.id.clone());
        self.asked.clone()
    }

    pub fn answered(&mut self, id: String, result: Result<FindingText, String>) {
        self.asked = None;
        match result {
            Ok(text) => {
                self.text = Some(text.cleaned());
                self.failed = None;
            }
            Err(reason) => self.failed = Some((id, reason)),
        }
    }

    pub fn abandon(&mut self) {
        self.asked = None;
    }

    /// Whether the texts of the finding `id` were asked for here.
    pub fn asked_for(&self, id: &str) -> bool {
        self.asked.as_deref() == Some(id)
    }

    /// Another finding is shown.
    pub fn moved(&mut self) {
        self.scroll = 0;
        self.failed = None;
    }

    pub fn close(&mut self) {
        self.open = false;
        self.focus = false;
    }
}
