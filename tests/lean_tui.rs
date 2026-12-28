const LARGE_PASTE_BYTES: usize = 64 * 1024;
mod common;
use antislop::lean::{
    comment_label,
    daemon::{Client, Request, socket as daemon_socket},
    diff::ReviewerProfile,
    tui::{
        App, CardProps, Command, Details, DiffView, Editor, Focus, Help, InputBuffer, Kind,
        NavigationFocus, Picker, Relations, Scope, Screen, Theme, TranscriptCard, Update,
        UpdateReceiver, WorkbenchTab, WorkbenchTarget, card,
        diffview::diff_header_with_reviewer,
        draw_rows,
        editor::{
            compute_visual_lines, sanitize_paste, sanitize_single_line_paste, visual_text_lines,
        },
        in_ascii, sanitize,
        view::{
            MIN_TERM_HEIGHT, MIN_TERM_WIDTH, PanelFocus, draw_min_term_guard, main_footer_hint,
            target_name,
        },
        without_color,
        workspace::ProjectConn,
    },
};
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::{
    Terminal,
    backend::TestBackend,
    buffer::Buffer,
    layout::Rect,
    style::{Color, Modifier, Style},
    text::Span,
};
use serde_json::{Value, json};
use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::UnixListener;
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

fn test_tempdir() -> common::TestDir {
    common::tempdir()
}

fn test_socket(state: &std::path::Path) -> std::path::PathBuf {
    common::assert_test_socket(state, std::path::Path::new("."));
    daemon_socket(state)
}

#[test]
fn test_socket_is_external_and_removed_with_its_fixture() {
    let socket;
    {
        let dir = test_tempdir();
        socket = test_socket(dir.path());
        let listener = UnixListener::bind(&socket).unwrap();
        assert!(socket.exists(), "the bound fixture socket must exist");
        eprintln!(
            "guarded test socket: {} ({} bytes)",
            socket.display(),
            socket.as_os_str().len()
        );
        drop(listener);
    }
    assert!(
        !socket.exists(),
        "removing the external fixture must remove its socket"
    );
}

#[test]
fn plan_comments_show_queue_current_id_and_raw_failure_inside_the_plan() {
    use antislop::lean::tui::{PlanView, view::View};
    let mut app = App::test_app();
    app.view = View::default();
    let mut seq = 0;
    let mut event = |kind: &str, turn: Option<&str>, payload: Value| {
        seq += 1;
        json!({"seq": seq, "kind": kind, "turn_id": turn, "payload": payload})
    };
    app.view.apply(&event("plan_proposed", None, json!({"plan":"p1", "document":"# Plan\nImplement change", "tasks":[{"change_kind":"none","id":"t1", "title":"Change", "status":"proposed"}]})));
    for (id, text) in [(1, "First feedback"), (2, "Second feedback")] {
        app.view.apply(&event(
            "comment",
            None,
            json!({"id":id, "plan_id":"p1", "target":"plan:p1", "text":text, "status":"open"}),
        ));
    }
    assert_eq!(app.view.comment_state(1), "queued");
    assert_eq!(app.view.comment_state(2), "queued");
    app.view.apply(&event(
        "turn_started",
        Some("c1"),
        json!({"role":"comment-orchestrator", "provider":"codex", "comments":[1]}),
    ));
    app.view.apply(&event(
        "agent",
        Some("c1"),
        json!({"type":"tool", "name":"exec", "detail":"read plan"}),
    ));
    assert!(
        app.view
            .orchestrator_activity()
            .unwrap()
            .contains("comment #1")
    );
    assert_eq!(app.view.comment_state(2), "queued");
    app.plan_view = Some(PlanView::new("p1".into()));
    let mut terminal = Terminal::new(TestBackend::new(100, 24)).unwrap();
    terminal.draw(|frame| app.draw(frame)).unwrap();
    let text: String = terminal
        .backend()
        .buffer()
        .content()
        .iter()
        .map(|cell| cell.symbol())
        .collect();
    assert!(text.contains("Addressing comment #1"));

    app.view.apply(&event("turn_finished", Some("c1"), json!({"role":"comment-orchestrator", "status":"failed", "error":"thread-store conflict: already has an active writer"})));
    assert!(app.view.comment_activity().is_none());
    terminal.draw(|frame| app.draw(frame)).unwrap();
    let text: String = terminal
        .backend()
        .buffer()
        .content()
        .iter()
        .map(|cell| cell.symbol())
        .collect();
    assert!(text.contains("#1 [failed]"));
    assert!(text.contains("already has an active writer"));
    assert!(text.contains("r resolve/reopen"));
    assert_eq!(
        app.plan_view.as_mut().unwrap().key(
            KeyEvent::new(KeyCode::Char('r'), KeyModifiers::NONE),
            &app.view
        ),
        antislop::lean::tui::PlanAction::ToggleResolveComment {
            id: 1,
            next_status: "resolved".into()
        }
    );
    app.view.apply(&event(
        "turn_started",
        Some("c2"),
        json!({"role":"comment-orchestrator", "provider":"codex", "comments":[2]}),
    ));
    assert!(
        app.view
            .orchestrator_activity()
            .unwrap()
            .contains("comment #2")
    );
    assert_eq!(app.view.comment_state(1), "failed");
}

#[test]
fn graph_cards_show_semantic_summaries_and_preserve_full_details() {
    use antislop::lean::tui::{
        graph::{Canvas, Graph, HEIGHT, WIDTH},
        view::{Agent, TaskRow, View},
    };
    let mut view = View::default();
    view.tasks.push(TaskRow {
        id: "t1".into(),
        title: "Improve storage 👩‍💻 e\u{301}".into(),
        status: "working".into(),
        summary: Some("Improve  storage\n behavior 👩‍💻 e\u{301}.".into()),
        reviewer_summary: Some("Review storage correctness.".into()),
        goal: format!(
            "{} src/file.rs TASK_END",
            "Long task description ".repeat(35)
        ),
        focus: format!("{} REVIEW_END", "Review all required behavior ".repeat(12)),
        risks: vec!["RISK_END".into()],
        ..Default::default()
    });
    for active_role in ["worker", "reviewer"] {
        view.tasks[0].status = if active_role == "worker" {
            "working"
        } else {
            "reviewing"
        }
        .into();
        view.agents.insert(
            format!("{active_role}:t1"),
            Agent {
                running: true,
                activity: "exec cargo check".into(),
                ..Default::default()
            },
        );
        let graph = Graph::new(&view);
        let worker = graph.node("worker:t1").unwrap();
        let reviewer = graph.node("reviewer:t1").unwrap();
        assert_eq!(reviewer.key, worker.key);
        assert_eq!(reviewer.group, worker.group);
        for key in ["worker:t1", "reviewer:t1"] {
            let node = graph.node(key).unwrap();
            assert!(node.height <= HEIGHT, "card height stays bounded");
            let mut canvas = Canvas::new_window(node.x, node.y, WIDTH, node.height);
            graph.render(&view, &mut canvas, Relations::all(), key);
            let text = canvas.lines().join("\n");
            assert!(
                !text.contains("TASK_END")
                    && !text.contains("REVIEW_END")
                    && !text.contains("RISK_END")
            );
            assert!(!text.contains("src/file.rs"));
            assert!(text.contains("exec cargo check"), "{text}");
            assert!(text.contains("Improve storage"), "{text}");
            assert!(text.contains("👩‍💻") && text.contains("e\u{301}"), "{text}");
            let mut details = Details::new(key.into());
            details.show_info = true;
            let full = details
                .lines(&view)
                .into_iter()
                .map(|(_, text)| text)
                .collect::<Vec<_>>()
                .join("\n");
            assert!(
                full.contains("TASK_END")
                    && full.contains("REVIEW_END")
                    && full.contains("src/file.rs")
            );
            if key.starts_with("reviewer") {
                assert!(full.contains("RISK_END"));
            }
        }
        for (_, _, path) in graph.edge_routes(Relations::all()) {
            for node in graph.nodes.iter().filter(|node| node.visible) {
                assert!(!Graph::route_intersects_card(&path, node));
            }
        }
    }
}

#[test]
fn graph_scrolls_through_many_short_cards() {
    use antislop::lean::tui::{
        graph::{Graph, HEIGHT},
        view::TaskRow,
    };
    let mut app = App::test_app();
    app.view.tasks = (0..12)
        .map(|i| TaskRow {
            id: format!("t{i}"),
            title: format!("Task {i}"),
            summary: Some(format!("Perform task {i}.")),
            reviewer_summary: Some(format!("Check task {i}.")),
            ..Default::default()
        })
        .collect();
    app.set_focus(Focus::Graph);
    app.selected = "worker:t0".into();
    let mut terminal = Terminal::new(TestBackend::new(180, 32)).unwrap();
    terminal.draw(|frame| app.draw(frame)).unwrap();
    let start = app.offset.1;
    assert!(app.key(KeyEvent::new(KeyCode::PageDown, KeyModifiers::NONE)));
    terminal.draw(|frame| app.draw(frame)).unwrap();
    assert!(app.offset.1 > start);
    for _ in 0..30 {
        app.key(KeyEvent::new(KeyCode::Down, KeyModifiers::NONE));
    }
    terminal.draw(|frame| app.draw(frame)).unwrap();
    assert!(app.offset.1 > start);
    let last = Graph::new_with_viewport(
        &app.view,
        &Default::default(),
        &Default::default(),
        Default::default(),
        app.graph_viewport,
    );
    let bottom = last.nodes.iter().map(|node| node.y).max().unwrap();
    assert_eq!(
        last.node(&app.selected).unwrap().y,
        bottom,
        "{}",
        app.selected
    );
    let text: String = terminal
        .backend()
        .buffer()
        .content()
        .iter()
        .map(|cell| cell.symbol())
        .collect();
    assert!(
        text.contains("Task 11"),
        "the final short card must be reachable: {text}"
    );
    let graph = Graph::new(&app.view);
    assert!(
        graph
            .nodes
            .iter()
            .filter(|node| node.key.contains(':'))
            .all(|node| node.height <= HEIGHT)
    );
    assert!(app.key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE)));
    assert_eq!(app.navigation.background_focus, Focus::Graph);
}

#[test]
fn escape_never_quits_and_q_quits_views_while_editors_keep_text() {
    for focus in [Focus::Chat, Focus::Graph] {
        let mut app = App::test_app();
        app.set_focus(focus);
        assert!(app.key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE)));
        assert!(!app.key(KeyEvent::new(KeyCode::Char('q'), KeyModifiers::NONE)));
    }
    let mut app = App::test_app();
    app.plan_view = Some(antislop::lean::tui::PlanView::new("p1".into()));
    assert!(app.key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE)));
    assert!(app.plan_view.is_none());
    app.open_details("orchestrator".into());
    assert!(!app.key(KeyEvent::new(KeyCode::Char('q'), KeyModifiers::NONE)));
    app.details = None;
    app.editor = Some(Editor {
        diff_anchor: None,
        target: "plan:p1".into(),
        input: InputBuffer::new(),
    });
    assert!(app.key(KeyEvent::new(KeyCode::Char('q'), KeyModifiers::NONE)));
    assert_eq!(app.editor.as_ref().unwrap().input.text, "q");
    assert!(!app.key(KeyEvent::new(KeyCode::Char('c'), KeyModifiers::CONTROL)));
}

#[test]
fn large_multiline_paste_keeps_the_cursor_and_last_line_visible() {
    let mut app = App::test_app();
    app.key(KeyEvent::new(KeyCode::Char('i'), KeyModifiers::NONE));
    app.paste(&"\n".repeat(LARGE_PASTE_BYTES));
    app.paste("finish");
    let (col, row) = app.input.visual_cursor(58);
    assert_eq!(col, 6);
    assert_eq!(row, LARGE_PASTE_BYTES);

    app.key(KeyEvent::new(KeyCode::Up, KeyModifiers::NONE));
    assert_eq!(app.input.visual_cursor(58).1, LARGE_PASTE_BYTES - 1);
    app.key(KeyEvent::new(KeyCode::Down, KeyModifiers::NONE));
    assert_eq!(app.input.visual_cursor(58).1, LARGE_PASTE_BYTES);
    app.input.move_buffer_end();

    let mut terminal = Terminal::new(TestBackend::new(60, 12)).unwrap();
    terminal.draw(|frame| app.draw(frame)).unwrap();
    assert_eq!(
        app.input_shown,
        LARGE_PASTE_BYTES - usize::from(app.direction_input_area.height - 1)
    );
    let cursor = terminal.get_cursor_position().unwrap();
    assert_eq!(cursor.y, 10);
    assert_eq!(terminal.backend().buffer()[(3, cursor.y)].symbol(), "f");

    app.editor = Some(Editor {
        diff_anchor: None,
        target: "worker:t1".into(),
        input: app.input.clone(),
    });
    terminal.draw(|frame| app.draw(frame)).unwrap();
    let cursor = terminal.get_cursor_position().unwrap();
    assert_eq!(cursor.y, 9);
    assert_eq!(terminal.backend().buffer()[(1, cursor.y)].symbol(), "f");
}

#[test]
fn full_width_drafts_show_the_cursor_after_the_last_character() {
    let mut terminal = Terminal::new(TestBackend::new(60, 12)).unwrap();
    for text in ["a".repeat(58), "漢".repeat(29)] {
        let mut app = App::test_app();
        app.key(KeyEvent::new(KeyCode::Char('i'), KeyModifiers::NONE));
        app.input = InputBuffer::with_text(&text);
        terminal.draw(|frame| app.draw(frame)).unwrap();
        let cursor = terminal.get_cursor_position().unwrap();
        let (col, _) = app.input.visual_cursor(app.input_width);
        assert_eq!(usize::from(cursor.x), 3 + usize::from(col));
        assert_eq!(
            terminal.backend().buffer()[(cursor.x, cursor.y)].symbol(),
            " "
        );

        app.editor = Some(Editor {
            diff_anchor: None,
            target: "worker:t1".into(),
            input: InputBuffer::with_text(text),
        });
        terminal.draw(|frame| app.draw(frame)).unwrap();
        let cursor = terminal.get_cursor_position().unwrap();
        let (col, _) = app
            .editor
            .as_ref()
            .unwrap()
            .input
            .visual_cursor(app.editor_width);
        assert_eq!(usize::from(cursor.x), 1 + usize::from(col));
        assert_eq!(
            terminal.backend().buffer()[(cursor.x, cursor.y)].symbol(),
            " "
        );
    }
}

#[test]
fn long_pasted_search_queries_keep_the_cursor_at_the_visible_end() {
    let mut terminal = Terminal::new(TestBackend::new(60, 12)).unwrap();
    for len in [LARGE_PASTE_BYTES - 2, LARGE_PASTE_BYTES] {
        let mut app = App::test_app();
        app.picker = Some(Picker::new(Kind::History));
        app.paste(&"a".repeat(len));
        terminal.draw(|frame| app.draw(frame)).unwrap();
        let cursor = terminal.get_cursor_position().unwrap();
        // At 60 columns, the viewport uses the available width and keeps
        // the query cursor in the last interior cell.
        assert_eq!(cursor.x, 57);
    }
}

#[test]
fn long_activity_labels_fit_the_grouped_canvas_card() {
    let mut app = App::test_app();
    app.set_focus(Focus::Graph);
    app.view.activity = Some("a".repeat(LARGE_PASTE_BYTES - 1));
    let mut terminal = Terminal::new(TestBackend::new(120, 30)).unwrap();
    terminal.draw(|frame| app.draw(frame)).unwrap();
    let rendered: String = terminal
        .backend()
        .buffer()
        .content
        .iter()
        .map(|cell| cell.symbol())
        .collect();
    assert!(!rendered.contains(" now "));
    assert!(rendered.contains(&"a".repeat(20)));
    let header: String = terminal.backend().buffer().content[..120]
        .iter()
        .map(|cell| cell.symbol())
        .collect();
    assert!(!header.contains("aaaa"));
    let rows: Vec<String> = (0..30)
        .map(|y| {
            (0..120)
                .map(|x| terminal.backend().buffer()[(x, y)].symbol())
                .collect()
        })
        .collect();
    // Oversized updates are clipped to their card, without filling the header.
    assert_eq!(rows.iter().filter(|row| row.contains("aaaa")).count(), 1);
}

#[test]
fn tui_input_buffer_unicode_character_boundary_safety() {
    let mut buf = InputBuffer::new();
    assert!(buf.is_empty());
    assert_eq!(buf.len(), 0);

    // Polish diacritics (multi-byte UTF-8: 2 bytes each)
    buf.insert_str("abąćęł");
    assert_eq!(buf.text, "abąćęł");
    assert_eq!(buf.cursor, "abąćęł".len());

    // Backspace on multi-byte char removes exact code point
    assert!(buf.backspace());
    assert_eq!(buf.text, "abąćę");
    assert_eq!(buf.cursor, "abąćę".len());

    // Insert 4-byte emoji
    buf.insert_char('🦀');
    assert_eq!(buf.text, "abąćę🦀");
    assert_eq!(buf.cursor, "abąćę🦀".len());

    // Move left past emoji (4 bytes)
    buf.move_left();
    assert_eq!(buf.cursor, "abąćę".len());

    // Delete forward deletes emoji
    assert!(buf.delete());
    assert_eq!(buf.text, "abąćę");

    // Home / End
    buf.move_home();
    assert_eq!(buf.cursor, 0);
    buf.move_end();
    assert_eq!(buf.cursor, buf.len());

    // Word navigation and deletion
    buf.clear();
    buf.insert_str("first second third");
    buf.move_word_left();
    assert_eq!(buf.cursor, "first second ".len());
    buf.delete_word_back();
    assert_eq!(buf.text, "first third");
    assert_eq!(buf.cursor, "first ".len());

    buf.delete_to_start();
    assert_eq!(buf.text, "third");
    assert_eq!(buf.cursor, 0);

    buf.move_end();
    buf.insert_str(" i czwarte");
    buf.move_home();
    buf.move_right(); // on 'r'
    buf.delete_to_end();
    assert_eq!(buf.text, "t");
}

#[test]
fn tui_visual_lines_and_cjk_double_width() {
    // CJK character "漢" has width 2, ASCII "a" has width 1
    let text = "a漢b";
    let lines = compute_visual_lines(text, 10);
    assert_eq!(lines.len(), 1);
    assert_eq!(lines[0].width, 4); // 1 + 2 + 1 = 4 visual columns

    // Wrapping on width limit
    let long_text = "the first line of text that should wrap onto the next line";
    let wrapped = compute_visual_lines(long_text, 20);
    assert!(wrapped.len() > 1);
    for line in &wrapped {
        assert!(line.width <= 20);
    }
}

#[test]
fn tui_paste_sanitization_preserves_full_unicode_text() {
    // Normalization of CRLF and CR
    let raw = "line 1\r\nline 2\rline 3";
    let sanitized = sanitize_paste(raw);
    assert_eq!(sanitized, "line 1\nline 2\nline 3");

    // Single-line paste flattens newlines to space and trims
    let single = sanitize_single_line_paste("  command\r\n argument  \n");
    assert_eq!(single, "command  argument");

    // Large Unicode pastes remain intact.
    let unit = "abąćęł cńódź efżó ";
    let repeat_count = (LARGE_PASTE_BYTES / unit.len()) + 10;
    let huge = unit.repeat(repeat_count);
    assert!(huge.len() > LARGE_PASTE_BYTES);

    let capped = sanitize_paste(&huge);
    assert_eq!(capped, huge);
    assert!(capped.is_char_boundary(capped.len()));
}

#[test]
fn tui_terminal_guard_and_footer_hints() {
    assert_eq!(MIN_TERM_WIDTH, 12);
    assert_eq!(MIN_TERM_HEIGHT, 5);

    // Below 12x5 guard
    let backend_small = TestBackend::new(11, 4);
    let mut term_small = Terminal::new(backend_small).unwrap();
    let mut triggered = false;
    term_small
        .draw(|f| {
            triggered = draw_min_term_guard(f, f.area());
        })
        .unwrap();
    assert!(triggered);
    let buf = term_small.backend().buffer();
    let rendered: String = buf.content.iter().map(|c| c.symbol()).collect();
    let normalized = rendered.split_whitespace().collect::<Vec<_>>().join(" ");
    assert!(normalized.contains("Terminal too small (min. 12x5 required)"));

    // At 12x5 minimum guard passes
    let backend_ok = TestBackend::new(12, 5);
    let mut term_ok = Terminal::new(backend_ok).unwrap();
    let mut triggered_ok = false;
    term_ok
        .draw(|f| {
            triggered_ok = draw_min_term_guard(f, f.area());
        })
        .unwrap();
    assert!(!triggered_ok);

    // Empty state
    let mut term_empty = Terminal::new(TestBackend::new(80, 24)).unwrap();
    let mut empty = App::test_app();
    empty.open_details("conversation".into());
    empty.navigation.update_presentation(|presentation| {
        presentation.tab = WorkbenchTab::Conversation;
    });
    term_empty.draw(|frame| empty.draw(frame)).unwrap();
    let drawn: String = term_empty
        .backend()
        .buffer()
        .content()
        .iter()
        .map(|cell| cell.symbol())
        .collect();
    assert!(
        drawn.contains("No messages in this conversation."),
        "{drawn}"
    );

    // Prioritized footer hints
    let hint_120 = main_footer_hint(PanelFocus::Chat, false, false, None, 120);
    assert!(hint_120.contains("i type") && hint_120.contains("? help"));
    let hint_75 = main_footer_hint(PanelFocus::Chat, false, false, None, 75);
    assert!(hint_75.contains(": actions"));
    let hint_50 = main_footer_hint(PanelFocus::Chat, false, false, None, 50);
    assert!(hint_50.contains("i type") && !hint_50.contains("? help"));
}

#[test]
fn app_interaction_sequences_editing_and_paste() {
    let mut app = App::test_app();
    app.key(KeyEvent::new(KeyCode::Char('i'), KeyModifiers::NONE));
    let backend = TestBackend::new(80, 24);
    let mut terminal = Terminal::new(backend).unwrap();

    // 1. Synthetic character entry with Unicode letter test vectors
    for ch in "abąćęł cńódź efżó".chars() {
        app.key(KeyEvent::new(KeyCode::Char(ch), KeyModifiers::NONE));
    }
    assert_eq!(app.input.text, "abąćęł cńódź efżó");
    assert_eq!(app.input.cursor, "abąćęł cńódź efżó".len());

    // 2. Word jump and deletion
    app.key(KeyEvent::new(KeyCode::Left, KeyModifiers::CONTROL));
    assert_eq!(app.input.cursor, "abąćęł cńódź ".len());

    app.key(KeyEvent::new(KeyCode::Char('w'), KeyModifiers::CONTROL));
    assert_eq!(app.input.text, "abąćęł efżó");

    // 3. Clear line to start and end
    app.key(KeyEvent::new(KeyCode::Char('u'), KeyModifiers::CONTROL));
    assert_eq!(app.input.text, "efżó");
    assert_eq!(app.input.cursor, 0);

    app.key(KeyEvent::new(KeyCode::Char('e'), KeyModifiers::CONTROL));
    assert_eq!(app.input.cursor, "efżó".len());

    // 4. Multiline editing via Alt+Enter and Ctrl+J
    app.key(KeyEvent::new(KeyCode::Enter, KeyModifiers::ALT));
    for ch in "second line".chars() {
        app.key(KeyEvent::new(KeyCode::Char(ch), KeyModifiers::NONE));
    }
    app.key(KeyEvent::new(KeyCode::Char('j'), KeyModifiers::CONTROL));
    for ch in "third line".chars() {
        app.key(KeyEvent::new(KeyCode::Char(ch), KeyModifiers::NONE));
    }
    assert_eq!(app.input.text, "efżó\nsecond line\nthird line");

    // Multiline vertical cursor navigation
    app.key(KeyEvent::new(KeyCode::Up, KeyModifiers::NONE));
    let (_, row) = app.input.visual_cursor(app.input_width.max(1));
    assert_eq!(row, 1, "Cursor should move up to line 1");

    // 5. Bracketed paste with newline normalization
    app.input.clear();
    app.paste("wklejka 1\r\nwklejka 2\r");
    assert_eq!(app.input.text, "wklejka 1\nwklejka 2\n");

    // 6. Large paste remains intact without a truncation notice
    let big = "a".repeat(LARGE_PASTE_BYTES + 100);
    app.paste(&big);
    assert!(app.input.text.ends_with(&big));
    assert_ne!(
        app.notice.as_deref(),
        Some("Pasted text truncated to 64 KB")
    );

    // 7. Review visual rendering with TestBackend
    terminal
        .draw(|f| {
            app.draw(f);
        })
        .unwrap();
    let text: String = terminal
        .backend()
        .buffer()
        .content
        .iter()
        .map(|c| c.symbol())
        .collect();
    assert!(
        text.contains("aaaa"),
        "the full paste remains visible in the input"
    );
    assert!(!text.contains("truncated to"));
}

#[test]
fn help_key_follows_the_active_view_and_preserves_navigation() {
    for help in [
        Help::Graph,
        Help::Graph,
        Help::Details,
        Help::Diff,
        Help::Comment,
    ] {
        let mut app = App::test_app();
        app.input = InputBuffer::with_text("chat draft?");
        if help != Help::Graph {
            app.set_focus(Focus::Graph);
            app.selected = "worker:t1".into();
        }
        if matches!(help, Help::Details | Help::Diff | Help::Comment) {
            let mut details = Details::new("worker:t1".into());
            details.tab = antislop::lean::tui::details::CONVERSATION;
            details.scroll = 3;
            app.details = Some(details);
        }
        if matches!(help, Help::Diff | Help::Comment) {
            app.diff = Some(DiffView::new("t1".into()));
        }
        if help == Help::Comment {
            app.editor = Some(Editor {
                diff_anchor: None,
                target: "diff:t1:src/main.rs:3".into(),
                input: InputBuffer::with_text("comment draft?"),
            });
        }

        let mut terminal = Terminal::new(TestBackend::new(60, 12)).unwrap();
        terminal.draw(|frame| app.draw(frame)).unwrap();
        let details_scroll = app.details.as_ref().map(|details| details.scroll);
        let diff_target = app.diff.as_ref().and_then(DiffView::target);
        let owner_types_question_mark = help == Help::Comment;
        if owner_types_question_mark {
            app.help = Some(help);
        } else {
            assert!(app.key(KeyEvent::new(KeyCode::Char('?'), KeyModifiers::NONE)));
        }
        assert_eq!(app.help, Some(help));
        terminal.draw(|frame| app.draw(frame)).unwrap();
        assert!(!terminal.backend().cursor_visible());
        assert!(app.key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE)));
        assert!(app.help.is_none());
        assert_eq!(app.input.text, "chat draft?");
        assert_eq!(
            app.diff.is_some(),
            matches!(help, Help::Diff | Help::Comment)
        );
        if let Some(details) = &app.details {
            assert_eq!(details.tab, antislop::lean::tui::details::CONVERSATION);
            assert_eq!(Some(details.scroll), details_scroll);
        }
        assert_eq!(app.diff.as_ref().and_then(DiffView::target), diff_target);
        if let Some(editor) = &app.editor {
            assert_eq!(editor.target, "diff:t1:src/main.rs:3");
            assert_eq!(editor.input.text, "comment draft?");
        }
        if let Some(picker) = &app.picker {
            assert_eq!(picker.query, "approvals");
            assert_eq!(picker.selected, 1);
        }
    }
}

#[test]
fn help_blocks_typing_and_action_shortcuts_until_explicitly_dismissed() {
    let mut app = App::test_app();
    app.input = InputBuffer::with_text("draft");
    for dismiss in [KeyCode::Esc, KeyCode::Char('?'), KeyCode::Char('?')] {
        app.key(KeyEvent::new(KeyCode::Char('?'), KeyModifiers::NONE));
        for ch in "accidentally typed text".chars() {
            app.key(KeyEvent::new(KeyCode::Char(ch), KeyModifiers::NONE));
        }
        for ch in ['a', 'r', 'x', 'n', 'p', 'f', 'u'] {
            app.key(KeyEvent::new(KeyCode::Char(ch), KeyModifiers::CONTROL));
        }
        for code in [KeyCode::Enter, KeyCode::Tab, KeyCode::Backspace] {
            app.key(KeyEvent::new(code, KeyModifiers::NONE));
        }
        app.paste("pasted text");
        assert_eq!(app.help, Some(Help::Graph));
        assert_eq!(app.input.text, "draft");
        assert_eq!(app.navigation.background_focus, Focus::Graph);
        assert!(app.picker.is_none());

        app.key(KeyEvent::new(dismiss, KeyModifiers::NONE));
        assert!(app.help.is_none());
        assert_eq!(app.help_scroll, 0);
        app.key(KeyEvent::new(KeyCode::Char('i'), KeyModifiers::NONE));
        app.key(KeyEvent::new(KeyCode::Char('!'), KeyModifiers::NONE));
        assert_eq!(app.input.text, "draft!");
        app.input.backspace();
        app.key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
    }
}

#[test]
fn question_marks_remain_text_in_chat_comments_and_search() {
    let mut app = App::test_app();
    app.key(KeyEvent::new(KeyCode::Char('i'), KeyModifiers::NONE));
    let question_mark = KeyEvent::new(KeyCode::Char('?'), KeyModifiers::NONE);
    app.key(question_mark);
    assert_eq!(app.input.text, "?");
    assert!(app.help.is_none());

    app.editor = Some(Editor {
        diff_anchor: None,
        target: "worker:t1".into(),
        input: InputBuffer::new(),
    });
    app.key(question_mark);
    assert_eq!(app.editor.as_ref().unwrap().input.text, "?");
    assert!(app.help.is_none());
    app.picker = Some(Picker::new(Kind::History));
    app.key(question_mark);
    assert_eq!(app.picker.as_ref().unwrap().query, "?");
    assert!(app.help.is_none());

    let printable = "q7:/@ 👩\u{200d}💻";
    let type_all = |app: &mut App| {
        for ch in printable.chars() {
            assert!(app.key(KeyEvent::new(KeyCode::Char(ch), KeyModifiers::NONE)));
        }
    };
    type_all(&mut app);
    assert_eq!(app.picker.as_ref().unwrap().query, format!("?{printable}"));
    app.picker = None;
    type_all(&mut app);
    assert_eq!(
        app.editor.as_ref().unwrap().input.text,
        format!("?{printable}")
    );
    app.editor = None;
    type_all(&mut app);
    assert_eq!(app.input.text, format!("?{printable}"));
    assert!(app.help.is_none());
    assert!(app.picker.is_none());
}

#[test]
fn help_hides_the_picker_cursor_until_dismissed() {
    let mut app = App::test_app();
    let mut picker = Picker::new(Kind::History);
    picker.query = "saved query?".into();
    app.picker = Some(picker);
    let mut terminal = Terminal::new(TestBackend::new(60, 12)).unwrap();
    terminal.draw(|frame| app.draw(frame)).unwrap();
    assert!(terminal.backend().cursor_visible());

    app.help = Some(Help::Chat);
    assert_eq!(
        app.help,
        Some(Help::Chat),
        "the picker types `?`, so help is opened over it directly"
    );
    terminal.draw(|frame| app.draw(frame)).unwrap();
    assert!(!terminal.backend().cursor_visible());
    assert!(app.key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE)));
    terminal.draw(|frame| app.draw(frame)).unwrap();
    assert!(terminal.backend().cursor_visible());
    assert_eq!(app.picker.as_ref().unwrap().query, "saved query?");
}

#[test]
fn app_modal_ownership_and_isolation() {
    let mut app = App::test_app();
    app.terminal_area = Rect::new(0, 0, 60, 12);
    app.input = InputBuffer::with_text("draft to preserve");

    // 1. Help modal key ownership and navigation
    app.show_help(Help::Chat);
    assert!(app.help.is_some());

    // Typing inside help does NOT alter chat draft
    for ch in "typing in help".chars() {
        app.key(KeyEvent::new(KeyCode::Char(ch), KeyModifiers::NONE));
        assert_eq!(app.help, Some(Help::Chat));
    }
    assert_eq!(app.input.text, "draft to preserve");

    // Help navigation keys at 60x12
    app.show_help(Help::Chat);
    let max_scroll = app.help_max_scroll();
    assert!(max_scroll > 0);

    // End clamps to max_scroll
    app.key(KeyEvent::new(KeyCode::End, KeyModifiers::NONE));
    assert_eq!(app.help_scroll, max_scroll);

    // Down and PageDown at bottom stay clamped without overflow
    app.key(KeyEvent::new(KeyCode::Down, KeyModifiers::NONE));
    assert_eq!(app.help_scroll, max_scroll);
    app.key(KeyEvent::new(KeyCode::PageDown, KeyModifiers::NONE));
    assert_eq!(app.help_scroll, max_scroll);

    // Up immediately moves up
    app.key(KeyEvent::new(KeyCode::Up, KeyModifiers::NONE));
    assert_eq!(app.help_scroll, max_scroll - 1);

    // Paste in help is ignored
    app.paste("ignore paste in help");
    assert_eq!(app.input.text, "draft to preserve");

    // Esc closes help and preserves draft
    app.key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
    assert!(app.help.is_none());
    assert_eq!(app.input.text, "draft to preserve");

    // 2. Command picker modal ownership
    app.key(KeyEvent::new(KeyCode::Char(':'), KeyModifiers::NONE));
    assert!(app.picker.is_some());

    // Typing routes to picker query, draft untouched
    app.key(KeyEvent::new(KeyCode::Char('p'), KeyModifiers::NONE));
    app.key(KeyEvent::new(KeyCode::Char('l'), KeyModifiers::NONE));
    assert_eq!(app.picker.as_ref().unwrap().query, "pl");
    assert_eq!(app.input.text, "draft to preserve");

    // Paste into picker is sanitized to single line
    app.paste("an\r\n");
    assert_eq!(app.picker.as_ref().unwrap().query, "plan");
    assert_eq!(app.input.text, "draft to preserve");

    // Esc dismisses picker
    app.key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
    assert!(app.picker.is_none());
    assert_eq!(app.input.text, "draft to preserve");

    // 3. Comment editor modal ownership
    app.editor = Some(Editor {
        diff_anchor: None,
        target: "worker:t1".into(),
        input: InputBuffer::new(),
    });
    assert!(app.editor.is_some());

    app.key(KeyEvent::new(KeyCode::Char('k'), KeyModifiers::NONE));
    app.key(KeyEvent::new(KeyCode::Char('o'), KeyModifiers::NONE));
    assert_eq!(app.editor.as_ref().unwrap().input.text, "ko");
    assert_eq!(app.input.text, "draft to preserve");

    app.key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
    assert!(app.editor.is_none());
    assert_eq!(app.input.text, "draft to preserve");
}

#[test]
fn modal_round_trip_preserves_unicode_draft_and_grapheme_editing() {
    let mut app = App::test_app();
    app.key(KeyEvent::new(KeyCode::Char('i'), KeyModifiers::NONE));
    let draft = "draft 👩‍💻e\u{0301}";
    app.input = InputBuffer::with_text(draft);
    let cursor = app.input.cursor;

    app.show_help(Help::Chat);
    app.key(KeyEvent::new(KeyCode::Char('x'), KeyModifiers::NONE));
    app.key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));

    assert_eq!(app.input.text, draft);
    assert_eq!(app.input.cursor, cursor);
    app.key(KeyEvent::new(KeyCode::Backspace, KeyModifiers::NONE));
    assert_eq!(app.input.text, "draft 👩‍💻");
    assert_eq!(app.input.cursor, app.input.text.len());
}

#[test]
fn app_fake_request_capture_through_app() {
    let dir = test_tempdir();
    let sock_path = test_socket(dir.path());

    let listener = UnixListener::bind(&sock_path).unwrap();
    let (tx, rx) = mpsc::channel::<Value>();

    let handle = thread::spawn(move || {
        for _ in 0..8 {
            let (stream, _) = listener.accept().unwrap();
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            let mut line = String::new();
            reader.read_line(&mut line).unwrap();
            let parsed: Value = serde_json::from_str::<Value>(&line).unwrap()["request"].clone();
            tx.send(parsed).unwrap();

            let mut writer = stream;
            let _ = writer.write_all(b"{\"data\":null,\"error\":null}\n");
            let _ = writer.flush();
        }
    });

    let client = Client::at(dir.path());
    let (mut app, rx_updates) = App::test_app_with_client(client);
    app.key(KeyEvent::new(KeyCode::Char('i'), KeyModifiers::NONE));
    let pump_until = |app: &mut App, predicate: fn(&antislop::lean::tui::Update) -> bool| {
        let start = Instant::now();
        while start.elapsed() < Duration::from_secs(5) {
            if let Ok(update) = rx_updates.recv_timeout(Duration::from_millis(50)) {
                let matched = predicate(&update);
                app.apply_update(update);
                if matched {
                    return;
                }
            }
        }
        panic!("pump_until timed out waiting for matching update");
    };

    // 1. Chat Send request via Enter key
    app.input = InputBuffer::with_text("message to the orchestrator");
    app.key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
    let req = rx.recv_timeout(Duration::from_secs(120)).unwrap();
    assert_eq!(req["op"], "send");
    assert_eq!(req["conversation"], "test-conv");
    assert_eq!(req["text"], "message to the orchestrator");
    assert!(app.input.is_empty(), "Send must clear chat draft");
    pump_until(&mut app, |u| {
        matches!(u, antislop::lean::tui::Update::SendResult { .. })
    });

    app.view.plan = Some("p1".into());
    // 3. Pause and continue
    app.run_workflow(Command::Pause);
    let req = rx.recv_timeout(Duration::from_secs(120)).unwrap();
    assert_eq!(req["op"], "pause");
    assert_eq!(req["paused"], true);

    app.run_workflow(Command::Continue);
    let req = rx.recv_timeout(Duration::from_secs(120)).unwrap();
    assert_eq!(req["op"], "pause");
    assert_eq!(req["paused"], false);

    // 4. Cancel
    app.run_workflow(Command::Cancel);
    app.key(KeyEvent::new(KeyCode::Char('y'), KeyModifiers::NONE));
    let req = rx.recv_timeout(Duration::from_secs(120)).unwrap();
    assert_eq!(req["op"], "cancel");
    assert_eq!(req["conversation"], "test-conv");

    // 5. Plan accept
    app.view.apply(&json!({
        "seq": 1,
        "kind": "plan_proposed",
        "payload": {
            "plan": "plan-xyz",
            "scope_revision": "scope-change-1",
            "revision_token": "reviewed-scope-token",
            "tasks": [
                {"id": "t1", "title": "Kompilacja", "change_kind": "code"}
            ]
        }
    }));
    app.input = InputBuffer::with_text("Unsent draft 👩‍💻");
    app.run_workflow(Command::AcceptPlan);
    let req = rx.recv_timeout(Duration::from_secs(120)).unwrap();
    assert_eq!(req["op"], "resume");
    assert_eq!(req["plan"], "plan-xyz");
    assert_eq!(req["revision_token"], "reviewed-scope-token");
    assert_eq!(app.input.text, "Unsent draft 👩‍💻");

    // 6. Plan resume
    app.view.apply(&json!({
        "seq": 2,
        "kind": "task",
        "payload": {
            "id": "t1",
            "status": "failed"
        }
    }));
    app.run_workflow(Command::Resume);
    let req = rx.recv_timeout(Duration::from_secs(120)).unwrap();
    assert_eq!(req["op"], "resume");
    assert_eq!(req["conversation"], "test-conv");
    assert_eq!(req["plan"], "plan-xyz");

    // 7. Comment target from Graph
    app.key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
    app.navigation.screen = antislop::lean::tui::Screen::Graph;
    app.details = None;
    app.set_focus(Focus::Graph);
    app.selected = "worker:t1".into();
    app.key(KeyEvent::new(KeyCode::Char('c'), KeyModifiers::NONE));
    assert!(app.editor.is_some());
    assert_eq!(app.editor.as_ref().unwrap().target, "worker:t1");

    app.editor
        .as_mut()
        .unwrap()
        .input
        .insert_str("Comment on t1");
    app.key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
    let req = rx.recv_timeout(Duration::from_secs(120)).unwrap();
    assert_eq!(req["op"], "comment");
    assert_eq!(req["conversation"], "test-conv");
    assert_eq!(req["target"], "worker:t1");
    assert_eq!(req["text"], "Comment on t1");
    assert!(app.editor.is_none());
    pump_until(&mut app, |u| {
        matches!(u, antislop::lean::tui::Update::CommentResult { .. })
    });

    // 8. Comment target from Details
    app.details = Some(Details::new("worker:t2".into()));
    app.key(KeyEvent::new(KeyCode::Char('c'), KeyModifiers::NONE));
    assert!(app.editor.is_some());
    assert_eq!(app.editor.as_ref().unwrap().target, "worker:t2");

    app.editor
        .as_mut()
        .unwrap()
        .input
        .insert_str("Comment in t2 details");
    app.key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
    let req = rx.recv_timeout(Duration::from_secs(120)).unwrap();
    assert_eq!(req["op"], "comment");
    assert_eq!(req["conversation"], "test-conv");
    assert_eq!(req["target"], "worker:t2");
    assert_eq!(req["text"], "Comment in t2 details");
    assert!(app.editor.is_none());
    pump_until(&mut app, |u| {
        matches!(u, antislop::lean::tui::Update::CommentResult { .. })
    });

    handle.join().unwrap();
}

#[test]
fn chat_composer_sends_attached_images_with_text_and_confirms_success() {
    let dir = test_tempdir();
    let image = dir.path().join("wireframe.png");
    image::RgbImage::new(1, 1).save(&image).unwrap();
    let listener = UnixListener::bind(test_socket(dir.path())).unwrap();
    let (tx, rx) = mpsc::channel::<Value>();
    let server = thread::spawn(move || {
        let (stream, _) = listener.accept().unwrap();
        let mut reader = BufReader::new(stream.try_clone().unwrap());
        let mut line = String::new();
        reader.read_line(&mut line).unwrap();
        let request = serde_json::from_str::<Value>(&line).unwrap()["request"].clone();
        tx.send(request).unwrap();
        let mut writer = stream;
        writer
            .write_all(b"{\"data\":null,\"error\":null}\n")
            .unwrap();
        writer.flush().unwrap();
    });

    let (mut app, updates) = App::test_app_with_client(Client::at(dir.path()));
    app.key(KeyEvent::new(KeyCode::Char('i'), KeyModifiers::NONE));
    app.input = InputBuffer::with_text("review this image");
    app.paste(&image.to_string_lossy());
    app.submit();

    let request = rx.recv_timeout(Duration::from_secs(120)).unwrap();
    assert_eq!(request["op"], "send");
    assert_eq!(request["conversation"], "test-conv");
    assert_eq!(request["text"], "review this image");
    assert_eq!(request["images"][0], image.to_string_lossy().as_ref());
    assert!(
        request["operation_id"]
            .as_str()
            .is_some_and(|id| !id.is_empty())
    );
    assert!(app.input.is_empty());
    assert!(app.sending);
    let update = updates.recv_timeout(Duration::from_secs(120)).unwrap();
    assert!(matches!(update, Update::SendResult { result: Ok(()), .. }));
    app.apply_update(update);
    assert!(!app.sending);
    server.join().unwrap();
}

#[test]
fn agent_composer_sends_each_delivery_mode_to_the_selected_session() {
    let dir = test_tempdir();
    let listener = UnixListener::bind(test_socket(dir.path())).unwrap();
    let (tx, rx) = mpsc::channel::<Value>();
    let server = thread::spawn(move || {
        let (stream, _) = listener.accept().unwrap();
        let mut reader = BufReader::new(stream.try_clone().unwrap());
        let mut line = String::new();
        reader.read_line(&mut line).unwrap();
        let request = serde_json::from_str::<Value>(&line).unwrap()["request"].clone();
        tx.send(request).unwrap();
        let mut writer = stream;
        writer
            .write_all(b"{\"data\":null,\"error\":\"task fixture unavailable\"}\n")
            .unwrap();
        writer.flush().unwrap();
        for _ in 0..3 {
            let (stream, _) = listener.accept().unwrap();
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            let mut line = String::new();
            reader.read_line(&mut line).unwrap();
            let request = serde_json::from_str::<Value>(&line).unwrap()["request"].clone();
            tx.send(request).unwrap();
            let mut writer = stream;
            writer
                .write_all(b"{\"data\":null,\"error\":null}\n")
                .unwrap();
            writer.flush().unwrap();
        }
    });

    let (mut app, updates) = App::test_app_with_client(Client::at(dir.path()));
    app.conversation = "agent-conversation".into();
    app.view.plan = Some("plan-7".into());
    app.view.tasks.push(antislop::lean::tui::view::TaskRow {
        id: "task-key".into(),
        uuid: Some("task-uuid".into()),
        ..Default::default()
    });
    app.open_details("worker:task-key".into());
    assert_eq!(
        rx.recv_timeout(Duration::from_secs(120)).unwrap()["op"],
        "task"
    );
    let fetch = updates.recv_timeout(Duration::from_secs(120)).unwrap();
    assert!(matches!(fetch, Update::TaskFailed { .. }));
    app.apply_update(fetch);
    let details = app.details.as_mut().unwrap();
    details.task = Some(json!({"id":"task-uuid", "round":7, "_latest_run":"run-7"}));
    details.editing = true;
    let key = details.composer_key();

    for (mode, expected) in [
        (antislop::lean::store::Delivery::Queue, "queue"),
        (antislop::lean::store::Delivery::Steer, "steer"),
        (antislop::lean::store::Delivery::Interrupt, "interrupt"),
    ] {
        let text = format!("message in {expected} mode");
        {
            let details = app.details.as_ref().unwrap();
            let mut drafts = details.drafts.borrow_mut();
            let composer = drafts.entry(key.clone()).or_default();
            composer.input = InputBuffer::with_text(&text);
            composer.mode = mode;
        }
        app.key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
        let request = rx.recv_timeout(Duration::from_secs(120)).unwrap();
        assert_eq!(request["op"], "send_to_agent");
        assert_eq!(request["message"]["conversation"], "agent-conversation");
        assert_eq!(request["message"]["plan"], "plan-7");
        assert_eq!(request["message"]["recipient"], "worker:task-uuid");
        assert_eq!(request["message"]["delivery"], expected);
        assert_eq!(request["message"]["expected_round"], 7);
        assert_eq!(request["message"]["expected_run"], "run-7");
        assert_eq!(request["message"]["text"], text);
        let operation = request["message"]["operation_id"].as_str().unwrap();
        assert!(!operation.is_empty());

        let update = updates.recv_timeout(Duration::from_secs(120)).unwrap();
        let Update::AgentMessage {
            operation: confirmed,
            result: Ok(_),
            ..
        } = &update
        else {
            panic!("the daemon response must confirm the submitted operation");
        };
        assert_eq!(confirmed, operation);
        app.apply_update(update);
        let drafts = app.details.as_ref().unwrap().drafts.borrow();
        assert_eq!(drafts[&key].delivery.as_deref(), Some("queued"));
    }
    server.join().unwrap();
}

#[test]
fn app_graph_details_diff_navigation_and_search() {
    let mut app = App::test_app();

    app.view.apply(&json!({
        "seq": 1,
        "kind": "plan",
        "payload": {"change_kind":"none",
            "id": "p1",
            "status": "in_progress",
            "title": "Build",
            "tasks": [
                {"id": "t1", "title": "Backend", "status": "done", "dependencies": []},
                {"id": "t2", "title": "Frontend", "status": "in_progress", "dependencies": ["t1"]}
            ]
        }
    }));

    assert_eq!(app.navigation.background_focus, Focus::Graph);
    app.key(KeyEvent::new(KeyCode::Tab, KeyModifiers::NONE));
    assert_eq!(app.navigation.background_focus, Focus::Graph);
    assert!(
        app.navigation
            .work_selection
            .as_ref()
            .unwrap()
            .stage
            .is_some()
    );

    // Relations switch on and off one at a time; f opens the filter menu.
    assert_eq!(app.relations, Relations::default());
    app.key(KeyEvent::new(KeyCode::Char('4'), KeyModifiers::NONE));
    assert_eq!(app.relations, Relations::all());
    app.key(KeyEvent::new(KeyCode::Char('1'), KeyModifiers::NONE));
    assert!(!app.relations.depends && app.relations.supervises);
    app.key(KeyEvent::new(KeyCode::Char('f'), KeyModifiers::NONE));
    app.key(KeyEvent::new(KeyCode::Char('r'), KeyModifiers::NONE));
    app.key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
    assert_eq!(app.relations, Relations::default());
    assert_eq!(
        app.navigation.background_focus,
        Focus::Graph,
        "Esc closed only the menu"
    );

    // Arrow navigation in Graph
    app.key(KeyEvent::new(KeyCode::Right, KeyModifiers::NONE));
    app.key(KeyEvent::new(KeyCode::Down, KeyModifiers::NONE));

    // Enter routes the selected role to Workbench; graph detail rendering is
    // still covered explicitly here for its retained scroll and diff paths.
    app.selected = "worker:t1".into();
    app.key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
    assert_eq!(app.navigation.screen, Screen::Workbench);
    app.navigation.screen = Screen::Graph;
    app.graph_expanded = Some("worker:t1".into());
    app.key(KeyEvent::new(KeyCode::Char('3'), KeyModifiers::NONE));
    assert_eq!(app.graph_tab, 2);

    // d keeps the established diff review and comment path.
    app.key(KeyEvent::new(KeyCode::Char('d'), KeyModifiers::NONE));
    assert!(app.diff.is_some());
    assert_eq!(app.diff.as_ref().unwrap().task, "t1");

    // Diff tab navigation
    app.key(KeyEvent::new(KeyCode::Tab, KeyModifiers::NONE));

    // Esc from Diff returns to the expanded graph card.
    app.key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
    assert!(app.diff.is_none());
    assert!(app.details.is_some());
    assert_eq!(app.navigation.background_focus, Focus::Graph);
    assert_eq!(app.graph_expanded.as_deref(), Some("worker:t1"));
    app.graph_expanded = None;
    app.details = None;
    assert!(app.details.is_none());

    // Search in conversation history
    app.view.apply(&json!({
        "seq": 10,
        "kind": "message",
        "payload": {
            "author": "orchestrator",
            "text": "Wykryto problem ze schematem"
        }
    }));
    app.key(KeyEvent::new(KeyCode::Char('F'), KeyModifiers::NONE));
    assert!(app.picker.is_some());
    assert_eq!(app.picker.as_ref().unwrap().kind, Kind::History);

    // Type query and enter
    app.key(KeyEvent::new(KeyCode::Char('s'), KeyModifiers::NONE));
    app.key(KeyEvent::new(KeyCode::Char('c'), KeyModifiers::NONE));
    app.key(KeyEvent::new(KeyCode::Char('h'), KeyModifiers::NONE));
    app.key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));

    assert!(app.picker.is_none());
    assert_eq!(app.navigation.background_focus, Focus::Chat);
    assert_eq!(app.scroll, usize::MAX);
    assert!(app.found.is_some());
}

#[test]
fn enter_opens_workbench_and_graph_detail_state_remains_renderable() {
    use antislop::lean::tui::view::TaskRow;

    let mut app = App::test_app();
    app.view.tasks = vec![TaskRow {
        id: "t1".into(),
        title: "Alpha card content".into(),
        ..TaskRow::default()
    }];
    app.view.agents.insert(
        "orchestrator".into(),
        antislop::lean::tui::view::Agent {
            provider: "fixture-cli".into(),
            ..Default::default()
        },
    );
    app.set_focus(Focus::Graph);
    app.selected = "worker:t1".into();
    let mut terminal = Terminal::new(TestBackend::new(100, 30)).unwrap();

    app.key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
    assert_eq!(app.navigation.screen, Screen::Workbench);
    app.navigation.screen = Screen::Graph;
    app.graph_expanded = Some("worker:t1".into());
    terminal.draw(|frame| app.draw(frame)).unwrap();
    let initial_text: String = terminal
        .backend()
        .buffer()
        .content
        .iter()
        .map(|cell| cell.symbol())
        .collect();
    assert!(
        initial_text.contains("Alpha card content"),
        "{initial_text}"
    );

    // The arrows act inside the expanded card: ←/→ switch its tabs and the
    // selection stays on it.
    app.key(KeyEvent::new(KeyCode::Right, KeyModifiers::NONE));
    assert_eq!(app.graph_tab, 1);
    app.key(KeyEvent::new(KeyCode::Left, KeyModifiers::NONE));
    assert_eq!(app.graph_tab, 0);
    assert_eq!(app.selected, "worker:t1");
    assert_eq!(app.graph_expanded.as_deref(), Some("worker:t1"));
    assert!(app.details.is_some(), "tab switching preserves Details");

    // Closing the retained graph detail view restores ordinary graph navigation.
    app.graph_expanded = None;
    app.navigation.screen = Screen::Graph;
    app.set_focus(Focus::Graph);
    assert!(app.graph_expanded.is_none());
    assert!(app.details.is_some());
}

#[test]
fn expanded_graph_event_sequence_reflows_rendered_cards_and_edges() {
    use antislop::lean::tui::graph::Graph;
    use antislop::lean::tui::view::TaskRow;

    let mut app = App::test_app();
    app.view.tasks = vec![
        TaskRow {
            id: "t1".into(),
            title: "Café 👩‍💻 root".into(),
            summary: Some("Combining e\u{301} and a joined glyph 👩‍💻".into()),
            ..TaskRow::default()
        },
        TaskRow {
            id: "t2".into(),
            title: "Second root".into(),
            ..TaskRow::default()
        },
        TaskRow {
            id: "t3".into(),
            title: "First child".into(),
            depends_on: vec!["t1".into()],
            ..TaskRow::default()
        },
        TaskRow {
            id: "t4".into(),
            title: "Second child".into(),
            depends_on: vec!["t2".into()],
            ..TaskRow::default()
        },
        TaskRow {
            id: "t5".into(),
            title: "Joined child".into(),
            depends_on: vec!["t3".into(), "t4".into()],
            ..TaskRow::default()
        },
    ];
    app.set_focus(Focus::Graph);
    app.selected = "worker:t1".into();

    fn graph(app: &App) -> Graph {
        Graph::new_with_expanded(
            &app.view,
            &app.graph_scope,
            &app.graph_collapsed,
            app.graph_grouping,
            app.graph_viewport,
            app.graph_expanded.clone(),
            app.graph_tab,
        )
    }

    fn assert_geometry(graph: &Graph, dimensions: (u16, u16)) {
        let first = graph.node("worker:t1").unwrap();
        let second = graph.node("worker:t2").unwrap();
        println!(
            "event-layout terminal={}x{} expanded={:?} t1@{},{} {}x{} t2@{},{} {}x{}",
            dimensions.0,
            dimensions.1,
            graph.expanded,
            first.x,
            first.y,
            first.width,
            first.height,
            second.x,
            second.y,
            second.width,
            second.height
        );
        let cards: Vec<_> = graph.nodes.iter().filter(|node| node.visible).collect();
        for (index, left) in cards.iter().enumerate() {
            for right in &cards[index + 1..] {
                assert!(
                    left.x.saturating_add(left.width) <= right.x
                        || right.x.saturating_add(right.width) <= left.x
                        || left.y.saturating_add(left.height) <= right.y
                        || right.y.saturating_add(right.height) <= left.y,
                    "terminal={dimensions:?} overlapping cards: {left:?} and {right:?}"
                );
            }
        }
        for (from, to, path) in graph.edge_routes(Relations::all()) {
            for node in &cards {
                assert!(
                    !Graph::route_intersects_card(&path, node),
                    "terminal={dimensions:?} edge {from} -> {to} crosses card {} at ({},{})",
                    node.key,
                    node.x,
                    node.y
                );
            }
        }
    }

    let mut terminal = Terminal::new(TestBackend::new(160, 50)).unwrap();
    terminal.draw(|frame| app.draw(frame)).unwrap();
    let compact = graph(&app);
    assert_geometry(&compact, (160, 50));

    app.graph_expanded = Some("worker:t1".into());
    terminal.draw(|frame| app.draw(frame)).unwrap();
    let expanded_first = graph(&app);
    assert_geometry(&expanded_first, (160, 50));
    assert_ne!(
        expanded_first.node("worker:t1").unwrap().y,
        expanded_first.node("worker:t2").unwrap().y
    );

    // The arrows stay inside the expanded card; Enter closes it first.
    app.key(KeyEvent::new(KeyCode::Down, KeyModifiers::NONE));
    assert_eq!(app.selected, "worker:t1");
    app.graph_expanded = None;
    terminal.draw(|frame| app.draw(frame)).unwrap();
    let closed = graph(&app);
    let next = [
        (KeyCode::Left, -1, 0),
        (KeyCode::Right, 1, 0),
        (KeyCode::Up, 0, -1),
        (KeyCode::Down, 0, 1),
    ]
    .into_iter()
    .find_map(|(key, dx, dy)| {
        closed
            .neighbour("worker:t1", dx, dy)
            .filter(|next| next == "worker:t2")
            .map(|_| key)
    })
    .expect("second root remains reachable by graph navigation");
    app.key(KeyEvent::new(next, KeyModifiers::NONE));
    assert_eq!(app.selected, "worker:t2");
    terminal.draw(|frame| app.draw(frame)).unwrap();
    assert_geometry(&graph(&app), (160, 50));

    app.graph_expanded = Some("worker:t2".into());
    terminal.draw(|frame| app.draw(frame)).unwrap();
    let expanded_second = graph(&app);
    assert_geometry(&expanded_second, (160, 50));
    assert_eq!(
        expanded_second
            .nodes
            .iter()
            .filter(|node| node.visible && node.width > 40)
            .count(),
        1
    );

    app.graph_expanded = None;
    terminal.draw(|frame| app.draw(frame)).unwrap();
    assert_geometry(&graph(&app), (160, 50));

    let mut resized = Terminal::new(TestBackend::new(80, 24)).unwrap();
    resized.draw(|frame| app.draw(frame)).unwrap();
    assert_geometry(&graph(&app), (80, 24));
    let mut tiny = Terminal::new(TestBackend::new(11, 4)).unwrap();
    tiny.draw(|frame| app.draw(frame)).unwrap();
    assert!(app.graph_area.is_none());
}

#[test]
fn expanded_card_resize_redraws_same_app_with_margins_and_clipping() {
    use antislop::lean::tui::{graph, view::TaskRow};

    let mut app = App::test_app();
    app.view.tasks = vec![
        TaskRow {
            id: "t1".into(),
            title: "Root".into(),
            ..TaskRow::default()
        },
        TaskRow {
            id: "t2".into(),
            title: "Sibling".into(),
            depends_on: vec!["t1".into()],
            ..TaskRow::default()
        },
        TaskRow {
            id: "t3".into(),
            title: "Expanded child".into(),
            depends_on: vec!["t1".into()],
            ..TaskRow::default()
        },
    ];
    app.set_focus(Focus::Graph);
    app.selected = "worker:t3".into();

    let mut terminal = Terminal::new(TestBackend::new(120, 40)).unwrap();
    terminal.draw(|frame| app.draw(frame)).unwrap();
    let collapsed = graph::Graph::new_with_viewport(
        &app.view,
        &app.graph_scope,
        &app.graph_collapsed,
        app.graph_grouping,
        app.graph_viewport,
    );
    let collapsed_sibling = collapsed.node("worker:t2").unwrap();

    // Set a settled expansion directly so this test measures resize behavior,
    // not the time-dependent opening animation.
    app.graph_expanded = Some(app.selected.clone());
    app.graph_revealed = None;

    let mut previous_frame_origin = None;
    for (width, height) in [(120, 40), (80, 24)] {
        if width == 80 {
            app.view.tasks[2].depends_on = vec!["t2".into()];
            app.generation += 1;
        }
        terminal.backend_mut().resize(width, height);
        terminal.resize(Rect::new(0, 0, width, height)).unwrap();
        terminal.draw(|frame| app.draw(frame)).unwrap();

        let viewport = app
            .graph_area
            .expect("graph rendered at minimum dimensions");
        let graph = graph::Graph::new_with_expanded(
            &app.view,
            &app.graph_scope,
            &app.graph_collapsed,
            app.graph_grouping,
            app.graph_viewport,
            app.graph_expanded.clone(),
            app.graph_tab,
        );
        let node = graph
            .node("worker:t3")
            .expect("expanded node remains visible");
        let frame = graph
            .frames
            .iter()
            .find(|frame| frame.key == node.group.as_deref().unwrap())
            .expect("expanded card frame");
        let frame_origin = (frame.x, frame.y);
        if width == 80 {
            assert_ne!(
                frame_origin,
                previous_frame_origin.unwrap(),
                "resized layout must move the expanded frame"
            );
        }
        previous_frame_origin = Some(frame_origin);

        let frame_screen = (
            i32::from(viewport.x) + i32::from(frame.x) - i32::from(app.offset.0),
            i32::from(viewport.y) + i32::from(frame.y) - i32::from(app.offset.1),
        );
        let node_screen = (
            i32::from(viewport.x) + i32::from(node.x) - i32::from(app.offset.0),
            i32::from(viewport.y) + i32::from(node.y) - i32::from(app.offset.1),
        );
        if width >= 80 {
            for (label, (x, y), card_width, card_height) in [
                ("frame", frame_screen, frame.width, frame.height),
                ("node", node_screen, node.width, node.height),
            ] {
                assert_eq!(
                    x,
                    i32::from(viewport.x) + 1,
                    "{label} left {width}x{height}"
                );
                assert_eq!(y, i32::from(viewport.y) + 1, "{label} top {width}x{height}");
                assert_eq!(
                    x + i32::from(card_width),
                    i32::from(viewport.right()) - 1,
                    "{label} right {width}x{height}"
                );
                assert_eq!(
                    y + i32::from(card_height),
                    i32::from(viewport.bottom()) - 1,
                    "{label} bottom {width}x{height}"
                );
            }
            assert_eq!(
                (node.x, node.y, node.width, node.height),
                (frame.x, frame.y, frame.width, frame.height)
            );
        } else {
            for (label, (x, y), card_width, card_height) in [
                ("frame", frame_screen, frame.width, frame.height),
                ("node", node_screen, node.width, node.height),
            ] {
                let clipped_left = x.max(i32::from(viewport.x));
                let clipped_top = y.max(i32::from(viewport.y));
                let clipped_right = (x + i32::from(card_width)).min(i32::from(viewport.right()));
                let clipped_bottom = (y + i32::from(card_height)).min(i32::from(viewport.bottom()));
                assert!(
                    clipped_left < clipped_right && clipped_top < clipped_bottom,
                    "{label} is visible at {width}x{height}"
                );
                assert!(clipped_left >= i32::from(viewport.x));
                assert!(clipped_top >= i32::from(viewport.y));
                assert!(clipped_right <= i32::from(viewport.right()));
                assert!(clipped_bottom <= i32::from(viewport.bottom()));
            }
        }

        let ordinary = graph::Graph::new_with_viewport(
            &app.view,
            &app.graph_scope,
            &app.graph_collapsed,
            app.graph_grouping,
            app.graph_viewport,
        );
        let ordinary_sibling = ordinary.node("worker:t2").unwrap();
        let expanded_sibling = graph.node("worker:t2").unwrap();
        if width == 120 {
            assert_eq!(
                (ordinary_sibling.width, ordinary_sibling.height),
                (collapsed_sibling.width, collapsed_sibling.height),
                "collapsed layout changed while expanding a sibling"
            );
        }
        assert_eq!(
            (expanded_sibling.width, expanded_sibling.height),
            (ordinary_sibling.width, ordinary_sibling.height),
            "ordinary card dimensions changed at {width}x{height}"
        );

        if width == 120 {
            // Preserve a valid but stale offset and reveal marker into the
            // next draw. The viewport change must trigger reveal again.
            app.offset = (
                graph.width.saturating_sub(app.graph_viewport.unwrap().0),
                graph.height.saturating_sub(app.graph_viewport.unwrap().1),
            );
            app.graph_revealed = Some(app.selected.clone());
        }
    }
}

#[test]
fn graph_position_markers_follow_offscreen_nodes_and_resize() {
    use antislop::lean::tui::graph::Graph;
    use antislop::lean::tui::view::TaskRow;

    let mut app = App::test_app();
    app.view.tasks = (1..=24)
        .map(|n| TaskRow {
            id: format!("t{n}"),
            title: format!("Task {n}"),
            ..TaskRow::default()
        })
        .collect();
    app.set_focus(Focus::Graph);
    app.selected = "worker:t1".into();
    app.graph_revealed = Some(app.selected.clone());
    let mut terminal = Terminal::new(TestBackend::new(80, 24)).unwrap();
    terminal.draw(|frame| app.draw(frame)).unwrap();
    let graph = Graph::new_with_viewport(
        &app.view,
        &app.graph_scope,
        &app.graph_collapsed,
        app.graph_grouping,
        app.graph_viewport,
    );
    let (_, viewport_height) = app.graph_viewport.unwrap();
    assert!(
        graph.height > viewport_height,
        "graph fits without scrolling"
    );
    let area = app.graph_area.unwrap();
    let marker_x = area.x + area.width / 2;

    app.offset.1 = 0;
    terminal.draw(|frame| app.draw(frame)).unwrap();
    let buffer = terminal.backend().buffer();
    assert_eq!(buffer[(marker_x, area.y - 1)].symbol(), " ", "top boundary");
    assert_eq!(buffer[(marker_x, area.y + area.height)].symbol(), "↓");

    app.offset.1 = graph.height.saturating_sub(viewport_height);
    terminal.draw(|frame| app.draw(frame)).unwrap();
    let buffer = terminal.backend().buffer();
    assert_eq!(buffer[(marker_x, area.y - 1)].symbol(), "↑");
    assert_eq!(
        buffer[(marker_x, area.y + area.height)].symbol(),
        " ",
        "bottom boundary"
    );

    let mut resized = Terminal::new(TestBackend::new(120, 35)).unwrap();
    resized.draw(|frame| app.draw(frame)).unwrap();
    let resized_area = app.graph_area.unwrap();
    let (resized_width, resized_height) = app.graph_viewport.unwrap();
    assert_eq!(resized_area.width, resized_width);
    assert_eq!(resized_area.height, resized_height);
    let resized_graph = Graph::new_with_viewport(
        &app.view,
        &app.graph_scope,
        &app.graph_collapsed,
        app.graph_grouping,
        app.graph_viewport,
    );
    if resized_graph.height > resized_height {
        let buffer = resized.backend().buffer();
        let x = resized_area.x + resized_area.width / 2;
        assert_eq!(buffer[(x, resized_area.y - 1)].symbol(), "↑");
    }

    let mut tiny = Terminal::new(TestBackend::new(11, 4)).unwrap();
    tiny.draw(|frame| app.draw(frame)).unwrap();
    assert!(
        app.graph_area.is_none(),
        "small terminal disables graph markers"
    );
}

#[test]
fn expanded_card_content_measurements_cover_compact_near_full_and_wide_terminals() {
    use antislop::lean::tui::{graph::Graph, view::TaskRow};

    for (terminal_width, terminal_height) in [(80, 24), (120, 30), (160, 50)] {
        let mut app = App::test_app();
        app.view.tasks = vec![TaskRow {
            id: "t1".into(),
            title: "Measured card".into(),
            ..TaskRow::default()
        }];
        app.set_focus(Focus::Graph);
        app.selected = "worker:t1".into();
        app.graph_inspector_visible = false;
        app.graph_expanded = Some("worker:t1".into());

        let mut terminal =
            Terminal::new(TestBackend::new(terminal_width, terminal_height)).unwrap();
        terminal.draw(|frame| app.draw(frame)).unwrap();
        let viewport = app.graph_viewport.expect("graph viewport after render");
        let graph = Graph::new_with_expanded(
            &app.view,
            &app.graph_scope,
            &app.graph_collapsed,
            app.graph_grouping,
            Some(viewport),
            app.graph_expanded.clone(),
            app.graph_tab,
        );
        let card = graph.node("worker:t1").unwrap();
        let content = (card.width.saturating_sub(4), card.height.saturating_sub(5));
        let legacy_card = (56u16, viewport.1.saturating_sub(2).min(20));
        let legacy_content = (
            legacy_card.0.saturating_sub(4),
            legacy_card.1.saturating_sub(4),
        );
        assert!(content.0 > legacy_content.0);
        // The expanded task card and its shared outer border each keep a
        // one-cell margin on every side.
        assert_eq!(
            card.width + 2,
            viewport.0,
            "card keeps only its required margins"
        );
        assert_eq!(
            card.height + 2,
            viewport.1,
            "frame keeps one top and bottom cell"
        );
        assert!(graph.width <= viewport.0, "the graph fits the canvas");
        println!(
            "terminal={terminal_width}x{terminal_height} viewport={}x{} card={}x{} content={}x{} area={} legacy_card={}x{} legacy_content={}x{} area={}",
            viewport.0,
            viewport.1,
            card.width,
            card.height,
            content.0,
            content.1,
            usize::from(content.0) * usize::from(content.1),
            legacy_card.0,
            legacy_card.1,
            legacy_content.0,
            legacy_content.1,
            usize::from(legacy_content.0) * usize::from(legacy_content.1),
        );
    }
}

#[test]
fn app_incoming_updates_and_rendering() {
    let mut app = App::test_app();
    app.open_details("conversation".into());
    app.navigation.update_presentation(|presentation| {
        presentation.tab = antislop::lean::tui::WorkbenchTab::Conversation
    });
    let backend = TestBackend::new(80, 24);
    let mut terminal = Terminal::new(backend).unwrap();

    // 1. Initial empty render
    terminal
        .draw(|f| {
            app.draw(f);
        })
        .unwrap();
    let text1: String = terminal
        .backend()
        .buffer()
        .content
        .iter()
        .map(|c| c.symbol())
        .collect();
    assert!(text1.contains("No messages in this conversation."));

    // 2. Incoming updates: message, task, notice
    app.view.apply(&json!({
        "seq": 1,
        "kind": "message",
        "payload": {
            "author": "orchestrator",
            "text": "Welcome to the test project"
        }
    }));
    app.notice = Some("Step 1 completed successfully".into());

    terminal
        .draw(|f| {
            app.draw(f);
        })
        .unwrap();
    let text2: String = terminal
        .backend()
        .buffer()
        .content
        .iter()
        .map(|c| c.symbol())
        .collect();
    assert!(text2.contains("Welcome to the test project"));
    assert!(text2.contains("Step 1 completed successfully"));
}

#[test]
fn app_resizing_cursor_bounds_picker_overlay_ascii_no_color() {
    // The reversed selection this checks for only exists once the theme has no
    // colour to select with, so it must run in a process whose real
    // environment says NO_COLOR. Setting the variable in this process would
    // hand it to every other test in the binary and leak on a panic, so run
    // the case again in a child that owns its environment instead.
    if std::env::var_os("ANTISLOP_RESIZE_ENV_CHILD").is_none() {
        let output = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "app_resizing_cursor_bounds_picker_overlay_ascii_no_color",
            ])
            .env("ANTISLOP_RESIZE_ENV_CHILD", "1")
            .env_remove("ANTISLOP_ASCII")
            .env("NO_COLOR", "1")
            .output()
            .unwrap();
        let child = format!(
            "{}{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        assert!(output.status.success(), "{child}");
        // A child that ran nothing would exit 0 as happily as one that passed,
        // so the run itself has to be named in what it reported.
        assert!(
            child.contains("1 passed"),
            "the NO_COLOR=1 re-run did not run this case:\n{child}"
        );
        return;
    }
    let mut app = App::test_app();
    app.key(KeyEvent::new(KeyCode::Char('i'), KeyModifiers::NONE));

    // 1. Resizing across breakpoints
    // 120x30 (wide side-by-side)
    let mut term_wide = Terminal::new(TestBackend::new(120, 30)).unwrap();
    term_wide
        .draw(|f| {
            app.draw(f);
        })
        .unwrap();
    let text_wide: String = term_wide
        .backend()
        .buffer()
        .content
        .iter()
        .map(|c| c.symbol())
        .collect();
    assert!(text_wide.contains("esc back"));

    // 80x24 (compact stacked)
    let mut term_compact = Terminal::new(TestBackend::new(80, 24)).unwrap();
    term_compact
        .draw(|f| {
            app.draw(f);
        })
        .unwrap();
    let text_compact: String = term_compact
        .backend()
        .buffer()
        .content
        .iter()
        .map(|c| c.symbol())
        .collect();
    assert!(text_compact.contains("enter send"));

    // 11x4 (below minimum 12x5)
    let mut term_tiny = Terminal::new(TestBackend::new(11, 4)).unwrap();
    term_tiny
        .draw(|f| {
            app.draw(f);
        })
        .unwrap();
    let text_tiny: String = term_tiny
        .backend()
        .buffer()
        .content
        .iter()
        .map(|c| c.symbol())
        .collect();
    let text_tiny_norm = text_tiny.split_whitespace().collect::<Vec<_>>().join(" ");
    assert!(text_tiny_norm.contains("Terminal too small (min. 12x5 required)"));

    // 2. Cursor bounds at 60x12
    let mut term_min = Terminal::new(TestBackend::new(60, 12)).unwrap();
    app.input = InputBuffer::with_text("x".repeat(120));
    term_min
        .draw(|f| {
            app.draw(f);
        })
        .unwrap();
    let (cx, cy) = term_min.get_cursor_position().unwrap().into();
    assert!(
        (1..=58).contains(&cx),
        "Chat cursor x ({cx}) must stay inside inner border"
    );
    assert!(
        (1..=10).contains(&cy),
        "Chat cursor y ({cy}) must stay inside inner border"
    );

    // Comment editor cursor bounds
    app.editor = Some(Editor {
        diff_anchor: None,
        target: "worker:t1".into(),
        input: InputBuffer::with_text("y".repeat(120)),
    });
    term_min
        .draw(|f| {
            app.draw(f);
        })
        .unwrap();
    let (ecx, ecy) = term_min.get_cursor_position().unwrap().into();
    assert!(
        (1..=58).contains(&ecx),
        "Editor cursor x ({ecx}) must stay inside inner border"
    );
    assert!(
        (1..=10).contains(&ecy),
        "Editor cursor y ({ecy}) must stay inside inner border"
    );
    app.editor = None;

    // 3. Picker visibility and reversed selection at 60x12
    let mut picker = Picker::new(Kind::Commands);
    let items_len = picker.items(&app.view).len();
    assert_eq!(items_len, 14);
    picker.selected = items_len - 1;
    app.picker = Some(picker);

    term_min
        .draw(|f| {
            app.draw(f);
        })
        .unwrap();
    let mut found_reversed = false;
    for y in 0..12 {
        for x in 0..60 {
            if term_min.backend().buffer()[(x, y)]
                .modifier
                .contains(Modifier::REVERSED)
            {
                found_reversed = true;
                break;
            }
        }
    }
    assert!(
        found_reversed,
        "Selected picker item must be visible and reversed at 60x12"
    );
    app.picker = None;

    // 4. Work and its activity remain visible before tasks run.
    app.key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
    app.view.activity = Some("compiling tests".into());
    let mut term_overlay = Terminal::new(TestBackend::new(100, 30)).unwrap();
    term_overlay
        .draw(|f| {
            app.draw(f);
        })
        .unwrap();
    let text_overlay: String = term_overlay
        .backend()
        .buffer()
        .content
        .iter()
        .map(|c| c.symbol())
        .collect();
    assert!(!text_overlay.contains("See the whole plan."));
    assert!(!text_overlay.contains("Dependencies on the left"));
    assert!(!text_overlay.contains(" now "));
    assert!(text_overlay.contains("compiling tests"));

    // 5. ASCII conversion
    let mut buffer = Buffer::empty(Rect::new(0, 0, 15, 1));
    buffer.set_string(0, 0, "╭─✓ ąębć 漢", Style::default());
    in_ascii(&mut buffer);
    let text_ascii: String = buffer.content.iter().map(|c| c.symbol()).collect();
    assert_eq!(text_ascii, "+-+ aebc ?     ");

    // 6. NO_COLOR preservation of DIM and REVERSED
    let mut buffer_nc = Buffer::empty(Rect::new(0, 0, 3, 1));
    buffer_nc.set_string(
        0,
        0,
        "a",
        Style::default().fg(antislop::lean::tui::theme::ayu::DIM),
    );
    buffer_nc.set_string(1, 0, "b", Style::default().fg(Color::Red).bg(Color::Blue));
    buffer_nc.set_string(2, 0, "c", Style::default().add_modifier(Modifier::REVERSED));
    without_color(&mut buffer_nc);
    assert!(
        buffer_nc
            .content
            .iter()
            .all(|cell| cell.fg == Color::Reset && cell.bg == Color::Reset)
    );
    assert!(buffer_nc.content[0].modifier.contains(Modifier::DIM));
    assert!(buffer_nc.content[2].modifier.contains(Modifier::REVERSED));
}

#[test]
fn tui_isolated_fake_request_capture() {
    let dir = test_tempdir();
    let sock_path = test_socket(dir.path());

    let listener = UnixListener::bind(&sock_path).unwrap();
    let (tx, rx) = mpsc::channel::<Value>();

    let handle = thread::spawn(move || {
        for _ in 0..5 {
            let (stream, _) = listener.accept().unwrap();
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            let mut line = String::new();
            reader.read_line(&mut line).unwrap();
            let parsed: Value = serde_json::from_str::<Value>(&line).unwrap()["request"].clone();
            tx.send(parsed).unwrap();

            // Reply with dummy JSON line
            let mut writer = stream;
            let _ = writer.write_all(b"{\"ok\":true}\n");
            let _ = writer.flush();
        }
    });

    let client = Client::at(dir.path());

    // 1. Send
    let res = client.call(&Request::Conversation(
        antislop::lean::daemon::ConversationRequest::Send {
            conversation: "conv-1".into(),
            operation_id: None,
            text: "hello orchestrator".into(),
            to: None,
            images: vec![],
        },
    ));
    assert!(res.is_ok());
    let req = rx.recv_timeout(Duration::from_secs(120)).unwrap();
    assert_eq!(req["op"], "send");
    assert_eq!(req["conversation"], "conv-1");
    assert_eq!(req["text"], "hello orchestrator");

    // 2. Comment
    let res = client.call(&Request::Conversation(
        antislop::lean::daemon::ConversationRequest::Comment {
            conversation: "conv-1".into(),
            operation_id: None,
            target: "worker:t1".into(),
            text: "code feedback".into(),
            plan: None,
            round: None,
            run: None,
            diff_revision: None,
        },
    ));
    assert!(res.is_ok());
    let req = rx.recv_timeout(Duration::from_secs(120)).unwrap();
    assert_eq!(req["op"], "comment");
    assert_eq!(req["target"], "worker:t1");
    assert_eq!(req["text"], "code feedback");

    // 4. Resume plan
    let res = client.call(&Request::Conversation(
        antislop::lean::daemon::ConversationRequest::Resume {
            conversation: "conv-1".into(),
            operation_id: None,
            plan: "p-100".into(),
            revision_token: None,
        },
    ));
    assert!(res.is_ok());
    let req = rx.recv_timeout(Duration::from_secs(120)).unwrap();
    assert_eq!(req["op"], "resume");
    assert_eq!(req["plan"], "p-100");

    // 6. Pause
    let res = client.call(&Request::Conversation(
        antislop::lean::daemon::ConversationRequest::Pause {
            conversation: "conv-1".into(),
            paused: true,
        },
    ));
    assert!(res.is_ok());
    let req = rx.recv_timeout(Duration::from_secs(120)).unwrap();
    assert_eq!(req["op"], "pause");
    assert_eq!(req["paused"], true);

    // 7. Cancel
    let res = client.call(&Request::Conversation(
        antislop::lean::daemon::ConversationRequest::Cancel {
            conversation: "conv-1".into(),
            operation_id: None,
            revision_token: None,
        },
    ));
    assert!(res.is_ok());
    let req = rx.recv_timeout(Duration::from_secs(120)).unwrap();
    assert_eq!(req["op"], "cancel");
    assert_eq!(req["conversation"], "conv-1");

    handle.join().unwrap();
}

#[test]
fn tui_grapheme_cluster_editing_and_wrapping_parity() {
    let mut buf = InputBuffer::new();

    // 1. ZWJ emoji sequences: woman technologist (10 bytes), family (25 bytes)
    let tech_woman = "👩‍💻"; // 10 bytes: \u{1F469}\u{200D}\u{1F4BB}
    let family = "👨‍👩‍👧‍👦"; // 25 bytes

    buf.insert_str("Hello ");
    buf.insert_str(tech_woman);
    buf.insert_str(" and ");
    buf.insert_str(family);
    buf.insert_str("!");

    assert_eq!(buf.text, format!("Hello {} and {}!", tech_woman, family));
    let end_pos = buf.cursor;

    // Moving left past '!'
    buf.move_left();
    assert_eq!(buf.cursor, end_pos - 1);

    // Moving left past family emoji moves back entire 25 bytes at once!
    buf.move_left();
    assert_eq!(buf.cursor, end_pos - 1 - family.len());

    // Moving right past family emoji moves forward entire 25 bytes at once!
    buf.move_right();
    assert_eq!(buf.cursor, end_pos - 1);

    // Backspace on family emoji deletes entire 25-byte cluster atomically
    assert!(buf.backspace());
    assert!(!buf.text.contains(family));
    assert_eq!(buf.text, format!("Hello {} and !", tech_woman));

    // Delete tech_woman atomically
    buf.cursor = "Hello ".len();
    assert!(buf.delete());
    assert!(!buf.text.contains(tech_woman));
    assert_eq!(buf.text, "Hello  and !");

    // 2. Combining character sequence: e + acute accent
    let mut buf2 = InputBuffer::with_text("e\u{0301}clair");
    assert_eq!(buf2.cursor, 8); // 3 bytes for e\u{0301} + 5 bytes for clair
    buf2.cursor = 3;
    buf2.move_left();
    assert_eq!(buf2.cursor, 0); // moves before combining cluster
    buf2.move_right();
    assert_eq!(buf2.cursor, 3); // moves past combining cluster
    assert!(buf2.backspace());
    assert_eq!(buf2.text, "clair");
    assert_eq!(buf2.cursor, 0);

    // 3. Wrapping of grapheme clusters:
    // With width 7: "abc " (4 cols) + "👩‍💻 " (3 cols) = 7 cols (fits on line 1)
    let lines = compute_visual_lines("abc 👩‍💻 def", 7);
    assert_eq!(lines.len(), 2);
    let text_lines = visual_text_lines("abc 👩‍💻 def", 7);
    assert_eq!(text_lines[0], "abc 👩‍💻 ");
    assert_eq!(text_lines[1], "def");

    // Now width 6: "abc " (4 cols) + "👩‍💻 " (3 cols) = 7 cols > 6, so "👩‍💻 " wraps to line 2 atomically, and "def" fits on line 2 (3 + 3 = 6 <= 6)
    let lines2 = compute_visual_lines("abc 👩‍💻 def", 6);
    assert_eq!(lines2.len(), 2);
    let text_lines2 = visual_text_lines("abc 👩‍💻 def", 6);
    assert_eq!(text_lines2[0], "abc ");
    assert_eq!(text_lines2[1], "👩‍💻 def");
}

#[test]
fn tui_sent_message_history_ring_and_draft_stashing() {
    let mut app = App::test_app();
    app.key(KeyEvent::new(KeyCode::Char('i'), KeyModifiers::NONE));
    assert!(app.history.is_empty());

    // Record 3 distinct messages into history
    app.record_history("first message");
    app.record_history("second message");
    app.record_history("second message"); // duplicate ignored
    app.record_history("third message");

    assert_eq!(app.history.len(), 3);
    assert_eq!(app.history[0], "first message");
    assert_eq!(app.history[1], "second message");
    assert_eq!(app.history[2], "third message");

    // Start editing a fresh draft
    app.input = InputBuffer::with_text("my draft in progress");
    assert_eq!(app.history_index, None);

    // Press Up on first row -> stashes draft and recalls newest message (index 2)
    app.key(KeyEvent::new(KeyCode::Up, KeyModifiers::NONE));
    assert_eq!(app.history_index, Some(2));
    assert_eq!(app.input.text, "third message");
    assert_eq!(app.history_draft, "my draft in progress");

    // Press Up -> recalls index 1
    app.key(KeyEvent::new(KeyCode::Up, KeyModifiers::NONE));
    assert_eq!(app.history_index, Some(1));
    assert_eq!(app.input.text, "second message");

    // Press Up -> recalls index 0
    app.key(KeyEvent::new(KeyCode::Up, KeyModifiers::NONE));
    assert_eq!(app.history_index, Some(0));
    assert_eq!(app.input.text, "first message");

    // Press Up at oldest -> stays at index 0 without overflow
    app.key(KeyEvent::new(KeyCode::Up, KeyModifiers::NONE));
    assert_eq!(app.history_index, Some(0));
    assert_eq!(app.input.text, "first message");

    // Press Down -> recalls index 1
    app.key(KeyEvent::new(KeyCode::Down, KeyModifiers::NONE));
    assert_eq!(app.history_index, Some(1));
    assert_eq!(app.input.text, "second message");

    // Press Down -> recalls index 2
    app.key(KeyEvent::new(KeyCode::Down, KeyModifiers::NONE));
    assert_eq!(app.history_index, Some(2));
    assert_eq!(app.input.text, "third message");

    // Press Down past newest entry -> restores stashed draft!
    app.key(KeyEvent::new(KeyCode::Down, KeyModifiers::NONE));
    assert_eq!(app.history_index, None);
    assert_eq!(app.input.text, "my draft in progress");

    // Now test Esc while browsing history
    app.key(KeyEvent::new(KeyCode::Up, KeyModifiers::NONE));
    assert_eq!(app.history_index, Some(2));
    assert_eq!(app.input.text, "third message");

    // Esc immediately cancels history recall and restores draft
    app.key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
    assert_eq!(app.history_index, None);
    assert_eq!(app.input.text, "my draft in progress");
}

#[test]
fn test_esc_behavior_and_cleared_draft_counterexample() {
    let mut app = App::test_app();
    app.key(KeyEvent::new(KeyCode::Char('i'), KeyModifiers::NONE));
    app.history = vec!["previous message".into()];

    // 1. Esc during history recall cancels history and restores draft
    app.input = InputBuffer::with_text("draft in progress");
    app.key(KeyEvent::new(KeyCode::Up, KeyModifiers::NONE));
    assert_eq!(app.history_index, Some(0));
    assert_eq!(app.input.text, "previous message");
    app.key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
    assert_eq!(app.history_index, None);
    assert_eq!(app.input.text, "draft in progress");

    // Esc dismisses the composer without discarding the draft.
    app.key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
    assert_eq!(app.input.text, "draft in progress");
    app.key(KeyEvent::new(KeyCode::Char('i'), KeyModifiers::NONE));
    app.key(KeyEvent::new(KeyCode::Up, KeyModifiers::NONE));
    assert_eq!(app.history_index, Some(0));
    app.key(KeyEvent::new(KeyCode::Down, KeyModifiers::NONE));
    assert_eq!(app.history_index, None);
    assert_eq!(app.input.text, "draft in progress");
    // Esc on an empty draft stays in the app. Explicit quit keys detach.
    assert!(app.key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE)));
    assert!(app.key(KeyEvent::new(KeyCode::Char('q'), KeyModifiers::NONE)));
    assert!(!app.key(KeyEvent::new(KeyCode::Char('y'), KeyModifiers::NONE)));
    assert!(!app.key(KeyEvent::new(KeyCode::Char('c'), KeyModifiers::CONTROL)));
}

#[test]
fn tui_send_reliability_draft_retention_on_error_and_in_flight_typing() {
    let mut app = App::test_app();
    app.conversation = "conv-abc".into();

    // 1. Send chat message
    app.input = InputBuffer::with_text("original message content");
    app.submit();

    assert!(app.sending);
    assert_eq!(
        app.pending_send.as_deref(),
        Some("original message content")
    );
    assert!(
        app.input.is_empty(),
        "Draft is cleared so user can keep typing while in flight"
    );

    // 2. User adds new typing while waiting for the daemon response
    app.input.insert_str("new addition while waiting");

    // 3. Daemon fails with network error
    let req_id = app.send_request_id;
    app.apply_update(Update::SendResult {
        conversation: app.active_conversation_key(),
        generation: app.generation,
        request_id: req_id,
        sent_text: "original message content".into(),
        result: Err("connection lost".into()),
    });

    assert!(!app.sending);
    assert_eq!(app.pending_send, None);
    // Crucial requirement: DO NOT automatically glue old message with new draft!
    // Active typing remains pristine:
    assert_eq!(app.input.text, "new addition while waiting");
    // Failed message is preserved in failed_send without concatenating:
    assert_eq!(app.failed_send.as_deref(), Some("original message content"));
    assert_eq!(
        app.notice.as_deref(),
        Some("✗ connection lost (unsent message preserved)")
    );

    // 4. When input was empty upon error, draft is restored directly to input
    app.input.clear();
    app.failed_send = None;
    app.input = InputBuffer::with_text("another message");
    app.submit();
    let req_id_2 = app.send_request_id;
    assert!(app.input.is_empty());
    app.apply_update(Update::SendResult {
        conversation: app.active_conversation_key(),
        generation: app.generation,
        request_id: req_id_2,
        sent_text: "another message".into(),
        result: Err("network error".into()),
    });
    assert!(!app.sending);
    assert_eq!(app.input.text, "another message");
    assert_eq!(
        app.notice.as_deref(),
        Some("✗ network error (draft restored)")
    );
}

#[test]
fn tui_comment_send_retention_and_protection_on_error() {
    let mut app = App::test_app();
    app.conversation = "conv-xyz".into();

    // Open comment editor for task t1
    app.editor = Some(Editor {
        diff_anchor: None,
        target: "worker:t1".into(),
        input: InputBuffer::with_text("important comment draft"),
    });

    // Submit comment
    app.submit_comment();
    assert!(app.sending_comment);
    assert!(app.editor.is_none());
    assert_eq!(
        app.pending_comment.as_ref().map(|e| e.target.as_str()),
        Some("worker:t1")
    );

    // Daemon returns an error
    let editor = app.pending_comment.clone().unwrap();
    let req_id = app.comment_request_id;
    app.apply_update(Update::CommentResult {
        conversation: app.active_conversation_key(),
        plan: app.view.plan.clone(),
        operation_id: String::new(),
        generation: app.generation,
        request_id: req_id,
        editor,
        result: Err("database locked".into()),
    });

    assert!(!app.sending_comment);
    assert!(app.pending_comment.is_none());
    // Comment editor is restored with draft intact!
    assert!(app.editor.is_some());
    let restored = app.editor.as_ref().unwrap();
    assert_eq!(restored.target, "worker:t1");
    assert_eq!(restored.input.text, "important comment draft");
    assert_eq!(
        app.notice.as_deref(),
        Some("✗ database locked (comment draft preserved)")
    );

    // User submits comment, but then opens a new editor while send is in flight
    app.submit_comment();
    let req_id_2 = app.comment_request_id;
    let editor_2 = app.pending_comment.clone().unwrap();
    app.editor = Some(Editor {
        diff_anchor: None,
        target: "worker:t2".into(),
        input: InputBuffer::with_text("inny edytor otwarty"),
    });
    app.apply_update(Update::CommentResult {
        conversation: app.active_conversation_key(),
        plan: app.view.plan.clone(),
        operation_id: String::new(),
        generation: app.generation,
        request_id: req_id_2,
        editor: editor_2,
        result: Err("write error".into()),
    });
    assert!(!app.sending_comment);
    // Active editor is NOT replaced or glued
    assert_eq!(app.editor.as_ref().unwrap().target, "worker:t2");
    assert_eq!(
        app.editor.as_ref().unwrap().input.text,
        "inny edytor otwarty"
    );
    // Failed comment was preserved in drafts
    let saved = app.get_comment_draft("worker:t1");
    assert_eq!(saved.text, "important comment draft");
    assert_eq!(
        app.failed_comment.as_ref().map(|e| e.target.as_str()),
        Some("worker:t1")
    );
}

#[test]
fn tui_duplicate_send_blocking_for_chat_and_comments() {
    let mut app = App::test_app();
    app.conversation = "conv-dup".into();

    // 1. Chat duplicate send
    app.input = InputBuffer::with_text("first send");
    app.submit();
    assert!(app.sending);

    // User types more and presses Enter again while sending is in flight
    app.input.insert_str("second attempt");
    app.submit(); // Should be blocked!
    assert_eq!(
        app.notice.as_deref(),
        Some("Sending in progress; draft preserved.")
    );
    assert_eq!(app.input.text, "second attempt");

    // Also review Ctrl+S is blocked
    app.key(KeyEvent::new(KeyCode::Char('s'), KeyModifiers::CONTROL));
    assert_eq!(
        app.notice.as_deref(),
        Some("Sending in progress; draft preserved.")
    );

    // 2. Comment duplicate send
    app.sending = false;
    app.editor = Some(Editor {
        diff_anchor: None,
        target: "task:t1".into(),
        input: InputBuffer::with_text("comment one"),
    });
    app.submit_comment();
    assert!(app.sending_comment);

    // Reopen editor and attempt duplicate submit
    app.editor = Some(Editor {
        diff_anchor: None,
        target: "task:t1".into(),
        input: InputBuffer::with_text("comment two"),
    });
    app.submit_comment();
    assert_eq!(
        app.notice.as_deref(),
        Some("Sending comment in progress; draft preserved.")
    );
    assert!(
        app.editor.is_some(),
        "Editor draft remains open when blocked"
    );
}

#[test]
fn tui_conversation_switching_preserves_isolated_drafts() {
    let mut app = App::test_app();
    app.open("conv-1".into());

    // Type a draft in conv-1
    app.input = InputBuffer::with_text("draft in conversation 1");

    // Switch to conv-2
    app.open("conv-2".into());
    assert_eq!(app.conversation, "conv-2");
    assert!(app.input.is_empty(), "Fresh conversation has empty draft");

    // Type a draft in conv-2
    app.input = InputBuffer::with_text("draft in conversation 2");

    // Switch back to conv-1
    app.open("conv-1".into());
    assert_eq!(app.conversation, "conv-1");
    assert_eq!(
        app.input.text, "draft in conversation 1",
        "Draft in conv-1 was restored!"
    );

    // Switch back to conv-2
    app.open("conv-2".into());
    assert_eq!(app.conversation, "conv-2");
    assert_eq!(
        app.input.text, "draft in conversation 2",
        "Draft in conv-2 was restored!"
    );

    app.input.cursor = 5;
    app.key(KeyEvent::new(KeyCode::Char('i'), KeyModifiers::NONE));
    app.open("conv-1".into());
    app.open("conv-2".into());
    app.key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
    assert_eq!(
        app.navigation.focus,
        NavigationFocus::Graph,
        "Esc must leave the composer for where it was opened, also across a switch"
    );
    assert_eq!(app.input.text, "draft in conversation 2");
    assert_eq!(app.input.cursor, 5);
}

#[test]
fn tui_established_keymap_ctrl_s_and_newlines() {
    let mut app = App::test_app();
    app.key(KeyEvent::new(KeyCode::Char('i'), KeyModifiers::NONE));

    // 1. Chat: Alt+Enter and Ctrl+J insert newlines
    app.input = InputBuffer::with_text("line1");
    app.key(KeyEvent::new(KeyCode::Enter, KeyModifiers::ALT));
    app.input.insert_str("line2");
    app.key(KeyEvent::new(KeyCode::Char('j'), KeyModifiers::CONTROL));
    app.input.insert_str("line3");
    assert_eq!(app.input.text, "line1\nline2\nline3");

    for ch in ['m', 'x', 'p', 'o', 'f', 'n'] {
        app.key(KeyEvent::new(KeyCode::Char(ch), KeyModifiers::CONTROL));
    }
    assert_eq!(app.input.text, "line1\nline2\nline3");
    assert!(
        app.picker.is_none() && app.help.is_none() && app.notice.is_none(),
        "a replaced command chord reached an overlay from the composer"
    );
    assert_eq!(app.navigation.focus, NavigationFocus::Composer);

    // 2. Chat: Ctrl+S triggers submit
    app.key(KeyEvent::new(KeyCode::Char('s'), KeyModifiers::CONTROL));
    assert!(app.sending);
    assert_eq!(app.pending_send.as_deref(), Some("line1\nline2\nline3"));
    assert!(app.input.is_empty());

    // 3. Comment: Alt+Enter and Ctrl+J insert newlines
    app.sending = false;
    app.editor = Some(Editor {
        diff_anchor: None,
        target: "worker:t1".into(),
        input: InputBuffer::with_text("comment line1"),
    });
    app.key(KeyEvent::new(KeyCode::Enter, KeyModifiers::ALT));
    app.editor
        .as_mut()
        .unwrap()
        .input
        .insert_str("comment line2");
    app.key(KeyEvent::new(KeyCode::Char('j'), KeyModifiers::CONTROL));
    app.editor
        .as_mut()
        .unwrap()
        .input
        .insert_str("comment line3");
    assert_eq!(
        app.editor.as_ref().unwrap().input.text,
        "comment line1\ncomment line2\ncomment line3"
    );

    // 4. Comment: Ctrl+S triggers submit_comment
    app.key(KeyEvent::new(KeyCode::Char('s'), KeyModifiers::CONTROL));
    assert!(app.sending_comment);
    assert_eq!(
        app.pending_comment.as_ref().unwrap().input.text,
        "comment line1\ncomment line2\ncomment line3"
    );

    // 5. The chat rule beside a waiting decision: a written draft keeps Enter
    // and Ctrl+Enter as sends, and the hint names the send. The decision takes
    // Enter only from an empty composer, where the hint says so.
    let mut queued = App::test_app();
    queued.enhanced_keyboard = true;
    queued.view.apply(&json!({
        "seq": 3,
        "kind": "approval_requested",
        "payload": {
            "request": "deploy",
            "role": "worker:t1",
            "provider": "codex",
            "summary": "Deploy to staging",
            "decider": "user",
            "options": [
                {"id": "allow", "label": "Allow", "decision": "allow"},
                {"id": "deny", "label": "Deny", "decision": "deny"}
            ]
        }
    }));
    queued.set_focus(Focus::Chat);
    queued.navigation.focus = NavigationFocus::Composer;
    let hint = |queued: &mut App| -> String {
        let mut terminal = Terminal::new(TestBackend::new(100, 30)).unwrap();
        terminal.draw(|frame| queued.draw(frame)).unwrap();
        terminal
            .backend()
            .buffer()
            .content()
            .iter()
            .map(|cell| cell.symbol())
            .collect()
    };
    let empty = hint(&mut queued);
    assert!(
        empty.contains("enter confirm") && empty.contains("ctrl enter send"),
        "the dock did not name the keys a waiting decision leaves to chat: {empty:?}"
    );
    queued.input = InputBuffer::with_text("ctrl enter sends");
    let drafted = hint(&mut queued);
    assert!(
        drafted.contains("enter send") && !drafted.contains("enter confirm"),
        "the hint did not give Enter back to a written draft: {drafted:?}"
    );
    assert!(queued.key(KeyEvent::new(KeyCode::Enter, KeyModifiers::CONTROL)));
    assert_eq!(
        queued.pending_send.as_deref(),
        Some("ctrl enter sends"),
        "Ctrl+Enter did not send the draft while a decision waited"
    );
    assert!(
        queued.picker.is_none(),
        "Ctrl+Enter opened a picker instead of sending the draft"
    );

    // Plain Enter sends a written draft too, and answers nothing.
    queued.pending_send = None;
    queued.sending = false;
    queued.input = InputBuffer::with_text("enter sends the draft");
    assert!(queued.key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE)));
    assert_eq!(
        queued.pending_send.as_deref(),
        Some("enter sends the draft"),
        "Enter did not send the draft while a decision waited"
    );
    assert!(queued.input.is_empty());
    assert!(
        hint(&mut queued).contains("enter confirm"),
        "the decision did not stay open after the draft was sent"
    );

    // Alt+Enter is never a confirm, on either surface.
    queued.input = InputBuffer::with_text("enter belongs to the decision");
    queued.pending_send = None;
    queued.sending = false;
    assert!(queued.key(KeyEvent::new(KeyCode::Enter, KeyModifiers::ALT)));
    assert_eq!(
        queued.input.text, "enter belongs to the decision\n",
        "Alt+Enter confirmed the decision instead of breaking the line"
    );
    assert!(queued.pending_send.is_none(), "Alt+Enter sent chat");

    // With nothing queued, Enter is chat's own send again, and the standing
    // keys come back to the hint.
    let mut quiet = App::test_app();
    quiet.set_focus(Focus::Chat);
    quiet.navigation.focus = NavigationFocus::Composer;
    quiet.input = InputBuffer::with_text("enter sends here");
    assert!(quiet.key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE)));
    assert_eq!(quiet.pending_send.as_deref(), Some("enter sends here"));
}

#[test]
fn tui_delayed_responses_from_old_conversations_and_older_requests_do_not_alter_active_state() {
    let mut app = App::test_app();

    // 1. In Conv-A: send message and comment, open details and diff
    app.conversation = "conv-A".into();
    app.input = InputBuffer::with_text("message from A");
    app.submit();
    let conv_a_send_id = app.send_request_id;
    assert!(app.sending);

    app.editor = Some(Editor {
        diff_anchor: None,
        target: "worker:t1".into(),
        input: InputBuffer::with_text("comment from A"),
    });
    app.submit_comment();
    let conv_a_comment_id = app.comment_request_id;
    assert!(app.sending_comment);

    app.details = Some(Details::new("worker:t1".into()));
    let conv_a_task_id = app.task_request_id;
    app.diff = Some(DiffView::new("t1".into()));
    let conv_a_diff_id = app.diff_request_id;

    // 2. Switch to Conv-B
    app.open("conv-B".into());
    assert_eq!(app.conversation, "conv-B");
    assert!(!app.sending);
    assert!(!app.sending_comment);

    // Active state in Conv-B
    app.input = InputBuffer::with_text("active draft in B");
    app.editor = Some(Editor {
        diff_anchor: None,
        target: "worker:t9".into(),
        input: InputBuffer::with_text("active comment in B"),
    });
    app.details = Some(Details::new("worker:t9".into()));
    app.diff = Some(DiffView::new("t9".into()));

    // 3. Delayed responses from Conv-A arrive while in Conv-B:
    // 3a. SendResult for Conv-A
    app.apply_update(Update::SendResult {
        conversation: app.conversation_key("conv-A"),
        generation: 1,
        request_id: conv_a_send_id,
        sent_text: "message from A".into(),
        result: Err("send error in the old conversation".into()),
    });
    // Active Conv-B state remains pristine:
    assert_eq!(app.input.text, "active draft in B");
    assert!(!app.sending);
    assert_eq!(app.pending_send, None);
    assert_eq!(app.failed_send, None);
    // Preserved Conv-A state was updated:
    let state_a = app
        .conversation_states
        .get(&app.conversation_key("conv-A"))
        .unwrap();
    assert!(!state_a.sending);
    assert_eq!(state_a.pending_send, None);
    assert_eq!(state_a.input.text, "message from A");
    assert_eq!(state_a.failed_send, None);

    // 3b. CommentResult for Conv-A
    app.apply_update(Update::CommentResult {
        conversation: app.conversation_key("conv-A"),
        plan: None,
        operation_id: String::new(),
        generation: 1,
        request_id: conv_a_comment_id,
        editor: Editor {
            diff_anchor: None,
            target: "worker:t1".into(),
            input: InputBuffer::with_text("comment from A"),
        },
        result: Err("comment error in the old conversation".into()),
    });
    // Active Conv-B comment editor remains pristine:
    assert_eq!(app.editor.as_ref().unwrap().target, "worker:t9");
    assert_eq!(
        app.editor.as_ref().unwrap().input.text,
        "active comment in B"
    );
    assert!(!app.sending_comment);

    // 3c. Task update for Conv-A
    app.apply_update(Update::Task {
        documents: Default::default(),
        conversation: app.conversation_key("conv-A"),
        plan: None,
        generation: 1,
        request_id: conv_a_task_id,
        key: "worker:t1".into(),
        round: 0,
        task: json!({"change_kind":"none","id": "t1", "title": "old task"}),
    });
    // Active Conv-B details remains pristine (for worker:t9):
    assert_eq!(app.details.as_ref().unwrap().key, "worker:t9");
    assert!(app.details.as_ref().unwrap().task.is_none());

    // 3d. Diff update for Conv-A
    app.apply_update(Update::Diff {
        conversation: app.conversation_key("conv-A"),
        plan: None,
        generation: 1,
        request_id: conv_a_diff_id,
        task: "t1".into(),
        reply: Ok(json!([])),
    });
    // Active Conv-B diff remains pristine (for t9):
    assert_eq!(app.diff.as_ref().unwrap().task, "t9");

    // 4. Within the same conversation (Conv-B), older request IDs are ignored:
    app.input.clear();
    app.input = InputBuffer::with_text("request 1 in B");
    app.submit();
    let b_req1 = app.send_request_id;
    // Request 1 succeeds
    app.apply_update(Update::SendResult {
        conversation: app.conversation_key("conv-B"),
        generation: app.generation,
        request_id: b_req1,
        sent_text: "request 1 in B".into(),
        result: Ok(()),
    });
    assert!(!app.sending);

    // Start request 2
    app.input = InputBuffer::with_text("request 2 in B");
    app.submit();
    let b_req2 = app.send_request_id;
    assert!(b_req2 > b_req1);
    assert!(app.sending);
    assert_eq!(app.pending_send.as_deref(), Some("request 2 in B"));

    // User types new draft while waiting for request 2
    app.input.insert_str("new addition during request 2");

    // Stale/delayed response for request 1 arrives late:
    app.apply_update(Update::SendResult {
        conversation: app.conversation_key("conv-B"),
        generation: app.generation,
        request_id: b_req1,
        sent_text: "request 1 in B".into(),
        result: Err("delayed error from an old request".into()),
    });
    // Must NOT alter request 2 in flight or overwrite draft:
    assert!(app.sending);
    assert_eq!(app.pending_send.as_deref(), Some("request 2 in B"));
    assert_eq!(app.input.text, "new addition during request 2");
}

#[test]
fn tui_identical_sends_correlation() {
    let mut app = App::test_app();
    app.conversation = "conv-idem".into();

    // 1. Send identical text first time
    app.input = InputBuffer::with_text("identical content");
    app.submit();
    let req1 = app.send_request_id;
    assert!(app.sending);
    assert_eq!(app.pending_send.as_deref(), Some("identical content"));

    // In-flight typing during send 1
    app.input.insert_str("entry while waiting 1");

    // Out-of-order older response with wrong ID arrives:
    app.apply_update(Update::SendResult {
        conversation: app.conversation_key("conv-idem"),
        generation: app.generation,
        request_id: req1 - 1,
        sent_text: "identical content".into(),
        result: Err("old error".into()),
    });
    assert!(app.sending);
    assert_eq!(app.pending_send.as_deref(), Some("identical content"));
    assert_eq!(app.input.text, "entry while waiting 1");

    // Send 1 fails with network error
    app.apply_update(Update::SendResult {
        conversation: app.conversation_key("conv-idem"),
        generation: app.generation,
        request_id: req1,
        sent_text: "identical content".into(),
        result: Err("przekroczono limit czasu".into()),
    });
    assert!(!app.sending);
    assert_eq!(app.pending_send, None);
    // Crucial: not glued, active draft kept intact, failed preserved in failed_send
    assert_eq!(app.input.text, "entry while waiting 1");
    assert_eq!(app.failed_send.as_deref(), Some("identical content"));

    // 2. User submits identical text second time
    app.input = InputBuffer::with_text("identical content");
    app.submit();
    let req2 = app.send_request_id;
    assert!(req2 > req1);
    assert!(app.sending);
    assert_eq!(app.pending_send.as_deref(), Some("identical content"));

    // A delayed duplicate response for req1 arrives:
    app.apply_update(Update::SendResult {
        conversation: app.conversation_key("conv-idem"),
        generation: app.generation,
        request_id: req1,
        sent_text: "identical content".into(),
        result: Ok(()),
    });
    // Request 2 must still be in flight!
    assert!(app.sending);
    assert_eq!(app.pending_send.as_deref(), Some("identical content"));

    // When the real response for req2 arrives:
    app.apply_update(Update::SendResult {
        conversation: app.conversation_key("conv-idem"),
        generation: app.generation,
        request_id: req2,
        sent_text: "identical content".into(),
        result: Ok(()),
    });
    assert!(!app.sending);
    assert_eq!(app.pending_send, None);
}

#[test]
fn tui_conversation_switching_preserves_full_editor_and_flight_state() {
    let mut app = App::test_app();

    // 1. Set up rich state in Conv-A
    app.open("conv-a".into());
    app.input = InputBuffer::with_text("line 1\nline 2 with a draft");
    app.input.cursor = 12;
    app.input.preferred_col = Some(15);

    app.editor = Some(Editor {
        diff_anchor: None,
        target: "worker:t1".into(),
        input: InputBuffer::with_text("working comment"),
    });
    app.editor.as_mut().unwrap().input.cursor = 5;
    app.editor.as_mut().unwrap().input.preferred_col = Some(5);

    app.save_comment_draft("worker:t2", InputBuffer::with_text("another draft t2"));

    app.sending = true;
    app.pending_send = Some("content A being sent".into());
    app.send_request_id = 101;

    app.sending_comment = true;
    app.pending_comment = Some(Editor {
        diff_anchor: None,
        target: "worker:t3".into(),
        input: InputBuffer::with_text("comment t3 being sent"),
    });
    app.comment_request_id = 102;

    app.details = Some(Details::new("worker:t1".into()));
    app.diff = Some(DiffView::new("t1".into()));

    // 2. Switch to Conv-B (A -> B)
    app.open("conv-b".into());
    assert_eq!(app.conversation, "conv-b");
    assert!(app.input.is_empty());
    assert!(app.editor.is_none());
    assert!(!app.sending);
    assert!(!app.sending_comment);
    assert!(app.details.is_none());
    assert!(app.diff.is_none());

    // In Conv-B: user starts a different draft
    app.input = InputBuffer::with_text("conversation B draft");

    // 3. Switch back to Conv-A (B -> A)
    app.open("conv-a".into());
    assert_eq!(app.conversation, "conv-a");
    // Full input buffer state preserved:
    assert_eq!(app.input.text, "line 1\nline 2 with a draft");
    assert_eq!(app.input.cursor, 12);
    assert_eq!(app.input.preferred_col, Some(15));

    // Full comment editor state preserved:
    assert!(app.editor.is_some());
    let ed = app.editor.as_ref().unwrap();
    assert_eq!(ed.target, "worker:t1");
    assert_eq!(ed.input.text, "working comment");
    assert_eq!(ed.input.cursor, 5);
    assert_eq!(ed.input.preferred_col, Some(5));

    // Comment drafts preserved:
    assert_eq!(app.get_comment_draft("worker:t2").text, "another draft t2");

    // In-flight sending state preserved:
    assert!(app.sending);
    assert_eq!(app.pending_send.as_deref(), Some("content A being sent"));
    assert_eq!(app.send_request_id, 101);

    // In-flight comment state preserved:
    assert!(app.sending_comment);
    assert_eq!(
        app.pending_comment.as_ref().map(|e| e.target.as_str()),
        Some("worker:t3")
    );
    assert_eq!(app.comment_request_id, 102);

    // Details and Diff preserved:
    assert_eq!(app.details.as_ref().unwrap().key, "worker:t1");
    assert_eq!(app.diff.as_ref().unwrap().task, "t1");

    // 4. In-flight operations resolve AFTER switching A -> B -> A
    // (Note: generation has incremented twice, but request_id correlates them!)
    assert_ne!(app.generation, 1);

    // 4a. SendResult arrives for request 101 with error
    app.apply_update(Update::SendResult {
        conversation: app.conversation_key("conv-a"),
        generation: 1, // original generation before switch
        request_id: 101,
        sent_text: "content A being sent".into(),
        result: Err("network error after A->B->A".into()),
    });
    // Flight flag cleared - no permanent lock!
    assert!(!app.sending);
    assert_eq!(app.pending_send, None);
    // Draft retained without automatic gluing:
    assert_eq!(app.input.text, "line 1\nline 2 with a draft");
    assert_eq!(app.failed_send.as_deref(), Some("content A being sent"));
    assert_eq!(
        app.notice.as_deref(),
        Some("✗ network error after A->B->A (unsent message preserved)")
    );

    // 4b. CommentResult arrives for request 102 with error
    app.apply_update(Update::CommentResult {
        conversation: app.conversation_key("conv-a"),
        plan: None,
        operation_id: String::new(),
        generation: 1,
        request_id: 102,
        editor: Editor {
            diff_anchor: None,
            target: "worker:t3".into(),
            input: InputBuffer::with_text("comment t3 being sent"),
        },
        result: Err("database error after A->B->A".into()),
    });
    // Comment flight flag cleared:
    assert!(!app.sending_comment);
    assert_eq!(app.pending_comment, None);
    // Active editor for worker:t1 not overwritten or glued:
    assert_eq!(app.editor.as_ref().unwrap().target, "worker:t1");
    assert_eq!(app.editor.as_ref().unwrap().input.text, "working comment");
    // Failed comment for worker:t3 preserved in drafts and failed_comment:
    assert_eq!(
        app.get_comment_draft("worker:t3").text,
        "comment t3 being sent"
    );
    assert_eq!(
        app.failed_comment.as_ref().map(|e| e.target.as_str()),
        Some("worker:t3")
    );

    // 4c. Details and Diff arrive after A -> B -> A
    app.apply_update(Update::Task {
        documents: Default::default(),
        conversation: app.conversation_key("conv-a"),
        plan: None,
        generation: 1,
        request_id: app.task_request_id,
        key: "worker:t1".into(),
        round: 0,
        task: json!({"change_kind":"none","id": "t1", "title": "task after A->B->A"}),
    });
    assert_eq!(
        app.details.as_ref().unwrap().task.as_ref().unwrap()["title"],
        "task after A->B->A"
    );

    app.apply_update(Update::Diff {
        conversation: app.conversation_key("conv-a"),
        plan: None,
        generation: 1,
        request_id: app.diff_request_id,
        task: "t1".into(),
        reply: Ok(json!([])),
    });
    assert_eq!(app.diff.as_ref().unwrap().task, "t1");

    // 5. Switch back to Conv-B: its draft is preserved:
    app.open("conv-b".into());
    assert_eq!(app.conversation, "conv-b");
    assert_eq!(app.input.text, "conversation B draft");
}

#[test]
fn tui_in_flight_operations_complete_and_restore_drafts_after_a_b_a_switch() {
    let mut app = App::test_app();
    app.open("conv-flight-a".into());

    // 1. Send message: input is cleared and message is in flight
    app.input = InputBuffer::with_text("initial message content");
    app.submit();
    let send_req = app.send_request_id;
    assert!(app.sending);
    assert!(app.input.is_empty());
    let gen_before_switch = app.generation;

    // 2. Cycle A -> B -> A
    app.open("conv-flight-b".into());
    assert_eq!(app.conversation, "conv-flight-b");
    app.open("conv-flight-a".into());
    assert_eq!(app.conversation, "conv-flight-a");
    assert_ne!(app.generation, gen_before_switch);
    assert!(app.sending);
    assert!(app.input.is_empty());

    // 3. Delayed network error arrives after A -> B -> A cycle
    app.apply_update(Update::SendResult {
        conversation: app.conversation_key("conv-flight-a"),
        generation: gen_before_switch,
        request_id: send_req,
        sent_text: "initial message content".into(),
        result: Err("awaria sieci".into()),
    });

    // Review: sending flag is cleared, draft is restored to input!
    assert!(!app.sending, "sending must be cleared after A->B->A error");
    assert_eq!(app.pending_send, None);
    assert_eq!(app.input.text, "initial message content");
    assert_eq!(
        app.notice.as_deref(),
        Some("✗ awaria sieci (draft restored)")
    );

    // 4. Send comment: editor is cleared and comment is in flight
    app.editor = Some(Editor {
        diff_anchor: None,
        target: "task:t5".into(),
        input: InputBuffer::with_text("important task feedback"),
    });
    app.submit_comment();
    let comment_req = app.comment_request_id;
    assert!(app.sending_comment);
    assert!(app.editor.is_none());
    let gen_comment_start = app.generation;

    // 5. Cycle A -> B -> A
    app.open("conv-flight-b".into());
    app.open("conv-flight-a".into());
    assert_ne!(app.generation, gen_comment_start);
    assert!(app.sending_comment);
    assert!(app.editor.is_none());

    // 6. Comment error arrives after A -> B -> A cycle
    let pending_editor = app.pending_comment.clone().unwrap();
    app.apply_update(Update::CommentResult {
        conversation: app.conversation_key("conv-flight-a"),
        plan: None,
        operation_id: String::new(),
        generation: gen_comment_start,
        request_id: comment_req,
        editor: pending_editor,
        result: Err("comment rejected".into()),
    });

    // Review: sending_comment flag is cleared, comment editor is restored!
    assert!(
        !app.sending_comment,
        "sending_comment must be cleared after A->B->A error"
    );
    assert_eq!(app.pending_comment, None);
    assert!(app.editor.is_some());
    let ed = app.editor.as_ref().unwrap();
    assert_eq!(ed.target, "task:t5");
    assert_eq!(ed.input.text, "important task feedback");
    assert_eq!(
        app.notice.as_deref(),
        Some("✗ comment rejected (comment draft preserved)")
    );

    // 7. Review response arriving while user is in B (A -> B), then returns to A (B -> A)
    app.input = InputBuffer::with_text("message processed in the background");
    app.submit();
    let send_req_bg = app.send_request_id;
    assert!(app.sending);

    app.open("conv-flight-b".into());
    assert_eq!(app.conversation, "conv-flight-b");
    assert!(!app.sending);

    // While in B, background failure arrives for A
    app.apply_update(Update::SendResult {
        conversation: app.conversation_key("conv-flight-a"),
        generation: 999,
        request_id: send_req_bg,
        sent_text: "message processed in the background".into(),
        result: Err("timeout serwera".into()),
    });

    // Switch back to A: draft was restored into state.input and sending is false!
    app.open("conv-flight-a".into());
    assert_eq!(app.conversation, "conv-flight-a");
    assert!(!app.sending);
    assert_eq!(app.input.text, "message processed in the background");
}

#[test]
fn tui_comments_with_same_target_in_different_conversations_and_plans() {
    let mut app = App::test_app();

    // 1. (conv1, None, "worker:t1")
    app.open("conv1".into());
    app.view.plan = None;
    app.save_comment_draft(
        "worker:t1",
        InputBuffer::with_text("conv1 draft without a plan"),
    );

    // 2. (conv1, Some("plan-alpha"), "worker:t1")
    app.view.plan = Some("plan-alpha".into());
    app.save_comment_draft(
        "worker:t1",
        InputBuffer::with_text("conv1 plan alpha draft"),
    );

    // 3. (conv1, Some("plan-beta"), "worker:t1")
    app.view.plan = Some("plan-beta".into());
    app.save_comment_draft("worker:t1", InputBuffer::with_text("conv1 plan beta draft"));

    // 4. (conv2, Some("plan-alpha"), "worker:t1")
    app.open("conv2".into());
    app.view.plan = Some("plan-alpha".into());
    app.save_comment_draft(
        "worker:t1",
        InputBuffer::with_text("conv2 plan alpha draft"),
    );

    // Review all 4 are isolated and accessible without collision:
    assert_eq!(
        app.get_comment_draft("worker:t1").text,
        "conv2 plan alpha draft"
    );

    // Switch back to conv1
    app.open("conv1".into());
    // Under plan-beta:
    app.view.plan = Some("plan-beta".into());
    assert_eq!(
        app.get_comment_draft("worker:t1").text,
        "conv1 plan beta draft"
    );

    // Under plan-alpha:
    app.view.plan = Some("plan-alpha".into());
    assert_eq!(
        app.get_comment_draft("worker:t1").text,
        "conv1 plan alpha draft"
    );

    // Under None:
    app.view.plan = None;
    assert_eq!(
        app.get_comment_draft("worker:t1").text,
        "conv1 draft without a plan"
    );
}

#[test]
fn tui_history_recall_with_cursor_restoration() {
    let mut app = App::test_app();
    app.key(KeyEvent::new(KeyCode::Char('i'), KeyModifiers::NONE));

    app.record_history("first command");
    app.record_history("second command");

    // Draft in progress with specific cursor position and preferred_col
    app.input = InputBuffer::with_text("draft with the cursor in the middle");
    app.input.cursor = 7;
    app.input.preferred_col = Some(7);

    // Up arrow navigates into history
    app.key(KeyEvent::new(KeyCode::Up, KeyModifiers::NONE));
    assert_eq!(app.history_index, Some(1));
    assert_eq!(app.input.text, "second command");

    // Up arrow again to older history
    app.key(KeyEvent::new(KeyCode::Up, KeyModifiers::NONE));
    assert_eq!(app.history_index, Some(0));
    assert_eq!(app.input.text, "first command");

    // Down arrow navigates back down
    app.key(KeyEvent::new(KeyCode::Down, KeyModifiers::NONE));
    assert_eq!(app.history_index, Some(1));
    assert_eq!(app.input.text, "second command");

    // Down arrow returns to draft with exact cursor and preferred_col restored!
    app.key(KeyEvent::new(KeyCode::Down, KeyModifiers::NONE));
    assert_eq!(app.history_index, None);
    assert_eq!(app.input.text, "draft with the cursor in the middle");
    assert_eq!(app.input.cursor, 7);
    assert_eq!(app.input.preferred_col, Some(7));

    // Also test Esc cancels history browsing and restores the draft:
    app.key(KeyEvent::new(KeyCode::Up, KeyModifiers::NONE));
    assert_eq!(app.history_index, Some(1));
    app.key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
    assert_eq!(app.history_index, None);
    assert_eq!(app.input.text, "draft with the cursor in the middle");
    assert_eq!(app.input.cursor, 7);
    assert_eq!(app.input.preferred_col, Some(7));
}

#[test]
fn tui_preferred_column_memory_and_grapheme_editing() {
    // 1. Preferred column memory across lines of differing lengths
    let text = "the first line has twenty characters\nshort!\nthe third line is very long again";
    let mut buf = InputBuffer::with_text(text);
    // Position cursor at col 20 on line 0
    buf.cursor = 20;
    let (c, r) = buf.visual_cursor(80);
    assert_eq!(r, 0);
    assert_eq!(c, 20);

    // Move down to short line (width = 6)
    buf.move_down(80);
    let (c2, r2) = buf.visual_cursor(80);
    assert_eq!(r2, 1);
    assert_eq!(c2, 6); // Clamped to line end
    assert_eq!(buf.preferred_col, Some(20)); // Memory maintained!

    // Move down to long line (line 2)
    buf.move_down(80);
    let (c3, r3) = buf.visual_cursor(80);
    assert_eq!(r3, 2);
    assert_eq!(c3, 20); // Restored back to col 20!

    // Moving up back to short line:
    buf.move_up(80);
    let (c4, r4) = buf.visual_cursor(80);
    assert_eq!(r4, 1);
    assert_eq!(c4, 6);
    assert_eq!(buf.preferred_col, Some(20));

    // Moving up back to line 0:
    buf.move_up(80);
    let (c5, r5) = buf.visual_cursor(80);
    assert_eq!(r5, 0);
    assert_eq!(c5, 20);

    // Horizontal movement resets preferred_col
    buf.move_left();
    assert_eq!(buf.preferred_col, None);

    // 2. Grapheme cluster editing: Unicode letters and composite emojis
    let mut gbuf = InputBuffer::with_text("Abąćęł 🚀 👨‍👩‍👧‍👦 end");
    // Position cursor right after the family emoji
    let family_idx = gbuf.text.find(" 👨‍👩‍👧‍👦").unwrap() + " 👨‍👩‍👧‍👦".len();
    gbuf.cursor = family_idx;

    // Backspace must remove the entire 18-byte ZWJ sequence atomically:
    assert!(gbuf.backspace());
    assert_eq!(gbuf.text, "Abąćęł 🚀  end");

    // Position cursor right before 🚀
    let rocket_idx = gbuf.text.find('🚀').unwrap();
    gbuf.cursor = rocket_idx;
    // Delete must remove the 4-byte rocket emoji atomically:
    assert!(gbuf.delete());
    assert_eq!(gbuf.text, "Abąćęł   end");

    // Stepping left/right across multi-byte Unicode test characters:
    let mut pol = InputBuffer::with_text("abąćęł");
    pol.move_buffer_start();
    assert_eq!(pol.cursor, 0);
    pol.move_right(); // 'a'
    assert_eq!(pol.cursor, 1);
    pol.move_right(); // 'b'
    assert_eq!(pol.cursor, 2);
    pol.move_right(); // 'ą' (2 bytes)
    assert_eq!(pol.cursor, 4);
    pol.move_right(); // 'ć' (2 bytes)
    assert_eq!(pol.cursor, 6);
    pol.move_right(); // 'ę' (2 bytes)
    assert_eq!(pol.cursor, 8);
    pol.move_right(); // 'ł' (2 bytes)
    assert_eq!(pol.cursor, 10);
    pol.move_left(); // back over 'ł'
    assert_eq!(pol.cursor, 8);
    assert!(pol.backspace()); // backspace 'ę'
    assert_eq!(pol.text, "abąćł");
    assert_eq!(pol.cursor, 6);
}

#[test]
fn tui_cards_structural_entries_and_actual_delivery_states() {
    let mut app = App::test_app();
    // 1. Initial mail event
    app.view.apply(&serde_json::json!({
        "kind": "mail",
        "payload": {
            "sender": "user",
            "recipient": "orchestrator",
            "text": "First user request",
            "kind": "request",
            "id": 101,
        }
    }));
    assert_eq!(app.view.messages.len(), 1);
    assert_eq!(app.view.messages[0].sender, "You");
    assert_eq!(app.view.messages[0].state, "waiting for turn");
    assert_eq!(app.view.cards.len(), 1);

    // 2. Delivery confirmation alters actual state
    app.view.apply(&serde_json::json!({
        "kind": "mail_delivered",
        "payload": {
            "ids": [101],
        }
    }));
    assert_eq!(app.view.messages[0].state, "delivered");
    if let TranscriptCard::Message(msg) = &app.view.cards[0] {
        assert_eq!(msg.state, "delivered");
    } else {
        panic!("expected TranscriptCard::Message");
    }

    // 3. Rejected mail event
    app.view.apply(&serde_json::json!({
        "kind": "mail",
        "payload": {
            "sender": "orchestrator",
            "recipient": "worker:t9",
            "text": "Task t9 to perform",
            "kind": "task",
            "id": 102,
        }
    }));
    assert_eq!(app.view.messages[1].state, "waiting for turn");
    assert_eq!(
        app.view.cards.len(),
        1,
        "internal instructions stay in agent history"
    );
    app.view.apply(&serde_json::json!({
        "kind": "mail_rejected",
        "payload": {
            "sender": "orchestrator",
            "recipient": "worker:t9",
            "reason": "agent unavailable",
        }
    }));
    assert_eq!(app.view.messages[1].state, "rejected");

    app.open_details("conversation".into());
    app.navigation
        .update_presentation(|p| p.tab = antislop::lean::tui::WorkbenchTab::Conversation);
    // 4. Render on a terminal and review buffer symbols
    let mut term = Terminal::new(TestBackend::new(140, 30)).unwrap();
    term.draw(|f| app.draw(f)).unwrap();
    let text: String = term
        .backend()
        .buffer()
        .content
        .iter()
        .map(|c| c.symbol())
        .collect();
    assert!(text.contains("You"));
    assert!(text.contains("orchestrator"));
    assert!(text.contains("delivered"));
    assert!(text.contains("rejected"));
    assert!(text.contains("agent unavailable"));
    assert!(!text.contains("Task t9 to perform"));
    assert!(text.contains("First user request"));
}

fn mode_badge(buffer: &Buffer) -> String {
    let area = buffer.area;
    (area.right() - 3..area.right())
        .map(|x| buffer[(x, area.bottom() - 1)].symbol())
        .collect()
}

#[test]
fn tui_compact_minimal_terminals_from_12x5_to_84_and_split_at_85() {
    let mut app = App::test_app();
    app.input = InputBuffer::with_text("test command");
    for (width, height) in [
        (11, 4),
        (12, 5),
        (80, 24),
        (84, 20),
        (85, 20),
        (120, 40),
        (160, 50),
    ] {
        let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
        terminal.draw(|frame| app.draw(frame)).unwrap();
        if width < 12 {
            assert!(app.graph_area.is_none());
            continue;
        }
        assert!(app.graph_area.is_some());
        assert_eq!(mode_badge(terminal.backend().buffer()), "NAV");
        app.key(KeyEvent::new(KeyCode::Char('i'), KeyModifiers::NONE));
        terminal.draw(|frame| app.draw(frame)).unwrap();
        assert_eq!(mode_badge(terminal.backend().buffer()), "TXT");
        let cursor = terminal.get_cursor_position().unwrap();
        assert!(cursor.x < width && cursor.y < height);
        app.key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
        assert_eq!(app.input.text, "test command");
        assert_eq!(app.navigation.background_focus, Focus::Graph);
        app.open_details("conversation".into());
        terminal.draw(|frame| app.draw(frame)).unwrap();
        app.key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
    }
}

#[test]
fn tui_ascii_mode_and_theme_glyphs() {
    let t_ascii = Theme::new(false, true);
    assert_eq!(t_ascii.glyphs().vertical, "|");
    assert_eq!(t_ascii.glyphs().bar, "|");
    assert_eq!(t_ascii.glyphs().to, ">");
    assert_eq!(t_ascii.glyphs().done, "x");

    // ASCII changes application chrome while preserving document graphemes.
    assert_eq!(t_ascii.clean("Abąćęł cńódź efżó"), "Abąćęł cńódź efżó");
    assert_eq!(
        t_ascii.chrome("Step 1: ✓ approved → done…"),
        "Step 1: + approved > done."
    );

    // Rendering in ASCII mode
    let mut buffer = Buffer::empty(Rect::new(0, 0, 40, 5));
    let rows = card(
        &t_ascii,
        CardProps {
            fill: t_ascii.card(),
            accent: t_ascii.accent(),
            head: vec![
                Span::raw("You"),
                Span::raw(" > "),
                Span::raw("orchestrator"),
            ],
            right: "delivered".into(),
            body: "Abąćęł cńódź efżó",
            max_body: usize::MAX,
            width: 40,
        },
    );
    draw_rows(&mut buffer, Rect::new(0, 0, 40, 5), &rows);
    let rendered: String = buffer.content.iter().map(|c| c.symbol()).collect();
    assert!(rendered.contains("|"));
    assert!(rendered.contains("Abąćęł cńódź efżó"));
    assert!(!rendered.contains("▌"));
}

#[test]
fn tui_no_color_mode_preserves_modifiers_and_clears_colors() {
    let t_nc = Theme::new(false, false);
    assert_eq!(t_nc.text().fg, None);
    assert_eq!(t_nc.text().bg, None);
    assert_eq!(t_nc.card().bg, None);
    assert_eq!(t_nc.raised().bg, None);
    assert!(t_nc.title().add_modifier.contains(Modifier::BOLD));
    assert!(t_nc.dim().add_modifier.contains(Modifier::DIM));

    let mut buf = Buffer::empty(Rect::new(0, 0, 30, 3));
    let rows = card(
        &t_nc,
        CardProps {
            fill: t_nc.card(),
            accent: t_nc.accent(),
            head: vec![Span::raw("Heading")],
            right: "meta".into(),
            body: "Card content",
            max_body: usize::MAX,
            width: 30,
        },
    );
    draw_rows(&mut buf, Rect::new(0, 0, 30, 3), &rows);
    assert!(
        buf.content
            .iter()
            .all(|c| c.fg == Color::Reset && c.bg == Color::Reset)
    );
}

#[test]
fn tui_malicious_output_sanitization_on_buffer() {
    let malicious = "Normal \x1b]52;c;c3RlYWw=\x07text \x1bPpayload\x1b\\with \u{202e}bidi\u{202c} and \u{9b}31mcolor\u{9c}";
    let cleaned = sanitize(malicious);
    assert!(!cleaned.contains('\x1b'));
    assert!(!cleaned.contains("c3RlYWw="));
    assert!(!cleaned.contains('\u{202e}'));
    assert_eq!(cleaned, "Normal text with bidi and color");

    let mut app = App::test_app();
    app.view.apply(&serde_json::json!({
        "kind": "mail",
        "payload": {
            "sender": "user",
            "recipient": "orchestrator",
            "text": malicious,
            "kind": "request",
            "id": 999,
        }
    }));
    app.view.activity = Some(malicious.into());

    let mut term = Terminal::new(TestBackend::new(100, 30)).unwrap();
    term.draw(|f| app.draw(f)).unwrap();
    let text: String = term
        .backend()
        .buffer()
        .content
        .iter()
        .map(|c| c.symbol())
        .collect();
    assert!(!text.contains('\x1b'));
    assert!(!text.contains("c3RlYWw="));
    assert!(!text.contains('\u{202e}'));
    assert!(text.contains("Normal text"));
}

#[test]
fn test_spatial_graph_stable_positions_large_and_cyclic_plans() {
    use antislop::lean::tui::graph::{Graph, GroupingMode};
    use antislop::lean::tui::view::{AUDITOR, ORCHESTRATOR, PLAN_REVIEWER, TaskRow, View};

    // 1. Stable, deterministic positions based on dependency topology
    let mut view = View::default();
    for role in [antislop::lean::PLANNER, PLAN_REVIEWER, AUDITOR] {
        view.agents.insert(role.into(), Default::default());
    }
    view.tasks = vec![
        TaskRow {
            id: "t1".into(),
            title: "Task 1".into(),
            depends_on: vec![],
            status: "proposed".into(),
            ..TaskRow::default()
        },
        TaskRow {
            id: "t2".into(),
            title: "Task 2".into(),
            depends_on: vec!["t1".into()],
            status: "proposed".into(),
            ..TaskRow::default()
        },
        TaskRow {
            id: "t3".into(),
            title: "Task 3".into(),
            depends_on: vec!["t1".into()],
            status: "proposed".into(),
            ..TaskRow::default()
        },
        TaskRow {
            id: "t4".into(),
            title: "Task 4".into(),
            depends_on: vec!["t2".into(), "t3".into()],
            status: "proposed".into(),
            ..TaskRow::default()
        },
    ];

    let g1 = Graph::new(&view);
    let g2 = Graph::new(&view);
    for (n1, n2) in g1.nodes.iter().zip(g2.nodes.iter()) {
        assert_eq!(n1.key, n2.key);
        assert_eq!(n1.x, n2.x);
        assert_eq!(n1.y, n2.y);
    }

    let node_pos = |g: &Graph, key: &str| {
        let n = g.node(key).unwrap();
        (n.x, n.y)
    };
    let w1 = node_pos(&g1, "worker:t1");
    let v1 = node_pos(&g1, "reviewer:t1");
    let w2 = node_pos(&g1, "worker:t2");
    let w3 = node_pos(&g1, "worker:t3");
    let w4 = node_pos(&g1, "worker:t4");

    // Worker and reviewer stand side by side in their task's frame
    assert_eq!(w1.1, v1.1);
    assert_eq!(w1, v1);

    // Rows advance with dependency depth: t1 above t2 and t3, which share
    // a row above t4
    assert!(w1.1 < w2.1);
    assert_eq!(w2.1, w3.1);
    assert!(w2.1 < w4.1);

    // Preparation precedes tasks; final acceptance follows the last task.
    assert_eq!(node_pos(&g1, PLAN_REVIEWER).1, 0);
    assert_eq!(node_pos(&g1, ORCHESTRATOR).1, 0);
    assert!(node_pos(&g1, AUDITOR).1 > w4.1);

    // 2. Large graph (500 tasks): tests non-recursive Kahn's algorithm
    let mut large_tasks = Vec::new();
    for i in 0..500 {
        let parent = if i > 0 {
            vec![format!("task_{}", i - 1)]
        } else {
            vec![]
        };
        large_tasks.push(TaskRow {
            id: format!("task_{i}"),
            title: format!("Task {i}"),
            depends_on: parent,
            status: "proposed".into(),
            ..TaskRow::default()
        });
    }
    let mut large_view = View::default();
    large_view.tasks = large_tasks;
    let large_graph = Graph::new(&large_view);
    assert_eq!(large_graph.nodes.len(), 1 + 500);
    assert!(large_graph.width > 0);
    assert!(large_graph.height > 0);

    // 3. Pathological cyclic dependencies: c1 -> c2 -> c3 -> c1
    let cyclic_tasks = vec![
        TaskRow {
            id: "c1".into(),
            title: "Cyclic 1".into(),
            depends_on: vec!["c2".into()],
            status: "proposed".into(),
            ..TaskRow::default()
        },
        TaskRow {
            id: "c2".into(),
            title: "Cyclic 2".into(),
            depends_on: vec!["c3".into()],
            status: "proposed".into(),
            ..TaskRow::default()
        },
        TaskRow {
            id: "c3".into(),
            title: "Cyclic 3".into(),
            depends_on: vec!["c1".into()],
            status: "proposed".into(),
            ..TaskRow::default()
        },
        TaskRow {
            id: "leaf".into(),
            title: "Leaf Task".into(),
            depends_on: vec!["c3".into()],
            status: "proposed".into(),
            ..TaskRow::default()
        },
    ];
    let mut cyclic_view = View::default();
    cyclic_view.tasks = cyclic_tasks;
    let cyclic_graph = Graph::new(&cyclic_view);
    assert_eq!(cyclic_graph.nodes.len(), 1 + 4);
    for node in &cyclic_graph.nodes {
        assert!(node.visible);
    }

    // 4. Grouping modes (Dependency vs Status)
    let mut status_view = View::default();
    status_view.tasks = vec![
        TaskRow {
            id: "s1".into(),
            title: "Task S1".into(),
            depends_on: vec![],
            status: "proposed".into(),
            ..TaskRow::default()
        },
        TaskRow {
            id: "s2".into(),
            title: "Task S2".into(),
            depends_on: vec![],
            status: "working".into(),
            ..TaskRow::default()
        },
        TaskRow {
            id: "s3".into(),
            title: "Task S3".into(),
            depends_on: vec![],
            status: "approved".into(),
            ..TaskRow::default()
        },
    ];
    let dep_graph = Graph::new_with_options(
        &status_view,
        None,
        &std::collections::HashSet::new(),
        GroupingMode::Dependency,
    );
    let stat_graph = Graph::new_with_options(
        &status_view,
        None,
        &std::collections::HashSet::new(),
        GroupingMode::Status,
    );

    // Independent tasks share a row; grouped by state, each state has one.
    assert_eq!(
        dep_graph.node("worker:s1").unwrap().y,
        dep_graph.node("worker:s2").unwrap().y
    );
    assert!(stat_graph.node("worker:s1").unwrap().y < stat_graph.node("worker:s2").unwrap().y);
    assert!(stat_graph.node("worker:s2").unwrap().y < stat_graph.node("worker:s3").unwrap().y);
}

#[test]
fn test_spatial_graph_rdm_relation_markers_and_visible_only_navigation() {
    use antislop::lean::tui::graph::{Canvas, Graph, GroupingMode};
    use antislop::lean::tui::view::{Link, TaskRow, View};

    let mut view = View::default();
    view.tasks = vec![
        TaskRow {
            id: "t1".into(),
            title: "First task".into(),
            depends_on: vec![],
            status: "working".into(),
            ..TaskRow::default()
        },
        TaskRow {
            id: "t2".into(),
            title: "Second task".into(),
            depends_on: vec!["t1".into()],
            status: "proposed".into(),
            ..TaskRow::default()
        },
    ];
    view.links.insert(
        ("worker:t1".into(), "worker:t2".into()),
        Link {
            count: 3,
            last: Instant::now(),
        },
    );

    // 1. Edge and node relation markers (R, D, M)
    let graph = Graph::new(&view);
    let mut canvas = Canvas::new(graph.width, graph.height);
    graph.render(&view, &mut canvas, Relations::all(), "worker:t1");
    let lines = canvas.lines();
    let text = lines.join("\n");

    // Edges and node badges contain markers
    assert!(text.contains('R') || text.contains('D') || text.contains("✉3"));

    // 2. Visible-only navigation and Collapsing
    let next_below = graph.neighbour("worker:t1", 0, 1);
    assert_ne!(next_below.as_deref(), Some("reviewer:t1"));

    let mut collapsed = std::collections::HashSet::new();
    collapsed.insert("t1".into());
    let collapsed_graph =
        Graph::new_with_options(&view, None, &collapsed, GroupingMode::Dependency);

    let w1 = collapsed_graph.node("worker:t1").unwrap();
    let v1 = collapsed_graph.node("reviewer:t1").unwrap();
    assert!(w1.visible);
    assert!(w1.collapsed);
    assert!(v1.visible);

    let next_below_collapsed = collapsed_graph.neighbour("worker:t1", 0, 1);
    assert_ne!(next_below_collapsed.as_deref(), Some("reviewer:t1"));

    // 3. Text query filtering
    let mut app = App::test_app();
    app.view.tasks = vec![
        TaskRow {
            id: "t1".into(),
            title: "First task".into(),
            depends_on: vec![],
            status: "working".into(),
            ..TaskRow::default()
        },
        TaskRow {
            id: "t2".into(),
            title: "Second task".into(),
            depends_on: vec!["t1".into()],
            status: "proposed".into(),
            ..TaskRow::default()
        },
    ];
    app.set_focus(Focus::Graph);
    app.selected = "worker:t1".into();

    app.set_graph_filter(Some("second".into()));
    assert_ne!(app.selected, "worker:t1");
    assert!(app.selected.contains("t2"));

    let filtered_graph = Graph::new_with_options(
        &view,
        Some("second"),
        &std::collections::HashSet::new(),
        GroupingMode::Dependency,
    );
    assert!(!filtered_graph.node("worker:t1").unwrap().visible);
    assert!(filtered_graph.node("worker:t2").unwrap().visible);

    let nav = filtered_graph.neighbour("worker:t2", -1, 0);
    if let Some(target) = nav {
        assert!(filtered_graph.node(&target).unwrap().visible);
        assert_ne!(target, "worker:t1");
    }

    // Toggle collapse via key
    app.set_graph_filter(None);
    app.selected = "worker:t1".into();
    assert!(!app.graph_collapsed.contains("t1"));
    app.key(KeyEvent::new(KeyCode::Char('z'), KeyModifiers::NONE));
    assert!(app.graph_collapsed.contains("t1"));
    app.key(KeyEvent::new(KeyCode::Char('z'), KeyModifiers::NONE));
    assert!(!app.graph_collapsed.contains("t1"));
}

#[test]
fn test_searchable_conversation_switcher_with_project_filtering_and_draft_retention() {
    let dir = test_tempdir();
    let sock = test_socket(dir.path());
    let listener = UnixListener::bind(&sock).unwrap();
    let (tx, rx) = mpsc::channel();

    let _server = thread::spawn(move || {
        while let Ok((stream, _)) = listener.accept() {
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            let mut line = String::new();
            if reader.read_line(&mut line).is_ok()
                && !line.is_empty()
                && let Ok(parsed) = serde_json::from_str::<Value>(&line)
            {
                let parsed = parsed["request"].clone();
                let _ = tx.send(parsed.clone());
                let mut writer = stream;
                if parsed["op"] == "conversations" {
                    let resp = json!({
                        "data": [
                            {
                                "id": "c-alpha",
                                "project": "my-project",
                                "status": "working",
                                "tasks_total": 4,
                                "tasks_done": 2
                            },
                            {
                                "id": "c-foreign",
                                "project": "other-project",
                                "status": "idle"
                            },
                            {
                                "id": "c-beta",
                                "project": "my-project",
                                "status": "idle"
                            }
                        ],
                        "error": null
                    });
                    let _ = writer.write_all(format!("{resp}\n").as_bytes());
                } else {
                    let _ = writer.write_all(b"{\"data\":null,\"error\":null}\n");
                }
                let _ = writer.flush();
            }
        }
    });

    let client = Client::at(dir.path());
    let (mut app, rx_updates) = App::test_app_with_client(client);
    let load_list = |app: &mut App| {
        let deadline = Instant::now() + Duration::from_secs(120);
        loop {
            let update = rx_updates
                .recv_timeout(deadline.saturating_duration_since(Instant::now()))
                .unwrap();
            let listed = matches!(&update, Update::Conversations { .. });
            app.apply_update(update);
            if listed {
                break;
            }
        }
    };
    app.project = "my-project".into();
    app.conversation = "c-initial".into();

    // 1. Enter chat draft in current conversation
    app.input.insert_str("Draft in c-initial");
    app.input.cursor = 5;

    // 2. Open switcher via `o`
    app.key(KeyEvent::new(KeyCode::Char('o'), KeyModifiers::NONE));
    let req = rx.recv_timeout(Duration::from_secs(120)).unwrap();
    assert_eq!(req["op"], "conversations");
    load_list(&mut app);

    assert!(app.picker.is_some());
    let picker = app.picker.as_ref().unwrap();
    assert_eq!(picker.kind, Kind::Conversations);

    // Foreign project conversation was filtered out
    assert!(!picker.conversations.iter().any(|c| c.id == "c-foreign"));
    // Current project conversations are present
    assert!(picker.conversations.iter().any(|c| c.id == "c-alpha"));
    assert!(picker.conversations.iter().any(|c| c.id == "c-beta"));
    assert!(picker.conversations.iter().any(|c| c.id == "c-initial"));

    // 3. Search filtering
    app.key(KeyEvent::new(KeyCode::Char('b'), KeyModifiers::NONE));
    app.key(KeyEvent::new(KeyCode::Char('e'), KeyModifiers::NONE));
    app.key(KeyEvent::new(KeyCode::Char('t'), KeyModifiers::NONE));
    app.key(KeyEvent::new(KeyCode::Char('a'), KeyModifiers::NONE));

    let items = app.picker.as_ref().unwrap().items(&app.view);
    assert_eq!(items.len(), 1);
    assert!(items[0].0.contains("c-beta"));

    // 4. Press Enter to switch to c-beta
    app.key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
    assert!(app.picker.is_none());
    assert_eq!(app.conversation, "c-beta");

    // In c-beta, input is fresh
    assert!(app.input.is_empty());
    app.input.insert_str("Draft in c-beta");
    app.input.cursor = 10;

    // 5. Open switcher again and switch back to c-initial
    app.key(KeyEvent::new(KeyCode::Char('o'), KeyModifiers::NONE));
    let _ = rx.recv_timeout(Duration::from_secs(120)).unwrap();
    load_list(&mut app);

    for ch in "initial".chars() {
        app.key(KeyEvent::new(KeyCode::Char(ch), KeyModifiers::NONE));
    }
    app.key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
    assert_eq!(app.conversation, "c-initial");

    // Draft and cursor in c-initial are fully preserved
    assert_eq!(app.input.text, "Draft in c-initial");
    assert_eq!(app.input.cursor, 5);

    // Switch again to c-beta: draft in c-beta preserved as well
    app.open("c-beta".into());
    assert_eq!(app.conversation, "c-beta");
    assert_eq!(app.input.text, "Draft in c-beta");
    assert_eq!(app.input.cursor, 10);
}

#[test]
fn test_refresh_updates_preserve_graph_selection() {
    use antislop::lean::tui::graph::Graph;

    // 2. Refresh updates preserving graph selection and state
    let mut app = App::test_app();
    app.view.apply(&json!({
        "seq": 1,
        "kind": "plan_proposed",
        "payload": {
            "plan": "plan-1",
            "tasks": [
                {"change_kind":"none","id": "t1", "title": "Step 1", "round": 1, "status": "proposed"},
                {"change_kind":"none","id": "t2", "title": "Step 2", "round": 1, "status": "proposed"},
                {"change_kind":"none","id": "t3", "title": "Step 3", "round": 1, "status": "proposed"}
            ]
        }
    }));

    app.set_focus(Focus::Graph);
    app.selected = "worker:t2".into();

    app.view.apply(&json!({
        "seq": 2,
        "kind": "task",
        "payload": {
            "id": "t2",
            "status": "working",
            "round": 2
        }
    }));

    assert_eq!(app.selected, "worker:t2");
    let cur_task = app.view.tasks.iter().find(|task| task.id == "t2").unwrap();
    assert_eq!(cur_task.id, "t2");
    assert_eq!(cur_task.status, "working");
    assert_eq!(cur_task.round, 2);

    let g = Graph::new(&app.view);
    let n = g.node("worker:t2").unwrap();
    assert!(n.visible);
}

#[test]
fn test_inspector_scroll_and_query_memory_per_agent_and_tab() {
    let mut details = Details::new("worker:t1".into());
    // Agent worker:t1, Tab 0
    assert_eq!(details.tab, 0);
    details.scroll = 15;
    details.query = "analysis".into();

    // Switch to Conversation
    details.switch_tab(antislop::lean::tui::details::CONVERSATION);
    assert_eq!(details.tab, antislop::lean::tui::details::CONVERSATION);
    assert_eq!(details.scroll, 0);
    assert_eq!(details.query, "");
    details.scroll = 8;
    details.query = "logi".into();

    // Switch to agent reviewer:t1
    details.switch_key("reviewer:t1".into());
    assert_eq!(details.key, "reviewer:t1");
    assert_eq!(details.scroll, 0);
    assert_eq!(details.query, "");
    details.scroll = 25;
    details.query = "dowody".into();

    // Switch back to worker:t1: restores Conversation scroll 8 and query "logi"
    details.switch_key("worker:t1".into());
    assert_eq!(details.key, "worker:t1");
    assert_eq!(details.scroll, 8);
    assert_eq!(details.query, "logi");

    // Switch back to Tab 0: restores scroll 15 and query "analysis"
    details.switch_tab(0);
    assert_eq!(details.tab, 0);
    assert_eq!(details.scroll, 15);
    assert!(
        details.follow,
        "returning to Overview resumes the live session"
    );
    assert_eq!(details.query, "analysis");

    // Switching from the worker Overview opens the reviewer's own Overview.
    details.switch_key("reviewer:t1".into());
    assert_eq!(details.key, "reviewer:t1");
    assert_eq!(details.tab, antislop::lean::tui::details::REVIEWER);
    assert_eq!(details.scroll, 0);
    // Switch to Conversation on reviewer:t1: restores scroll 25 and query "dowody"
    details.switch_tab(antislop::lean::tui::details::CONVERSATION);
    assert_eq!(details.tab, antislop::lean::tui::details::CONVERSATION);
    assert_eq!(details.scroll, 25);
    assert_eq!(details.query, "dowody");
}

#[test]
fn test_inspector_conversation_switch_preserves_details_memory() {
    let mut app = App::test_app();
    app.open("conv-A".into());
    app.open_details("worker:t1".into());
    if let Some(d) = &mut app.details {
        d.scroll = 42;
        d.query = "szukana_fraza".into();
        d.save_current_tab();
    }
    // Switch to conv-B
    app.open("conv-B".into());
    assert!(app.details.is_none());

    // Switch back to conv-A: details memory is preserved!
    app.open("conv-A".into());
    app.open_details("worker:t1".into());
    let d = app.details.as_ref().unwrap();
    assert_eq!(d.scroll, 42);
    assert_eq!(d.query, "szukana_fraza");
}

#[test]
fn new_conversation_does_not_inherit_closed_details_search_or_scroll() {
    for legacy in [false, true] {
        let mut app = App::test_app();
        app.open("conv-A".into());
        app.open_details("orchestrator".into());
        if legacy {
            app.details.as_mut().unwrap().switch_tab(0);
        }
        app.key(KeyEvent::new(KeyCode::Char('/'), KeyModifiers::NONE));
        for ch in "query only in A".chars() {
            app.key(KeyEvent::new(KeyCode::Char(ch), KeyModifiers::NONE));
        }
        app.key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
        assert_eq!(app.details.as_ref().unwrap().query, "query only in A");
        app.details.as_mut().unwrap().scroll = 42;
        app.key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
        assert!(app.details.is_none());

        app.open("conv-B".into());
        app.open_details("orchestrator".into());
        if legacy {
            app.details.as_mut().unwrap().switch_tab(0);
        }
        let details = app.details.as_ref().unwrap();
        assert_eq!(details.query, "", "new conversation, legacy={legacy}");
        assert_eq!(details.scroll, 0, "new conversation, legacy={legacy}");
        app.details.as_mut().unwrap().query = "only B".into();
        app.details.as_mut().unwrap().scroll = 7;
        app.key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));

        app.open("conv-A".into());
        app.open_details("orchestrator".into());
        if legacy {
            app.details.as_mut().unwrap().switch_tab(0);
        }
        let details = app.details.as_ref().unwrap();
        assert_eq!(details.query, "query only in A", "legacy={legacy}");
        assert_eq!(details.scroll, 42, "legacy={legacy}");
    }
}

#[test]
fn test_inspector_whole_record_search() {
    let mut details = Details::new("worker:t1".into());
    details.task = Some(json!({
        "id": "t1",
        "spec": {
            "title": "Task with a report and findings",
            "change_kind": "code"
        },
        "report": "Detailed final report with unique_key_12345",
        "findings": ["Finding A: analysis_key_xyz"],
        "artifacts": ["src/main.rs", "target/report.json"]
    }));
    details.tab = antislop::lean::tui::details::CONVERSATION; // Conversation tab

    let mut view = antislop::lean::tui::view::View::default();
    view.tasks.push(antislop::lean::tui::view::TaskRow {
        id: "t1".into(),
        ..Default::default()
    });

    // 1. Without query: all records are shown
    let all_lines = details.lines(&view);
    assert!(
        all_lines
            .iter()
            .any(|(_, text)| text.contains("Detailed final report"))
    );

    // 2. Querying for "unique_key_12345" returns the ENTIRE record (header + content)
    details.query = "unique_key_12345".into();
    let filtered_lines = details.lines(&view);
    assert!(
        filtered_lines
            .iter()
            .any(|(_, text)| text.contains("Worker report")),
        "record header must be included"
    );
    assert!(
        filtered_lines
            .iter()
            .any(|(_, text)| text.contains("unique_key_12345")),
        "content must be included"
    );
}

#[test]
fn test_conversation_details_inspector() {
    let mut details = Details::new("conversation".into());
    let mut view = antislop::lean::tui::view::View::default();
    view.tasks.push(antislop::lean::tui::view::TaskRow {
        id: "t1".into(),
        uuid: Some("u1".into()),
        title: "Kompilacja i testy".into(),
        status: "approved".into(),
        change_kind: antislop::lean::tasks::ChangeKind::Code,
        ..Default::default()
    });
    view.plan = Some("P42".into());
    view.plan_revision_token = Some("hash-p42".into());

    let lines = details.lines(&view);
    let text = lines
        .iter()
        .map(|(_, t)| t.as_str())
        .collect::<Vec<_>>()
        .join(" ");
    assert!(
        text.contains("Conversation details"),
        "must show conversation title"
    );
    assert!(text.contains("Active plan: P42"), "must show plan");
    assert!(
        text.contains("Tasks: total 1, completed 1"),
        "must show task summary"
    );
}

#[test]
fn test_recipient_selection_and_broadcast() {
    let mut view = antislop::lean::tui::view::View::default();
    view.tasks.push(antislop::lean::tui::view::TaskRow {
        id: "t1".into(),
        title: "Building the kernel".into(),
        change_kind: antislop::lean::tasks::ChangeKind::Code,
        ..Default::default()
    });

    let picker = Picker::new(Kind::Recipients);
    let items = picker.items(&view);

    // Review broadcast and specific targets
    assert!(items.iter().any(|(label, act)| label.contains("all")
        && matches!(act, antislop::lean::tui::palette::Action::Address(a) if a == "all")));
    assert!(items.iter().any(|(label, act)| label.contains("orchestrator") && matches!(act, antislop::lean::tui::palette::Action::Address(a) if a == "orchestrator")));
    assert!(items.iter().any(|(label, act)| label.contains("worker:t1")
        && matches!(act, antislop::lean::tui::palette::Action::Address(a) if a == "worker:t1")));
    assert_eq!(items.len(), 6, "both protocol roles remain selectable");
    for status in ["working", "reviewing", "approved"] {
        view.tasks[0].status = status.into();
        for role in ["worker", "reviewer"] {
            let address = format!("{role}:t1");
            assert!(picker.items(&view).iter().any(|(_, act)| matches!(act, antislop::lean::tui::palette::Action::Address(a) if a == &address)));
        }
    }

    // Test app recipient action execution
    let mut app = App::test_app();
    app.view = view;
    // Selecting @all on empty draft
    app.picker = Some(picker);
    let _ = app.key(KeyEvent::new(KeyCode::Down, KeyModifiers::NONE)); // select 'all'
    let _ = app.key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
    assert_eq!(app.input.text, "@all ");

    app.input.clear();
    app.key(KeyEvent::new(KeyCode::Char('@'), KeyModifiers::NONE));
    assert!(app.picker.is_none());
    assert_eq!(app.input.text, "@");
    app.key(KeyEvent::new(KeyCode::Char('r'), KeyModifiers::CONTROL));
    assert!(app.picker.is_some());
    assert_eq!(app.picker.as_ref().unwrap().kind, Kind::Recipients);
}

#[test]
fn test_precise_comment_targets_and_labels() {
    assert_eq!(target_name("plan:P1"), "Plan P1");
    assert_eq!(target_name("task:T1"), "Task T1");
    assert_eq!(target_name("check:C1"), "Check C1");
    assert_eq!(target_name("finding:F1"), "Finding F1");
    assert_eq!(target_name("report:R1"), "Task R1 report");
    assert_eq!(target_name("artifact:A1"), "Artifact A1");
    assert_eq!(target_name("diff:D1"), "D1 diff");
    assert_eq!(target_name("conversation"), "conversation");

    assert_eq!(comment_label("plan:P1", &[]), "the plan P1");
    assert_eq!(comment_label("task:T1", &[]), "specification of task T1");
    assert_eq!(comment_label("check:C1", &[]), "check C1");
    assert_eq!(comment_label("finding:F1", &[]), "finding F1");
    assert_eq!(comment_label("report:R1", &[]), "report of task R1");
    assert_eq!(comment_label("artifact:A1", &[]), "artifact A1");

    // Commenting in PlanView while Details and an interview/decision question are present
    // must isolate PlanView input/paste and send comment_scoped without leaking round/run.
    let dir = test_tempdir();
    let sock = test_socket(dir.path());
    let listener = UnixListener::bind(&sock).unwrap();
    let (tx, rx) = mpsc::channel();
    let _server = thread::spawn(move || {
        if let Ok((mut stream, _)) = listener.accept() {
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            let mut line = String::new();
            if reader.read_line(&mut line).is_ok()
                && let Ok(parsed) = serde_json::from_str::<Value>(&line)
            {
                let _ = tx.send(parsed["request"].clone());
                let _ = stream.write_all(b"{\"data\":{\"id\":1},\"error\":null}\n");
                let _ = stream.flush();
            }
        }
    });
    let (mut app, _rx_updates) = App::test_app_with_client(Client::at(dir.path()));
    app.conversation = "c-plan".into();
    app.view.apply(&json!({
        "seq": 1,
        "kind": "plan_proposed",
        "payload": {
            "plan": "p1",
            "document": "# Plan\nLine two",
            "tasks": [{"change_kind":"none","id": "t1", "title": "Task 1", "status": "proposed"}]
        }
    }));
    app.view.apply(&json!({
        "seq": 2,
        "kind": "user_decision_requested",
        "payload": {
            "id": "d1",
            "prompt": "Choose",
            "options": [{"id": "o1", "label": "Opt 1"}]
        }
    }));
    let mut details = Details::new("worker:t1".into());
    details.selected_round = Some(2);
    details.editing = true;
    app.details = Some(details);
    app.plan_view = Some(antislop::lean::tui::PlanView::new("p1".into()));

    app.key(KeyEvent::new(KeyCode::Char('c'), KeyModifiers::NONE));
    assert_eq!(
        app.editor.as_ref().map(|e| e.target.as_str()),
        Some("plan:p1:line:1")
    );
    app.paste("Plan comment text");
    assert_eq!(app.editor.as_ref().unwrap().input.text, "Plan comment text");
    app.key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
    let req = rx.recv_timeout(Duration::from_secs(120)).unwrap();
    assert_eq!(req["op"], "comment");
    assert_eq!(req["plan"], "p1");
    assert_eq!(req["target"], "plan:p1:line:1");
    assert!(req["round"].is_null() && req["run"].is_null());
}

#[test]
fn test_diff_reviewer_profile_rendered() {
    let mut diff = DiffView::new("t1".into());
    diff.reviewer = Some(ReviewerProfile {
        provider: "openai".into(),
        model: Some("o3-mini".into()),
        effort: Some("high".into()),
    });

    let header = diff_header_with_reviewer(
        "t1",
        "HEAD~1..HEAD",
        1,
        10,
        2,
        false,
        diff.reviewer.as_ref(),
        80,
    );
    let text = header
        .spans
        .iter()
        .map(|s| s.content.as_ref())
        .collect::<Vec<_>>()
        .join("");
    assert!(
        text.contains("reviewer:"),
        "diff header must include reviewer: {text}"
    );
}

fn count_whole_cards(
    graph: &antislop::lean::tui::graph::Graph,
    inner_w: u16,
    inner_h: u16,
) -> usize {
    graph
        .nodes
        .iter()
        .filter(|n| n.visible && n.x + n.width <= inner_w && n.y + n.height <= inner_h)
        .count()
}

#[test]
fn test_adaptive_graph_screen_utilization_and_compaction_matrix() {
    use antislop::lean::tui::graph::{Graph, GroupingMode};
    use antislop::lean::tui::view::{TaskRow, View};

    // Terminal dimensions and inner graph panel interiors
    // 80x24 (compact): inner 78x20
    // 85x24 (split): inner 48x20
    // 120x30 (split): inner 77x26
    // 160x50 (split): inner 104x46
    let terminals = [
        ("80x24", 78u16, 20u16),
        ("85x24", 48u16, 20u16),
        ("120x30", 77u16, 26u16),
        ("160x50", 104u16, 46u16),
    ];

    // 1. Parallel tasks (4 independent tasks)
    let parallel_tasks = vec![
        TaskRow {
            id: "p1".into(),
            title: "P1".into(),
            ..TaskRow::default()
        },
        TaskRow {
            id: "p2".into(),
            title: "P2".into(),
            ..TaskRow::default()
        },
        TaskRow {
            id: "p3".into(),
            title: "P3".into(),
            ..TaskRow::default()
        },
        TaskRow {
            id: "p4".into(),
            title: "P4".into(),
            ..TaskRow::default()
        },
    ];
    let mut par_view = View::default();
    par_view.tasks = parallel_tasks;

    let legacy_par = Graph::new_with_viewport(
        &par_view,
        &Scope::default(),
        &Default::default(),
        GroupingMode::Dependency,
        None,
    );

    for &(name, w, h) in &terminals {
        let adaptive_par = Graph::new_with_viewport(
            &par_view,
            &Scope::default(),
            &Default::default(),
            GroupingMode::Dependency,
            Some((w, h)),
        );
        let legacy_whole = count_whole_cards(&legacy_par, w, h);
        let adaptive_whole = count_whole_cards(&adaptive_par, w, h);
        assert!(
            adaptive_whole >= legacy_whole,
            "Terminal {name}: adaptive ({adaptive_whole}) should have >= whole cards than legacy ({legacy_whole})"
        );
    }

    // 2. Long chain (4 tasks sequential)
    let chain_tasks = vec![
        TaskRow {
            id: "c1".into(),
            title: "C1".into(),
            depends_on: vec![],
            ..TaskRow::default()
        },
        TaskRow {
            id: "c2".into(),
            title: "C2".into(),
            depends_on: vec!["c1".into()],
            ..TaskRow::default()
        },
        TaskRow {
            id: "c3".into(),
            title: "C3".into(),
            depends_on: vec!["c2".into()],
            ..TaskRow::default()
        },
        TaskRow {
            id: "c4".into(),
            title: "C4".into(),
            depends_on: vec!["c3".into()],
            ..TaskRow::default()
        },
    ];
    let mut chain_view = View::default();
    chain_view.tasks = chain_tasks;
    for &(name, w, _) in &terminals {
        let adaptive_chain = Graph::new_with_viewport(
            &chain_view,
            &Scope::default(),
            &Default::default(),
            GroupingMode::Dependency,
            Some((w, 20)),
        );
        assert!(
            adaptive_chain.nodes.iter().all(|n| n.visible),
            "Terminal {name} long chain: every card is placed"
        );
    }

    // 3. Branching (1 root branching to 3 parallel tasks)
    let branch_tasks = vec![
        TaskRow {
            id: "b1".into(),
            title: "B1".into(),
            depends_on: vec![],
            ..TaskRow::default()
        },
        TaskRow {
            id: "b2".into(),
            title: "B2".into(),
            depends_on: vec!["b1".into()],
            ..TaskRow::default()
        },
        TaskRow {
            id: "b3".into(),
            title: "B3".into(),
            depends_on: vec!["b1".into()],
            ..TaskRow::default()
        },
        TaskRow {
            id: "b4".into(),
            title: "B4".into(),
            depends_on: vec!["b1".into()],
            ..TaskRow::default()
        },
    ];
    let mut branch_view = View::default();
    branch_view.tasks = branch_tasks;
    let adaptive_branch = Graph::new_with_viewport(
        &branch_view,
        &Scope::default(),
        &Default::default(),
        GroupingMode::Dependency,
        Some((92, 20)),
    );
    assert!(adaptive_branch.nodes.iter().all(|n| n.visible));

    // 4. Cycles
    let cycle_tasks = vec![
        TaskRow {
            id: "cy1".into(),
            title: "CY1".into(),
            depends_on: vec!["cy2".into()],
            ..TaskRow::default()
        },
        TaskRow {
            id: "cy2".into(),
            title: "CY2".into(),
            depends_on: vec!["cy1".into()],
            ..TaskRow::default()
        },
    ];
    let mut cycle_view = View::default();
    cycle_view.tasks = cycle_tasks;
    let adaptive_cycle = Graph::new_with_viewport(
        &cycle_view,
        &Scope::default(),
        &Default::default(),
        GroupingMode::Dependency,
        Some((92, 20)),
    );
    assert_eq!(adaptive_cycle.nodes.len(), 1 + 2);

    // 5. Compaction after collapsing and filtering
    let mut collapsed = std::collections::HashSet::new();
    collapsed.insert("p1".into());
    let collapsed_graph = Graph::new_with_viewport(
        &par_view,
        &Scope::default(),
        &collapsed,
        GroupingMode::Dependency,
        Some((92, 20)),
    );
    let p1_w = collapsed_graph.node("worker:p1").unwrap();
    let p1_v = collapsed_graph.node("reviewer:p1").unwrap();
    assert!(p1_w.visible && p1_w.collapsed);
    assert!(p1_v.visible);

    // Filter compaction
    let filtered_graph = Graph::new_with_viewport(
        &par_view,
        &scoped("p1"),
        &Default::default(),
        GroupingMode::Dependency,
        Some((92, 20)),
    );
    assert!(filtered_graph.node("worker:p1").unwrap().visible);
    assert!(!filtered_graph.node("worker:p2").unwrap().visible);
}

#[test]
fn test_adaptive_graph_collision_and_routing_safety() {
    use antislop::lean::tui::graph::{Canvas, Graph, GroupingMode};
    use antislop::lean::tui::view::{Link, TaskRow, View};

    let tasks = vec![
        TaskRow {
            id: "t1".into(),
            title: "T1".into(),
            depends_on: vec![],
            ..TaskRow::default()
        },
        TaskRow {
            id: "t2".into(),
            title: "T2".into(),
            depends_on: vec!["t1".into()],
            ..TaskRow::default()
        },
        TaskRow {
            id: "t3".into(),
            title: "T3".into(),
            depends_on: vec!["t1".into()],
            ..TaskRow::default()
        },
        TaskRow {
            id: "t4".into(),
            title: "T4".into(),
            depends_on: vec!["t2".into(), "t3".into()],
            ..TaskRow::default()
        },
    ];
    let mut view = View::default();
    view.tasks = tasks;
    view.links.insert(
        ("worker:t1".into(), "worker:t4".into()),
        Link {
            count: 1,
            last: Instant::now(),
        },
    );

    for &(w, h) in &[(78, 20), (48, 20), (77, 26), (104, 46)] {
        let graph = Graph::new_with_viewport(
            &view,
            &Scope::default(),
            &Default::default(),
            GroupingMode::Dependency,
            Some((w, h)),
        );

        // 1. Collision check: No two visible nodes may overlap
        let visible_nodes: Vec<_> = graph.nodes.iter().filter(|n| n.visible).collect();
        for i in 0..visible_nodes.len() {
            for j in (i + 1)..visible_nodes.len() {
                let a = visible_nodes[i];
                let b = visible_nodes[j];
                let separate = a.x + a.width <= b.x
                    || b.x + b.width <= a.x
                    || a.y + a.height <= b.y
                    || b.y + b.height <= a.y;
                assert!(
                    separate,
                    "Nodes {} at ({},{}) and {} at ({},{}) collide!",
                    a.key, a.x, a.y, b.key, b.x, b.y
                );
            }
        }

        // 2. Routing safety: Every visible edge route under every filter must never intersect any visible card
        for filter in [
            Relations::all(),
            Relations::only(3),
            Relations::only(0),
            Relations::only(1),
            Relations::only(2),
        ] {
            let routes = graph.edge_routes(filter);
            for (from, to, path) in routes {
                for node in &visible_nodes {
                    assert!(
                        !Graph::route_intersects_card(&path, node),
                        "Edge {from} -> {to} (filter {filter:?}) intersects card {} at ({}, {}) in terminal {w}x{h}!\nPath: {path:?}",
                        node.key,
                        node.x,
                        node.y
                    );
                }
            }
        }

        // 3. Rendering into Canvas and reviewing bounded window
        let mut canvas = Canvas::new_window(0, 0, w, h);
        graph.render(&view, &mut canvas, Relations::all(), "worker:t1");
    }
}

#[test]
fn task_card_mouse_selection_selects_the_agent_and_folds_its_whole_task() {
    use antislop::lean::tui::{graph::Graph, view::TaskRow};
    use crossterm::event::{MouseButton, MouseEvent, MouseEventKind};
    let mut app = App::test_app();
    app.view.tasks = vec![
        TaskRow {
            id: "t1".into(),
            status: "working".into(),
            ..Default::default()
        },
        TaskRow {
            id: "t2".into(),
            status: "reviewing".into(),
            ..Default::default()
        },
    ];
    app.set_focus(Focus::Graph);
    app.selected = "worker:t1".into();
    let mut terminal = Terminal::new(TestBackend::new(160, 70)).unwrap();
    terminal.draw(|frame| app.draw(frame)).unwrap();
    let inner = app.graph_area.unwrap();
    let graph = Graph::new_with_viewport(
        &app.view,
        &Scope::default(),
        &app.graph_collapsed,
        app.graph_grouping,
        app.graph_viewport,
    );
    let node = graph.node("reviewer:t2").unwrap();
    app.mouse(MouseEvent {
        kind: MouseEventKind::Down(MouseButton::Left),
        column: inner.x + node.x + 3 - app.offset.0,
        row: inner.y + node.y + 2 - app.offset.1,
        modifiers: KeyModifiers::NONE,
    });
    assert_eq!(
        app.selected, "worker:t2",
        "clicking a stage address selects its shared work card"
    );
    app.toggle_selected_collapse();
    app.select_node("worker:t2".into());
    assert_eq!(app.selected, "worker:t2");
    assert!(
        app.graph_collapsed.contains("t2"),
        "folding one agent's card folds its task"
    );
    terminal.draw(|frame| app.draw(frame)).unwrap();
    assert!(app.graph_collapsed.contains("t2"));
    app.key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
    assert_eq!(app.navigation.screen, Screen::Workbench);
    assert_eq!(
        app.navigation.target,
        WorkbenchTarget::Agent("reviewer:t2".into())
    );
    let mut tiny = Terminal::new(TestBackend::new(11, 4)).unwrap();
    tiny.draw(|frame| app.draw(frame)).unwrap();
    assert!(
        app.graph_area.is_none(),
        "small-terminal guard clears stale mouse bounds"
    );
}

#[test]
fn test_adaptive_graph_navigation_and_resize_stability() {
    use antislop::lean::tui::graph::Graph;
    use antislop::lean::tui::view::TaskRow;

    let (mut app, _rx) = App::test_app_with_client(Client::at(std::path::Path::new("/dev/null")));
    app.view.tasks = vec![
        TaskRow {
            id: "t1".into(),
            title: "T1".into(),
            ..TaskRow::default()
        },
        TaskRow {
            id: "t2".into(),
            title: "T2".into(),
            ..TaskRow::default()
        },
        TaskRow {
            id: "t3".into(),
            title: "T3".into(),
            ..TaskRow::default()
        },
    ];
    for task in &mut app.view.tasks {
        task.status = "working".into();
    }
    app.set_focus(Focus::Graph);
    app.selected = "worker:t1".into();

    // 1. Initial draw on 80x24 terminal
    let mut term_small = Terminal::new(TestBackend::new(80, 24)).unwrap();
    term_small.draw(|f| app.draw(f)).unwrap();

    let initial_viewport = app.graph_viewport.expect("viewport set after draw");
    assert_eq!(
        initial_viewport,
        (
            app.graph_area.unwrap().width,
            app.graph_area.unwrap().height
        )
    );

    // Measure the expanded card on this renderer-derived 80x24 geometry.
    let expanded = Graph::new_with_expanded(
        &app.view,
        &app.graph_scope,
        &app.graph_collapsed,
        app.graph_grouping,
        app.graph_viewport,
        Some("worker:t1".into()),
        1,
    );
    let card = expanded.node("worker:t1").unwrap();
    // The expanded task card shares the frame boundary and keeps one cell
    // inside each viewport edge.
    assert!(card.width <= initial_viewport.0 && card.height <= initial_viewport.1);
    assert!(expanded.width <= initial_viewport.0);

    // Capture node coordinates
    let g1 = Graph::new_with_viewport(
        &app.view,
        &Scope::default(),
        &app.graph_collapsed,
        app.graph_grouping,
        app.graph_viewport,
    );
    let coords_initial: Vec<(String, u16, u16)> =
        g1.nodes.iter().map(|n| (n.key.clone(), n.x, n.y)).collect();

    // 2. Selection changes and activity updates do NOT shift nodes
    app.selected = "worker:t2".into();
    app.view.activity = Some("Processing data...".into());
    term_small.draw(|f| app.draw(f)).unwrap();

    let g2 = Graph::new_with_viewport(
        &app.view,
        &Scope::default(),
        &app.graph_collapsed,
        app.graph_grouping,
        app.graph_viewport,
    );
    let coords_after: Vec<(String, u16, u16)> =
        g2.nodes.iter().map(|n| (n.key.clone(), n.x, n.y)).collect();
    assert_eq!(
        coords_initial, coords_after,
        "Selection or activity must not displace graph nodes"
    );

    // 3. Arrow navigation
    app.key(KeyEvent::new(KeyCode::Down, KeyModifiers::NONE));
    assert_eq!(app.selected, "worker:t3");

    // 4. Resize terminal to 160x50: viewport dynamically adapts
    let mut term_large = Terminal::new(TestBackend::new(160, 50)).unwrap();
    term_large.draw(|f| app.draw(f)).unwrap();
    let resized_viewport = app.graph_viewport.expect("viewport updated after resize");
    assert_eq!(
        resized_viewport,
        (
            app.graph_area.unwrap().width,
            app.graph_area.unwrap().height
        )
    );
    assert!(resized_viewport.0 > initial_viewport.0 && resized_viewport.1 > initial_viewport.1);
}

#[test]
fn test_canvas_memory_bounded_for_large_graphs() {
    use antislop::lean::tui::graph::{Canvas, Graph, GroupingMode};
    use antislop::lean::tui::view::TaskRow;

    // Generate a 500-task graph
    let mut tasks = Vec::with_capacity(500);
    for i in 0..500 {
        tasks.push(TaskRow {
            id: format!("task_{i}"),
            title: format!("Task {i}"),
            depends_on: if i > 0 {
                vec![format!("task_{}", i - 1)]
            } else {
                vec![]
            },
            ..TaskRow::default()
        });
    }
    let mut view = antislop::lean::tui::view::View::default();
    view.tasks = tasks;

    // Viewport-based layout for 120x30 terminal (inner: 77x26)
    let graph = Graph::new_with_viewport(
        &view,
        &Scope::default(),
        &Default::default(),
        GroupingMode::Dependency,
        Some((92, 40)),
    );

    // Windowed canvas allocates strictly O(inner.width * inner.height) = 77 * 26 = 2002 cells
    let mut window_canvas = Canvas::new_window(0, 0, 77, 26);
    graph.render(&view, &mut window_canvas, Relations::all(), "worker:task_0");

    let lines = window_canvas.lines();
    assert_eq!(lines.len(), 26);

    // Canvas::new cap check: 60,000 x 60,000 does not OOM
    let capped_canvas = Canvas::new(60_000, 60_000);
    assert_eq!(capped_canvas.lines().len(), 1024);
}

#[test]
fn test_adaptive_graph_admin_and_task_compaction_and_column_selection() {
    use antislop::lean::tui::graph::{Graph, GroupingMode};
    use antislop::lean::tui::view::{AUDITOR, ORCHESTRATOR, PLAN_REVIEWER, TaskRow, View};

    let tasks = vec![
        TaskRow {
            id: "t1".into(),
            title: "Task 1".into(),
            depends_on: vec![],
            status: "proposed".into(),
            ..TaskRow::default()
        },
        TaskRow {
            id: "t2".into(),
            title: "Task 2".into(),
            depends_on: vec!["t1".into()],
            status: "approved".into(),
            ..TaskRow::default()
        },
        TaskRow {
            id: "t3".into(),
            title: "Task 3".into(),
            depends_on: vec!["t2".into()],
            status: "approved".into(),
            ..TaskRow::default()
        },
    ];
    let mut view = View::default();
    view.tasks = tasks;

    // 1. Filter out all administrative nodes (filter: "task 1")
    // When admin nodes are hidden, row 0 must be compacted: worker:t1 sits at row 0
    let filtered_graph = Graph::new_with_viewport(
        &view,
        &scoped("task 1"),
        &Default::default(),
        GroupingMode::Dependency,
        Some((92, 20)),
    );

    assert!(filtered_graph.node(PLAN_REVIEWER).is_none());
    assert!(!filtered_graph.node(ORCHESTRATOR).unwrap().visible);
    assert!(filtered_graph.node(AUDITOR).is_none());

    let w1 = filtered_graph.node("worker:t1").unwrap();
    assert!(w1.visible);
    assert!(w1.x >= 3, "Column 0 used (centered when there is room)");
    assert_eq!(
        w1.y, 0,
        "Compacted to row 0, inside its frame, when admin nodes hidden!"
    );

    let v1 = filtered_graph.node("reviewer:t1").unwrap();
    assert!(v1.visible);
    assert_eq!(v1.y, w1.y, "The reviewer stands beside its worker");

    // 2. Column selection according to visible tasks:
    // Only "task 3" visible (raw topological depth was 2).
    // Visible task selection compacts active column depth to column 0!
    let t3_graph = Graph::new_with_viewport(
        &view,
        &scoped("task 3"),
        &Default::default(),
        GroupingMode::Dependency,
        Some((92, 20)),
    );
    let w3 = t3_graph.node("worker:t3").unwrap();
    assert!(w3.visible);
    assert!(
        w3.x >= 3,
        "Task 3 compacted to column 0 (no empty preceding columns)!"
    );
    assert_eq!(
        w3.y, 0,
        "Task 3 compacted to row 0 (no empty preceding rows)!"
    );

    // 3. Status grouping column compaction:
    // Filter "approved": only t2 and t3 match. Raw status column was 2.
    // Must be compacted to column 0!
    let status_graph = Graph::new_with_viewport(
        &view,
        &scoped("approved"),
        &Default::default(),
        GroupingMode::Status,
        Some((92, 20)),
    );
    let w2_status = status_graph.node("worker:t2").unwrap();
    assert!(w2_status.visible);
    assert!(
        w2_status.x >= 3,
        "Approved tasks compacted to column 0 in Status mode!"
    );
}

#[test]
fn test_adaptive_graph_height_utilization_and_scroll_limitation() {
    use antislop::lean::tui::graph::{Graph, GroupingMode};
    use antislop::lean::tui::view::{TaskRow, View};

    // 6 tasks in two stages
    let tasks = vec![
        TaskRow {
            id: "a1".into(),
            title: "A1".into(),
            ..TaskRow::default()
        },
        TaskRow {
            id: "a2".into(),
            title: "A2".into(),
            ..TaskRow::default()
        },
        TaskRow {
            id: "a3".into(),
            title: "A3".into(),
            ..TaskRow::default()
        },
        TaskRow {
            id: "b1".into(),
            title: "B1".into(),
            depends_on: vec!["a1".into()],
            ..TaskRow::default()
        },
        TaskRow {
            id: "b2".into(),
            title: "B2".into(),
            depends_on: vec!["a2".into()],
            ..TaskRow::default()
        },
        TaskRow {
            id: "b3".into(),
            title: "B3".into(),
            depends_on: vec!["a3".into()],
            ..TaskRow::default()
        },
    ];
    let mut view = View::default();
    view.tasks = tasks;

    // Terminals: 80x24 (h=20), 120x30 (h=26), and one tall enough for every
    // framed task at full height: one unit across, six rows of them.
    let g_short = Graph::new_with_viewport(
        &view,
        &Scope::default(),
        &Default::default(),
        GroupingMode::Dependency,
        Some((92, 20)),
    );
    let g_mid = Graph::new_with_viewport(
        &view,
        &Scope::default(),
        &Default::default(),
        GroupingMode::Dependency,
        Some((92, 40)),
    );
    let g_tall = Graph::new_with_viewport(
        &view,
        &Scope::default(),
        &Default::default(),
        GroupingMode::Dependency,
        Some((140, 150)),
    );

    let whole_short = count_whole_cards(&g_short, 92, 20);
    let whole_mid = count_whole_cards(&g_mid, 92, 40);
    let whole_tall = count_whole_cards(&g_tall, 140, 150);

    // Height utilization: larger panel height fits strictly more whole readable cards
    assert!(
        whole_mid > whole_short,
        "Height 26 ({whole_mid}) must fit more whole cards than height 20 ({whole_short})"
    );
    assert!(
        whole_tall > whole_mid,
        "The tall panel ({whole_tall}) must fit more whole cards than height 26 ({whole_mid})"
    );

    // Taller height allows all tasks to be visible without vertical scrolling
    assert_eq!(
        whole_tall,
        g_tall.nodes.iter().filter(|n| n.visible).count(),
        "On the tall terminal all nodes fit completely without scroll"
    );
}

#[test]
fn test_adaptive_graph_app_comprehensive_matrix_across_all_terminals() {
    use antislop::lean::tui::graph::{Graph, Relations};
    use antislop::lean::tui::view::TaskRow;

    // Terminal sizes and canvas viewports after the header, padding and progress rows.
    let terminal_configs = [
        ("80x24", 80u16, 24u16, 78u16, 15u16),
        ("85x24", 85u16, 24u16, 48u16, 15u16),
        ("120x30", 120u16, 30u16, 77u16, 20u16),
        ("160x50", 160u16, 50u16, 104u16, 40u16),
    ];

    for &(term_name, term_w, term_h, _inner_w, _inner_h) in &terminal_configs {
        let (mut app, _rx) =
            App::test_app_with_client(Client::at(std::path::Path::new("/dev/null")));
        app.set_focus(Focus::Graph);

        // 1. Long chain: c1 -> c2 -> c3 -> c4
        app.view.tasks = vec![
            TaskRow {
                id: "c1".into(),
                title: "Chain 1".into(),
                depends_on: vec![],
                ..TaskRow::default()
            },
            TaskRow {
                id: "c2".into(),
                title: "Chain 2".into(),
                depends_on: vec!["c1".into()],
                ..TaskRow::default()
            },
            TaskRow {
                id: "c3".into(),
                title: "Chain 3".into(),
                depends_on: vec!["c2".into()],
                ..TaskRow::default()
            },
            TaskRow {
                id: "c4".into(),
                title: "Chain 4".into(),
                depends_on: vec!["c3".into()],
                ..TaskRow::default()
            },
        ];
        app.selected = "worker:c1".into();

        let mut term = Terminal::new(TestBackend::new(term_w, term_h)).unwrap();
        term.draw(|f| app.draw(f)).unwrap();

        assert_eq!(
            app.graph_viewport,
            app.graph_area.map(|area| (area.width, area.height)),
            "Viewport matches terminal {term_name}"
        );

        let g_chain = Graph::new_with_viewport(
            &app.view,
            &app.graph_scope,
            &app.graph_collapsed,
            app.graph_grouping,
            app.graph_viewport,
        );
        let visible_chain: Vec<_> = g_chain.nodes.iter().filter(|n| n.visible).collect();

        // Review routing safety on chains
        for filter in [
            Relations::all(),
            Relations::only(3),
            Relations::only(0),
            Relations::only(1),
        ] {
            for (from, to, path) in g_chain.edge_routes(filter) {
                for node in &visible_chain {
                    assert!(
                        !Graph::route_intersects_card(&path, node),
                        "Chain in {term_name}: Edge {from}->{to} ({filter:?}) intersects card {}",
                        node.key
                    );
                }
            }
        }

        // 2. Branching: b1 root branching to b2, b3, b4
        app.view.tasks = vec![
            TaskRow {
                id: "b1".into(),
                title: "Branch root".into(),
                depends_on: vec![],
                ..TaskRow::default()
            },
            TaskRow {
                id: "b2".into(),
                title: "Branch child 1".into(),
                depends_on: vec!["b1".into()],
                ..TaskRow::default()
            },
            TaskRow {
                id: "b3".into(),
                title: "Branch child 2".into(),
                depends_on: vec!["b1".into()],
                ..TaskRow::default()
            },
            TaskRow {
                id: "b4".into(),
                title: "Branch child 3".into(),
                depends_on: vec!["b1".into()],
                ..TaskRow::default()
            },
        ];
        term.draw(|f| app.draw(f)).unwrap();
        let g_branch = Graph::new_with_viewport(
            &app.view,
            &app.graph_scope,
            &app.graph_collapsed,
            app.graph_grouping,
            app.graph_viewport,
        );
        let visible_branch: Vec<_> = g_branch.nodes.iter().filter(|n| n.visible).collect();

        for filter in [
            Relations::all(),
            Relations::only(3),
            Relations::only(0),
            Relations::only(1),
        ] {
            for (from, to, path) in g_branch.edge_routes(filter) {
                for node in &visible_branch {
                    assert!(
                        !Graph::route_intersects_card(&path, node),
                        "Branch in {term_name}: Edge {from}->{to} ({filter:?}) intersects card {}",
                        node.key
                    );
                }
            }
        }

        // 3. Cycles: cy1 <-> cy2
        app.view.tasks = vec![
            TaskRow {
                id: "cy1".into(),
                title: "Cycle 1".into(),
                depends_on: vec!["cy2".into()],
                ..TaskRow::default()
            },
            TaskRow {
                id: "cy2".into(),
                title: "Cycle 2".into(),
                depends_on: vec!["cy1".into()],
                ..TaskRow::default()
            },
        ];
        term.draw(|f| app.draw(f)).unwrap();
        let g_cycle = Graph::new_with_viewport(
            &app.view,
            &app.graph_scope,
            &app.graph_collapsed,
            app.graph_grouping,
            app.graph_viewport,
        );
        assert_eq!(g_cycle.nodes.len(), 1 + 2);

        // 4. Filtering and compaction through App:
        app.set_graph_filter(Some("cy1".into()));
        term.draw(|f| app.draw(f)).unwrap();
        let g_filtered = Graph::new_with_viewport(
            &app.view,
            &app.graph_scope,
            &app.graph_collapsed,
            app.graph_grouping,
            app.graph_viewport,
        );
        let cy1_w = g_filtered.node("worker:cy1").unwrap();
        assert!(cy1_w.visible);
        assert!(cy1_w.x >= 3, "Filtered cy1 compacted to column 0");
        assert_eq!(
            cy1_w.y, 0,
            "Filtered cy1 compacted to row 0, inside its frame"
        );

        // 5. Collapsing:
        app.set_graph_filter(None);
        app.graph_collapsed.insert("cy1".into());
        term.draw(|f| app.draw(f)).unwrap();
        let g_collapsed = Graph::new_with_viewport(
            &app.view,
            &app.graph_scope,
            &app.graph_collapsed,
            app.graph_grouping,
            app.graph_viewport,
        );
        assert!(g_collapsed.node("worker:cy1").unwrap().collapsed);
        assert!(
            g_collapsed.node("reviewer:cy1").unwrap().visible,
            "Collapsed task remains addressable by either role"
        );

        // 6. Stability on selection and activity updates:
        let initial_coords: Vec<_> = g_collapsed
            .nodes
            .iter()
            .map(|n| (n.key.clone(), n.x, n.y))
            .collect();
        app.selected = "worker:cy2".into();
        app.view.activity = Some("Work in progress".into());
        term.draw(|f| app.draw(f)).unwrap();
        let after_coords: Vec<_> = Graph::new_with_viewport(
            &app.view,
            &app.graph_scope,
            &app.graph_collapsed,
            app.graph_grouping,
            app.graph_viewport,
        )
        .nodes
        .iter()
        .map(|n| (n.key.clone(), n.x, n.y))
        .collect();
        assert_eq!(
            initial_coords, after_coords,
            "Selection/activity must not displace nodes in {term_name}"
        );
    }
}

#[test]
fn task_events_attach_feedback_only_for_their_round_and_recovery_clears_it() {
    use antislop::lean::tui::view::View;
    let mut view = View::default();
    let ev = |seq: u64, kind: &str, payload: Value| json!({"seq": seq, "kind": kind, "payload": payload});
    view.apply(&ev(
        1,
        "plan_proposed",
        json!({"plan": "p1", "tasks": [{"change_kind":"none","id": "t1", "title": "Store"}]}),
    ));
    // A round announced without feedback shows no effect and no counters.
    view.apply(&ev(
        2,
        "task",
        json!({"id": "t1", "task": "u1", "status": "working", "round": 1}),
    ));
    assert!(view.tasks[0].effect.is_none());
    assert!(view.tasks[0].obligations.is_none());
    assert!(view.tasks[0].integration.is_none());
    // Feedback stamped for another round is stale and must not attach.
    view.apply(&ev(
        3,
        "task",
        json!({"id": "t1", "task": "u1", "status": "reviewing", "round": 1,
               "feedback": {"round": 0, "effect": "x", "coverage": {"total": 1},
                            "integration": {"outcome": "committed"}}}),
    ));
    assert!(view.tasks[0].effect.is_none());
    assert!(view.tasks[0].integration.is_none());
    // Feedback for the announced round attaches.
    view.apply(&ev(
        4,
        "task",
        json!({"id": "t1", "task": "u1", "status": "approved", "round": 1,
               "feedback": {"round": 1, "effect": "2 files changed",
                            "coverage": {"total": 3, "ok": 3, "missing": 0},
                            "integration": {"outcome": "applied",
                                            "detail": "applied to the working tree"}}}),
    ));
    assert_eq!(view.tasks[0].effect.as_deref(), Some("2 files changed"));
    assert_eq!(view.tasks[0].obligations.as_ref().unwrap()["total"], 3);
    assert_eq!(
        view.tasks[0].integration.as_ref().unwrap()["outcome"],
        "applied"
    );
    // A new round without feedback clears what the old one showed.
    view.apply(&ev(
        5,
        "task",
        json!({"id": "t1", "task": "u1", "status": "working", "round": 2, "feedback": null}),
    ));
    assert!(view.tasks[0].effect.is_none());
    assert!(view.tasks[0].obligations.is_none());
    assert!(view.tasks[0].integration.is_none());
    // The integration event writes the raw reason and detail onto the row.
    view.apply(&ev(
        6,
        "integration",
        json!({"change_kind":"none","id": "t1", "title": "Store", "status": "needs_user",
               "detail": "conflicts with the current branch in src/a.rs"}),
    ));
    assert_eq!(
        view.tasks[0].reason.as_deref(),
        Some("conflicts with the current branch in src/a.rs")
    );
    assert_eq!(
        view.tasks[0].integration.as_ref().unwrap()["source"],
        "integration"
    );
    // task_recovery is keyed by the task's database id.
    view.apply(&ev(
        7,
        "task_recovery",
        json!({"task": "u1", "action": "retry_with_guidance", "status": "queued",
               "detail": "retrying task with guidance"}),
    ));
    assert_eq!(view.tasks[0].status, "queued");
    assert!(view.tasks[0].integration.is_none());
    view.apply(&ev(
        8,
        "task_recovery",
        json!({"task": "u1", "action": "keep_on_branch", "status": "approved",
               "branch": "antislop/u1", "detail": "change preserved on branch antislop/u1"}),
    ));
    assert_eq!(
        view.tasks[0].integration.as_ref().unwrap()["outcome"],
        "left_on_branch"
    );
    assert_eq!(
        view.tasks[0].integration.as_ref().unwrap()["branch"],
        "antislop/u1"
    );
}

#[test]
fn rich_cards_show_round_cause_effect_coverage_and_integration_within_budget() {
    use antislop::lean::tui::{
        Details,
        graph::{Canvas, Graph, HEIGHT, Relations, WIDTH},
        view::{Agent, View},
    };
    let mut view = View::default();
    let ev = |seq: u64, kind: &str, payload: Value| json!({"seq": seq, "kind": kind, "payload": payload});
    view.apply(&ev(
        1,
        "plan_proposed",
        json!({"plan": "p1", "tasks": [
            {"change_kind":"none","id": "t1", "title": "Store", "summary": "Fix the storage path.",
             "reviewer": {"summary": "Check the storage path."}},
            {"change_kind":"none","id": "t2", "title": "API", "depends_on": ["t1"]}
        ]}),
    ));
    let card = |view: &View, key: &str| -> (String, u16) {
        let graph = open_cards(view, Default::default());
        let node = graph.node(key).expect("node");
        let height = node.height;
        let mut canvas = Canvas::new_window(node.x, node.y, WIDTH, height);
        graph.render(view, &mut canvas, Relations::all(), key);
        (canvas.lines().join("\n"), height)
    };
    // Before any round starts, no card claims one.
    let (text, _) = card(&view, "worker:t1");
    assert!(text.contains("Store"), "{text}");
    assert!(
        !text.contains(" r1"),
        "no quiet r1 before the first round: {text}"
    );
    assert!(
        !text.contains("effect"),
        "no effect line before a round: {text}"
    );
    // Worker working round 1: both roles show the round.
    view.apply(&ev(
        2,
        "task",
        json!({"id": "t1", "task": "u1", "status": "working", "round": 1, "feedback": null}),
    ));
    view.agents.insert(
        "worker:t1".into(),
        Agent {
            running: true,
            provider: "codex".into(),
            activity: "cargo check".into(),
            ..Agent::default()
        },
    );
    let (text, _) = card(&view, "worker:t1");
    assert!(text.contains("cargo check"), "{text}");
    assert_eq!(card(&view, "reviewer:t1").0, text);
    // Reviewer checking: separate activity lines per role.
    view.agents.get_mut("worker:t1").unwrap().running = false;
    view.apply(&ev(
        3,
        "task",
        json!({"id": "t1", "task": "u1", "status": "reviewing", "round": 1, "feedback": null}),
    ));
    view.agents.insert(
        "reviewer:t1".into(),
        Agent {
            running: true,
            provider: "agy".into(),
            activity: "cargo test".into(),
            ..Agent::default()
        },
    );
    let (worker_now, _) = card(&view, "worker:t1");
    assert!(worker_now.contains("cargo test"), "{worker_now}");
    assert_eq!(card(&view, "reviewer:t1").0, worker_now);
    view.agents.get_mut("reviewer:t1").unwrap().running = false;
    // Approved with feedback: effect on the worker card, coverage and the
    // one landing label on the bottom line; details keep the same words.
    view.apply(&ev(
        4,
        "task",
        json!({"id": "t1", "task": "u1", "status": "approved", "round": 1,
               "feedback": {"round": 1,
                            "effect": "2 files changed — src/a.rs",
                            "coverage": {"total": 3, "ok": 2, "issue": 0, "blocked": 0,
                                         "na": 0, "missing": 1, "unknown": []},
                            "integration": {"outcome": "committed",
                                            "detail": "committed as 1234abc"}}}),
    ));
    let (worker, worker_h) = card(&view, "worker:t1");
    assert!(worker.contains("done"), "{worker}");
    assert!(worker_h <= HEIGHT);
    assert_eq!(card(&view, "reviewer:t1").0, worker);
    for (_, _, path) in Graph::new(&view).edge_routes(Relations::all()) {
        for node in Graph::new(&view).nodes.iter().filter(|n| n.visible) {
            assert!(!antislop::lean::tui::graph::Graph::route_intersects_card(
                &path, node
            ));
        }
    }
    let mut details = Details::new("worker:t1".into());
    details.show_info = true;
    let full: String = details
        .lines(&view)
        .into_iter()
        .map(|(_, text)| text)
        .collect::<Vec<_>>()
        .join("\n");
    assert!(full.contains("round r1"), "{full}");
    assert!(
        full.contains("Integration: committed · committed as 1234abc"),
        "details repeat the card's reading: {full}"
    );
    assert!(full.contains("Obligations: 2 of 3 accounted"), "{full}");
    assert!(
        full.contains("done: committed"),
        "details state the next step honestly: {full}"
    );
    // A queued task whose dependency failed says which one it waits for,
    // and never guesses a limit or a write conflict.
    view.apply(&ev(
        5,
        "task",
        json!({"id": "t1", "task": "u1", "status": "failed", "round": 1, "feedback": null,
               "reason": "the reviewer repeated itself"}),
    ));
    view.apply(&ev(
        6,
        "task",
        json!({"id": "t2", "task": "u2", "status": "queued", "round": 0, "feedback": null}),
    ));
    let (api, _) = card(&view, "worker:t2");
    assert!(api.contains("API"), "{api}");
    assert!(!api.contains("limit") && !api.contains("conflict"), "{api}");
    let mut queued_details = Details::new("worker:t2".into());
    queued_details.show_info = true;
    let queued_full: String = queued_details
        .lines(&view)
        .into_iter()
        .map(|(_, text)| text)
        .collect::<Vec<_>>()
        .join("\n");
    assert!(
        queued_full.contains("next: waits for Store"),
        "details name the concrete dependency: {queued_full}"
    );
    let (failed, _) = card(&view, "worker:t1");
    assert!(
        failed.contains("failed") && failed.contains("the reviewer repeated"),
        "state alone, cause on its own line: {failed}"
    );
    let mut failed_details = Details::new("worker:t1".into());
    failed_details.show_info = true;
    let cause: String = failed_details
        .lines(&view)
        .into_iter()
        .map(|(_, text)| text)
        .collect::<Vec<_>>()
        .join("\n");
    assert!(
        cause.contains("the reviewer repeated itself"),
        "details keep the whole cause: {cause}"
    );
    // A failed task with no reported cause says so instead of inventing one.
    view.apply(&ev(
        7,
        "task",
        json!({"id": "t2", "task": "u2", "status": "failed", "round": 1, "feedback": null}),
    ));
    let (quiet, _) = card(&view, "worker:t2");
    assert!(
        quiet.contains("failed") && quiet.contains("cause not reported"),
        "an unexplained stop says so on its own line: {quiet}"
    );
    let mut quiet_details = Details::new("worker:t2".into());
    quiet_details.show_info = true;
    let quiet_full: String = quiet_details
        .lines(&view)
        .into_iter()
        .map(|(_, text)| text)
        .collect::<Vec<_>>()
        .join("\n");
    assert!(
        quiet_full.contains("Reason: cause not reported"),
        "an unexplained stop says so: {quiet_full}"
    );
}

#[test]
fn card_height_tracks_visible_content_and_retry_removes_old_feedback() {
    use antislop::lean::tui::{
        graph::{Canvas, Graph, HEIGHT, Relations},
        view::{Agent, View},
    };
    let ev =
        |seq: u64, kind: &str, payload: Value| json!({"seq":seq,"kind":kind,"payload":payload});
    let mut view = View::default();
    view.apply(&ev(1,"plan_proposed",json!({"plan":"p1","tasks":[
        {"change_kind":"none","id":"t1","title":"Store","summary":"Fix storage.","reviewer":{"summary":"Check storage."}},
        {"change_kind":"none","id":"t2","title":"API","depends_on":["t1"],"summary":"Long café 👩‍💻 description. ".repeat(30)}
    ]})));
    let height = |view: &View| Graph::new(view).node("worker:t1").unwrap().height;
    let short = height(&view);
    assert_eq!(short, 8);
    view.apply(&ev(
        2,
        "task",
        json!({"id":"t1","task":"u1","status":"working","round":1,"feedback":null}),
    ));
    view.agents.insert(
        "worker:t1".into(),
        Agent {
            running: true,
            activity: "cargo check".into(),
            ..Default::default()
        },
    );
    assert_eq!(height(&view), short);
    view.apply(&ev(3,"task",json!({"id":"t1","task":"u1","status":"failed","round":1,
        "feedback":{"round":1,"effect":"Updated storage.","coverage":{"total":2,"ok":1,"issue":1}}})));
    view.apply(&ev(
        4,
        "task_recovery",
        json!({"task":"u1","action":"unblock","status":"queued","detail":"retry"}),
    ));
    assert!(view.tasks[0].effect.is_none());
    view.apply(&ev(
        5,
        "task",
        json!({"id":"t1","task":"u1","status":"working","round":2,
        "feedback":{"round":1,"effect":"stale effect"}}),
    ));
    assert!(view.tasks[0].effect.is_none());
    let graph = Graph::new(&view);
    assert_eq!(graph.node("worker:t2").unwrap().height, short);
    for node in graph.nodes.iter().filter(|node| node.visible) {
        assert!(node.height <= HEIGHT);
        let mut canvas = Canvas::new_window(node.x, node.y, node.width, node.height);
        graph.render(&view, &mut canvas, Relations::all(), &node.key);
        let rendered = canvas.lines().join("\n");
        assert!(!rendered.contains("stale effect"));
        assert_eq!(canvas.lines().len(), usize::from(node.height));
    }
    for (_, _, path) in graph.edge_routes(Relations::all()) {
        assert!(
            graph
                .nodes
                .iter()
                .filter(|node| node.visible)
                .all(|node| !Graph::route_intersects_card(&path, node))
        );
    }
}

#[test]
fn details_fetch_is_guarded_by_task_plan_round_and_refetches_once_per_new_round() {
    use antislop::lean::tui::Update;
    let mut app = App::test_app();
    app.apply_update(Update::Events {
        conversation: app.conversation_key("test-conv"),
        generation: 1,
        events: vec![json!({"seq": 1, "kind": "plan_proposed", "payload": {
            "plan": "p1", "tasks": [{"change_kind":"none","id": "t1", "title": "Store"}]}})],
        idle: true,
        observer: false,
    });
    app.apply_update(Update::Events {
        conversation: app.conversation_key("test-conv"),
        generation: 1,
        events: vec![json!({"seq": 3, "kind": "task", "payload": {
            "id": "t1", "task": "u1", "status": "working", "round": 1}})],
        idle: false,
        observer: false,
    });
    // Manual plans now open for review; dismiss that input owner before
    // exercising Workbench keys and the task-fetch lifecycle.
    assert!(app.plan_view.is_some());
    app.key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
    assert!(app.plan_view.is_none());
    app.open_details("reviewer:t1".into());
    let issued = app.task_request_id;
    assert_eq!(app.details.as_ref().unwrap().fetched_round, Some(1));
    // A late reply for the previous round is dropped, not shown.
    app.apply_update(Update::Task {
        documents: Default::default(),
        conversation: app.conversation_key("test-conv"),
        plan: Some("p1".into()),
        generation: 1,
        request_id: issued,
        key: "reviewer:t1".into(),
        round: 0,
        task: json!({"id": "t1", "report": "old round"}),
    });
    assert!(app.details.as_ref().unwrap().task.is_none());
    // The reply for the round the fetch was issued for is taken.
    app.apply_update(Update::Task {
        documents: Default::default(),
        conversation: app.conversation_key("test-conv"),
        plan: Some("p1".into()),
        generation: 1,
        request_id: issued,
        key: "reviewer:t1".into(),
        round: 1,
        task: json!({"id": "t1", "report": "round one"}),
    });
    assert_eq!(
        app.details.as_ref().unwrap().task.as_ref().unwrap()["report"],
        "round one"
    );
    // When the round moves, the open details refetch once — on the event,
    // never per frame.
    app.apply_update(Update::Events {
        conversation: app.conversation_key("test-conv"),
        generation: 1,
        events: vec![json!({"seq": 3, "kind": "task", "payload": {
            "id": "t1", "task": "u1", "status": "working", "round": 2}})],
        idle: false,
        observer: false,
    });
    assert_eq!(app.task_request_id, issued + 1);
    assert_eq!(app.details.as_ref().unwrap().fetched_round, Some(2));
    let mut terminal = Terminal::new(TestBackend::new(100, 30)).unwrap();
    terminal.draw(|f| app.draw(f)).unwrap();
    terminal.draw(|f| app.draw(f)).unwrap();
    assert_eq!(
        app.task_request_id,
        issued + 1,
        "redraws issue no further fetches"
    );
    // The new round's record is accepted and the old one can no longer land.
    app.apply_update(Update::Task {
        documents: Default::default(),
        conversation: app.conversation_key("test-conv"),
        plan: Some("p1".into()),
        generation: 1,
        request_id: issued + 1,
        key: "reviewer:t1".into(),
        round: 1,
        task: json!({"id": "t1", "report": "stale again"}),
    });
    assert_eq!(
        app.details.as_ref().unwrap().task.as_ref().unwrap()["report"],
        "round one",
        "a round-1 reply cannot overwrite round-2 details"
    );
    app.apply_update(Update::Task {
        documents: Default::default(),
        conversation: app.conversation_key("test-conv"),
        plan: Some("p1".into()),
        generation: 1,
        request_id: issued + 1,
        key: "reviewer:t1".into(),
        round: 2,
        task: json!({"id": "t1", "report": "round two"}),
    });
    assert_eq!(
        app.details.as_ref().unwrap().task.as_ref().unwrap()["report"],
        "round two"
    );
    select_workbench_tab(&mut app, antislop::lean::tui::WorkbenchTab::Summary);
    let issued = app.task_request_id;
    let conv_key = app.conversation_key("test-conv");
    let check = |id: &str, task: &str, seq| Update::Events {
        conversation: conv_key.clone(),
        generation: 1,
        events: vec![json!({"seq": seq, "kind": "check", "payload": {
            "id": id, "task": task, "round": 2, "check": "V01", "state": "settled"}})],
        idle: false,
        observer: false,
    };
    app.apply_update(check("another-task", "u2", 5));
    assert_eq!(
        app.task_request_id, issued,
        "unrelated Checks do not refetch"
    );
    app.apply_update(check("t1", "u1", 6));
    assert_eq!(app.task_request_id, issued + 1, "own Checks refetch once");
    terminal.draw(|f| app.draw(f)).unwrap();
    assert_eq!(
        app.task_request_id,
        issued + 1,
        "redraw does not refetch Checks"
    );
}

#[test]
fn every_reported_landing_earns_its_real_label_on_the_card() {
    use antislop::lean::tasks::Outcome;
    use antislop::lean::tui::{Details, view::View};
    let mut view = View::default();
    view.apply(&json!({"seq": 1, "kind": "plan_proposed", "payload": {
        "plan": "p1", "tasks": [{"change_kind":"none","id": "t1", "title": "Store"}]}}));
    // The daemon stamps these names through `Outcome::name`; the card must
    // read every one of them back as its own label — never `not reported`.
    for (outcome, label) in [
        (Outcome::Committed, "committed"),
        (Outcome::Applied, "applied uncommitted"),
        (Outcome::LeftOnBranch, "on branch"),
        (Outcome::NoChanges, "no changes"),
        (Outcome::Conflict, "conflict"),
        (Outcome::UserEdits, "user edits"),
        (Outcome::NotApplicable, "read-only none"),
        (Outcome::Cancelled, "cancelled"),
    ] {
        let name = serde_json::to_value(outcome).unwrap();
        view.apply(&json!({"seq": 2, "kind": "task", "payload": {
            "id": "t1", "task": "u1", "status": "approved", "round": 1,
            "feedback": {"round": 1, "effect": "1 file changed — src/a.rs",
                         "integration": {"outcome": name, "detail": "kept whole"}}}}));
        assert_eq!(view.tasks[0].integration.as_ref().unwrap()["outcome"], name);
        let mut details = Details::new("worker:t1".into());
        details.show_info = true;
        let text = details
            .lines(&view)
            .into_iter()
            .map(|(_, text)| text)
            .collect::<Vec<_>>()
            .join(" ");
        assert!(
            text.contains(label),
            "{name} must read `{label}`, got: {text}"
        );
    }
}

#[test]
fn an_unblock_announcement_invalidates_the_card_like_a_retry() {
    use antislop::lean::tui::view::View;
    let mut view = View::default();
    view.apply(&json!({"seq": 1, "kind": "plan_proposed", "payload": {
        "plan": "p1", "tasks": [{"change_kind":"none","id": "t1", "title": "Store"}]}}));
    view.apply(&json!({"seq": 2, "kind": "task", "payload": {
        "id": "t1", "task": "u1", "status": "needs_user", "round": 1,
        "feedback": {"round": 1, "effect": "2 files changed",
                     "coverage": {"total": 3, "ok": 2, "missing": 1},
                     "integration": {"outcome": "conflict", "detail": "in src/a.rs"}}}}));
    assert!(view.tasks[0].effect.is_some() && view.tasks[0].integration.is_some());
    // The unblock key's own announcement starts the work over, so the
    // blocked round's card data is no longer shown.
    view.apply(&json!({"seq": 3, "kind": "task_recovery", "payload": {
        "task": "u1", "action": "unblock", "status": "queued",
        "detail": "unblocked and queued again"}}));
    assert_eq!(view.tasks[0].status, "queued");
    assert!(view.tasks[0].effect.is_none());
    assert!(view.tasks[0].obligations.is_none());
    assert!(view.tasks[0].integration.is_none());
}

#[test]
fn sent_history_survives_restart_and_recall_restores_the_draft() {
    let state = test_tempdir();
    let first = "first message";
    let last = "abąćęł 👩‍💻\ne\u{301} second line";
    {
        let mut app = App::test_app();
        app.key(KeyEvent::new(KeyCode::Char('i'), KeyModifiers::NONE));
        app.load_history(state.path());
        app.record_history(first);
        app.input = InputBuffer::with_text(last);
        app.submit();
        assert!(app.input.text.is_empty());
    }
    let mut app = App::test_app();
    app.key(KeyEvent::new(KeyCode::Char('i'), KeyModifiers::NONE));
    app.load_history(state.path());
    assert_eq!(app.history, [first, last]);
    app.record_history(last); // Consecutive duplicates stay suppressed after restart.
    app.input = InputBuffer::with_text("my draft 👩‍💻");
    let draft = app.input.clone();
    app.key(KeyEvent::new(KeyCode::Up, KeyModifiers::NONE));
    assert_eq!(app.input.text, last);
    app.key(KeyEvent::new(KeyCode::Down, KeyModifiers::NONE));
    assert_eq!(app.input, draft);
    drop(app);
    let mut reopened = App::test_app();
    reopened.load_history(state.path());
    assert_eq!(reopened.history, [first, last]);
}

#[test]
fn separate_frontends_append_history_without_losing_each_others_messages() {
    let state = test_tempdir();
    let mut first = App::test_app();
    let mut second = App::test_app();
    first.load_history(state.path());
    second.load_history(state.path());
    first.record_history("first window");
    second.record_history("second window");
    first.record_history("first window again");
    let mut reopened = App::test_app();
    reopened.load_history(state.path());
    assert_eq!(
        reopened.history,
        ["first window", "second window", "first window again"]
    );
}

#[test]
fn project_switches_use_each_daemons_history_directory() {
    use antislop::lean::tui::workspace::ProjectConn;
    let first = test_tempdir();
    let second = test_tempdir();
    let mut app = App::test_app();
    app.projects = vec![
        ProjectConn::new(first.path().into(), Client::at(first.path())),
        ProjectConn::new(second.path().into(), Client::at(second.path())),
    ];
    app.load_history(first.path());
    app.open("first-conversation".into());
    app.input = InputBuffer::with_text("draft in project A 👩‍💻");
    app.selected = "worker:a".into();
    app.scroll = 7;
    app.record_history("first project");
    app.switch_project(1, Some("second-conversation".into()));
    assert!(app.history.is_empty());
    assert!(app.input.is_empty());
    app.input = InputBuffer::with_text("draft in project B");
    app.selected = "worker:b".into();
    app.scroll = 3;
    app.record_history("second project");
    app.switch_project(0, Some("first-conversation".into()));
    assert_eq!(app.history, ["first project"]);
    assert_eq!(app.input.text, "draft in project A 👩‍💻");
    assert_eq!(app.selected, "worker:a");
    assert_eq!(app.scroll, 7);
    app.switch_project(1, Some("second-conversation".into()));
    assert_eq!(app.history, ["second project"]);
    assert_eq!(app.input.text, "draft in project B");
    assert_eq!(app.selected, "worker:b");
    assert_eq!(app.scroll, 3);
}

#[test]
fn history_storage_errors_keep_the_input_and_report_the_raw_reason() {
    let state = test_tempdir();
    let mut app = App::test_app();
    app.load_history(state.path());
    let connection = rusqlite::Connection::open(state.path().join("input-history.db")).unwrap();
    connection.execute_batch("BEGIN EXCLUSIVE").unwrap();
    app.input = InputBuffer::with_text("keep this draft");
    let draft = app.input.clone();
    app.record_history("a message");
    assert_eq!(app.history, ["a message"]);
    assert_eq!(app.input, draft);
    let notice = app.notice.as_deref().unwrap();
    assert!(notice.contains("Cannot save input history"), "{notice}");
    assert!(notice.contains("database is locked"), "{notice}");
    connection.execute_batch("ROLLBACK").unwrap();
    // A subsequent submission retries storage normally.
    app.record_history("next message");
    let mut reopened = App::test_app();
    reopened.load_history(state.path());
    assert_eq!(reopened.history, ["next message"]);
}

#[test]
fn configuration_modal_preserves_chat_and_failed_draft_and_handles_tiny_terminals() {
    use antislop::lean::tui::config::ConfigEditor;
    let mut app = App::test_app();
    app.input = InputBuffer::with_text("unsent chat 👩‍💻");
    app.config_editor = Some(
        ConfigEditor::new(
            include_str!("../examples/antislop.toml"),
            "/project/antislop.toml".into(),
        )
        .unwrap(),
    );
    let selected = app.config_editor.as_ref().unwrap().selected;
    app.paste("e\u{301}👩‍💻");
    let draft = app.config_editor.as_ref().unwrap().fields[selected]
        .input
        .text
        .clone();
    app.apply_update(Update::Config {
        project: app.client.state_dir().to_string_lossy().into_owned(),
        save: true,
        reply: Err("daemon disconnected".into()),
    });
    assert_eq!(
        app.config_editor.as_ref().unwrap().fields[selected]
            .input
            .text,
        draft
    );
    assert_eq!(
        app.config_editor.as_ref().unwrap().status,
        "daemon disconnected"
    );
    app.key(KeyEvent::new(KeyCode::Backspace, KeyModifiers::NONE));
    assert!(
        !app.config_editor.as_ref().unwrap().fields[selected]
            .input
            .text
            .ends_with('💻')
    );
    assert_eq!(app.input.text, "unsent chat 👩‍💻");
    for (width, height) in [(1, 1), (11, 4), (12, 5), (80, 24)] {
        let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
        terminal.draw(|frame| app.draw(frame)).unwrap();
    }
    app.key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
    assert!(!app.config_editor.as_ref().unwrap().visible);
    app.run_workflow(antislop::lean::tui::Command::Config);
    assert!(app.config_editor.as_ref().unwrap().visible);
}

#[test]
fn configuration_shortcut_is_removed_from_palette_and_profile_actions_work() {
    use antislop::lean::tui::config::ConfigEditor;
    let picker = Picker::new(Kind::Commands);
    assert!(
        picker
            .items(&Default::default())
            .iter()
            .all(|(label, _)| !label.contains("configuration live"))
    );
    let mut editor = ConfigEditor::new(
        include_str!("../examples/antislop.toml"),
        "antislop.toml".into(),
    )
    .unwrap();
    let count = editor.fields.len();
    editor.key(KeyEvent::new(KeyCode::Char('n'), KeyModifiers::CONTROL));
    assert!(editor.fields.len() > count);
    assert!(editor.source().is_some());
    editor.key(KeyEvent::new(KeyCode::Char('d'), KeyModifiers::CONTROL));
    assert_eq!(editor.fields.len(), count);
}

#[test]
fn checks_refetch_after_verdict_without_waiting_for_a_new_task_round() {
    let mut app = App::test_app();
    app.apply_update(Update::Events {
        conversation: app.conversation_key("test-conv"), generation: 1,
        events: vec![json!({"seq":1,"kind":"plan_proposed","payload":{"plan":"p1","tasks":[{"change_kind":"none","id":"t1","title":"Task"}]}}), json!({"seq":2,"kind":"task","payload":{"id":"t1","task":"u1","status":"working","round":1}})],
        idle: false,
        observer: false,
    });
    app.open_details("reviewer:t1".into());
    select_workbench_tab(&mut app, antislop::lean::tui::WorkbenchTab::Summary);
    let request = app.task_request_id;
    app.apply_update(Update::Task {
        documents: Default::default(),
        conversation: app.conversation_key("test-conv"),
        plan: Some("p1".into()),
        generation: 1,
        request_id: request,
        key: "reviewer:t1".into(),
        round: 1,
        task: json!({"id":"u1","round":1,"checks":[]}),
    });
    app.apply_update(Update::Events {
        conversation: app.conversation_key("test-conv"),
        generation: 1,
        events: vec![
            json!({"seq":3,"kind":"check","payload":{"task":"u1","round":1,"approved":true}}),
        ],
        idle: false,
        observer: false,
    });
    assert_eq!(app.task_request_id, request + 1);
    assert_eq!(
        app.details.as_ref().unwrap().fetched_checks,
        app.view.check_events
    );
    app.apply_update(Update::Events {
        conversation: app.conversation_key("test-conv"),
        generation: 1,
        events: vec![],
        idle: false,
        observer: false,
    });
    assert_eq!(app.task_request_id, request + 1);
}

#[test]
fn configuration_save_shortcut_keeps_draft_after_transport_failure() {
    use antislop::lean::tui::config::ConfigEditor;
    let dir = test_tempdir();
    let source = format!(
        "{}\n[[review_risks.ui_design]]\nid = \"R900\"\nproblem = \"UI problem\"\ndetect = \"UI detection\"\n",
        include_str!("../examples/antislop.toml")
    );
    let (mut app, updates) = App::test_app_with_client(Client::at(dir.path()));
    app.config_editor = Some(ConfigEditor::new(&source, "antislop.toml".into()).unwrap());
    let editor = app.config_editor.as_mut().unwrap();
    let index = editor
        .fields
        .iter()
        .position(|field| field.path == ["policy", "local_commits"])
        .unwrap();
    editor.fields[index].input = InputBuffer::with_text("false");
    let before = editor.inputs();
    let base = editor.base_source.clone();
    app.key(KeyEvent::new(KeyCode::Char('s'), KeyModifiers::CONTROL));
    assert!(app.config_editor.as_ref().unwrap().pending);
    let update = updates.recv_timeout(Duration::from_secs(120)).unwrap();
    assert!(matches!(
        &update,
        Update::Config {
            save: true,
            reply: Err(_),
            ..
        }
    ));
    let expected_error = match &update {
        Update::Config {
            reply: Err(error), ..
        } => error.clone(),
        _ => unreachable!(),
    };
    app.apply_update(update);
    let editor = app.config_editor.as_mut().unwrap();
    assert!(!editor.pending);
    assert!(editor.status.contains(&expected_error));
    assert_eq!(editor.inputs(), before);
    assert_eq!(editor.base_source, base);
    assert!(updates.try_recv().is_err(), "no automatic retry is allowed");
    let preserved = editor.source().unwrap();
    assert!(preserved.contains("R900"));
    assert!(editor.status.contains(&expected_error));
}

#[test]
fn completion_action_keys_send_matching_action_to_the_existing_conversation() {
    let dir = test_tempdir();
    let listener = UnixListener::bind(test_socket(dir.path())).unwrap();
    let (captured, requests) = mpsc::channel();
    let server = thread::spawn(move || {
        for _ in 0..3 {
            let (mut stream, _) = listener.accept().unwrap();
            let mut line = String::new();
            BufReader::new(stream.try_clone().unwrap())
                .read_line(&mut line)
                .unwrap();
            let request: Value = serde_json::from_str::<Value>(&line).unwrap()["request"].clone();
            captured.send(request).unwrap();
            writeln!(
                stream,
                "{}",
                json!({"data":{"status":"succeeded","summary":"Action completed"},"error":null})
            )
            .unwrap();
        }
    });

    let conversation = "existing-session-42";
    let (mut app, updates) = App::test_app_with_client(Client::at(dir.path()));
    app.set_focus(Focus::Chat);
    app.navigation.focus = NavigationFocus::Composer;
    app.conversation = conversation.into();
    // The order the completion card offers, and the key that runs each action.
    let kinds = [
        antislop::lean::daemon::SessionActionKind::ContinueWork,
        antislop::lean::daemon::SessionActionKind::CreatePr,
        antislop::lean::daemon::SessionActionKind::MergeWithMain,
    ];
    let card = |seq| TranscriptCard::Completion {
        sent_at: None,
        seq,
        branch: Some("antislop/session/example".into()),
        summary: "Implemented the completion card".into(),
        actions: kinds
            .into_iter()
            .map(|kind| antislop::lean::tui::view::CompletionActionState { kind, result: None })
            .collect(),
        selected: 0,
        latest_result: None,
    };
    for (index, kind) in kinds.into_iter().enumerate() {
        // Each key answers the session's live completion card, and continuing
        // the session withdraws the card it was sent on, so every key runs
        // against a session that has just completed.
        app.view.cards.push(card(index as u64 + 3));
        for _ in 0..index {
            app.key(KeyEvent::new(KeyCode::Down, KeyModifiers::NONE));
        }
        // The queue head owns the arrows of an empty draft, so they raise the action shown at that
        // position instead of posting it: the raise is visible on the card, and
        // nothing has been asked of the daemon until the confirm.
        let raised = app
            .view
            .cards
            .iter()
            .rev()
            .find_map(|card| match card {
                TranscriptCard::Completion { selected, .. } => Some(*selected),
                _ => None,
            })
            .unwrap();
        assert_eq!(raised, index, "the arrows did not raise the action");
        assert!(
            matches!(requests.try_recv(), Err(mpsc::TryRecvError::Empty)),
            "a raise sent a request the user had not confirmed"
        );
        assert!(app.key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE)));
        assert_eq!(
            requests.recv_timeout(Duration::from_secs(120)).unwrap(),
            json!({
                "op":"session_action",
                "conversation":conversation,
                "action":match kind {
                    antislop::lean::daemon::SessionActionKind::CreatePr => "create_pr",
                    antislop::lean::daemon::SessionActionKind::MergeWithMain => "merge_with_main",
                    antislop::lean::daemon::SessionActionKind::ContinueWork => "continue_work",
                }
            }),
            "key {} runs the action offered at that position",
            index + 1
        );
        let update = updates.recv_timeout(Duration::from_secs(120)).unwrap();
        assert!(matches!(
            update,
            Update::SessionAction {
                conversation: ref updated_conversation,
                action: updated_action,
                result: antislop::lean::daemon::SessionActionResult::Succeeded { .. },
                ..
            } if updated_conversation.conversation == conversation && updated_action == kind
        ));
        app.apply_update(update);
    }
    server.join().unwrap();
}

#[test]
fn configuration_load_and_save_use_live_daemon_requests() {
    let dir = test_tempdir();
    let listener = UnixListener::bind(test_socket(dir.path())).unwrap();
    let (captured, requests) = mpsc::channel();
    let server = thread::spawn(move || {
        for save in [false, false, true] {
            let (mut stream, _) = listener.accept().unwrap();
            let mut line = String::new();
            BufReader::new(stream.try_clone().unwrap())
                .read_line(&mut line)
                .unwrap();
            let request: Value = serde_json::from_str::<Value>(&line).unwrap()["request"].clone();
            captured.send(request.clone()).unwrap();
            let source = if save {
                request["toml"].as_str().unwrap()
            } else {
                include_str!("../examples/antislop.toml")
            };
            let response = json!({"data":{"toml":source,"path":"/project/antislop.toml","status":"applied","warnings":[]},"error":null});
            writeln!(stream, "{response}").unwrap();
        }
    });
    let (mut app, updates) = App::test_app_with_client(Client::at(dir.path()));
    app.input = InputBuffer::with_text("chat draft");
    app.run_workflow(antislop::lean::tui::Command::Config);
    assert_eq!(
        requests.recv_timeout(Duration::from_secs(120)).unwrap()["op"],
        "get_config"
    );
    app.apply_update(updates.recv_timeout(Duration::from_secs(120)).unwrap());
    let editor = app.config_editor.as_mut().unwrap();
    let parallel = editor
        .fields
        .iter_mut()
        .find(|f| f.path == ["policy", "local_commits"])
        .unwrap();
    parallel.input = InputBuffer::with_text("false");
    app.key(KeyEvent::new(KeyCode::Char('s'), KeyModifiers::CONTROL));
    assert_eq!(
        requests.recv_timeout(Duration::from_secs(120)).unwrap()["op"],
        "get_config"
    );
    let saved = requests.recv_timeout(Duration::from_secs(120)).unwrap();
    assert_eq!(saved["op"], "set_config");
    assert!(
        !antislop::config::Config::from_toml(saved["toml"].as_str().unwrap())
            .unwrap()
            .policy
            .local_commits
    );
    app.apply_update(updates.recv_timeout(Duration::from_secs(120)).unwrap());
    assert_eq!(
        app.config_editor.as_ref().unwrap().status,
        "Saved and applied live."
    );
    assert_eq!(app.input.text, "chat draft");
    server.join().unwrap();
}

mod config_editor_acceptance {
    use super::*;
    use antislop::{config::Config, lean::tui::config::ConfigEditor};
    use std::{
        collections::BTreeSet,
        path::Path,
        process::{Command, Stdio},
        time::Instant,
    };

    const SOURCE: &str = include_str!("../examples/antislop.toml");

    struct Daemon {
        child: common::ChildGuard,
        client: Client,
    }
    impl Daemon {
        fn start(project: &Path, config: &Path, state: &Path, registry: &Path) -> Self {
            test_socket(state);
            antislop::lean::daemon::private_directory(state).unwrap();
            let child = Command::new(env!("CARGO_BIN_EXE_antislop"))
                .args(["__core"])
                .arg(project)
                .arg(config)
                .arg(state)
                .env("ANTISLOP_CONFIG_DIR", registry)
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::inherit())
                .spawn()
                .map(common::ChildGuard::new)
                .unwrap();
            let daemon = Self {
                child,
                client: Client::at(state),
            };
            wait(|| {
                daemon
                    .client
                    .call(&Request::Control(
                        antislop::lean::daemon::ControlRequest::Identity,
                    ))
                    .is_ok()
            });
            daemon
        }
    }
    impl Drop for Daemon {
        fn drop(&mut self) {
            common::stop_daemon(&self.client);
            self.child.stop();
        }
    }
    fn wait(mut done: impl FnMut() -> bool) {
        let deadline = Instant::now() + Duration::from_secs(120);
        while !done() {
            assert!(Instant::now() < deadline, "timed out");
            thread::sleep(Duration::from_millis(10));
        }
    }
    fn pump(app: &mut App, updates: &UpdateReceiver) {
        app.apply_update(updates.recv_timeout(Duration::from_secs(120)).unwrap());
    }
    fn edit(editor: &mut ConfigEditor, index: usize, text: &str, cycle: bool) {
        editor.selected = index;
        if cycle {
            for _ in 0..6 {
                if editor.fields[index].input.text == text {
                    return;
                }
                editor.key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
            }
            panic!(
                "could not cycle {} to {text}",
                editor.fields[index].path.join(".")
            );
        }
        editor.key(KeyEvent::new(KeyCode::Home, KeyModifiers::NONE));
        while !editor.fields[index].input.is_empty() {
            editor.key(KeyEvent::new(KeyCode::Delete, KeyModifiers::NONE));
        }
        for ch in text.chars() {
            editor.key(KeyEvent::new(KeyCode::Char(ch), KeyModifiers::NONE));
        }
        assert_eq!(editor.fields[index].input.text, text);
    }

    fn edit_fallback(editor: &mut ConfigEditor, index: usize, wanted: &[String]) {
        let press = |editor: &mut ConfigEditor, code| {
            editor.key(KeyEvent::new(code, KeyModifiers::NONE));
        };
        editor.selected = index;
        let owner = editor.fields[index].path[1].clone();
        let listed: Vec<String> = serde_json::from_str(&editor.fields[index].input.text).unwrap();
        press(editor, KeyCode::Enter);
        for _ in listed {
            press(editor, KeyCode::Delete);
        }
        let mut offered: Vec<String> = editor
            .fields
            .iter()
            .filter(|field| field.path[0] == "profiles" && field.path[2] == "provider")
            .map(|field| field.path[1].clone())
            .filter(|name| *name != owner)
            .collect();
        for name in wanted {
            let position = offered.iter().position(|offer| offer == name).unwrap();
            press(editor, KeyCode::Char('a'));
            for _ in 0..position {
                press(editor, KeyCode::Down);
            }
            press(editor, KeyCode::Enter);
            offered.remove(position);
        }
        press(editor, KeyCode::Enter);
        assert_eq!(
            editor.fields[index].input.text,
            serde_json::to_string(wanted).unwrap()
        );
    }

    /// Explicit struct literals make additions fail compilation, including fields
    /// serde would otherwise omit. Populate optional values before enumerating
    /// serialized leaves independently of the editor's field construction.
    fn serialized_config_field_paths(source: &str) -> BTreeSet<Vec<String>> {
        use antislop::config::{
            CommandLine, OrchestratorConfig, Policy, Profile, ProviderConfig, RoleRouting,
            Verification,
        };
        let config = Config::from_toml(source).unwrap();
        let fixture = Config {
            schema_version: config.schema_version,
            policy: Policy {
                local_commits: config.policy.local_commits,
                single_agent: config.policy.single_agent,
            },
            verification: Verification {
                commands: vec!["schema-probe".into()],
            },
            providers: config
                .providers
                .into_iter()
                .map(|(name, provider)| {
                    (
                        name,
                        ProviderConfig {
                            binary: provider.binary,
                            args: vec!["--schema-probe".into()],
                            command: Some(CommandLine(vec!["schema-probe".into()])),
                        },
                    )
                })
                .collect(),
            profiles: config
                .profiles
                .into_iter()
                .map(|(name, profile)| {
                    (
                        name,
                        Profile {
                            provider: profile.provider,
                            model: Some("schema-probe".into()),
                            effort: profile.effort,
                            binary: Some("schema-probe".into()),
                            args: vec!["--schema-probe".into()],
                            command: Some(CommandLine(vec!["schema-probe".into()])),
                            fallback: vec!["schema-probe".into()],
                        },
                    )
                })
                .collect(),
            orchestrator: OrchestratorConfig {
                profile: config.orchestrator.profile,
            },
            routing: config
                .routing
                .into_iter()
                .map(|(kind, route)| {
                    (
                        kind,
                        RoleRouting {
                            executor: route.executor,
                            reviewer: route.reviewer,
                        },
                    )
                })
                .collect(),
            review_risks: config.review_risks,
            code_size: config.code_size,
        };
        fn leaves(value: &Value, path: Vec<String>, output: &mut BTreeSet<Vec<String>>) {
            if let Some(table) = value.as_object() {
                for (key, value) in table {
                    let mut child = path.clone();
                    child.push(key.clone());
                    leaves(value, child, output);
                }
            } else {
                output.insert(path);
            }
        }
        let mut paths = BTreeSet::new();
        leaves(&serde_json::to_value(fixture).unwrap(), vec![], &mut paths);
        // Schema version is a protocol constant, not a user-editable option.
        assert!(paths.remove(&vec!["schema_version".into()]));
        // Risk checks are edited as TOML, not exposed as generic fields.
        paths.retain(|path| {
            !matches!(
                path.first().map(String::as_str),
                Some("review_risks" | "code_size")
            )
        });
        paths
    }

    #[test]
    fn configuration_unrelated_edit_preserves_review_risks() {
        let source = format!(
            "{SOURCE}\n# Risk catalog stays verbatim.\n[review_risks]\nanalysis = [] # disable analysis\nui_design = []\n\n[code_size]\nmax_nesting = 4 # keep\n\n[[review_risks.implementation]]\nid = \"R900\"\nproblem = \"Custom problem\" # keep problem comment\ndetect = \"Custom detect\"\n"
        );
        let catalog_marker = "# Risk catalog stays verbatim.";
        let original_catalog = source.split(catalog_marker).nth(1).unwrap();
        let mut editor = ConfigEditor::new(&source, "antislop.toml".into()).unwrap();
        assert!(
            editor
                .fields
                .iter()
                .all(|field| field.path.first().map(String::as_str) != Some("review_risks"))
        );
        let local_commits = editor
            .fields
            .iter()
            .position(|field| field.path == ["policy", "local_commits"])
            .unwrap();
        editor.fields[local_commits].input = InputBuffer::with_text("false");
        let model = editor
            .fields
            .iter()
            .position(|field| field.path == ["profiles", "agent", "model"])
            .unwrap();
        editor.fields[model].input = InputBuffer::with_text("edited-model");
        let saved = editor.source().unwrap();
        assert_eq!(
            saved.split(catalog_marker).nth(1).unwrap(),
            original_catalog
        );
        assert!(saved.contains("analysis = [] # disable analysis"));
        assert!(saved.contains("problem = \"Custom problem\" # keep problem comment"));
        let before = Config::from_toml(&source).unwrap();
        let after = Config::from_toml(&saved).unwrap();
        assert_eq!(after.review_risks, before.review_risks);
        assert_eq!(after.code_size.max_nesting, 4);
        assert!(!after.policy.local_commits);
        assert_eq!(
            after.profiles["agent"].model.as_deref(),
            Some("edited-model")
        );
    }

    #[test]
    fn configuration_risk_catalog_survives_invalid_and_stale_drafts() {
        let source = format!(
            "{SOURCE}\n# retained catalog\n[[review_risks.ui_design]]\nid = \"R900\"\nproblem = \"Original problem\"\ndetect = \"Original detection\"\n"
        );
        let mut editor = ConfigEditor::new(&source, "antislop.toml".into()).unwrap();
        let original_source = editor.base_source.clone();
        let original_risks = editor.review_risks.clone();
        let local_commits = editor
            .fields
            .iter()
            .position(|field| field.path == ["policy", "local_commits"])
            .unwrap();
        editor.fields[local_commits].input = InputBuffer::with_text("wrong");
        assert!(editor.source().is_none());
        assert_eq!(editor.base_source, original_source);
        assert_eq!(editor.review_risks, original_risks);
        assert_eq!(editor.fields[local_commits].input.text, "wrong");

        editor.fields[local_commits].input = InputBuffer::with_text("false");
        assert!(editor.source().is_some());
        let fresh_source = source.replace("Original problem", "Fresh problem");
        let fresh = ConfigEditor::new(&fresh_source, "antislop.toml".into()).unwrap();
        editor.refresh(fresh);
        assert!(editor.conflict);
        assert_eq!(editor.base_source, original_source);
        assert_eq!(editor.review_risks, original_risks);
        assert_eq!(editor.fields[local_commits].input.text, "false");
        assert!(editor.source().is_none());
    }

    #[test]
    fn every_config_field_is_edited_and_written_to_the_selected_file() {
        for global_active in [false, true] {
            let dir = test_tempdir();
            let project = dir.path().join("project");
            let registry = dir.path().join("global");
            std::fs::create_dir_all(&project).unwrap();
            std::fs::create_dir_all(&registry).unwrap();
            let local = project.join("antislop.toml");
            let global = registry.join("antislop.toml");
            let source = format!(
                "{SOURCE}\n[profiles.secondary]\nprovider = \"codex\"\neffort = \"medium\"\n[profiles.sink]\nprovider = \"codex\"\neffort = \"medium\"\nfallback = [\"agent\"] # spare quota\n# populated risk catalog\n[review_risks]\nui_design = []\n[[review_risks.analysis]]\nid = \"R900\"\nproblem = \"Configured analysis\"\ndetect = \"Check the configured analysis\"\n"
            );
            std::fs::write(&local, &source).unwrap();
            std::fs::write(&global, &source).unwrap();
            let (target, untouched) = if global_active {
                (&global, &local)
            } else {
                (&local, &global)
            };
            let state = dir.path().join("project/.antislop");
            let daemon = Daemon::start(&project, target, &state, &registry);
            let (mut app, updates) = App::test_app_with_client(daemon.client.clone());
            app.run_workflow(antislop::lean::tui::Command::Config);
            pump(&mut app, &updates);
            let editor = app.config_editor.as_mut().unwrap();
            let expected_paths = serialized_config_field_paths(&source);
            assert_eq!(
                editor
                    .fields
                    .iter()
                    .map(|f| f.path.clone())
                    .collect::<BTreeSet<_>>(),
                expected_paths
            );
            let mut expected_values = vec![];
            for index in 0..editor.fields.len() {
                let field = &editor.fields[index];
                let path = field.path.clone();
                let old = field.input.text.clone();
                let key = path.last().unwrap().as_str();
                let (new, cycle) = match key {
                    "local_commits" | "single_agent" => (json!(old != "true"), true),
                    "provider" => (json!(if old == "codex" { "agy" } else { "codex" }), true),
                    "effort" => (json!(if old == "low" { "medium" } else { "low" }), true),
                    "binary" => (json!("/tmp/config-editor-test-binary"), false),
                    "args" => (json!(["--edited", "two words"]), false),
                    "commands" => (json!(["cargo test", "cargo fmt --check"]), false),
                    "command" => (
                        json!(["/tmp/config-editor-test-command", "--launch"]),
                        false,
                    ),
                    "model" => (json!("edited-model"), false),
                    "fallback" if path[1] == "sink" => (json!([]), false),
                    "fallback" => (json!(["sink"]), false),
                    _ => (
                        json!(if old == "agent" { "secondary" } else { "agent" }),
                        false,
                    ),
                };
                let text = new
                    .as_str()
                    .map(str::to_owned)
                    .unwrap_or_else(|| new.to_string());
                assert_ne!(text, old, "field must actually change: {path:?}");
                if key == "fallback" {
                    let wanted: Vec<String> = serde_json::from_value(new.clone()).unwrap();
                    edit_fallback(editor, index, &wanted);
                } else {
                    edit(editor, index, &text, cycle);
                }
                expected_values.push((path, new));
            }
            app.key(KeyEvent::new(KeyCode::Char('s'), KeyModifiers::CONTROL));
            pump(&mut app, &updates);
            assert_eq!(
                app.config_editor.as_ref().unwrap().status,
                "Saved and applied live."
            );
            let written = serde_json::to_value(Config::load(target).unwrap()).unwrap();
            for (path, expected) in expected_values {
                let actual = path.iter().fold(&written, |value, key| &value[key]);
                if path[2..] == ["fallback"] && expected == json!([]) {
                    assert!(actual.is_null(), "written value for {path:?}: {actual}");
                } else {
                    assert_eq!(actual, &expected, "written value for {path:?}");
                }
            }
            assert_eq!(std::fs::read_to_string(untouched).unwrap(), source);
            assert!(!state.join("antislop.toml").exists());
            assert!(
                std::fs::read_to_string(target)
                    .unwrap()
                    .contains("# Copy to your project")
            );
            assert!(
                std::fs::read_to_string(target)
                    .unwrap()
                    .contains("fallback = [] # spare quota")
            );
            // Clearing optional overrides and argument lists must remove them from disk.
            let editor = app.config_editor.as_mut().unwrap();
            for index in 0..editor.fields.len() {
                let field = &editor.fields[index];
                let key = field.path.last().unwrap().as_str();
                if key == "fallback" {
                    edit_fallback(editor, index, &[]);
                } else if matches!(key, "args" | "command" | "commands")
                    || field.path[0] == "profiles" && matches!(key, "binary" | "model")
                {
                    edit(editor, index, "", false);
                }
            }
            app.key(KeyEvent::new(KeyCode::Char('s'), KeyModifiers::CONTROL));
            pump(&mut app, &updates);
            assert_eq!(
                app.config_editor.as_ref().unwrap().status,
                "Saved and applied live."
            );
            let cleared = Config::load(target).unwrap();
            assert!(
                cleared
                    .providers
                    .values()
                    .all(|p| p.args.is_empty() && p.command.is_none())
            );
            assert!(cleared.verification.is_empty());
            assert!(cleared.profiles.values().all(|p| p.args.is_empty()
                && p.command.is_none()
                && p.binary.is_none()
                && p.model.is_none()
                && p.fallback.is_empty()));
            // Add and remove a profile through actual SetConfig writes.
            let editor = app.config_editor.as_mut().unwrap();
            editor.selected = editor
                .fields
                .iter()
                .position(|f| f.path[0] == "profiles")
                .unwrap();
            app.key(KeyEvent::new(KeyCode::Char('n'), KeyModifiers::CONTROL));
            let name = app
                .config_editor
                .as_ref()
                .unwrap()
                .fields
                .last()
                .unwrap()
                .path[1]
                .clone();
            app.key(KeyEvent::new(KeyCode::Char('s'), KeyModifiers::CONTROL));
            pump(&mut app, &updates);
            assert!(Config::load(target).unwrap().profiles.contains_key(&name));
            app.key(KeyEvent::new(KeyCode::Char('d'), KeyModifiers::CONTROL));
            app.key(KeyEvent::new(KeyCode::Char('s'), KeyModifiers::CONTROL));
            pump(&mut app, &updates);
            assert!(!Config::load(target).unwrap().profiles.contains_key(&name));
            assert_eq!(std::fs::read_to_string(untouched).unwrap(), source);
            assert!(!state.join("antislop.toml").exists());
        }
    }

    #[test]
    fn configuration_render_respects_environment_and_shows_origin_notice_and_field_error() {
        const CHILD: &str = "ANTISLOP_CONFIG_EDITOR_RENDER_CHILD";
        if std::env::var_os(CHILD).is_none() {
            let dir = test_tempdir();
            let output = Command::new(std::env::current_exe().unwrap())
                .args(["--exact", "config_editor_acceptance::configuration_render_respects_environment_and_shows_origin_notice_and_field_error", "--nocapture"])
                .env(CHILD, "1").env("NO_COLOR", "1").env("ANTISLOP_ASCII", "1").env("ANTISLOP_CONFIG_DIR", dir.path()).output().unwrap();
            assert!(
                output.status.success(),
                "{}{}",
                String::from_utf8_lossy(&output.stdout),
                String::from_utf8_lossy(&output.stderr)
            );
            return;
        }
        let global = antislop::lean::paths::config_dir()
            .unwrap()
            .join("antislop.toml");
        for is_global in [false, true] {
            let path = if is_global {
                global.clone()
            } else {
                global.parent().unwrap().join("project/antislop.toml")
            };
            let mut editor =
                ConfigEditor::new(SOURCE, path.to_string_lossy().into_owned()).unwrap();
            let index = editor
                .fields
                .iter()
                .position(|f| f.path == ["policy", "local_commits"])
                .unwrap();
            edit(&mut editor, index, "invalid-boolean", false);
            assert!(editor.source().is_none());
            let project = path.parent().unwrap();
            let mut terminal = Terminal::new(TestBackend::new(160, 16)).unwrap();
            terminal
                .draw(|frame| {
                    editor.draw_with_theme_for_project(
                        frame,
                        &Theme::from_env(),
                        Some(&global),
                        Some(project),
                    )
                })
                .unwrap();
            let buffer = terminal.backend().buffer();
            let text: String = buffer.content.iter().map(|c| c.symbol()).collect();
            assert!(text.contains(if is_global {
                "Configuration (global):"
            } else {
                "Configuration (project):"
            }));
            assert!(text.contains("Running turns finish with their old profile."));
            assert!(text.contains("Local commits"));
            assert!(text.contains("invalid-boolean"));
            assert!(text.contains("ERROR:"));
            assert!(!text.contains("policy.local_commits ="));
            assert!(
                buffer
                    .content
                    .iter()
                    .all(|c| c.fg == Color::Reset && c.bg == Color::Reset && c.symbol().is_ascii())
            );
            assert!(
                buffer
                    .content
                    .iter()
                    .any(|c| c.modifier.contains(Modifier::REVERSED))
            );
        }
    }
    #[test]
    fn reload_and_presave_checks_preserve_drafts_and_reject_external_changes() {
        let dir = test_tempdir();
        let project = dir.path().join("project");
        std::fs::create_dir(&project).unwrap();
        let path = project.join("antislop.toml");
        std::fs::write(&path, SOURCE).unwrap();
        let state = dir.path().join("project/.antislop");
        let daemon = Daemon::start(&project, &path, &state, &dir.path().join("registry"));
        let (mut app, updates) = App::test_app_with_client(daemon.client.clone());
        app.run_workflow(antislop::lean::tui::Command::Config);
        pump(&mut app, &updates);
        let index = app
            .config_editor
            .as_ref()
            .unwrap()
            .fields
            .iter()
            .position(|f| f.path == ["policy", "local_commits"])
            .unwrap();
        edit(app.config_editor.as_mut().unwrap(), index, "false", false);
        app.key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
        let external = SOURCE.replace("local_commits = true", "local_commits = false");
        std::fs::write(&path, &external).unwrap();
        app.run_workflow(antislop::lean::tui::Command::Config);
        pump(&mut app, &updates);
        assert!(app.config_editor.as_ref().unwrap().conflict);
        assert_eq!(
            app.config_editor.as_ref().unwrap().fields[index].input.text,
            "false"
        );
        app.key(KeyEvent::new(KeyCode::Char('s'), KeyModifiers::CONTROL));
        assert_eq!(std::fs::read_to_string(&path).unwrap(), external);
        app.key(KeyEvent::new(KeyCode::Char('r'), KeyModifiers::CONTROL));
        pump(&mut app, &updates);
        assert_eq!(
            app.config_editor.as_ref().unwrap().fields[index].input.text,
            "false"
        );
        assert!(!app.config_editor.as_ref().unwrap().is_dirty());
        edit(app.config_editor.as_mut().unwrap(), index, "true", false);
        let newer = external.replace(
            "local_commits = false",
            "local_commits = false # external update",
        );
        std::fs::write(&path, &newer).unwrap();
        app.key(KeyEvent::new(KeyCode::Char('s'), KeyModifiers::CONTROL));
        pump(&mut app, &updates);
        assert!(
            app.config_editor
                .as_ref()
                .unwrap()
                .status
                .contains("changed externally")
        );
        assert_eq!(
            app.config_editor.as_ref().unwrap().fields[index].input.text,
            "true"
        );
        assert_eq!(std::fs::read_to_string(&path).unwrap(), newer);
        // A failed reload must retain the draft too.
        std::fs::write(&path, "broken = [").unwrap();
        app.key(KeyEvent::new(KeyCode::Char('r'), KeyModifiers::CONTROL));
        pump(&mut app, &updates);
        assert_eq!(
            app.config_editor.as_ref().unwrap().fields[index].input.text,
            "true"
        );
        assert!(!app.config_editor.as_ref().unwrap().pending);
    }

    #[test]
    fn a_clean_reopened_editor_refetches_and_malformed_replies_are_explicit() {
        let mut app = App::test_app();
        for reply in [
            json!({}),
            json!({"toml": SOURCE}),
            json!({"path":"file"}),
            json!({"toml":SOURCE,"path":""}),
        ] {
            app.apply_update(Update::Config {
                project: app.client.state_dir().to_string_lossy().into_owned(),
                save: false,
                reply: Ok(reply),
            });
            assert!(
                app.notice
                    .as_ref()
                    .unwrap()
                    .contains("Invalid configuration reply")
            );
            assert!(app.config_editor.is_none());
        }
        let mut editor = ConfigEditor::new(SOURCE, "antislop.toml".into()).unwrap();
        editor.visible = false;
        editor.refresh(
            ConfigEditor::new(
                &SOURCE.replace("local_commits = true", "local_commits = false"),
                "antislop.toml".into(),
            )
            .unwrap(),
        );
        assert_eq!(
            editor
                .fields
                .iter()
                .find(|f| f.path == ["policy", "local_commits"])
                .unwrap()
                .input
                .text,
            "false"
        );
        editor.fields.retain(|f| f.path[0] != "providers");
        editor.key(KeyEvent::new(KeyCode::Char('n'), KeyModifiers::CONTROL));
        assert!(editor.status.starts_with("Add providers: agy"));
    }

    #[test]
    fn saved_profile_affects_the_next_turn_and_keeps_the_running_turn() {
        let dir = test_tempdir();
        let project = dir.path().join("project");
        std::fs::create_dir(&project).unwrap();
        assert!(
            std::process::Command::new("git")
                .args(["init", "-q", "-b", "main"])
                .current_dir(&project)
                .status()
                .unwrap()
                .success()
        );
        std::fs::write(project.join("fixture.txt"), "fixture\n").unwrap();
        assert!(
            std::process::Command::new("git")
                .args([
                    "-c",
                    "user.name=test",
                    "-c",
                    "user.email=test@localhost",
                    "add",
                    "."
                ])
                .current_dir(&project)
                .status()
                .unwrap()
                .success()
        );
        assert!(
            std::process::Command::new("git")
                .args([
                    "-c",
                    "user.name=test",
                    "-c",
                    "user.email=test@localhost",
                    "commit",
                    "-qm",
                    "fixture"
                ])
                .current_dir(&project)
                .status()
                .unwrap()
                .success()
        );
        let binary = dir.path().join("fake-codex");
        let log = dir.path().join("calls.log");
        let script = format!(
            r#"#!/bin/sh
printf '%s\n---\n' "$*" >> '{}'
echo '{{"type":"thread.started","thread_id":"cfg-test"}}'
sleep 2
echo '{{"type":"item.completed","item":{{"type":"agent_message","text":"done"}}}}'
echo '{{"type":"turn.completed","usage":{{"input_tokens":1,"output_tokens":1}}}}'
"#,
            log.display()
        );
        std::fs::write(&binary, script).unwrap();
        std::fs::set_permissions(&binary, std::os::unix::fs::PermissionsExt::from_mode(0o755))
            .unwrap();
        common::interactive(&binary);
        let path = project.join("antislop.toml");
        let mut initial = ConfigEditor::new(SOURCE, path.to_string_lossy().into_owned()).unwrap();
        for (field, text, cycle) in [
            (
                vec!["providers", "codex", "binary"],
                binary.to_str().unwrap(),
                false,
            ),
            (vec!["profiles", "agent", "provider"], "codex", true),
            (vec!["profiles", "agent", "model"], "before-save", false),
        ] {
            let index = initial.fields.iter().position(|f| f.path == field).unwrap();
            edit(&mut initial, index, text, cycle);
        }
        std::fs::write(&path, initial.source().unwrap()).unwrap();
        let state = dir.path().join("project/.antislop");
        let daemon = Daemon::start(&project, &path, &state, &dir.path().join("registry"));
        let conversation = daemon
            .client
            .call(&Request::Control(
                antislop::lean::daemon::ControlRequest::Start,
            ))
            .unwrap()["id"]
            .as_str()
            .unwrap()
            .to_owned();
        daemon
            .client
            .call(&Request::Conversation(
                antislop::lean::daemon::ConversationRequest::Send {
                    conversation: conversation.clone(),
                    operation_id: None,
                    text: "first turn".into(),
                    to: None,
                    images: vec![],
                },
            ))
            .unwrap();
        // Wait for the complete record: a long shell printf can be observed
        // after its first write, before the rest of the prompt reaches disk.
        wait(|| {
            std::fs::read_to_string(&log)
                .is_ok_and(|s| s.contains("before-save") && s.ends_with("\n---\n"))
        });
        assert_eq!(
            daemon
                .client
                .call(&Request::Control(
                    antislop::lean::daemon::ControlRequest::Identity
                ))
                .unwrap()["busy"],
            true
        );
        let first = std::fs::read_to_string(&log).unwrap();
        let (mut app, updates) = App::test_app_with_client(daemon.client.clone());
        app.run_workflow(antislop::lean::tui::Command::Config);
        pump(&mut app, &updates);
        let editor = app.config_editor.as_mut().unwrap();
        let index = editor
            .fields
            .iter()
            .position(|f| f.path == ["profiles", "agent", "model"])
            .unwrap();
        edit(editor, index, "after-save", false);
        let index = editor
            .fields
            .iter()
            .position(|f| f.path == ["profiles", "agent", "effort"])
            .unwrap();
        edit(editor, index, "low", true);
        app.key(KeyEvent::new(KeyCode::Char('s'), KeyModifiers::CONTROL));
        pump(&mut app, &updates);
        assert_eq!(
            app.config_editor.as_ref().unwrap().status,
            "Saved and applied live."
        );
        assert_eq!(
            Config::load(&path).unwrap().profiles["agent"]
                .model
                .as_deref(),
            Some("after-save")
        );
        wait(|| {
            daemon
                .client
                .call(&Request::Control(
                    antislop::lean::daemon::ControlRequest::Identity,
                ))
                .unwrap()["busy"]
                == false
        });
        assert_eq!(
            std::fs::read_to_string(&log).unwrap(),
            first,
            "saving restarted the active CLI"
        );
        daemon
            .client
            .call(&Request::Conversation(
                antislop::lean::daemon::ConversationRequest::Send {
                    conversation,
                    operation_id: None,
                    text: "second turn".into(),
                    to: None,
                    images: vec![],
                },
            ))
            .unwrap();
        wait(|| {
            std::fs::read_to_string(&log)
                .unwrap()
                .contains("after-save")
        });
        wait(|| {
            daemon
                .client
                .call(&Request::Control(
                    antislop::lean::daemon::ControlRequest::Identity,
                ))
                .unwrap()["busy"]
                == false
        });
        let calls = std::fs::read_to_string(&log).unwrap();
        assert!(calls.starts_with(&first));
        let turns: Vec<_> = calls.split("\n---\n").filter(|s| !s.is_empty()).collect();
        assert_eq!(turns.len(), 2);
        assert!(turns[1].contains("after-save"));
        assert!(turns[1].contains("model_reasoning_effort=\"low\""));
    }
    #[test]
    fn multiple_invalid_fields_block_the_write_and_preserve_every_draft_value() {
        let dir = test_tempdir();
        let socket = test_socket(dir.path());
        let listener = UnixListener::bind(&socket).unwrap();
        listener.set_nonblocking(true).unwrap();
        let (request_tx, request_rx) = mpsc::channel();
        let stop = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let server_stop = stop.clone();
        let server_path = "antislop.toml".to_owned();
        let server = thread::spawn(move || {
            while !server_stop.load(std::sync::atomic::Ordering::SeqCst) {
                match listener.accept() {
                    Ok((mut stream, _)) => {
                        let mut line = String::new();
                        BufReader::new(stream.try_clone().unwrap())
                            .read_line(&mut line)
                            .unwrap();
                        let request: Value =
                            serde_json::from_str::<Value>(&line).unwrap()["request"].clone();
                        let _ = request_tx.send(request.clone());
                        let toml = if request["op"] == "get_config" {
                            SOURCE.to_owned()
                        } else {
                            request["toml"].as_str().unwrap().to_owned()
                        };
                        let response = json!({
                            "data": {"toml": toml, "path": server_path, "status": "applied", "warnings": []},
                            "error": null
                        });
                        writeln!(stream, "{response}").unwrap();
                    }
                    Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                        thread::sleep(Duration::from_millis(10));
                    }
                    Err(error) => panic!("mock daemon accept failed: {error}"),
                }
            }
        });
        let (mut app, updates) = App::test_app_with_client(Client::at(dir.path()));
        app.config_editor = Some(ConfigEditor::new(SOURCE, "antislop.toml".into()).unwrap());
        let editor = app.config_editor.as_mut().unwrap();
        let boolean = editor
            .fields
            .iter()
            .position(|field| field.path == ["policy", "single_agent"])
            .unwrap();
        let args = editor
            .fields
            .iter()
            .position(|field| field.path == ["providers", "codex", "args"])
            .unwrap();
        let route = editor
            .fields
            .iter()
            .position(|field| field.path == ["routing", "orchestration", "executor"])
            .unwrap();
        edit(editor, boolean, "not-a-boolean", false);
        edit(editor, args, "[\"unterminated", false);
        edit(editor, route, "ghost", false);
        let before = editor.inputs();
        let base = editor.base_source.clone();

        app.key(KeyEvent::new(KeyCode::Char('s'), KeyModifiers::CONTROL));
        assert!(
            request_rx.recv_timeout(Duration::from_millis(300)).is_err(),
            "invalid Ctrl+S must not issue GetConfig or SetConfig"
        );
        let editor = app.config_editor.as_ref().unwrap();
        assert_eq!(editor.inputs(), before);
        assert_eq!(editor.base_source, base);
        assert!(editor.fields[boolean].error.is_some());
        assert!(editor.fields[args].error.is_some());
        assert!(editor.fields[route].error.is_some());
        assert_eq!(editor.selected, boolean, "the first issue must be focused");
        // Repair all three leaves to valid, still-dirty values. The normal
        // preflight and atomic save then complete against the mock daemon.
        let editor = app.config_editor.as_mut().unwrap();
        edit(editor, boolean, "true", false);
        edit(editor, args, "[\"--repaired\"]", false);
        edit(editor, route, "agent", false);
        app.key(KeyEvent::new(KeyCode::Char('s'), KeyModifiers::CONTROL));
        assert_eq!(
            request_rx.recv_timeout(Duration::from_secs(120)).unwrap()["op"],
            "get_config"
        );
        let set = request_rx.recv_timeout(Duration::from_secs(120)).unwrap();
        assert_eq!(set["op"], "set_config");
        assert!(set["toml"].as_str().unwrap().contains("--repaired"));
        app.apply_update(updates.recv_timeout(Duration::from_secs(120)).unwrap());
        assert_eq!(
            app.config_editor.as_ref().unwrap().status,
            "Saved and applied live."
        );
        stop.store(true, std::sync::atomic::Ordering::SeqCst);
        server.join().unwrap();
    }

    #[test]
    fn profile_add_requires_provider_preserves_draft() {
        let dir = test_tempdir();
        let (mut app, updates) = App::test_app_with_client(Client::at(dir.path()));
        let mut editor = ConfigEditor::new(SOURCE, "antislop.toml".into()).unwrap();
        editor.fields.retain(|field| field.path[0] != "providers");
        editor.selected = editor
            .fields
            .iter()
            .position(|field| field.path[0] == "profiles")
            .unwrap();
        let before = editor.inputs();
        let base = editor.base_source.clone();
        app.config_editor = Some(editor);
        app.key(KeyEvent::new(KeyCode::Char('n'), KeyModifiers::CONTROL));
        assert_eq!(
            app.config_editor.as_ref().unwrap().status,
            "Cannot add a profile: no provider is configured."
        );
        assert_eq!(app.config_editor.as_ref().unwrap().inputs(), before);
        assert_eq!(app.config_editor.as_ref().unwrap().base_source, base);
        app.key(KeyEvent::new(KeyCode::Char('s'), KeyModifiers::CONTROL));
        assert!(
            updates.try_recv().is_err(),
            "the guarded draft must not write"
        );
        assert_eq!(app.config_editor.as_ref().unwrap().inputs(), before);
        assert_eq!(app.config_editor.as_ref().unwrap().base_source, base);
    }

    #[test]
    fn route_add_requires_profile_preserves_draft() {
        let dir = test_tempdir();
        let (mut app, updates) = App::test_app_with_client(Client::at(dir.path()));
        let mut editor = ConfigEditor::new(SOURCE, "antislop.toml".into()).unwrap();
        editor.fields.retain(|field| field.path[0] != "profiles");
        editor.selected = editor
            .fields
            .iter()
            .position(|field| field.path[0] == "routing")
            .unwrap();
        let before = editor.inputs();
        let base = editor.base_source.clone();
        app.config_editor = Some(editor);
        app.key(KeyEvent::new(KeyCode::Char('n'), KeyModifiers::CONTROL));
        assert_eq!(
            app.config_editor.as_ref().unwrap().status,
            "Cannot add a route: no profile is configured."
        );
        assert_eq!(app.config_editor.as_ref().unwrap().inputs(), before);
        assert_eq!(app.config_editor.as_ref().unwrap().base_source, base);
        app.key(KeyEvent::new(KeyCode::Char('s'), KeyModifiers::CONTROL));
        assert!(
            updates.try_recv().is_err(),
            "the guarded draft must not write"
        );
        assert_eq!(app.config_editor.as_ref().unwrap().inputs(), before);
        assert_eq!(app.config_editor.as_ref().unwrap().base_source, base);
    }

    #[test]
    fn empty_structural_cards_can_be_navigated_and_repopulated() {
        // Providers: deleting the last entry leaves a card which Ctrl+N can
        // reopen, rather than leaving an unreachable empty field list.
        let mut editor = ConfigEditor::new(SOURCE, "antislop.toml".into()).unwrap();
        while editor
            .fields
            .iter()
            .any(|field| field.path[0] == "providers")
        {
            editor.selected = editor
                .fields
                .iter()
                .position(|field| field.path[0] == "providers")
                .unwrap();
            editor.key(KeyEvent::new(KeyCode::Char('d'), KeyModifiers::CONTROL));
        }
        editor.key(KeyEvent::new(KeyCode::Char('n'), KeyModifiers::CONTROL));
        assert!(
            editor.status.starts_with("Add providers:"),
            "{}",
            editor.status
        );
        editor.key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
        assert!(
            editor
                .fields
                .iter()
                .any(|field| field.path[0] == "providers")
        );

        // Profiles: the same empty-card recovery path adds a usable profile
        // when a provider is still available.
        let mut editor = ConfigEditor::new(SOURCE, "antislop.toml".into()).unwrap();
        while editor
            .fields
            .iter()
            .any(|field| field.path[0] == "profiles")
        {
            editor.selected = editor
                .fields
                .iter()
                .position(|field| field.path[0] == "profiles")
                .unwrap();
            editor.key(KeyEvent::new(KeyCode::Char('d'), KeyModifiers::CONTROL));
        }
        editor.key(KeyEvent::new(KeyCode::Char('n'), KeyModifiers::CONTROL));
        assert!(
            editor
                .fields
                .iter()
                .any(|field| field.path[0] == "profiles")
        );
        assert!(
            editor
                .fields
                .iter()
                .any(|field| { field.path[0] == "profiles" && field.path[1] == "new-profile-1" })
        );

        // Routing: all missing work-kind choices remain available from the
        // empty card, including the baseline orchestration route.
        let mut editor = ConfigEditor::new(SOURCE, "antislop.toml".into()).unwrap();
        while editor.fields.iter().any(|field| field.path[0] == "routing") {
            editor.selected = editor
                .fields
                .iter()
                .position(|field| field.path[0] == "routing")
                .unwrap();
            editor.key(KeyEvent::new(KeyCode::Char('d'), KeyModifiers::CONTROL));
        }
        editor.key(KeyEvent::new(KeyCode::Char('n'), KeyModifiers::CONTROL));
        assert!(
            editor.status.starts_with("Add routing:"),
            "{}",
            editor.status
        );
        editor.key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
        assert!(
            editor
                .fields
                .iter()
                .any(|field| { field.path[0] == "routing" && field.path[1] == "orchestration" })
        );
    }

    #[test]
    fn escape_while_pending_preserves_draft_through_reload_reply() {
        let dir = test_tempdir();
        let (mut app, _updates) = App::test_app_with_client(Client::at(dir.path()));
        let mut editor = ConfigEditor::new(SOURCE, "antislop.toml".into()).unwrap();
        let index = editor
            .fields
            .iter()
            .position(|field| field.path == ["policy", "local_commits"])
            .unwrap();
        edit(&mut editor, index, "false", false);
        editor.pending = true;
        editor.reload_requested = true;
        let before = editor.inputs();
        let base = editor.base_source.clone();
        app.config_editor = Some(editor);

        app.key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
        assert!(!app.config_editor.as_ref().unwrap().visible);
        let fresh_source = SOURCE.to_owned();
        let project = app.client.state_dir().to_string_lossy().into_owned();
        app.apply_update(Update::Config {
            project,
            save: false,
            reply: Ok(json!({"toml": fresh_source, "path": "antislop.toml"})),
        });
        let editor = app.config_editor.as_ref().unwrap();
        assert!(!editor.pending);
        assert!(!editor.visible);
        assert_eq!(editor.inputs(), before);
        assert_eq!(editor.base_source, base);
        assert!(editor.is_dirty());
        let editor = app.config_editor.as_mut().unwrap();
        assert!(
            editor.source().is_some(),
            "the retained draft remains saveable"
        );
    }

    #[test]
    fn malformed_save_reply_preserves_dirty_draft_and_raw_error() {
        let dir = test_tempdir();
        let (mut app, updates) = App::test_app_with_client(Client::at(dir.path()));
        let mut editor = ConfigEditor::new(SOURCE, "antislop.toml".into()).unwrap();
        let index = editor
            .fields
            .iter()
            .position(|field| field.path == ["policy", "local_commits"])
            .unwrap();
        edit(&mut editor, index, "false", false);
        editor.pending = true;
        let before = editor.inputs();
        let base = editor.base_source.clone();
        app.config_editor = Some(editor);
        let project = app.client.state_dir().to_string_lossy().into_owned();
        app.apply_update(Update::Config {
            project,
            save: true,
            reply: Ok(json!({})),
        });
        let editor = app.config_editor.as_ref().unwrap();
        assert!(!editor.pending);
        assert_eq!(editor.inputs(), before);
        assert_eq!(editor.base_source, base);
        assert!(
            editor.status.contains("Invalid configuration reply"),
            "{}",
            editor.status
        );
        assert!(updates.try_recv().is_err(), "no automatic retry is allowed");
        let editor = app.config_editor.as_mut().unwrap();
        assert!(editor.source().is_some());
        assert!(editor.status.contains("Invalid configuration reply"));
    }

    #[test]
    fn unsuccessful_set_config_replies_preserve_dirty_draft() {
        for (status, detail, expected) in [
            (None, Some("raw missing status detail"), "missing"),
            (
                Some(json!("failed")),
                Some("daemon rejected write"),
                "failed",
            ),
            (
                Some(json!(null)),
                Some("raw daemon rejection detail"),
                "null",
            ),
            (Some(json!("")), Some("raw empty status detail"), "empty"),
            (
                Some(json!("mystery")),
                Some("raw unknown status detail"),
                "mystery",
            ),
            (
                Some(json!(7)),
                Some("raw non-string status detail"),
                "non-string",
            ),
        ] {
            let dir = test_tempdir();
            let (mut app, updates) = App::test_app_with_client(Client::at(dir.path()));
            let mut editor = ConfigEditor::new(SOURCE, "antislop.toml".into()).unwrap();
            let index = editor
                .fields
                .iter()
                .position(|field| field.path == ["policy", "local_commits"])
                .unwrap();
            edit(&mut editor, index, "false", false);
            let saved = editor.source().unwrap();
            let before = editor.inputs();
            let base = editor.base_source.clone();
            let path = editor.path.clone();
            app.config_editor = Some(editor);
            let project = app.client.state_dir().to_string_lossy().into_owned();
            let mut reply = json!({
                "toml": saved.clone(),
                "path": path.clone(),
                "warnings": []
            });
            if let Some(status) = status {
                reply["status"] = status;
            }
            if let Some(detail) = detail {
                reply["error"] = json!(detail);
            }
            app.apply_update(Update::Config {
                project,
                save: true,
                reply: Ok(reply),
            });
            let editor = app.config_editor.as_ref().unwrap();
            assert!(!editor.pending);
            assert_eq!(editor.inputs(), before);
            assert_eq!(editor.base_source, base);
            assert!(editor.is_dirty());
            assert!(
                editor.status.contains("Invalid configuration reply"),
                "{}",
                editor.status
            );
            assert!(
                editor.status.contains(expected),
                "expected {expected:?} in {:?}",
                editor.status
            );
            if let Some(detail) = detail {
                assert!(
                    editor.status.contains(detail),
                    "raw reason missing from {:?}",
                    editor.status
                );
            }
            assert!(updates.try_recv().is_err(), "no automatic retry is allowed");
        }
    }

    #[test]
    fn malformed_successful_set_config_replies_preserve_dirty_draft() {
        for (mismatched, warnings) in [(true, json!([])), (false, json!("not-an-array"))] {
            let dir = test_tempdir();
            let (mut app, updates) = App::test_app_with_client(Client::at(dir.path()));
            let mut editor = ConfigEditor::new(SOURCE, "antislop.toml".into()).unwrap();
            let index = editor
                .fields
                .iter()
                .position(|field| field.path == ["policy", "local_commits"])
                .unwrap();
            edit(&mut editor, index, "false", false);
            let saved = editor.source().unwrap();
            let before = editor.inputs();
            let base = editor.base_source.clone();
            editor.pending = true;
            app.config_editor = Some(editor);
            let reply_toml = if mismatched {
                SOURCE
                    .replace("local_commits = true", "local_commits = false")
                    .replace("single_agent = false", "single_agent = true")
            } else {
                saved
            };
            let project = app.client.state_dir().to_string_lossy().into_owned();
            app.apply_update(Update::Config {
                project,
                save: true,
                reply: Ok(json!({
                    "toml": reply_toml,
                    "path": "antislop.toml",
                    "status": if mismatched { "applied" } else { "applied_with_warnings" },
                    "warnings": warnings,
                })),
            });
            let editor = app.config_editor.as_ref().unwrap();
            assert!(!editor.pending);
            assert_eq!(editor.inputs(), before);
            assert_eq!(editor.base_source, base);
            assert!(editor.is_dirty());
            assert!(
                editor.status.contains("Invalid configuration reply"),
                "{}",
                editor.status
            );
            assert!(updates.try_recv().is_err(), "no automatic retry is allowed");
        }
    }

    #[test]
    fn failed_get_config_reply_preserves_draft_and_raw_error() {
        let dir = test_tempdir();
        let (mut app, updates) = App::test_app_with_client(Client::at(dir.path()));
        let mut editor = ConfigEditor::new(SOURCE, "antislop.toml".into()).unwrap();
        let index = editor
            .fields
            .iter()
            .position(|field| field.path == ["policy", "local_commits"])
            .unwrap();
        edit(&mut editor, index, "false", false);
        let before = editor.inputs();
        let base = editor.base_source.clone();
        app.config_editor = Some(editor);
        let project = app.client.state_dir().to_string_lossy().into_owned();
        app.apply_update(Update::Config {
            project,
            save: false,
            reply: Ok(json!({
                "toml": SOURCE.replace("local_commits = true", "local_commits = false"),
                "path": "antislop.toml",
                "status": "failed",
                "error": "daemon rejected config read",
            })),
        });
        let editor = app.config_editor.as_ref().unwrap();
        assert_eq!(editor.inputs(), before);
        assert_eq!(editor.base_source, base);
        assert!(editor.status.contains("daemon rejected config read"));
        assert!(
            app.notice
                .as_deref()
                .is_some_and(|notice| notice.contains("daemon rejected config read"))
        );
        assert!(updates.try_recv().is_err(), "no automatic retry is allowed");
    }

    #[test]
    fn malformed_get_config_replies_preserve_reload_drafts() {
        for extra in [
            json!({"error": "daemon rejected config read"}),
            json!({"status": "applied_with_warnings", "warnings": []}),
        ] {
            let dir = test_tempdir();
            let (mut app, updates) = App::test_app_with_client(Client::at(dir.path()));
            let mut editor = ConfigEditor::new(SOURCE, "antislop.toml".into()).unwrap();
            let index = editor
                .fields
                .iter()
                .position(|field| field.path == ["policy", "local_commits"])
                .unwrap();
            edit(&mut editor, index, "false", false);
            editor.pending = true;
            editor.reload_requested = true;
            let before = editor.inputs();
            let base = editor.base_source.clone();
            app.config_editor = Some(editor);
            let mut reply = json!({"toml": SOURCE, "path": "antislop.toml"});
            for (key, value) in extra.as_object().unwrap() {
                reply[key] = value.clone();
            }
            app.apply_update(Update::Config {
                project: app.client.state_dir().to_string_lossy().into_owned(),
                save: false,
                reply: Ok(reply),
            });
            let editor = app.config_editor.as_ref().unwrap();
            assert!(!editor.pending);
            assert_eq!(editor.inputs(), before);
            assert_eq!(editor.base_source, base);
            assert!(editor.is_dirty());
            assert!(
                editor.status.contains("Invalid configuration reply"),
                "{}",
                editor.status
            );
            assert!(updates.try_recv().is_err(), "no automatic retry is allowed");
        }
    }

    #[test]
    fn failed_reload_error_is_visible_on_empty_structural_card() {
        let (mut app, _updates) = App::test_app_with_client(Client::at(Path::new("/dev/null")));
        let mut editor = ConfigEditor::new(SOURCE, "antislop.toml".into()).unwrap();
        while editor
            .fields
            .iter()
            .any(|field| field.path.first().map(String::as_str) == Some("providers"))
        {
            editor.selected = editor
                .fields
                .iter()
                .position(|field| field.path.first().map(String::as_str) == Some("providers"))
                .unwrap();
            editor.key(KeyEvent::new(KeyCode::Char('d'), KeyModifiers::CONTROL));
        }
        assert!(editor.source().is_none());
        editor.pending = true;
        editor.reload_requested = true;
        app.config_editor = Some(editor);
        app.apply_update(Update::Config {
            project: app.client.state_dir().to_string_lossy().into_owned(),
            save: false,
            reply: Err("reload exploded: raw actionable reason".into()),
        });
        let mut terminal = Terminal::new(TestBackend::new(160, 40)).unwrap();
        terminal.draw(|frame| app.draw(frame)).unwrap();
        let text: String = terminal
            .backend()
            .buffer()
            .content
            .iter()
            .map(|cell| cell.symbol())
            .collect();
        assert!(text.contains("reload exploded"), "{text}");
        assert!(text.contains("providers is empty"), "{text}");
    }

    #[test]
    fn malformed_preflight_get_config_latches_conflict() {
        let dir = test_tempdir();
        let state = dir.path().join("state");
        std::fs::create_dir_all(&state).unwrap();
        let listener = UnixListener::bind(antislop::lean::daemon::socket(&state)).unwrap();
        let path = dir
            .path()
            .join("antislop.toml")
            .to_string_lossy()
            .into_owned();
        let response_path = path.clone();
        let server = thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut line = String::new();
            BufReader::new(stream.try_clone().unwrap())
                .read_line(&mut line)
                .unwrap();
            let request: Value = serde_json::from_str::<Value>(&line).unwrap()["request"].clone();
            assert_eq!(request["op"], "get_config");
            writeln!(
                stream,
                "{}",
                json!({"data":{"toml":"broken = [","path":response_path},"error":null})
            )
            .unwrap();
        });
        let (mut app, updates) = App::test_app_with_client(Client::at(&state));
        let mut editor = ConfigEditor::new(SOURCE, path).unwrap();
        let index = editor
            .fields
            .iter()
            .position(|field| field.path == ["policy", "local_commits"])
            .unwrap();
        edit(&mut editor, index, "false", false);
        let before = editor.inputs();
        let base = editor.base_source.clone();
        app.config_editor = Some(editor);
        app.key(KeyEvent::new(KeyCode::Char('s'), KeyModifiers::CONTROL));
        app.apply_update(updates.recv_timeout(Duration::from_secs(120)).unwrap());
        server.join().unwrap();
        let editor = app.config_editor.as_ref().unwrap();
        assert!(editor.conflict);
        assert_eq!(editor.inputs(), before);
        assert_eq!(editor.base_source, base);
        assert!(editor.status.contains("invalid TOML"), "{}", editor.status);
        assert!(
            editor.status.contains("draft preserved"),
            "{}",
            editor.status
        );
        assert!(updates.try_recv().is_err(), "no automatic retry is allowed");
    }

    #[test]
    fn preflight_conflict_latches_and_survives_later_edits() {
        let dir = test_tempdir();
        let (mut app, _updates) = App::test_app_with_client(Client::at(dir.path()));
        let mut editor = ConfigEditor::new(SOURCE, "antislop.toml".into()).unwrap();
        let local = editor
            .fields
            .iter()
            .position(|field| field.path == ["policy", "local_commits"])
            .unwrap();
        edit(&mut editor, local, "false", false);
        let single = editor
            .fields
            .iter()
            .position(|field| field.path == ["policy", "single_agent"])
            .unwrap();
        let base = editor.base_source.clone();
        app.config_editor = Some(editor);
        let raw =
            "Configuration changed externally. Reopen it or use Ctrl+R to reload; draft preserved.";
        let project = app.client.state_dir().to_string_lossy().into_owned();
        app.apply_update(Update::Config {
            project,
            save: true,
            reply: Err(raw.into()),
        });
        assert!(app.config_editor.as_ref().unwrap().conflict);
        edit(app.config_editor.as_mut().unwrap(), single, "true", false);
        let after_edit = app.config_editor.as_ref().unwrap().inputs();
        let editor = app.config_editor.as_mut().unwrap();
        assert!(editor.source().is_none());
        let editor = app.config_editor.as_ref().unwrap();
        assert!(editor.conflict);
        assert_eq!(editor.inputs(), after_edit);
        assert_eq!(editor.base_source, base);
        assert!(editor.status.contains(raw));
        assert!(editor.status.contains("Ctrl+R"));

        // A failed explicit reload adds its own raw diagnostic without
        // hiding the earlier conflict or replacing the retained draft.
        app.apply_update(Update::Config {
            project: app.client.state_dir().to_string_lossy().into_owned(),
            save: false,
            reply: Err("reload exploded".into()),
        });
        let editor = app.config_editor.as_ref().unwrap();
        assert_eq!(editor.inputs(), after_edit);
        assert_eq!(editor.base_source, base);
        assert!(editor.status.contains(raw));
        assert!(editor.status.contains("reload exploded"));
    }

    #[test]
    fn semantic_failures_match_the_authoritative_config_validator() {
        for (path, input, replacement) in [
            (
                vec!["orchestrator", "profile"],
                "missing",
                ("profile = \"agent\"", "profile = \"missing\""),
            ),
            (
                vec!["providers", "codex", "command"],
                "[]",
                ("binary = \"codex\"", "binary = \"codex\"\ncommand = []"),
            ),
        ] {
            let mut editor = ConfigEditor::new(SOURCE, "antislop.toml".into()).unwrap();
            let index = editor.fields.iter().position(|f| f.path == path).unwrap();
            edit(&mut editor, index, input, false);
            let expected = Config::from_toml(&SOURCE.replace(replacement.0, replacement.1))
                .unwrap_err()
                .to_string();
            assert!(editor.source().is_none());
            assert_eq!(
                editor.fields[index].error.as_deref(),
                Some(expected.as_str())
            );
            assert_eq!(editor.fields[index].input.text, input);
        }
    }
}

mod text_selection_acceptance {
    use super::*;
    use antislop::lean::tui::{
        PlanView,
        clipboard::clipboard_sequence,
        selection::TextSelection,
        view::{Entry, TaskRow},
    };
    use crossterm::event::{MouseButton, MouseEvent, MouseEventKind};

    #[test]
    fn text_selection_copies_rendered_graphemes_and_clears_on_content_change() {
        let area = Rect::new(2, 3, 14, 2);
        let mut selection = TextSelection::default();
        let render = || {
            let mut buffer = ratatui::buffer::Buffer::empty(Rect::new(0, 0, 20, 8));
            buffer.set_string(2, 3, "á 👩‍👩‍👧‍👦 test", Style::default());
            buffer
        };
        let mut buffer = render();
        selection.draw_scrolled(&mut buffer, Some(area), "details:0".into(), 0);
        let mouse = |kind, column| MouseEvent {
            kind,
            column,
            row: 3,
            modifiers: KeyModifiers::NONE,
        };
        selection.mouse(mouse(MouseEventKind::Down(MouseButton::Left), 2));
        selection.mouse(mouse(MouseEventKind::Drag(MouseButton::Left), 5));
        selection.mouse(mouse(MouseEventKind::Up(MouseButton::Left), 5));
        assert_eq!(selection.text().as_deref(), Some("á 👩‍👩‍👧‍👦"));
        let mut buffer = render();
        selection.draw_scrolled(&mut buffer, Some(area), "details:0".into(), 0);
        assert!(buffer[(5, 3)].modifier.contains(Modifier::REVERSED));
        selection.draw_scrolled(&mut render(), Some(area), "details:1".into(), 0);
        assert_eq!(selection.text(), None);
        assert_eq!(
            clipboard_sequence("\x1b[31mfoo\x1b[0m"),
            "\x1b]52;c;Zm9v\x07"
        );
    }

    #[test]
    fn text_selection_integrates_chat_agent_details_plan_and_modal_isolation() {
        for mode in 0..3 {
            let mut app = App::test_app();
            app.input = InputBuffer::with_text("retained draft");
            app.view.idle = true;
            match mode {
                0 => {
                    app.open_details("conversation".into());
                    app.navigation.update_presentation(|p| {
                        p.tab = antislop::lean::tui::WorkbenchTab::Conversation
                    });
                    app.view.transcript.push(Entry {
                        style: Style::default(),
                        text: "sample café 👩‍👩‍👧‍👦".into(),
                    });
                }
                1 => {
                    app.view.tasks.push(TaskRow {
                        id: "t1".into(),
                        title: "Selection in the session card".into(),
                        ..Default::default()
                    });
                    app.open_details("worker:t1".into());
                    app.key(KeyEvent::new(KeyCode::Char('3'), KeyModifiers::NONE));
                    let details = app.details.as_mut().unwrap();
                    details.task = Some(json!({"report": "sample café 👩‍👩‍👧‍👦"}));
                    details.switch_tab(antislop::lean::tui::details::CONVERSATION);
                }
                _ => {
                    app.view.plan_doc = "sample café 👩‍👩‍👧‍👦".into();
                    app.plan_view = Some(PlanView::new("p1".into()));
                }
            }
            let mut terminal = Terminal::new(TestBackend::new(60, 24)).unwrap();
            terminal.draw(|frame| app.draw(frame)).unwrap();
            let buffer = terminal.backend().buffer();
            let mut hit = None;
            for y in 0..24 {
                for x in 0..54 {
                    let text: String = (x..x + 6).map(|col| buffer[(col, y)].symbol()).collect();
                    if text == "sample" {
                        hit = Some((x, y));
                    }
                }
            }
            let (x, y) = hit.unwrap_or_else(|| {
                panic!("selection text must be visible in mode {mode}: {buffer:?}")
            });
            let mouse = |kind| MouseEvent {
                kind,
                column: x + 2,
                row: y,
                modifiers: KeyModifiers::NONE,
            };
            app.mouse(mouse(MouseEventKind::Down(MouseButton::Left)));
            app.mouse(mouse(MouseEventKind::Up(MouseButton::Left)));
            app.mouse(mouse(MouseEventKind::Down(MouseButton::Left)));
            app.mouse(mouse(MouseEventKind::Up(MouseButton::Left)));
            assert_eq!(
                app.text_selection.text().as_deref(),
                Some("sample"),
                "mode {mode}"
            );
            terminal
                .draw(|frame| {
                    app.draw(frame);
                    without_color(frame.buffer_mut());
                    in_ascii(frame.buffer_mut());
                })
                .unwrap();
            assert!(
                terminal.backend().buffer()[(x + 2, y)]
                    .modifier
                    .contains(Modifier::REVERSED)
            );
            assert_eq!(app.text_selection.text().as_deref(), Some("sample"));
            assert_eq!(app.input.text, "retained draft");
            if mode == 1 {
                app.key(KeyEvent::new(KeyCode::Right, KeyModifiers::SHIFT));
                assert!(
                    app.text_selection.text().is_none(),
                    "tab changes invalidate immediately"
                );
            } else {
                app.apply_update(Update::Events {
                conversation: app.active_conversation_key(),
                generation: app.generation,
                events: vec![json!({"seq": 1, "kind": "conversation_state", "payload": {"state": "waiting"}})],
                idle: true,
                observer: false,

            });
                assert!(
                    app.text_selection.text().is_none(),
                    "content updates invalidate immediately"
                );
            }
            app.help = Some(Help::Chat);
            terminal.draw(|frame| app.draw(frame)).unwrap();
            app.mouse(mouse(MouseEventKind::Down(MouseButton::Left)));
            app.mouse(mouse(MouseEventKind::Drag(MouseButton::Left)));
            assert!(app.text_selection.text().is_none());
            assert_eq!(app.input.text, "retained draft");
        }
    }

    #[test]
    fn text_selection_survives_scrolling_without_copying_unseen_rows() {
        let area = Rect::new(0, 0, 8, 2);
        let mut selection = TextSelection::default();
        let render = |first: &str, second: &str| {
            let mut buffer = Buffer::empty(area);
            buffer.set_string(0, 0, first, Style::default());
            buffer.set_string(0, 1, second, Style::default());
            buffer
        };
        selection.draw_scrolled(&mut render("one", "café"), Some(area), "chat".into(), 10);
        let mouse = |kind, column| MouseEvent {
            kind,
            column,
            row: 1,
            modifiers: KeyModifiers::NONE,
        };
        selection.mouse(mouse(MouseEventKind::Down(MouseButton::Left), 0));
        selection.mouse(mouse(MouseEventKind::Drag(MouseButton::Left), 3));
        selection.mouse(mouse(MouseEventKind::Up(MouseButton::Left), 3));
        let mut scrolled = render("café", "three");
        selection.draw_scrolled(&mut scrolled, Some(area), "chat".into(), 11);
        assert_eq!(selection.text().as_deref(), Some("café"));
        assert!(scrolled[(3, 0)].modifier.contains(Modifier::REVERSED));
        assert!(!scrolled[(0, 1)].modifier.contains(Modifier::REVERSED));
        selection.draw_scrolled(&mut render("three", "four"), Some(area), "chat".into(), 12);
        assert_eq!(selection.text().as_deref(), Some("café"));
        selection.draw_scrolled(
            &mut render("three", "four"),
            Some(area),
            "new content".into(),
            12,
        );
        assert!(selection.text().is_none());
    }
}

#[test]
fn checks_retry_failed_fetch_on_next_empty_event_batch() {
    let dir = test_tempdir();
    let (mut app, updates) = App::test_app_with_client(Client::at(dir.path()));
    app.apply_update(Update::Events {
        conversation: app.conversation_key("test-conv"), generation: 1,
        events: vec![json!({"seq":1,"kind":"plan_proposed","payload":{"plan":"p1","tasks":[{"change_kind":"none","id":"t1","title":"Task"}]}}), json!({"seq":2,"kind":"task","payload":{"id":"t1","task":"u1","status":"working","round":1}})],
        idle: false,
        observer: false,
    });
    app.open_details("reviewer:t1".into());
    select_workbench_tab(&mut app, antislop::lean::tui::WorkbenchTab::Summary);
    let issued = app.task_request_id;
    let failure = updates.recv_timeout(Duration::from_secs(120)).unwrap();
    assert!(matches!(&failure, Update::TaskFailed { .. }));
    app.apply_update(failure);
    assert!(
        app.notice
            .as_ref()
            .is_some_and(|notice| notice.contains('✗'))
    );
    let listener = UnixListener::bind(test_socket(dir.path())).unwrap();
    let server = thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        let mut line = String::new();
        BufReader::new(stream.try_clone().unwrap())
            .read_line(&mut line)
            .unwrap();
        writeln!(stream, "{}", json!({"ok":true,"data":{"id":"u1","round":1,"checks":[{"id":"V01","status":"passed"}]}})).unwrap();
    });
    app.apply_update(Update::Events {
        conversation: app.conversation_key("test-conv"),
        generation: 1,
        events: vec![],
        idle: false,
        observer: false,
    });
    assert_eq!(app.task_request_id, issued + 1);
    let reply = updates.recv_timeout(Duration::from_secs(120)).unwrap();
    app.apply_update(reply);
    server.join().unwrap();
    assert_eq!(
        app.details.as_ref().unwrap().task.as_ref().unwrap()["checks"][0]["status"],
        "passed"
    );
}

#[test]
fn checks_refetch_on_task_verdict_in_the_same_round() {
    let mut app = App::test_app();
    app.apply_update(Update::Events {
        conversation: app.conversation_key("test-conv"), generation: 1,
        events: vec![json!({"seq":1,"kind":"plan_proposed","payload":{"plan":"p1","tasks":[{"change_kind":"none","id":"t1","title":"Task"}]}}), json!({"seq":2,"kind":"task","payload":{"id":"t1","task":"u1","status":"reviewing","round":1}})],
        idle: false,
        observer: false,
    });
    app.open_details("reviewer:t1".into());
    select_workbench_tab(&mut app, antislop::lean::tui::WorkbenchTab::Summary);
    let issued = app.task_request_id;
    app.apply_update(Update::Task {
        documents: Default::default(),
        conversation: app.conversation_key("test-conv"),
        plan: Some("p1".into()),
        generation: 1,
        request_id: issued,
        key: "reviewer:t1".into(),
        round: 1,
        task: json!({"id":"u1","round":1,"checks":[]}),
    });
    app.apply_update(Update::Events {
        conversation: app.conversation_key("test-conv"), generation: 1,
        events: vec![json!({"seq":3,"kind":"task","payload":{"id":"t1","task":"u1","status":"approved","round":1,"feedback":{"summary":"accepted"}}})],
        idle: false,
        observer: false,
    });
    assert_eq!(app.task_request_id, issued + 1);
}

#[test]
fn checks_refresh_uses_existing_snapshot_and_updates_report_and_verdict() {
    let dir = test_tempdir();
    let listener = UnixListener::bind(test_socket(dir.path())).unwrap();
    let (mut app, updates) = App::test_app_with_client(Client::at(dir.path()));
    let server = thread::spawn(move || {
        for index in 0..3 {
            let (mut stream, _) = listener.accept().unwrap();
            let mut line = String::new();
            BufReader::new(stream.try_clone().unwrap())
                .read_line(&mut line)
                .unwrap();
            let request: serde_json::Value =
                serde_json::from_str::<Value>(&line).unwrap()["request"].clone();
            if index == 1 {
                assert_eq!(request["op"], "task_checks", "{request}");
                assert_eq!(request["conversation"], "test-conv");
                assert_eq!(request["plan"], "p1");
            }
            if index == 2 {
                assert_eq!(
                    request["op"], "task_checks",
                    "verdict must refresh its full record"
                );
            }
            let data = if index == 2 {
                json!({"id":"u1","round":1,"report":"updated report","verdict":{"coverage":{"V01":{"status":"ok","note":"accepted"}}},"checks":[]})
            } else if index == 0 {
                json!({"id":"u1","round":1,"report":"keep this report","checks":[]})
            } else {
                json!({"id":"u1","round":1,"report":"check refreshed report","checks":[{"id":"V01","status":"passed"}]})
            };
            writeln!(stream, "{}", json!({"data":data,"error":null})).unwrap();
        }
    });
    app.apply_update(Update::Events {
        conversation: app.conversation_key("test-conv"), generation: 1,
        events: vec![json!({"seq":1,"kind":"plan_proposed","payload":{"plan":"p1","tasks":[{"change_kind":"none","id":"t1","title":"Task"}]}}), json!({"seq":2,"kind":"task","payload":{"id":"t1","task":"u1","status":"working","round":1}})],
        idle: false,
        observer: false,
    });
    app.open_details("reviewer:t1".into());
    app.apply_update(updates.recv_timeout(Duration::from_secs(120)).unwrap());
    select_workbench_tab(&mut app, antislop::lean::tui::WorkbenchTab::Summary);
    app.apply_update(Update::Events {
        conversation: app.conversation_key("test-conv"),
        generation: 1,
        events: vec![json!({"seq":3,"kind":"check","payload":{"task":"u1","round":1}})],
        idle: false,
        observer: false,
    });
    app.apply_update(updates.recv_timeout(Duration::from_secs(120)).unwrap());
    let task = app.details.as_ref().unwrap().task.as_ref().unwrap();
    assert_eq!(task["report"], "check refreshed report");
    assert_eq!(task["checks"][0]["status"], "passed");
    app.apply_update(Update::Events {
        conversation: app.conversation_key("test-conv"), generation: 1,
        events: vec![json!({"seq":4,"kind":"task","payload":{"id":"t1","task":"u1","status":"approved","round":1}})],
        idle: false,
        observer: false,
    });
    app.apply_update(updates.recv_timeout(Duration::from_secs(120)).unwrap());
    server.join().unwrap();
    let task = app.details.as_ref().unwrap().task.as_ref().unwrap();
    assert_eq!(task["verdict"]["coverage"]["V01"]["note"], "accepted");
}

#[test]
fn task_replies_match_saved_conversation_plan_round_and_request_generation() {
    let mut app = App::test_app();
    app.view.plan = Some("plan-a".into());
    app.view.tasks.push(antislop::lean::tui::view::TaskRow {
        id: "t1".into(),
        round: 3,
        ..Default::default()
    });
    app.open_details("worker:t1".into());
    let request = app.task_request_id;
    let generation = app.generation;
    let conversation = app.conversation.clone();
    let conversation_key = app.active_conversation_key();
    let reply = |plan: &str, round, generation| Update::Task {
        documents: Default::default(),
        conversation: conversation_key.clone(),
        plan: Some(plan.into()),
        generation,
        request_id: request,
        key: "worker:t1".into(),
        round,
        task: json!({"round":round,"report":"saved response"}),
    };
    let mut wrong_payload_round = reply("plan-a", 3, generation);
    if let Update::Task { task, .. } = &mut wrong_payload_round {
        task["round"] = json!(4);
    }
    app.apply_update(wrong_payload_round);
    assert!(app.details.as_ref().unwrap().task.is_none());
    app.apply_update(reply("plan-a", 3, generation + 100));
    assert!(app.details.as_ref().unwrap().task.is_none());
    app.open("other-conversation".into());
    app.view.plan = Some("plan-b".into());
    app.view.tasks.push(antislop::lean::tui::view::TaskRow {
        id: "t1".into(),
        round: 1,
        ..Default::default()
    });
    app.apply_update(reply("plan-b", 3, generation));
    app.apply_update(reply("plan-a", 2, generation));
    assert!(
        app.conversation_states[&conversation_key]
            .details
            .as_ref()
            .unwrap()
            .task
            .is_none()
    );
    // The inactive conversation uses its own round, not the active one's.
    app.apply_update(reply("plan-a", 3, generation));
    assert_eq!(
        app.conversation_states[&conversation_key]
            .details
            .as_ref()
            .unwrap()
            .task
            .as_ref()
            .unwrap()["round"],
        3
    );
    app.open(conversation.clone());
    // A→B→A changes the poller's generation; the saved request remains valid.
    app.apply_update(reply("plan-a", 3, generation));
    assert_eq!(
        app.details.as_ref().unwrap().task.as_ref().unwrap()["report"],
        "saved response"
    );
}

#[test]
fn checks_three_rounds_ignore_reverse_ordered_old_replies() {
    let mut app = App::test_app();
    app.view.plan = Some("p1".into());
    app.view.tasks.push(antislop::lean::tui::view::TaskRow {
        id: "t1".into(),
        round: 1,
        ..Default::default()
    });
    app.open_details("reviewer:t1".into());
    select_workbench_tab(&mut app, antislop::lean::tui::WorkbenchTab::Summary);
    let mut issued = Vec::new();
    for round in 1..=3 {
        if round > 1 {
            app.apply_update(Update::Events {
                conversation:app.conversation_key("test-conv"), generation:1,
                events:vec![json!({"seq":round,"kind":"task","payload":{"id":"t1","task":"u1","status":"reviewing","round":round}})],
                idle:false,observer:false,
            });
        }
        issued.push((round, app.task_request_id));
        for &(reply_round, request_id) in issued.iter().rev() {
            app.apply_update(Update::Task {
        documents: Default::default(),
                conversation:app.conversation_key("test-conv"), plan:Some("p1".into()), generation:1,
                request_id, key:"reviewer:t1".into(), round:reply_round,
                task:json!({"round":reply_round,"checks":[{"id":format!("round-{reply_round}") }]}),
            });
        }
        assert_eq!(
            app.details.as_ref().unwrap().task.as_ref().unwrap()["checks"][0]["id"],
            format!("round-{round}")
        );
    }
}

#[test]
fn selection_at_minimum_terminal_with_real_ascii_and_no_color_environment() {
    use antislop::lean::tui::selection::TextSelection;
    use crossterm::event::{MouseButton, MouseEvent, MouseEventKind};
    if std::env::var_os("ANTISLOP_SELECTION_ENV_CHILD").is_none() {
        let output = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "selection_at_minimum_terminal_with_real_ascii_and_no_color_environment",
            ])
            .env("ANTISLOP_SELECTION_ENV_CHILD", "1")
            .env("NO_COLOR", "1")
            .env("ANTISLOP_ASCII", "1")
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stdout)
        );
        return;
    }
    let area = Rect::new(0, 0, 12, 5);
    let render = || {
        let mut buffer = Buffer::empty(area);
        for (y, row) in antislop::lean::tui::view::wrap("abcdefghij👩‍👩‍👧‍👦café", 12)
            .iter()
            .enumerate()
        {
            buffer.set_string(0, y as u16, row, Style::default().fg(Color::Red));
        }
        buffer
    };
    let mut selection = TextSelection::default();
    for _ in 0..2 {
        let mut buffer = render();
        selection.draw_scrolled(&mut buffer, Some(area), "wrapped".into(), 0);
        let mouse = |kind, column, row| MouseEvent {
            kind,
            column,
            row,
            modifiers: KeyModifiers::NONE,
        };
        selection.mouse(mouse(MouseEventKind::Down(MouseButton::Left), 11, 0));
        selection.mouse(mouse(MouseEventKind::Drag(MouseButton::Left), 3, 1));
        selection.mouse(mouse(MouseEventKind::Up(MouseButton::Left), 3, 1));
        selection.draw_scrolled(&mut buffer, Some(area), "wrapped".into(), 0);
        without_color(&mut buffer);
        in_ascii(&mut buffer);
        assert_eq!(selection.text().as_deref(), Some("👩‍👩‍👧‍👦\ncafé"));
        assert!(buffer[(10, 0)].modifier.contains(Modifier::REVERSED));
        assert_eq!(buffer[(10, 0)].fg, Color::Reset);
        let mut tiny = Buffer::empty(Rect::new(0, 0, 11, 4));
        selection.draw_scrolled(&mut tiny, None, "terminal-too-small".into(), 0);
        assert!(selection.text().is_none());
    }
}

#[test]
fn persistent_checks_fetch_failure_backs_off_and_does_not_repeat_notice() {
    let dir = test_tempdir();
    let (mut app, updates) = App::test_app_with_client(Client::at(dir.path()));
    app.view.plan = Some("p1".into());
    app.view.tasks.push(antislop::lean::tui::view::TaskRow {
        id: "t1".into(),
        round: 1,
        ..Default::default()
    });
    app.open_details("reviewer:t1".into());
    select_workbench_tab(&mut app, antislop::lean::tui::WorkbenchTab::Summary);
    let conv_key = app.conversation_key("test-conv");
    let batch = || Update::Events {
        conversation: conv_key.clone(),
        generation: 1,
        events: vec![],
        idle: false,
        observer: false,
    };
    app.apply_update(updates.recv_timeout(Duration::from_secs(120)).unwrap());
    assert!(app.notice.take().is_some());
    app.apply_update(batch());
    app.apply_update(updates.recv_timeout(Duration::from_secs(120)).unwrap());
    let issued = app.task_request_id;
    assert!(
        app.notice.is_none(),
        "the same failure must not re-raise a dismissed notice"
    );
    for _ in 0..100 {
        app.apply_update(batch());
    }
    assert_eq!(app.task_request_id, issued);
    assert!(updates.try_recv().is_err());
    app.details.as_mut().unwrap().fetch_retry_after = Some(Instant::now());
    app.apply_update(batch());
    assert_eq!(app.task_request_id, issued + 1);
    app.apply_update(Update::Task {
        documents: Default::default(),
        conversation: app.conversation_key("test-conv"),
        generation: 1,
        plan: Some("p1".into()),
        request_id: app.task_request_id,
        key: "reviewer:t1".into(),
        round: 1,
        task: json!({"id":"u1","round":1,"checks":[]}),
    });
    let details = app.details.as_ref().unwrap();
    assert_eq!(details.fetch_failures, 0);
    assert!(details.fetch_retry_after.is_none());
    assert!(details.fetch_error.is_none());
}

#[test]
fn vim_details_navigation_isolated_from_search_and_other_commands() {
    let mut app = App::test_app();
    app.details = Some(Details::new("worker:t1".into()));
    app.details.as_mut().unwrap().scroll = 50;
    app.key(KeyEvent::new(KeyCode::Char('g'), KeyModifiers::NONE));
    assert_eq!(app.details.as_ref().unwrap().scroll, 50);
    app.key(KeyEvent::new(KeyCode::Char('x'), KeyModifiers::NONE));
    app.key(KeyEvent::new(KeyCode::Char('g'), KeyModifiers::NONE));
    assert_eq!(
        app.details.as_ref().unwrap().scroll,
        50,
        "gg must be consecutive"
    );
    // The session tab shows a terminal; records are searched on the others.
    app.details
        .as_mut()
        .unwrap()
        .switch_tab(antislop::lean::tui::details::CONVERSATION);
    app.key(KeyEvent::new(KeyCode::Char('/'), KeyModifiers::NONE));
    for c in ['g', 'g', 'G'] {
        app.key(KeyEvent::new(KeyCode::Char(c), KeyModifiers::NONE));
    }
    assert_eq!(app.details.as_ref().unwrap().query, "ggG");
    app.key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
    app.key(KeyEvent::new(KeyCode::Char('g'), KeyModifiers::NONE));
    assert!(app.details.as_ref().unwrap().scroll == 0);
    app.details.as_mut().unwrap().scroll = 50;
    app.key(KeyEvent::new(KeyCode::Right, KeyModifiers::NONE));
    app.details.as_mut().unwrap().scroll = 20;
    app.key(KeyEvent::new(KeyCode::Char('g'), KeyModifiers::NONE));
    assert_eq!(
        app.details.as_ref().unwrap().scroll,
        20,
        "tab change clears the prefix"
    );
    app.key(KeyEvent::new(KeyCode::Char('g'), KeyModifiers::NONE));
    assert_eq!(app.details.as_ref().unwrap().scroll, 0);
    app.key(KeyEvent::new(KeyCode::Char('G'), KeyModifiers::NONE));
    assert_eq!(app.details.as_ref().unwrap().scroll, usize::MAX);
    app.key(KeyEvent::new(KeyCode::Down, KeyModifiers::NONE)); // no overflow before redraw
}

#[test]
fn configuration_provider_and_route_structural_edits_round_trip() {
    use antislop::lean::tui::config::ConfigEditor;
    for (section, name) in [("providers", "claude"), ("routing", "research")] {
        let mut config = include_str!("../examples/antislop.toml")
            .parse::<toml_edit::DocumentMut>()
            .unwrap();
        if section == "providers" {
            for provider in ["claude", "gemini", "opencode", "pi"] {
                config["providers"]
                    .as_table_like_mut()
                    .unwrap()
                    .remove(provider);
            }
        } else if section == "routing" {
            config["routing"]
                .as_table_like_mut()
                .unwrap()
                .remove("research");
        }
        let source = config.to_string();
        let mut editor = ConfigEditor::new(&source, "antislop.toml".into()).unwrap();
        editor.selected = editor
            .fields
            .iter()
            .position(|f| f.path[0] == section)
            .unwrap();
        editor.key(KeyEvent::new(KeyCode::Char('n'), KeyModifiers::CONTROL));
        assert!(editor.status.contains(name));
        editor.key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
        assert_eq!(editor.fields[editor.selected].path[1], name);
        let saved = editor.source().unwrap();
        let config = antislop::config::Config::from_toml(&saved).unwrap();
        if section == "providers" {
            let provider = &config.providers[&antislop::config::ProviderKind::Claude];
            assert_eq!(provider.binary, std::path::PathBuf::from("claude"));
            assert!(provider.args.is_empty());
            assert!(provider.command.is_none());
        } else {
            let route = &config.routing[&antislop::config::WorkKind::Research];
            let first_profile = editor
                .fields
                .iter()
                .find(|f| f.path[0] == "profiles")
                .unwrap()
                .path[1]
                .clone();
            assert_eq!(route.executor, first_profile);
            assert_eq!(route.reviewer, first_profile);
        }
        let mut loaded = ConfigEditor::new(&saved, "antislop.toml".into()).unwrap();
        loaded.selected = loaded
            .fields
            .iter()
            .position(|f| f.path[0] == section && f.path[1] == name)
            .unwrap();
        loaded.key(KeyEvent::new(KeyCode::Char('d'), KeyModifiers::CONTROL));
        let saved = loaded.source().unwrap();
        let loaded = ConfigEditor::new(&saved, "antislop.toml".into()).unwrap();
        assert!(
            !loaded
                .fields
                .iter()
                .any(|f| f.path[0] == section && f.path[1] == name)
        );
    }
}

#[test]
fn configuration_invalid_structural_deletion_preserves_draft_and_marks_field() {
    use antislop::lean::tui::config::ConfigEditor;
    for (section, name) in [
        ("providers", "agy"),
        ("routing", "testing"),
        ("routing", "orchestration"),
    ] {
        let mut editor = ConfigEditor::new(
            include_str!("../examples/antislop.toml"),
            "antislop.toml".into(),
        )
        .unwrap();
        editor.selected = editor
            .fields
            .iter()
            .position(|f| f.path[0] == section && f.path[1] == name)
            .unwrap();
        editor.key(KeyEvent::new(KeyCode::Char('d'), KeyModifiers::CONTROL));
        let draft: Vec<_> = editor
            .fields
            .iter()
            .map(|f| (f.path.clone(), f.input.text.clone()))
            .collect();
        assert!(editor.source().is_none());
        let error = editor.fields[editor.selected].error.as_deref().unwrap();
        match (section, name) {
            ("providers", _) => assert!(
                error.contains("profile refers to an unconfigured provider"),
                "{error}"
            ),
            ("routing", "testing") => assert!(
                error.contains("rigor teams need testing work")
                    && error.contains("add a [routing.testing] table"),
                "{error}"
            ),
            ("routing", "orchestration") => {
                assert_eq!(error, "Cannot remove routing.orchestration.")
            }
            _ => unreachable!(),
        }
        assert_eq!(
            editor.fields.iter().filter(|f| f.error.is_some()).count(),
            1
        );
        assert!(editor.is_dirty());
        assert_eq!(
            draft,
            editor
                .fields
                .iter()
                .map(|f| (f.path.clone(), f.input.text.clone()))
                .collect::<Vec<_>>()
        );
        assert!(
            !editor
                .fields
                .iter()
                .any(|f| f.path[0] == section && f.path[1] == name)
        );
    }
}

#[test]
fn configuration_sparse_routes_and_empty_providers_can_be_restored() {
    use antislop::lean::tui::config::ConfigEditor;
    let mut doc = include_str!("../examples/antislop.toml")
        .parse::<toml_edit::DocumentMut>()
        .unwrap();
    for kind in ["orchestration", "research", "implementation", "writing"] {
        doc["routing"].as_table_like_mut().unwrap().remove(kind);
    }

    let mut editor = ConfigEditor::new(&doc.to_string(), "antislop.toml".into()).unwrap();
    editor.selected = editor
        .fields
        .iter()
        .position(|f| f.path[0] == "routing")
        .unwrap();
    editor.key(KeyEvent::new(KeyCode::Char('n'), KeyModifiers::CONTROL));
    assert!(editor.status.contains("orchestration"));
    editor.key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
    let restored = antislop::config::Config::from_toml(&editor.source().unwrap()).unwrap();
    let route = &restored.routing[&antislop::config::WorkKind::Orchestration];
    assert_eq!(route.executor, restored.orchestrator.profile);
    assert!(restored.profiles.contains_key(&route.reviewer));
    editor.fields.retain(|f| f.path[0] != "providers");
    editor.selected = 0;
    editor.key(KeyEvent::new(KeyCode::Char('n'), KeyModifiers::CONTROL));
    assert!(editor.status.contains("providers"));
    editor.key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
    assert!(editor.fields.iter().any(|f| f.path[0] == "providers"));
}

#[test]
fn configuration_kind_picker_includes_every_missing_kind() {
    use antislop::config::{Config, ProviderKind};
    use antislop::lean::tui::config::ConfigEditor;
    use std::collections::BTreeSet;

    let source = include_str!("../examples/antislop.toml");
    let mut provider_doc = source.parse::<toml_edit::DocumentMut>().unwrap();
    for missing in ["claude", "gemini", "opencode", "pi"] {
        provider_doc["providers"]
            .as_table_like_mut()
            .unwrap()
            .remove(missing);
    }
    let provider_source = provider_doc.to_string();
    // With only agy and codex configured, each other supported provider must
    // be offered, including the final declared variant, with usable defaults.
    for (index, name) in ["claude", "gemini", "opencode", "pi"]
        .into_iter()
        .enumerate()
    {
        let mut editor = ConfigEditor::new(&provider_source, "antislop.toml".into()).unwrap();
        editor.selected = editor
            .fields
            .iter()
            .position(|f| f.path[0] == "providers")
            .unwrap();
        editor.key(KeyEvent::new(KeyCode::Char('n'), KeyModifiers::CONTROL));
        for _ in 0..index {
            editor.key(KeyEvent::new(KeyCode::Tab, KeyModifiers::NONE));
        }
        assert!(
            editor
                .status
                .starts_with(&format!("Add providers: {name}  "))
        );
        editor.key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
        let config = Config::from_toml(&editor.source().unwrap()).unwrap();
        let kind: ProviderKind = serde_json::from_value(json!(name)).unwrap();
        let provider = &config.providers[&kind];
        assert_eq!(provider.binary, std::path::PathBuf::from(name));
        assert!(provider.args.is_empty());
        assert!(provider.command.is_none());
    }

    // Required rigor routes stay configured; every optional missing route is
    // offered, including the advisory ui_design kind the config exposes.
    let expected: BTreeSet<String> = [
        "orchestration",
        "research",
        "implementation",
        "writing",
        "ui_design",
    ]
    .into_iter()
    .map(str::to_owned)
    .collect();
    let mut doc = source.parse::<toml_edit::DocumentMut>().unwrap();
    for kind in &expected {
        doc["routing"].as_table_like_mut().unwrap().remove(kind);
    }

    let mut editor = ConfigEditor::new(&doc.to_string(), "antislop.toml".into()).unwrap();
    editor.selected = editor
        .fields
        .iter()
        .position(|f| f.path[0] == "routing")
        .unwrap();
    editor.key(KeyEvent::new(KeyCode::Char('n'), KeyModifiers::CONTROL));
    let initial_status = editor.status.clone();
    let mut offered = BTreeSet::new();
    for _ in 0..expected.len() {
        let name = editor
            .status
            .strip_prefix("Add routing: ")
            .unwrap()
            .split("  ")
            .next()
            .unwrap();
        assert!(offered.insert(name.to_owned()), "duplicate route: {name}");
        editor.key(KeyEvent::new(KeyCode::Tab, KeyModifiers::NONE));
    }
    assert_eq!(offered, expected);
    assert_eq!(
        editor.status, initial_status,
        "cycle must contain exactly all kinds"
    );
    editor.key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
    assert!(
        !editor.is_dirty(),
        "browsing and cancelling must preserve the draft"
    );
}

#[test]
fn inspector_round_navigation_and_role_drafts_survive_reopening() {
    use antislop::lean::tui::view::TaskRow;
    let mut app = App::test_app();
    app.view.plan = Some("plan".into());
    let uuid = uuid::Uuid::new_v4().to_string();
    app.view.tasks.push(TaskRow {
        id: "t1".into(),
        uuid: Some(uuid.clone()),
        round: 2,
        reviewer_summary: Some("Review".into()),
        ..Default::default()
    });
    app.open_details("worker:t1".into());
    {
        let details = app.details.as_mut().unwrap();
        details.available_rounds = vec![1, 2];
        details.task = Some(json!({"round":2,"id":uuid}));
    }
    app.key(KeyEvent::new(KeyCode::Char('i'), KeyModifiers::NONE));
    app.paste("worker 👩‍💻e\u{301}");
    app.key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
    app.key(KeyEvent::new(KeyCode::Char('W'), KeyModifiers::NONE));
    app.key(KeyEvent::new(KeyCode::Char('i'), KeyModifiers::NONE));
    app.paste("reviewer draft");
    app.details.as_mut().unwrap().available_rounds = vec![1, 2];
    app.details.as_mut().unwrap().task = Some(json!({"round":2,"id":uuid}));
    let details = app.details.as_ref().unwrap();
    let worker = (app.active_conversation_key(), format!("worker:{uuid}"));
    let reviewer = (app.active_conversation_key(), format!("reviewer:{uuid}"));
    assert_eq!(
        details.drafts.borrow()[&worker].input.text,
        "worker 👩‍💻e\u{301}"
    );
    assert_eq!(
        details.drafts.borrow()[&reviewer].input.text,
        "reviewer draft"
    );
    app.key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
    app.key(KeyEvent::new(KeyCode::Char(','), KeyModifiers::NONE));
    assert_eq!(app.details.as_ref().unwrap().selected_round, Some(1));
    app.key(KeyEvent::new(KeyCode::Tab, KeyModifiers::NONE));
    assert_eq!(app.details.as_ref().unwrap().selected_round, Some(1));
    app.key(KeyEvent::new(KeyCode::Char(','), KeyModifiers::NONE));
    assert_eq!(app.details.as_ref().unwrap().selected_round, Some(1));
    app.key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
    app.open_details("worker:t1".into());
    let details = app.details.as_ref().unwrap();
    assert_eq!(details.selected_round, None);
    assert_eq!(
        details.drafts.borrow()[&worker].input.text,
        "worker 👩‍💻e\u{301}"
    );
    assert_eq!(
        details.drafts.borrow()[&reviewer].input.text,
        "reviewer draft"
    );
}

#[test]
fn inspection_fetches_are_serialized_and_changes_during_a_fetch_are_not_lost() {
    let mut app = App::test_app();
    app.apply_update(Update::Events {conversation:app.conversation_key("test-conv"),generation:1,events:vec![json!({"seq":1,"kind":"plan_proposed","payload":{"plan":"p1","tasks":[{"change_kind":"none","id":"t1","title":"Task"}]}}),json!({"seq":2,"kind":"task","payload":{"id":"t1","task":"u1","status":"working","round":1}})],idle:false,observer:false,});
    app.open_details("reviewer:t1".into());
    select_workbench_tab(&mut app, antislop::lean::tui::WorkbenchTab::Summary);
    let issued = app.task_request_id;
    for seq in 3..10 {
        app.apply_update(Update::Events {
            conversation: app.conversation_key("test-conv"),
            generation: 1,
            events: vec![json!({"seq":seq,"kind":"check","payload":{"task":"u1","round":1}})],
            idle: false,
            observer: false,
        });
    }
    assert_eq!(
        app.task_request_id, issued,
        "one transfer remains in flight"
    );
    app.apply_update(Update::Task {
        documents: Default::default(),
        conversation: app.conversation_key("test-conv"),
        plan: Some("p1".into()),
        generation: 1,
        request_id: issued,
        key: "reviewer:t1".into(),
        round: 1,
        task: json!({"id":"u1","round":1,"checks":[]}),
    });
    assert_eq!(
        app.task_request_id,
        issued + 1,
        "one follow-up fetch incorporates all arrivals"
    );
}

#[test]
fn inspector_delivery_failure_before_send_receipt_remains_visible_until_delivery() {
    use antislop::lean::tui::details::Composer;
    let mut app = App::test_app();
    app.open_details("orchestrator".into());
    let drafts = std::rc::Rc::clone(&app.details.as_ref().unwrap().drafts);
    let recipient = "worker:task-uuid".to_owned();
    let key = (app.conversation_key("test-conv"), recipient.clone());
    let operation = uuid::Uuid::new_v4().to_string();
    let text = "full draft 👩‍💻".to_owned();
    drafts.borrow_mut().insert(
        key.clone(),
        Composer {
            input: InputBuffer::with_text(text.clone()),
            sending: true,
            operation: Some(operation.clone()),
            address: Some(recipient.clone()),
            sent_text: Some(text.clone()),
            ..Default::default()
        },
    );
    app.apply_update(Update::Events {conversation:app.conversation_key("test-conv"),generation:1,events:vec![json!({"seq":1,"kind":"mail_delivery_failed","payload":{"recipient":recipient,"ids":[7],"reason":"authentication required"}})],idle:true,observer:false,});
    app.apply_update(Update::AgentMessage {
        conversation: app.conversation_key("test-conv"),
        recipient: recipient.clone(),
        operation,
        text: text.clone(),
        result: Ok(json!({"mail":7,"state":"queued"})),
    });
    assert!(
        drafts.borrow()[&key]
            .error
            .as_ref()
            .unwrap()
            .contains("authentication required")
    );
    assert_eq!(drafts.borrow()[&key].sent_text.as_ref(), Some(&text));
    app.apply_update(Update::Events {
        conversation: app.conversation_key("test-conv"),
        generation: 1,
        events: vec![json!({"seq":2,"kind":"mail_delivered","payload":{"ids":[7]}})],
        idle: true,
        observer: false,
    });
    assert!(drafts.borrow()[&key].error.is_none());
    assert_eq!(drafts.borrow()[&key].delivery.as_deref(), Some("delivered"));
}

#[test]
fn inspector_receipt_uses_delivery_state_from_its_own_conversation() {
    use antislop::lean::tui::details::Composer;
    let mut app = App::test_app();
    app.open_details("orchestrator".into());
    let drafts = std::rc::Rc::clone(&app.details.as_ref().unwrap().drafts);
    let operation = uuid::Uuid::new_v4().to_string();
    let key = (
        app.conversation_key("another-conversation"),
        "orchestrator".to_owned(),
    );
    drafts.borrow_mut().insert(
        key.clone(),
        Composer {
            operation: Some(operation.clone()),
            sending: true,
            ..Default::default()
        },
    );
    app.view.messages.push(antislop::lean::tui::MessageEntry {
        id: "7".into(),
        sent_at: None,
        sender: "user".into(),
        target: "orchestrator".into(),
        state: "delivered".into(),
        text: "unrelated".into(),
        kind: "agent_work".into(),
    });
    app.apply_update(Update::AgentMessage {
        conversation: key.0.clone(),
        recipient: key.1.clone(),
        operation,
        text: "sent".into(),
        result: Ok(json!({"mail":7,"state":"queued"})),
    });
    assert_eq!(drafts.borrow()[&key].delivery.as_deref(), Some("queued"));
    let operation = uuid::Uuid::new_v4().to_string();
    {
        let mut drafts = drafts.borrow_mut();
        let composer = drafts.get_mut(&key).unwrap();
        composer.operation = Some(operation.clone());
        composer.sending = true;
        composer.address = Some(key.1.clone());
    }
    app.apply_update(Update::Events {conversation:key.0.clone(),generation:1,events:vec![json!({"seq":9,"kind":"mail_delivered","payload":{"recipient":"orchestrator","ids":[9,10]}})],idle:true,observer:false,});
    app.apply_update(Update::AgentMessage {
        conversation: key.0.clone(),
        recipient: key.1.clone(),
        operation,
        text: "sent".into(),
        result: Ok(json!({"mail":9,"state":"queued"})),
    });
    assert_eq!(drafts.borrow()[&key].delivery.as_deref(), Some("delivered"));
}

#[test]
fn drawn_header_prefers_projected_session_branch_to_active_project_branch() {
    let dir = test_tempdir();
    assert!(
        std::process::Command::new("git")
            .args(["init", "-b", "feature/repo-branch"])
            .current_dir(dir.path())
            .output()
            .unwrap()
            .status
            .success()
    );
    let mut app = App::test_app();
    let project = antislop::lean::tui::workspace::ProjectConn::new(
        dir.path().to_path_buf(),
        app.client.clone(),
    );
    assert_eq!(project.branch.as_deref(), Some("feature/repo-branch"));
    let project_name = project.name.clone();
    app.projects.push(project);
    app.view.apply(&json!({
        "seq": 1,
        "kind": "session_started",
        "payload": {"branch": "feature/session-start"}
    }));

    let mut terminal = Terminal::new(TestBackend::new(120, 40)).unwrap();
    let mut draw_identity = |app: &mut App| {
        terminal.draw(|frame| app.draw(frame)).unwrap();
        let buffer = terminal.backend().buffer();
        (0..buffer.area.width)
            .map(|x| buffer[(x, 1)].symbol())
            .collect::<String>()
    };
    let projected = draw_identity(&mut app);
    assert!(
        projected.contains(&format!(
            "> antislop  {project_name}  feature/session-start"
        )),
        "{projected}"
    );
    assert!(!projected.contains("feature/repo-branch"), "{projected}");

    app.view.session_branch = None;
    let fallback = draw_identity(&mut app);
    assert!(
        fallback.contains(&format!("> antislop  {project_name}  feature/repo-branch")),
        "{fallback}"
    );
    assert!(!fallback.contains("feature/session-start"), "{fallback}");
}

fn dashboard_screen(
    width: u16,
    height: u16,
    tab: usize,
    setup: impl FnOnce(&mut Details),
) -> String {
    use antislop::lean::tui::view::{Agent, View};
    let ev = |seq: u64, kind: &str, payload: Value| json!({"seq": seq, "kind": kind, "payload": payload});
    let mut view = View::default();
    view.apply(&ev(
        1,
        "plan_proposed",
        json!({"plan": "p1", "tasks": [
            {"change_kind":"none","id": "t1", "title": "Store", "summary": "Fix the storage path.",
             "acceptance_criteria":[{"id":"C1","text":"The task goal is verified"}],"goal": "Make the storage layer atomic.\nNever lose a write on crash.",
             "reviewer": {"summary": "Check it.", "focus": "Crash safety.",
                          "risks": ["Torn writes", "Lock inversion"]}},
            {"change_kind":"none","id": "t2", "title": "API", "depends_on": ["t1"]}
        ]}),
    ));
    view.apply(&ev(
        2,
        "task",
        json!({"id": "t1", "task": "u1", "status": "reviewing", "round": 2, "feedback": null}),
    ));
    view.agents.insert(
        "worker:t1".into(),
        Agent {
            provider: "codex".into(),
            model: Some("gpt".into()),
            turns: 2,
            reported: 2,
            tokens_in: Some(12_300),
            tokens_out: Some(4_000),
            busy_ms: 192_000,
            ..Agent::default()
        },
    );
    view.agents.insert(
        "reviewer:t1".into(),
        Agent {
            running: true,
            provider: "claude".into(),
            activity: "reading src/store.rs".into(),
            ..Agent::default()
        },
    );
    let key = if tab == antislop::lean::tui::details::REVIEWER {
        "reviewer:t1"
    } else {
        "worker:t1"
    };
    let mut details = Details::new(key.into());
    details.tab = tab;
    details.task = Some(json!({
        "id": "u1", "round": 2, "report": "Wrapped writes in a transaction.",
        "spec": {"id": "t1", "title": "Store", "acceptance_criteria":[{"id":"C1","text":"The task goal is verified"}],"goal": "g", "change_kind": "code", "kind": "implementation",

                 "reviewer": {"summary": "Crash safety."}},
        "checks": [{"id": "R1", "state": "settled", "status": "issue", "note": "fsync missing"},
                   {"id": "R2", "state": "checking"}],
        "verdict": {"findings": [{"severity": "high", "issue": "No fsync before rename",
                                   "where": "src/store.rs:42"}]}
    }));
    let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
    // The first draw tells the dashboard which cards it has.
    terminal.draw(|frame| details.draw(frame, &view)).unwrap();
    setup(&mut details);
    terminal.draw(|frame| details.draw(frame, &view)).unwrap();
    let buffer = terminal.backend().buffer();
    (0..height)
        .map(|y| {
            (0..width)
                .map(|x| buffer[(x, y)].symbol())
                .collect::<String>()
                .trim_end()
                .to_owned()
        })
        .collect::<Vec<_>>()
        .join("\n")
}

#[test]
fn the_task_dashboard_shows_the_story_of_a_task_and_folds_on_demand() {
    use antislop::lean::tui::details::REVIEWER;
    // Reviewer section: what it checks and what it found, beside its terminal.
    let wide = dashboard_screen(140, 40, REVIEWER, |_| {});
    for needle in [
        "REVIEWING r2",
        "[Reviewer]",
        "Review",
        "Torn writes",
        "Checks",
        "12.3k in / 4.0k out",
        "Session · reviewer",
    ] {
        assert!(wide.contains(needle), "{needle}\n{wide}");
    }
    assert!(!wide.contains("Make the storage layer atomic"), "{wide}");
    let findings = dashboard_screen(140, 40, REVIEWER, |details| details.dash_jump(true));
    assert!(findings.contains("No fsync before rename"), "{findings}");
    assert!(findings.contains("src/store.rs:42"), "{findings}");
    // Worker section: the assignment, beside the worker's terminal.
    let worker = dashboard_screen(140, 40, 0, |_| {});
    for needle in [
        "[Worker]",
        "Goal",
        "Make the storage layer atomic",
        "C1: The task goal is verified",
        "Session · worker",
    ] {
        assert!(worker.contains(needle), "{needle}\n{worker}");
    }
    assert!(!worker.contains("Torn writes"), "{worker}");
    // Tall but narrow: info above the terminal. Enter folds the Goal card.
    let stacked = dashboard_screen(100, 40, 0, |_| {});
    assert!(
        stacked.contains("Make the storage layer atomic"),
        "{stacked}"
    );
    assert!(stacked.contains("Session · worker"), "{stacked}");
    // Goal opens whole, so one Enter folds it.
    let folded = dashboard_screen(100, 40, 0, |details| details.dash_cycle());
    assert!(!folded.contains("Never lose a write"), "{folded}");
    // Neither wide nor tall: `m` swaps terminal and info.
    let small = dashboard_screen(100, 24, 0, |_| {});
    assert!(small.contains("Attaching terminal"), "{small}");
    let swapped = dashboard_screen(100, 24, 0, |details| details.show_info = true);
    assert!(
        swapped.contains("Make the storage layer atomic"),
        "{swapped}"
    );
    // Tiny terminals never panic.
    for (w, h) in [(12, 5), (24, 6), (40, 8)] {
        dashboard_screen(w, h, 0, |_| {});
        dashboard_screen(w, h, REVIEWER, |_| {});
    }
}

#[test]
fn an_orchestrator_dashboard_shows_what_it_is_doing() {
    use antislop::lean::tui::view::{Agent, View};
    let mut view = View::default();
    view.agents.insert(
        "orchestrator".into(),
        Agent {
            running: true,
            provider: "claude".into(),
            model: Some("opus".into()),
            activity: "drafting the plan".into(),
            ..Agent::default()
        },
    );
    let mut details = Details::new("orchestrator".into());
    details.show_info = true;
    let mut terminal = Terminal::new(TestBackend::new(100, 24)).unwrap();
    terminal.draw(|frame| details.draw(frame, &view)).unwrap();
    let buffer = terminal.backend().buffer();
    let screen = (0..24)
        .map(|y| {
            (0..100)
                .map(|x| buffer[(x, y)].symbol())
                .collect::<String>()
        })
        .collect::<Vec<_>>()
        .join("\n");
    for needle in [
        "Now",
        "running",
        "drafting the plan",
        "Agents",
        "claude · opus",
    ] {
        assert!(screen.contains(needle), "{needle}\n{screen}");
    }
}

fn scoped(query: &str) -> antislop::lean::tui::Scope {
    antislop::lean::tui::Scope {
        query: Some(query.to_owned()),
        ..Default::default()
    }
}

/// The graph with every finished card unfolded, for tests of card slots.
fn open_cards(
    view: &antislop::lean::tui::view::View,
    grouping: antislop::lean::tui::graph::GroupingMode,
) -> antislop::lean::tui::graph::Graph {
    let toggled = view
        .tasks
        .iter()
        .filter(|task| {
            matches!(
                task.status.as_str(),
                "approved" | "skipped" | "cancelled" | "revised"
            )
        })
        .map(|task| task.id.clone())
        .collect();
    antislop::lean::tui::graph::Graph::new_with_options(view, None, &toggled, grouping)
}

#[test]
fn domain_cockpit_flow_editor_linking_and_direct_execution_round_trip() {
    let dir = test_tempdir();
    let sock_path = test_socket(dir.path());
    let listener = UnixListener::bind(&sock_path).unwrap();
    let (tx, requests) = mpsc::channel::<Value>();

    let handle = thread::spawn(move || {
        for _ in 0..3 {
            let (stream, _) = listener.accept().unwrap();
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            let mut line = String::new();
            reader.read_line(&mut line).unwrap();
            let parsed: Value = serde_json::from_str::<Value>(&line).unwrap()["request"].clone();
            tx.send(parsed).unwrap();

            let mut writer = stream;
            let _ = writer.write_all(b"{\"data\":{\"status\":\"applied\"},\"error\":null}\n");
            let _ = writer.flush();
        }
    });

    let client = Client::at(dir.path());
    let (mut app, rx_updates) = App::test_app_with_client(client);
    app.view.apply(&json!({
        "seq": 1,
        "kind": "plan_proposed",
        "payload": {
            "plan": "p1",
            "tasks": [
                {
                    "id": "t1",
                    "title": "Build parser",
                    "acceptance_criteria":[{"id":"C1","text":"The task goal is verified"}],"goal": "Implement parser",
                    "kind": "implementation",
                    "change_kind": "code",

                    "depends_on": []
                },
                {
                    "id": "t2",
                    "title": "Add CLI flags",
                    "acceptance_criteria":[{"id":"C1","text":"The task goal is verified"}],"goal": "Wire CLI flags",
                    "kind": "implementation",
                    "change_kind": "code",

                    "depends_on": ["t1"]
                }
            ]
        }
    }));

    // 1. The orchestrator has not selected rigor yet; manual switching sends select_team over daemon socket
    assert_eq!(
        app.view.active_rigor(),
        antislop::lean::tasks::Team::Feature
    );
    assert_eq!(app.view.rigor_label(), "orchestrator deciding");
    app.run_workflow(Command::SelectTeam(antislop::lean::tasks::Team::Feature));
    let req1 = requests.recv_timeout(Duration::from_secs(120)).unwrap();
    assert_eq!(req1["op"], "select_team");
    assert_eq!(req1["team"], "feature");

    // 2. Visual edge linking (`l` on t1, then move to t2 and press Enter) sends Fast-Path revise_plan
    app.set_focus(Focus::Graph);
    app.selected = "worker:t1".into();
    app.key(KeyEvent::new(KeyCode::Char('l'), KeyModifiers::NONE));
    assert_eq!(app.graph_link_source.as_deref(), Some("t1"));
    app.selected = "worker:t2".into();
    app.key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
    app.key(KeyEvent::new(KeyCode::Char('y'), KeyModifiers::NONE));
    assert!(app.graph_link_source.is_none());

    let req2 = requests.recv_timeout(Duration::from_secs(120)).unwrap();
    assert_eq!(req2["op"], "revise_plan");
    assert_eq!(req2["request_ai_review"], false);
    assert!(req2.get("allow_uncovered").is_none());
    assert_eq!(req2["revision"]["tasks"][0]["id"], "t2");
    assert_eq!(req2["revision"]["tasks"][0]["depends_on"], json!([]));
    let _ = rx_updates.recv_timeout(Duration::from_secs(120));

    // 3. Direct execution (`/direct`) sends `/direct ...` message over daemon socket
    app.set_focus(Focus::Chat);
    app.navigation.focus = NavigationFocus::Composer;
    app.input = InputBuffer::with_text("Fix typo in config");
    app.run_workflow(Command::DirectExecute);
    let req3 = requests.recv_timeout(Duration::from_secs(120)).unwrap();
    assert_eq!(req3["op"], "send");
    assert_eq!(req3["text"], "/direct Fix typo in config");

    handle.join().unwrap();
}

// Drive the public input boundary, rather than changing the standalone Details
// selection underneath an active Workbench.
fn select_workbench_tab(app: &mut App, tab: antislop::lean::tui::WorkbenchTab) {
    assert_eq!(app.navigation.screen, Screen::Workbench);
    let mut visited = std::collections::HashSet::new();
    while visited.insert(app.navigation.presentation().tab) {
        if app.navigation.presentation().tab == tab {
            return;
        }
        app.key(KeyEvent::new(KeyCode::Right, KeyModifiers::SHIFT));
    }
    assert_eq!(app.navigation.presentation().tab, tab);
}

#[test]
fn retained_details_visibility_includes_layout_before_attachment() {
    let visible: fn(&Details) -> bool = Details::terminal_visible;
    let mut details = Details::new("worker:t1".into());
    details.native_areas = [Rect::default(); 2];
    details.tab = 0;
    details.show_info = false;
    details.split = false;
    assert!(
        visible(&details),
        "overview requests a terminal before allocation"
    );
    details.show_info = true;
    assert!(!visible(&details));
    details.split = true;
    assert!(visible(&details));
    details.tab = antislop::lean::tui::details::CONVERSATION;
    assert!(
        !visible(&details),
        "conversation does not request the overview terminal fallback"
    );
    details.native_areas[1] = Rect::new(0, 0, 10, 2);
    assert!(visible(&details), "allocated area is an independent branch");
}

#[test]
fn retained_theme_helpers_remain_public_and_respect_modes() {
    let checkbox: fn(&Theme, &str) -> String = Theme::checkbox;
    let warn: fn(&Theme) -> Style = Theme::warn;
    let purple: fn(&Theme) -> Style = Theme::purple;
    for color in [false, true] {
        for ascii in [false, true] {
            let theme = Theme::new(color, ascii);
            assert_eq!(checkbox(&theme, "queued"), "[ ]");
            assert_eq!(
                checkbox(&theme, "completed"),
                if ascii { "[x]" } else { "[✓]" }
            );
            assert!(!warn(&theme).add_modifier.contains(Modifier::BOLD));
            assert_eq!(
                theme.warning().add_modifier.contains(Modifier::BOLD),
                !color,
                "warning adds emphasis in monochrome mode"
            );
            assert_eq!(warn(&theme).fg.is_some(), color);
            assert_eq!(purple(&theme).fg.is_some(), color);
            if color {
                assert_ne!(warn(&theme), purple(&theme));
            }
        }
    }
}

fn draw_chrome_header(app: &mut App, width: u16, height: u16) -> (Buffer, String) {
    let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
    terminal.draw(|frame| app.draw(frame)).unwrap();
    let buffer = terminal.backend().buffer().clone();
    let header_y = u16::from(height >= 30);
    let header: String = (0..width).map(|x| buffer[(x, header_y)].symbol()).collect();
    (buffer, header)
}

#[test]
fn observer_badge_renders_and_clears_in_chrome_header() {
    const CHILD: &str = "ANTISLOP_OBSERVER_COLOR_CHILD";
    if std::env::var_os(CHILD).is_none() {
        let output = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "observer_badge_renders_and_clears_in_chrome_header",
            ])
            .env(CHILD, "1")
            .env("LC_ALL", "en_US.UTF-8")
            .env_remove("NO_COLOR")
            .env_remove("ANTISLOP_ASCII")
            .output()
            .unwrap();
        let child = format!(
            "{}{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        assert!(output.status.success(), "{child}");
        assert!(child.contains("1 passed"), "{child}");
        return;
    }

    let theme = Theme::new(true, false);
    let mut app = App::test_app();
    app.navigation.screen = Screen::Graph;
    app.apply_update(Update::Events {
        conversation: app.active_conversation_key(),
        generation: app.generation,
        events: vec![],
        idle: true,
        observer: true,
    });
    assert!(app.observer);

    let (buffer, header) = draw_chrome_header(&mut app, 100, 12);
    let badge = "observer · ready · 00:00";
    let start_col = header
        .find(badge)
        .unwrap_or_else(|| panic!("expected observer badge in header: {header:?}"));
    let x_start = header[..start_col].chars().count() as u16;
    for offset in 0..badge.chars().count() as u16 {
        let cell = &buffer[(x_start + offset, 0)];
        assert_eq!(
            cell.fg,
            theme.warning().fg.unwrap(),
            "observer badge cell {offset} should use theme.warning()"
        );
    }

    app.apply_update(Update::Events {
        conversation: app.active_conversation_key(),
        generation: app.generation,
        events: vec![],
        idle: true,
        observer: false,
    });
    assert!(!app.observer);

    let (buffer, header) = draw_chrome_header(&mut app, 100, 12);
    assert!(
        !header.contains("observer"),
        "observer prefix must clear when observer=false: {header:?}"
    );
    let normal = "ready · 00:00";
    let start_col = header
        .find(normal)
        .unwrap_or_else(|| panic!("expected normal status in header: {header:?}"));
    let x_start = header[..start_col].chars().count() as u16;
    for offset in 0..normal.chars().count() as u16 {
        let cell = &buffer[(x_start + offset, 0)];
        assert_eq!(
            cell.fg,
            theme.accent().fg.unwrap(),
            "normal status cell {offset} should use theme.accent()"
        );
    }
}

#[test]
fn observer_badge_compact_width_fallback_in_chrome_header() {
    let mut app = App::test_app();
    app.navigation.screen = Screen::Graph;
    app.observer = true;
    app.view.idle = true;

    // Width < 40 has zero horizontal inset, so chrome::brand sees area.width == terminal width.
    // "observer · ready · 00:00" has width 24 -> fits at 24 + 13 = 37.
    let (_, wide_edge) = draw_chrome_header(&mut app, 37, 12);
    assert!(
        wide_edge.contains("observer")
            && wide_edge.contains("ready")
            && wide_edge.contains("00:00"),
        "width 37 should render full observer status: {wide_edge:?}"
    );

    // Width 36 < 37 falls back to compact "observer" badge (threshold 8 + 13 = 21).
    let (_, compact_upper) = draw_chrome_header(&mut app, 36, 12);
    assert!(
        compact_upper.contains("observer"),
        "width 36 should fall back to compact observer badge: {compact_upper:?}"
    );
    assert!(
        !compact_upper.contains("ready") && !compact_upper.contains("00:00"),
        "width 36 compact fallback should omit state/clock: {compact_upper:?}"
    );

    // Exact compact threshold: "observer".len() + 13 == 21.
    let (_, compact_lower) = draw_chrome_header(&mut app, 21, 12);
    assert!(
        compact_lower.contains("observer"),
        "width 21 should render compact observer badge: {compact_lower:?}"
    );

    // Below compact threshold: right status is dropped entirely.
    let (_, too_narrow) = draw_chrome_header(&mut app, 20, 12);
    assert!(
        !too_narrow.contains("observer"),
        "width 20 should drop observer badge: {too_narrow:?}"
    );
}

#[test]
fn observer_badge_respects_no_color_and_ascii_modes() {
    const CHILD: &str = "ANTISLOP_OBSERVER_MODES_CHILD";
    if std::env::var_os(CHILD).is_none() {
        for (no_color, ascii) in [(true, false), (false, true), (true, true)] {
            let mut command = std::process::Command::new(std::env::current_exe().unwrap());
            command
                .args([
                    "--exact",
                    "observer_badge_respects_no_color_and_ascii_modes",
                ])
                .env(CHILD, "1")
                .env("LC_ALL", "en_US.UTF-8")
                .env_remove("NO_COLOR")
                .env_remove("ANTISLOP_ASCII");
            if no_color {
                command.env("NO_COLOR", "1");
            }
            if ascii {
                command.env("ANTISLOP_ASCII", "1");
            }
            let output = command.output().unwrap();
            let child = format!(
                "{}{}",
                String::from_utf8_lossy(&output.stdout),
                String::from_utf8_lossy(&output.stderr)
            );
            assert!(
                output.status.success(),
                "no_color={no_color} ascii={ascii}\n{child}"
            );
            assert!(
                child.contains("1 passed"),
                "no_color={no_color} ascii={ascii}\n{child}"
            );
        }
        return;
    }

    let no_color = std::env::var_os("NO_COLOR").is_some();
    let ascii = std::env::var_os("ANTISLOP_ASCII").is_some();

    let mut app = App::test_app();
    app.navigation.screen = Screen::Graph;
    app.observer = true;
    app.view.idle = true;

    let expected_wide = if ascii {
        "observer - ready - 00:00"
    } else {
        "observer · ready · 00:00"
    };
    let (wide_buf, wide_header) = draw_chrome_header(&mut app, 100, 12);
    let start_col = wide_header
        .find(expected_wide)
        .unwrap_or_else(|| panic!("expected {expected_wide:?} in {wide_header:?}"));
    let x_start = wide_header[..start_col].chars().count() as u16;
    if no_color {
        for offset in 0..expected_wide.chars().count() as u16 {
            let cell = &wide_buf[(x_start + offset, 0)];
            assert_eq!(
                cell.fg,
                Color::Reset,
                "NO_COLOR wide badge fg must be Reset"
            );
            assert_eq!(
                cell.bg,
                Color::Reset,
                "NO_COLOR wide badge bg must be Reset"
            );
            assert!(
                cell.modifier.contains(Modifier::BOLD),
                "NO_COLOR wide badge must retain BOLD emphasis"
            );
        }
    }
    if ascii {
        for x in 0..100 {
            let symbol = wide_buf[(x, 0)].symbol();
            assert!(
                symbol.is_ascii(),
                "ANTISLOP_ASCII wide chrome cell at x={x} must be 7-bit ASCII, got {symbol:?}"
            );
        }
    }

    let (compact_buf, compact_header) = draw_chrome_header(&mut app, 21, 12);
    let start_col = compact_header
        .find("observer")
        .unwrap_or_else(|| panic!("expected compact observer badge in {compact_header:?}"));
    let x_start = compact_header[..start_col].chars().count() as u16;
    if no_color {
        for offset in 0.."observer".len() as u16 {
            let cell = &compact_buf[(x_start + offset, 0)];
            assert_eq!(
                cell.fg,
                Color::Reset,
                "NO_COLOR compact badge fg must be Reset"
            );
            assert_eq!(
                cell.bg,
                Color::Reset,
                "NO_COLOR compact badge bg must be Reset"
            );
            assert!(
                cell.modifier.contains(Modifier::BOLD),
                "NO_COLOR compact badge must retain BOLD emphasis"
            );
        }
    }
    if ascii {
        for x in 0..21 {
            let symbol = compact_buf[(x, 0)].symbol();
            assert!(
                symbol.is_ascii(),
                "ANTISLOP_ASCII compact chrome cell at x={x} must be 7-bit ASCII, got {symbol:?}"
            );
        }
    }
}

#[test]
fn agent_switch_card_renders_narrow_in_ascii_with_a_long_unicode_reason() {
    let reason = "Limit 👨‍👩‍👧‍👦 e\u{301} 漢字 \u{1b}[31m".repeat(80);
    let mut app = App::test_app();
    app.view.apply(
        &json!({"seq":1,"created_ms":1_700_000_000_000_i64,"kind":"agent_switched","payload":{
            "role":"orchestrator","from_profile":"opus","from_provider":"claude",
            "to_profile":"sonnet","to_provider":"codex","cause":"quota","reason":reason,
            "resets_at_ms":1_700_003_600_000_i64,"launched":true
        }}),
    );
    let Some(TranscriptCard::System { text, .. }) = app.view.cards.last() else {
        panic!("a switch adds a transcript card");
    };
    assert_eq!(text.matches("👨‍👩‍👧‍👦 e\u{301} 漢字").count(), 80);
    assert!(!text.contains('\u{1b}'));

    app.open_details("conversation".into());
    app.navigation
        .update_presentation(|p| p.tab = WorkbenchTab::Conversation);

    for (width, height) in [(12, 5), (24, 16), (60, 200)] {
        let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
        terminal.draw(|frame| app.draw(frame)).unwrap();
        let mut buffer = terminal.backend().buffer().clone();
        in_ascii(&mut buffer);
        without_color(&mut buffer);
        assert!(buffer.content.iter().all(|cell| cell.symbol().is_ascii()));
        if height == 200 {
            let screen: String = buffer.content.iter().map(|cell| cell.symbol()).collect();
            for expected in [
                "Agent switched",
                "opus (claude) > sonnet (codex)",
                "Cause: usage limit reached",
                "Resets: ",
                "Reason: Limit",
            ] {
                assert!(screen.contains(expected), "{expected:?} missing: {screen}");
            }
        }
    }
}

#[test]
fn attention_is_polled_once_per_daemon_by_the_project_pollers() {
    use antislop::lean::tui::{Update, workspace::ProjectConn};
    use std::path::Path;
    let dir = test_tempdir();
    let listener = UnixListener::bind(test_socket(dir.path())).unwrap();
    let (asked, requests) = mpsc::channel();
    let owner = "/stored/but/not/connected";
    thread::spawn(move || {
        for stream in listener.incoming() {
            let mut stream = stream.unwrap();
            let mut line = String::new();
            BufReader::new(stream.try_clone().unwrap())
                .read_line(&mut line)
                .unwrap();
            let attention = line.contains("\"attention\"");
            let result = if attention {
                json!({"watermark": 1, "complete": true, "items": [{
                    "conversation": "c", "project": owner, "label": "c",
                    "kind": "approval", "identity": "approval:x", "arrival_seq": 1,
                    "created_ms": 1, "title": "Allow?", "status": "open"}]})
            } else {
                json!([])
            };
            let _ = writeln!(stream, "{}", json!({"data": result, "error": null}));
            if attention {
                let _ = asked.send(());
            }
        }
    });
    let first = test_tempdir();
    let second = test_tempdir();
    let (mut app, updates) = App::test_app_with_client(Client::at(dir.path()));
    for path in [first.path(), second.path()] {
        app.register_project(ProjectConn::new(path.to_owned(), Client::at(dir.path())));
    }
    let mut replies = 0;
    let mut listings = 0;
    while listings < 2 || replies < 1 {
        let update = updates.recv_timeout(Duration::from_secs(10)).unwrap();
        match update {
            Update::Attention { .. } => replies += 1,
            Update::ProjectStatus { .. } => listings += 1,
            _ => {}
        }
        app.apply_update(update);
    }
    requests.recv_timeout(Duration::from_secs(10)).unwrap();
    assert!(
        requests.try_recv().is_err(),
        "one poll for the two worktrees"
    );
    let records = app.attention_queue().records();
    assert_eq!(records.len(), 1);
    assert_eq!(records[0].owner, Path::new(owner));
    assert_eq!(app.conversation, "test-conv");
}

#[test]
fn daemon_isolated_same_id_conversations_round_trip_without_crosstalk() {
    use antislop::lean::tui::ConversationKey;
    let state_a = test_tempdir();
    let state_b = test_tempdir();
    let proj_a = test_tempdir();
    let proj_b = test_tempdir();
    let path_a = proj_a.path().canonicalize().unwrap();
    let path_b = proj_b.path().canonicalize().unwrap();

    let client_a = Client::at(state_a.path());
    let client_b = Client::at(state_b.path());
    let (mut app, _updates) = App::test_app_with_client(client_a.clone());
    app.projects = vec![
        ProjectConn::new(path_a.clone(), client_a),
        ProjectConn::new(path_b.clone(), client_b),
    ];
    app.active_project = 0;
    app.project = app.projects[0].name.clone();
    app.conversation = "same-id".into();

    let key_a = ConversationKey::new(state_a.path(), "same-id");
    let key_b = ConversationKey::new(state_b.path(), "same-id");

    app.input = InputBuffer::with_text("daemon A draft 👩‍💻");
    app.open_details("worker:t1".into());
    app.details.as_mut().unwrap().query = "query A".into();

    app.switch_project(1, Some("same-id".into()));
    assert_eq!(app.active_conversation_key(), key_b);
    assert!(app.input.is_empty());
    assert!(app.details.is_none());
    assert_eq!(app.conversation_owner(&key_a), Some(path_a.clone()));
    assert_eq!(app.conversation_owner(&key_b), Some(path_b.clone()));

    app.conversation_states
        .get_mut(&key_a)
        .unwrap()
        .send_request_id = 4;
    app.conversation_states.get_mut(&key_a).unwrap().sending = true;
    app.input = InputBuffer::with_text("daemon B draft");
    app.apply_update(Update::SendResult {
        conversation: key_a.clone(),
        generation: app.generation,
        request_id: 4,
        sent_text: "restored A".into(),
        result: Err("daemon A unavailable".into()),
    });
    assert_eq!(app.input.text, "daemon B draft");
    assert_eq!(
        app.conversation_states[&key_a].failed_send.as_deref(),
        Some("restored A")
    );

    assert!(app.switch_to_conversation(&key_a, None).is_ok());
    assert_eq!(app.active_conversation_key(), key_a);
    assert_eq!(app.input.text, "daemon A draft 👩‍💻");
    assert_eq!(
        app.details.as_ref().map(|d| d.query.as_str()),
        Some("query A")
    );
    assert_eq!(app.conversation_states[&key_b].input.text, "daemon B draft");
}

#[test]
fn attention_jump_cross_daemon_same_id_round_trip_and_submit() {
    use antislop::lean::tui::attention::{AttentionKey, ConversationKey, Occurrence, daemon_key};

    let state_a = test_tempdir();
    let state_b = test_tempdir();
    let proj_a = test_tempdir();
    let proj_b = test_tempdir();
    let path_a = proj_a.path().canonicalize().unwrap();
    let path_b = proj_b.path().canonicalize().unwrap();

    let path_a_srv = path_a.clone();
    let (rpc_a_tx, rpc_a_rx) = mpsc::channel::<Value>();
    let listener_a = UnixListener::bind(test_socket(state_a.path())).unwrap();
    thread::spawn(move || {
        for stream in listener_a.incoming().flatten() {
            let mut reader = BufReader::new(stream);
            let mut line = String::new();
            if reader.read_line(&mut line).unwrap_or(0) > 0 {
                let parsed: Value = serde_json::from_str(&line).unwrap_or_default();
                let op = parsed["request"]["op"].as_str().unwrap_or_default();
                let data = match op {
                    "conversations" => json!([{"id": "shared-conv", "project": path_a_srv}]),
                    "attention" => json!({
                        "items": [{
                            "conversation": "shared-conv",
                            "project": path_a_srv,
                            "label": "Conv A",
                            "kind": "approval",
                            "identity": "approval:req-a",
                            "arrival_seq": 3,
                            "created_ms": 3,
                            "title": "Approve A",
                            "status": "open",
                            "role": "worker:t1"
                        }],
                        "watermark": 3,
                        "complete": true
                    }),
                    "events" => {
                        let after = parsed["request"]["after"].as_u64().unwrap_or(0);
                        if after < 3 {
                            json!({
                                "events": [{
                                    "seq": 3,
                                    "kind": "approval_requested",
                                    "payload": {
                                        "request": "req-a",
                                        "role": "worker:t1",
                                        "provider": "codex",
                                        "summary": "Daemon A approval",
                                        "decider": "user",
                                        "options": [
                                            {"id": "allow", "label": "Allow A", "decision": "allow_once"},
                                            {"id": "deny", "label": "Deny A", "decision": "deny"}
                                        ]
                                    }
                                }],
                                "has_more": false,
                                "latest_seq": 3,
                                "idle": true
                            })
                        } else {
                            json!({"events": [], "has_more": false, "latest_seq": 3, "idle": true})
                        }
                    }
                    _ => {
                        let _ = rpc_a_tx.send(parsed);
                        json!({"ok": true})
                    }
                };
                let _ = writeln!(reader.get_mut(), "{}", json!({"data": data, "error": null}));
            }
        }
    });

    let path_b_srv = path_b.clone();
    let (rpc_b_tx, rpc_b_rx) = mpsc::channel::<Value>();
    let listener_b = UnixListener::bind(test_socket(state_b.path())).unwrap();
    thread::spawn(move || {
        for stream in listener_b.incoming().flatten() {
            let mut reader = BufReader::new(stream);
            let mut line = String::new();
            if reader.read_line(&mut line).unwrap_or(0) > 0 {
                let parsed: Value = serde_json::from_str(&line).unwrap_or_default();
                let op = parsed["request"]["op"].as_str().unwrap_or_default();
                let data = match op {
                    "conversations" => json!([{"id": "shared-conv", "project": path_b_srv}]),
                    "attention" => json!({
                        "items": [
                            {
                                "conversation": "shared-conv",
                                "project": path_b_srv,
                                "label": "Conv B",
                                "kind": "approval",
                                "identity": "approval:req-b1",
                                "arrival_seq": 2,
                                "created_ms": 2,
                                "title": "Approve B1",
                                "status": "open",
                                "role": "worker:t1"
                            },
                            {
                                "conversation": "shared-conv",
                                "project": path_b_srv,
                                "label": "Conv B",
                                "kind": "approval",
                                "identity": "approval:req-b2",
                                "arrival_seq": 9,
                                "created_ms": 9,
                                "title": "Approve B2",
                                "status": "open",
                                "role": "worker:t1"
                            }
                        ],
                        "watermark": 9,
                        "complete": true
                    }),
                    "events" => {
                        let after = parsed["request"]["after"].as_u64().unwrap_or(0);
                        if after < 2 {
                            json!({
                                "events": [{
                                    "seq": 2,
                                    "kind": "approval_requested",
                                    "payload": {
                                        "request": "req-b1",
                                        "role": "worker:t1",
                                        "provider": "codex",
                                        "summary": "Daemon B first approval",
                                        "decider": "user",
                                        "options": [
                                            {"id": "allow", "label": "Allow B1", "decision": "allow_once"}
                                        ]
                                    }
                                }],
                                "has_more": true,
                                "latest_seq": 9,
                                "idle": false
                            })
                        } else if after < 9 {
                            json!({
                                "events": [{
                                    "seq": 9,
                                    "kind": "approval_requested",
                                    "payload": {
                                        "request": "req-b2",
                                        "role": "worker:t1",
                                        "provider": "codex",
                                        "summary": "Daemon B later approval",
                                        "decider": "user",
                                        "options": [
                                            {"id": "allow", "label": "Allow B2", "decision": "allow_once"},
                                            {"id": "deny", "label": "Deny B2", "decision": "deny"}
                                        ]
                                    }
                                }],
                                "has_more": false,
                                "latest_seq": 9,
                                "idle": true
                            })
                        } else {
                            json!({"events": [], "has_more": false, "latest_seq": 9, "idle": true})
                        }
                    }
                    _ => {
                        let _ = rpc_b_tx.send(parsed);
                        json!({"ok": true})
                    }
                };
                let _ = writeln!(reader.get_mut(), "{}", json!({"data": data, "error": null}));
            }
        }
    });

    let client_a = Client::at(state_a.path());
    let client_b = Client::at(state_b.path());
    let (mut app, updates) = App::test_app_with_client(client_a.clone());
    app.register_project(ProjectConn::new(path_a.clone(), client_a));
    app.register_project(ProjectConn::new(path_b.clone(), client_b));
    app.active_project = 0;
    app.conversation = "shared-conv".into();

    let key_a = ConversationKey::new(&daemon_key(state_a.path()), "shared-conv");
    let key_b = ConversationKey::new(&daemon_key(state_b.path()), "shared-conv");
    let target_b = AttentionKey {
        conversation: key_b.clone(),
        occurrence: Occurrence::Approval("approval:req-b2".into()),
    };

    // Wait until both daemons' attention snapshots have been polled.
    let deadline = Instant::now() + Duration::from_secs(5);
    while Instant::now() < deadline
        && (app.attention_queue().get(&target_b).is_none()
            || app
                .attention_queue()
                .get(&AttentionKey {
                    conversation: key_a.clone(),
                    occurrence: Occurrence::Approval("approval:req-a".into()),
                })
                .is_none())
    {
        if let Ok(update) = updates.recv_timeout(Duration::from_millis(50)) {
            app.apply_update(update);
        }
    }
    assert!(app.attention_queue().get(&target_b).is_some());

    // Set disjoint state on A: draft and search query.
    app.input = InputBuffer::with_text("draft A 👩‍💻");
    app.open_details("worker:t1".into());
    app.details.as_mut().unwrap().query = "search A".into();

    // Jump from A to B's later decision (req-b2).
    app.jump_to_attention(&target_b).unwrap();
    assert_eq!(app.active_conversation_key(), key_b);
    assert!(app.has_pending_attention_landing());

    // Pump B's paged replay updates until landing completes.
    let deadline = Instant::now() + Duration::from_secs(5);
    while Instant::now() < deadline && app.has_pending_attention_landing() {
        if let Ok(update) = updates.recv_timeout(Duration::from_millis(50)) {
            app.apply_update(update);
        }
    }
    assert!(!app.has_pending_attention_landing());

    let mut terminal = Terminal::new(TestBackend::new(120, 35)).unwrap();
    terminal.draw(|frame| app.draw(frame)).unwrap();
    let rendered: String = terminal
        .backend()
        .buffer()
        .content
        .iter()
        .map(|cell| cell.symbol())
        .collect();
    assert!(
        rendered.contains("Daemon B later approval"),
        "must render B's selected later decision:\n{rendered}"
    );
    assert!(rendered.contains("2 of 2"));

    // Confirm with Enter -> submits ONLY req-b2 through B's client.
    assert!(app.key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE)));
    let rpc_b = rpc_b_rx
        .recv_timeout(Duration::from_secs(5))
        .expect("B client must receive answer_approval");
    assert_eq!(rpc_b["request"]["op"], "answer_approval");
    assert_eq!(rpc_b["request"]["request"], "req-b2");
    assert!(rpc_a_rx.try_recv().is_err());

    // Return to A and verify original draft, search, and A's decision remain intact.
    app.switch_to_conversation(&key_a, None).unwrap();
    assert_eq!(app.active_conversation_key(), key_a);
    assert_eq!(app.input.text, "draft A 👩‍💻");
    assert_eq!(
        app.details.as_ref().map(|d| d.query.as_str()),
        Some("search A")
    );
    assert!(
        app.attention_queue()
            .get(&AttentionKey {
                conversation: key_a,
                occurrence: Occurrence::Approval("approval:req-a".into()),
            })
            .is_some()
    );
}

#[test]
fn attention_jump_unregistered_linked_worktree_uses_recorded_owner_and_preserves_other_entries() {
    use antislop::lean::paths::open_project_state;
    use antislop::lean::tui::attention::{AttentionKey, ConversationKey, Occurrence, daemon_key};
    use std::fs;
    use std::process::Command as ProcessCommand;

    let temp = test_tempdir();
    let repo_a = temp.path().join("repo-a");
    let wt2 = temp.path().join("repo-a-wt2");
    let repo_b = temp.path().join("repo-b");
    fs::create_dir_all(&repo_a).unwrap();
    fs::create_dir_all(&repo_b).unwrap();

    for repo in [&repo_a, &repo_b] {
        assert!(
            ProcessCommand::new("git")
                .args(["init", "-q"])
                .current_dir(repo)
                .status()
                .unwrap()
                .success()
        );
        assert!(
            ProcessCommand::new("git")
                .args([
                    "-c",
                    "user.name=Test",
                    "-c",
                    "user.email=test@example.com",
                    "commit",
                    "--allow-empty",
                    "-q",
                    "-m",
                    "init",
                ])
                .current_dir(repo)
                .status()
                .unwrap()
                .success()
        );
    }
    assert!(
        ProcessCommand::new("git")
            .args(["worktree", "add", "-q", "-b", "wt2", wt2.to_str().unwrap()])
            .current_dir(&repo_a)
            .status()
            .unwrap()
            .success()
    );

    let wt1_canon = repo_a.canonicalize().unwrap();
    let wt2_canon = wt2.canonicalize().unwrap();
    let repo_b_canon = repo_b.canonicalize().unwrap();

    let state_shared = open_project_state(&wt1_canon).unwrap().path;
    let state_other = open_project_state(&repo_b_canon).unwrap().path;
    fs::create_dir_all(&state_shared).unwrap();
    fs::create_dir_all(&state_other).unwrap();
    let daemon_shared = daemon_key(&state_shared);
    let daemon_other = daemon_key(&state_other);

    let _ = fs::remove_file(daemon_socket(&daemon_shared));
    let _ = fs::remove_file(daemon_socket(&daemon_other));
    let wt1_srv = wt1_canon.clone();
    let wt2_srv = wt2_canon.clone();
    let (created_tx, created_rx) = mpsc::channel::<String>();
    let listener_shared = UnixListener::bind(daemon_socket(&daemon_shared)).unwrap();
    thread::spawn(move || {
        for stream in listener_shared.incoming().flatten() {
            let mut reader = BufReader::new(stream);
            let mut line = String::new();
            if reader.read_line(&mut line).unwrap_or(0) > 0 {
                if line.contains("\"start\"") || line.contains("\"start_in\"") {
                    let _ = created_tx.send(line.clone());
                }
                let parsed: Value = serde_json::from_str(&line).unwrap_or_default();
                let op = parsed["request"]["op"].as_str().unwrap_or_default();
                let data = match op {
                    "attention" => json!({
                        "items": [
                            {
                                "conversation": "wt1-conv",
                                "project": wt1_srv,
                                "label": "WT1",
                                "kind": "approval",
                                "identity": "approval:wt1-req",
                                "arrival_seq": 1,
                                "created_ms": 1,
                                "title": "WT1 approval",
                                "status": "open",
                                "role": "worker:t1"
                            },
                            {
                                "conversation": "wt2-conv",
                                "project": wt2_srv,
                                "label": "WT2",
                                "kind": "approval",
                                "identity": "approval:wt2-req",
                                "arrival_seq": 4,
                                "created_ms": 4,
                                "title": "WT2 approval",
                                "status": "open",
                                "role": "worker:t1"
                            }
                        ],
                        "watermark": 4,
                        "complete": true
                    }),
                    "events" => {
                        let conv = parsed["request"]["conversation"]
                            .as_str()
                            .unwrap_or_default();
                        let after = parsed["request"]["after"].as_u64().unwrap_or(0);
                        if conv == "wt2-conv" && after < 4 {
                            json!({
                                "events": [{
                                    "seq": 4,
                                    "kind": "approval_requested",
                                    "payload": {
                                        "request": "wt2-req",
                                        "role": "worker:t1",
                                        "provider": "codex",
                                        "summary": "WT2 exact approval",
                                        "decider": "user",
                                        "options": [
                                            {"id": "allow", "label": "Allow WT2", "decision": "allow_once"}
                                        ]
                                    }
                                }],
                                "has_more": false,
                                "latest_seq": 4,
                                "idle": true
                            })
                        } else {
                            json!({"events": [], "has_more": false, "latest_seq": 4, "idle": true})
                        }
                    }
                    _ => json!([]),
                };
                let _ = writeln!(reader.get_mut(), "{}", json!({"data": data, "error": null}));
            }
        }
    });

    let repo_b_srv = repo_b_canon.clone();
    let listener_other = UnixListener::bind(daemon_socket(&daemon_other)).unwrap();
    thread::spawn(move || {
        for stream in listener_other.incoming().flatten() {
            let mut reader = BufReader::new(stream);
            let mut line = String::new();
            if reader.read_line(&mut line).unwrap_or(0) > 0 {
                let parsed: Value = serde_json::from_str(&line).unwrap_or_default();
                let op = parsed["request"]["op"].as_str().unwrap_or_default();
                let data = match op {
                    "attention" => json!({
                        "items": [{
                            "conversation": "wt2-conv",
                            "project": repo_b_srv,
                            "label": "Repo B",
                            "kind": "approval",
                            "identity": "approval:wt2-req",
                            "arrival_seq": 4,
                            "created_ms": 4,
                            "title": "Repo B approval",
                            "status": "open",
                            "role": "worker:t1"
                        }],
                        "watermark": 4,
                        "complete": true
                    }),
                    "events" => {
                        json!({"events": [], "has_more": false, "latest_seq": 4, "idle": true})
                    }
                    _ => json!([]),
                };
                let _ = writeln!(reader.get_mut(), "{}", json!({"data": data, "error": null}));
            }
        }
    });

    let client_shared = Client::at(&daemon_shared);
    let client_other = Client::at(&daemon_other);
    let (mut app, updates) = App::test_app_with_client(client_shared.clone());
    app.register_project(ProjectConn::new(wt1_canon.clone(), client_shared));
    app.register_project(ProjectConn::new(repo_b_canon.clone(), client_other));
    app.active_project = 0;
    app.conversation = "wt1-conv".into();

    let wt2_key = AttentionKey {
        conversation: ConversationKey {
            daemon: daemon_shared.clone(),
            conversation: "wt2-conv".into(),
        },
        occurrence: Occurrence::Approval("approval:wt2-req".into()),
    };
    let wt1_key = AttentionKey {
        conversation: ConversationKey {
            daemon: daemon_shared.clone(),
            conversation: "wt1-conv".into(),
        },
        occurrence: Occurrence::Approval("approval:wt1-req".into()),
    };
    let other_key = AttentionKey {
        conversation: ConversationKey {
            daemon: daemon_other.clone(),
            conversation: "wt2-conv".into(),
        },
        occurrence: Occurrence::Approval("approval:wt2-req".into()),
    };

    let deadline = Instant::now() + Duration::from_secs(5);
    while Instant::now() < deadline
        && (app.attention_queue().get(&wt2_key).is_none()
            || app.attention_queue().get(&other_key).is_none())
    {
        if let Ok(update) = updates.recv_timeout(Duration::from_millis(50)) {
            app.apply_update(update);
        }
    }
    assert_eq!(app.projects.len(), 2);

    // Jump to unregistered linked worktree wt2 -> registers wt2, selects it, no new conversation.
    app.jump_to_attention(&wt2_key).unwrap();
    assert_eq!(app.projects.len(), 3);
    assert_eq!(app.projects[app.active_project].path, wt2_canon);
    assert_eq!(app.active_conversation_key(), wt2_key.conversation);
    assert!(created_rx.try_recv().is_err());

    let deadline = Instant::now() + Duration::from_secs(5);
    while Instant::now() < deadline && app.has_pending_attention_landing() {
        if let Ok(update) = updates.recv_timeout(Duration::from_millis(50)) {
            app.apply_update(update);
        }
    }
    assert!(!app.has_pending_attention_landing());

    // Resolving wt2-req clears only wt2-key, never wt1-key or other-daemon's same-id entry.
    app.apply_update(Update::Events {
        conversation: wt2_key.conversation.clone(),
        generation: app.generation,
        events: vec![json!({
            "seq": 5,
            "kind": "approval_resolved",
            "payload": {"request": "wt2-req"}
        })],
        idle: true,
        observer: false,
    });
    assert!(app.attention_queue().get(&wt2_key).is_none());
    assert!(app.attention_queue().get(&wt1_key).is_some());
    assert!(app.attention_queue().get(&other_key).is_some());
}

#[test]
fn attention_jump_session_stop_and_task_stop_show_raw_reasons_without_fallback() {
    use antislop::lean::tui::attention::{AttentionKey, ConversationKey, Occurrence, daemon_key};

    let state = test_tempdir();
    let proj = test_tempdir();
    let path = proj.path().canonicalize().unwrap();
    let path_srv = path.clone();
    let listener = UnixListener::bind(test_socket(state.path())).unwrap();
    thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let mut reader = BufReader::new(stream);
            let mut line = String::new();
            if reader.read_line(&mut line).unwrap_or(0) > 0 {
                let parsed: Value = serde_json::from_str(&line).unwrap_or_default();
                let op = parsed["request"]["op"].as_str().unwrap_or_default();
                let data = match op {
                    "attention" => json!({
                        "items": [{
                            "conversation": "stop-conv",
                            "project": path_srv,
                            "label": "Stop Conv",
                            "role": "orchestrator",
                            "kind": "session_stop",
                            "subtype": "failed",
                            "identity": "session:orchestrator:t-stop",
                            "arrival_seq": 2,
                            "created_ms": 2,
                            "title": "orchestrator failed",
                            "status": "failed",
                            "reason": "raw socket EOF from provider"
                        }],
                        "watermark": 2,
                        "complete": true
                    }),
                    "events" => {
                        let after = parsed["request"]["after"].as_u64().unwrap_or(0);
                        if after < 2 {
                            json!({
                                "events": [{
                                    "seq": 2,
                                    "kind": "turn_finished",
                                    "turn_id": "t-stop",
                                    "payload": {
                                        "role": "orchestrator",
                                        "status": "failed",
                                        "error": "raw socket EOF from provider"
                                    }
                                }],
                                "has_more": false,
                                "latest_seq": 2,
                                "idle": true
                            })
                        } else {
                            json!({"events": [], "has_more": false, "latest_seq": 2, "idle": true})
                        }
                    }
                    _ => json!([]),
                };
                let _ = writeln!(reader.get_mut(), "{}", json!({"data": data, "error": null}));
            }
        }
    });

    let client = Client::at(state.path());
    let (mut app, updates) = App::test_app_with_client(client.clone());
    app.register_project(ProjectConn::new(path, client));
    app.active_project = 0;
    app.conversation = "other-conv".into();

    let stop_key = AttentionKey {
        conversation: ConversationKey::new(&daemon_key(state.path()), "stop-conv"),
        occurrence: Occurrence::Session("session:orchestrator:t-stop".into()),
    };
    let deadline = Instant::now() + Duration::from_secs(5);
    while Instant::now() < deadline && app.attention_queue().get(&stop_key).is_none() {
        if let Ok(update) = updates.recv_timeout(Duration::from_millis(50)) {
            app.apply_update(update);
        }
    }
    app.jump_to_attention(&stop_key).unwrap();
    let deadline = Instant::now() + Duration::from_secs(5);
    while Instant::now() < deadline && app.has_pending_attention_landing() {
        if let Ok(update) = updates.recv_timeout(Duration::from_millis(50)) {
            app.apply_update(update);
        }
    }
    assert!(!app.has_pending_attention_landing());
    assert!(app.view.tasks.is_empty());

    let mut terminal = Terminal::new(TestBackend::new(120, 35)).unwrap();
    terminal.draw(|frame| app.draw(frame)).unwrap();
    let rendered: String = terminal
        .backend()
        .buffer()
        .content
        .iter()
        .map(|cell| cell.symbol())
        .collect();
    assert!(
        rendered.contains("raw socket EOF from provider"),
        "session stop must present actual raw reason even with no tasks:\n{rendered}"
    );
}

#[test]
fn attention_ui_f9_and_click_jump_to_background_decision_and_stopped_work() {
    use antislop::lean::tui::attention::{AttentionKey, ConversationKey, Occurrence, daemon_key};
    use crossterm::event::{self, MouseButton, MouseEventKind};

    let state = test_tempdir();
    let proj = test_tempdir();
    let path = proj.path().canonicalize().unwrap();
    let path_srv = path.clone();
    let listener = UnixListener::bind(test_socket(state.path())).unwrap();
    thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let path_srv = path_srv.clone();
            thread::spawn(move || {
                let mut reader = BufReader::new(stream);
                loop {
                    let mut line = String::new();
                    if reader.read_line(&mut line).unwrap_or(0) == 0 {
                        break;
                    }
                    let parsed: Value = serde_json::from_str(&line).unwrap_or_default();
                    let op = parsed["request"]["op"].as_str().unwrap_or_default();
                    let conv = parsed["conversation"]
                        .as_str()
                        .or_else(|| parsed["request"]["conversation"].as_str())
                        .unwrap_or_default();
                    let data = match op {
                        "attention" => json!({
                            "items": [
                                {
                                    "conversation": "bg-decision",
                                    "project": path_srv,
                                    "label": "Billing session",
                                    "role": "orchestrator",
                                    "kind": "user_decision",
                                    "identity": "decision:5",
                                    "arrival_seq": 5,
                                    "created_ms": 5,
                                    "title": "Approve billing rollout",
                                    "status": "waiting",
                                    "reason": "Need signoff for invoice worker"
                                },
                                {
                                    "conversation": "bg-stop",
                                    "project": path_srv,
                                    "label": "Stop session",
                                    "role": "orchestrator",
                                    "kind": "session_stop",
                                    "subtype": "failed",
                                    "identity": "session:orchestrator:t-stop",
                                    "arrival_seq": 9,
                                    "created_ms": 9,
                                    "title": "orchestrator failed",
                                    "status": "failed",
                                    "reason": "raw provider HTTP 503 upstream"
                                }
                            ],
                            "watermark": 9,
                            "complete": true
                        }),
                        "events" => {
                            let after = parsed["request"]["after"].as_u64().unwrap_or(0);
                            if conv == "bg-decision" && after < 5 {
                                json!({
                                    "events": [{
                                        "seq": 5,
                                        "kind": "user_decision_requested",
                                        "payload": {
                                            "id": "rollout",
                                            "question": "Approve billing rollout?",
                                            "context": "Need signoff for invoice worker",
                                            "options": [{"label": "Approve"}, {"label": "Hold"}]
                                        }
                                    }],
                                    "has_more": false,
                                    "latest_seq": 5,
                                    "idle": true
                                })
                            } else if conv == "bg-stop" && after < 9 {
                                json!({
                                    "events": [{
                                        "seq": 9,
                                        "kind": "turn_finished",
                                        "turn_id": "t-stop",
                                        "payload": {
                                            "role": "orchestrator",
                                            "status": "failed",
                                            "error": "raw provider HTTP 503 upstream"
                                        }
                                    }],
                                    "has_more": false,
                                    "latest_seq": 9,
                                    "idle": true
                                })
                            } else {
                                let latest = if conv == "bg-decision" { 5 } else { 9 };
                                json!({"events": [], "has_more": false, "latest_seq": latest, "idle": true})
                            }
                        }
                        _ => json!([]),
                    };
                    if writeln!(reader.get_mut(), "{}", json!({"data": data, "error": null}))
                        .is_err()
                    {
                        break;
                    }
                }
            });
        }
    });

    let client = Client::at(state.path());
    let (mut app, updates) = App::test_app_with_client(client.clone());
    app.register_project(ProjectConn::new(path, client));
    app.active_project = 0;
    app.conversation = "active-conv".into();

    // Put user in Composer with an unsent draft.
    app.key(event::KeyEvent::new(KeyCode::Char('i'), KeyModifiers::NONE));
    app.paste("unsent composer draft 👩‍💻");

    let decision_key = AttentionKey {
        conversation: ConversationKey::new(&daemon_key(state.path()), "bg-decision"),
        occurrence: Occurrence::Question("decision:5".into()),
    };
    let stop_key = AttentionKey {
        conversation: ConversationKey::new(&daemon_key(state.path()), "bg-stop"),
        occurrence: Occurrence::Session("session:orchestrator:t-stop".into()),
    };
    let deadline = Instant::now() + Duration::from_secs(5);
    while Instant::now() < deadline
        && (app.attention_queue().get(&decision_key).is_none()
            || app.attention_queue().get(&stop_key).is_none())
    {
        if let Ok(update) = updates.recv_timeout(Duration::from_millis(50)) {
            app.apply_update(update);
        }
    }
    assert_eq!(app.attention_queue().count(), 2);

    // Draw main screen: badge shows 2 while active conversation stays unchanged.
    let mut terminal = Terminal::new(TestBackend::new(120, 35)).unwrap();
    let render = |app: &mut App, terminal: &mut Terminal<TestBackend>| -> String {
        terminal.draw(|frame| app.draw(frame)).unwrap();
        terminal
            .backend()
            .buffer()
            .content
            .iter()
            .map(|cell| cell.symbol())
            .collect()
    };
    let screen = render(&mut app, &mut terminal);
    assert!(screen.contains("[F9 Attention: 2]"), "{screen}");
    assert_eq!(app.conversation, "active-conv");

    // F9 opens modal; Esc restores exact composer focus, preserves draft, and leaves items unresolved.
    app.key(event::KeyEvent::new(KeyCode::F(9), KeyModifiers::NONE));
    let modal = render(&mut app, &mut terminal);
    assert!(modal.contains("Approve billing rollout"), "{modal}");
    assert!(modal.contains("Need signoff for invoice worker"), "{modal}");
    app.key(event::KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
    assert_eq!(app.conversation, "active-conv");
    assert_eq!(app.attention_queue().count(), 2);
    app.key(event::KeyEvent::new(KeyCode::Char('!'), KeyModifiers::NONE));
    assert_eq!(app.input.text, "unsent composer draft 👩‍💻!");

    // Reopen via F9, select second item (stopped session) with Down, press Enter to jump.
    app.key(event::KeyEvent::new(KeyCode::F(9), KeyModifiers::NONE));
    app.key(event::KeyEvent::new(KeyCode::Down, KeyModifiers::NONE));
    let modal = render(&mut app, &mut terminal);
    assert!(modal.contains("raw provider HTTP 503 upstream"), "{modal}");
    app.key(event::KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
    let deadline = Instant::now() + Duration::from_secs(5);
    while Instant::now() < deadline && app.has_pending_attention_landing() {
        if let Ok(update) = updates.recv_timeout(Duration::from_millis(50)) {
            app.apply_update(update);
        }
    }
    assert!(!app.has_pending_attention_landing());
    assert_eq!(app.conversation, "bg-stop");
    let landed = render(&mut app, &mut terminal);
    assert!(
        landed.contains("raw provider HTTP 503 upstream"),
        "stopped workbench landing must display raw reason:\n{landed}"
    );

    // Dismiss the landed recovery modal, then reopen Attention via F9 and click the first row (background decision).
    app.key(event::KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
    app.key(event::KeyEvent::new(KeyCode::F(9), KeyModifiers::NONE));
    let _ = render(&mut app, &mut terminal);
    // Row 0 of the list sits inside the centered panel; find the row containing "Approve billing rollout".
    let buffer = terminal.backend().buffer();
    let row = (0..35u16)
        .find(|&y| {
            (0..120u16)
                .map(|x| buffer[(x, y)].symbol())
                .collect::<String>()
                .contains("Approve billing rollout")
        })
        .expect("background decision row must be rendered");
    app.mouse(event::MouseEvent {
        kind: MouseEventKind::Down(MouseButton::Left),
        column: 30,
        row,
        modifiers: KeyModifiers::NONE,
    });
    let deadline = Instant::now() + Duration::from_secs(5);
    while Instant::now() < deadline && app.has_pending_attention_landing() {
        if let Ok(update) = updates.recv_timeout(Duration::from_millis(50)) {
            app.apply_update(update);
        }
    }
    assert!(
        !app.has_pending_attention_landing(),
        "conv={} after={} notice={:?}",
        app.conversation,
        app.view.after,
        app.notice
    );
    assert_eq!(app.conversation, "bg-decision");
    let landed = render(&mut app, &mut terminal);
    assert!(
        landed.contains("Approve billing rollout?"),
        "decision landing must show the selected background decision:\n{landed}"
    );
}

#[test]
fn parked_turns_keep_their_row_until_they_wake() {
    use antislop::lean::tui::{
        graph::{Health, health},
        taskinfo::{reviewer_activity, worker_activity},
        view::{TaskRow, View},
    };
    use jiff::{Timestamp, tz::TimeZone};
    let event = |seq: u64, kind: &str, payload: Value| json!({"seq":seq,"turn_id":"turn","kind":kind,"payload":payload,"created_ms":1_000 + seq});
    let reset = 1_800_000_000_000_i64;
    let at = Timestamp::from_millisecond(reset)
        .unwrap()
        .to_zoned(TimeZone::system())
        .strftime("%Y-%m-%d %H:%M %Z")
        .to_string();
    for (reset_at_ms, state) in [
        (Some(reset), format!("parked — resets at {at}")),
        (None, "parked — reset time unknown — polling".to_owned()),
    ] {
        let mut view = View::default();
        view.tasks = vec![TaskRow {
            id: "t1".into(),
            title: "First task".into(),
            status: "working".into(),
            ..TaskRow::default()
        }];
        let payload = json!({"role":"worker:t1","reset_at_ms":reset_at_ms});
        view.apply(&event(
            1,
            "turn_started",
            json!({"role":"worker:t1","provider":"pi"}),
        ));
        view.apply(&event(
            2,
            "turn_finished",
            json!({"role":"worker:t1","status":"completed"}),
        ));
        view.apply(&event(
            3,
            "turn_started",
            json!({"role":"worker:t1","provider":"pi"}),
        ));
        view.apply(&event(4, "turn_parked", payload.clone()));

        let agent = &view.agents["worker:t1"];
        assert_eq!(agent.parked.as_deref(), Some(state.as_str()));
        assert_eq!(agent.activity, state);
        assert!(!agent.running);
        assert_eq!(agent.turns, 1, "a parked turn has not finished");
        assert_eq!(agent.latest_round(), 1);
        assert_eq!(view.tasks[0].activity, format!("worker {state}"));
        assert_eq!(health(&view, "worker:t1"), Health::Waiting);
        assert!(!format!("{:?}", view.cards).contains('✗'));

        view.apply(&event(5, "turn_waking", payload));
        let agent = &view.agents["worker:t1"];
        assert!(agent.running);
        assert_eq!(agent.parked, None);
        assert_eq!(agent.activity, "resumed after provider limit");
        assert_eq!(
            view.tasks[0].activity,
            "worker resumed after provider limit"
        );
        assert_eq!(health(&view, "worker:t1"), Health::Working);

        // Cancelling a parked turn ends it: nothing is left waiting.
        let cancelled =
            |role: &str| json!({"role":role,"status":"cancelled","error":"agent turn cancelled"});
        view.apply(&event(
            6,
            "turn_parked",
            json!({"role":"worker:t1","reset_at_ms":reset_at_ms}),
        ));
        view.apply(&event(7, "turn_finished", cancelled("worker:t1")));
        let agent = &view.agents["worker:t1"];
        assert_eq!((agent.parked.as_deref(), agent.running), (None, false));
        assert_eq!((agent.turns, agent.latest_round()), (2, 1));
        assert_ne!(health(&view, "worker:t1"), Health::Waiting);
        assert_ne!(
            worker_activity(&view, &view.tasks[0]).as_deref(),
            Some(state.as_str())
        );

        // The reviewer's line and the orchestrator's status say the same.
        let parked = |role: &str| json!({"role":role,"reset_at_ms":reset_at_ms});
        view.apply(&event(8, "turn_parked", parked("reviewer:t1")));
        assert_eq!(
            reviewer_activity(&view, &view.tasks[0]).as_deref(),
            Some(state.as_str())
        );
        assert_eq!(health(&view, "reviewer:t1"), Health::Waiting);
        view.apply(&event(9, "turn_parked", parked("orchestrator")));
        assert_eq!(view.activity, Some(format!("orchestrator {state}")));
        view.apply(&event(10, "turn_finished", cancelled("orchestrator")));
        assert_eq!(view.activity, None);
        assert_eq!(view.agents["orchestrator"].parked, None);
    }
}
