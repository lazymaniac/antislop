//! The summary of a code review's agent: what it works on and what it found.

use super::*;
use crate::lean::code_review::{AgentWork, FIXES_DESK, FindingState, PROJECT_DESK, Severity};
use crate::lean::tui::details::found::{AgentFinding, Found};
use crate::lean::tui::theme::ayu;
use crate::lean::tui::view::{Agent, capitalized, review_desk};

/// What an agent at this desk does; `None` for every other agent.
pub(super) fn assignment(key: &str) -> Option<&'static str> {
    Some(match review_desk(key)? {
        (PROJECT_DESK, true) => "Builds and tests the project and judges it as a whole.",
        (FIXES_DESK, _) => "Checks again whether the findings that were fixed no longer hold.",
        (_, true) => "Looks for problems. It takes one group of files after another.",
        (_, false) => {
            "Tests what the reviewer at the same place found, and drops what is not true."
        }
    })
}

/// The name of the agent and what it works on.
pub(super) fn work(view: &View, key: &str) -> Rc<DetailRecord> {
    let agent = view.agents.get(key);
    let mut lines = vec![(bold(), capitalized(&view::agent_name(key)))];
    match agent.and_then(|agent| Some((agent, agent.review.as_ref()?))) {
        Some((agent, work)) => lines.extend(at_work(agent, work)),
        None => lines.push((dim(), "Has not taken up anything yet.".into())),
    }
    lines.push(plain(String::new()));
    record(lines, "\n")
}

fn at_work(agent: &Agent, work: &AgentWork) -> [(Style, String); 2] {
    let (when, color) = match agent.running {
        true => ("Works on", ayu::BLUE),
        false => ("Last worked on", ayu::DIM),
    };
    let place = format!("{when} {}", work.place);
    let activity = capitalized(&work.activity());
    [
        (Style::default().fg(color), place),
        plain(format!("{activity}.")),
    ]
}

pub(super) fn findings(found: &Found, records: &mut Vec<Rc<DetailRecord>>) {
    let mut lines = vec![plain(String::new()), (bold(), headline(found))];
    if let Some(reason) = &found.failed {
        let text = format!("The findings cannot be read: {reason}");
        lines.push((Style::default().fg(ayu::ORANGE), text));
    }
    records.push(record(lines, "\n"));
    let rows = found.rows.iter().flatten().enumerate();
    records.extend(rows.map(|(index, row)| finding(row, index == found.at)));
}

fn headline(found: &Found) -> String {
    match (&found.rows, found.count()) {
        (None, _) if found.failed.is_some() => "Findings".into(),
        (None, _) => "Reading the findings…".into(),
        (_, 0) => "No confirmed findings so far".into(),
        (_, 1) => "1 finding".into(),
        (_, count) => format!("{count} findings"),
    }
}

fn finding(row: &AgentFinding, selected: bool) -> Rc<DetailRecord> {
    let found = &row.finding;
    let mark = if selected { "▸" } else { " " };
    let mut line = format!("{mark} {:<8} {}", found.severity.name(), found.location());
    let state = match found.state {
        FindingState::NotChecked => Some("could not be tested"),
        FindingState::Outside => Some("outside the scope"),
        _ if found.fixed() => Some("fixed"),
        _ => found.outcome_word(),
    };
    if let Some(state) = state {
        line = format!("{line} · {state}");
    }
    let style = severity_style(found.severity);
    let style = match selected {
        true => style.add_modifier(Modifier::REVERSED),
        false => style,
    };
    let problem = plain(row.problem.clone());
    record(vec![(style, line), problem, plain(String::new())], "\n")
}

fn severity_style(severity: Severity) -> Style {
    match severity {
        Severity::Critical | Severity::High => Style::default().fg(ayu::RED),
        Severity::Medium => Style::default().fg(ayu::YELLOW),
        Severity::Low => dim(),
    }
}

fn bold() -> Style {
    Style::default().add_modifier(Modifier::BOLD)
}
