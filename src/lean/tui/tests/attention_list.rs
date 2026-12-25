use super::*;
use ratatui::{Terminal, backend::TestBackend};
use serde_json::json;
use std::path::Path;

const LONG: &str = "raw E_BOOM 👩\u{200d}💻e\u{301} first line\nsecond line of the reason\nthird line\nfourth line TAIL";

fn stop(id: &str, status: &str, seq: u64) -> Value {
    json!({"conversation":"other", "project":"/owner/shop", "label":"Checkout session",
        "kind":"session_stop", "role":"planner", "identity":format!("session:planner:{id}"),
        "arrival_seq":seq, "created_ms":seq, "title":format!("planner {id}"),
        "status":status, "reason":LONG})
}

fn poll(app: &mut App, serial: u64, reply: std::result::Result<&[Value], &str>) {
    let daemon = app.daemon_key();
    app.attention.register(&daemon, Path::new("/project/a"));
    app.apply_update(Update::Attention {
        daemon,
        generation: 1,
        serial,
        reply: reply
            .map(|items| json!({"items":items, "watermark":serial, "complete":true}))
            .map_err(str::to_owned),
    });
}

fn draw(app: &mut App, width: u16, height: u16, theme: &Theme) -> String {
    let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
    terminal
        .draw(|frame| app.draw_with_theme(frame, theme))
        .unwrap();
    crate::lean::tui::tests::terminal_text(&terminal)
}

fn press(app: &mut App, code: KeyCode) {
    app.key(KeyEvent::new(code, KeyModifiers::NONE));
}

fn selected(app: &App) -> String {
    let key = app.attention_list.as_ref().unwrap().selected.clone();
    app.attention.get(&key.unwrap()).unwrap().item.identity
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
fn attention_list_isolates_input_and_escape_restores_the_composer() {
    let mut app = App::test_app();
    app.key(KeyEvent::new(KeyCode::Char('k'), KeyModifiers::CONTROL));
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
    poll(&mut app, 11, Ok(std::slice::from_ref(&active_decision)));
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
        let rendered = crate::lean::tui::tests::terminal_text(&terminal);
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
    // now F9 opens Attention, scroll moves selection, F1 opens Help over it, and typing/paste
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

    // F1 opens Help on top of Attention; Esc closes Help back to Attention.
    press(&mut app, KeyCode::F(1));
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
