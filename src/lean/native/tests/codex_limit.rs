//! Codex's usage limit in a turn that no other profile can take.

use super::running_turn::quoting_turn;
use super::*;
use jiff::Unit;

const SCREEN: &str = captured!("codex/quota-real-dated");
/// How long a turn that does not park is left running.
const UNNOTICED: Duration = Duration::from_secs(10);
/// What a resumed Codex shows until it has loaded its conversation.
const LOADING: &str = "  >_ OpenAI Codex (v0.180.0)
     ~/project

  Resuming session…


› Ask Codex to do anything

  ? for shortcuts
";
const PRINTED: &str = "Jan 2nd, 2027 3:01 AM";

/// [`SCREEN`] with a reset that is still to come, and that time.
fn limited() -> (String, i64) {
    let reset = Zoned::now().checked_add(30.hours()).unwrap();
    let reset = reset.round(Unit::Minute).unwrap();
    let time = reset.strftime("%b %-dth, %Y %-I:%M %p").to_string();
    let screen = SCREEN.replace(PRINTED, &time);
    (screen, reset.timestamp().as_millisecond())
}

fn parked_at(name: &str, screen: &str) -> agent::ParkedBlock {
    let dir = test_tempdir();
    let core = core(dir.path());
    let shown = Shown::of_single_profile(ProviderKind::Codex, screen);
    let (_, session) = shown.session(&core, dir.path(), name);
    let cancel = Arc::new(AtomicBool::new(false));
    cancel_once_drawn(session.clone(), screen, cancel.clone(), UNNOTICED);
    let outcome = session.run(&core.native, "turn-1", "Report", &cancel);
    core.native.shutdown().unwrap();
    parked(outcome)
}

#[test]
fn a_codex_limit_parks_the_turn_until_its_reset() {
    let (screen, reset) = limited();
    let block = parked_at("wide", &screen);
    assert_eq!(block.reset_at_ms, Some(reset));
    assert!(block.raw_line.starts_with("■ You’ve hit your usage limit."));
}

#[test]
fn a_codex_limit_on_a_phone_sized_screen_parks_the_turn() {
    let (screen, reset) = limited();
    let narrow: Vec<String> = screen.lines().flat_map(|row| wrapped(row, 44)).collect();
    let block = parked_at("narrow", &narrow.join("\n"));
    assert_eq!(block.reset_at_ms, Some(reset));
}

/// The row as Codex wraps it at `width`: between words.
fn wrapped(row: &str, width: usize) -> Vec<String> {
    let mut rows = vec![String::new()];
    for word in row.split(' ') {
        let last = rows.last_mut().unwrap();
        if last.chars().count() + word.chars().count() < width {
            last.push_str(if last.is_empty() { "" } else { " " });
            last.push_str(word);
        } else {
            rows.push(word.to_owned());
        }
    }
    rows
}

#[test]
fn an_old_codex_limit_that_is_drawn_late_does_not_park_the_resumed_turn() {
    let dir = test_tempdir();
    let core = core(dir.path());
    let binary = claude_double(dir.path(), None, None);
    for (suffix, text) in [(".loading", LOADING), (".loaded", SCREEN)] {
        let mut path = binary.as_os_str().to_owned();
        path.push(suffix);
        fs::write(path, text).unwrap();
    }
    let mut spec = claude_spec(&core, dir.path(), binary);
    spec.provider = ProviderKind::Codex;
    spec.resume = Some("previous-session".into());
    let session = double_session(&core, "resumed", &spec, false);
    let running = AtomicBool::new(false);
    let outcome = session.run_completed(&core.native, "turn-1", "Report", &running);
    assert_eq!(outcome.unwrap().text, "claude answer");
    core.native.shutdown().unwrap();
}

#[test]
fn a_codex_limit_that_a_tool_printed_leaves_the_turn_running() {
    let (screen, _) = limited();
    let printed = screen.replace("■ You’ve hit", "  └ ■ You’ve hit");
    let shown = Shown::of_single_profile(ProviderKind::Codex, &printed);
    assert_no_blocks(&[("quoted", shown)]);
}

#[test]
fn an_idle_codex_is_reminded_of_its_open_turn() {
    let dir = test_tempdir();
    let core = core(dir.path());
    let (above, below) = SCREEN.split_once("■").unwrap();
    let input = below.split_once("›").unwrap().1;
    let status = "• Working (5s • esc to interrupt)\n\n› Ask Codex to do anything";
    let idle = format!("{above}› {}", input.trim());
    let codex = ProviderKind::Codex;
    let ended = quoting_turn(&core, dir.path(), "idle", codex, (status, &idle));
    assert_eq!(ended.result.unwrap().text, "claude answer");
    core.native.shutdown().unwrap();
}
