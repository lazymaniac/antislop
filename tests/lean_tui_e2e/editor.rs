//! Direction dock, composer editing, literal slash text, rigor selection,
//! paste, history recall and clipboard scenarios (UI-ED-001, 002, 003, 004,
//! 005, 007).

use super::*;
use crate::support::Foreground;
use crate::support::helpers::leave_autofocused_composer;
use antislop::lean::tui::{clipboard, sanitize::sanitize, selection::TextSelection};
use base64::{Engine, engine::general_purpose::STANDARD};
use std::fs;
use std::path::Path;
#[cfg(target_os = "macos")]
use std::process::{Command, Stdio};

const CTRL_T: &[u8] = b"\x14";
const CTRL_W: &[u8] = b"\x17";
const CTRL_Y: &[u8] = b"\x19";
const CTRL_ENTER: &[u8] = b"\x1b[13;5u";
const BACKSPACE: &[u8] = b"\x7f";
const ALT_BACKSPACE: &[u8] = b"\x1b\x7f";
const ALT_ENTER: &[u8] = b"\x1b\r";
const LEFT: &[u8] = b"\x1b[D";
const RIGHT: &[u8] = b"\x1b[C";
const UP: &[u8] = b"\x1b[A";
const DOWN: &[u8] = b"\x1b[B";
const ALT_LEFT: &[u8] = b"\x1b[1;3D";
const PAGE_UP: &[u8] = b"\x1b[5~";
const ZWJ_WOMAN: &str = "\u{1f469}\u{200d}\u{1f4bb}";
const COMBINING_ACUTE: &[u8] = b"\xcc\x81";

cases! {
    ui_ed_001_dock_graphemes => ("UI-ED-001", "dock-graphemes", dock_graphemes);
    ui_ed_001_dock_ascii_compact => ("UI-ED-001", "dock-graphemes-ascii-compact", dock_graphemes_ascii_compact);
    ui_ed_002_recipients_delivery => ("UI-ED-002", "recipients-delivery-modes", recipients_delivery);
    ui_ed_002_live_pty_steer_interrupt => (
        "UI-ED-002",
        "live-pty-steer-interrupt",
        live_pty_steer_interrupt
    );
    ui_ed_003_slash_rigor_direct => ("UI-ED-003", "slash-rigor-direct", slash_rigor_direct);
    ui_ed_004_paste_images => ("UI-ED-004", "paste-sanitize-images", paste_images);
    ui_ed_005_history_recall => ("UI-ED-005", "history-recall-restart", history_recall_restart);
    ui_ed_007_selection_copy => ("UI-ED-007", "selection-copy", selection_copy);
    ui_ed_007_copy_isolation => ("UI-ED-007", "copy-isolation", copy_isolation);
    ui_ed_007_fallback_diagnostic => ("UI-ED-007", "fallback-diagnostic", fallback_diagnostic);
    ui_ed_007_osc52_size_guard => ("UI-ED-007", "osc52-size-guard", osc52_size_guard);
    ui_ed_007_selection_storage => ("UI-ED-007", "selection-storage-bounded", selection_storage_bounded);
}

// ---------------------------------------------------------------------------
// Shared helpers

fn mail_count(fixture: &Fixture, text: &str) -> usize {
    let db = fixture.db();
    let content = antislop::lean::content::Content::new(&fixture.state.join("core.db"));
    let mut statement = db
        .prepare("SELECT text FROM mail WHERE conversation_id=?1")
        .unwrap();
    statement
        .query_map([&fixture.conversation], |row| content.sql_text(row, 0))
        .unwrap()
        .map(Result::unwrap)
        .filter(|mail| mail == text)
        .count()
}

fn wait_durable(
    what: &str,
    fixture: &Fixture,
    tui: &mut Foreground,
    done: impl Fn(&Fixture) -> bool,
) {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(120);
    while !done(fixture) {
        tui.pump_for(std::time::Duration::from_millis(100));
        assert!(
            std::time::Instant::now() < deadline,
            "{what}; screen:\n{}",
            tui.display.text()
        );
    }
}

/// Dismiss the transient "workflow rigor updated" notice so the composer
/// header shows the active rigor. The notice is delivered asynchronously
/// from the request thread (`App::request`), so under load it can land
/// *after* the first Right key already dismissed it and cover the header
/// again; a single Right then waits out the full deadline on a notice that
/// is already gone from the app's perspective. Retry the dismissal (Right
/// is inert in the empty composer) until the header is really rendered.
fn rigor_header(tui: &mut Foreground, rigor: &str) {
    let want = format!("To: orchestrator · queue · {rigor}");
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(120);
    loop {
        tui.key(RIGHT);
        tui.pump_for(std::time::Duration::from_millis(200));
        if tui.display.find(&want).is_some() {
            return;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "composer header for {rigor} never rendered; screen:\n{}",
            tui.display.text()
        );
    }
}

fn focus_composer(tui: &mut Foreground) {
    tui.key(b"i");
    tui.wait_text("enter send");
}

fn send_composed(fixture: &Fixture, tui: &mut Foreground, text: &str) {
    tui.key(CTRL_ENTER);
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(120);
    while fixture.sent_count(text) != 1 {
        tui.pump_for(std::time::Duration::from_millis(100));
        assert!(
            std::time::Instant::now() < deadline,
            "composed message missing from durable history; screen:\n{}",
            tui.display.text()
        );
    }
    return_to_dock(tui);
}

/// A durable send wakes the orchestrator and the frontend follows the live
/// session into the workbench. Esc and Ctrl+] walk it back to the dock so the
/// next composer interaction lands on the conversation surface. The send's
/// SendResult update opens that workbench on the frontend's own schedule, so
/// a transition still in flight can land after the dock check below and leave
/// the test on the workbench while it believes it is at the dock; the next
/// keys would then route through the workbench instead of the composer (a
/// Ctrl+R there does not open the recipient picker).
/// A short settle window before accepting the dock absorbs that transition.
/// Each look waits until the frontend has drawn every key sent to it, so a
/// slow machine does not use up the tries.
fn return_to_dock(tui: &mut Foreground) {
    let workbench_visible = |tui: &Foreground| {
        tui.display.find("focus terminal").is_some() || tui.display.find("tab panes").is_some()
    };
    for _ in 0..4 {
        tui.settle();
        if !workbench_visible(tui) {
            tui.pump_for(std::time::Duration::from_millis(300));
            if !workbench_visible(tui) {
                return;
            }
        }
        tui.key(b"\x1d"); // Ctrl+] leaves a focused native CLI input
        tui.key(b"\x1b"); // Esc returns from the workbench
    }
    tui.settle();
    assert!(
        !workbench_visible(tui),
        "workbench did not return to the dock; screen:\n{}",
        tui.display.text()
    );
}

/// Decode every complete OSC 52 clipboard payload on the wire.
fn osc52_payloads(raw: &[u8]) -> Vec<String> {
    let mut payloads = Vec::new();
    let mut index = 0;
    while let Some(offset) = raw[index..]
        .windows(7)
        .position(|window| window == b"\x1b]52;c;")
    {
        let start = index + offset + 7;
        let Some(end) = raw[start..].iter().position(|byte| *byte == 0x07) else {
            break;
        };
        let decoded = STANDARD
            .decode(&raw[start..start + end])
            .map(|bytes| String::from_utf8_lossy(&bytes).into_owned())
            .unwrap_or_default();
        payloads.push(decoded);
        index = start + end + 1;
    }
    payloads
}

fn wait_copy(tui: &mut Foreground, after: usize) -> String {
    tui.wait_for("a copy key produced an OSC 52 payload", |display| {
        !osc52_payloads(&display.raw[after..]).is_empty()
    });
    let payloads = osc52_payloads(&tui.display.raw[after..]);
    assert_eq!(payloads.len(), 1, "expected exactly one copy: {payloads:?}");
    payloads.into_iter().next().unwrap()
}

/// Assert a copy key emits no new OSC 52 payload while frames keep advancing.
fn assert_no_copy(tui: &mut Foreground, after: usize) {
    tui.pump_for(std::time::Duration::from_millis(600));
    let payloads = osc52_payloads(&tui.display.raw[after..]);
    assert!(
        payloads.is_empty(),
        "unexpected clipboard copy: {payloads:?}"
    );
}

/// The composer line currently holding the visible editing cursor.
fn composer_line(display: &Display) -> String {
    let (_, row, _) = display.cursor();
    row_text(display, row as usize)
}

fn row_text(display: &Display, row: usize) -> String {
    let mut cells: Vec<_> = display
        .cells()
        .into_iter()
        .filter(|cell| cell.y == row && cell.continuation_of.is_none())
        .collect();
    cells.sort_by_key(|cell| cell.x);
    cells
        .iter()
        .map(|cell| cell.text.as_str())
        .collect::<Vec<_>>()
        .join("")
}

fn reversed_cells(display: &Display) -> Vec<(usize, usize, String)> {
    let cells = display.cells();
    let mode_badge_row = cells.iter().map(|cell| cell.y).max().unwrap_or(0);
    cells
        .into_iter()
        .filter(|cell| cell.y != mode_badge_row)
        .filter(|cell| cell.continuation_of.is_none() && cell.style.reverse())
        .map(|cell| (cell.x, cell.y, cell.text.clone()))
        .collect()
}

fn seed_user_message(store: &antislop::lean::store::Store, conversation: &str, text: &str) {
    store
        .append_event(
            conversation,
            None,
            None,
            "message",
            &json!({ "author": "user", "text": text }),
        )
        .unwrap();
}

fn encode_image(format: image::ImageFormat) -> Vec<u8> {
    let image = image::RgbaImage::from_pixel(2, 2, image::Rgba([9, 200, 40, 255]));
    let mut cursor = std::io::Cursor::new(Vec::new());
    let dynamic = match format {
        image::ImageFormat::Jpeg => image::DynamicImage::ImageRgba8(image).to_rgb8().into(),
        _ => image::DynamicImage::ImageRgba8(image),
    };
    dynamic.write_to(&mut cursor, format).unwrap();
    cursor.into_inner()
}

/// Prepend an owned fixture directory to the launched frontend's PATH.
fn prepend_path(command: &mut portable_pty::CommandBuilder, directory: &Path) {
    let inherited = std::env::var("PATH").unwrap_or_default();
    command.env("PATH", format!("{}:{inherited}", directory.display()));
}

fn write_executable(path: &Path, script: &str) {
    std::fs::write(path, script).unwrap();
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
}

// ---------------------------------------------------------------------------
// UI-ED-001: Direction Dock Focus, Multi-Line Editing & Grapheme-Cluster Safety

fn dock_graphemes() {
    let mut fixture = Fixture::new(|_, _| {});
    let mut tui = fixture.foreground(160, 50, Keyboard::Enhanced);
    leave_autofocused_composer(&mut tui);
    tui.wait_text("i type");
    tui.assert_active();
    focus_composer(&mut tui);
    tui.wait_text("To: orchestrator");

    // Type a combining-diacritic word, then Backspace over the composed glyph.
    tui.key("wip cafe".as_bytes());
    tui.key(COMBINING_ACUTE);
    let cafe = "wip caf\u{65}\u{301}";
    tui.wait_text(cafe);
    tui.key(BACKSPACE);
    tui.wait_for("Backspace removed the whole combining glyph", |display| {
        display.find("wip caf").is_some() && display.find(cafe).is_none()
    });

    // Ctrl+W removes the trailing word only.
    tui.key(" junk".as_bytes());
    tui.key(CTRL_W);
    tui.wait_for("Ctrl+W removed junk", |display| {
        display.find("wip caf").is_some() && display.find("junk").is_none()
    });

    // Ctrl+J newline, ZWJ deletion and re-entry, wide CJK characters.
    tui.key(b"\n");
    tui.key(ZWJ_WOMAN.as_bytes());
    tui.wait_text(ZWJ_WOMAN);
    tui.key(BACKSPACE);
    tui.wait_for("Backspace removed the whole ZWJ sequence", |display| {
        display.find(ZWJ_WOMAN).is_none()
    });
    tui.key(ZWJ_WOMAN.as_bytes());
    tui.key("界".as_bytes());
    tui.wait_text(&format!("{ZWJ_WOMAN}界"));

    // Alt+Enter newline plus CJK wide characters.
    tui.key(ALT_ENTER);
    tui.key("日本語".as_bytes());
    let (cjk_x, cjk_y) = tui.wait_text("日本語");
    assert!(
        tui.display
            .cells()
            .iter()
            .any(|cell| cell.x == cjk_x as usize
                && cell.y == cjk_y as usize
                && cell.text == "日"
                && cell.width == 2),
        "CJK glyph did not occupy a wide cell"
    );

    // Cursor exercise: word left, line start, character moves stay in bounds.
    tui.key(ALT_LEFT);
    tui.key(LEFT);
    tui.key(b"\x01"); // Ctrl+A: home
    for _ in 0..3 {
        tui.key(RIGHT);
    }
    tui.key(ALT_LEFT);
    tui.key(UP);
    tui.key(DOWN);
    tui.key(b"\x05"); // Ctrl+E: end
    let (cursor_x, _, visible) = tui.display.cursor();
    assert!(visible, "composer cursor disappeared");
    assert!(cursor_x < 160, "cursor rendered out of bounds: {cursor_x}");

    // Esc leaves the dock keeping the exact draft and cursor; `i` returns.
    tui.pump_for(std::time::Duration::from_millis(300));
    let before = tui.display.cursor();
    tui.key(b"\x1b");
    tui.wait_for("dock released the composer", |display| {
        display.find("i type").is_some()
    });
    focus_composer(&mut tui);
    tui.pump_for(std::time::Duration::from_millis(300));
    let after = tui.display.cursor();
    assert_eq!(before, after, "cursor position not preserved across Esc");
    tui.wait_text("wip caf");
    tui.wait_text(ZWJ_WOMAN);

    // Ctrl+W skips trailing whitespace and removes one word, keeping the
    // separating space behind: the durable draft carries that space.
    let draft = format!("wip caf \n{ZWJ_WOMAN}界\n日本語");
    send_composed(&fixture, &mut tui, &draft);
    tui.key(b"\x03");
    tui.assert_restored();
    drop(tui);
    fixture.stop();
}

fn dock_graphemes_ascii_compact() {
    let mut fixture = Fixture::new(|_, _| {});
    let mut tui = fixture.foreground_with(40, 12, Keyboard::Enhanced, |command| {
        command.env("NO_COLOR", "1");
        command.env("ANTISLOP_ASCII", "1");
    });
    leave_autofocused_composer(&mut tui);
    tui.wait_text("i type");
    tui.assert_active();
    focus_composer(&mut tui);

    // Composed glyph deletion and ZWJ handling under monochrome ASCII chrome.
    tui.key("e\u{301}x ".as_bytes());
    tui.wait_text("e\u{301}x");
    tui.key(BACKSPACE);
    tui.key(b"x");
    tui.wait_text("e\u{301}xx");
    tui.key(ALT_ENTER);
    tui.key(ZWJ_WOMAN.as_bytes());
    tui.wait_text(ZWJ_WOMAN);
    tui.key(BACKSPACE);
    tui.wait_for("ZWJ sequence deleted at compact size", |display| {
        display.find(ZWJ_WOMAN).is_none()
    });
    tui.key("日本語".as_bytes());
    tui.wait_text("日本語");

    // Esc keeps the draft; `i` returns and the durable result is exact.
    tui.key(b"\x1b");
    tui.wait_for("compact dock released the composer", |display| {
        display.find("i type").is_some()
    });
    focus_composer(&mut tui);
    tui.wait_text("日本語");
    let draft = "e\u{301}xx\n日本語";
    send_composed(&fixture, &mut tui, draft);
    tui.key(b"\x03");
    tui.assert_restored();
    drop(tui);
    fixture.stop();
}

// ---------------------------------------------------------------------------
// UI-ED-002: Addressing, Broadcast (@all) & Delivery Modes

fn recipients_delivery() {
    let mut fixture = Fixture::configured(
        |_, project| {
            std::fs::write(
                project.join("shot.png"),
                encode_image(image::ImageFormat::Png),
            )
            .unwrap();
        },
        |store, conversation| {
            // A planned worker gives the broadcast a real recipient without
            // needing a running orchestration engine.
            let spec = json!({
                "id": "ed-fixture", "title": "Editor fixture task",
                "goal": "Check the dock", "kind": "analysis", "change_kind": "none"
            });
            store
                .add_plan(conversation, std::slice::from_ref(&spec))
                .unwrap();
        },
    );
    let mut tui = fixture.foreground(120, 40, Keyboard::Enhanced);
    leave_autofocused_composer(&mut tui);
    focus_composer(&mut tui);

    // Ctrl+R opens the Recipient picker; select the broadcast.
    tui.key(helpers::CTRL_R);
    tui.wait_text("message recipient");
    tui.key(DOWN);
    tui.key(b"\r");
    tui.wait_text("To: all");

    // Ctrl+T cycles the delivery mode and the header reflects each mode.
    // The picker already inserted the "@all " prefix with its trailing space.
    tui.key("hello crew".as_bytes());
    tui.key(CTRL_T);
    tui.wait_text("To: all · steer");
    tui.key(CTRL_T);
    tui.wait_text("To: all · interrupt");
    tui.key(CTRL_T);
    tui.wait_text("To: all · queue");

    // Steer toward a worker without a live runtime surfaces the raw delivery
    // diagnostic and keeps the draft, without producing a durable mail row.
    // Steer delivery never reaches the daemon here, so nothing wakes up.
    tui.key(CTRL_T);
    tui.wait_text("To: all · steer");
    tui.key(CTRL_ENTER);
    tui.wait_text("(draft restored)");
    tui.wait_text("@all hello crew");
    assert_eq!(mail_count(&fixture, "hello crew"), 0);

    // An image in Steer mode is blocked with an explanatory notice, keeping
    // both the draft text and the attachment.
    tui.paste(&fixture.project.join("shot.png").display().to_string());
    tui.wait_text("1 image(s)");
    tui.key(CTRL_ENTER);
    tui.wait_text("Images use queue delivery");
    tui.wait_text("@all hello crew");
    assert_eq!(fixture.sent_count("@all hello crew"), 0);
    // Detach the image so the final Queue send is a plain addressed broadcast.
    tui.key(ALT_BACKSPACE);
    tui.wait_text("Removed image shot.png");

    // Queue delivery accepts the addressed broadcast and persists it as
    // durable worker mail; this is the distinct durable effect of the mode.
    // A cursor move clears the blocking notice so the header shows the mode.
    tui.key(RIGHT);
    tui.wait_text("To: all · steer");
    tui.key(CTRL_T);
    tui.wait_text("To: all · interrupt");
    tui.key(CTRL_T);
    tui.wait_text("To: all · queue");
    tui.key(CTRL_ENTER);
    wait_durable(
        "broadcast missing from durable mail",
        &fixture,
        &mut tui,
        |fixture| mail_count(fixture, "hello crew") == 1,
    );
    tui.key(b"\x03");
    tui.assert_restored();
    drop(tui);
    fixture.stop();
}

fn live_pty_steer_interrupt() {
    let mut fixture = Fixture::configured(
        |root, _| {
            providers::install_interactive_pty_provider(root);
        },
        |_, _| {},
    );
    let root = fixture.state.parent().unwrap().to_path_buf();
    let events_log = root.join("pty-events.log");
    let mut tui = fixture.foreground(140, 40, Keyboard::Enhanced);
    leave_autofocused_composer(&mut tui);
    tui.assert_active();

    // Wake the orchestrator so interactive-pty.py is running on a live PTY.
    focus_composer(&mut tui);
    tui.key("wake live orchestrator".as_bytes());
    send_composed(&fixture, &mut tui, "wake live orchestrator");
    wait_durable(
        "interactive PTY provider received initial turn prompt",
        &fixture,
        &mut tui,
        |fixture| {
            fixture.provider_started()
                && std::fs::read_to_string(&events_log)
                    .map(|body| body.contains("wake live orchestrator"))
                    .unwrap_or(false)
        },
    );

    // Steer the live running PTY turn via the recipient picker.
    return_to_dock(&mut tui);
    focus_composer(&mut tui);
    tui.key(helpers::CTRL_R);
    tui.wait_text("message recipient");
    tui.key(b"orchestrator");
    tui.key(helpers::ENTER);
    tui.wait_for(
        "recipient picker closed after selecting orchestrator",
        |display| display.find("message recipient").is_none(),
    );
    tui.key(b"live steer payload");
    tui.key(CTRL_T);
    tui.wait_text("To: orchestrator · steer");
    tui.key(CTRL_ENTER);
    wait_durable(
        "live steer payload delivered to running PTY and marked steered",
        &fixture,
        &mut tui,
        |fixture| {
            let logged = std::fs::read_to_string(&events_log)
                .map(|body| body.contains("live steer payload"))
                .unwrap_or(false);
            logged && steered_mail_count(fixture, "live steer payload") == 1
        },
    );

    // Interrupt and steer the live running PTY turn; ESC precedes the steered text.
    // return_to_dock settles the steer send's asynchronous workbench transition.
    return_to_dock(&mut tui);
    focus_composer(&mut tui);
    tui.key(helpers::CTRL_R);
    tui.wait_text("message recipient");
    tui.key(b"orchestrator");
    tui.key(helpers::ENTER);
    tui.wait_for("recipient picker closed for interrupt", |display| {
        display.find("message recipient").is_none()
    });
    tui.key(b"live interrupt payload");
    // Session delivery mode is still Steer; one Ctrl+T advances to Interrupt.
    tui.key(CTRL_T);
    tui.wait_text("To: orchestrator · interrupt");
    tui.key(CTRL_ENTER);
    wait_durable(
        "live interrupt ESC + payload delivered to running PTY and marked steered",
        &fixture,
        &mut tui,
        |fixture| {
            let logged = std::fs::read_to_string(&events_log)
                .map(|body| body.contains("KEY:ESC") && body.contains("live interrupt payload"))
                .unwrap_or(false);
            logged && steered_mail_count(fixture, "live interrupt payload") == 1
        },
    );

    // Signal the interactive PTY provider to exit cleanly before teardown.
    std::fs::write(root.join("pty-exit"), "stop").unwrap();
    tui.key(b"\x03");
    tui.assert_restored();
    drop(tui);
    fixture.stop();
}

fn steered_mail_count(fixture: &Fixture, text: &str) -> usize {
    let db = fixture.db();
    let content = antislop::lean::content::Content::new(&fixture.state.join("core.db"));
    let mut statement = db
        .prepare("SELECT text FROM mail WHERE conversation_id=?1 AND delivered_turn IS NOT NULL")
        .unwrap();
    statement
        .query_map([&fixture.conversation], |row| content.sql_text(row, 0))
        .unwrap()
        .map(Result::unwrap)
        .filter(|mail| mail == text)
        .count()
}

// ---------------------------------------------------------------------------
// UI-ED-003: Rigor / Direct Execution Selection

fn latest_team_selected(fixture: &Fixture) -> Option<String> {
    let db = fixture.db();
    let payload: String = db
        .query_row(
            "SELECT payload FROM events WHERE conversation_id=?1 AND kind='team_selected' ORDER BY seq DESC LIMIT 1",
            [&fixture.conversation],
            |row| row.get(0),
        )
        .ok()?;
    let value: serde_json::Value = serde_json::from_str(&payload).ok()?;
    value["team"].as_str().map(str::to_owned)
}

fn task_exists(fixture: &Fixture, task_id: &str) -> bool {
    let db = fixture.db();
    let count: i64 = db
        .query_row(
            "SELECT COUNT(*) FROM tasks WHERE conversation_id=?1 AND json_extract(spec, '$.id')=?2",
            rusqlite::params![&fixture.conversation, task_id],
            |row| row.get(0),
        )
        .unwrap();
    count > 0
}

fn slash_rigor_direct() {
    let mut fixture = Fixture::new(|store, conversation| {
        store
            .append_event(
                conversation,
                None,
                None,
                "team_selected",
                &json!({
                    "team": "security-fix",
                    "origin": "planner",
                    "reason": "touches auth boundary"
                }),
            )
            .unwrap();
    });
    let mut tui = fixture.foreground(140, 40, Keyboard::Enhanced);
    leave_autofocused_composer(&mut tui);
    tui.assert_active();

    // '/' is ordinary text in the composer: it opens no picker and an
    // unmatched /nonexistent-command stays literal.
    focus_composer(&mut tui);
    tui.key(b"/nonexistent-command");
    tui.wait_for("slash text inserted literally", |display| {
        display.find("slash commands (/)").is_none()
            && composer_line(display).contains("/nonexistent-command")
    });
    tui.key(b"\x15"); // Ctrl+U
    tui.wait_for("literal slash draft cleared", |display| {
        display.find("/nonexistent-command").is_none()
    });
    helpers::escape(&mut tui);

    // `M` opens the rigor picker with the orchestrator recommendation banner.
    tui.key(b"M");
    tui.wait_text("Recommended rigor");
    tui.wait_text("Orchestrator recommends: security-fix");
    tui.wait_text("Reason: touches auth boundary");

    // Select the first rigor (`small-change`) from the rigor picker.
    tui.key(b"small-change");
    tui.key(helpers::ENTER);
    wait_durable(
        "small-change persisted via the rigor picker",
        &fixture,
        &mut tui,
        |fixture| latest_team_selected(fixture).as_deref() == Some("small-change"),
    );
    // Clear the transient status notice so the composer header shows the active rigor.
    focus_composer(&mut tui);
    rigor_header(&mut tui, "small-change");
    helpers::escape(&mut tui);

    // Cycle and select the remaining 7 rigors via M (all 8 rigors covered).
    for rigor in [
        "feature",
        "refactoring",
        "security-fix",
        "code-review",
        "no-quality-gates",
        "research",
        "document",
    ] {
        tui.key(b"M");
        tui.wait_text("workflow rigor");
        tui.key(rigor.as_bytes());
        tui.key(helpers::ENTER);
        wait_durable(
            &format!("{rigor} persisted via M"),
            &fixture,
            &mut tui,
            |fixture| latest_team_selected(fixture).as_deref() == Some(rigor),
        );
        focus_composer(&mut tui);
        rigor_header(&mut tui, rigor);
        helpers::escape(&mut tui);
    }

    // Type `/direct`, verify the `Direct execution · document` header and
    // submit a direct request.
    focus_composer(&mut tui);
    tui.key(b"/direct patch readme");
    tui.wait_text("Direct execution · document");
    tui.key(CTRL_ENTER);
    wait_durable(
        "direct execution created durable direct-1 task",
        &fixture,
        &mut tui,
        |fixture| task_exists(fixture, "direct-1") && fixture.sent_count("patch readme") == 1,
    );

    tui.key(b"\x03");
    tui.assert_restored();
    drop(tui);
    fixture.stop();
}

// ---------------------------------------------------------------------------
// UI-ED-004: Large Paste, Sanitization & Image Attachments

fn paste_images() {
    let root_images = |root: &Path, project: &Path| {
        std::fs::create_dir_all(root.join("bin")).unwrap();
        let png = encode_image(image::ImageFormat::Png);
        std::fs::write(project.join("shot one.png"), &png).unwrap();
        std::fs::write(
            project.join("frame.webp"),
            encode_image(image::ImageFormat::WebP),
        )
        .unwrap();
        std::fs::write(
            project.join("clip.jpg"),
            encode_image(image::ImageFormat::Jpeg),
        )
        .unwrap();
        std::fs::write(project.join("broken.png"), b"definitely not an image").unwrap();
        std::fs::write(project.join("huge.png"), vec![0u8; 21 * 1024 * 1024]).unwrap();
        // The macOS clipboard image path shells out to `osascript`; the fixture
        // exposes a deterministic clipboard holding the PNG above.
        #[cfg(target_os = "macos")]
        write_executable(
            &root.join("bin/osascript"),
            &format!(
                "#!/bin/sh\ncat {}\n",
                shell_quote(&project.join("shot one.png").display().to_string())
            ),
        );
        #[cfg(target_os = "linux")]
        write_executable(
            &root.join("bin/wl-paste"),
            &format!(
                r#"#!/bin/sh
case "$*" in
  *image/png*) cat {} ;;
  *) exit 1 ;;
esac
"#,
                shell_quote(&project.join("shot one.png").display().to_string())
            ),
        );
    };
    let mut fixture = Fixture::configured(root_images, |_, _| {});
    let root = fixture.state.parent().unwrap().to_path_buf();
    let mut tui = fixture.foreground_with(140, 40, Keyboard::Enhanced, |command| {
        prepend_path(command, &root.join("bin"));
    });
    leave_autofocused_composer(&mut tui);
    tui.wait_text("i type");
    focus_composer(&mut tui);

    // Dropped image paths attach, deduplicate, and count in the dock meta.
    // Every image step runs before the durable send below, because the send
    // wakes the orchestrator and the frontend follows the session.
    tui.key("keep me".as_bytes());
    tui.paste(&fixture.project.join("shot one.png").display().to_string());
    tui.wait_text("Attached shot one.png · 1 image(s)");
    let uri = format!(
        "file://{}",
        fixture
            .project
            .join("shot one.png")
            .display()
            .to_string()
            .replace(' ', "%20")
    );
    tui.paste(&uri);
    tui.wait_text("Attached shot one.png · 1 image(s)");
    // Alt+Backspace removes the newest attachment; a fresh attach proves the
    // duplicate URI drop above did not create a second entry.
    tui.key(ALT_BACKSPACE);
    tui.wait_text("Removed image shot one.png");
    tui.paste(&fixture.project.join("frame.webp").display().to_string());
    tui.wait_text("Attached frame.webp · 1 image(s)");
    tui.paste(&fixture.project.join("clip.jpg").display().to_string());
    tui.wait_text("Attached clip.jpg · 2 image(s)");

    // Corrupt and oversized inputs surface clear errors, preserving draft and
    // the valid attachments.
    tui.paste(&fixture.project.join("broken.png").display().to_string());
    tui.wait_text("Image attachment failed");
    tui.paste(&fixture.project.join("huge.png").display().to_string());
    tui.wait_text("exceeds the 20 MiB");
    tui.wait_text("keep me");
    assert_eq!(fixture.sent_count("keep me"), 0);

    // The fixture clipboard image attaches through the Ctrl+V path and
    // detaches again, leaving no attachment for the durable send below.
    tui.key(b"\x16");
    tui.wait_text("Attached");
    tui.wait_text("3 image(s)");
    tui.wait_text("keep me");
    for _ in 0..3 {
        tui.key(ALT_BACKSPACE);
        tui.pump_for(std::time::Duration::from_millis(150));
    }
    tui.key(RIGHT);
    tui.wait_text("To: orchestrator · queue");

    // Clear the scratch draft with grapheme-safe backspaces, then insert the
    // 64 KiB paste with CRLF endings and raw ANSI/OSC sequences.
    for _ in 0.."keep me".chars().count() {
        tui.key(BACKSPACE);
    }
    tui.wait_for("scratch draft cleared", |display| {
        display.find("keep me").is_none()
    });
    let mut raw = String::from("PASTE-START-64K\r\n");
    for line in 0..1500 {
        raw.push_str(&format!(
            "line {line:04} \x1b[31mred{line:04}\x1b[0m \x1b]52;c;aGV5bGluZQ==\x07 tail {line:04}\r\n"
        ));
    }
    raw.push_str("PASTE-END-64K");
    assert!(raw.len() > 64 * 1024, "paste fixture must exceed 64 KiB");
    let expected = sanitize(&raw.replace("\r\n", "\n").replace('\r', "\n"));
    assert!(!expected.contains('\x1b') && !expected.contains('\r'));
    tui.paste(&raw);
    tui.wait_text("PASTE-END-64K");
    send_composed(&fixture, &mut tui, &expected);
    tui.key(b"\x03");
    tui.assert_restored();
    drop(tui);
    fixture.stop();
}

fn shell_quote(path: &str) -> String {
    format!("'{}'", path.replace('\'', "'\\''"))
}

// ---------------------------------------------------------------------------
// UI-ED-005: Sent Message History Recall & Persistence Across Restarts

fn history_entries(state: &Path) -> Vec<String> {
    let connection = rusqlite::Connection::open_with_flags(
        state.join("input-history.db"),
        rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
    )
    .unwrap();
    let mut statement = connection
        .prepare("SELECT text FROM input_history ORDER BY id")
        .unwrap();
    statement
        .query_map([], |row| row.get(0))
        .unwrap()
        .collect::<Result<Vec<_>, _>>()
        .unwrap()
}

fn history_recall_restart() {
    let mut fixture = Fixture::new(|_, _| {});
    let mut tui = fixture.foreground(110, 30, Keyboard::Enhanced);
    leave_autofocused_composer(&mut tui);
    tui.wait_text("i type");
    for message in ["msg 1", "msg 2", "msg 3"] {
        focus_composer(&mut tui);
        tui.key(message.as_bytes());
        send_composed(&fixture, &mut tui, message);
    }
    // Let the orchestrated session settle so the recall walk runs on a stable
    // conversation surface.
    tui.pump_for(std::time::Duration::from_millis(1500));
    return_to_dock(&mut tui);
    focus_composer(&mut tui);

    // Type an unsent draft, then walk the recall stack from the first row.
    tui.key("work in progress".as_bytes());
    tui.key(UP);
    tui.wait_for("recall shows msg 3 in the composer", |display| {
        composer_line(display).contains("msg 3")
    });
    tui.key(UP);
    tui.wait_for("recall shows msg 2 in the composer", |display| {
        composer_line(display).contains("msg 2")
    });
    tui.key(UP);
    tui.wait_for("recall shows msg 1 in the composer", |display| {
        composer_line(display).contains("msg 1")
    });
    tui.key(DOWN);
    tui.wait_for("recall steps back to msg 2", |display| {
        composer_line(display).contains("msg 2") && !composer_line(display).contains("msg 1")
    });
    tui.key(DOWN);
    tui.key(DOWN);
    tui.wait_for("bottom of the recall stack restores the draft", |display| {
        composer_line(display).contains("work in progress")
    });

    // Esc while recalling also restores the unsent draft; Esc leaves the dock,
    // so `i` returns to observe the restored text.
    tui.key(UP);
    tui.wait_for("recall active again", |display| {
        composer_line(display).contains("msg 3")
    });
    tui.key(b"\x1b");
    return_to_dock(&mut tui);
    focus_composer(&mut tui);
    tui.wait_for("Esc restored the draft", |display| {
        composer_line(display).contains("work in progress")
    });
    assert_eq!(history_entries(&fixture.state), ["msg 1", "msg 2", "msg 3"]);

    // A restarted frontend loads the same per-project history.
    drop(tui);
    let mut tui = fixture.foreground(110, 30, Keyboard::Enhanced);
    tui.wait_text("i type");
    tui.pump_for(std::time::Duration::from_millis(1000));
    return_to_dock(&mut tui);
    focus_composer(&mut tui);
    tui.key(UP);
    tui.wait_for("restart recalls msg 3 in the composer", |display| {
        composer_line(display).contains("msg 3")
    });
    tui.key(b"\x03");
    tui.assert_restored();
    drop(tui);
    fixture.stop();
}

// ---------------------------------------------------------------------------
// UI-ED-007: Viewport Text Selection & Clipboard Copy

fn seed_selection_transcript(store: &antislop::lean::store::Store, conversation: &str) {
    for index in 1..=8 {
        seed_user_message(
            store,
            conversation,
            &format!("filler witness line {index} of eight"),
        );
    }
    // The newest message anchors the bottom of the transcript and carries a
    // ZWJ sequence, a combining mark and wide CJK glyphs for the drag.
    seed_user_message(
        store,
        conversation,
        &format!("alpha {ZWJ_WOMAN} selection witness line"),
    );
}

fn drag_select(tui: &mut Foreground, from: (u16, u16), to: (u16, u16)) {
    tui.mouse(0, from.0, from.1, true);
    tui.mouse(0, to.0, to.1, true);
    tui.mouse(0, to.0, to.1, false);
}

/// The selectable transcript lives in the workbench conversation tab; the
/// unfocused dock's `w` opens the session workbench and "3" its tab.
fn open_conversation_workbench(tui: &mut Foreground) {
    tui.key(b"w");
    tui.wait_text("Conversation");
    tui.key(b"3");
    tui.wait_text("1 Summary");
}

fn wait_body_below_header_title(tui: &mut Foreground, text: &str) -> (u16, u16) {
    let (x, y) = wait_stable_text(tui, &format!("▌ {text}"));
    (x + 2, y)
}

/// Wait for text whose position has settled: a tab switch can render the same
/// string at a different coordinate before the transcript layout lands.
fn wait_stable_text(tui: &mut Foreground, text: &str) -> (u16, u16) {
    let mut last = tui.wait_body_text(text);
    for _ in 0..30 {
        tui.pump_for(std::time::Duration::from_millis(100));
        let now = tui.wait_body_text(text);
        if now == last {
            return now;
        }
        last = now;
    }
    last
}

fn selection_copy() {
    let mut fixture = Fixture::new(|store, conversation| {
        seed_selection_transcript(store, conversation);
    });
    let mut tui = fixture.foreground(160, 24, Keyboard::Enhanced);
    tui.wait_text("i type");
    open_conversation_workbench(&mut tui);
    let marker = format!("alpha {ZWJ_WOMAN} selection witness line");
    let (x, y) = wait_stable_text(&mut tui, &marker);

    // Drag from the exact glyph start across the line and into its padding.
    drag_select(&mut tui, (x, y), (x.saturating_add(40), y));
    tui.wait_for("drag highlighted the line", |display| {
        !reversed_cells(display).is_empty()
    });
    let highlighted: Vec<String> = reversed_cells(&tui.display)
        .into_iter()
        .filter(|(_, row, _)| *row == y as usize)
        .map(|(_, _, text)| text)
        .collect();
    assert!(
        highlighted.iter().any(|text| text == ZWJ_WOMAN),
        "the ZWJ grapheme cell was not highlighted: {highlighted:?}"
    );
    let cells = tui.display.cells();
    let zwj_cell = cells
        .iter()
        .find(|cell| cell.text == ZWJ_WOMAN && cell.y == y as usize)
        .expect("the ZWJ grapheme did not render as one cell");
    assert_eq!(zwj_cell.width, 2, "the ZWJ grapheme is not a wide cell");
    assert!(
        tui.display
            .cells()
            .iter()
            .any(|cell| cell.continuation_of == Some(zwj_cell.x) && cell.y == y as usize),
        "the ZWJ grapheme lost its wide-cell continuation"
    );

    // y copies the exact visible text with trailing padding trimmed.
    let before = tui.display.raw.len();
    tui.key(b"y");
    let payload = wait_copy(&mut tui, before);
    assert_eq!(payload, marker);

    // Double-click selects exactly the word under the cursor.
    let (word_x, word_y) = tui.wait_text("selection");
    tui.click(word_x, word_y);
    tui.click(word_x, word_y);
    tui.wait_for("double-click highlighted the word", |display| {
        let highlighted = reversed_cells(display);
        !highlighted.is_empty()
            && highlighted
                .iter()
                .all(|(_, row, _)| *row == word_y as usize)
            && highlighted.len() == "selection".chars().count()
    });
    let before = tui.display.raw.len();
    tui.key(b"y");
    assert_eq!(wait_copy(&mut tui, before), "selection");

    // Scrolling with the selection active pins it to the same document lines.
    focus_composer(&mut tui);
    let before_scroll = tui.display.text();
    tui.key(PAGE_UP);
    tui.wait_for("transcript scrolled", |display| {
        display.text() != before_scroll
    });
    let before = tui.display.raw.len();
    tui.key(CTRL_Y);
    assert_eq!(
        wait_copy(&mut tui, before),
        "selection",
        "scroll unpinned the copy"
    );
    tui.key(b"\x03");
    tui.assert_restored();
    drop(tui);
    fixture.stop();
}

fn copy_isolation() {
    let mut fixture = Fixture::new(|store, conversation| {
        seed_user_message(store, conversation, "isolated selection witness");
    });
    let mut tui = fixture.foreground(120, 30, Keyboard::Enhanced);
    tui.wait_text("i type");
    open_conversation_workbench(&mut tui);
    let (x, y) = wait_body_below_header_title(&mut tui, "isolated selection witness");

    // Shrink or switch context invalidates the selection: a smaller viewport
    // must clear the highlight and stop y from copying.
    drag_select(&mut tui, (x, y), (x + 12, y));
    tui.wait_for("drag highlighted the witness", |display| {
        !reversed_cells(display).is_empty()
    });
    tui.resize(120, 22);
    tui.wait_for("resize cleared the highlight", |display| {
        reversed_cells(display).is_empty()
    });
    let before = tui.display.raw.len();
    tui.key(b"y");
    assert_no_copy(&mut tui, before);

    // Re-select, then open the Help modal: y is blocked while the modal
    // isolates input, and the blocked copy never reaches the wire.
    let (_, y) = wait_body_below_header_title(&mut tui, "isolated selection witness");
    drag_select(&mut tui, (x, y), (x + 12, y));
    tui.wait_for("re-selected witness highlighted", |display| {
        !reversed_cells(display).is_empty()
    });
    tui.key(b"?"); // ? opens the Help modal over the selection.
    tui.wait_text("show / hide task and agent list");
    let before = tui.display.raw.len();
    tui.key(b"y");
    assert_no_copy(&mut tui, before);
    tui.key(b"\x1b"); // Esc closes the modal before quitting.
    tui.wait_for("Help modal closed", |display| {
        display.find("help ·").is_none()
    });
    tui.key(b"\x03");
    tui.assert_restored();
    drop(tui);
    fixture.stop();
}

/// The fixture `pbcopy` records exactly what the native fallback writes.
fn install_recording_pbcopy(root: &Path, _: &Path) {
    fs::create_dir_all(root.join("bin")).unwrap();
    let script = root.join("bin/pbcopy");
    let record = root.join("pbcopy-input");
    let quoted = shell_quote(&record.display().to_string());
    write_executable(&script, &format!("#!/bin/sh\ncat > {quoted}\n"));
    // macOS checks a new script on its first run, which on a busy machine can
    // use up the time that the product gives `pbcopy`.
    #[cfg(target_os = "macos")]
    {
        let mut first = Command::new(&script);
        let ran = first.stdin(Stdio::null()).status().unwrap();
        assert!(ran.success(), "fixture pbcopy: {ran}");
        fs::remove_file(&record).unwrap();
    }
}

fn fallback_diagnostic() {
    let mut fixture = Fixture::configured(install_recording_pbcopy, |store, conversation| {
        seed_user_message(store, conversation, "fallback clipboard witness");
    });
    let root = fixture.state.parent().unwrap().to_path_buf();
    let mut tui = fixture.foreground_with(120, 30, Keyboard::Enhanced, |command| {
        prepend_path(command, &root.join("bin"));
        command.env("ANTISLOP_E2E_OSC52_FAIL_ONCE", "1");
    });
    tui.wait_text("i type");
    open_conversation_workbench(&mut tui);
    let (x, y) = wait_body_below_header_title(&mut tui, "fallback clipboard witness");
    drag_select(&mut tui, (x, y), (x + 40, y));
    tui.wait_for("drag highlighted the fallback witness", |display| {
        !reversed_cells(display).is_empty()
    });
    let marker = "fallback clipboard witness";

    // The one-shot injected OSC 52 failure drives the real fallback path.
    let before = tui.display.raw.len();
    tui.key(b"y");
    #[cfg(target_os = "macos")]
    {
        tui.wait_text("copied with pbcopy");
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(120);
        let written = loop {
            if let Ok(text) = std::fs::read_to_string(root.join("pbcopy-input")) {
                break text;
            }
            assert!(
                std::time::Instant::now() < deadline,
                "fixture pbcopy never received the fallback text; {}",
                tui.display.text()
            );
            std::thread::sleep(std::time::Duration::from_millis(20));
        };
        assert_eq!(written, marker);
    }
    #[cfg(not(target_os = "macos"))]
    {
        // The meta row fits the aggregated diagnostic's start within the dock.
        tui.wait_text("clipboard fallback failed");
        assert!(!root.join("pbcopy-input").exists());
    }
    assert!(osc52_payloads(&tui.display.raw[before..]).is_empty());

    // A second y in the same process succeeds via OSC 52 with no loss.
    let before = tui.display.raw.len();
    tui.key(b"y");
    assert_eq!(wait_copy(&mut tui, before), marker);
    tui.key(b"\x03");
    tui.assert_restored();
    drop(tui);
    fixture.stop();
}

fn osc52_size_guard() {
    // The 64 KiB guard bounds both the terminal control string and the native
    // fallback input; a viewport drag cannot exceed it, so the guard itself is
    // exercised through the module's own copy entry point while the live
    // frontend proves the ordinary, bounded copy stays clean and visible.
    let mut output = Vec::new();
    let error = clipboard::copy_text(&mut output, &"x".repeat(clipboard::MAX_CLIPBOARD_BYTES + 1))
        .unwrap_err();
    assert!(
        error
            .to_string()
            .contains("selection exceeds the 64 KiB clipboard limit"),
        "unexpected guard error: {error}"
    );
    assert!(output.is_empty(), "oversized copy wrote to the terminal");

    let mut fixture = Fixture::new(|store, conversation| {
        seed_user_message(store, conversation, "bounded copy witness");
    });
    let mut tui = fixture.foreground(120, 30, Keyboard::Enhanced);
    tui.wait_text("i type");
    open_conversation_workbench(&mut tui);
    let (x, y) = wait_body_below_header_title(&mut tui, "bounded copy witness");
    drag_select(&mut tui, (x, y), (x + 20, y));
    tui.wait_for("drag highlighted the bounded witness", |display| {
        !reversed_cells(display).is_empty()
    });
    let before = tui.display.raw.len();
    tui.key(b"y");
    let payload = wait_copy(&mut tui, before);
    assert!(payload.len() < clipboard::MAX_CLIPBOARD_BYTES);
    tui.key(b"\x03");
    tui.assert_restored();
    drop(tui);
    fixture.stop();
}

fn selection_storage_bounded() {
    // Direct selection-storage invariant at a fixed viewport while the
    // transcript grows: storage stays viewport-sized and scrolling pins the
    // copyable text to the original document lines.
    let area = ratatui::layout::Rect::new(0, 0, 24, 6);
    let mut buffer = ratatui::buffer::Buffer::empty(area);
    let mut selection = TextSelection::default();
    let fill = |buffer: &mut ratatui::buffer::Buffer, band: u32| {
        for y in 0..6u16 {
            for x in 0..24u16 {
                let digit = (band + u32::from(x)) % 10;
                buffer[(x, y)].set_symbol(&char::from(b'0' + digit as u8).to_string());
            }
        }
    };
    let expected = (0..6u16)
        .map(|_| {
            (0..24u16)
                .map(|x| char::from(b'0' + (x % 10) as u8))
                .collect::<String>()
        })
        .collect::<Vec<_>>()
        .join("\n");
    fill(&mut buffer, 0);
    selection.draw_scrolled(&mut buffer, Some(area), "doc".into(), 0);
    selection.mouse(mouse_event(
        crossterm::event::MouseEventKind::Down(crossterm::event::MouseButton::Left),
        0,
        0,
    ));
    selection.mouse(mouse_event(
        crossterm::event::MouseEventKind::Drag(crossterm::event::MouseButton::Left),
        23,
        5,
    ));
    selection.mouse(mouse_event(
        crossterm::event::MouseEventKind::Up(crossterm::event::MouseButton::Left),
        23,
        5,
    ));
    assert_eq!(selection.text().as_deref(), Some(expected.as_str()));
    assert!(selection.text().unwrap().len() <= 24 * 6 + 5);

    // The transcript grows far beyond the viewport; the pinned selection keeps
    // its original text and stays bounded by the viewport area.
    for origin in [8_000usize, 800_000, 80_000_000] {
        fill(&mut buffer, (origin / 1_000) as u32);
        selection.draw_scrolled(&mut buffer, Some(area), "doc".into(), origin);
        assert_eq!(
            selection.text().as_deref(),
            Some(expected.as_str()),
            "origin {origin} unpinned the selection"
        );
    }
}

fn mouse_event(
    kind: crossterm::event::MouseEventKind,
    column: u16,
    row: u16,
) -> crossterm::event::MouseEvent {
    crossterm::event::MouseEvent {
        kind,
        column,
        row,
        modifiers: crossterm::event::KeyModifiers::NONE,
    }
}
