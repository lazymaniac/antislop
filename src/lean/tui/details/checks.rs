use super::*;
use std::collections::HashMap;

/// One check of a reviewer as the Checks tab shows it.
#[derive(Debug, Clone, PartialEq)]
pub struct CheckRow {
    pub id: String,
    pub kind: &'static str,
    pub text: String,
    pub mark: &'static str,
    pub style: Style,
    /// `pending`, `checking`, `settled` or `unaccounted`.
    pub state: &'static str,
    pub status: Option<String>,
    pub note: Option<String>,
}

pub fn check_rows(stored: &Value) -> Vec<CheckRow> {
    // The review of a plan has checks and no task.
    let spec = serde_json::from_value::<TaskContract>(stored["spec"].clone()).ok();
    let live = stored["checks"].as_array().filter(|rows| !rows.is_empty());
    let verdict = !stored["verdict"].is_null();
    // Index the live rows once by check id, keeping the first row for a
    // duplicate id, so each obligation below is an O(1) lookup instead of
    // rescanning the whole live list. A verdict supersedes live rows, so
    // no index is built then.
    let live_index: Option<HashMap<&str, &Value>> = if verdict {
        None
    } else {
        live.map(|rows| {
            let mut index = HashMap::with_capacity(rows.len());
            for row in rows {
                if let Some(id) = row["id"].as_str() {
                    index.entry(id).or_insert(row);
                }
            }
            index
        })
    };
    let goal = spec.as_ref().map(|spec| {
        super::super::view::task_goal(
            crate::lean::tasks::work_kind_name(spec.kind),
            &spec.title,
            &spec.goal,
            spec.summary.as_deref(),
        )
    });
    // Render from the daemon-provided projection when present, in its
    // order and with its exact rendered text (pinned/legacy/unreviewed
    // selection already resolved server-side). Only a response with no
    // projection at all (old-format fixtures) falls back to the local
    // shipped-default composition; a present but malformed projection
    // shows nothing rather than rebuilding against local defaults.
    let projected: Option<Vec<(String, String)>> = match stored.get("obligations") {
        Some(entries) => match entries.as_array() {
            Some(entries) => {
                let mut pairs = Vec::with_capacity(entries.len());
                for entry in entries {
                    match (entry["id"].as_str(), entry["text"].as_str()) {
                        (Some(id), Some(text)) => pairs.push((id.to_owned(), text.to_owned())),
                        _ => return Vec::new(),
                    }
                }
                Some(pairs)
            }
            None => return Vec::new(),
        },
        None => None,
    };
    let pairs = match (projected, &spec) {
        (Some(pairs), _) => pairs,
        // Legacy fixture fallback: explicitly named shipped defaults.
        (None, Some(spec)) => crate::lean::tasks::review_obligations(
            spec,
            &crate::lean::risks::default_for_task(spec),
        ),
        (None, None) => return Vec::new(),
    };
    pairs
        .into_iter()
        .map(|(id, text)| {
            let text = match &goal {
                Some(goal) if id == crate::lean::tasks::GOAL_CHECK => {
                    format!("The goal is met: {goal}")
                }
                _ => text,
            };
            make_check_row(id, text, stored, live_index.as_ref(), verdict)
        })
        .collect()
}

fn make_check_row(
    id: String,
    text: String,
    stored: &Value,
    live: Option<&HashMap<&str, &Value>>,
    verdict: bool,
) -> CheckRow {
    let (state, status, note) = check_state(&id, stored, live, verdict);
    let (mark, style) = check_mark(state, status.as_deref());
    let kind = match id.chars().next() {
        Some('R') => "risk",
        Some('V') => "common",
        _ => "check",
    };
    CheckRow {
        id,
        kind,
        text,
        mark,
        style,
        state,
        status,
        note,
    }
}

fn check_state(
    id: &str,
    stored: &Value,
    live: Option<&HashMap<&str, &Value>>,
    verdict: bool,
) -> (&'static str, Option<String>, Option<String>) {
    if let Some(index) = live.filter(|_| !verdict) {
        return match index.get(id) {
            Some(row) => live_check_state(row),
            None => ("pending", None, None),
        };
    }
    let entry = &stored["verdict"]["coverage"][id];
    match entry["status"].as_str() {
        Some(status) => (
            "settled",
            Some(status.to_ascii_lowercase()),
            entry["note"].as_str().map(str::to_owned),
        ),
        None if verdict => ("unaccounted", None, None),
        None => ("pending", None, None),
    }
}

fn live_check_state(row: &Value) -> (&'static str, Option<String>, Option<String>) {
    let note = row["note"]
        .as_str()
        .filter(|note| !note.is_empty())
        .map(str::to_owned);
    if row["state"] == "settled" {
        (
            "settled",
            row["status"].as_str().map(str::to_ascii_lowercase),
            note,
        )
    } else {
        ("checking", None, note)
    }
}

fn check_mark(state: &str, status: Option<&str>) -> (&'static str, Style) {
    match (state, status) {
        ("checking", _) => ("◐", Style::default().fg(super::super::theme::ayu::BLUE)),
        (_, Some("ok")) => ("✓", Style::default().fg(super::super::theme::ayu::GREEN)),
        (_, Some("issue")) => ("✗", Style::default().fg(super::super::theme::ayu::RED)),
        (_, Some("blocked")) => ("!", Style::default().fg(super::super::theme::ayu::YELLOW)),
        (_, Some("n/a")) => ("–", dim()),
        ("unaccounted", _) => ("?", Style::default().fg(super::super::theme::ayu::YELLOW)),
        _ => ("○", dim()),
    }
}
