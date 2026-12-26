use super::*;
use crate::lean::tui::tests::terminal_text;
use ratatui::{Terminal, backend::TestBackend};
use serde_json::json;
use std::path::{Path, PathBuf};
use std::slice;

const LONG: &str = "raw E_BOOM 👩\u{200d}💻e\u{301} first line\nsecond line of the reason\nthird line\nfourth line TAIL";

fn stop(id: &str, status: &str, seq: u64) -> Value {
    json!({"conversation":"other", "project":"/owner/shop", "label":"Checkout session",
        "kind":"session_stop", "role":"planner", "identity":format!("session:planner:{id}"),
        "arrival_seq":seq, "created_ms":seq, "title":format!("planner {id}"),
        "status":status, "reason":LONG})
}

/// Delivers one poll of the shown project's daemon.
fn poll(app: &mut App, serial: u64, items: std::result::Result<&[Value], &str>) {
    let snapshot = items.map(|items| complete(serial, items));
    reply(app, "/dev/null", serial, snapshot);
}

fn draw(app: &mut App, width: u16, height: u16, theme: &Theme) -> String {
    let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
    terminal
        .draw(|frame| app.draw_with_theme(frame, theme))
        .unwrap();
    terminal_text(&terminal)
}

fn press(app: &mut App, code: KeyCode) {
    app.key(KeyEvent::new(code, KeyModifiers::NONE));
}

fn selected(app: &App) -> String {
    match app.attention_list.as_ref().unwrap().selected.as_ref() {
        Some(RowKey::Entry(key)) => app.attention.get(key).unwrap().item.identity,
        other => panic!("no entry is selected: {other:?}"),
    }
}

#[test]
fn attention_badge_counts_every_entry_including_none() {
    let mut app = App::test_app();
    let theme = Theme::new(true, false);
    assert!(draw(&mut app, 120, 40, &theme).contains("[F9 Attention: 0]"));
    poll(
        &mut app,
        1,
        Ok(&[stop("a", "failed", 1), stop("b", "interrupted", 2)]),
    );
    assert!(draw(&mut app, 120, 40, &theme).contains("[F9 Attention: 2]"));
    assert!(draw(&mut app, 40, 24, &theme).contains("F9 Attn:2"));
    assert!(draw(&mut app, 12, 5, &theme).contains("F9 Attn:2"));
    draw(&mut app, 120, 40, &theme);
    let badge = app
        .brand_actions
        .iter()
        .find(|(_, command)| *command == Command::Attention)
        .unwrap()
        .0;
    app.mouse(event::MouseEvent {
        kind: MouseEventKind::Down(MouseButton::Left),
        column: badge.x,
        row: badge.y,
        modifiers: KeyModifiers::NONE,
    });
    assert!(app.attention_list.is_some());
}

#[test]
fn attention_letter_opens_the_list_wherever_letters_are_commands() {
    let mut app = App::test_app();
    poll(&mut app, 1, Ok(&[stop("a", "failed", 1)]));
    let letter = KeyCode::Char('J');
    press(&mut app, letter);
    assert!(app.attention_list.is_some());
    press(&mut app, letter);
    assert!(app.attention_list.is_none(), "the letter closes it too");

    let surfaces: [fn(&mut App); 2] = [
        |app| {
            app.view
                .apply(&json!({"seq": 1, "kind": "approval_requested", "payload": {
                "request": "r", "role": "worker:t1", "provider": "codex", "decider": "user",
                "summary": "Run?", "options": [{"id": "allow", "label": "Allow"}]}}));
            app.prompt_focus = decision_queue::PromptFocus::Focused;
        },
        |app| app.plan_view = Some(PlanView::new("p1".into())),
    ];
    for open in surfaces {
        open(&mut app);
        let owner = app.input_owner(InputKind::Key);
        press(&mut app, letter);
        assert!(app.attention_list.is_some(), "{owner:?}");
        press(&mut app, KeyCode::Esc);
        assert_eq!(app.input_owner(InputKind::Key), owner);
    }

    app.plan_view = None;
    app.start_composer();
    press(&mut app, letter);
    assert!(app.attention_list.is_none());
    assert_eq!(app.input.text, "J", "typed while writing");
}

#[test]
fn attention_list_isolates_input_and_escape_restores_the_composer() {
    let mut app = App::test_app();
    press(&mut app, KeyCode::Char('i'));
    assert_eq!(app.navigation.focus, NavigationFocus::Composer);
    app.input = InputBuffer::with_text("draft 👩‍💻");
    poll(&mut app, 1, Ok(&[stop("a", "failed", 1)]));
    let navigation = app.navigation.clone();
    press(&mut app, KeyCode::F(9));
    assert_eq!(app.input_owner(InputKind::Key), InputOwner::Attention);
    press(&mut app, KeyCode::Char('x'));
    app.paste("leak");
    press(&mut app, KeyCode::Esc);
    assert!(app.attention_list.is_none());
    assert_eq!(app.input.text, "draft 👩‍💻");
    assert_eq!(app.navigation, navigation);
    assert_eq!(app.attention.records().len(), 1);
    app.show_help(Help::Chat);
    press(&mut app, KeyCode::F(9));
    assert!(app.attention_list.is_none(), "help keeps its keys");
}

#[test]
fn attention_selection_follows_its_entry_and_then_its_neighbour() {
    let mut app = App::test_app();
    let [a, b, c] = [("a", 1), ("b", 2), ("c", 3)].map(|(id, seq)| stop(id, "failed", seq));
    poll(&mut app, 3, Ok(&[a.clone(), b.clone(), c.clone()]));
    press(&mut app, KeyCode::F(9));
    press(&mut app, KeyCode::Down);
    assert_eq!(selected(&app), "session:planner:b");
    let theme = Theme::new(true, false);
    poll(&mut app, 4, Ok(&[b, c.clone()]));
    draw(&mut app, 80, 24, &theme);
    assert_eq!(selected(&app), "session:planner:b");
    poll(&mut app, 5, Ok(&[c]));
    draw(&mut app, 80, 24, &theme);
    assert_eq!(selected(&app), "session:planner:c");
    poll(&mut app, 6, Err("connection refused"));
    assert!(draw(&mut app, 80, 24, &theme).contains("(stale)"));
    poll(&mut app, 7, Ok(&[]));
    assert!(draw(&mut app, 80, 24, &theme).contains("No sessions need attention"));
}

#[test]
fn attention_list_stays_readable_at_every_size_and_mode() {
    for theme in [Theme::new(true, false), Theme::new(false, true)] {
        for (width, height) in [(120, 40), (80, 24), (40, 12), (12, 5)] {
            let mut app = App::test_app();
            poll(
                &mut app,
                2,
                Ok(&[stop("a", "failed", 1), stop("b", "failed", 2)]),
            );
            press(&mut app, KeyCode::F(9));
            let text = draw(&mut app, width, height, &theme);
            assert!(text.contains("failed") && text.contains("raw"), "{text}");
            let screen = Rect::new(0, 0, width, height);
            let list = app.attention_list.as_ref().unwrap();
            assert!(!list.hits.is_empty());
            assert!(
                list.hits
                    .iter()
                    .all(|(hit, _)| screen.intersection(*hit) == *hit)
            );
            for _ in 0..20 {
                press(&mut app, KeyCode::PageDown);
                draw(&mut app, width, height, &theme);
            }
            assert!(draw(&mut app, width, height, &theme).contains("TAIL"));
        }
    }
}

#[test]
fn attention_badge_counts_active_once_and_excludes_orchestrator_held_dialog() {
    let mut app = App::test_app();
    app.conversation = "active".into();
    let theme = Theme::new(true, false);

    // Active conversation has one user decision (both in view and in attention snapshot)
    // plus one orchestrator-held approval (informational only, excluded from actionable badge).
    app.view.apply(&json!({
        "seq": 10,
        "kind": "user_decision_requested",
        "payload": {
            "id": "active-q",
            "question": "Ship hotfix?",
            "context": "Active conversation question.",
            "options": [{"label": "Yes"}, {"label": "No"}]
        }
    }));
    app.view.approvals.push(view::PendingApproval {
        request: "orch-held-1".into(),
        seq: 11,
        role: "worker:t1".into(),
        provider: "claude".into(),
        summary: "Orchestrator reviewing tool call".into(),
        orchestrator: true,
        options: vec![("allow".into(), "Allow".into(), "allow".into())],
    });
    app.sync_interview();
    assert_eq!(app.decisions_waiting(), 2);

    let active_decision = json!({
        "conversation": "active",
        "project": "/owner/shop",
        "label": "Active session",
        "kind": "user_decision",
        "role": "orchestrator",
        "identity": "decision:10",
        "arrival_seq": 10,
        "created_ms": 10,
        "title": "Ship hotfix?",
        "status": "waiting",
        "reason": "Active conversation question."
    });
    poll(&mut app, 11, Ok(slice::from_ref(&active_decision)));
    let screen = draw(&mut app, 120, 40, &theme);
    assert!(
        screen.contains("[F9 Attention: 1]"),
        "active decision must be counted once and orchestrator-held dialog excluded:\n{screen}"
    );
    assert!(
        screen.contains("2 decision(s) waiting"),
        "informational waiting count must remain visible:\n{screen}"
    );
    assert_eq!(app.conversation, "active");

    // Add a named background decision plus mixed failed, needs_user, and interrupted items.
    let bg_decision = json!({
        "conversation": "bg-billing",
        "project": "/owner/billing",
        "label": "Billing migration",
        "kind": "user_decision",
        "role": "orchestrator",
        "identity": "decision:5",
        "arrival_seq": 5,
        "created_ms": 5,
        "title": "Approve schema migration",
        "status": "waiting",
        "reason": "Requires production downtime window"
    });
    let task_failed = json!({
        "conversation": "bg-api",
        "project": "/owner/api",
        "label": "API refactor",
        "kind": "task_stop",
        "role": "worker",
        "identity": "task:p1:t2",
        "arrival_seq": 12,
        "created_ms": 12,
        "title": "task t2",
        "status": "failed",
        "reason": "cargo test exited 101: assertion failed in auth"
    });
    let task_needs_user = json!({
        "conversation": "bg-api",
        "project": "/owner/api",
        "label": "API refactor",
        "kind": "task_stop",
        "role": "worker",
        "identity": "task:p1:t3",
        "arrival_seq": 13,
        "created_ms": 13,
        "title": "task t3",
        "status": "needs_user",
        "reason": "merge conflict in src/auth.rs"
    });
    let session_interrupted = json!({
        "conversation": "bg-web",
        "project": "/owner/web",
        "label": "Web checkout",
        "kind": "session_stop",
        "role": "planner",
        "identity": "session:planner:t9",
        "arrival_seq": 14,
        "created_ms": 14,
        "title": "planner t9",
        "status": "interrupted",
        "reason": "daemon restarted mid-turn"
    });
    poll(
        &mut app,
        14,
        Ok(&[
            bg_decision,
            active_decision,
            task_failed,
            task_needs_user,
            session_interrupted,
        ]),
    );
    let screen = draw(&mut app, 120, 40, &theme);
    assert!(screen.contains("[F9 Attention: 5]"));
    assert_eq!(app.conversation, "active");

    // Open modal: oldest first (bg-billing decision at seq 5), all statuses and raw reasons visible.
    press(&mut app, KeyCode::F(9));
    let modal = draw(&mut app, 120, 40, &theme);
    assert!(modal.contains("Attention: 5"));
    assert!(modal.contains("Approve schema migration"));
    assert!(modal.contains("Billing migration"));
    assert!(modal.contains("Requires production downtime window"));
    assert!(modal.contains("failed"));
    assert!(modal.contains("needs user"));
    assert!(modal.contains("interrupted"));
    assert_eq!(selected(&app), "decision:5");
}

#[test]
fn attention_badge_renders_on_specialized_and_editor_screens() {
    let theme = Theme::new(true, false);
    let mut app = App::test_app();
    poll(&mut app, 1, Ok(&[stop("a", "failed", 1)]));

    // Workbench
    app.open_details("conversation".into());
    assert!(draw(&mut app, 120, 40, &theme).contains("[F9 Attention: 1]"));
    assert!(draw(&mut app, 12, 5, &theme).contains("F9 Attn:1"));

    // Config editor
    app.open_config();
    assert!(draw(&mut app, 120, 40, &theme).contains("[F9 Attention: 1]"));
    assert!(draw(&mut app, 12, 5, &theme).contains("F9 Attn:1"));
    app.config_editor = None;

    // Plan history: shared brand renders the badge once without duplicating on row 0;
    // short terminals fall back to the compact badge.
    app.plan_history = Some(planhistory::Browser::new());
    for (width, height) in [(80, 24), (120, 40)] {
        let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
        terminal
            .draw(|frame| app.draw_with_theme(frame, &theme))
            .unwrap();
        let rendered = terminal_text(&terminal);
        assert_eq!(
            rendered.matches("[F9 Attention: 1]").count(),
            1,
            "plan history at {width}x{height} must render exactly one attention badge:\n{rendered}"
        );
        if width == 80 {
            let row0: String = (0..width)
                .map(|x| terminal.backend().buffer()[(x, 0)].symbol())
                .collect();
            assert!(
                row0.contains("00:00") && !row0.contains("[F9 Attention: 1]"),
                "plan history 80x24 row 0 must keep status text intact: {row0:?}"
            );
        }
    }
    assert!(draw(&mut app, 12, 5, &theme).contains("F9 Attn:1"));
}

#[test]
fn attention_native_f9_ownership_modal_priority_toggle_and_search_preservation() {
    let mut app = App::test_app();
    let theme = Theme::new(true, false);
    poll(
        &mut app,
        2,
        Ok(&[stop("a", "failed", 1), stop("b", "interrupted", 2)]),
    );

    // Open Workbench with a retained search query and draft, then bind native PTY input.
    app.open_details("worker:t1".into());
    app.workbench_select_tab(WorkbenchTab::Conversation);
    app.details.as_mut().unwrap().query = "find 👩‍💻 é".into();
    app.input = InputBuffer::with_text("keep draft 👩‍💻");
    let native_rx = app.bind_native_input_for_test();
    app.key(KeyEvent::new(KeyCode::Char('t'), KeyModifiers::NONE));
    assert!(app.native_focused());

    // Native PTY owns F9 while focused; Attention must not open.
    press(&mut app, KeyCode::F(9));
    assert!(app.attention_list.is_none());
    assert!(native_rx.try_recv().is_ok(), "native PTY must receive F9");

    // Clicking the badge while native PTY is focused requires exiting native input first.
    draw(&mut app, 120, 40, &theme);
    let badge = app
        .brand_actions
        .iter()
        .find(|(_, cmd)| *cmd == Command::Attention)
        .unwrap()
        .0;
    app.mouse(event::MouseEvent {
        kind: MouseEventKind::Down(MouseButton::Left),
        column: badge.x,
        row: badge.y,
        modifiers: KeyModifiers::NONE,
    });
    assert!(app.attention_list.is_none());
    assert!(
        app.notice.as_deref().is_some_and(|n| n.contains("Ctrl+]")),
        "expected native exit notice, got {:?}",
        app.notice
    );

    // Exit native input with Ctrl+], return to Conversation with a retained search query;
    // now F9 opens Attention, scroll moves selection, ? opens Help over it, and typing/paste
    // cannot disturb drafts or search.
    app.key(KeyEvent::new(KeyCode::Char(']'), KeyModifiers::CONTROL));
    assert!(!app.native_focused());
    app.workbench_select_tab(WorkbenchTab::Conversation);
    app.details.as_mut().unwrap().query = "find 👩‍💻 é".into();
    press(&mut app, KeyCode::F(9));
    assert!(app.attention_list.is_some());
    assert_eq!(selected(&app), "session:planner:a");
    press(&mut app, KeyCode::Char('z'));
    app.paste("should-not-leak");

    app.mouse(event::MouseEvent {
        kind: MouseEventKind::ScrollDown,
        column: 20,
        row: 10,
        modifiers: KeyModifiers::NONE,
    });
    assert_eq!(selected(&app), "session:planner:b");

    // ? opens Help on top of Attention; Esc closes Help back to Attention.
    press(&mut app, KeyCode::Char('?'));
    assert!(app.help.is_some());
    assert_eq!(app.input_owner(InputKind::Key), InputOwner::Help);
    press(&mut app, KeyCode::Esc);
    assert!(app.help.is_none());
    assert!(app.attention_list.is_some());
    assert_eq!(app.input_owner(InputKind::Key), InputOwner::Attention);

    // Clicking the badge while Attention is open toggles it closed without disturbing drafts or search.
    draw(&mut app, 120, 40, &theme);
    let badge = app
        .brand_actions
        .iter()
        .find(|(_, cmd)| *cmd == Command::Attention)
        .unwrap()
        .0;
    app.mouse(event::MouseEvent {
        kind: MouseEventKind::Down(MouseButton::Left),
        column: badge.x,
        row: badge.y,
        modifiers: KeyModifiers::NONE,
    });
    assert!(app.attention_list.is_none());
    assert_eq!(app.input.text, "keep draft 👩‍💻");
    assert_eq!(app.details.as_ref().unwrap().query, "find 👩‍💻 é");
}

#[test]
fn attention_below_minimum_guard_and_no_color_ascii_zwj() {
    let mut app = App::test_app();
    poll(&mut app, 1, Ok(&[stop("a", "failed", 1)]));
    press(&mut app, KeyCode::F(9));

    // Render at normal size first so row hit targets are populated, then shrink below 12x5:
    // the minimum-size guard must render and clear stale out-of-viewport hits.
    draw(&mut app, 80, 24, &Theme::new(true, false));
    assert!(!app.attention_list.as_ref().unwrap().hits.is_empty());
    let tiny = draw(&mut app, 11, 4, &Theme::new(true, false))
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    assert!(tiny.contains("Terminal too small"), "{tiny}");
    assert!(
        app.attention_list.as_ref().unwrap().hits.is_empty(),
        "below-minimum guard must clear stale attention list hits"
    );

    // NO_COLOR=1 produces no non-Reset fg/bg colors on the badge or modal.
    let no_color = Theme::new(false, false);
    let mut terminal = Terminal::new(TestBackend::new(80, 24)).unwrap();
    terminal
        .draw(|frame| app.draw_with_theme(frame, &no_color))
        .unwrap();
    assert!(
        terminal
            .backend()
            .buffer()
            .content
            .iter()
            .all(|cell| cell.fg == Color::Reset && cell.bg == Color::Reset),
        "NO_COLOR must not emit ANSI color codes"
    );

    // ANTISLOP_ASCII=1 renders ASCII chrome and valid grapheme boundaries for ZWJ/combining text.
    let ascii_theme = Theme::new(true, true);
    let text = draw(&mut app, 80, 24, &ascii_theme);
    assert!(text.contains("Attention: 1"));
    assert!(text.contains("raw E_BOOM"));
    assert!(
        text.replace("👩\u{200d}💻 ", "👩\u{200d}💻")
            .contains("👩\u{200d}💻e\u{301}"),
        "expected intact ZWJ+combining grapheme in:\n{text}"
    );
}

const SECOND: &str = "/nonexistent/daemon-b";

/// Joins a daemon and delivers one reply of its poll.
fn reply(
    app: &mut App,
    daemon: &str,
    serial: u64,
    reply: std::result::Result<Value, &str>,
) -> PathBuf {
    let project = if daemon == SECOND {
        "/project/beta"
    } else {
        "/project/alpha"
    };
    let scope = app
        .attention
        .register(Path::new(daemon), Path::new(project));
    app.apply_update(Update::Attention {
        daemon: scope.daemon.clone(),
        generation: 1,
        serial,
        reply: reply.map_err(str::to_owned),
    });
    scope.daemon.clone()
}

fn complete(watermark: u64, items: &[Value]) -> Value {
    json!({"items": items, "watermark": watermark, "complete": true})
}

/// A snapshot that read no `other` session, with `label` if that was readable.
fn unreadable(watermark: u64, label: Option<&str>, error: &str) -> Value {
    json!({"items": [], "watermark": watermark, "complete": false, "failures": [
        {"conversation":"conv-9", "project":"/owner/shop", "label":label, "error":error}]})
}

fn badge(app: &App) -> Rect {
    let (area, _) = app
        .brand_actions
        .iter()
        .find(|(_, command)| *command == Command::Attention)
        .unwrap();
    *area
}

/// Checks the badge at both widths and the opened list against the marks of
/// the queue, then returns the list's text.
fn assert_shows_unknown(app: &mut App, wide: &str, compact: &str) -> String {
    let theme = Theme::new(true, false);
    let mut terminal = Terminal::new(TestBackend::new(120, 40)).unwrap();
    terminal
        .draw(|frame| app.draw_with_theme(frame, &theme))
        .unwrap();
    let text = terminal_text(&terminal);
    assert!(text.contains(&format!("[F9 Attention: {wide}]")), "{text}");
    let area = badge(app);
    let cell = &terminal.backend().buffer()[(area.x, area.y)];
    assert_eq!(Some(cell.fg), theme.warning().fg);
    for (width, height) in [(40, 24), (12, 5)] {
        let text = draw(app, width, height, &theme);
        assert!(text.contains(&format!("F9 Attn:{compact}")), "{text}");
    }
    press(app, KeyCode::F(9));
    let list = draw(app, 120, 40, &theme);
    assert!(list.contains(&format!("Attention: {wide}")), "{list}");
    assert!(!list.contains("No sessions need attention"), "{list}");
    let narrow = draw(app, 12, 5, &theme);
    assert!(narrow.contains(&format!("Attn: {compact}")), "{narrow}");
    press(app, KeyCode::Esc);
    list
}

fn assert_normal(app: &mut App, count: usize) {
    let theme = Theme::new(true, false);
    let text = draw(app, 120, 40, &theme);
    assert!(text.contains(&format!("[F9 Attention: {count}]")), "{text}");
    assert!(draw(app, 40, 24, &theme).contains(&format!("F9 Attn:{count} ")));
    press(app, KeyCode::F(9));
    let list = draw(app, 120, 40, &theme);
    assert!(list.contains(&format!("Attention: {count} ")), "{list}");
    assert!(
        !list.contains("stale") && !list.contains("awaiting"),
        "{list}"
    );
    assert_eq!(count == 0, list.contains("No sessions need attention"));
    press(app, KeyCode::Esc);
}

#[test]
fn attention_badge_leaves_the_smallest_settings_readable() {
    let source = include_str!("../../../../examples/antislop.toml");
    for theme in [Theme::new(true, false), Theme::new(false, true)] {
        let mut app = App::test_app();
        let editor = config::ConfigEditor::new(source, "antislop.toml".into()).unwrap();
        app.config_editor = Some(editor);
        for (serial, count) in [(1, 0), (2, 1)] {
            let items: Vec<_> = (0..count).map(|_| stop("a", "failed", 1)).collect();
            poll(&mut app, serial, Ok(&items));
            for detail in [false, true] {
                let kept: &[&str] = if detail {
                    press(&mut app, KeyCode::F(2));
                    &["Diagnostics", "Esc back", "? help"]
                } else {
                    &["Config", "1/", "F2 detail"]
                };
                let text = draw(&mut app, 12, 5, &theme);
                for words in kept {
                    assert!(text.contains(words), "{count} {words}:\n{text}");
                }
                assert_eq!(text.contains("F9 Attn:1"), count == 1, "{text}");
                assert_eq!(text.contains("F9 Attn"), count == 1, "{text}");
                let shown = |(_, command): &(Rect, Command)| *command == Command::Attention;
                assert_eq!(app.brand_actions.iter().any(shown), count == 1);
                assert!(draw(&mut app, 120, 40, &theme).contains(&format!("Attention: {count}")));
            }
            press(&mut app, KeyCode::Esc);
        }
    }
}

#[test]
fn attention_failed_first_poll_names_the_project_and_error() {
    let mut app = App::test_app();
    let error = "unknown operation: attention";
    reply(&mut app, "/dev/null", 1, Err(error));
    let list = assert_shows_unknown(&mut app, "unavailable", "?");
    assert!(list.contains(&format!("alpha · {error}")), "{list}");
    assert_eq!(list.matches(error).count(), 2, "row and reason:\n{list}");
    reply(&mut app, "/dev/null", 2, Ok(complete(2, &[])));
    assert_normal(&mut app, 0);
}

#[test]
fn attention_awaited_first_reply_reads_as_checking() {
    let mut app = App::test_app();
    app.attention
        .register(Path::new("/dev/null"), Path::new("/project/alpha"));
    let list = assert_shows_unknown(&mut app, "checking", "?");
    assert!(list.contains("alpha · awaiting first reply"), "{list}");
    assert!(list.contains("Awaiting the first reply."), "{list}");
    reply(
        &mut app,
        "/dev/null",
        1,
        Ok(complete(1, &[stop("a", "failed", 1)])),
    );
    assert_normal(&mut app, 1);
}

#[test]
fn attention_poll_failing_after_a_good_one_marks_the_count_stale() {
    for (items, wide, compact) in [
        (vec![stop("a", "failed", 1)], "1 (stale)", "1?"),
        (vec![], "unavailable", "?"),
    ] {
        let mut app = App::test_app();
        reply(&mut app, "/dev/null", 1, Ok(complete(1, &items)));
        reply(&mut app, "/dev/null", 2, Err("connection refused"));
        let list = assert_shows_unknown(&mut app, wide, compact);
        assert!(list.contains("alpha · connection refused"), "{list}");
        assert_eq!(list.contains("failed (stale)"), !items.is_empty());
        reply(&mut app, "/dev/null", 3, Ok(complete(3, &items)));
        assert_normal(&mut app, items.len());
    }
}

#[test]
fn attention_failing_daemon_beside_a_healthy_one_keeps_its_entries() {
    let mut app = App::test_app();
    reply(
        &mut app,
        "/dev/null",
        1,
        Ok(complete(1, &[stop("a", "failed", 1)])),
    );
    reply(&mut app, SECOND, 1, Err("E_SECOND daemon is busy"));
    let list = assert_shows_unknown(&mut app, "1 (stale)", "1?");
    assert!(list.contains("beta · E_SECOND daemon is busy"), "{list}");
    assert!(
        list.contains("planner a") && !list.contains("failed (stale)"),
        "the healthy daemon's entry is current:\n{list}"
    );
    reply(&mut app, SECOND, 2, Ok(complete(2, &[])));
    assert_normal(&mut app, 1);
}

#[test]
fn attention_unread_session_is_named_by_its_label_or_id() {
    for (label, shown) in [(Some("Checkout"), "Checkout"), (None, "conv-9")] {
        let mut app = App::test_app();
        let error = "bad\u{1b}[31m record\nsecond line";
        reply(&mut app, "/dev/null", 1, Ok(unreadable(1, label, error)));
        let list = assert_shows_unknown(&mut app, "unavailable", "?");
        let row = format!("shop · {shown} · bad record second line");
        assert!(list.contains(&row), "{list}");
    }
}

#[test]
fn attention_long_session_label_leaves_the_error_on_its_row() {
    let label = "Review only: do not modify, create, delete or commit project files, \
                 or repair the reviewed result.";
    for theme in [Theme::new(true, false), Theme::new(false, true)] {
        let mut app = App::test_app();
        let snapshot = unreadable(1, Some(label), "database disk image is malformed");
        reply(&mut app, "/dev/null", 1, Ok(snapshot));
        reply(
            &mut app,
            SECOND,
            1,
            Ok(complete(1, &[stop("a", "failed", 1)])),
        );
        press(&mut app, KeyCode::F(9));
        for (width, height) in [(80, 24), (120, 40)] {
            let text = draw(&mut app, width, height, &theme);
            let row: String = text
                .chars()
                .skip(usize::from(row_of(&app, false).y * width))
                .take(usize::from(width))
                .collect();
            assert!(row.contains("shop"), "{row}");
            assert!(row.contains("Review only"), "{row}");
            assert!(row.contains("database disk image"), "{row}");
        }
    }
}

fn selected_problem(app: &App) -> Option<String> {
    match app.attention_list.as_ref().unwrap().selected.as_ref() {
        Some(RowKey::Problem(key)) => Some(
            key.conversation
                .clone()
                .unwrap_or_else(|| key.daemon.display().to_string()),
        ),
        _ => None,
    }
}

fn row_of(app: &App, entry: bool) -> Rect {
    let hits = &app.attention_list.as_ref().unwrap().hits;
    let (area, _) = hits
        .iter()
        .find(|(_, key)| matches!(key, RowKey::Entry(_)) == entry)
        .unwrap();
    *area
}

fn click(app: &mut App, area: Rect) {
    app.mouse(event::MouseEvent {
        kind: MouseEventKind::Down(MouseButton::Left),
        column: area.x,
        row: area.y,
        modifiers: KeyModifiers::NONE,
    });
}

#[test]
fn attention_problem_row_is_read_but_never_opened() {
    let theme = Theme::new(true, false);
    for key in [true, false] {
        let mut app = App::test_app();
        let conversation = app.conversation.clone();
        reply(
            &mut app,
            "/dev/null",
            1,
            Ok(complete(1, &[stop("a", "failed", 1)])),
        );
        reply(&mut app, SECOND, 1, Err("E_SECOND daemon is busy"));
        press(&mut app, KeyCode::F(9));
        assert_eq!(selected(&app), "session:planner:a", "the first entry");
        assert!(draw(&mut app, 120, 40, &theme).contains("Enter open"));
        if key {
            press(&mut app, KeyCode::Up);
            press(&mut app, KeyCode::Enter);
        } else {
            let row = row_of(&app, false);
            click(&mut app, row);
        }
        assert_eq!(selected_problem(&app).as_deref(), Some(SECOND));
        assert_eq!(app.conversation, conversation);
        assert!(!app.has_pending_attention_landing() && app.notice.is_none());
        let text = draw(&mut app, 120, 40, &theme);
        assert!(!text.contains("Enter"), "{text}");
        let narrow = draw(&mut app, 12, 5, &theme);
        assert!(!narrow.contains("Enter"), "{narrow}");

        draw(&mut app, 120, 40, &theme);
        if key {
            press(&mut app, KeyCode::Down);
            press(&mut app, KeyCode::Enter);
        } else {
            let row = row_of(&app, true);
            click(&mut app, row);
        }
        assert!(app.attention_list.is_none(), "the entry beside it opens");
        assert_eq!(app.conversation, "other");
    }
}

#[test]
fn attention_long_error_scrolls_to_its_end_at_the_minimum_size() {
    let error = format!("{LONG}\n{}END_MARK", "detail line\n".repeat(30));
    for theme in [Theme::new(true, false), Theme::new(false, true)] {
        let mut app = App::test_app();
        reply(&mut app, "/dev/null", 1, Err(&error));
        press(&mut app, KeyCode::F(9));
        assert!(!draw(&mut app, 12, 5, &theme).contains("END_MARK"));
        for _ in 0..60 {
            press(&mut app, KeyCode::PageDown);
            draw(&mut app, 12, 5, &theme);
        }
        let text = draw(&mut app, 12, 5, &theme);
        assert!(text.contains("END_MARK"), "{text}");
        let screen = Rect::new(0, 0, 12, 5);
        let hits = &app.attention_list.as_ref().unwrap().hits;
        assert!(!hits.is_empty());
        assert!(
            hits.iter()
                .all(|(hit, _)| screen.intersection(*hit) == *hit)
        );
    }
}

#[test]
fn attention_selection_survives_problems_coming_and_going() {
    let theme = Theme::new(true, false);
    let mut app = App::test_app();
    let entries = [stop("a", "failed", 1), stop("b", "failed", 2)];
    let first = reply(&mut app, "/dev/null", 1, Err("E_FIRST"));
    press(&mut app, KeyCode::F(9));
    assert_eq!(
        selected_problem(&app),
        Some(first.display().to_string()),
        "without an entry the first problem is selected"
    );
    // Its problem resolves and the entries arrive.
    reply(&mut app, "/dev/null", 2, Ok(complete(2, &entries)));
    draw(&mut app, 80, 24, &theme);
    assert_eq!(selected(&app), "session:planner:a");

    press(&mut app, KeyCode::Down);
    reply(&mut app, SECOND, 1, Err("E_SECOND"));
    draw(&mut app, 80, 24, &theme);
    assert_eq!(selected(&app), "session:planner:b");
    reply(&mut app, SECOND, 2, Ok(complete(2, &[])));
    draw(&mut app, 80, 24, &theme);
    assert_eq!(selected(&app), "session:planner:b");

    // An entry that goes as a problem arrives still passes to its neighbour.
    press(&mut app, KeyCode::Up);
    reply(&mut app, SECOND, 3, Err("E_SECOND"));
    reply(&mut app, "/dev/null", 3, Ok(complete(3, &entries[1..])));
    draw(&mut app, 80, 24, &theme);
    assert_eq!(selected(&app), "session:planner:b");

    press(&mut app, KeyCode::Home);
    reply(
        &mut app,
        "/dev/null",
        4,
        Ok(unreadable(4, None, "E_UNREAD")),
    );
    draw(&mut app, 80, 24, &theme);
    assert_eq!(selected_problem(&app).as_deref(), Some(SECOND));
    reply(&mut app, SECOND, 4, Ok(complete(4, &[])));
    draw(&mut app, 80, 24, &theme);
    assert_eq!(selected_problem(&app).as_deref(), Some("conv-9"));
}
