//! What a kept CLI's screen holds when the next prompt is about to be typed,
//! and which of several limit messages a block is stored from.

use super::*;
use jiff::{ToSpan, Zoned};

const MENU: &str = "1. Stop and wait for limit to reset";

fn wait_until_shown(session: &Session, text: &str) {
    let squashed = |text: &str| text.split_whitespace().collect::<String>();
    let wanted = squashed(text.trim_end().lines().last().unwrap());
    let until = Instant::now() + Duration::from_secs(30);
    while !squashed(&terminal::tail(&session.screen, 40)).contains(&wanted) {
        assert!(Instant::now() < until, "not shown: {text}");
        thread::sleep(Duration::from_millis(20));
    }
}

fn run_again(core: &Arc<Core>, session: &Arc<Session>) -> Result<agent::Outcome> {
    let cancel = AtomicBool::new(false);
    session.run_completed(&core.native, "turn-2", "Report", &cancel)
}

/// The second turn of a kept Claude that printed `after` below its first
/// result, with the number of prompts typed into it.
fn second_turn(after: &str) -> (Result<agent::Outcome>, Option<blocks::ProviderBlock>, usize) {
    let dir = test_tempdir();
    let core = core(dir.path());
    let binary = claude_double(dir.path(), None, None);
    fs::write(binary.with_extension("after_result"), format!("{after}\n")).unwrap();
    let spec = claude_spec(&core, dir.path(), binary.clone());
    let session = double_session(&core, "kept", &spec, true);
    session
        .run_completed(&core.native, "turn-1", "Report", &AtomicBool::new(false))
        .unwrap();
    wait_until_shown(&session, after);
    let result = run_again(&core, &session);
    let block = session.take_block();
    core.native.shutdown().unwrap();
    let prompts = fs::read_to_string(binary.with_extension("prompts")).unwrap();
    (result, block, prompts.lines().count())
}

#[test]
fn an_open_quota_menu_after_a_result_keeps_the_prompt_back() {
    let (result, block, prompts) = second_turn(&format!("{LIMIT}\n❯ {MENU}"));
    let error = result.unwrap_err().to_string();
    assert!(error.contains("[provider_limit]"), "{error}");
    assert_eq!(block.unwrap().cause, blocks::BlockCause::Quota);
    assert_eq!(prompts, 1);
}

const PROSE: &str = "You've hit your usage limit is the title, and the rest is the hint.";

#[test]
fn a_login_screen_or_dialog_below_a_dropped_limit_still_keeps_the_prompt_back() {
    for (screen, cause) in [
        ("Not logged in · Please run /login", "[login_required]"),
        ("Do you want to allow Bash?", "[unexpected_dialog]"),
    ] {
        let (result, _, prompts) = second_turn(&format!("{PROSE}\n{screen}"));
        let error = result.expect_err(screen).to_string();
        assert!(error.contains(cause), "{error}");
        assert_eq!(prompts, 1, "{screen}");
    }
}

/// A kept Claude whose first turn was cancelled and then printed `after`.
fn cancelled_above(core: &Arc<Core>, binary: &Path, dir: &Path, after: &str) -> Arc<Session> {
    let shown = "⏺ Looking at it";
    fs::write(binary.with_extension("after_prompt"), format!("{shown}\n")).unwrap();
    fs::write(binary.with_extension("redrawn"), format!("{after}\n")).unwrap();
    let spec = claude_spec(core, dir, binary.to_owned());
    let session = double_session(core, "cancelled", &spec, true);
    let cancel = Arc::new(AtomicBool::new(false));
    let watch = Duration::ZERO;
    let watcher = cancel_once_drawn(session.clone(), shown, cancel.clone(), watch);
    let result = session.run_completed(&core.native, "turn-1", "Report", &cancel);
    watcher.join().unwrap();
    assert_eq!(result.unwrap_err().to_string(), mcp::CANCELLED);
    wait_until_shown(&session, after);
    fs::remove_file(binary.with_extension("redrawn")).unwrap();
    session
}

#[test]
fn a_limit_quoted_in_a_cancelled_turn_does_not_leave_the_next_one_parked() {
    let dir = test_tempdir();
    let core = core(dir.path());
    let binary = claude_double(dir.path(), None, None);
    let session = cancelled_above(&core, &binary, dir.path(), PROSE);
    // As the registry does before it hands the kept CLI to the next turn.
    session.check_alive().unwrap();
    let refusal = "  ⎿  You've hit your monthly spend limit\n";
    fs::write(binary.with_extension("after_prompt"), refusal).unwrap();
    let error = run_turn(&core, &session).unwrap_err().to_string();
    assert!(error.contains("[provider_limit]"), "{error}");
    core.native.shutdown().unwrap();
}

/// An answer that holds a limit line and, below it, the menu's row.
fn answers_quoting_the_menu() -> [String; 2] {
    let answer = format!("{LIMIT}\n{MENU}");
    [format!("{answer}\n❯"), boxed(&answer, "❯", FOOTER)]
}

#[test]
fn a_menu_row_in_an_answer_left_on_screen_lets_the_prompt_be_typed() {
    for answer in answers_quoting_the_menu() {
        let (result, block, prompts) = second_turn(&answer);
        assert_eq!(result.expect(&answer).text, "claude answer");
        assert_eq!(block, None);
        assert_eq!(prompts, 2);
    }
}

#[test]
fn a_menu_row_in_replayed_history_lets_the_first_prompt_be_typed() {
    for answer in answers_quoting_the_menu() {
        let dir = test_tempdir();
        let core = core(dir.path());
        let history = format!("> earlier prompt\n{answer}");
        let binary = claude_double(dir.path(), Some(&history), None);
        let mut spec = claude_spec(&core, dir.path(), binary);
        spec.resume = Some("previous-session".into());
        let session = double_session(&core, "resumed", &spec, true);
        let outcome = run_again(&core, &session).expect(&answer);
        assert_eq!(outcome.text, "claude answer");
        assert_eq!(session.take_block(), None);
        core.native.shutdown().unwrap();
    }
}

#[test]
fn a_running_turn_keeps_the_weekly_reset_above_a_usage_limit_row() {
    let at = Zoned::now().checked_add(7.hours()).unwrap();
    let time = at.strftime("%-I:%M%P");
    let spend = "⎿  You've hit your org's monthly spend limit · ask your admin to raise it at https://claude.ai/admin-settings/usage";
    let weekly = format!("Your weekly limit resets {time}");
    let row = format!("∷ Usage limit reached · set to continue automatically at {time}");
    let screen = boxed(&format!("  {spend}\n     {weekly}\n\n{row}"), "❯", FOOTER);
    let dir = test_tempdir();
    let core = core(dir.path());
    let ended = Shown::new(ProviderKind::Claude, &screen).run(&core, dir.path(), "spend");
    let block = ended.block.expect("no block");
    assert!(
        block.reason.starts_with("⎿  You've hit your org"),
        "{block:?}"
    );
    assert!(block.reason.ends_with(&weekly), "{block:?}");
    assert!(block.resets_at_ms.is_some(), "{block:?}");
    core.native.shutdown().unwrap();
}

/// Two turns of one kept Pi that printed `after` below its first result.
fn second_pi_turn(after: &str) -> (Result<agent::Outcome>, Option<blocks::ProviderBlock>) {
    let dir = test_tempdir();
    let core = core(dir.path());
    fs::write(dir.path().join("after_result.txt"), format!("{after}\r\n")).unwrap();
    let spec = pi_lifecycle_spec(&core, dir.path(), false);
    let session = core
        .native
        .prepare_scoped(&core, "pi-kept", "worker:task", &spec, "")
        .unwrap();
    session.set_fallback_available(true);
    pi_fixture_handler(&session);
    let cancel = AtomicBool::new(false);
    session
        .run_completed(&core.native, "turn-1", "Report", &cancel)
        .unwrap();
    wait_until_shown(&session, after);
    let result = run_again(&core, &session);
    let block = session.take_block();
    core.native.shutdown().unwrap();
    (result, block)
}

#[test]
fn prose_that_starts_like_a_limit_keeps_a_kept_pi() {
    for quote in [
        "error: quota exceeded and",
        "error: quota exceeded is what Pi prints when the quota is used up.",
        "error: 429 Too Many Requests\r\nis the status the server answers with.",
    ] {
        let (result, block) = second_pi_turn(quote);
        result.expect(quote);
        assert_eq!(block, None);
    }
}
