//! Login screens and dialogs that a tool only printed, such as those in a file
//! an agent reads.

use super::*;

const PROGRESS: &str = "✽ Waddling… (9s · ↓ 320 tokens)";
/// A turn that read a recorded login screen and worked on.
const READ: &str = "⏺ Bash(cat login.txt)
  ⎿ \u{a0}=== login.txt
      Welcome to the Antigravity CLI. You are currently not signed in.
      Select login method:
     … +452 lines (ctrl+o to expand)
  ⎿ \u{a0}Allowed by auto mode";
/// Another one, caught before the input box was drawn again.
const REDRAWN: &str = "     │   How would you like to authenticate for this project?
        │
     │   ● 1. Sign in with Google
        │
     … +89 lines (ctrl+o to expand)
· Recombobulating… (6s · ↓ 214 tokens)
────────────────────────────────────────";

#[test]
fn a_login_screen_or_dialog_that_a_tool_printed_does_not_end_the_turn() {
    let claude = ProviderKind::Claude;
    let status = "  reviewers | 12:31:15\n  Sonnet 5.6 (medium reasoning)";
    let working = boxed(&format!("{READ}\n{PROGRESS}"), "❯", status);
    let answered = boxed(&format!("{READ}\n⏺ It asks for a login."), "❯", FOOTER);
    let dialog = "⏺ Bash(cat dialog.txt)\n  ⎿ \u{a0}Do you want to allow Bash?\n      1. Yes";
    let dialog = boxed(&format!("{dialog}\n{PROGRESS}"), "❯", FOOTER);
    let codex = "• Ran cat login.txt\n  └ Not logged in\n\n• Working (3s • esc to interrupt)\n\n› Ask Codex to do anything\n\n  gpt-5 · ~/project";
    let single = |screen| Shown::of_single_profile(claude, screen);
    assert_no_blocks(&[
        ("working", Shown::new(claude, &working)),
        ("working-single", single(&working)),
        ("redrawn", Shown::new(claude, REDRAWN)),
        ("redrawn-single", single(REDRAWN)),
        ("answered", single(&answered)),
        ("dialog", single(&dialog)),
        ("replayed", Shown::replayed(claude, &answered)),
        (
            "codex",
            Shown::of_single_profile(ProviderKind::Codex, codex),
        ),
    ]);
}

#[test]
fn a_login_the_cli_itself_asks_for_still_ends_the_turn() {
    let claude = ProviderKind::Claude;
    let message = boxed("  ⎿ \u{a0}Not logged in · Please run /login", "❯", FOOTER);
    let menu = "Select login method:\n\n ❯ 1. Claude account with subscription\n   2. Anthropic Console account";
    let below_answer = format!("{READ}\n⏺ It asks for a login.\n\n{menu}");
    let long = "■ Message exceeds the maximum length of 1048576 characters\n(2456553 provided).\n\n› Ask Codex to do anything\n\n  gpt-5 · ~/project";
    let dir = test_tempdir();
    let core = core(dir.path());
    for (name, provider, screen, cause) in [
        ("message", claude, message.as_str(), "[login_required]"),
        ("menu", claude, menu, "[login_required]"),
        ("below-answer", claude, &below_answer, "[login_required]"),
        ("long", ProviderKind::Codex, long, "[unexpected_dialog]"),
    ] {
        let ended = Shown::of_single_profile(provider, screen).run(&core, dir.path(), name);
        assert!(ended.error().contains(cause), "{name}: {}", ended.error());
    }
    core.native.shutdown().unwrap();
}
