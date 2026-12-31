use super::super::code_review::Scope;
use super::super::tui::view::{
    AgentSwitch, REFRAMING_HEADING, clean, park_reset_label, reframing_text,
};
use serde_json::Value;
use std::io::Write;

pub(super) struct PresentedPlan {
    pub(super) id: String,
    pub(super) revision_token: Option<String>,
}

pub(super) fn latest_plan(events: &[Value]) -> Option<PresentedPlan> {
    events
        .iter()
        .rev()
        .find(|event| {
            matches!(
                event["kind"].as_str(),
                Some("plan_proposed" | "scope_revision_resolved")
            )
        })
        .and_then(|event| {
            let payload = &event["payload"];
            Some(PresentedPlan {
                id: payload["plan"].as_str()?.to_owned(),
                revision_token: if event["kind"] == "plan_proposed"
                    && payload["scope_revision"].is_string()
                {
                    payload["revision_token"].as_str().map(str::to_owned)
                } else {
                    None
                },
            })
        })
}

pub(super) fn pending_cleanup(events: &[Value], earlier: Option<Value>) -> Option<Value> {
    events
        .iter()
        .fold(earlier, |pending, event| match event["kind"].as_str() {
            Some("session_cleanup_pending") => Some(event.clone()),
            Some(kind) if crate::lean::CLEANUP_NOTICE_ENDS.contains(&kind) => None,
            _ => pending,
        })
}

/// One terminal line for an event, if it is worth one.
pub fn describe(event: &Value) -> Option<String> {
    let payload = &event["payload"];
    let kind = event["kind"].as_str()?;
    match kind {
        "message" => describe_message(payload),
        "turn_queued" => Some(format!(
            "{} is waiting for execution",
            value(payload, "role")
        )),
        "turn_parked" => Some(format!(
            "⏸ {} parked — {}",
            role_without_task_id(payload),
            park_reset_label(payload["reset_at_ms"].as_i64())
        )),
        "turn_waking" => Some(format!(
            "▶ {} waking after provider limit ({})",
            role_without_task_id(payload),
            park_reset_label(payload["reset_at_ms"].as_i64())
        )),
        "turn_started" => Some(format!(
            "· {} ({}) is working…",
            role_without_task_id(payload),
            value(payload, "provider")
        )),
        "interview_reframing" => {
            reframing_text(payload).map(|text| format!("\n{REFRAMING_HEADING}\n{text}\n"))
        }
        "plan_proposed" => Some(describe_plan(payload)),
        "audit" => Some(review_lines("audit", payload).join("\n")),
        "code_review_summary" => {
            summary_card(payload).map(|(title, text)| format!("\n{title}\n{text}\n"))
        }
        "task" => Some(describe_task(payload)),
        "agent_switched" => Some(format!(
            "↳ {} {}",
            value(payload, "role").split(':').next().unwrap_or_default(),
            AgentSwitch::read(payload).line(event["created_ms"].as_i64())
        )),
        "turn_finished" if payload["status"] != "done" && !payload["switched_to"].is_string() => {
            Some(format!(
                "✗ {}: {}",
                value(payload, "status"),
                value(payload, "error")
            ))
        }
        _ => describe_status(kind, payload),
    }
}

fn role_without_task_id(payload: &Value) -> &str {
    let role = payload["role"].as_str().unwrap_or_default();
    role.split(':').next().unwrap_or_default()
}

fn describe_status(kind: &str, payload: &Value) -> Option<String> {
    match kind {
        "user_decision_requested"
            if payload["id"]
                .as_str()
                .is_some_and(|id| id.starts_with(crate::lean::PLANNER_DECISION_PREFIX)) =>
        {
            let question: crate::lean::interview::Question =
                serde_json::from_value(payload.clone()).ok()?;
            let choices = question
                .options
                .iter()
                .map(|choice| choice.label.as_str())
                .collect::<Vec<_>>()
                .join(" / ");
            Some(format!(
                "\nPlanner\n{}\n{}\n{}\n\nReply with:\nInterview answer ({})\nAnswer: <your choice or answer>",
                question.context, question.question, choices, question.id
            ))
        }
        "code_review_started" => describe_started_review(payload),
        "paused" if payload["paused"] == true => {
            Some("⏸ paused: new steps wait, /continue resumes".into())
        }
        "paused" => Some("▶ resumed".into()),
        "provider_activity" if payload["state"] != "progress" => Some(value(payload, "text")),
        "notice" | "runtime_activation" => Some(format!("⚠ {}", value(payload, "text"))),
        "session_cleanup_pending" => Some(format!("⚠ {}", value(payload, "text"))),
        "session_finalizing" => Some(format!(
            "All tasks and the final audit passed. Finalizing branch {} and removing temporary session resources.",
            value(payload, "branch")
        )),
        "session_completed" if !payload["branch"].is_string() => Some(format!(
            "Session completed. {}\nReports and evidence are available in session history for {}. Temporary agent resources released.",
            value(payload, "summary"),
            value(payload, "project")
        )),
        "session_completed" => Some(format!(
            "Session completed. {}\nRepository: {}\nFinal branch: {}\nReview: git diff main...{}\nContinue: git switch {}\nTemporary task branches, worktrees and agent processes removed.",
            value(payload, "summary"),
            value(payload, "project"),
            value(payload, "branch"),
            value(payload, "branch"),
            value(payload, "branch")
        )),
        "mail"
            if payload["kind"] != "copy"
                && (payload["sender"] == "user" || payload["recipient"] == "user") =>
        {
            Some(describe_mail(payload))
        }
        "mail_delivered" => Some(format!("✓ delivered messages {}", payload["ids"])),
        "mail_rejected" => Some(format!(
            "✗ message to {} undeliverable: {}",
            value(payload, "recipient"),
            value(payload, "reason")
        )),
        "plan_invalid" => Some(format!("✗ plan rejected: {}", value(payload, "error"))),
        _ => None,
    }
}

/// The title and text that show the summary of a code review, or why none was
/// written.
pub fn summary_card(payload: &Value) -> Option<(String, String)> {
    if let Some(reason) = payload["error"].as_str() {
        return Some(("Summary not written".into(), reason.to_owned()));
    }
    let scope: Scope = serde_json::from_value(payload["scope"].clone()).ok()?;
    let title = format!("Code review summary: {scope}");
    Some((title, value(payload, "report")))
}

/// `antislop chat` has no review screen, so it says where the findings are.
fn describe_started_review(payload: &Value) -> Option<String> {
    let scope: Scope = serde_json::from_value(payload["scope"].clone()).ok()?;
    let place = match payload["moved_to"]["conversation"].as_str() {
        Some(session) => format!(" in a new session, {session}"),
        None => String::new(),
    };
    Some(format!(
        "A code review of {scope} started{place}. The terminal UI lists its findings with /review. \
         For a written report without that list, ask for one here."
    ))
}

fn value(payload: &Value, key: &str) -> String {
    payload[key].as_str().unwrap_or_default().to_owned()
}

fn describe_message(payload: &Value) -> Option<String> {
    if payload["internal"] == true {
        return None;
    }
    if payload["author"] == "runtime" {
        return Some("· task results handed to orchestrator".into());
    }
    let author = match payload["author"].as_str()? {
        "orchestrator" => "orchestrator",
        crate::lean::PLANNER | crate::lean::PLANNER_BLOCKER => crate::lean::PLANNER,
        _ => return None,
    };
    Some(format!("\n{}:\n{}\n", author, value(payload, "text")))
}

fn describe_plan(payload: &Value) -> String {
    let mut lines = review_lines("plan reviewer", &payload["review"]);
    lines.insert(0, format!("Plan:\n{}", plan_tasks(payload)));
    lines.push(plan_status(payload));
    lines.join("\n")
}

fn plan_tasks(payload: &Value) -> String {
    payload["tasks"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|task| {
            format!(
                "  [{}] {} ({}{})",
                task["id"].as_str().unwrap_or_default(),
                task["title"].as_str().unwrap_or_default(),
                task["kind"].as_str().unwrap_or_default(),
                if task["change_kind"]
                    .as_str()
                    .is_some_and(|kind| kind != "none")
                {
                    ", modifies files"
                } else {
                    ""
                }
            )
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn plan_status(payload: &Value) -> String {
    if payload["automatic"] == true {
        return "Running.".to_owned();
    }
    if payload["review"]["approved"] == true {
        return "Plan reviewed; waiting for your acceptance.".to_owned();
    }
    if let Some(error) = payload["review"]["error"].as_str() {
        return format!("Plan review failed: {error}");
    }
    payload["waiting"].as_str().map_or_else(
        || "Plan received.".to_owned(),
        |reason| format!("Plan review: {reason}."),
    )
}

fn describe_mail(payload: &Value) -> String {
    format!(
        "✉ {} → {} ({}): {}",
        value(payload, "sender"),
        value(payload, "recipient"),
        value(payload, "kind"),
        value(payload, "text")
    )
}

fn describe_task(payload: &Value) -> String {
    if payload["status"] == "approved" {
        let selection = &payload["feedback"]["selection"];
        if let Some(summary) = selection["user_summary"]
            .as_str()
            .filter(|text| !text.trim().is_empty())
        {
            return format!("✓ {}: {}", value(payload, "title"), clean(summary));
        }
        if let Some(approach) = selection["approach"].as_str() {
            return format!(
                "✓ {}: selected {}",
                value(payload, "title"),
                clean(approach)
            );
        }
        if let Some(message) = payload["feedback"]["integration"]["commit_message"].as_str() {
            return format!(
                "✓ Completed: {}\nCommit: {}",
                value(payload, "title"),
                clean(message)
            );
        }
    }
    let reason = match payload["reason"].as_str() {
        Some(reason) if payload["status"] == "waiting" => {
            format!(" — {reason}; agent CLI is waiting for login or rate limit reset, then /resume")
        }
        Some(reason) => format!(" — {reason}"),
        None => String::new(),
    };
    format!(
        "· [{}] {}: {} (round {}){}",
        value(payload, "id"),
        value(payload, "title"),
        value(payload, "status"),
        payload["round"],
        reason
    )
}

/// What a reviewer (plan reviewer, auditor) concluded, for the user.
pub fn review_lines(who: &str, review: &Value) -> Vec<String> {
    if review.is_null() {
        return vec![];
    }
    let unretained = review["selected_risks_error"]
        .as_str()
        .map(|error| format!("⚠ {who}: {error}"));
    if let Some(error) = review["error"].as_str() {
        return std::iter::once(format!("⚠ {who} failed: {error}"))
            .chain(unretained)
            .collect();
    }
    let findings = review_findings(review);
    let mut lines = vec![if review["approved"] == true {
        format!("✓ {who}: no issues")
    } else {
        format!("⚠ {who}: issues found")
    }];
    if review["approved"] == true && !findings.is_empty() {
        lines[0] = format!("✓ {who}: minor notes");
    }
    if who == "audit"
        && let Some(report) = review["report"]
            .as_str()
            .filter(|report| !report.trim().is_empty())
    {
        lines.extend(report.lines().map(|line| format!("  {line}")));
    }
    lines.extend(findings);
    lines.extend(coverage_lines(review));
    lines.extend(unretained);
    lines
}

fn review_findings(review: &Value) -> Vec<String> {
    review["findings"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|finding| match finding.as_str() {
            Some(text) => format!("  - {text}"),
            None => format!(
                "  - [{}] {}",
                finding["severity"].as_str().unwrap_or("?"),
                finding["issue"].as_str().unwrap_or_default()
            ),
        })
        .collect()
}

fn coverage_lines(review: &Value) -> Vec<String> {
    let Some(coverage) = review["coverage"].as_object().filter(|map| !map.is_empty()) else {
        return vec![];
    };
    let mut lines = vec!["  Obligation coverage:".into()];
    for (id, entry) in coverage {
        let mark = match entry["status"]
            .as_str()
            .map(str::to_ascii_lowercase)
            .as_deref()
        {
            Some("ok") => "✓",
            Some("issue") => "✗",
            Some("blocked") => "!",
            Some("n/a") => "–",
            _ => "?",
        };
        lines.push(format!(
            "    {mark} {id}: {}",
            entry["note"].as_str().unwrap_or_default()
        ));
    }
    lines
}

pub(super) fn print(event: &Value) {
    if let Some(line) = describe(event) {
        let mut out = std::io::stdout().lock();
        // Agents' text may carry terminal escapes (design §13).
        let _ = writeln!(out, "{}", clean(&line));
        let _ = out.flush();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lean::local_time::local_datetime;
    use serde_json::json;

    #[test]
    fn event_presentation_keeps_message_filtering_and_plan_guidance() {
        assert_eq!(
            describe(&json!({"kind":"message","payload":{"author":"user","text":"hello"}})),
            None
        );
        assert_eq!(
            describe(&json!({"kind":"message","payload":{"author":"runtime"}})).as_deref(),
            Some("· task results handed to orchestrator")
        );
        let plan = describe(&json!({"kind":"plan_proposed","payload":{"tasks":[{"id":"R1","title":"Split","kind":"implementation","change_kind":"code"}],"review":null,"automatic":false}})).unwrap();
        assert!(plan.contains("[R1] Split (implementation, modifies files)"));
        assert!(plan.ends_with("Plan received."));
    }

    #[test]
    fn a_switch_prints_one_line_and_no_intermediate_failure() {
        let finished = json!({"kind":"turn_finished","payload":{
            "role":"worker:uuid","status":"failed","error":"usage limit","switched_to":"next"}});
        assert_eq!(describe(&finished), None);
        let line = describe(
            &json!({"kind":"agent_switched","created_ms":1_700_000_000_000_i64,"payload":{
            "role":"worker:uuid","from_profile":"opus","from_provider":"claude",
            "to_profile":"sonnet","to_provider":"codex","cause":"login",
            "reason":"Please log in\nRun /login","resets_at_ms":1_700_003_600_000_i64}}),
        )
        .unwrap();
        let time = |ms| local_datetime(ms).unwrap();
        assert_eq!(
            line,
            format!(
                "↳ worker switched opus (claude) → sonnet (codex): login required · at {} · resets {} · Please log in Run /login",
                time(1_700_000_000_000),
                time(1_700_003_600_000)
            )
        );
        assert_eq!(
            describe(&json!({"kind":"turn_finished","payload":{"status":"failed","error":"boom"}}))
                .as_deref(),
            Some("✗ failed: boom")
        );
    }

    #[test]
    fn a_cleanup_stays_pending_until_the_session_moves_on() {
        let waiting = json!({"kind":"session_cleanup_pending","payload":{"text":"waits"}});
        let other = json!({"kind":"notice","payload":{}});
        let pending = pending_cleanup(&[waiting.clone(), other.clone()], None);
        assert_eq!(pending, Some(waiting.clone()));
        assert_eq!(pending_cleanup(&[other], pending.clone()), pending);
        for kind in crate::lean::CLEANUP_NOTICE_ENDS {
            let ended = json!({"kind":kind,"payload":{}});
            assert_eq!(pending_cleanup(&[ended], pending.clone()), None, "{kind}");
        }
    }

    #[test]
    fn interview_reframing_prints_the_heading_and_every_field_in_order() {
        let long = format!("Rewrite 👩‍💻 e\u{301} {}end", "work ".repeat(20_000));
        let event = json!({"kind":"interview_reframing","payload":{
            "expert_contrast":"contrast","rawest_material":"material",
            "methods_and_tools":"methods","independent_evidence":"evidence",
            "reframed_request":long,"source_text":"original"
        }});
        assert_eq!(
            describe(&event).unwrap(),
            format!(
                "\nInterview reframing\nExpert contrast\ncontrast\n\nPrimary material\nmaterial\n\nMethods and tools\nmethods\n\nIndependent evidence\nevidence\n\nReframed request\n{long}\n"
            )
        );
        assert_eq!(
            describe(&json!({"kind":"interview_reframing","payload":{}})),
            None
        );
    }

    #[test]
    fn park_and_wake_lines_name_the_role_and_reset_state() {
        let line = |kind: &str, reset: Option<i64>| {
            describe(&json!({"kind":kind,"payload":{"role":"worker:abc","reset_at_ms":reset}}))
                .unwrap()
        };
        let reset = Some(1_800_000_000_000);
        let at = park_reset_label(reset);
        assert!(at.starts_with("resets at 2027-01-"), "{at}");
        assert_eq!(
            line("turn_parked", reset),
            format!("⏸ worker parked — {at}")
        );
        assert_eq!(
            line("turn_parked", None),
            "⏸ worker parked — reset time unknown — polling"
        );
        assert_eq!(
            line("turn_waking", reset),
            format!("▶ worker waking after provider limit ({at})")
        );
        assert_eq!(
            line("turn_waking", None),
            "▶ worker waking after provider limit (reset time unknown — polling)"
        );
    }

    #[test]
    fn reviewer_coverage_keeps_status_marks_and_notes() {
        let lines = review_lines(
            "auditor",
            &json!({"approved":false,"findings":[],"coverage":{"R1":{"status":"issue","note":"missing check"}}}),
        );
        assert_eq!(
            lines,
            [
                "⚠ auditor: issues found",
                "  Obligation coverage:",
                "    ✗ R1: missing check"
            ]
        );
    }

    #[test]
    fn audit_report_is_visible_with_a_clean_verdict_and_without_claiming_checks() {
        let lines = review_lines(
            "audit",
            &json!({"approved":true,"findings":[],"report":"Scope: src/lib.rs\nVerdict: no confirmed findings\nChecks: none run; coverage gap stated."}),
        );
        assert_eq!(lines[0], "✓ audit: no issues");
        assert!(lines.iter().any(|line| line.contains("Scope: src/lib.rs")));
        assert!(lines.iter().any(|line| line.contains("Checks: none run")));
        let normal = review_lines(
            "reviewer:t1",
            &json!({"approved":true,"findings":[],"report":"internal"}),
        );
        assert!(!normal.iter().any(|line| line.contains("internal")));
    }
}
