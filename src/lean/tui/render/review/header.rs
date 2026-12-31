//! The header row, which keeps the marked count longest, and the tab row.

use super::super::super::review::{Held, Hit, ReviewInfo, ReviewScreen, Tab};
use super::super::super::theme::Theme;
use super::super::super::*;
use super::rows::{Row, count, grouped};
use super::scope::severities;
use super::text::cut;
use crate::lean::code_review::{Scope, Topic};
use crate::lean::store::ReviewState;
use unicode_width::UnicodeWidthStr;

/// With less room than this for the scope, the header drops the screen's name.
const SCOPE_ROOM: usize = 12;
/// Columns of the progress bar.
const GAUGE: usize = 12;

pub(super) fn draw_header(
    frame: &mut Frame,
    area: Rect,
    screen: &ReviewScreen,
    paused: bool,
    theme: &Theme,
) {
    let width = usize::from(area.width);
    let right = marked(screen, width, theme);
    let room = width.saturating_sub(right.width() + 1);
    let (mut spans, used) = cut(title(screen, paused, room, theme), room, theme);
    let gap = width.saturating_sub(used + right.width());
    spans.push(Span::raw(" ".repeat(gap)));
    spans.push(Span::styled(right, theme.title()));
    frame.render_widget(Paragraph::new(Line::from(spans)), area);
}

/// The count, with the hidden marks as long as both fit.
fn marked(screen: &ReviewScreen, width: usize, theme: &Theme) -> String {
    let Some(marked) = screen.marked() else {
        return String::new();
    };
    let marked = grouped(marked);
    let hidden = screen.findings.index.hidden;
    let full = format!("marked {marked} ({} hidden) ", grouped(hidden));
    if hidden > 0 && full.width() <= width {
        theme.chrome(&full)
    } else {
        theme.chrome(&format!("marked {marked} "))
    }
}

/// The scope is cut to `room`, so that the state and the checks done stay.
fn title(screen: &ReviewScreen, paused: bool, room: usize, theme: &Theme) -> Vec<Span<'static>> {
    let bold = theme.accent().add_modifier(Modifier::BOLD);
    let Held::Review(review) = &screen.held else {
        return form_title(screen, bold, theme);
    };
    if screen.renewing {
        return form_title(screen, bold, theme);
    }
    let state = state(review, paused, theme);
    let checks = format!(" {} checks", checks(review));
    let room = room.saturating_sub(state.content.width() + checks.width());
    let mut name = format!(" {}", topic_name(review.topic()));
    let mut slash = " / ";
    if room < name.width() + slash.width() + SCOPE_ROOM {
        name.clear();
        slash = " ";
    }
    let scope = theme.clean(&scope_name(&review.scope));
    let scope = theme.fit(&scope, room.saturating_sub(name.width() + slash.width()));
    let left = room.saturating_sub(name.width() + slash.width() + scope.width());
    let mut spans = vec![
        Span::styled(theme.chrome(&name), bold),
        Span::styled(slash, theme.dim()),
        Span::styled(scope, theme.title()),
        state,
        Span::styled(checks, theme.dim()),
    ];
    if left > GAUGE + 2 && review.checks_total() > 0 {
        spans.push(Span::raw("  "));
        spans.extend(progress(review, theme));
    }
    spans
}

/// A line that fills up as the checks get their results.
fn progress(review: &ReviewInfo, theme: &Theme) -> [Span<'static>; 2] {
    let (done, total) = (review.checks_done(), review.checks_total());
    let filled = (done * GAUGE / total).min(GAUGE);
    let (full, empty) = if theme.ascii {
        ("=", "-")
    } else {
        ("━", "─")
    };
    [
        Span::styled(full.repeat(filled), theme.accent()),
        Span::styled(empty.repeat(GAUGE - filled), theme.dim()),
    ]
}

fn form_title(screen: &ReviewScreen, bold: Style, theme: &Theme) -> Vec<Span<'static>> {
    let name = format!(" {}", topic_name(screen.form.topic));
    vec![
        Span::styled(theme.chrome(&name), bold),
        Span::styled(" / ", theme.dim()),
        Span::styled("scope", theme.title()),
    ]
}

fn topic_name(topic: Topic) -> &'static str {
    match topic {
        Topic::Quality => "Code review",
        Topic::Security => "Security review",
        Topic::Both => "Quality and security review",
    }
}

/// States are words: ASCII marks do not tell done from failed.
fn state(review: &ReviewInfo, paused: bool, theme: &Theme) -> Span<'static> {
    let (word, style) = match review.state {
        ReviewState::Running if review.runs(paused) => ("● running", theme.accent()),
        ReviewState::Running => ("paused", theme.warn()),
        ReviewState::Stopped => ("stopped", theme.warn()),
        ReviewState::Interrupted => ("interrupted", theme.warn()),
        ReviewState::Complete => ("finished", theme.ok()),
    };
    Span::styled(theme.chrome(&format!("   {word}")), style)
}

fn checks(review: &ReviewInfo) -> String {
    format!("{}/{}", review.checks_done(), review.checks_total())
}

fn scope_name(scope: &Scope) -> String {
    match scope {
        Scope::Paths(paths) => paths.join(", "),
        other => other.to_string(),
    }
}

/// The tabs, and how the review goes on where there is room for it.
pub(super) fn top_row(
    screen: &ReviewScreen,
    review: &ReviewInfo,
    width: usize,
    theme: &Theme,
) -> Row {
    let mut row = tab_row(screen, review, theme);
    let room = width.saturating_sub(usize::from(row.width()) + 3);
    let texts = going_on(review).into_iter();
    if let Some(text) = texts
        .map(|text| theme.chrome(&text))
        .find(|text| text.width() <= room)
    {
        row.push(format!("   {text}"), theme.dim());
    }
    row
}

/// Who works on the review and what they report, the fullest text first.
fn going_on(review: &ReviewInfo) -> Vec<String> {
    let Some(choices) = review.choices.filter(|_| review.may_go_on()) else {
        return Vec::new();
    };
    let reviewers = if review.one_at_a_time {
        "1 reviewer (one agent at a time)".to_owned()
    } else {
        count(u64::from(choices.reviewers), "reviewer")
    };
    let full = format!("{reviewers} · findings: {}", severities(choices));
    vec![full, reviewers]
}

fn tab_row(screen: &ReviewScreen, review: &ReviewInfo, theme: &Theme) -> Row {
    let mut row = Row::default();
    for tab in Tab::ALL {
        let count = match tab {
            Tab::Findings => {
                let open = review.findings(Some("open"));
                grouped(open + review.findings(Some("not_checked")))
            }
            Tab::Coverage => checks(review),
            Tab::Fix => grouped(screen.marked().unwrap_or_default()),
        };
        row.push(" ", theme.text());
        let (style, number) = if tab == screen.tab {
            let style = theme.tab_active();
            (style, style.patch(theme.accent()))
        } else {
            (theme.dim(), theme.dim())
        };
        row.button(format!(" {} ", tab.label()), style, Hit::Tab(tab));
        row.button(format!("{count} "), number, Hit::Tab(tab));
    }
    row
}
