use super::*;
use crate::lean::tui::decision_queue::{QueueId, Submit};
use crate::lean::tui::tests::left_press;
use ratatui::{Terminal, backend::TestBackend};
use serde_json::{Value, json};
use unicode_segmentation::UnicodeSegmentation;

fn approval(seq: u64, request: &str, summary: &str) -> Value {
    json!({"seq": seq, "kind": "approval_requested", "payload": {
        "request": request, "role": "worker:t1", "provider": "codex",
        "summary": summary, "decider": "user",
        "options": [{"id": "allow", "label": "Allow", "decision": "allow"},
                    {"id": "deny", "label": "Deny", "decision": "deny"}]}})
}

/// An approval whose option label carries a ZWJ emoji, a combining mark and
/// an RTL override, as an agent CLI can send them.
fn tricky_approval(seq: u64) -> Value {
    json!({"seq": seq, "kind": "approval_requested", "payload": {
        "request": "tricky", "role": "worker:t1", "provider": "codex",
        "summary": "Run \u{1b}[31mlong\u{1b}[0m", "decider": "user",
        "options": [{"id": "run", "label": "Run 👩‍💻 café\u{202E}now", "decision": "allow"},
                    {"id": "deny", "label": "Deny", "decision": "deny"}]}})
}

fn question(seq: u64) -> Value {
    json!({"seq": seq, "kind": "interview_question", "payload": {
        "id": "scope", "context": "Confirm the scope.",
        "question": "Which scope should the team take?",
        "options": [{"label": "Confirm", "description": "Take it"},
                    {"label": "Widen", "description": "Take more"}]}})
}

fn completed(seq: u64) -> Value {
    json!({"seq": seq, "kind": "session_completed",
           "payload": {"branch": "feature/queue", "summary": "Queue work landed"}})
}

fn app_with(events: &[Value]) -> App {
    let mut app = App::test_app();
    for event in events {
        app.view.apply(event);
    }
    app.sync_interview();
    app
}

fn draw(app: &mut App, width: u16, height: u16, theme: &Theme) -> Terminal<TestBackend> {
    let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
    terminal
        .draw(|frame| app.draw_with_theme(frame, theme))
        .unwrap();
    terminal
}

use crate::lean::tui::tests::terminal_text as painted;

/// The queue head at the smallest terminal the TUI supports, in every
/// rendering mode: 12 columns leave 10 for a row, so the head line has to
/// choose what to show, and the highlighted option has to survive as a row
/// of its own without splitting a grapheme cluster.
#[test]
fn the_queue_head_paints_at_the_minimum_terminal_in_every_mode() {
    // `Theme::new(false, true)` is what `NO_COLOR=1 ANTISLOP_ASCII=1`
    // selects; the in-process theme keeps the assertion repeatable.
    for (color, ascii) in [(true, false), (false, true)] {
        let theme = Theme::new(color, ascii);
        for (events, option) in [
            (
                vec![approval(3, "run", "Run the capture check"), completed(7)],
                "Allow",
            ),
            (vec![question(5), completed(7)], "Confirm"),
            (vec![completed(7)], "Continue work"),
            (vec![tricky_approval(4)], "Run 👩‍💻 café\u{202E}now"),
        ] {
            let mut app = app_with(&events);
            let waiting = app.decision_queue().len();
            let mut terminal = draw(&mut app, 12, 5, &theme);
            let frame_area = terminal.get_frame().area();
            let screen = painted(&terminal);
            assert!(
                screen.contains(&format!("? 1/{waiting}")),
                "the head line names its queue position at 12x5 for {option}: {screen:?}"
            );
            let shown = option.graphemes(true).take(4).collect::<String>();
            assert!(
                screen.contains(&format!("> {shown}")),
                "the raised option is the row the user sees for {option}: {screen:?}"
            );
            if ascii {
                assert!(
                    !screen.contains('·'),
                    "ascii mode kept a unicode separator: {screen:?}"
                );
            }
            for cell in &terminal.backend().buffer().content {
                let symbol = cell.symbol();
                assert!(
                    !symbol.starts_with('\u{200d}') && !symbol.starts_with('\u{301}'),
                    "a cluster was split at 12x5: {symbol:?} in {screen:?}"
                );
            }
            let dock = app.direction_area;
            for (rect, _) in &app.direction_choices {
                assert!(
                    frame_area.contains(rect.as_position()),
                    "a dock click target stays on screen at 12x5: {rect:?}"
                );
                // The dock's last row belongs to the composer, so an option
                // that did not fit must not be painted over it.
                assert!(
                    rect.bottom() <= dock.bottom().saturating_sub(1),
                    "an option row left the queue head for the input area: {rect:?} in {dock:?}"
                );
            }
        }
    }
}

/// A head line is built from a CLI's own text: it must fit the row, cut on
/// a grapheme cluster, drop control bytes, and use the terminal's glyph set
/// only for the separators the dock owns.
#[test]
fn the_head_line_is_bounded_grapheme_safe_and_mode_correct() {
    let option = "Run 👩‍💻 café\u{202E}now\u{1b}[31mpainted";
    let head = Head {
        position: 1,
        waiting: 2,
        raised: 0,
        option: vec![Text::verbatim(option)],
        delivery_uncertain: false,
        diagnostic: None,
        rows: vec![Row {
            label: vec![
                Text::verbatim("worker:t1"),
                Text::chrome(" · "),
                Text::verbatim("a summary"),
            ],
            action: None,
            mark: Mark::Detail,
        }],
        question_body: false,
        keys: HeadKeys::NONE,
        confirm_key: ENTER_CONFIRM,
        failure: None,
        offer: false,
    };
    for (color, ascii) in [(true, false), (false, true)] {
        let theme = Theme::new(color, ascii);
        let full = head_line(&head, 120, &theme);
        let lead = if ascii {
            "orchestrator question - 1 of 2 - "
        } else {
            "orchestrator question · 1 of 2 · "
        };
        assert!(full.starts_with(lead), "{full}");
        for width in [78, 40, 20, 10, 5, 1] {
            let line = head_line(&head, width, &theme);
            assert!(
                unicode_width::UnicodeWidthStr::width(line.as_str()) <= width,
                "width {width} overflowed: {line:?}"
            );
            assert!(
                !line.contains('\u{1b}'),
                "control bytes reached {width}: {line:?}"
            );
            assert!(!ascii || !line.contains('·'), "ascii mode kept ·: {line:?}");
            let core = line
                .strip_suffix(theme.glyphs().ellipsis)
                .unwrap_or(&line)
                .trim_end();
            assert!(
                full.starts_with(core) || core.starts_with('?'),
                "width {width} cut inside a cluster: {line:?} of {full:?}"
            );
        }
    }
}

/// The work an arbitrarily long summary costs stays bounded by the row, the
/// coverage `approval.rs` recorded for the card it no longer draws.
#[test]
fn a_long_summary_is_sanitized_only_as_far_as_the_row_shows() {
    let head = Head {
        position: 1,
        waiting: 1,
        raised: 0,
        option: vec![Text::verbatim(format!("{}👩‍👩‍👧‍👦z", "x".repeat(10_000)))],
        delivery_uncertain: false,
        diagnostic: None,
        rows: vec![],
        question_body: false,
        keys: HeadKeys::NONE,
        confirm_key: ENTER_CONFIRM,
        failure: None,
        offer: false,
    };
    let ascii = Theme::new(false, true);
    let narrow = head_line(&head, 10, &ascii);
    assert!(narrow.starts_with("? 1/1 "), "{narrow:?}");
    assert!(unicode_width::UnicodeWidthStr::width(narrow.as_str()) <= 10);
    let wide = head_line(&head, 64, &ascii);
    assert!(wide.starts_with("orchestrator question - 1 of 1 - xxxx"));
    assert!(unicode_width::UnicodeWidthStr::width(wide.as_str()) <= 64);
    assert!(!wide.contains('\u{1b}'));
    // A row too narrow even for the queue position still marks the dock.
    assert_eq!(head_line(&head, 1, &ascii), "?");
}

/// A CLI's own words are the thing the user is being asked to approve, so
/// an ascii terminal polishes the dock's chrome around them and never the
/// command itself.
#[test]
fn a_cli_writes_its_own_summary_and_option_verbatim() {
    let summary = "rm -rf build ✓ · deploy → staging";
    let option = "Allow ✓ · continue → now";
    for (color, ascii) in [(true, false), (false, true)] {
        let theme = Theme::new(color, ascii);
        let mut app = app_with(&[json!({
            "seq": 3, "kind": "approval_requested", "payload": {
                "request": "deploy", "role": "worker:t1", "provider": "codex",
                "summary": summary, "decider": "user",
                "options": [{"id": "allow", "label": option, "decision": "allow"}]}
        })]);
        let terminal = draw(&mut app, 80, 24, &theme);
        let screen = painted(&terminal);
        for words in [summary, option] {
            assert!(
                screen.contains(words),
                "a CLI's own text was re-lettered: {words:?} is not in {screen:?}"
            );
        }
        // The seam between the role and that text belongs to the dock, so
        // it is the one character here that follows the terminal's mode.
        let seam = if ascii {
            "worker:t1 - rm"
        } else {
            "worker:t1 · rm"
        };
        assert!(
            screen.contains(seam),
            "the dock's own seam is wrong: {seam:?} is not in {screen:?}"
        );
    }
}

/// The head's option rows as the dock paints them at `width` columns.
fn head_rows(app: &App, width: u16) -> String {
    let theme = Theme::from_env();
    Head::docked(app)
        .unwrap()
        .rows
        .iter()
        .map(|row| super::painted(&row.label, width as usize, &theme))
        .collect::<Vec<_>>()
        .join("\n")
}

/// The dock's key hint is the only place the frontend states who owns
/// Enter, so it has to name the rule the queue applies rather than the one
/// the keyboard was written for: a waiting head holds the key and posts the
/// option it highlights, the send keeps a chord of its own only where the
/// terminal can tell that chord from Enter, the keys the head leaves to a
/// draft are named as the draft's own, and the standing keys come back the
/// moment nothing waits.
#[test]
fn the_key_hint_names_the_rule_the_gate_applies() {
    let theme = Theme::from_env();
    // The rules differ only in the keys they name, so the pairs read as
    // strings cannot tell them apart: the labels the rows carry decide, and
    // the rows are the only place any of these rules appears.
    for (enhanced, draft, image, confirm, send, choice) in [
        (true, "", false, true, "ctrl enter send", "tab choice"),
        (false, "", false, true, "ctrl s send", "tab choice"),
        // Written text or an attached image keeps Enter on every terminal, so
        // the composer's own row and header name the send.
        (true, "a draft", false, false, "", "alt enter newline"),
        (false, "a draft", false, false, "", "alt enter newline"),
        (true, "", true, false, "", "alt enter newline"),
        (false, "", true, false, "", "alt enter newline"),
    ] {
        let mut app = app_with(&[approval(3, "run", "Run the capture check")]);
        app.enhanced_keyboard = enhanced;
        app.set_focus(Focus::Chat);
        app.navigation.focus = NavigationFocus::Composer;
        if !draft.is_empty() {
            app.input = InputBuffer::with_text(draft);
        }
        if image {
            app.image_drafts
                .insert(app.active_conversation_key(), vec!["shot.png".into()]);
        }
        for width in [45, 47, 100, 160] {
            let terminal = draw(&mut app, width, 30, &theme);
            assert_header(&app, &terminal, &theme, confirm);
        }
        let screen = painted(&draw(&mut app, 100, 30, &theme));
        let rule = if confirm {
            "enter confirm"
        } else {
            "enter send"
        };
        assert!(
            screen.contains(&theme.chrome(rule)),
            "the hint named no Enter for a head at {enhanced} with {draft:?}: \
             {screen:?}"
        );
        if confirm {
            assert!(
                screen.contains(&theme.chrome(send)),
                "the hint named no way to send at {enhanced} with {draft:?}: \
                 {screen:?}"
            );
            assert!(
                screen.contains(&theme.chrome(choice)),
                "the hint forgot the key {choice:?} the head left alone at \
                 {enhanced} with {draft:?}: {screen:?}"
            );
            for delegated in ["ctrl r recipient", "ctrl t mode"] {
                assert!(
                    !screen.contains(&theme.chrome(delegated)),
                    "the head's hint still promised chat's {delegated:?} key: \
                     {screen:?}"
                );
            }
        } else {
            assert!(
                screen.contains(&theme.chrome("alt enter newline")),
                "the draft's own hint lost its newline: {screen:?}"
            );
            assert!(
                !screen.contains(&theme.chrome("enter confirm")),
                "a draft the head cannot confirm still promised its confirm: \
                 {screen:?}"
            );
        }
        // A Tab the head was given is never promised while the keyboard
        // left it to the composer, and the reverse holds too.
        assert_eq!(
            screen.contains(&theme.chrome("tab choice")),
            choice == "tab choice",
            "the hint named a highlight the gate left elsewhere at {enhanced} \
             with {draft:?}: {screen:?}"
        );
        assert!(
            screen.contains(&theme.chrome("esc back")),
            "the rule lost the way back it has always had: {screen:?}"
        );
        // The rule the hint paints is the one the head itself carries, so
        // the keyboard and the dock can never disagree about a key.
        let keys = Head::docked(&app).expect("the decision is queued").keys;
        assert_eq!(
            (keys.confirm, keys.selection),
            (confirm, choice == "tab choice"),
            "the hint and the gate disagreed at {enhanced} with {draft:?}"
        );
    }
    // With nothing queued the standing keys come back, and the head's rule
    // names nothing at all.
    let mut idle = App::test_app();
    idle.set_focus(Focus::Chat);
    idle.navigation.focus = NavigationFocus::Composer;
    for width in [45, 47, 100, 160] {
        let terminal = draw(&mut idle, width, 30, &theme);
        assert_header(&idle, &terminal, &theme, false);
    }
    let screen = painted(&draw(&mut idle, 100, 30, &theme));
    assert!(
        screen.contains(&theme.chrome("enter send")),
        "an empty queue did not give Enter back to chat: {screen:?}"
    );
    assert!(
        !screen.contains(&theme.chrome("enter confirm")),
        "a hint named a head that was never queued: {screen:?}"
    );
    assert_eq!(
        Head::docked(&idle).map_or(HeadKeys::NONE, |head| head.keys),
        HeadKeys::NONE,
        "a queue with nothing in it still claimed a key: {screen:?}"
    );
}

fn assert_header(app: &App, terminal: &Terminal<TestBackend>, theme: &Theme, confirm: bool) {
    let Some((send, _)) = app.direction_actions else {
        assert!(app.direction_area.width < 45, "{:?}", app.direction_area);
        return;
    };
    let buffer = terminal.backend().buffer();
    let row: String = (0..buffer.area.width)
        .map(|x| buffer[(x, send.y)].symbol())
        .collect();
    let buttons = if confirm {
        theme.chrome("↵ confirm  Send    Cancel")
    } else {
        theme.chrome("Send ↵    Cancel")
    };
    let (label, rest) = row
        .split_once(&buttons)
        .unwrap_or_else(|| panic!("the header did not read {buttons:?}: {row:?}"));
    assert!(
        !label.trim().is_empty() && label.ends_with("  "),
        "the label ran into the buttons: {row:?}"
    );
    assert!(rest.trim().is_empty(), "{row:?}");
}

#[test]
fn a_double_click_on_a_send_target_answers_no_decision() {
    let theme = Theme::from_env();
    let head = QueueId::Approval("run".into());
    let click = |app: &mut App, column, row| {
        app.mouse(left_press(column, row));
    };
    for draft in ["one line", "a draft\nof\nfour\nlines"] {
        for target in ["button", "key row", "cancel"] {
            let case = format!("{target} with {draft:?}");
            let mut app = app_with(&[approval(3, "run", "Run the capture check")]);
            app.set_focus(Focus::Chat);
            app.navigation.focus = NavigationFocus::Composer;
            app.input = InputBuffer::with_text(draft);
            draw(&mut app, 100, 30, &theme);
            let (send, cancel) = app.direction_actions.expect("the composer has buttons");
            let rect = match target {
                "button" => send,
                "cancel" => cancel,
                _ => {
                    app.chrome_keys
                        .iter()
                        .find(|(rect, code, modifiers)| {
                            rect.y == app.direction_area.bottom()
                                && *code == KeyCode::Enter
                                && modifiers.is_empty()
                        })
                        .expect("the key row names the send")
                        .0
                }
            };
            click(&mut app, rect.x, rect.y);
            if target == "cancel" {
                assert_ne!(app.navigation.focus, NavigationFocus::Composer, "{case}");
                assert_eq!(app.input.text, draft, "{case}");
                assert!(!app.sending, "{case}");
            } else {
                assert_eq!(app.pending_send.as_deref(), Some(draft), "{case}");
            }
            draw(&mut app, 100, 30, &theme);
            click(&mut app, rect.x, rect.y);
            assert_eq!(app.submission(&head), Submit::Idle, "{case}");
        }
    }
    let mut app = app_with(&[approval(3, "run", "Run the capture check")]);
    app.set_focus(Focus::Chat);
    app.navigation.focus = NavigationFocus::Composer;
    draw(&mut app, 100, 30, &theme);
    let (send, _) = app.direction_actions.expect("the composer has buttons");
    click(&mut app, send.x - 5, send.y);
    assert_eq!(app.submission(&head), Submit::Idle);
    assert!(!app.sending);
}

/// A daemon's own words are the reason a retry is needed, so the head
/// carries them to the status line with the rest of the frame's reading of
/// the queue: ahead of the chat notice, and without asking the queue again.
#[test]
fn a_failed_answer_reaches_the_status_line_as_the_daemon_wrote_it() {
    let mut app = app_with(&[approval(3, "run", "Run the capture check")]);
    app.set_focus(Focus::Chat);
    app.navigation.focus = NavigationFocus::Composer;
    let dialog = QueueId::Approval("run".into());
    assert_eq!(app.decision_queue()[0].id, dialog);
    // Answer it, then let the daemon fail that answer, and give chat a
    // notice of its own the head's failure has to outrank.
    app.confirm_head_option(0);
    let operation = match app.submission(&dialog) {
        Submit::Sending { operation_id, .. } => operation_id,
        other => panic!("a confirm posted nothing: {other:?}"),
    };
    app.notice = Some("2 images attached".into());
    app.apply_update(crate::lean::tui::Update::ApprovalResult {
        conversation: app.active_conversation_key(),
        request: "run".into(),
        operation_id: operation,
        result: Err("the daemon refused the answer".into()),
        delivery_uncertain: false,
    });
    // The decision stays at the head while its answer waits, which is what
    // gives the dock a head to carry those words on.
    assert_eq!(app.decision_queue()[0].id, dialog);
    let head = Head::docked(&app).expect("the dialog still waits at the head");
    assert_eq!(
        head.failure.as_deref(),
        Some("the daemon refused the answer"),
        "the raw failure is what the head has to carry"
    );
    let theme = Theme::from_env();
    let screen = painted(&draw(&mut app, 100, 30, &theme));
    assert!(
        screen.contains("the daemon refused the answer"),
        "the status line hid the daemon's own reason: {screen:?}"
    );
    assert!(
        !screen.contains("2 images attached"),
        "the chat notice outranked the failure it has to yield to: {screen:?}"
    );
}

/// A completion that has already reported something says so on its row, in
/// the one wording every listing of that action uses.
#[test]
fn a_completion_row_reports_what_the_daemon_already_said() {
    use crate::lean::daemon::{SessionActionKind, SessionActionResult};
    let mut app = app_with(&[completed(7)]);
    app.view.set_session_action_result(
        view::CompletionTarget::Sequence(7),
        SessionActionKind::CreatePr,
        SessionActionResult::Queued { message: 0 },
    );
    let theme = Theme::from_env();
    let rows = head_rows(&app, 80);
    // The action's name and the state's own words are the shared ones; only
    // the separator between them belongs to the dock, so that is the part
    // following the terminal's glyph set.
    assert!(
        rows.contains(&theme.chrome("Create PR · queued")),
        "the row names the action and the daemon's state as the card and the\
         summary do: {rows:?}"
    );
}

/// A result the daemon reports has to land on the card the dock is showing,
/// and the row has to move to the action it describes, so the dock cannot
/// keep offering one story while the card tells another. `merge_with_main`
/// rather than `continue_work`: a continued session retires its card.
#[test]
fn a_result_that_arrives_reaches_the_row_the_dock_shows() {
    let app = app_with(&[
        completed(5),
        json!({"seq": 6, "kind": "session_action_result", "payload": {
            "action": "merge_with_main",
            "result": {"status": "succeeded", "summary": "main caught up"}}}),
    ]);
    let theme = Theme::from_env();
    let head = Head::docked(&app).expect("the completion is queued");
    let rows = head
        .rows
        .iter()
        .map(|row| super::painted(&row.label, 80, &theme))
        .collect::<Vec<_>>();
    assert_eq!(
        rows[1 + head.raised],
        theme.chrome("3. Merge with main · succeeded: main caught up"),
        "the raised row is the action the daemon just reported on, not the\
         detail row above it: {rows:?}"
    );
}

/// Both shells hand the pointer the head option's rectangle, so a click
/// lands where the row is painted rather than where a modal would be.
#[test]
fn head_option_rects_reach_both_shells() {
    for workbench in [false, true] {
        let mut app = app_with(&[approval(3, "run", "Run the capture check")]);
        if workbench {
            app.open_details("conversation".into());
        }
        let mut terminal = draw(&mut app, 120, 30, &Theme::from_env());
        let area = terminal.get_frame().area();
        let rows = app
            .direction_choices
            .iter()
            .filter(|(_, action)| matches!(action, Action::Highlight(_) | Action::Answer(_)))
            .map(|(rect, action)| (*rect, *action))
            .collect::<Vec<_>>();
        assert_eq!(
            rows.iter()
                .filter(|(_, action)| matches!(action, Action::Answer(0)))
                .count(),
            1,
            "the raised option is offered exactly once per shell"
        );
        for (rect, _) in &rows {
            assert!(
                area.contains(rect.as_position()),
                "{rect:?} outside {area:?}"
            );
            assert!(
                rect.y >= area.height / 2,
                "the dock row left the bottom: {rect:?}"
            );
        }
    }
}

/// The dock grows only for what it has to show: an idle dock takes no rows
/// from the work, a proposed plan's standing prompt takes one, and a queued
/// head takes the head's floor back.
#[test]
fn the_dock_grows_only_for_what_it_has_to_show() {
    let idle = app_with(&[]);
    let wide = Rect::new(0, 0, 100, 40);
    let theme = Theme::new(true, false);
    assert_eq!(
        0,
        extension_height(&idle, wide, Head::docked(&idle).as_ref(), &theme),
        "an idle dock leaves its rows to the work"
    );
    let proposed = app_with(&[serde_json::json!({
        "seq": 1, "kind": "plan_proposed",
        "payload": {"plan": "p1", "tasks": [{"id": "t1", "title": "Prepare implementation",
            "goal": "Implement the change", "kind": "implementation", "change_kind": "code",
            "acceptance_criteria": [], "depends_on": []}]}})]);
    assert!(
        proposed.view.plan_proposed() && proposed.decision_queue().is_empty(),
        "a proposed plan waits for review without queueing a decision"
    );
    assert_eq!(
        1,
        extension_height(&proposed, wide, Head::docked(&proposed).as_ref(), &theme),
        "the prompt to review a proposed plan asks for one row"
    );
    let queued = app_with(&[approval(3, "run", "Run the capture check")]);
    assert!(
        !queued.view.plan_proposed() && queued.decision_queue().len() == 1,
        "an approval was queued"
    );
    assert!(
        extension_height(&queued, wide, Head::docked(&queued).as_ref(), &theme) >= HEAD_ROWS,
        "a queued head keeps the rows a confirm needs"
    );
}

/// A question longer than one row grows the dock to the wrapped content, so
/// the question reads in full instead of being cut at its first row, and the
/// growth still keeps every click target inside the dock.
#[test]
fn a_long_question_grows_the_dock_until_it_reads_in_full() {
    let question = json!({"seq": 5, "kind": "interview_question", "payload": {
        "id": "scope", "context": "The plan spans several deliveries.",
        "question": "START Which part of the delivery plan should the team change first, \
            given the approved scope and the reviewers open findings? END",
        "options": [{"label": "Confirm", "description": "Take it"},
                    {"label": "Adjust", "description": "Change it"}]}});
    let theme = Theme::new(true, false);
    let wide = Rect::new(0, 0, 60, 40);
    let mut compact = app_with(std::slice::from_ref(&question));
    let head = Head::docked(&compact).expect("a question queues a head");
    let grown = extension_height(&compact, wide, Some(&head), &theme);
    assert!(
        grown > HEAD_ROWS,
        "a question that wraps to more rows grows the dock past its floor: {grown}"
    );
    let terminal = draw(&mut compact, 60, 40, &theme);
    let screen = painted(&terminal);
    assert!(
        screen.contains("reviewers") && screen.contains("END"),
        "the wrapped question reads in full, not just its first row: {screen:?}"
    );
    assert!(
        screen.contains("> 1. Confirm"),
        "the raised option survives the growth: {screen:?}"
    );
    let dock = compact.direction_area;
    for (rect, _) in &compact.direction_choices {
        assert!(
            rect.bottom() <= dock.bottom().saturating_sub(1),
            "a wrapped row left the queue head for the input area: {rect:?} in {dock:?}"
        );
    }
}

/// A proposed plan and a queued decision both want the dock: the decision
/// answers now, so the plan's prompt yields to the head and comes back when
/// the queue empties.
#[test]
fn a_queued_head_answers_before_the_prompt_to_review_a_plan() {
    let plan = serde_json::json!({"seq": 1, "kind": "plan_proposed",
        "payload": {"plan": "p1", "tasks": [{"id": "t1", "title": "Prepare implementation",
            "goal": "Implement the change", "kind": "implementation", "change_kind": "code",
            "acceptance_criteria": [], "depends_on": []}]}});
    for (events, prompt_shown) in [
        (vec![plan.clone()], true),
        (
            vec![plan.clone(), approval(3, "run", "Run the capture check")],
            false,
        ),
    ] {
        let mut app = app_with(&events);
        let theme = Theme::from_env();
        let terminal = draw(&mut app, 100, 30, &theme);
        let screen = painted(&terminal);
        let prompt = theme.chrome("Review plan · p");
        assert_eq!(
            screen.contains(&prompt),
            prompt_shown,
            "queue {:?} decided whether the plan prompt shows: {screen:?}",
            app.decision_queue()
                .iter()
                .map(|decision| decision.id.clone())
                .collect::<Vec<_>>()
        );
        if !prompt_shown {
            assert!(
                screen.contains(&theme.chrome("orchestrator question · 1 of 1 · Allow")),
                "the head took the prompt's row: {screen:?}"
            );
            // The prompt is not clickable while it is not painted: a click
            // where it used to sit raises an option instead of opening plan
            // review.
            assert!(
                app.direction_choices
                    .iter()
                    .all(|(_, action)| !matches!(action, Action::Plan)),
                "the plan action survived the queued head"
            );
        }
    }
}

/// A comment editor owns the dock's rows and Enter, so the queue cannot use
/// them — but an approval must never become invisible while it is open. At
/// the roomier heights the editor box covers the footer row the plain queue
/// indicator would use, so the frame's last row carries it instead.
#[test]
fn the_queue_is_still_indicated_while_an_editor_owns_the_dock() {
    for (color, ascii) in [(true, false), (false, true)] {
        let theme = Theme::new(color, ascii);
        let mut app = app_with(&[approval(3, "run", "Run the capture check")]);
        app.editor = Some(Editor::new(
            "task:t1",
            InputBuffer::with_text("a comment for the writer"),
        ));
        // 24 rows leave the head row to the footer; 30 rows inset the body a
        // row, the editor box covers the footer, and only the frame's last
        // row still carries the queue.
        for (width, height) in [(80, 24), (100, 30)] {
            let terminal = draw(&mut app, width, height, &theme);
            let screen = painted(&terminal);
            let head = theme.chrome("orchestrator question · 1 of 1 · Allow");
            assert!(
                screen.contains(&head),
                "the queued head has to show while the editor owns the dock at {width}x{height}: {screen:?}"
            );
        }
        // Enter stays with the editor: it sends the comment, and the
        // approval keeps no submit state, so nothing was answered.
        app.key(crossterm::event::KeyEvent::new(
            crossterm::event::KeyCode::Enter,
            crossterm::event::KeyModifiers::NONE,
        ));
        assert!(app.sending_comment, "Enter still belongs to the editor");
        assert_eq!(
            app.submission(&QueueId::Approval("run".into())),
            Submit::Idle,
            "the editor's Enter did not answer the approval"
        );
    }
}

/// While the flow editor owns the frame the queued decision still has to
/// be indicated: at the smallest terminal the editor filled every row, and
/// the head line it covered was the only sign a decision waited.
#[test]
fn the_queue_is_still_indicated_while_the_flow_editor_owns_the_frame() {
    for (color, ascii) in [(true, false), (false, true)] {
        let theme = Theme::new(color, ascii);
        let mut app = app_with(&[
            json!({"seq": 2, "kind": "plan_proposed", "payload": {
                "plan": "p-flow", "tasks": [{"id": "t1", "title": "Work", "change_kind": "code"}]}}),
            approval(3, "run", "Run the capture check"),
        ]);
        app.flow_editor = Some(flow_editor::FlowEditor::add_dependent(&app.view, "t1"));
        let terminal = draw(&mut app, 12, 5, &theme);
        let screen = painted(&terminal);
        assert!(
            screen.contains("Flow"),
            "the flow editor still paints at 12x5: {screen:?}"
        );
        assert!(
            screen.contains("Title"),
            "the form keeps a field row after the one it left free: {screen:?}"
        );
        // The head line is painted on the frame's last row, which is the
        // one the keybar owns and the editor has to leave free.
        let last = row(&terminal, 4, 12);
        let head = theme.chrome("? 1/1");
        assert!(
            last.contains(&head),
            "the queued head is on the last row at 12x5 in its short form, stopping at the \
             mode indicator and not covered by the editor: {last:?} in {screen:?}"
        );
    }
}

/// While the plan review owns the frame the queued decision still has to be
/// indicated: the review covers the dock's rows and its Enter, so with no row
/// left for the head line a decision would vanish for as long as it is open.
#[test]
fn the_queue_is_still_indicated_while_the_plan_review_owns_the_frame() {
    for (color, ascii) in [(true, false), (false, true)] {
        let theme = Theme::new(color, ascii);
        for (width, height) in [(12, 5), (80, 24)] {
            let mut app = app_with(&[
                json!({"seq": 2, "kind": "plan_proposed", "payload": {
                    "plan": "p-plan",
                    "tasks": [{"id": "t1", "title": "Work", "change_kind": "code"}]}}),
                approval(3, "run", "Run the capture check"),
            ]);
            app.plan_view = Some(crate::lean::tui::PlanView::new("p-plan".into()));
            let terminal = draw(&mut app, width, height, &theme);
            let last = row(&terminal, height - 1, width);
            let head = if width == 12 {
                theme.chrome("? 1/1")
            } else {
                theme.chrome("orchestrator question · 1 of 1 · Allow")
            };
            assert!(
                last.contains(&head),
                "the queued head keeps the frame's last row while the review covers \
                 the dock: {last:?} at {width}x{height}"
            );
            // Enter belongs to the review that owns the frame's keys: it opens
            // the review's own comment editor, and the approval queued behind
            // it is not answered by it.
            app.key(crossterm::event::KeyEvent::new(
                crossterm::event::KeyCode::Enter,
                crossterm::event::KeyModifiers::NONE,
            ));
            assert_eq!(
                app.editor.as_ref().map(|editor| editor.target.as_str()),
                Some("plan:p-plan"),
                "Enter reached the review rather than the queue"
            );
            assert_eq!(
                app.submission(&QueueId::Approval("run".into())),
                Submit::Idle,
                "the review's Enter did not answer the approval"
            );
        }
    }
}

/// The collapsed direction prompt keeps symmetric empty card lines above and
/// below its text whenever the terminal is tall enough, and collapses to one
/// row on short viewports.
#[test]
fn collapsed_direction_input_has_empty_lines_above_and_below_text() {
    for (color, ascii) in [(true, false), (false, true)] {
        let theme = Theme::new(color, ascii);
        for (width, height, target) in [
            (80, 24, None),
            (100, 30, None),
            (160, 50, None),
            (80, 24, Some("worker:t1")),
            (160, 50, Some("reviewer:t1")),
        ] {
            let mut app = app_with(&[]);
            if let Some(target) = target {
                app.view.tasks.push(view::TaskRow {
                    id: "t1".into(),
                    ..Default::default()
                });
                app.open_details(target.into());
            }
            let terminal = draw(&mut app, width, height, &theme);
            let dock = app.direction_area;
            assert_eq!(
                dock.height, 3,
                "collapsed direction input gets 3 rows at {width}x{height}: {dock:?}"
            );
            let slice = |y| {
                let buffer = terminal.backend().buffer();
                (dock.x..dock.right())
                    .map(|x| buffer[(x, y)].symbol())
                    .collect::<String>()
            };
            assert!(
                slice(dock.y).trim().is_empty(),
                "expected empty line above direction text at {width}x{height}: {:?}",
                slice(dock.y)
            );
            assert!(
                slice(dock.y + 1).contains(":  Give direction"),
                "expected direction text on middle row at {width}x{height}: {:?}",
                slice(dock.y + 1)
            );
            assert!(
                slice(dock.y + 2).trim().is_empty(),
                "expected empty line below direction text at {width}x{height}: {:?}",
                slice(dock.y + 2)
            );
            let buffer = terminal.backend().buffer();
            let idle_fill = theme.raised().bg.unwrap_or(ratatui::style::Color::Reset);
            for y in dock.y..dock.bottom() {
                assert_eq!(
                    buffer[(dock.x, y)].bg,
                    idle_fill,
                    "direction input fill covers row {y} at {width}x{height}"
                );
            }
            app.key(crossterm::event::KeyEvent::new(
                KeyCode::Char('i'),
                KeyModifiers::NONE,
            ));
            let terminal = draw(&mut app, width, height, &theme);
            let input = app.direction_input_area;
            assert!(!input.is_empty());
            assert_eq!(
                terminal.backend().buffer()[(input.x, input.y)].bg,
                theme
                    .focus_surface()
                    .bg
                    .unwrap_or(ratatui::style::Color::Reset)
            );
        }
        let mut compact = app_with(&[]);
        let terminal = draw(&mut compact, 80, 19, &theme);
        let dock = compact.direction_area;
        assert_eq!(dock.height, 1);
        assert!(row(&terminal, dock.y, 80).contains(":  Give direction"));
    }
}

/// The focused input keeps its suggestion until the first letter, and brings it
/// back once the draft is empty again.
#[test]
fn the_focused_input_suggests_what_to_write_while_it_is_empty() {
    let press = |app: &mut App, code| {
        app.key(crossterm::event::KeyEvent::new(code, KeyModifiers::NONE));
    };
    for (color, ascii) in [(true, false), (false, true)] {
        let theme = Theme::new(color, ascii);
        for (width, height) in [(160, 50), (80, 24), (40, 12), (12, 5)] {
            let own_answer = [KeyCode::Char('I'), KeyCode::Up];
            for (events, target, keys, hint) in [
                (
                    vec![],
                    None,
                    &[KeyCode::Char('i')][..],
                    "Give direction, change scope, ask a question…",
                ),
                (
                    vec![],
                    Some("worker:t1"),
                    &[KeyCode::Char('i')],
                    "Give direction, change scope, ask a question…",
                ),
                (
                    vec![question(5)],
                    None,
                    &own_answer,
                    "Type a different answer here…",
                ),
                (
                    vec![question(5)],
                    None,
                    &own_answer[..1],
                    "Choose Other to type your own answer…",
                ),
            ] {
                let mut app = app_with(&events);
                app.view.user_decision = !events.is_empty();
                if let Some(target) = target {
                    app.view.tasks.push(view::TaskRow {
                        id: "t1".into(),
                        ..Default::default()
                    });
                    app.open_details(target.into());
                }
                for key in keys {
                    press(&mut app, *key);
                }
                let shown = |app: &mut App| {
                    let terminal = draw(app, width, height, &theme);
                    let input = app.direction_input_area;
                    let buffer = terminal.backend().buffer();
                    let text = (input.x..input.right())
                        .map(|x| buffer[(x, input.y)].symbol())
                        .collect::<String>();
                    (text.trim_end().to_owned(), buffer[(input.x, input.y)].fg)
                };
                let (text, color) = shown(&mut app);
                assert!(text.starts_with(&hint[..4]), "{width}x{height}: {text:?}");
                if width >= 80 {
                    assert_eq!(text, theme.chrome(hint), "{width}x{height}");
                }
                let dim = theme.dim().fg.unwrap_or(ratatui::style::Color::Reset);
                assert_eq!(color, dim, "{width}x{height}");

                if app.mode() != Mode::Text {
                    continue;
                }
                press(&mut app, KeyCode::Char('z'));
                assert_eq!(shown(&mut app).0, "z", "{width}x{height}: {hint}");
                press(&mut app, KeyCode::Backspace);
                assert_eq!(shown(&mut app).0, text, "{width}x{height}: {hint}");
            }
        }
    }
}

/// The text one frame row shows, left to right.
fn row(terminal: &Terminal<TestBackend>, row: u16, width: u16) -> String {
    let buffer = terminal.backend().buffer();
    (0..width)
        .map(|column| buffer[(column, row)].symbol())
        .collect()
}

/// A finished session asks through the same panel as an approval: it takes the
/// keys on arrival, numbers its options and names the same shortcuts.
#[test]
fn a_finished_session_uses_the_panel_of_every_other_decision() {
    use crate::lean::tui::input_owner::{InputKind, InputOwner};
    let theme = Theme::new(true, false);
    let mut panels = Vec::new();
    for event in [approval(1, "r", "Run the tests"), completed(1)] {
        let mut app = App::test_app();
        app.apply_update(Update::Events {
            conversation: app.active_conversation_key(),
            generation: app.generation,
            events: vec![event],
            idle: true,
            observer: false,
        });
        let terminal = draw(&mut app, 110, 30, &theme);
        assert_eq!(app.input_owner(InputKind::Key), InputOwner::Decision);
        let keybar = row(&terminal, 28, 110) + &row(&terminal, 29, 110);
        assert!(keybar.contains("enter confirm"), "{keybar:?}");
        assert!(painted(&terminal).contains("> 1. "));
        panels.push(keybar);
    }
    assert_eq!(panels[0], panels[1]);
}

#[test]
fn an_action_under_way_or_done_does_not_ask_again_and_a_failed_one_does() {
    for (result, asks) in [
        (json!({"status": "succeeded", "summary": "merged"}), false),
        (json!({"status": "failed", "details": "raw"}), true),
        (
            json!({"status": "missing_inputs", "inputs": ["remote"]}),
            true,
        ),
    ] {
        let app = app_with(&[
            completed(5),
            json!({"seq": 6, "kind": "session_action_result", "payload": {
                "action": "merge_with_main", "result": result}}),
        ]);
        assert_eq!(app.newest_prompt_arrival().is_some(), asks);
        assert_eq!(app.decision_queue().len(), 1, "the choice stays available");
    }
}
