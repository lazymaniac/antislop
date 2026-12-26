//! Errors of the CLI's own that no rule recognises: with a fallback they end
//! the turn with their own words and record no block.

use super::*;

/// Longer than an unrecognised error takes to end a turn.
const WATCH: Duration = Duration::from_secs(4);

const ERROR: &str = "∷ API Error: 400 The gateway refused this request.\n  Ask whoever runs it.";
const JOINED: &str = "∷ API Error: 400 The gateway refused this request. Ask whoever runs it.";
const OUTPUT_ERROR: &str = "  ⎿  API Error (400) the request was refused";
const CODEX_ERROR: &str = "■ unexpected status 400 Bad Request: the gateway refused this\nrequest";
const CODEX_JOINED: &str = "■ unexpected status 400 Bad Request: the gateway refused this request";
const CODEX_PROMPT: &str = "› Ask Codex to do anything";

fn assert_raw_error(name: &str, ended: &Ended, start: &str) {
    let error = ended.error();
    let own = error.strip_prefix(EXECUTION_FAILED).expect(name);
    assert!(own.starts_with(start), "{name}: {error}");
    assert!(!error.contains("[provider_"), "{name}: {error}");
    assert_eq!(ended.block, None, "{name}");
}

/// Each screen ends its turn by itself, and nothing is typed below it.
pub(super) fn assert_raw_errors(cases: &[(&str, Shown, &str)]) {
    let dir = test_tempdir();
    let core = core(dir.path());
    for &(name, shown, start) in cases {
        let (binary, session) = shown.session(&core, dir.path(), name);
        let result = end_turn(&core, &session, "Report");
        let prompts = fs::read_to_string(binary.with_extension("prompts")).unwrap();
        let reminders = prompts.lines().count() - 1;
        let ended = retire_double(&core, name, &session, result, reminders);
        assert_raw_error(name, &ended, start);
        assert_eq!(ended.reminders, 0, "{name}");
    }
    core.native.shutdown().unwrap();
}

/// Each screen is still running a turn after [`WATCH`].
fn assert_keeps_running(cases: &[(&str, ProviderKind, String)]) {
    let cases: Vec<(&str, Shown)> = cases
        .iter()
        .map(|(name, provider, screen)| {
            let shown = Shown {
                watch: WATCH,
                ..Shown::new(*provider, screen)
            };
            (*name, shown)
        })
        .collect();
    assert_no_blocks(&cases);
}

fn claude(name: &str, output: impl AsRef<str>) -> (&str, ProviderKind, String) {
    let screen = boxed(output.as_ref(), "❯", FOOTER);
    (name, ProviderKind::Claude, screen)
}

fn codex(name: &str, output: impl AsRef<str>) -> (&str, ProviderKind, String) {
    let screen = boxed(output.as_ref(), CODEX_PROMPT, "  gpt-5 default");
    (name, ProviderKind::Codex, screen)
}

fn marked_errors() -> [(&'static str, ProviderKind, String, &'static str); 5] {
    let long = format!("∷ API Error: 400 refused{}", "\n  detail".repeat(20));
    let shown =
        |(name, provider, screen): (&'static str, _, _), start| (name, provider, screen, start);
    let bare = format!("{ERROR}\n❯");
    [
        shown(claude("notice", ERROR), JOINED),
        shown(claude("tool-row", OUTPUT_ERROR), OUTPUT_ERROR.trim()),
        shown(
            claude("long", long),
            "∷ API Error: 400 refused detail detail",
        ),
        ("ready-prompt", ProviderKind::Claude, bare, JOINED),
        shown(codex("codex", CODEX_ERROR), CODEX_JOINED),
    ]
}

#[test]
fn an_unrecognised_marked_error_ends_the_turn_with_its_own_words() {
    let errors = marked_errors();
    let cases = errors
        .each_ref()
        .map(|(name, provider, screen, start)| (*name, Shown::new(*provider, screen), *start));
    assert_raw_errors(&cases);
}

#[test]
fn a_429_text_that_no_rule_recognises_as_a_whole_ends_the_turn() {
    let unmarked = SERVER_429.trim_start_matches("∷ ");
    let screens = [
        ("tool", format!("  ⎿  {unmarked}"), "⎿  API Error"),
        (
            "empty",
            "∷ API Error: Request rejected (429) · ".to_owned(),
            "∷ API Error",
        ),
        (
            "long",
            format!("{SERVER_429}{}", "\n  and busy".repeat(6)),
            SERVER_429,
        ),
    ]
    .map(|(name, output, start)| (name, boxed(&output, "❯", FOOTER), start));
    let cases = screens.each_ref().map(|(name, screen, start)| {
        let shown = Shown::new(ProviderKind::Claude, screen);
        (*name, shown, *start)
    });
    assert_raw_errors(&cases);
}

#[test]
fn an_unrecognised_error_printed_again_after_the_prompt_ends_the_turn() {
    let screen = boxed(ERROR, "❯", FOOTER);
    let shown = Shown {
        history: Some(ERROR),
        ..Shown::new(ProviderKind::Claude, &screen)
    };
    assert_raw_errors(&[("again", shown, JOINED)]);
}

#[test]
fn a_single_profile_keeps_running_below_an_unrecognised_error() {
    let cases = marked_errors().map(|(name, provider, screen, _)| (name, provider, screen));
    let cases = cases.each_ref().map(|(name, provider, screen)| {
        let off = Shown {
            detect: false,
            watch: WATCH,
            ..Shown::new(*provider, screen)
        };
        (*name, off)
    });
    assert_no_blocks(&cases);
}

#[test]
fn an_unrecognised_error_is_not_reminded_over_and_a_single_profile_is_reminded_as_before() {
    let dir = test_tempdir();
    let core = core(dir.path());
    let above_box = boxed(ERROR, "❯", FOOTER);
    for (name, screen) in [("bare", ERROR), ("boxed", above_box.as_str())] {
        let run = |name: &str, detect| {
            Claude {
                printed: Some(screen),
                ..Default::default()
            }
            .run(&core, dir.path(), name, detect)
        };
        let on = run(name, true);
        assert_raw_error(name, &on, JOINED);
        assert!(on.error().contains("\n"), "{}", on.error());
        assert_eq!(on.reminders, 0, "{name}");

        let off = run(&format!("{name}-off"), false);
        assert_eq!(off.result.unwrap().text, "claude answer", "{name}");
        assert_eq!(off.reminders, 1, "{name}");
        assert_eq!(off.block, None, "{name}");
    }
}

#[test]
fn text_that_is_not_the_clis_own_error_keeps_the_turn_running() {
    let interrupted = "■ Conversation interrupted - tell the model what to do differently.";
    assert_keeps_running(&[
        claude("agent", "⏺ The log said ∷ API Error: 400 refused"),
        claude("dot", "● API Error: 400 refused"),
        claude(
            "continued",
            "⏺ The client printed\n  ∷ API Error: 400 refused",
        ),
        claude("tool", "  ⎿  Error: API Error: 400 refused"),
        claude("notice", "∷ Auto-update failed"),
        claude("warning", "⚠ API Error: 400 refused"),
        codex("codex-agent", "• The client printed ■ stream error"),
        codex("interrupted", interrupted),
    ]);
}

#[test]
fn an_unrecognised_error_of_a_busy_cli_or_before_more_output_keeps_the_turn_running() {
    let retry = "✻ API error · retrying in 4s · attempt 3/10";
    let interruptible = format!("{FOOTER} · esc to interrupt");
    assert_keeps_running(&[
        (
            "interruptible",
            ProviderKind::Claude,
            boxed(ERROR, "❯", &interruptible),
        ),
        claude("spinner", format!("{ERROR}\n✻ Gesticulating…")),
        claude("retrying", format!("{retry}\n{ERROR}")),
        claude("followed", format!("{ERROR}\n⏺ Connected again.")),
        claude("after-blank", format!("{ERROR}\n\n  Connected again.")),
        codex("codex-followed", format!("{CODEX_ERROR}\n• Ran cargo test")),
    ]);
}

#[test]
fn an_unrecognised_error_from_before_the_prompt_keeps_the_turn_running() {
    let input_box = format!("{RULE}\n❯\n{RULE}\n{FOOTER}");
    let replayed = Shown {
        history: Some(ERROR),
        watch: WATCH,
        ..Shown::new(ProviderKind::Claude, &input_box)
    };
    assert_no_blocks(&[("replayed", replayed)]);
}

#[test]
fn an_approval_dialog_below_an_unrecognised_error_keeps_the_turn_running() {
    let dir = test_tempdir();
    let core = core(dir.path());
    let dialog = dialog_text(include_str!(
        "../../../../tests/fixtures/approvals/claude/bash_live.txt"
    ));
    let screen = format!("{ERROR}\n{dialog}");
    let shown = Shown::new(ProviderKind::Claude, &screen);
    let (_, session) = shown.session(&core, dir.path(), "dialog");
    let asked = Arc::new(AtomicBool::new(false));
    let seen = asked.clone();
    session
        .set_approver(Arc::new(move |_, _, _| {
            seen.store(true, Ordering::SeqCst);
            Ok(approvals::Verdict::AnsweredInTerminal)
        }))
        .unwrap();
    let cancel = Arc::new(AtomicBool::new(false));
    let watcher = cancel_once_drawn(session.clone(), &screen, cancel.clone(), WATCH);
    let result = session.run(&core.native, "turn-1", "Report", &cancel);
    watcher.join().unwrap();
    let ended = retire_double(&core, "dialog", &session, result, 0);
    assert!(
        asked.load(Ordering::SeqCst),
        "the dialog was not recognised"
    );
    assert_eq!(ended.error(), mcp::CANCELLED);
    assert_eq!(ended.block, None);
}

#[test]
fn an_unrecognised_error_that_is_gone_in_time_keeps_the_turn_running() {
    let dir = test_tempdir();
    let core = core(dir.path());
    let screen = boxed(ERROR, "❯", FOOTER);
    let shown = Shown::new(ProviderKind::Claude, &screen);
    let (binary, session) = shown.session(&core, dir.path(), "gone");
    let redrawn = boxed("⏺ Connected again.", "❯", FOOTER);
    let mut path = binary.into_os_string();
    path.push(".redrawn");
    fs::write(path, format!("\x1b[2J\x1b[H{redrawn}\n")).unwrap();
    let cancel = Arc::new(AtomicBool::new(false));
    let watcher = cancel_once_drawn(session.clone(), &redrawn, cancel.clone(), WATCH);
    let result = session.run(&core.native, "turn-1", "Report", &cancel);
    watcher.join().unwrap();
    let ended = retire_double(&core, "gone", &session, result, 0);
    assert_eq!(ended.error(), mcp::CANCELLED);
    assert_eq!(ended.block, None);
}
