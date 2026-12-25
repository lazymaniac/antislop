use super::super::{cli::Options, daemon::Client};
use super::{App, InputBuffer, clipboard, theme, to_indexed_colors, truecolor_terminal, workspace};
use crate::Result;
use crossterm::event::{
    self, DisableBracketedPaste, DisableMouseCapture, EnableBracketedPaste, EnableMouseCapture,
    Event, KeyEventKind, KeyboardEnhancementFlags, PopKeyboardEnhancementFlags,
    PushKeyboardEnhancementFlags,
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
/// Ctrl+Enter arrives as Ctrl+M, or not at all, so a plain Enter keeps the
/// draft it was given and the send goes to a chord of its own.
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
    app.load_history(&options.state);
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
        PushKeyboardEnhancementFlags(KeyboardEnhancementFlags::DISAMBIGUATE_ESCAPE_CODES)
    );
}

fn disable_capture() {
    let _ = crossterm::execute!(
        std::io::stdout(),
        DisableBracketedPaste,
        DisableMouseCapture,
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
        copy_clipboard(app);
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

fn draw_frame(
    app: &mut App,
    terminal: &mut ratatui::DefaultTerminal,
    rendering: &Rendering,
) -> Result<()> {
    terminal.draw(|frame| {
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
    })?;
    Ok(())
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
    /// under the user's hands. Every key binding that depends on telling
    /// Ctrl+Enter from Enter reads the answer through this one function.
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

    /// Run inside a PTY and send Ctrl+Right, Tab, Shift+Tab, Ctrl+Left,
    /// Ctrl+K, Esc, Tab, waiting for each STEP before sending the next key.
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
            (
                WorkbenchTab::Conversation,
                NavigationFocus::WorkbenchContent,
            ),
            (
                WorkbenchTab::Conversation,
                NavigationFocus::WorkbenchTerminal,
            ),
            (
                WorkbenchTab::Conversation,
                NavigationFocus::WorkbenchContent,
            ),
            (WorkbenchTab::Summary, NavigationFocus::WorkbenchContent),
            (WorkbenchTab::Summary, NavigationFocus::Composer),
            (WorkbenchTab::Summary, NavigationFocus::WorkbenchContent),
            (WorkbenchTab::Summary, NavigationFocus::WorkbenchTerminal),
        ];
        println!("READY");
        std::io::stdout().flush().unwrap();
        for (index, (tab, focus)) in states.into_iter().enumerate() {
            let deadline = std::time::Instant::now() + Duration::from_secs(30);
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
        sent.recv_timeout(Duration::from_secs(1)).unwrap();
        apply_pending(&mut app, &receiver);

        assert_eq!(app.notice.as_deref(), Some("second"));
        assert!(receiver.try_recv().is_err());
        join.join().unwrap();
    }
}
