use super::wrap;
use crate::lean::tasks::status::NEEDS_USER;
use crate::lean::tui::graph::{self, Graph};
use crate::lean::tui::theme::Theme;
use crate::lean::tui::view::{
    self, AUDITOR, ORCHESTRATOR, PLAN_REVIEWER, RoundEnd, Story, TaskRow, View,
};
use crate::lean::tui::work_units::{InspectorAction, WorkUnit};
use ratatui::{style::Style, text::Line};

mod review_work;

#[cfg(test)]
thread_local! {
    static PLAN_PROBE_BYTES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

#[cfg(test)]
fn role_content(
    view: &View,
    key: &str,
    task: Option<&TaskRow>,
    width: usize,
    height: usize,
    theme: &Theme,
) -> Vec<Line<'static>> {
    role_window(view, key, task, width, height, theme, 0).0
}

/// Keep each click target attached to its line as the footer is clipped.
/// Action rows take priority when there is no room for all stage details.
pub(super) fn footer(
    view: &View,
    graph: &Graph,
    unit: &WorkUnit,
    selected: &str,
    task: Option<&TaskRow>,
    theme: &Theme,
    (width, budget): (usize, usize),
) -> Vec<(Line<'static>, Option<InspectorAction>)> {
    let mut rows = Vec::new();
    let wrapped = |text: &str, style: Style| {
        wrap(text, width)
            .into_iter()
            .map(move |line| (Line::styled(line, style), None))
    };
    for stage in &unit.stages {
        let health = graph::health(view, &stage.id.0);
        let stage_task = view.task_for_role(&stage.id.0);
        let needs_decision = health == graph::Health::Problem
            && (stage_task.is_some_and(|t| t.status == NEEDS_USER)
                || unit
                    .approvals_awaiting_user(view)
                    .any(|a| view.agent_key(&a.role) == stage.id.0));
        let (glyph, state) = if view.paused && health == graph::Health::Working {
            (theme.glyphs().paused.into(), "paused")
        } else if needs_decision {
            ("!".into(), "needs decision")
        } else {
            let glyph = health.stage_glyph(view, &stage.id.0, theme);
            (glyph, health.name())
        };
        let quiet = view.quiet_minutes(&stage.id.0);
        let quiet = quiet.filter(|_| health == graph::Health::Working);
        let state = quiet.map_or_else(
            || state.to_owned(),
            |minutes| format!("quiet for {minutes} min"),
        );
        let style = if stage.id.0 == selected {
            theme.selected()
        } else {
            theme.dim()
        };
        rows.push((
            Line::styled(
                format!("{glyph} {} {} {state}", stage.label, theme.glyphs().dot),
                style,
            ),
            Some(InspectorAction::Stage(stage.id.0.clone())),
        ));
    }
    if let Some(task) = task {
        let waiting = match view.task_bottleneck_count(&task.id) {
            0 => None,
            1 => Some("1 task waits for this".to_owned()),
            more => Some(format!("{more} tasks wait for this")),
        };
        rows.extend(waiting.map(|waiting| (Line::styled(waiting, theme.dim()), None)));
        if let Some(reason) = &task.reason {
            rows.extend(wrapped(reason, theme.error()).take(3));
        }
    }
    for member in &unit.stages {
        if let Some(other) = view.task_for_role(&member.id.0)
            && task.is_none_or(|selected| selected.id != other.id)
            && let Some(reason) = &other.reason
        {
            rows.extend(wrapped(
                &format!("{}: {}", member.label, view::clean(reason)),
                theme.error(),
            ));
        }
    }
    // Keep exact internal relation endpoints in stage details.
    let internal = |key: &str| {
        graph
            .work
            .for_stage(key)
            .is_some_and(|other| other.id == unit.id)
    };
    for ((from, to), link) in &view.links {
        if (from == selected || to == selected) && internal(from) && internal(to) {
            rows.extend(wrapped(
                &format!("{from} → {to} · {} messages", link.count),
                theme.dim(),
            ));
        }
    }
    let actions = rows.len();
    let mut action = |text: &str, style, kind: fn(String) -> InspectorAction| {
        rows.push((
            Line::styled(theme.chrome(text), style),
            Some(kind(selected.to_owned())),
        ));
    };
    action("PTY · t", theme.accent(), InspectorAction::Pty);
    if let Some(task) = task.filter(|t| t.change_kind.has_delivery()) {
        // The office room already shows the size of the change.
        let much = if theme.office_cards() {
            String::new()
        } else {
            view.change_stat(task).map_or_else(String::new, |stat| {
                format!(" · {}", view::change_words(stat).join(" "))
            })
        };
        action(
            &format!("Changes · v{much}"),
            theme.accent(),
            InspectorAction::Diff,
        );
    }
    if task.is_some_and(|task| {
        matches!(
            task.status.as_str(),
            "failed" | "needs_user" | "coordinating"
        )
    }) {
        action(
            "Recovery actions · u",
            theme.decision(),
            InspectorAction::Recovery,
        );
    }
    rows.push((
        Line::styled(
            theme.chrome("m menu · Enter Workbench · Tab stage"),
            theme.dim(),
        ),
        None,
    ));
    let decisions = unit.decisions(view);
    if decisions > 0 {
        rows.push((Line::raw(""), None));
        rows.push((
            Line::styled(theme.chrome("◇ YOUR DECISION"), theme.decision()),
            None,
        ));
        // Use the same scoped approvals as the count. The dock owns the answer.
        if let Some(approval) = unit.approvals_awaiting_user(view).next() {
            rows.extend(wrapped(&view::clean(&approval.summary), theme.text()).take(3));
        }
        let hint = theme.chrome(&format!("{decisions} pending decision(s) · answer below"));
        rows.push((Line::styled(hint, theme.decision()), None));
    }
    if let Some(integration) = task.and_then(|task| task.integration.as_ref()) {
        let commit = integration["detail"]
            .as_str()
            .and_then(|d| d.strip_prefix("committed as "))
            .or_else(|| {
                (integration["outcome"] == "committed")
                    .then(|| integration["commit"].as_str())
                    .flatten()
            });
        if let Some(commit) = commit {
            rows.extend(wrapped(&format!("committed as {commit}"), theme.dim()));
        }
    }
    if rows.len() > budget {
        let first = actions.saturating_sub(rows.len() - budget);
        rows.drain(first..actions);
        rows.truncate(budget);
    }
    rows
}

pub(super) fn role_window(
    view: &View,
    key: &str,
    task: Option<&TaskRow>,
    width: usize,
    height: usize,
    theme: &Theme,
    offset: usize,
) -> (Vec<Line<'static>>, bool, usize) {
    if width == 0 || height == 0 {
        return (Vec::new(), false, offset);
    }
    let mut preview = Preview {
        lines: Vec::new(),
        width,
        height,
        theme,
        skip: offset,
        more: false,
    };
    match key {
        ORCHESTRATOR | crate::lean::COMMENT_ORCHESTRATOR => preview.messages(view, key),
        crate::lean::PLANNER => preview.plan(view),
        PLAN_REVIEWER | AUDITOR => {
            preview.heading("Latest review");
            if key == AUDITOR
                && let Some(error) = &view.audit_error
            {
                preview.text(error, theme.error(), usize::MAX);
            } else if let Some(review) = view.reviews.get(key).filter(|lines| !lines.is_empty()) {
                for line in review {
                    preview.text(line, theme.text(), usize::MAX);
                    if preview.more {
                        break;
                    }
                }
            } else {
                preview.text("No review submitted yet.", theme.dim(), height);
            }
        }
        _ => match task {
            Some(task) => preview.task(task, view),
            None if preview.review_work(view, key) => {}
            None => preview.messages(view, key),
        },
    }
    let top = if preview.more {
        offset
    } else {
        (offset - preview.skip + preview.lines.len()).saturating_sub(height)
    };
    (preview.lines, preview.more, top)
}

struct Preview<'a> {
    lines: Vec<Line<'static>>,
    width: usize,
    height: usize,
    theme: &'a Theme,
    skip: usize,
    more: bool,
}

impl Preview<'_> {
    fn remaining(&self) -> usize {
        self.height.saturating_sub(self.lines.len())
    }

    fn heading(&mut self, text: &str) {
        self.text(text, self.theme.accent(), 1);
    }

    /// An empty row between two sections.
    fn gap(&mut self) {
        if self.skip > 0 {
            self.skip -= 1;
        } else if self.remaining() > 0 {
            self.lines.push(Line::default());
        }
    }

    fn text(&mut self, text: &str, style: Style, limit: usize) {
        self.fragments([text], style, limit);
    }

    fn fragments<'a>(
        &mut self,
        fragments: impl IntoIterator<Item = &'a str>,
        style: Style,
        limit: usize,
    ) {
        if limit == 0 || self.width == 0 {
            return;
        }
        let mut rows = crate::lean::tui::theme::wrapped_rows(
            fragments,
            self.width,
            crate::lean::tui::theme::Paragraphs::Lines,
        );
        let skipped = rows.by_ref().take(self.skip.min(limit)).count();
        self.skip -= skipped;
        let limit = limit - skipped;
        let remaining = self.remaining();
        let start = self.lines.len();
        self.lines.extend(
            rows.by_ref()
                .take(limit.min(remaining))
                .map(|line| Line::styled(line, style)),
        );
        let truncated = rows.has_more();
        self.more |= truncated && limit > remaining;
        if truncated && self.lines.len() > start {
            let last = self.lines.last_mut().unwrap();
            let marker = match self.width {
                1 => ".",
                2 => "..",
                _ => "...",
            };
            let text = view::truncate(&last.to_string(), self.width.saturating_sub(marker.len()));
            let text = text.trim_end_matches('…');
            *last = Line::styled(format!("{text}{marker}"), style);
        }
    }

    fn messages(&mut self, view: &View, key: &str) {
        self.heading("Recent messages");
        if self.remaining() == 0 {
            return;
        }
        // Newest first: the latest exchange stays visible on short terminals.
        let messages: Vec<_> = view
            .messages
            .iter()
            .rev()
            .filter(|message| view.message_involves(message, key))
            .take(3)
            .collect();
        if messages.is_empty() {
            self.text("No messages yet.", self.theme.dim(), self.remaining());
            return;
        }
        for (index, message) in messages.iter().enumerate() {
            let remaining_messages = (messages.len() - index).min(self.remaining()).max(1);
            let rows = self.remaining() / remaining_messages;
            if rows == 0 {
                break;
            }
            self.fragments(
                [message.sender.as_str(), ": ", message.text.as_str()],
                self.theme.text(),
                rows.min(4),
            );
        }
    }

    fn plan(&mut self, view: &View) {
        let document = view.plan_preview.as_deref().unwrap_or(&view.plan_doc);
        self.heading(if view.plan_preview.is_some() {
            "Latest submitted plan"
        } else {
            "Current plan"
        });
        if document.chars().any(|c| {
            #[cfg(test)]
            PLAN_PROBE_BYTES.with(|count| count.set(count.get() + c.len_utf8()));
            !c.is_whitespace()
        }) {
            self.text(document, self.theme.text(), usize::MAX);
        } else if !view.tasks.is_empty() {
            for task in &view.tasks {
                self.fragments(
                    [task.id.as_str(), ": ", task.title.as_str()],
                    self.theme.text(),
                    2,
                );
                if self.more {
                    break;
                }
            }
        } else {
            self.text("No plan submitted yet.", self.theme.dim(), self.remaining());
        }
    }

    /// What became of the task round by round, then what it asks for.
    fn task(&mut self, task: &TaskRow, view: &View) {
        let story = view.stories.get(&task.id);
        let criteria = view.task_meta.get(&task.id);
        let criteria = criteria.map_or(&[][..], |meta| &meta.acceptance_criteria);
        if let Some(story) = story.filter(|story| story.is_worth_telling()) {
            for (check, times) in story.stubborn() {
                let headline = format!("Keeps coming back · {times} times");
                self.text(&self.theme.chrome(&headline), self.theme.caution(), 1);
                let about = view.check_words(&task.id, check).beside(check);
                self.text(&about, self.theme.text(), 2);
            }
            self.rounds(task, story, view);
            self.gap();
        }
        let goal = view::task_goal(&task.kind, &task.title, &task.goal, None);
        if view::clean_line(&goal) != view::clean_line(&task.title) {
            self.heading("Goal");
            self.text(&goal, self.theme.text(), usize::MAX);
        } else if !criteria.is_empty() {
            self.heading("Checks");
        }
        for criterion in criteria {
            if self.more {
                break;
            }
            let judged = story.and_then(|story| story.holds(&criterion.id));
            let (mark, style) = match judged {
                Some(true) => ("✓ ", self.theme.ok()),
                Some(false) => ("✗ ", self.theme.err()),
                None => ("○ ", self.theme.dim()),
            };
            let mark = self.theme.chrome(mark);
            let asked = [
                mark.as_str(),
                criterion.id.as_str(),
                " ",
                criterion.text.as_str(),
            ];
            self.fragments(asked, style, usize::MAX);
        }
    }

    /// The newest round first, and the last verdict at more length.
    fn rounds(&mut self, task: &TaskRow, story: &Story, view: &View) {
        /// Rows of a finding in the last review and in those before.
        const ROWS: (usize, usize) = (6, 2);
        let theme = self.theme;
        self.heading("Rounds");
        let mut rows = ROWS.0;
        for (age, round) in story.rounds().iter().rev().enumerate() {
            if self.more {
                break;
            }
            let (state, style) = match &round.end {
                Some(RoundEnd::Approved) => ("approved", theme.ok()),
                Some(RoundEnd::SentBack) => ("sent back", theme.warn()),
                Some(RoundEnd::Stopped(_)) => ("stopped", theme.err()),
                None if age == 0 => (view::status_label(&task.status), theme.text()),
                None => ("no verdict", theme.dim()),
            };
            let headline = format!("Round {} · {state}", round.number);
            self.text(&theme.chrome(&headline), style, 1);
            // Why the last round stopped stands with the stages below.
            if let Some(RoundEnd::Stopped(reason)) = round.end.as_ref().filter(|_| age > 0) {
                self.text(reason, theme.dim(), ROWS.1);
            }
            let cross = theme.chrome("✗ ");
            for (check, issue) in &round.rejected {
                let finding = [cross.as_str(), check.as_str(), " ", issue.as_str()];
                self.fragments(finding, theme.text(), rows);
            }
            if !round.rejected.is_empty() {
                rows = ROWS.1;
            }
            for check in story.repaired(round) {
                let about = view.check_words(&task.id, check).beside(check);
                let fixed = theme.chrome("✓ fixed · ");
                self.fragments([fixed.as_str(), about.as_str()], theme.dim(), 2);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The panel of the task `t1` once two reviews sent it back.
    fn told(goal: &str, theme: &Theme, height: usize) -> Vec<String> {
        use serde_json::json;
        let mut view = View::default();
        view.apply(
            &json!({"seq": 1, "kind": "plan_proposed", "plan_id": "p", "payload": {
            "tasks": [{"id": "t1", "title": "Part", "goal": goal, "kind": "implementation",
                "change_kind": "code", "depends_on": [], "acceptance_criteria": [
                    {"id": "C1", "text": "It is fast"}, {"id": "C2", "text": "It is right"},
                    {"id": "C3", "text": "It is small"}]}]}}),
        );
        view.plan = Some("p".into());
        for (round, settled) in [
            (1, &[("C1", "issue"), ("C2", "issue")][..]),
            (2, &[("C1", "ok"), ("C2", "issue")]),
            (3, &[]),
        ] {
            view.apply(
                &json!({"seq": 2, "kind": "task", "plan_id": "p", "payload": {
                "id": "t1", "task": "uuid", "status": "working", "round": round}}),
            );
            for (check, status) in settled {
                view.apply(
                    &json!({"seq": 2, "kind": "check", "plan_id": "p", "payload": {
                    "id": "t1", "task": "uuid", "round": round, "check": check,
                    "status": status}}),
                );
            }
        }
        let task = &view.tasks[0];
        let lines = role_content(&view, "worker:t1", Some(task), 36, height, theme);
        lines.iter().map(|line| line.to_string()).collect()
    }

    #[test]
    fn the_panel_tells_the_rounds_and_then_what_holds_by_now() {
        let color = Theme::new(true, false);
        let expected = [
            "Keeps coming back · 2 times",
            "C2 It is right",
            "Rounds",
            "Round 3 · working",
            "Round 2 · sent back",
            "✗ C2 ",
            "✓ fixed · C1 It is fast",
            "Round 1 · sent back",
            "✗ C1 ",
            "✗ C2 ",
            "",
            "Checks",
            "✓ C1 It is fast",
            "✗ C2 It is right",
            "○ C3 It is small",
        ];
        // The title says it all: the goal is not told twice.
        assert_eq!(told("Part", &color, 40), expected);
        let long = told("Do the part and nothing else.", &color, 40);
        assert_eq!(long[11..13], ["Goal", "Do the part and nothing else."]);
        // Signs, not only colors, and plain ones where there are no others.
        let plain = told("Part", &Theme::new(false, true), 40);
        assert!(plain.iter().all(|line| line.is_ascii()), "{plain:?}");
        assert_eq!(plain[12..14], ["+ C1 It is fast", "x C2 It is right"]);
        for height in 0..15 {
            let shown = told("Part", &color, height);
            assert_eq!(shown, expected[..height], "{height}");
        }
    }

    #[test]
    fn role_content_handles_missing_results_and_audit_failures_without_stale_reviews() {
        let theme = Theme::new(false, false);
        let mut view = View::default();
        for (key, expected) in [
            (ORCHESTRATOR, "No messages yet."),
            (crate::lean::PLANNER, "No plan submitted yet."),
            (PLAN_REVIEWER, "No review submitted yet."),
        ] {
            let lines = role_content(&view, key, None, 32, 10, &theme);
            assert!(lines.iter().any(|line| line.to_string() == expected));
        }
        view.plan_doc = "Published plan 👩‍💻 é".into();
        let lines = role_content(&view, crate::lean::PLANNER, None, 32, 10, &theme);
        assert_eq!(lines[0].to_string(), "Current plan");
        assert_eq!(lines[1].to_string(), view.plan_doc);

        view.reviews
            .insert(AUDITOR.into(), vec!["Stale approval".into()]);
        view.audit_error = Some("CLI failed: connection reset".into());
        let lines = role_content(&view, AUDITOR, None, 32, 10, &theme);
        assert_eq!(lines[1].to_string(), "CLI failed: connection reset");
        assert!(
            !lines
                .iter()
                .any(|line| line.to_string().contains("Stale approval"))
        );

        view.plan_doc = "👩‍💻é".repeat(100);
        for height in [0, 1, 2, 10] {
            let lines = role_content(&view, crate::lean::PLANNER, None, 10, height, &theme);
            assert!(lines.len() <= height);
            assert!(lines.iter().all(|line| line.width() <= 10));
            if height > 1 {
                assert!(lines[1].to_string().contains("👩‍💻é"));
            }
        }
    }
}

#[cfg(test)]
#[path = "../../../../../../tests/support/inspector_stream.rs"]
mod stream_tests;
