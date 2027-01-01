//! The lines of the Fix tab that are no finding.

use super::super::super::super::review::{
    Bulk, Confirm, Counts, FixButton, FixLine, FixShown, Fresh,
};
use super::super::super::super::review::{ReviewScreen, Totals};
use super::super::super::super::theme::Theme;
use super::super::super::super::*;
use super::super::row::NARROW;
use super::super::rows::{count, grouped};
use super::super::text::button_label;
use super::rounds;
use crate::lean::code_review::Severity;
use unicode_width::UnicodeWidthStr;

/// From this many findings a smaller batch is suggested.
const LARGE: u64 = 50;
const APPROVE: &str = "You approve the plan before any agent changes code.";
const SMALLER: &str =
    "50 findings or more make a large plan; smaller batches are easier to review.";
const RUNNING: &str = "A fix is in progress. The next one can start when it is done.";
pub(super) const REPLACES: &str = "Its plan replaces the unfinished plan of this session.";

pub(super) type Texts = Vec<(String, Style)>;

pub(super) fn texts(screen: &ReviewScreen, line: FixLine, width: usize, theme: &Theme) -> Texts {
    let narrow = width < NARROW;
    let one = |text: &str, style: Style| vec![(text.to_owned(), style)];
    match line {
        FixLine::Reading => reading(screen, theme),
        FixLine::NothingMarked => one("Nothing marked", theme.dim()),
        FixLine::Bulk(bulk, found) => {
            let label = button_label(&bulk_label(bulk, found, narrow), theme);
            one(&label, theme.button())
        }
        FixLine::Summary(counts) => summary(screen, counts, narrow, theme),
        FixLine::Agents => one(&agents(screen, narrow), theme.text()),
        FixLine::Heading(group, found) => {
            let bold = theme.title().add_modifier(Modifier::BOLD);
            one(&heading(screen, (group, found), narrow), bold)
        }
        FixLine::Refused => refused(screen, theme),
        FixLine::Button => button(screen, width, theme),
        FixLine::Blank => one("", theme.text()),
        FixLine::Totals(totals) => fixes(totals, narrow, theme),
        FixLine::Marked(_) | FixLine::Started(_) => Vec::new(),
    }
}

/// "Mark 47: high and worse"
fn bulk_label(bulk: Bulk, found: u64, narrow: bool) -> String {
    let what = match (bulk, narrow) {
        (Bulk::From(Severity::Critical), _) => "critical".into(),
        (Bulk::From(least), true) => format!("{}+", least.name()),
        (Bulk::From(least), false) => format!("{} and worse", least.name()),
        (Bulk::Everything, true) => "all".into(),
        (Bulk::Everything, false) => "all, with what is over the size limits".into(),
    };
    format!("Mark {}: {what}", grouped(found))
}

fn reading(screen: &ReviewScreen, theme: &Theme) -> Texts {
    match &screen.findings.listing.failed {
        Some(reason) => vec![(
            format!("✗ {}\nr reads the findings again.", theme.clean(reason)),
            theme.err(),
        )],
        None => vec![("Reading the findings…".into(), theme.dim())],
    }
}

/// "14 marked: 11 ready, 2 outdated, 1 not on main"; a narrow terminal gives
/// each group its own row.
fn summary(screen: &ReviewScreen, counts: Counts, narrow: bool, theme: &Theme) -> Texts {
    let marked = format!("{} marked", grouped(counts.marked));
    let Some([not_on_main, outdated, ready]) = counts.groups else {
        let checking = screen.fix_button() == FixButton::Checking;
        let text = match (checking, narrow) {
            (true, true) => "checking…".into(),
            (true, false) => format!("{marked}: checking the code…"),
            (false, _) => marked,
        };
        return vec![(text, theme.title())];
    };
    let away = away(screen, narrow);
    let parts = [
        (ready, "ready"),
        (outdated, "outdated"),
        (not_on_main, away.as_str()),
    ];
    listed(&parts, &format!("{marked}: "), narrow, theme)
}

/// The words for code that is not where the fix starts: on `main`, or on the
/// session's branch, whose name is too long for a count.
fn away(screen: &ReviewScreen, narrow: bool) -> String {
    let start = match screen.fix_start() {
        Some(start) if start != "main" => "this branch",
        _ => "main",
    };
    let not = if narrow { "not" } else { "not on" };
    format!("{not} {start}")
}

/// The non-zero counts in one row behind `head`, or in a narrow terminal each
/// in its own.
fn listed(parts: &[(u64, &str)], head: &str, narrow: bool, theme: &Theme) -> Texts {
    let parts = parts.iter().filter(|(found, _)| *found > 0);
    let parts = parts.map(|(found, word)| format!("{} {word}", grouped(*found)));
    let style = theme.title();
    if narrow {
        return parts.map(|part| (part, style)).collect();
    }
    let row = parts.collect::<Vec<_>>().join(", ");
    vec![(format!("{head}{row}"), style)]
}

fn fixes(totals: Totals, narrow: bool, theme: &Theme) -> Texts {
    let failing = if narrow { "failing" } else { "still failing" };
    let running = if narrow { "in fix" } else { "in progress" };
    let parts = [
        (totals.fixed, "fixed"),
        (totals.failing, failing),
        (totals.left, "left"),
        (totals.running, running),
    ];
    listed(&parts, "", narrow, theme)
}

fn agents(screen: &ReviewScreen, narrow: bool) -> String {
    let Some(agents) = screen.fix_agents() else {
        return String::new();
    };
    let in_rounds = matches!(screen.fix_button(), FixButton::Queue(_) | FixButton::Rounds);
    if in_rounds && let Some(text) = rounds::agents(screen, narrow) {
        return text;
    }
    let titles = agents.titles();
    if narrow {
        return titles;
    }
    let advised = screen.advice().map_or_else(String::new, |advice| {
        let origin = if advice.agents == agents {
            "recommended"
        } else {
            "your choice; recommendation"
        };
        format!("   {origin}: {}", advice.reason)
    });
    format!("Agents   {titles}   t change{advised}")
}

fn heading(screen: &ReviewScreen, (group, found): (Fresh, u64), narrow: bool) -> String {
    let start = screen.fix_start().unwrap_or("main");
    let name = match (group, narrow) {
        (Fresh::NotOnMain, false) => format!("Not on {start}, cannot be fixed yet"),
        (Fresh::NotOnMain, true) => away(screen, narrow),
        (Fresh::Outdated, false) => "Outdated, code changed since the review".into(),
        (Fresh::Outdated, true) => "outdated".into(),
        (Fresh::Ready, false) => "Ready".into(),
        (Fresh::Ready, true) => "ready".into(),
    };
    format!("  {name} ({})", grouped(found))
}

fn refused(screen: &ReviewScreen, theme: &Theme) -> Texts {
    let Confirm::Refused(reason) = &screen.fix.confirm else {
        return Vec::new();
    };
    vec![(format!("✗ {}", theme.clean(reason)), theme.warning())]
}

fn button(screen: &ReviewScreen, width: usize, theme: &Theme) -> Texts {
    let one = |text: String, style: Style| vec![(text, style)];
    match screen.fix_button() {
        FixButton::Checking => Vec::new(),
        FixButton::Offer(shown) => offer(shown, width, theme),
        FixButton::Queue(shown) => rounds::offer(screen, shown, width, theme),
        FixButton::Rounds => rounds::running(screen, width, theme),
        FixButton::Sending => one("Creating the fix plan…".into(), theme.dim()),
        FixButton::Started => one("The fix started.".into(), theme.dim()),
        FixButton::Running => one(RUNNING.into(), theme.dim()),
        FixButton::NoneOn(start) => one(none_on(start), theme.warning()),
        FixButton::Blocked(reason) => one(theme.clean(reason), theme.warning()),
        FixButton::Failed(reason) => one(
            format!("✗ {}\nr asks again.", theme.clean(reason)),
            theme.err(),
        ),
    }
}

fn none_on(start: &str) -> String {
    format!("None of the marked findings is on `{start}`, so there is nothing to fix yet.")
}

fn offer(shown: &FixShown, width: usize, theme: &Theme) -> Texts {
    let fixes = shown.fixes;
    let long = format!("Create fix plan for {}", count(fixes, "finding"));
    let long = button_label(&long, theme);
    // A wrapped button would take a click on its first row only. The cursor
    // has a column of its own.
    let button = if long.width() < width {
        long
    } else {
        format!("[Fix {}]", grouped(fixes))
    };
    let mut texts = vec![(button, theme.button())];
    if shown.replaces_plan {
        texts.push((REPLACES.into(), theme.warning()));
    }
    if width >= NARROW {
        texts.push((APPROVE.into(), theme.dim()));
        if fixes >= LARGE {
            texts.push((SMALLER.into(), theme.warning()));
        }
    }
    texts
}
