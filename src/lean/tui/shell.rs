use super::super::{cli::Options, daemon::Client};
use super::{App, InputBuffer, clipboard, theme, to_indexed_colors, truecolor_terminal, workspace};
use crate::Result;
use crate::lean::store::now_ms;
use crossterm::event::{
    self, DisableBracketedPaste, DisableFocusChange, DisableMouseCapture, EnableBracketedPaste,
    EnableFocusChange, EnableMouseCapture, Event, KeyEventKind, KeyboardEnhancementFlags,
    PopKeyboardEnhancementFlags, PushKeyboardEnhancementFlags,
};
use ratatui::{layout::Rect, style::Style};
use std::io::IsTerminal;
use std::sync::atomic::Ordering;
use std::time::Duration;

pub fn run(options: &Options, client: Client) -> Result<()> {
    let (mut app, received) = initialize(options, &client)?;
    let rendering = Rendering::from_environment();
    let mut terminal = ratatui::init();
    enable_capture();
    app.enhanced_keyboard = enhanced_keyboard();
    let result = run_loop(&mut app, &mut terminal, &received, rendering);
    app.shutdown_discovery();
    app.save_place();
    app.stop_poller.store(true, Ordering::SeqCst);
    disable_capture();
    ratatui::restore();
    result
}

/// Whether this terminal reports Ctrl+Enter as a chord of its own. The flag
/// `enable_capture` pushed only pays off where the terminal answers the query
/// that reports the enhanced keyboard state, and answering it reads a reply from
/// the keyboard, so the question belongs here: after raw mode and the flag,
/// before `run_loop` reads an event, and asked once, because a reply arriving
/// between two keys would change the rule under the user's hands.
fn enhanced_keyboard() -> bool {
    keyboard_enhancement(std::io::stdin().is_terminal(), || {
        crossterm::terminal::supports_keyboard_enhancement().unwrap_or(false)
    })
}

/// The probe as a rule over whether a keyboard is there to be asked and what it
/// answered, so the rule can be read without one. A keyboard that is not there,
/// and a terminal that declines the question, record the same degraded answer:
/// Ctrl+Enter arrives as Ctrl+M, or not at all, so the key row names Ctrl+S as
/// the send chord. A plain Enter sends a written draft either way.
fn keyboard_enhancement(asked: bool, answer: impl FnOnce() -> bool) -> bool {
    asked && answer()
}

struct Rendering {
    no_color: bool,
    truecolor: bool,
}

impl Rendering {
    fn from_environment() -> Self {
        let no_color = std::env::var_os("NO_COLOR").is_some_and(|value| !value.is_empty());
        if no_color {
            // The application owns the NO_COLOR rule: the theme already draws
            // every chrome cell with default colors. Crossterm would otherwise
            // strip even the truecolor a live CLI printed inside its PTY panel,
            // so force its writer to emit the colors the buffer actually holds.
            crossterm::style::force_color_output(true);
        }
        Self {
            no_color,
            truecolor: truecolor_terminal(),
        }
    }
}

fn initialize(options: &Options, client: &Client) -> Result<(App, super::UpdateReceiver)> {
    let conversation = options.conversation(client)?;
    let (updates, received) = super::update_channel(256);
    let mut app = App::bootstrap(client.clone(), updates);
    app.animate_graph = true;
    app.project = options
        .project
        .file_name()
        .map_or_else(String::new, |name| name.to_string_lossy().into_owned());
    app.conversation.clear();
    app.generation = 0;
    app.input = InputBuffer::with_text(options.message.clone().unwrap_or_default());
    app.notice = client.notice.clone();
    app.terminal_area = Rect::default();
    app.load_history(client.state_dir());
    if let Ok(kept) = crate::lean::preferences::Kept::from_env() {
        app.keep_preferences(kept);
    }
    app.register_project(workspace::ProjectConn::new(
        options.project.clone(),
        client.clone(),
    ));
    app.open(conversation);
    Ok((app, received))
}

fn enable_capture() {
    let _ = crossterm::execute!(
        std::io::stdout(),
        EnableBracketedPaste,
        EnableMouseCapture,
        EnableFocusChange,
        PushKeyboardEnhancementFlags(KeyboardEnhancementFlags::DISAMBIGUATE_ESCAPE_CODES)
    );
}

fn disable_capture() {
    let _ = crossterm::execute!(
        std::io::stdout(),
        DisableBracketedPaste,
        DisableMouseCapture,
        DisableFocusChange,
        PopKeyboardEnhancementFlags
    );
}

fn run_loop(
    app: &mut App,
    terminal: &mut ratatui::DefaultTerminal,
    received: &super::UpdateReceiver,
    rendering: Rendering,
) -> Result<()> {
    loop {
        apply_pending(app, received);
        advance_frame(app);
        draw_frame(app, terminal, &rendering)?;
        app.follow_review();
        copy_clipboard(app);
        if let Some(call) = app.call_user(now_ms()) {
            // A terminal that takes no more words fails with the next frame.
            let _ = super::notify::notify(&mut std::io::stdout().lock(), &call);
        }
        if !handle_events(app)? {
            return Ok(());
        }
    }
}

fn apply_pending(app: &mut App, received: &super::UpdateReceiver) {
    while let Ok(update) = received.try_recv() {
        app.apply_update(update);
    }
}

fn advance_frame(app: &mut App) {
    app.tick = app.tick.wrapping_add(1);
    app.scene_clock.get_or_insert_with(std::time::Instant::now);
    if let Some(plan) = &mut app.plan_view {
        plan.tick = app.tick;
    }
}

fn draw_frame<B: ratatui::backend::Backend>(
    app: &mut App,
    terminal: &mut ratatui::Terminal<B>,
    rendering: &Rendering,
) -> Result<()> {
    // Keep a failed frame's reason available to the next successful frame.
    // In particular, do not rebuild or replace either configuration draft map
    // while handling a backend error.
    show_rendering_error(app);
    let result = terminal.draw(|frame| {
        if !rendering.no_color {
            let area = frame.area();
            frame.render_widget(
                ratatui::widgets::Block::default()
                    .style(Style::default().bg(theme::ayu::BG).fg(theme::ayu::FG)),
                area,
            );
        }
        app.draw(frame);
        if !rendering.no_color && !rendering.truecolor {
            to_indexed_colors(frame.buffer_mut());
        }
    });
    handle_draw_result(app, result.map(|_| ()))
}

/// Convert a backend draw result into a recoverable frontend outcome. This is
/// deliberately private: the shell test can inject a raw error without making
/// the event loop or a real terminal part of the test API.
fn handle_draw_result<E: std::fmt::Display>(
    app: &mut App,
    result: std::result::Result<(), E>,
) -> Result<()> {
    match result {
        Ok(()) => {
            app.rendering_error = None;
            Ok(())
        }
        Err(error) => {
            app.rendering_error = Some(error.to_string());
            show_rendering_error(app);
            // A draw failure is not a reason to terminate the event loop or
            // discard the current editor. The next iteration can draw again.
            Ok(())
        }
    }
}

fn show_rendering_error(app: &mut App) {
    let Some(raw) = app.rendering_error.clone() else {
        return;
    };
    // The current raw reason replaces (never concatenates onto) the global
    // notice, and the owning editor retains distinct failures in its bounded
    // diagnostic history. A latched conflict keeps its recovery guidance.
    let rendered = format!("Render error: {raw}");
    app.notice = Some(rendered.clone());
    if let Some(editor) = app.config_editor.as_mut() {
        editor.push_diagnostic_history(&rendered);
        editor.status = rendered;
        if editor.conflict {
            editor.status = super::config::conflict_status(editor);
        }
    }
}

fn copy_clipboard(app: &mut App) {
    let Some(text) = app.pending_clipboard.take() else {
        return;
    };
    match clipboard::copy_text(&mut std::io::stdout().lock(), &text) {
        Ok(clipboard::CopyMethod::Osc52) => {}
        Ok(clipboard::CopyMethod::Fallback { osc52_error }) => {
            app.notice = Some(format!("OSC 52 failed: {osc52_error}; copied with pbcopy"));
        }
        Err(error) => app.notice = Some(error.to_string()),
    }
}

fn handle_events(app: &mut App) -> Result<bool> {
    let wait = if app.graph_anim.is_some() { 16 } else { 100 };
    if !event::poll(Duration::from_millis(wait))? {
        return Ok(true);
    }
    Ok(dispatch_event(app, event::read()?))
}

fn dispatch_event(app: &mut App, event: Event) -> bool {
    match event {
        Event::FocusGained | Event::FocusLost => {
            app.window_in_front(event == Event::FocusGained, now_ms());
            return true;
        }
        Event::Resize(..) => {}
        _ => app.user_acts(now_ms()),
    }
    match event {
        Event::Key(key) if key.kind != KeyEventKind::Release || app.native_focused() => {
            if !app.holds_back(&key) {
                app.notice = None;
            }
            app.key(key)
        }
        Event::Mouse(mouse) => app.mouse(mouse),
        Event::Paste(text) => {
            app.paste(&text);
            true
        }
        _ => true,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lean::tui::{Update, update_channel};
    use std::sync::mpsc;

    /// The startup probe is a rule over whether a keyboard is there to be
    /// asked and what it answers: asked once, before the event loop reads
    /// stdin, because a reply landing between two keys would change the rule
    /// under the user's hands. The send chord the key row names follows the
    /// answer read through this one function.
    #[test]
    fn the_probe_records_degraded_where_the_enhancement_was_not_confirmed() {
        for (asked, answered, expected) in [
            // No keyboard to ask: the query is never made, so nothing may be
            // reported as confirmed.
            (false, true, false),
            (false, false, false),
            // A terminal that declines the question, or answers it with an
            // error the probe swallows, is degraded in the same way.
            (true, false, false),
            // Only a terminal that says yes gets the chord.
            (true, true, true),
        ] {
            let calls = std::cell::Cell::new(0usize);
            let answer = || {
                calls.set(calls.get() + 1);
                answered
            };
            assert_eq!(
                keyboard_enhancement(asked, answer),
                expected,
                "the probe recorded {asked:?} {answered:?} wrongly"
            );
            assert_eq!(
                calls.get(),
                usize::from(asked),
                "the probe asked a keyboard that was not there, or never asked \
                 the one that was"
            );
        }
        // A frontend built for a test starts on the enhanced rule, so the
        // degraded branch is asked for rather than inherited from this process.
        assert!(App::test_app().enhanced_keyboard);
    }

    /// Run inside a PTY and send Right, Tab, b, Shift+Tab, Left, i, Esc,
    /// waiting for READY and then for each STEP before sending the next key.
    #[test]
    #[ignore = "requires a controlling PTY and real terminal input"]
    fn real_terminal_workbench_navigation() {
        use crate::lean::tui::{NavigationFocus, WorkbenchTab};
        use std::io::Write;
        let mut app = App::test_app();
        app.open_details("orchestrator".into());
        let mut terminal =
            ratatui::Terminal::new(ratatui::backend::TestBackend::new(80, 24)).unwrap();
        terminal.draw(|frame| app.draw(frame)).unwrap();
        crossterm::terminal::enable_raw_mode().unwrap();
        struct RawMode;
        impl Drop for RawMode {
            fn drop(&mut self) {
                let _ = crossterm::terminal::disable_raw_mode();
            }
        }
        let _raw = RawMode;
        let states = [
            (WorkbenchTab::Pty, NavigationFocus::WorkbenchContent),
            (WorkbenchTab::Pty, NavigationFocus::WorkbenchTerminal),
            (WorkbenchTab::Pty, NavigationFocus::WorkbenchList),
            (WorkbenchTab::Pty, NavigationFocus::WorkbenchTerminal),
            (WorkbenchTab::Summary, NavigationFocus::WorkbenchContent),
            (WorkbenchTab::Summary, NavigationFocus::Composer),
            (WorkbenchTab::Summary, NavigationFocus::WorkbenchContent),
        ];
        println!("READY");
        std::io::stdout().flush().unwrap();
        for (index, (tab, focus)) in states.into_iter().enumerate() {
            let deadline = std::time::Instant::now() + Duration::from_secs(120);
            loop {
                assert!(
                    std::time::Instant::now() < deadline,
                    "input missing at step {index}"
                );
                assert!(handle_events(&mut app).unwrap());
                if (app.navigation.presentation().tab, app.navigation.focus) == (tab, focus) {
                    break;
                }
            }
            terminal.draw(|frame| app.draw(frame)).unwrap();
            println!("STEP {index}");
            std::io::stdout().flush().unwrap();
        }
    }

    #[test]
    fn modal_input_dispatch_keeps_release_repeat_and_non_input_event_policy() {
        use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
        let mut app = App::test_app();
        app.open_details("worker:t1".into());
        app.key(KeyEvent::new(KeyCode::Tab, KeyModifiers::NONE));
        let received = app.bind_native_input_for_test();
        app.key(KeyEvent::new(KeyCode::Char('t'), KeyModifiers::NONE));
        assert!(app.native_focused());
        let mut release = KeyEvent::new(KeyCode::Char('x'), KeyModifiers::NONE);
        release.kind = KeyEventKind::Release;
        assert!(dispatch_event(&mut app, Event::Key(release)));
        assert!(
            matches!(received.try_recv(), Ok(crate::lean::tui::native_view::Command::Input(crate::lean::terminal::Input::Key { event })) if event == release)
        );
        app.show_help(crate::lean::tui::palette::Help::Details);
        let mut down = KeyEvent::new(KeyCode::Down, KeyModifiers::NONE);
        down.kind = KeyEventKind::Release;
        dispatch_event(&mut app, Event::Key(down));
        assert_eq!(app.help_scroll, 0);
        down.kind = KeyEventKind::Repeat;
        dispatch_event(&mut app, Event::Key(down));
        assert_eq!(app.help_scroll, 1);
        let navigation = app.navigation.clone();
        for event in [Event::Resize(10, 4), Event::FocusLost, Event::FocusGained] {
            assert!(dispatch_event(&mut app, event));
        }
        assert_eq!(app.navigation, navigation);
        assert_eq!(app.help_scroll, 1);
        assert!(received.try_recv().is_err());
    }

    #[test]
    fn rendering_failure_preserves_unsaved_config_draft() {
        let source = include_str!("../../../examples/antislop.toml");
        let path = "/project/antislop.toml".to_owned();
        let mut app = App::test_app();
        app.config_editor =
            Some(crate::lean::tui::config::ConfigEditor::new(source, path.clone()).unwrap());
        let editor = app.config_editor.as_mut().unwrap();
        let index = editor
            .fields
            .iter()
            .position(|field| field.path == ["policy", "local_commits"])
            .unwrap();
        editor.fields[index].input = InputBuffer::with_text("false");
        editor.selected = index;
        editor.fields[index].error = Some("stale field diagnostic".into());
        let expected_inputs = editor.inputs();
        let expected_baseline = editor.baseline.clone();
        let expected_base = editor.base_source.clone();
        let rendering = Rendering {
            no_color: true,
            truecolor: false,
        };

        handle_draw_result(&mut app, Err("raw terminal draw failure")).unwrap();
        {
            let editor = app.config_editor.as_ref().unwrap();
            assert_eq!(editor.inputs(), expected_inputs);
            assert_eq!(editor.baseline, expected_baseline);
            assert_eq!(editor.base_source, expected_base);
            assert!(editor.is_dirty());
        }
        assert!(app.config_editor.is_some());
        assert!(
            app.notice
                .as_deref()
                .is_some_and(|notice| notice.contains("raw terminal draw failure"))
        );

        // A later real TestBackend draw recovers and exposes the raw reason,
        // without replacing the editor or its fields.
        let mut terminal =
            ratatui::Terminal::new(ratatui::backend::TestBackend::new(120, 40)).unwrap();
        draw_frame(&mut app, &mut terminal, &rendering).unwrap();
        assert!(
            app.config_editor
                .as_ref()
                .unwrap()
                .status
                .contains("raw terminal draw failure")
        );
        let text: String = terminal
            .backend()
            .buffer()
            .content
            .iter()
            .map(|cell| cell.symbol())
            .collect();
        assert!(
            text.contains("raw terminal draw failure"),
            "the recovered rendering error must be visible, not hidden by a field diagnostic: {text}"
        );

        // The same dirty draft can still be emitted and accepted by the normal
        // save reply path after rendering has recovered.
        let saved = app.config_editor.as_mut().unwrap().source().unwrap();
        let project = app.client.state_dir().to_string_lossy().into_owned();
        app.apply_update(Update::Config {
            project,
            save: true,
            reply: Ok(serde_json::json!({
                "toml": saved,
                "path": path,
                "status": "applied",
                "warnings": []
            })),
        });
        let editor = app.config_editor.as_ref().unwrap();
        assert_eq!(editor.inputs(), expected_inputs);
        assert_eq!(editor.status, "Saved and applied live.");
    }

    #[test]
    fn pending_save_is_verified_against_the_stored_toml_without_reemitting() {
        let source = include_str!("../../../examples/antislop.toml");
        let path = "/project/antislop.toml".to_owned();
        let mut app = App::test_app();
        app.config_editor =
            Some(crate::lean::tui::config::ConfigEditor::new(source, path.clone()).unwrap());
        let editor = app.config_editor.as_mut().unwrap();
        let index = editor
            .fields
            .iter()
            .position(|field| field.path == ["policy", "local_commits"])
            .unwrap();
        editor.fields[index].input = InputBuffer::with_text("false");
        let submitted = editor.source().unwrap();
        assert!(submitted.contains("local_commits = false"));
        let editor = app.config_editor.as_mut().unwrap();
        editor.pending_source = Some(submitted.clone());
        editor.pending = true;
        let expected_inputs = editor.inputs();
        let expected_baseline = editor.baseline.clone();
        let project = app.client.state_dir().to_string_lossy().into_owned();

        // A mismatched echo is rejected without re-emitting the draft:
        // inputs, baseline and field diagnostics are untouched.
        let other = submitted.replace("local_commits = false", "local_commits = true");
        app.apply_update(Update::Config {
            project: project.clone(),
            save: true,
            reply: Ok(serde_json::json!({
                "toml": other,
                "path": path.clone(),
                "status": "applied",
                "warnings": []
            })),
        });
        let editor = app.config_editor.as_ref().unwrap();
        assert!(editor.status.contains("mismatch"), "{}", editor.status);
        assert_eq!(editor.inputs(), expected_inputs);
        assert_eq!(editor.baseline, expected_baseline);
        assert!(editor.pending_source.is_none(), "stored payload consumed");

        // The exact stored payload verifies and applies.
        app.config_editor.as_mut().unwrap().pending_source = Some(submitted);
        app.apply_update(Update::Config {
            project,
            save: true,
            reply: Ok(serde_json::json!({
                "toml": app.config_editor.as_ref().unwrap().pending_source.clone().unwrap(),
                "path": path,
                "status": "applied",
                "warnings": []
            })),
        });
        let editor = app.config_editor.as_ref().unwrap();
        assert_eq!(editor.status, "Saved and applied live.");
        assert!(!editor.is_dirty());
    }

    #[test]
    fn distinct_render_failures_keep_a_bounded_history_and_the_latest_reason() {
        let source = include_str!("../../../examples/antislop.toml");
        let mut app = App::test_app();
        app.config_editor = Some(
            crate::lean::tui::config::ConfigEditor::new(source, "antislop.toml".into()).unwrap(),
        );
        let editor = app.config_editor.as_mut().unwrap();
        let index = editor
            .fields
            .iter()
            .position(|field| field.path == ["policy", "local_commits"])
            .unwrap();
        editor.fields[index].input = InputBuffer::with_text("false");
        let expected_inputs = editor.inputs();

        for number in 0..8 {
            handle_draw_result(&mut app, Err(format!("raw failure {number}"))).unwrap();
        }
        let editor = app.config_editor.as_ref().unwrap();
        assert_eq!(editor.inputs(), expected_inputs, "draft preserved");
        assert!(editor.is_dirty());
        assert!(
            editor.diagnostic_history.len() <= crate::lean::tui::config::DIAGNOSTIC_HISTORY_LIMIT,
            "history must stay bounded: {:?}",
            editor.diagnostic_history
        );
        assert!(
            editor.status.contains("raw failure 7"),
            "current raw reason: {}",
            editor.status
        );
        assert!(
            !editor.status.contains("raw failure 0"),
            "oldest distinct failures are dropped: {}",
            editor.status
        );
        assert!(
            app.notice
                .as_deref()
                .is_some_and(|notice| notice.contains("raw failure 7")),
            "notice carries only the latest reason: {:?}",
            app.notice
        );
        // Recovery after later draws clears the transient error but keeps
        // the retained draft and its bounded history.
        let rendering = Rendering {
            no_color: true,
            truecolor: false,
        };
        let mut terminal =
            ratatui::Terminal::new(ratatui::backend::TestBackend::new(120, 40)).unwrap();
        draw_frame(&mut app, &mut terminal, &rendering).unwrap();
        assert!(app.rendering_error.is_none());
        assert_eq!(
            app.config_editor.as_ref().unwrap().inputs(),
            expected_inputs
        );
    }

    #[test]
    fn ui_drains_replacement_queue_without_blocking_on_its_sender() {
        let (sender, receiver) = update_channel(1);
        let client = Client::at(std::path::Path::new("/dev/null"));
        let mut app = App::test_app_with_client_and_updates(client, sender.clone());
        sender.send(Update::Notice("first".into())).unwrap();

        let (done, sent) = mpsc::channel();
        let producer = sender.clone();
        let join = std::thread::spawn(move || {
            producer.send(Update::Notice("second".into())).unwrap();
            done.send(()).unwrap();
        });
        apply_pending(&mut app, &receiver);
        sent.recv_timeout(Duration::from_secs(120)).unwrap();
        apply_pending(&mut app, &receiver);

        assert_eq!(app.notice.as_deref(), Some("second"));
        assert!(receiver.try_recv().is_err());
        join.join().unwrap();
    }
}
