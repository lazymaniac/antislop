use super::super::view::CODE_CHECKS;
use super::super::*;
use ratatui::layout::Margin;

/// What stands in for an agent's terminal while the runtime checks its result.
#[derive(Clone, Copy, Default)]
pub(super) struct TerminalStand<'a> {
    pub notice: Option<&'a str>,
    pub check_log: Option<&'a std::path::Path>,
    /// The agent's turn runs, so a session may still appear.
    pub running: bool,
}

impl Details {
    pub(super) fn draw_workbench_terminal_for(
        &mut self,
        frame: &mut Frame,
        area: Rect,
        key: &str,
        stand: TerminalStand<'_>,
        theme: &Theme,
    ) {
        let TerminalStand {
            notice,
            check_log,
            running,
        } = stand;
        if area.is_empty() {
            self.native_areas = [Rect::default(); 2];
            return;
        }
        let content_area = self.text_area;
        let content_scroll = self.scroll;
        frame.render_widget(Block::default().style(theme.terminal()), area);
        let (inner, footer) = terminal_areas(area);
        self.native_areas[0] = inner;
        let editing = std::mem::replace(&mut self.editing, false);
        let rendered = if let Some(log) = check_log {
            self.check_output.draw(frame, inner, log, theme);
            true
        } else {
            self.draw_native_panel(frame, key, 0, true, inner, theme)
        };
        let error = check_log
            .is_none()
            .then(|| self.terminal_error(key))
            .flatten();
        if !rendered {
            let absent = self
                .native
                .get(key)
                .and_then(|snapshot| snapshot.absent.as_deref())
                .map(|absent| match absent {
                    native_view::UNREPORTED if !running => native_view::ENDED,
                    absent => absent,
                });
            let status = absent_terminal(key, error, notice, absent, theme);
            frame.render_widget(status.wrap(ratatui::widgets::Wrap { trim: true }), inner);
        }
        let error = error.filter(|_| rendered || inner.is_empty());
        let notice = notice.filter(|_| rendered);
        frame.render_widget(terminal_footer(error, notice, theme), footer);
        self.editing = editing;
        self.text_area = content_area;
        self.scroll = content_scroll;
        self.native_areas[1] = Rect::default();
    }

    fn terminal_error(&self, key: &str) -> Option<&str> {
        let snapshot = self.native.get(key)?;
        let screen_error = || snapshot.screen.as_ref()?.error.as_deref();
        snapshot.error.as_deref().or_else(screen_error)
    }

    pub(super) fn draw_overview(
        &mut self,
        frame: &mut Frame,
        view: &View,
        body: Rect,
        theme: &Theme,
    ) {
        let keys = self.session_keys();
        self.active_panel = self.active_panel.min(keys.len().saturating_sub(1));
        let areas = session_areas(&keys, body);
        for (index, area) in areas.iter().enumerate() {
            let panel = if areas.len() == 1 {
                self.active_panel
            } else {
                index
            };
            self.draw_session_panel(frame, view, &keys[panel], panel, *area, theme);
        }
    }
    fn draw_session_panel(
        &mut self,
        frame: &mut Frame,
        view: &View,
        key: &str,
        panel: usize,
        area: Rect,
        theme: &Theme,
    ) {
        let active = panel == self.active_panel;
        let running = view.agents.get(key).is_some_and(|agent| agent.running);
        let block = session_block(self, key, active, running, theme);
        let inner = block.inner(area);
        frame.render_widget(block, area);
        self.native_areas[panel] = Rect::new(
            inner.x,
            inner.y,
            inner.width,
            inner.height.saturating_sub(1),
        );
        if self.draw_native_panel(frame, key, panel, active, inner, theme) {
            return;
        }
        self.draw_composer_panel(frame, key, panel, active, inner, theme);
    }

    fn draw_native_panel(
        &self,
        frame: &mut Frame,
        key: &str,
        panel: usize,
        active: bool,
        inner: Rect,
        theme: &Theme,
    ) -> bool {
        if self.editing {
            return false;
        }
        let Some(snapshot) = self.native.get(key) else {
            return false;
        };
        let Some(screen) = &snapshot.screen else {
            return false;
        };
        super::super::native_view::render(
            frame,
            self.native_areas[panel],
            screen,
            self.native_focus && active,
        );
        let status = native_status(self, snapshot, screen, active);
        let status = if snapshot.error.is_none() && screen.error.is_none() {
            theme.chrome(&status)
        } else {
            status
        };
        if self.native_areas[panel].bottom() < inner.bottom() {
            draw_session_status(frame, inner, &status, theme);
        }
        true
    }

    fn draw_composer_panel(
        &mut self,
        frame: &mut Frame,
        key: &str,
        panel: usize,
        active: bool,
        inner: Rect,
        theme: &Theme,
    ) {
        if active {
            self.text_area = inner;
            self.scroll = 0;
        }
        let area = composer_status_area(inner);
        let draft_key = (self.conversation_key(), self.draft_owner(key));
        let drafts = self.drafts.borrow();
        let composer = drafts.get(&draft_key);
        let title = format!(
            "To {} {} {} {}",
            theme.glyphs().dot,
            self.composer_recipient(key),
            theme.glyphs().dot,
            composer_mode_label(composer.map_or_else(Default::default, |composer| composer.mode))
        );
        let editor = super::composer::panel_editor_area(area);
        let wrap_width = super::composer::panel_wrap_width(area);
        self.input_width[panel] = wrap_width;
        let status = composer_status(self, key, composer, active, theme);
        let lines = composer
            .map(|composer| wrap(&theme.clean(&composer.input.text), wrap_width))
            .unwrap_or_default();
        let cursor = composer.and_then(|composer| {
            (active && self.editing && editor.width > 0 && editor.height > 0).then(|| {
                let (column, row) = composer.input.visual_cursor(wrap_width);
                let first_line = row.saturating_sub(usize::from(editor.height.saturating_sub(1)));
                (column, row, first_line)
            })
        });
        super::composer::draw_panel(
            frame,
            area,
            super::composer::Panel {
                title: &title,
                status: &status,
                lines: &lines,
                focused: active && self.editing,
                cursor,
            },
            theme,
        );
    }
}

fn composer_status_area(inner: Rect) -> Rect {
    let [_, area] = Layout::vertical([Constraint::Min(1), Constraint::Length(7.min(inner.height))])
        .areas(inner);
    area
}

fn session_areas(keys: &[String], body: Rect) -> Vec<Rect> {
    if keys.len() == 2 && body.width >= 80 {
        Layout::horizontal([Constraint::Percentage(50), Constraint::Percentage(50)])
            .split(body)
            .to_vec()
    } else {
        vec![body]
    }
}

fn session_block(
    details: &Details,
    key: &str,
    active: bool,
    running: bool,
    theme: &Theme,
) -> Block<'static> {
    let title = theme.chrome(&session_title(details.selected_round, key, active, running));
    Block::default()
        .borders(Borders::ALL)
        .border_set(theme.borders())
        .border_style(if active { theme.dim() } else { theme.faint() })
        .title(title)
}

fn session_title(round: Option<u64>, key: &str, active: bool, running: bool) -> String {
    format!(
        " {}Session · {} · {} ",
        if active { "> " } else { "" },
        key.split(':').next().unwrap_or(key),
        session_round_label(round, running)
    )
}

fn session_round_label(round: Option<u64>, running: bool) -> String {
    match (round, running) {
        (Some(round), _) => format!("round {round}"),
        (None, true) => "LIVE".into(),
        (None, false) => "idle".into(),
    }
}

fn terminal_areas(area: Rect) -> (Rect, Rect) {
    let [inner, footer] = Layout::vertical([Constraint::Min(0), Constraint::Length(1)]).areas(area);
    let margin = Margin::new(u16::from(area.width >= 30) * 2, 0);
    (inner.inner(margin), footer)
}

fn absent_terminal(
    key: &str,
    error: Option<&str>,
    notice: Option<&str>,
    absent: Option<&str>,
    theme: &Theme,
) -> Paragraph<'static> {
    if let Some(error) = error {
        return Paragraph::new(theme.clean(error).to_string()).style(theme.warning());
    }
    if let Some(notice) = notice {
        return Paragraph::new(theme.clean(notice).to_string()).style(theme.text());
    }
    if key == CODE_CHECKS {
        let status = "no terminal: ended check agents are collected here · Ctrl+] return";
        return Paragraph::new(theme.chrome(status).to_string()).style(theme.dim());
    }
    Paragraph::new(format!(
        "{}{}",
        theme.clean(absent.unwrap_or("native session has not started")),
        theme.chrome(" · t terminal · T retry · i direction")
    ))
    .style(theme.dim())
}

fn terminal_footer(error: Option<&str>, notice: Option<&str>, theme: &Theme) -> Paragraph<'static> {
    let (text, style) = match (error, notice) {
        (Some(error), _) => (theme.clean(error).to_string(), theme.warning()),
        (None, Some(notice)) => (theme.clean(notice).to_string(), theme.text()),
        (None, None) => {
            let keys = "  t focus terminal    PgUp scrollback    Ctrl+] return";
            (theme.chrome(keys).to_string(), theme.dim())
        }
    };
    Paragraph::new(text).style(style)
}

fn native_status(
    details: &Details,
    snapshot: &super::super::native_view::Snapshot,
    screen: &crate::lean::terminal::Screen,
    active: bool,
) -> String {
    snapshot
        .error
        .as_deref()
        .or(screen.error.as_deref())
        .unwrap_or(if details.native_focus && active {
            "Ctrl+] preview"
        } else {
            "t native input · i message · T retry"
        })
        .to_owned()
}

fn draw_session_status(frame: &mut Frame, area: Rect, text: &str, theme: &Theme) {
    frame.render_widget(
        Paragraph::new(theme.clean(text)).style(theme.dim()),
        Rect::new(
            area.x,
            area.bottom().saturating_sub(1),
            area.width,
            1.min(area.height),
        ),
    );
}

fn composer_status(
    details: &Details,
    key: &str,
    composer: Option<&super::super::details::Composer>,
    active: bool,
    theme: &Theme,
) -> String {
    if let Some(status) = primary_composer_status(composer, active && details.editing, theme) {
        return status;
    }
    if let Some(error) = details
        .native
        .get(key)
        .and_then(|snapshot| snapshot.error.as_deref())
    {
        return error.to_owned();
    }
    if details.history_unavailable {
        return "No retained historical CLI snapshot; press L to open that earlier CLI session."
            .into();
    }
    if details.selected_round.is_some() {
        theme.chrome("Earlier round · L resume this session (read-only)")
    } else {
        theme.chrome("Attaching terminal… · T retry")
    }
}

fn primary_composer_status(
    composer: Option<&super::super::details::Composer>,
    editing: bool,
    theme: &Theme,
) -> Option<String> {
    let mode = composer.map_or_else(Default::default, |composer| composer.mode);
    if let Some(composer) = composer {
        if composer.sending {
            return Some("Sending...".into());
        }
        if let Some(error) = &composer.error {
            return Some(error.clone());
        }
    }
    if editing {
        return Some(theme.chrome(&format!(
            "Enter {} · Ctrl+T mode · Alt+Enter newline · Esc navigation",
            mode_label(mode)
        )));
    }
    composer?.delivery.clone()
}

/// What Enter does with the message in `mode`.
fn mode_label(mode: crate::lean::store::Delivery) -> &'static str {
    use crate::lean::store::Delivery;
    match mode {
        Delivery::Queue => "queue for next turn",
        Delivery::Steer => "steer the running turn",
        Delivery::Interrupt => "interrupt and steer",
    }
}

fn composer_mode_label(mode: crate::lean::store::Delivery) -> &'static str {
    use crate::lean::store::Delivery;
    match mode {
        Delivery::Queue => "Queue",
        Delivery::Steer => "Steer",
        Delivery::Interrupt => "Interrupt",
    }
}

#[cfg(test)]
mod delivery_tests {
    use super::*;
    use crate::lean::store::Delivery;

    #[test]
    fn terminal_preview_preserves_content_scroll_and_excludes_inline_composer() {
        use ratatui::{Terminal, backend::TestBackend};
        for theme in [Theme::new(true, false), Theme::new(false, true)] {
            let mut details = Details::new("orchestrator".into());
            let content = Rect::new(2, 2, 40, 8);
            details.text_area = content;
            details.scroll = 17;
            let area = Rect::new(0, 12, 60, 10);
            let mut terminal = Terminal::new(TestBackend::new(60, 24)).unwrap();
            terminal
                .draw(|frame| {
                    details.draw_workbench_terminal_for(
                        frame,
                        area,
                        "orchestrator",
                        Default::default(),
                        &theme,
                    );
                })
                .unwrap();
            assert_eq!(details.text_area, content);
            assert_eq!(details.scroll, 17);
            assert_eq!(details.native_areas[0], Rect::new(2, 12, 56, 9));
            let text = terminal
                .backend()
                .buffer()
                .content
                .iter()
                .map(|cell| cell.symbol())
                .collect::<String>();
            assert!(text.contains("native session has not started"));
            assert!(!text.contains("PTY"));
            assert_eq!(terminal.backend().buffer()[(2, 12)].symbol(), "n");
            assert!(!text.contains("To "));
            assert_eq!(terminal.backend().buffer()[(0, 12)].symbol(), " ");
        }
    }

    #[test]
    fn cleared_native_snapshot_has_an_empty_error_free_placeholder() {
        use ratatui::{Terminal, backend::TestBackend};
        let mut details = Details::new("orchestrator".into());
        details
            .native
            .insert("orchestrator".into(), Default::default());
        let area = Rect::new(0, 0, 60, 10);
        let mut terminal = Terminal::new(TestBackend::new(60, 10)).unwrap();
        terminal
            .draw(|frame| {
                details.draw_workbench_terminal_for(
                    frame,
                    area,
                    "orchestrator",
                    Default::default(),
                    &Theme::new(true, false),
                );
            })
            .unwrap();
        let text = terminal
            .backend()
            .buffer()
            .content
            .iter()
            .map(|cell| cell.symbol())
            .collect::<String>();
        assert!(text.contains("native session has not started"), "{text}");
        assert!(!text.contains("native terminal disconnected"), "{text}");
        assert!(!text.contains("To "), "{text}");
    }

    fn terminal_text(details: &mut Details, stand: TerminalStand<'_>) -> String {
        use ratatui::{Terminal, backend::TestBackend};
        let mut terminal = Terminal::new(TestBackend::new(60, 10)).unwrap();
        terminal
            .draw(|frame| {
                let theme = Theme::new(true, false);
                details.draw_workbench_terminal_for(
                    frame,
                    frame.area(),
                    "worker:t1",
                    stand,
                    &theme,
                );
            })
            .unwrap();
        let cells = &terminal.backend().buffer().content;
        cells.iter().map(|cell| cell.symbol()).collect()
    }

    #[test]
    fn an_empty_terminal_says_what_happens_or_why_nothing_shows() {
        let mut details = Details::new("worker:t1".into());
        let native = crate::lean::tui::native_view::Snapshot {
            absent: Some("this session has ended".into()),
            ..Default::default()
        };
        details.native.insert("worker:t1".into(), native);
        let ended = terminal_text(&mut details, Default::default());
        assert!(ended.contains("this session has ended"), "{ended}");
        let checking = terminal_text(
            &mut details,
            TerminalStand {
                notice: Some("antislop checks its result"),
                ..Default::default()
            },
        );
        assert!(
            checking.contains("antislop checks its result"),
            "{checking}"
        );
        assert!(!checking.contains("has ended"), "{checking}");

        // Without an identifier only a running agent can still show a session.
        let unreported = native_view::UNREPORTED;
        details.native.get_mut("worker:t1").unwrap().absent = Some(unreported.into());
        assert!(terminal_text(&mut details, Default::default()).contains(native_view::ENDED));
        let running = TerminalStand {
            running: true,
            ..Default::default()
        };
        assert!(terminal_text(&mut details, running).contains(unreported));
    }

    #[test]
    fn the_composer_says_how_enter_delivers_the_message() {
        let mut composer = super::super::super::details::Composer::default();
        let hint = |composer: &super::super::super::details::Composer| {
            primary_composer_status(Some(composer), true, &Theme::new(true, false)).unwrap()
        };
        assert!(hint(&composer).starts_with("Enter queue for next turn · Ctrl+T mode"));
        composer.mode = Delivery::Interrupt;
        assert!(hint(&composer).starts_with("Enter interrupt and steer"));
        assert_eq!(
            primary_composer_status(None, true, &Theme::new(true, false)).as_deref(),
            Some("Enter queue for next turn · Ctrl+T mode · Alt+Enter newline · Esc navigation")
        );
        composer.delivery = Some("steered into the running turn".into());
        assert_eq!(
            primary_composer_status(Some(&composer), false, &Theme::new(true, false)).as_deref(),
            Some("steered into the running turn")
        );
    }
}
