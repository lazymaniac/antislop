//! Which limit line ends a turn that runs: a real one does at once, a quoted
//! one only once the CLI has gone silent, and only the output's end gives a
//! reset time.

use super::*;
use jiff::{ToSpan, Zoned};

const WEEKLY: &str = "  ⎿  You've hit your weekly limit · resets 11:59pm";
const PROSE: &str = "You've hit your usage limit is the title, and the rest is the hint.";
const QUOTA_ERROR: &str = "error: quota exceeded and";
const MORE: &str = "     and the rest of the file";

/// A turn of a double that shows `worked` while it works, then `idle` at its
/// prompt until it is reminded, and records its result.
fn quoting_turn(
    core: &Arc<Core>,
    root: &Path,
    name: &str,
    provider: ProviderKind,
    (worked, idle): (&str, &str),
) -> Ended {
    let dir = root.join(name);
    fs::create_dir(&dir).unwrap();
    let binary = claude_double(&dir, None, None);
    for (suffix, text) in [
        ("wait_for_reminder", "hold"),
        ("hold_after_work", "hold"),
        ("readiness_work_signal", worked),
        ("final_output", &format!("{idle}\n")),
    ] {
        fs::write(binary.with_extension(suffix), text).unwrap();
    }
    let mut spec = claude_spec(core, &dir, binary.clone());
    spec.provider = provider;
    let session = double_session(core, name, &spec, true);
    let release = thread::spawn(move || {
        let deadline = Instant::now() + Duration::from_secs(30);
        while !binary.with_extension("working").exists() && Instant::now() < deadline {
            thread::sleep(Duration::from_millis(10));
        }
        thread::sleep(Duration::from_secs(1));
        fs::write(binary.with_extension("release_work"), "go").unwrap();
    });
    let result = end_turn(core, &session, "Report");
    release.join().unwrap();
    retire_double(core, name, &session, result, 0)
}

#[test]
fn a_quoted_limit_does_not_end_a_turn_that_goes_on() {
    let dir = test_tempdir();
    let core = core(dir.path());
    let tool_output = format!("{WEEKLY}\r\n{MORE}");
    let at_work = format!("{tool_output}\r\n✻ Thinking");
    let agy_output = format!("{QUOTA_ERROR}\r\n{MORE}");
    let (claude, agy) = (ProviderKind::Claude, ProviderKind::Agy);
    for (name, provider, shown) in [
        ("idle", claude, ("✻ Thinking", tool_output.as_str())),
        ("working", claude, (at_work.as_str(), "⏺ Done")),
        ("prose", claude, ("✻ Thinking", PROSE)),
        ("agy", agy, ("✻ Thinking", agy_output.as_str())),
    ] {
        let ended = quoting_turn(&core, dir.path(), name, provider, shown);
        assert_eq!(ended.result.expect(name).text, "claude answer", "{name}");
        assert_eq!(ended.block, None, "{name}");
    }
    core.native.shutdown().unwrap();
}

/// One turn of a kept-alive Pi that printed a limit row while it ran.
fn pi_turn(prompt: &str) -> (Result<agent::Outcome>, Option<blocks::ProviderBlock>) {
    let dir = test_tempdir();
    let core = core(dir.path());
    let row = format!("{QUOTA_ERROR}\r\n");
    fs::write(dir.path().join("during_turn.txt"), row).unwrap();
    let spec = pi_lifecycle_spec(&core, dir.path(), false);
    let session = core
        .native
        .prepare_scoped(&core, "pi-quoting", "worker:task", &spec, "")
        .unwrap();
    session.set_fallback_available(true);
    pi_fixture_handler(&session);
    let result = end_turn(&core, &session, prompt);
    let block = session.take_block();
    core.native.shutdown().unwrap();
    (result, block)
}

#[test]
fn a_limit_row_counts_for_pi_only_once_pi_has_given_up() {
    let (result, block) = pi_turn("fixture-quote");
    result.unwrap();
    assert_eq!(block, None);
    let (result, _) = pi_turn("fixture-quote fixture-unknown-error");
    let error = result.unwrap_err().to_string();
    assert!(error.contains("[provider_limit]"), "{error}");
}

/// How the turn of a double ended that answered its prompt with a screen and
/// no result. `marker` names what it does after that.
fn refused(core: &Arc<Core>, root: &Path, name: &str, shown: Shown, marker: Option<&str>) -> Ended {
    let (binary, session) = shown.session(core, root, name);
    if let Some(marker) = marker {
        fs::write(binary.with_extension(marker), "").unwrap();
    }
    let result = end_turn(core, &session, "Report");
    retire_double(core, name, &session, result, 0)
}

/// Screens whose limit is the CLI's own, each with the start of the message
/// that is stored and whether that message gives a reset time.
fn real_limits() -> Vec<(&'static str, String, &'static str, Option<bool>)> {
    let at = Zoned::now().checked_add(7.hours()).unwrap();
    let time = at.strftime("%-I:%M%P");
    let above = format!(
        "  ⎿  You've hit your weekly limit · resets {time}\n\n∷ Usage limit reached · set to continue automatically at {time}"
    );
    let footer = format!("  ⚠ Usage limit reached · limit resets {time}");
    let upgrade = format!("{WEEKLY}\n     /upgrade to increase your usage limit.\n❯");
    let codex = "■ You've hit your usage limit. Upgrade to Pro (https://openai.com/chatgpt/pricing)\ntry again at 4:00 PM.\n›";
    let recorded = captured!("claude/quota-real").to_owned();
    let menu = format!("{WEEKLY}\n❯ 1. Stop and wait for limit to reset");
    let weekly = "⎿  You've hit your weekly";
    let timed = Some(true);
    vec![
        ("plain", format!("{WEEKLY}\n❯"), weekly, timed),
        ("boxed", boxed(WEEKLY, "❯", FOOTER), weekly, timed),
        ("above-rows", boxed(&above, "❯", &footer), weekly, timed),
        ("upgrade", upgrade, weekly, timed),
        ("codex", codex.into(), "■ You've hit your usage", timed),
        // Its last row is a 5-hour limit, timed or not by the clock.
        ("recorded", recorded, "⚠ Usage limit reached", None),
        // The menu stands below the message, so its time is not read.
        ("menu", menu, weekly, Some(false)),
    ]
}

#[test]
fn a_real_limit_ends_the_running_turn_without_waiting_for_silence() {
    let dir = test_tempdir();
    let core = core(dir.path());
    for (name, screen, reason, timed) in real_limits() {
        // A CLI that keeps printing is never silent.
        let provider = match name {
            "codex" => ProviderKind::Codex,
            _ => ProviderKind::Claude,
        };
        let shown = Shown::new(provider, &screen);
        let ended = refused(&core, dir.path(), name, shown, Some("keep_drawing"));
        let error = ended.error();
        assert!(error.contains("[provider_limit]"), "{name}: {error}");
        let block = ended.block.expect(name);
        assert_eq!(block.cause, blocks::BlockCause::Quota, "{name}");
        assert!(block.reason.starts_with(reason), "{name}: {block:?}");
        if let Some(timed) = timed {
            assert_eq!(block.resets_at_ms.is_some(), timed, "{name}: {block:?}");
        }
    }
    core.native.shutdown().unwrap();
}

#[test]
fn a_limit_with_other_output_below_it_never_gives_a_reset_time() {
    let dir = test_tempdir();
    let core = core(dir.path());
    let followed = format!("{WEEKLY}\n{MORE}");
    for (name, screen, marker, ends_with, timed) in [
        ("silent", &followed, None, "[provider_limit]", false),
        (
            "exited",
            &followed,
            Some("exit_after_prompt"),
            "[process_exit]",
            false,
        ),
        (
            "last",
            &WEEKLY.to_owned(),
            Some("exit_after_prompt"),
            "[process_exit]",
            true,
        ),
    ] {
        let started = Instant::now();
        let shown = Shown::new(ProviderKind::Claude, screen);
        let ended = refused(&core, dir.path(), name, shown, marker);
        let error = ended.error();
        assert!(error.contains(ends_with), "{name}: {error}");
        assert!(name != "silent" || started.elapsed() >= Duration::from_secs(10));
        let block = ended.block.expect(name);
        assert_eq!(block.cause, blocks::BlockCause::Quota, "{name}");
        assert_eq!(block.resets_at_ms.is_some(), timed, "{name}: {block:?}");
    }
    core.native.shutdown().unwrap();
}

#[test]
fn the_silence_of_a_cli_with_an_open_dialog_ends_no_turn() {
    let dir = test_tempdir();
    let dialog = format!(
        "{WEEKLY}\n{MORE}\n{RULE}\n Bash command\n   touch notes.txt\n Do you want to proceed?\n ❯ 1. Yes\n   2. No\n\n Esc to cancel · Tab to amend"
    );
    let (core, session, keys) = session_with_dialog(dir.path(), "turn", &dialog);
    session.set_fallback_available(true);
    let asked = AtomicBool::new(false);
    session
        .set_approver(Arc::new(move |_, _, _| {
            if asked.swap(true, Ordering::SeqCst) {
                return Ok(approvals::Verdict::Choose("1".into()));
            }
            // Longer than the silence that ends a turn without a dialog.
            thread::sleep(Duration::from_secs(11));
            Ok(approvals::Verdict::AnsweredInTerminal)
        }))
        .unwrap();
    let outcome = run_turn(&core, &session).unwrap();
    assert_eq!(outcome.text, "opencode answer");
    assert_eq!(fs::read(keys).unwrap(), b"1");
    assert_eq!(session.take_block(), None);
    core.native.shutdown().unwrap();
}

#[test]
fn a_limit_shown_before_the_prompt_lends_no_reset_to_a_new_one() {
    let dir = test_tempdir();
    let core = core(dir.path());
    let at = Zoned::now().checked_add(7.hours()).unwrap();
    let time = at.strftime("%-I:%M%P");
    let earlier = format!("  ⎿  You've hit your weekly limit · resets {time}");
    // Five hours at most lie ahead of this one, so its time is not read.
    let new = format!("∷ Usage limit reached · set to continue automatically at {time}");
    let screen = format!("{new}\n❯");
    let shown = Shown {
        history: Some(&earlier),
        ..Shown::new(ProviderKind::Claude, &screen)
    };
    let (_, session) = shown.session(&core, dir.path(), "replayed");
    end_turn(&core, &session, "Report").unwrap_err();
    let block = session.take_block().unwrap();
    assert_eq!((block.reason, block.resets_at_ms), (new, None));
    core.native.shutdown().unwrap();
}
