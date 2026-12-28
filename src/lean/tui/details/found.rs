//! The findings of a code review's agent, as its details list them.

use crate::lean::tui::review::Finding;
use crate::lean::tui::sanitize::sanitize_line;
use serde::Deserialize;
use std::mem;

/// A finding with its problem, which says what was found.
#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct AgentFinding {
    #[serde(flatten)]
    pub finding: Finding,
    #[serde(default)]
    pub problem: String,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Found {
    /// `None` until the daemon has answered.
    pub rows: Option<Vec<AgentFinding>>,
    /// Why the last request was not answered with findings.
    pub failed: Option<String>,
    /// The selected finding.
    pub at: usize,
    /// A request is out.
    asking: bool,
    /// Asked for again while it was out.
    again: bool,
}

impl Found {
    /// Whether to send a request now; one that is out is followed by another.
    pub fn ask(&mut self) -> bool {
        self.again = self.asking;
        !mem::replace(&mut self.asking, true)
    }

    /// Takes in an answer; true when the request has to be sent again. The
    /// selection stays on its finding.
    pub fn answered(&mut self, result: Result<Vec<AgentFinding>, String>) -> bool {
        self.asking = false;
        match result {
            Ok(rows) => {
                let selected = self.selected().map(str::to_owned);
                let rows: Vec<_> = rows.into_iter().map(cleaned).collect();
                let kept = |row: &AgentFinding| Some(&row.finding.id) == selected.as_ref();
                self.at = rows.iter().position(kept).unwrap_or_default();
                self.rows = Some(rows);
                self.failed = None;
            }
            Err(reason) => self.failed = Some(sanitize_line(&reason)),
        }
        mem::take(&mut self.again)
    }

    pub fn step(&mut self, down: bool) {
        let last = self.count().saturating_sub(1);
        self.at = match down {
            true => (self.at + 1).min(last),
            false => self.at.saturating_sub(1),
        };
    }

    pub fn count(&self) -> usize {
        self.rows.as_ref().map_or(0, Vec::len)
    }

    /// The id of the selected finding.
    pub fn selected(&self) -> Option<&str> {
        let row = self.rows.as_ref()?.get(self.at)?;
        Some(&row.finding.id)
    }
}

fn cleaned(row: AgentFinding) -> AgentFinding {
    AgentFinding {
        problem: sanitize_line(&row.problem),
        finding: row.finding.cleaned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn row(id: &str) -> AgentFinding {
        serde_json::from_value(json!({
            "id": id, "number": 1, "check": "R053", "origin": "judged", "severity": "high",
            "state": "open", "path": "a.rs", "line": 4, "marked": false, "outcome": null,
            "revision": 1, "problem": "It loses\nthe last row."
        }))
        .unwrap()
    }

    #[test]
    fn a_request_made_while_one_is_out_follows_it() {
        let mut found = Found::default();
        assert!(found.ask());
        assert!(!found.ask());
        assert!(found.answered(Ok(Vec::new())));
        assert!(found.ask());
        assert!(!found.answered(Err("gone".into())));
        assert_eq!(found.failed.as_deref(), Some("gone"));
    }

    #[test]
    fn the_selection_stays_on_its_finding() {
        let mut found = Found::default();
        found.answered(Ok(vec![row("a"), row("b")]));
        found.step(true);
        found.step(true);
        assert_eq!(found.selected(), Some("b"));
        found.answered(Ok(vec![row("new"), row("a"), row("b")]));
        assert_eq!((found.at, found.selected()), (2, Some("b")));
        assert_eq!(found.rows.unwrap()[2].problem, "It loses the last row.");
    }
}
