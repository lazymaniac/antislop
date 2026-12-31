use super::super::*;
use ratatui::layout::Margin;

/// What the terminal of an earlier round shows until the user opens it.
pub(super) const ENDED_ROUND: &str = "This round has ended · t opens its session again";

/// What stands in for an agent's terminal while the runtime checks its result.
#[derive(Clone, Copy, Default)]
pub(super) struct TerminalStand<'a> {
    pub notice: Option<&'a str>,
    pub check_log: Option<&'a std::path::Path>,
    /// The agent's turn runs, so a session may still appear.
    pub running: bool,
    /// The agent that gets every key now.
    pub typing_to: Option<&'a str>,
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
            typing_to,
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
            let status = absent_terminal(error, notice, absent, theme);
            frame.render_widget(status.wrap(ratatui::widgets::Wrap { trim: true }), inner);
        }
        let error = error.filter(|_| rendered || inner.is_empty());
        let notice = notice.filter(|_| rendered);
        frame.render_widget(terminal_footer(error, notice, typing_to, theme), footer);
        if typing_to.is_some() && inner.x > area.x {
            let bar = vec![Line::raw(theme.glyphs().bar); usize::from(inner.height)];
            frame.render_widget(
                Paragraph::new(bar).style(theme.accent()),
                Rect::new(area.x, inner.y, 1, inner.height),
            );
        }
        self.text_area = content_area;
        self.scroll = content_scroll;
        self.native_areas[1] = Rect::default();
    }

    fn terminal_error(&self, key: &str) -> Option<&str> {
        let snapshot = self.native.get(key)?;
        let screen_error = || snapshot.screen.as_ref()?.error.as_deref();
        snapshot.error.as_deref().or_else(screen_error)
    }

    /// Why the panel shows no terminal.
    fn missing_terminal(&self, key: &str) -> String {
        if let Some(error) = self
            .native
            .get(key)
            .and_then(|snapshot| snapshot.error.as_deref())
        {
            return error.to_owned();
        }
        if self.selected_round.is_some() {
            ENDED_ROUND.into()
        } else {
            "Attaching terminal… · t tries again".into()
        }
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
        if active {
            self.text_area = inner;
            self.scroll = 0;
        }
        let status = theme.clean(&self.missing_terminal(key));
        frame.render_widget(
            Paragraph::new(status)
                .style(theme.dim())
                .wrap(ratatui::widgets::Wrap { trim: true }),
            inner,
        );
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
    Paragraph::new(format!(
        "{}{}",
        theme.clean(absent.unwrap_or("native session has not started")),
        theme.chrome(" · t tries again")
    ))
    .style(theme.dim())
}

fn terminal_footer(
    error: Option<&str>,
    notice: Option<&str>,
    typing_to: Option<&str>,
    theme: &Theme,
) -> Paragraph<'static> {
    let (text, style) = match (error, notice, typing_to) {
        (Some(error), ..) => (theme.clean(error).to_string(), theme.warning()),
        (None, Some(notice), _) => (theme.clean(notice).to_string(), theme.text()),
        (None, None, Some(agent)) => {
            let agent = theme.clean(agent);
            let keys = format!("  Typing to {agent} · Ctrl+] return · Esc can stop the agent");
            (
                theme.chrome(&keys).to_string(),
                theme
                    .accent()
                    .add_modifier(Modifier::BOLD | Modifier::REVERSED),
            )
        }
        (None, None, None) => {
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
            "t native input"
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

#[cfg(test)]
mod delivery_tests {
    use super::*;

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
            let text = crate::lean::tui::tests::terminal_text(&terminal);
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
        let text = crate::lean::tui::tests::terminal_text(&terminal);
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
}
