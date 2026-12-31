use super::*;
use crate::lean::code_review::{CHECK_ROLE, CONFIRM_ROLE, FIXES_DESK};
use crate::lean::code_review::{PART_ROLES, PROJECT_DESK, SUMMARY_ROLE};
use crate::lean::tasks::{OptionalAgent, work_kind_name};
use jiff::{Timestamp, tz::TimeZone};
use serde_json::Value;

pub fn park_reset_label(reset_at_ms: Option<i64>) -> String {
    reset_at_ms
        .and_then(|ms| Timestamp::from_millisecond(ms).ok())
        .map_or_else(
            || "reset time unknown — polling".into(),
            |at| {
                let at = at.to_zoned(TimeZone::system());
                format!("resets at {}", at.strftime("%Y-%m-%d %H:%M %Z"))
            },
        )
}

/// A human name for a comment's target.
pub fn target_name(target: &str) -> String {
    if let Some(diff) = crate::lean::diff::target(target) {
        return match (diff.file, diff.line) {
            (Some(file), Some(line)) => format!("{} diff {file}:{line}", diff.task),
            (Some(file), None) => format!("{} diff {file}", diff.task),
            _ => format!("{} diff", diff.task),
        };
    }
    if let Some((kind, rest)) = target.split_once(':')
        && let Some(name) = structured_target_name(kind, rest)
    {
        return name;
    }
    agent_name(target)
}

fn structured_target_name(kind: &str, rest: &str) -> Option<String> {
    Some(match kind {
        "plan" => plan_target_name(rest),
        "task" => format!("Task {rest}"),
        "check" => compound_target_name(rest, "check", "Check"),
        "finding" => compound_target_name(rest, "finding #", "Finding"),
        "report" => format!("Task {rest} report"),
        "artifact" => compound_target_name(rest, "artifact", "Artifact"),
        _ => return None,
    })
}

fn plan_target_name(rest: &str) -> String {
    if let Some((plan, line)) = rest.split_once(":line:") {
        return format!("Plan {plan} line {line}");
    }
    if let Some((_, task)) = rest.split_once(":task:") {
        return format!("Task {task} in the plan");
    }
    if let Some(line) = rest.strip_prefix("line:") {
        return format!("Plan line {line}");
    }
    format!("Plan {rest}")
}

fn compound_target_name(rest: &str, label: &str, fallback: &str) -> String {
    match rest.split_once(':') {
        Some((task, item)) => format!("Task {task} {label} {item}"),
        None => format!("{fallback} {rest}"),
    }
}

fn family_specialist(family: &str) -> Option<OptionalAgent> {
    let name = family.strip_prefix("planning-")?;
    let mut agents = OptionalAgent::SHIPPED.into_iter();
    agents.find(|agent| {
        agent.prepares_plan()
            && agent
                .kind()
                .is_some_and(|kind| work_kind_name(kind) == name)
    })
}

pub(in crate::lean::tui) fn planning_family(role: &str) -> Option<&str> {
    let (family, reference) = role.split_once(':')?;
    (!reference.is_empty() && family_specialist(family).is_some()).then_some(family)
}

pub(in crate::lean::tui) fn is_planning_family(key: &str) -> bool {
    family_specialist(key).is_some()
}

pub(in crate::lean::tui) fn planning_specialist(key: &str) -> Option<OptionalAgent> {
    family_specialist(planning_family(key).unwrap_or(key))
}

pub(in crate::lean::tui) fn role_belongs_to(role: &str, key: &str) -> bool {
    role == key
        || planning_family(role).is_some_and(|family| family == planning_family(key).unwrap_or(key))
}

/// The desk that an agent of a code review sits at, and whether it looks for
/// problems there or tests what was found.
pub(in crate::lean::tui) fn review_desk(role: &str) -> Option<(&str, bool)> {
    let [checks, confirms] = PART_ROLES;
    let named = |prefix, looks| Some((role.strip_prefix(prefix)?, looks));
    named(CHECK_ROLE, true)
        .or_else(|| named(CONFIRM_ROLE, false))
        .or_else(|| named(checks, true))
        .or_else(|| named(confirms, false))
}

fn review_agent_name(desk: &str, looks: bool) -> String {
    match (desk, looks) {
        (PROJECT_DESK, true) => "project tester".into(),
        (PROJECT_DESK, false) => "project fact checker".into(),
        (FIXES_DESK, _) => "fix checker".into(),
        (desk, true) => format!("code reviewer {desk}"),
        (desk, false) => format!("fact checker {desk}"),
    }
}

/// `text` with its first letter in upper case.
pub(in crate::lean::tui) fn capitalized(text: &str) -> String {
    let mut letters = text.chars();
    match letters.next() {
        Some(first) => first.to_uppercase().collect::<String>() + letters.as_str(),
        None => String::new(),
    }
}

/// A human name for an agent key.
pub fn agent_name(key: &str) -> String {
    if let Some(specialist) = planning_specialist(key) {
        return specialist.title().into();
    }
    if let Some((desk, looks)) = review_desk(key) {
        return review_agent_name(desk, looks);
    }
    match key.split_once(':') {
        Some(("worker", id)) => format!("{id} worker"),
        Some(("reviewer", id)) => format!("{id} reviewer"),
        _ => match key {
            ORCHESTRATOR => "orchestrator".into(),
            PLAN_REVIEWER => "plan reviewer".into(),
            AUDITOR => "auditor".into(),
            "conversation" => "conversation".into(),
            SUMMARY_ROLE => "review summary writer".into(),
            other => other.into(),
        },
    }
}

/// The name a session completion action is offered by, in every listing that
/// offers it: the transcript card, the workbench summary and the dock's head.
pub fn session_action_name(kind: crate::lean::daemon::SessionActionKind) -> &'static str {
    use crate::lean::daemon::SessionActionKind;
    match kind {
        SessionActionKind::CreatePr => "Create PR",
        SessionActionKind::MergeWithMain => "Merge with main",
        SessionActionKind::ContinueWork => "Continue work",
    }
}

/// What the daemon has told the user about one completion action, so a choice
/// that is queued, landed or failed reads the same wherever it is listed. The
/// daemon's own summary and details stay inside the returned text untouched.
pub fn session_action_words(result: &crate::lean::daemon::SessionActionResult) -> String {
    use crate::lean::daemon::SessionActionResult;
    match result {
        SessionActionResult::Queued { .. } => "queued".to_owned(),
        SessionActionResult::Succeeded { summary } => format!("succeeded: {summary}"),
        SessionActionResult::Failed { details } => format!("failed: {details}"),
        SessionActionResult::MissingInputs { inputs } => {
            format!("missing inputs: {}", inputs.join(", "))
        }
    }
}

pub(in crate::lean::tui) const COMPLETION_DELIVERY_WAIT: &str = "Waiting for session history.";
pub(in crate::lean::tui) const COMPLETION_RETRY_RISK: &str = "Retrying could repeat the action.";

pub fn status_label(status: &str) -> &str {
    match status {
        "proposed" => "proposed",
        "queued" => "queued",
        "working" => "working",
        "reviewing" => "reviewing",
        "approved" => "approved",
        "coordinating" => "awaiting orchestrator",
        "needs_user" => "needs decision",
        "failed" => "failed",
        "skipped" => "skipped",
        "cancelled" => "cancelled",
        "waiting" => "waiting",
        "revised" => "sent back",
        other => other,
    }
}

/// A duration as people say it: `45 s`, `3 min 12 s`, `2 h 5 min`.
pub fn duration(ms: u64) -> String {
    let seconds = ms / 1000;
    match seconds {
        0..60 => format!("{seconds} s"),
        60..3600 => format!("{} min {} s", seconds / 60, seconds % 60),
        _ => format!("{} h {} min", seconds / 3600, seconds % 3600 / 60),
    }
}

/// How much a change touches: its files, the lines added and those removed.
pub fn change_words(stat: crate::lean::git::ChangeStat) -> [String; 3] {
    let files = match stat.files {
        1 => "1 file".into(),
        files => format!("{} files", compact(files)),
    };
    let lines = |sign: &str, lines| format!("{sign}{}", compact(lines));
    [files, lines("+", stat.added), lines("−", stat.removed)]
}

/// Agents' text may carry terminal escapes; keep it printable.
pub fn clean(text: &str) -> String {
    crate::lean::tui::sanitize::sanitize(text)
}

/// Agents' single-line fields (titles, ids, paths, sections) as one
/// printable line, folded before they ever reach a row; a break or a
/// smuggled escape can never shift or corrupt the line it is drawn on.
pub fn clean_line(text: &str) -> String {
    crate::lean::tui::sanitize::sanitize_line(text)
}

/// A coverage preview folded into its bounded shape: every listed unknown
/// id becomes a printable line within [`UNKNOWN_ID_BYTES`], while the
/// array keeps its full length so the renderer can still name the real
/// count. Feedback written after the daemon's own preview bound already
/// satisfies every one of these and comes back unchanged, `unknown_more`
/// included.
pub fn bounded_coverage(coverage: &Value) -> Value {
    let mut coverage = coverage.clone();
    if let Some(ids) = coverage.get_mut("unknown").and_then(Value::as_array_mut) {
        for id in ids.iter_mut() {
            if let Some(text) = id.as_str() {
                *id = Value::String(bound(&clean_line(text), UNKNOWN_ID_BYTES));
            }
        }
    }
    coverage
}

/// A landing folded into its bounded shape: the printable detail line cut
/// at [`DETAIL_LIMIT`] (marked when it had to be cut, like every bounded
/// projection), everything else riding along whole. The full landing text
/// stays in the task's report and mail, outside this compact row.
pub fn bounded_landing(integration: &Value) -> Value {
    let mut integration = integration.clone();
    if let Some(object) = integration.as_object_mut()
        && let Some(detail) = object.get("detail").and_then(Value::as_str)
    {
        let detail = bound(&clean_line(detail), DETAIL_LIMIT);
        object.insert("detail".into(), Value::String(detail));
    }
    integration
}

/// Word-wraps `text` to `width` columns, breaking long words safely by grapheme clusters.
pub fn wrap(text: &str, width: usize) -> Vec<String> {
    crate::lean::tui::theme::wrap(text, width)
}

/// Join hint parts with ` · `, leaving out the later ones that do not fit
/// in `width`; with `keep_last` the closing key (Esc) stays and the parts
/// before it go first. List the parts from the most needed.
pub fn fit_hint(parts: &[&str], width: usize, keep_last: bool) -> String {
    let mut shown = parts.to_vec();
    let joined = |shown: &[&str]| shown.join(" · ");
    let floor = 1 + usize::from(keep_last);
    while unicode_width::UnicodeWidthStr::width(joined(&shown).as_str()) > width
        && shown.len() > floor
    {
        shown.remove(shown.len() - floor);
    }
    joined(&shown)
}

/// Minutes and seconds, with the hours only when there are some.
pub fn format_clock_mm_ss(ms: u64) -> String {
    let total_secs = ms / 1000;
    let hours = total_secs / 3600;
    let mins = (total_secs % 3600) / 60;
    let secs = total_secs % 60;
    if hours > 0 {
        format!("{hours:02}:{mins:02}:{secs:02}")
    } else {
        format!("{mins:02}:{secs:02}")
    }
}

/// One line of at most `width` columns.
pub fn truncate(text: &str, width: usize) -> String {
    let t = crate::lean::tui::theme::Theme::new(true, false);
    t.fit(text, width)
}

/// Renders the minimum terminal size warning guard when terminal is smaller than 12x5.
/// Returns true if the guard was triggered and drawn.
pub fn draw_min_term_guard(frame: &mut ratatui::Frame, area: Rect) -> bool {
    if area.width < MIN_TERM_WIDTH || area.height < MIN_TERM_HEIGHT {
        let msg = format!("Terminal too small (min. {MIN_TERM_WIDTH}x{MIN_TERM_HEIGHT} required)");
        frame.render_widget(Clear, area);
        frame.render_widget(
            Paragraph::new(msg)
                .wrap(ratatui::widgets::Wrap { trim: false })
                .style(
                    crate::lean::tui::theme::Theme::from_env()
                        .warning()
                        .add_modifier(Modifier::BOLD),
                ),
            area,
        );
        true
    } else {
        false
    }
}

pub(in crate::lean) const REFRAMING_HEADING: &str = "Interview reframing";

/// Readable body of an `interview_reframing` event, shared by the transcript
/// card and the CLI. A payload missing any of the five fields has none.
pub(in crate::lean) fn reframing_text(payload: &serde_json::Value) -> Option<String> {
    let sections = [
        ("Expert contrast", "expert_contrast"),
        ("Primary material", "rawest_material"),
        ("Methods and tools", "methods_and_tools"),
        ("Independent evidence", "independent_evidence"),
        ("Reframed request", "reframed_request"),
    ]
    .iter()
    .map(|(label, field)| Some(format!("{label}\n{}", payload[*field].as_str()?)))
    .collect::<Option<Vec<_>>>()?;
    Some(sections.join("\n\n"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn planning_family_requires_a_known_kind_and_reference() {
        let families = [
            "planning-analysis",
            "planning-architecture",
            "planning-ui_design",
        ];
        for family in families {
            let role = format!("{family}:one");
            assert_eq!(planning_family(&role), Some(family));
            assert_eq!(planning_family(family), None);
            assert_eq!(agent_name(&role), agent_name(family));
            assert_ne!(agent_name(family), family);
            for key in families {
                assert_eq!(role_belongs_to(&role, key), key == family);
                assert_eq!(role_belongs_to(&role, &format!("{key}:two")), key == family);
            }
        }
        let unrecognized = [
            "planning-research:x",
            "planning-research",
            "planning-architecture:",
            "planning-:x",
            "planning-",
            "worker:t1",
            "reviewer:t1",
            "worker:t2",
            "planner",
            "orchestrator",
        ];
        for role in unrecognized {
            assert_eq!(planning_family(role), None, "{role}");
            assert!(planning_specialist(role).is_none(), "{role}");
            assert!(role_belongs_to(role, role));
            for family in families {
                assert!(!role_belongs_to(role, family), "{role} {family}");
                assert!(!role_belongs_to(&format!("{family}:one"), role), "{role}");
            }
            for other in unrecognized {
                assert_eq!(role_belongs_to(role, other), role == other);
            }
        }
        assert!(!role_belongs_to(
            "planning-research:x",
            "planning-research:y"
        ));
    }
}
