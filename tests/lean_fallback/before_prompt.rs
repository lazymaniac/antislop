//! What a kept CLI's screen holds when the next prompt is about to be typed.

use super::*;
use jiff::{ToSpan, Zoned};

const PROSE: &str = "You've hit your usage limit is the title, and the rest is the hint.";
const WEEKLY: &str = "You've hit your weekly limit · resets 11:59pm";

/// `output` above Claude's input box.
fn boxed(output: &str, footer: &str) -> String {
    let rule = "─".repeat(40);
    format!("{output}\n{rule}\n❯\n{rule}\n{footer}")
}

/// A clock time `hours` ahead, as the CLIs print it.
fn ahead(hours: i64) -> String {
    let at = Zoned::now().checked_add(hours.hours()).unwrap();
    at.strftime("%-I:%M%P").to_string()
}

fn squashed(text: &str) -> String {
    text.split_whitespace().collect()
}

fn wait_until_shown(core: &Core, conversation: &str, text: &str) {
    let wanted = squashed(text.trim_end().lines().last().unwrap());
    wait_until("the text was never shown", || {
        let screen = core
            .terminal_open(conversation, "orchestrator", 120, 40, false)
            .unwrap();
        let cells: String = screen.cells.iter().map(|cell| cell.text.as_str()).collect();
        squashed(&cells).contains(&wanted)
    });
}

/// The first exchange of an orchestrator that leaves `screen` below its answer.
fn answered_above(primary: &str, screen: &str) -> (Fixture, Arc<Core>, String) {
    let (fixture, config) = orchestrated_by(&[primary, "agy-backup"]);
    fixture.leave(primary, ".after_result", &format!("{screen}\n"));
    let core = fixture.open(config);
    let conversation = core.start(&fixture.project()).unwrap().id;
    exchange(&fixture, &core, &conversation, primary, 1);
    wait_until_shown(&core, &conversation, screen);
    let blocks = fixture.count("SELECT COUNT(*) FROM provider_blocks");
    assert_eq!(blocks, 0, "{screen}");
    (fixture, core, conversation)
}

fn keeps_the_cli(primary: &str, screen: &str) {
    let (fixture, core, conversation) = answered_above(primary, screen);
    exchange(&fixture, &core, &conversation, primary, 2);

    assert!(switches(&core, &conversation).is_empty(), "{screen}");
    assert_eq!(fixture.launches(primary), 1, "{screen}");
    assert_eq!(fixture.prompts(primary).len(), 2, "{screen}");
    let blocks = fixture.count("SELECT COUNT(*) FROM provider_blocks");
    assert_eq!(blocks, 0, "{screen}");
}

#[test]
fn prose_that_starts_like_a_limit_keeps_the_kept_claude() {
    let footer = "  ⏵⏵ auto mode on (shift+tab to cycle)";
    keeps_the_cli("claude-primary", &format!("{PROSE}\n❯"));
    keeps_the_cli("claude-primary", &boxed(PROSE, footer));
}

#[test]
fn a_quoted_claude_limit_keeps_the_kept_cli() {
    let sentence = format!("{WEEKLY} is what the CLI prints when the week is used up.");
    let advice = "That is what the CLI prints.";
    for quote in [
        sentence.clone(),
        format!("  ⎿  {sentence}"),
        format!("{WEEKLY}\n{advice}"),
        format!("  ⎿  {WEEKLY}\n{advice}"),
        format!("  ⎿  {WEEKLY}\n\n  {advice}"),
    ] {
        keeps_the_cli("claude-primary", &format!("{quote}\n❯"));
        keeps_the_cli("claude-primary", &boxed(&quote, ""));
    }
}

#[test]
fn prose_that_starts_like_a_limit_keeps_the_kept_agy() {
    for quote in [
        "error: quota exceeded and",
        "error: quota exceeded is what the CLI prints when the quota is used up.",
        "error: 429 Too Many Requests\nis the status the server answers with.",
    ] {
        keeps_the_cli("agy-primary", &format!("{quote}\n❯"));
    }
}

/// The second message goes to the fallback without being typed into the
/// refused CLI; returns the switch.
fn moves_before_typing(primary: &str, screen: &str) -> Value {
    let (fixture, core, conversation) = answered_above(primary, screen);
    exchange(&fixture, &core, &conversation, "agy-backup", 2);

    assert_eq!(fixture.prompts(primary).len(), 1, "{screen}");
    let mut switches = switches(&core, &conversation);
    assert_eq!(switches.len(), 1, "{screen}: {switches:?}");
    assert_eq!(switches[0]["cause"], "quota", "{screen}");
    switches.remove(0)
}

/// The switch keeps a reset that is between `hours - 1` and `hours` away.
fn keeps_the_reset(switch: &Value, reason: &str, hours: i64) {
    assert_eq!(switch["reason"], reason);
    let away = switch["resets_at_ms"].as_i64().expect(reason) - now_ms();
    let hour = 3_600_000;
    assert!((hours - 1) * hour < away && away <= hours * hour, "{away}");
}

#[test]
fn a_limit_printed_after_the_result_moves_a_plain_and_a_boxed_claude() {
    for hours in [1, 7] {
        let line = format!("⎿  You've hit your weekly limit · resets {}", ahead(hours));
        let plain = moves_before_typing("claude-primary", &format!("  {line}\n❯"));
        keeps_the_reset(&plain, &line, hours);
        let inside = moves_before_typing("claude-primary", &boxed(&format!("  {line}"), ""));
        keeps_the_reset(&inside, &line, hours);
    }
}

#[test]
fn a_far_weekly_reset_outlives_the_usage_limit_rows_below_it() {
    let time = ahead(7);
    let line = format!("⎿  You've hit your weekly limit · resets {time}");
    let screen = boxed(
        &format!("  {line}\n\n∷ Usage limit reached · set to continue automatically at {time}"),
        &format!("  ⚠ Usage limit reached · limit resets {time}"),
    );
    let switch = moves_before_typing("claude-primary", &screen);
    keeps_the_reset(&switch, &line, 7);
}

#[test]
fn a_recorded_claude_limit_is_stored_from_its_last_row() {
    let screen =
        include_str!("../fixtures/provider_blocks/claude/quota-real-screen.txt").trim_end();
    let switch = moves_before_typing("claude-primary", screen);
    assert_eq!(
        switch["reason"],
        "⚠ Usage limit reached · limit resets 2:30am"
    );
}

#[test]
fn a_wrapped_codex_limit_keeps_the_reset_of_its_last_row() {
    let at = Zoned::now().checked_add(7.hours()).unwrap();
    let time = at.strftime("%-I:%M %p");
    let first = "■ You've hit your usage limit. Upgrade to Plus to continue using Codex,";
    let last = format!("or try again at {time}.");
    let switch = moves_before_typing("codex-primary", &format!("{first}\n{last}\n›"));
    keeps_the_reset(&switch, &format!("{first} {last}"), 7);
}
