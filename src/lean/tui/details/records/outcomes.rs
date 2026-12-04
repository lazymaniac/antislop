use super::*;

pub(super) fn report(
    details: &Details,
    view: &View,
) -> Option<(
    &'static str,
    String,
    Option<document::Document>,
    Option<i64>,
)> {
    let task = details.task.as_ref().unwrap_or(&Value::Null);
    let role = details.key.split(':').next().unwrap_or(&details.key);
    let finished = task["turns"]
        .as_array()
        .into_iter()
        .flatten()
        .rev()
        .find_map(|turn| {
            let turn_role = turn["role"].as_str()?;
            (turn_role.split(':').next() == Some(role))
                .then(|| turn["finished_ms"].as_i64())
                .flatten()
        });
    let (title, document_key) = match role {
        "worker" => ("Worker report", "result"),
        "reviewer" => ("Reviewer report", "reviewer_result"),
        _ if view::planning_specialist(&details.key).is_some() => ("Final report", "result"),
        _ => ("Submitted result", "result"),
    };
    if details.key == crate::lean::PLANNER && details.selected_round.is_none() {
        let (heading, plan) = view
            .plan_preview
            .as_deref()
            .map_or(("Current plan", view.plan_doc.as_str()), |plan| {
                ("Latest submitted plan", plan)
            });
        if !plan.trim().is_empty() {
            return Some((heading, plan.to_owned(), None, finished));
        }
    }
    if let Some(document) = details.documents.get(document_key) {
        return Some((title, String::new(), Some(document.clone()), finished));
    }
    let body = match role {
        "worker" => {
            let report = task["report"]
                .as_str()
                .map(crate::lean::tui::result_text::worker_report);
            let mut sections = Vec::new();
            if let (Some(base), Some(result)) = (task["base"].as_str(), task["result"].as_str()) {
                sections.push(format!("Git changes: {base}..{result}"));
            }
            sections.extend(report);
            sections.join("\n\n")
        }
        "reviewer" if !task["verdict"].is_null() => reviewer_result(&task["verdict"], true)
            .lines
            .iter()
            .map(|(_, line)| line.as_str())
            .collect::<Vec<_>>()
            .join("\n"),
        _ if details.selected_round.is_none() => view.reviews.get(&details.key)?.join("\n"),
        _ => return None,
    };
    (!body.trim().is_empty()).then_some((title, body, None, finished))
}

pub(super) fn reviewer_result(verdict: &Value, include_coverage: bool) -> Rc<DetailRecord> {
    if verdict.is_null() {
        return record(
            vec![(dim(), "Reviewer has not evaluated the task yet.".into())],
            " ",
        );
    }
    let mut lines = crate::lean::cli::review_lines("verdict", verdict)
        .into_iter()
        .map(plain)
        .collect::<Vec<_>>();
    if !include_coverage {
        lines.truncate(1);
    }
    append_findings(&mut lines, verdict);
    lines.push(plain(String::new()));
    record(lines, " ")
}

fn append_findings(lines: &mut Vec<(Style, String)>, verdict: &Value) {
    match verdict["findings"].as_array() {
        Some(findings) if findings.is_empty() => lines.push(plain(
            if verdict["approved"] == true {
                "Findings: no issues (reviewer approved the task without notes)."
            } else {
                "Findings: no reported findings."
            }
            .into(),
        )),
        Some(findings) => {
            lines.push(label("Reviewer findings"));
            lines.extend(findings.iter().map(finding_line));
        }
        None => {}
    }
}

fn finding_line(finding: &Value) -> (Style, String) {
    let severity = finding["severity"].as_str().unwrap_or("note");
    let issue = finding["issue"].as_str().unwrap_or_default();
    let location = finding["where"]
        .as_str()
        .map(|where_| format!(" ({where_})"))
        .unwrap_or_default();
    plain(format!("• [{severity}] {issue}{location}"))
}

fn label(text: &str) -> (Style, String) {
    (
        Style::default().add_modifier(Modifier::BOLD),
        text.to_owned(),
    )
}
