//! What the Fix tab says about fixing in rounds.

use super::super::super::super::review::{FixShown, ReviewScreen};
use super::super::super::super::theme::Theme;
use super::super::row::NARROW;
use super::super::rows::{count, grouped};
use super::super::text::button_label;
use super::text::{REPLACES, Texts};
use crate::lean::code_review::ROUND;
use unicode_width::UnicodeWidthStr;

const RUNNING: &str = "Fixing in rounds: the next one starts when a fix is done and takes the \
                       findings that are marked then.";

/// The button that starts the rounds, and what they do.
pub(super) fn offer(screen: &ReviewScreen, shown: &FixShown, width: usize, theme: &Theme) -> Texts {
    let long = format!(
        "Fix {} {}",
        count(shown.fixes, "finding"),
        when(screen, shown)
    );
    let long = button_label(&long, theme);
    // Like the button of one fix, it stays in one row.
    let button = match long.width() < width {
        true => long,
        false => format!("[Fix {}]", grouped(shown.fixes)),
    };
    let narrow = width < NARROW;
    let mut texts = vec![(button, theme.button())];
    if shown.replaces_plan && !screen.fix_running() {
        texts.push((REPLACES.into(), theme.warning()));
    }
    if narrow {
        texts.push((count(shown.rounds, "round"), theme.dim()));
    } else if shown.rounds > 1 {
        let taken = format!("A round takes up to {ROUND} findings, the worst files first.");
        texts.push((taken, theme.dim()));
    }
    texts.push((plans(screen, narrow).into(), theme.dim()));
    texts
}

/// "in 7 rounds", or "after this fix" for what one round takes.
fn when(screen: &ReviewScreen, shown: &FixShown) -> String {
    let rounds = (shown.rounds > 1).then(|| format!("in {}", count(shown.rounds, "round")));
    let after = screen.fix_running().then(|| "after this fix".to_owned());
    let parts: Vec<String> = rounds.into_iter().chain(after).collect();
    parts.join(" ")
}

pub(super) fn running(screen: &ReviewScreen, width: usize, theme: &Theme) -> Texts {
    let narrow = width < NARROW;
    let text = if narrow { "In rounds" } else { RUNNING };
    vec![
        (text.into(), theme.text()),
        (plans(screen, narrow).into(), theme.dim()),
    ]
}

fn plans(screen: &ReviewScreen, narrow: bool) -> &'static str {
    match (screen.accepts_plans(), narrow) {
        (true, false) => "Each plan starts once its reviewer approved it.   a change",
        (true, true) => "a plans: reviewer",
        (false, false) => "You approve each plan before any agent changes code.   a change",
        (false, true) => "a plans: you",
    }
}

/// The agents of the rounds, unless the user chose them for all.
pub(super) fn agents(screen: &ReviewScreen, narrow: bool) -> Option<String> {
    let chosen = match screen.fix_rounds() {
        Some(rounds) => rounds.agents.is_some(),
        None => screen.chose_fix_agents(),
    };
    let text = match (narrow, screen.fix_rounds().is_some()) {
        (true, _) => "recommended",
        (false, true) => "Agents   the recommended ones of each round",
        (false, false) => "Agents   the recommended ones of each round   t change",
    };
    (!chosen).then(|| text.to_owned())
}
