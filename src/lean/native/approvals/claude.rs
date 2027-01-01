//! Claude Code's dialogs: numbered tool permissions, and the trust of a folder
//! or a repository.
use super::{
    Approval, Key, Kind, Numbered, choice, finish, is_rule, marked_choices, navigation_choices,
    numbered_choices, opens_dialog,
};

#[cfg(test)]
mod tests;
mod trust;

pub(super) fn detect(lines: &[&str], screen: &str) -> Option<Approval> {
    let footer = lines.len().checked_sub(1)?;
    let hint = lines[footer].trim().to_ascii_lowercase();
    if !(hint.starts_with("esc to cancel")
        || hint.ends_with(" · esc to cancel")
        || hint.starts_with("enter to confirm"))
    {
        return None;
    }
    match numbered_choices(lines, footer) {
        Some((first, numbered)) => tool(lines, first, numbered),
        None => {
            let (first, marked) = marked_choices(lines, footer)?;
            trust::detect(lines, screen, first, marked)
        }
    }
}

fn tool(lines: &[&str], first: usize, numbered: Numbered) -> Option<Approval> {
    let question = lines[first.checked_sub(1)?].trim();
    if !question.ends_with('?') {
        return None;
    }
    let above = &lines[..first - 1];
    let summary = tool_summary(above);
    if summary.is_empty() {
        return None;
    }
    // Without the start of the dialog, its first lines may be the agent's own.
    let whole = above.iter().any(|line| opens_dialog(line));
    let (kind, server) = match whole {
        true => tool_kind(&summary),
        false => (Kind::Other, None),
    };
    let choices = numbered
        .into_iter()
        .map(|(number, label, _)| {
            let keys = char::from_digit(number, 10)
                .filter(|_| number > 0)
                .map(|digit| vec![Key::Char(digit)])
                .unwrap_or_default();
            choice(number, label, keys)
        })
        .collect();
    finish(kind, summary.join("\n"), choices).map(|approval| Approval { server, ..approval })
}

/// What the dialog shows between the rule that opens it and its question.
fn tool_summary(above: &[&str]) -> Vec<String> {
    let mut summary = above
        .iter()
        .rev()
        .take_while(|line| !opens_dialog(line))
        .map(|line| line.trim().trim_start_matches('│').trim().to_owned())
        .filter(|line| !line.is_empty() && !is_rule(line) && !line.starts_with("Tip:"))
        .collect::<Vec<_>>();
    summary.reverse();
    summary
}

/// The kind of a tool dialog and, for an MCP tool, its server.
fn tool_kind(summary: &[String]) -> (Kind, Option<String>) {
    if summary
        .first()
        .is_some_and(|head| head.eq_ignore_ascii_case("bash command"))
    {
        (Kind::Command, None)
    } else if summary.first().is_some_and(|head| head == "Tool use")
        && summary
            .get(1)
            .is_some_and(|line| line.trim_end().ends_with("Tool: (MCP)"))
    {
        let server = summary[1]
            .split_once(" — ")
            .map(|(server, _)| server.trim().to_owned());
        (Kind::Mcp, server)
    } else {
        (Kind::Other, None)
    }
}
