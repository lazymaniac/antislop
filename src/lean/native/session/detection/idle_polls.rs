//! What a poll of an idle CLI reads from the terminal's scrollback.

use super::*;
use crate::lean::Core;
use crate::lean::native::Alive;
use crate::lean::native::tests::{
    FOOTER, RULE, boxed, claude_spec, core, double_session, test_tempdir,
};
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

/// A session whose CLI draws what the test leaves beside its script.
fn drawing(
    core: &Arc<Core>,
    root: &Path,
    name: &str,
    provider: ProviderKind,
) -> (PathBuf, Arc<Session>) {
    let dir = root.join(name);
    fs::create_dir(&dir).unwrap();
    let binary = dir.join(name);
    let script = "#!/bin/sh\nstty -echo\nwhile :; do\n  if [ -f \"$0.more\" ]; then cat \"$0.more\"; rm \"$0.more\"; fi\n  sleep 0.02\ndone\n";
    fs::write(&binary, script).unwrap();
    fs::set_permissions(&binary, fs::Permissions::from_mode(0o755)).unwrap();
    let binary = binary.canonicalize().unwrap();
    let mut spec = claude_spec(core, &dir, binary.clone());
    spec.provider = provider;
    (binary, double_session(core, name, &spec, true))
}

/// A running turn of such a CLI, its prompt typed into an empty terminal.
fn turn(
    core: &Arc<Core>,
    root: &Path,
    name: &str,
    provider: ProviderKind,
) -> (PathBuf, Arc<Session>) {
    let (binary, session) = drawing(core, root, name, provider);
    *session.stop_baseline.lock().unwrap() = Some(Default::default());
    let mut submission = session.submission.lock().unwrap();
    submission.write("test", || Ok(())).unwrap();
    drop(submission);
    session.mark_prompt().unwrap();
    (binary, session)
}

/// Has the CLI print `rows` and waits until it did.
fn draw(session: &Session, binary: &Path, rows: &str) {
    let before = terminal::Session::rows_stamp(&session.screen);
    let staged = binary.with_extension("staged");
    fs::write(&staged, format!("{rows}\n")).unwrap();
    fs::rename(staged, binary.with_extension("more")).unwrap();
    let last = rows.lines().last().unwrap().trim();
    let until = Instant::now() + Duration::from_secs(30);
    while terminal::Session::rows_stamp(&session.screen) == before
        || !terminal::tail(&session.screen, 40).contains(last)
        || terminal::quiet_for(&session.screen) < Duration::from_millis(100)
    {
        assert!(Instant::now() < until, "not drawn: {rows}");
        thread::sleep(Duration::from_millis(10));
    }
}

fn resize(core: &Core, name: &str) {
    core.terminal_open(name, "orchestrator", 100, 30, false)
        .unwrap();
}

/// The scrollback reads of many polls.
fn reads_of_polls(mut poll: impl FnMut()) -> usize {
    let before = terminal::Session::scrollback_read_count();
    (0..20).for_each(|_| poll());
    terminal::Session::scrollback_read_count() - before
}

/// Polls for an unrecognised error; each says whether one is being confirmed.
fn error_polls(session: &Session, confirming: bool) -> usize {
    reads_of_polls(|| assert_eq!(session.end_if_cli_gave_up("").unwrap(), confirming))
}

#[test]
fn a_cli_without_an_error_mark_is_polled_without_reading_the_scrollback() {
    let dir = test_tempdir();
    let core = core(dir.path());
    let error = "∷ API Error: 400 refused";
    let gemini =
        format!("{error}\n? for shortcuts\n{RULE}\n auto-accept edits\n > Type your message");
    let opencode = format!("{error}\n┃ \n╹▀▀▀▀");
    for (name, provider, screen) in [
        (
            "agy",
            ProviderKind::Agy,
            boxed(error, ">", "? for shortcuts"),
        ),
        ("gemini", ProviderKind::Gemini, gemini),
        ("opencode", ProviderKind::Opencode, opencode),
    ] {
        let (binary, session) = turn(&core, dir.path(), name, provider);
        draw(&session, &binary, &screen);
        assert_eq!(error_polls(&session, false), 0, "{name}");
    }
    core.native.shutdown().unwrap();
}

/// An idle CLI whose output ends with `error`: polled, left to run out of time,
/// redrawn and resized.
fn assert_read_once_per_change(
    core: &Arc<Core>,
    root: &Path,
    provider: ProviderKind,
    prompt: &str,
    error: &str,
) {
    let name = agent::name(provider);
    let (binary, session) = turn(core, root, name, provider);
    draw(&session, &binary, &boxed(error, prompt, FOOTER));
    assert_eq!(error_polls(&session, true), 1, "{name}");
    // The time runs out although nothing is read again.
    thread::sleep(BUSY_LIMIT);
    let before = terminal::Session::scrollback_read_count();
    let ended = session.end_if_cli_gave_up("").unwrap_err().to_string();
    assert!(ended.contains(error), "{name}: {ended}");
    assert_eq!(terminal::Session::scrollback_read_count(), before, "{name}");

    let connected = boxed("Connected again.", prompt, FOOTER);
    draw(&session, &binary, &connected);
    assert_eq!(error_polls(&session, false), 1, "{name}");
    resize(core, name);
    assert_eq!(error_polls(&session, false), 1, "{name}");
}

#[test]
fn an_idle_claude_or_codex_is_read_again_only_after_a_change() {
    let dir = test_tempdir();
    let core = core(dir.path());
    let (claude, codex) = (ProviderKind::Claude, ProviderKind::Codex);
    let error = "∷ API Error: 400 refused";
    assert_read_once_per_change(&core, dir.path(), claude, "❯", error);
    let error = "■ stream error: refused";
    assert_read_once_per_change(&core, dir.path(), codex, "›", error);
    core.native.shutdown().unwrap();
}

#[test]
fn a_turn_that_goes_on_below_a_quoted_limit_is_read_again_only_after_a_change() {
    let dir = test_tempdir();
    let core = core(dir.path());
    let (binary, session) = turn(&core, dir.path(), "quoted", ProviderKind::Claude);
    let quoted = "  ⎿  You've hit your weekly limit · resets 11:59pm\n     and the rest";
    draw(&session, &binary, &boxed(quoted, "❯", FOOTER));
    // Everything a poll of a running turn reads from the terminal.
    let polls = || {
        reads_of_polls(|| {
            assert_eq!(session.check_alive().unwrap(), Alive::Ready);
            let screen = session.redacted_tail();
            assert!(!session.end_if_cli_gave_up(&screen).unwrap());
        })
    };
    assert_eq!(polls(), 1);
    draw(&session, &binary, "  more of the file");
    assert_eq!(polls(), 1);
    resize(&core, "quoted");
    assert_eq!(polls(), 1);
    core.native.shutdown().unwrap();
}
