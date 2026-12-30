//! The header row, which keeps the marked count longest, and the tab row.

use super::super::super::review::{Held, Hit, ReviewInfo, ReviewScreen, Tab};
use super::super::super::theme::Theme;
use super::super::super::*;
use super::rows::{Row, count, grouped};
use super::scope::severities;
use crate::lean::code_review::{Scope, Topic};
use crate::lean::store::ReviewState;
use unicode_width::UnicodeWidthStr;

/// With less room than this for the scope, the header drops the screen's name.
const SCOPE_ROOM: usize = 12;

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
    let left = theme.fit(&title(screen, paused, room, theme), room);
    let gap = width.saturating_sub(left.width() + right.width());
    let text = format!("{left}{}{right}", " ".repeat(gap));
    frame.render_widget(Paragraph::new(text).style(theme.title()), area);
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
fn title(screen: &ReviewScreen, paused: bool, room: usize, theme: &Theme) -> String {
    match &screen.held {
        Held::Review(review) if !screen.renewing => {
            let after = theme.chrome(&state(review, paused));
            let room = room.saturating_sub(after.width());
            let mut name = theme.chrome(&format!(" {} / ", topic_name(review.topic())));
            if room < name.width() + SCOPE_ROOM {
                name = " ".into();
            }
            let scope = theme.clean(&scope_name(&review.scope));
            let scope = theme.fit(&scope, room.saturating_sub(name.width()));
            name + &scope + &after
        }
        _ => theme.chrome(&format!(" {} / scope", topic_name(screen.form.topic))),
    }
}

fn topic_name(topic: Topic) -> &'static str {
    match topic {
        Topic::Quality => "Code review",
        Topic::Security => "Security review",
        Topic::Both => "Quality and security review",
    }
}

/// States are words: ASCII marks do not tell done from failed.
fn state(review: &ReviewInfo, paused: bool) -> String {
    let word = match review.state {
        ReviewState::Running if review.runs(paused) => "● running",
        ReviewState::Running => "paused",
        ReviewState::Stopped => "stopped",
        ReviewState::Interrupted => "interrupted",
        ReviewState::Complete => "finished",
    };
    format!("   {word} {} checks", checks(review))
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
        let style = if tab == screen.tab {
            theme.tab_active()
        } else {
            theme.dim()
        };
        row.button(format!(" {} {count} ", tab.label()), style, Hit::Tab(tab));
    }
    row
}
