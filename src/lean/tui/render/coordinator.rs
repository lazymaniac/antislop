use super::super::input_owner::InputOwner;
use super::super::*;
use super::overlays::draw_over_review;
use super::review::draw_review;
use crate::lean::tui::input_owner::Mode;

const MODE_BADGE_WIDTH: u16 = 3;

pub(in crate::lean::tui) fn clear_of_mode_badge(area: Rect, screen: Rect) -> Rect {
    if area.bottom() < screen.bottom() {
        return area;
    }
    let limit = screen.right().saturating_sub(MODE_BADGE_WIDTH);
    Rect {
        width: area.width.min(limit.saturating_sub(area.x)),
        ..area
    }
}

impl App {
    pub fn draw(&mut self, frame: &mut Frame) {
        self.draw_with_theme(frame, &Theme::from_env());
    }

    pub(in crate::lean::tui) fn draw_with_theme(&mut self, frame: &mut Frame, theme: &Theme) {
        let theme = &theme.with_fine_pixels(self.fine_pixels);
        self.draw_surfaces(frame, theme);
        if frame.area().width >= view::MIN_TERM_WIDTH
            && frame.area().height >= view::MIN_TERM_HEIGHT
        {
            self.draw_confirm(frame, theme);
            self.paint_mode_badge(frame, theme);
        }
    }

    fn paint_mode_badge(&self, frame: &mut Frame, theme: &Theme) {
        let screen = frame.area();
        let label = match self.mode() {
            Mode::Navigation => "NAV",
            Mode::Text => "TXT",
            Mode::Pty => "PTY",
        };
        let area = Rect::new(
            screen.right() - MODE_BADGE_WIDTH,
            screen.bottom() - 1,
            MODE_BADGE_WIDTH,
            1,
        );
        frame.render_widget(Clear, area);
        frame.render_widget(
            Paragraph::new(label).style(
                theme
                    .accent()
                    .add_modifier(Modifier::BOLD | Modifier::REVERSED),
            ),
            area,
        );
    }

    fn draw_surfaces(&mut self, frame: &mut Frame, theme: &Theme) {
        self.composer_opener = None;
        self.now_click_targets.clear();
        self.inspector_hits.clear();
        self.inspector_area = Rect::default();
        self.inspector_messages.area = Rect::default();
        self.chrome_keys.clear();
        self.brand_actions.clear();
        self.workbench_tabs.clear();
        if let Some(list) = &mut self.attention_list {
            list.clear_hits();
        }
        if let Some(diff) = &mut self.diff {
            diff.clear_file_picker();
        }
        if let Some(picker) = &mut self.picker {
            picker.invalidate_drawn();
        }
        self.direction_actions = None;
        self.direction_area = Rect::default();
        self.direction_input_area = Rect::default();
        self.direction_choices.clear();
        self.completion_error_scroll.area = Rect::default();
        self.sync_interview();
        self.terminal_area = frame.area();
        self.graph_area = None;
        self.now_area = None;
        self.text_area = None;
        frame.render_widget(Block::default().style(theme.overlay()), frame.area());
        if draw_min_term_guard(frame, frame.area()) {
            self.text_selection = Default::default();
            return;
        }
        self.sync_native_views();
        self.sync_rigor_recommendation();
        if super::plan_history::draw_plan_history(self, frame, theme) {
            super::chrome::compact_attention_badge(frame, self, theme);
            super::overlays::draw_foreground(self, frame, theme);
            return;
        }
        // One queue head per frame: the footer's height, the dock's rows and the
        // keybar of every surface read the head this frame built, so a long CLI
        // summary costs one format per draw rather than one per surface that
        // asks. The header's waiting count reads the queue again, because it
        // also counts a dialog the dock cannot draw — but it counts, and never
        // formats a decision's text a second time.
        let head = super::direction::Head::docked(self);
        let head = head.as_ref();
        let config_project = self
            .projects
            .get(self.active_project)
            .map(|project| project.path.clone())
            .unwrap_or_else(|| std::path::PathBuf::from(&self.project));
        let held = self.is_held(InputOwner::Config);
        if let Some(editor) = self.config_editor.as_mut().filter(|e| e.visible) {
            self.text_selection = Default::default();
            editor.held = held;
            let shared = editor.draw_themed_for_project(frame, theme, Some(&config_project));
            // The editor covers every row it needs, so a queued decision shows
            // on the frame's last row, the one sign it waits while editing.
            if let Some(head) = head {
                let last = frame.area();
                super::direction::paint_head_line(
                    frame,
                    Rect::new(last.x, last.bottom().saturating_sub(1), last.width, 1),
                    head,
                    theme,
                );
            }
            super::chrome::settings_attention_badge(frame, self, shared, theme);
            super::overlays::draw_foreground(self, frame, theme);
            return;
        }
        // Settings take the keys ahead of the review screen, so they come first.
        if draw_review(self, frame, theme, head) {
            draw_over_review(self, frame, theme);
            return;
        }
        super::specialized_screens::draw_secondary_or_main(self, frame, theme, head);
        super::chrome::compact_attention_badge(frame, self, theme);
        super::overlays::draw_remaining(self, frame, theme, head);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lean::tui::{
        Editor, InputBuffer, input_owner::InputKind, input_owner::InputOwner, palette::Help,
    };
    use ratatui::{Terminal, backend::TestBackend};

    #[test]
    fn workbench_conversation_appends_separate_message_cards() {
        for target in ["conversation", "worker:t1"] {
            for theme in [Theme::new(true, false), Theme::new(false, true)] {
                let mut app = App::test_app();
                app.view.idle = true;
                app.open_details(target.into());
                app.workbench_select_tab(WorkbenchTab::Conversation);
                let mut terminal = Terminal::new(TestBackend::new(120, 27)).unwrap();
                for (id, sender, text) in [
                    ("one", "You", "First message\nIts second line"),
                    ("two", "planner", "Second message"),
                ] {
                    app.view.cards.push(TranscriptCard::Message(MessageEntry {
                        id: id.into(),
                        sent_at: None,
                        sender: sender.into(),
                        target: "worker:t1".into(),
                        text: text.into(),
                        state: "sent".into(),
                        kind: "agent".into(),
                    }));
                    terminal
                        .draw(|frame| app.draw_with_theme(frame, &theme))
                        .unwrap();
                }

                let area = app.text_area.unwrap();
                let buffer = terminal.backend().buffer();
                let find_row = |text: &str| {
                    (area.y..area.bottom())
                        .find(|&y| {
                            (area.x..area.right())
                                .map(|x| buffer[(x, y)].symbol())
                                .collect::<String>()
                                .contains(text)
                        })
                        .unwrap_or_else(|| panic!("missing {text:?} for {target}"))
                };
                let first = find_row("First message");
                let second = find_row("Second message");
                assert_eq!(find_row("Its second line"), first + 1);
                assert_eq!(find_row("You "), first - 1);
                assert_eq!(find_row("planner "), second - 1);
                assert_eq!(second, first + 4);
                let gap = first + 2;
                assert!((area.x..area.right()).all(|x| {
                    let cell = &buffer[(x, gap)];
                    cell.symbol() == " " && cell.bg == theme.overlay().bg.unwrap_or(Color::Reset)
                }));
                for y in [first - 1, second - 1] {
                    let cell = &buffer[(area.right() - 1, y)];
                    assert_eq!(cell.bg, theme.card_header().bg.unwrap_or(Color::Reset));
                    assert_eq!(cell.modifier.contains(Modifier::REVERSED), !theme.color);
                }
            }
        }
    }

    #[test]
    fn session_conversation_uses_only_the_direction_dock_for_input_and_decisions() {
        let mut app = App::test_app();
        app.open_details("conversation".into());
        app.workbench_select_tab(WorkbenchTab::Conversation);
        app.key(event::KeyEvent::new(
            KeyCode::Char('k'),
            KeyModifiers::CONTROL,
        ));
        app.input = InputBuffer::with_text("Retained draft 👩‍💻é");
        app.navigation.focus = NavigationFocus::Composer;
        app.view.idle = false;
        app.view.activity = Some("Orchestrator is working".into());
        app.view.apply(
            &serde_json::json!({"seq":1, "kind":"user_decision_requested", "payload":{
            "id":"scope", "question":"Which scope?", "context":"Choose the scope.",
            "options":[{"label":"Small"},{"label":"Full"}]}}),
        );
        let theme = Theme::new(true, false);
        let mut terminal = Terminal::new(TestBackend::new(140, 40)).unwrap();
        terminal
            .draw(|frame| app.draw_with_theme(frame, &theme))
            .unwrap();
        let buffer = terminal.backend().buffer();
        let screen: String = buffer.content().iter().map(|cell| cell.symbol()).collect();
        assert_eq!(screen.matches("Retained draft").count(), 1);
        assert!(!screen.contains("Answer scope question"));
        assert!(!screen.contains("Attachments · drop or paste image"));
        assert!(!app.direction_choices.is_empty());
        assert!(
            app.direction_input_area
                .contains(terminal.get_cursor_position().unwrap())
        );
        let (_, content) = workbench::tab_strip_and_body(app.workbench_areas);
        assert_eq!(app.text_area.unwrap().bottom(), content.bottom() - 1);
        app.key(event::KeyEvent::new(KeyCode::Char('!'), KeyModifiers::NONE));
        assert_eq!(app.input.text, "Retained draft 👩‍💻é!");
    }

    #[test]
    fn retry_key_targets_the_visible_agent_before_graph_and_audit() {
        for diff in [false, true] {
            for audit_retryable in [false, true] {
                let mut app = App::test_app();
                app.view.plan = Some("p1".into());
                app.view.tasks = vec![view::TaskRow {
                    id: "t1".into(),
                    status: if audit_retryable {
                        "approved"
                    } else {
                        "working"
                    }
                    .into(),
                    ..Default::default()
                }];
                if audit_retryable {
                    app.view.audit_error = Some("audit interrupted".into());
                }
                assert_eq!(app.view.audit_retryable(), audit_retryable);
                app.selected = ORCHESTRATOR.into();
                app.input = InputBuffer::with_text("draft 👩‍💻 é");
                if diff {
                    app.open_diff("worker:t1");
                } else {
                    app.open_details("worker:t1".into());
                }
                let mut terminal = Terminal::new(TestBackend::new(120, 40)).unwrap();
                terminal.draw(|frame| app.draw(frame)).unwrap();
                assert_eq!(app.selected, "worker:t1");
                app.selected = ORCHESTRATOR.into();
                app.key(event::KeyEvent::new(
                    KeyCode::Char('u'),
                    event::KeyModifiers::NONE,
                ));
                let unblock = app.unblock.take();
                let notice = app.notice.take();
                if audit_retryable {
                    assert!(unblock.is_none(), "approved task has no recovery action");
                    assert_eq!(
                        notice.as_deref(),
                        Some("✗ no step is stopped; nothing to unblock")
                    );
                } else {
                    assert_eq!(unblock.as_ref().unwrap().task, "t1");
                }
                // Compare with the existing explicit Details action on the same target.
                app.diff = None;
                app.key(event::KeyEvent::new(
                    KeyCode::Char('u'),
                    event::KeyModifiers::NONE,
                ));
                assert_eq!(app.unblock, unblock);
                assert_eq!(app.notice, notice);
                assert_eq!(app.input.text, "draft 👩‍💻 é");
            }
        }
    }

    #[test]
    fn workbench_navigation_keeps_agent_and_comment_editor_text() {
        let mut app = App::test_app();
        app.input = InputBuffer::with_text("chat draft");
        app.open_details("worker:t1".into());
        let initial_tab = app.navigation.presentation().tab;
        app.details.as_mut().unwrap().editing = true;
        for character in "pz,.".chars() {
            app.key(event::KeyEvent::new(
                KeyCode::Char(character),
                event::KeyModifiers::NONE,
            ));
        }
        let details = app.details.as_ref().unwrap();
        let draft_key = details.composer_key();
        assert_eq!(details.drafts.borrow()[&draft_key].input.text, "pz,.");
        assert_eq!(details.selected_round, None);
        assert_eq!(app.navigation.presentation().tab, initial_tab);
        assert!(!app.navigation.presentation().zoomed);
        assert!(!app.navigation.presentation().pinned);

        app.details.as_mut().unwrap().editing = false;
        app.editor = Some(Editor {
            diff_anchor: None,
            target: "worker:t1".into(),
            input: InputBuffer::with_text(""),
        });
        for character in "pz,.".chars() {
            app.key(event::KeyEvent::new(
                KeyCode::Char(character),
                event::KeyModifiers::NONE,
            ));
        }
        assert_eq!(app.editor.as_ref().unwrap().input.text, "pz,.");
        assert_eq!(
            app.details.as_ref().unwrap().drafts.borrow()[&draft_key]
                .input
                .text,
            "pz,."
        );
        assert_eq!(app.input.text, "chat draft");
    }

    #[test]
    fn global_project_shortcut_reaches_workbench_diff_but_respects_editors() {
        let mut app = App::test_app();
        app.input = InputBuffer::with_text("chat draft");
        app.open_diff("worker:t1");
        let project_key = event::KeyEvent::new(KeyCode::Char('O'), event::KeyModifiers::NONE);
        app.key(project_key);
        assert_eq!(app.picker.as_ref().unwrap().kind, Kind::Projects);
        app.key(event::KeyEvent::new(
            KeyCode::Esc,
            event::KeyModifiers::NONE,
        ));
        assert!(app.diff.is_some());
        assert_eq!(app.navigation.presentation().tab, WorkbenchTab::Diff);
        assert_eq!(app.input.text, "chat draft");
        app.diff = None;
        app.details.as_mut().unwrap().editing = true;
        app.key(project_key);
        assert!(app.picker.is_none());
        assert!(app.details.as_ref().unwrap().editing);
        assert_eq!(app.input.text, "chat draft");

        app.details.as_mut().unwrap().editing = false;
        app.navigation
            .update_presentation(|presentation| presentation.tab = WorkbenchTab::Conversation);
        app.details
            .as_mut()
            .unwrap()
            .prepare_workbench_details(None, WorkbenchTab::Conversation);
        app.key(event::KeyEvent::new(
            KeyCode::Char('1'),
            event::KeyModifiers::NONE,
        ));
        assert_eq!(
            app.details.as_ref().unwrap().content_tab(),
            Some(WorkbenchTab::Summary)
        );
        assert_eq!(app.navigation.presentation().tab, WorkbenchTab::Summary);
        app.key(event::KeyEvent::new(
            KeyCode::Right,
            event::KeyModifiers::SHIFT,
        ));
        assert_eq!(app.navigation.presentation().tab, WorkbenchTab::Pty);
        assert_eq!(app.details.as_ref().unwrap().tab, 0);
        app.key(event::KeyEvent::new(
            KeyCode::Right,
            event::KeyModifiers::SHIFT,
        ));
        assert_eq!(
            app.navigation.presentation().tab,
            WorkbenchTab::Conversation
        );
        assert_eq!(
            app.details.as_ref().unwrap().content_tab(),
            Some(WorkbenchTab::Conversation)
        );
    }

    #[test]
    fn task_diff_uses_workbench_and_keeps_the_chat_draft() {
        let mut app = App::test_app();
        app.view.tasks = vec![view::TaskRow {
            id: "t1".into(),
            ..Default::default()
        }];
        app.input = InputBuffer::with_text("draft 👩‍💻 é");
        assert_eq!(app.navigation.screen, Screen::Graph);
        app.open_diff("worker:t1");
        assert_eq!(app.navigation.screen, Screen::Workbench);
        assert_eq!(
            app.navigation.target,
            WorkbenchTarget::Agent("worker:t1".into())
        );
        assert_eq!(app.navigation.presentation().tab, WorkbenchTab::Diff);
        assert_eq!(app.details.as_ref().unwrap().key, "worker:t1");
        assert_eq!(app.diff.as_ref().unwrap().task, "t1");
        let mut terminal = Terminal::new(TestBackend::new(120, 40)).unwrap();
        terminal.draw(|frame| app.draw(frame)).unwrap();
        assert!(app.workbench_areas.content.width > 0);
        assert!(app.workbench_areas.terminal.is_empty());
        assert!(app.graph_area.is_none());
        assert_eq!(app.input.text, "draft 👩‍💻 é");
        app.key(event::KeyEvent::new(
            KeyCode::Esc,
            event::KeyModifiers::NONE,
        ));
        assert!(app.diff.is_none());
        assert!(app.details.is_some());
        assert_eq!(app.navigation.presentation().tab, WorkbenchTab::Summary);
        assert_eq!(app.input.text, "draft 👩‍💻 é");

        app.details.as_mut().unwrap().selected_round = Some(1);
        app.key(event::KeyEvent::new(
            KeyCode::Esc,
            event::KeyModifiers::NONE,
        ));
        app.selected = "worker:t1".into();
        app.key(event::KeyEvent::new(
            KeyCode::Char('v'),
            event::KeyModifiers::NONE,
        ));
        assert_eq!(app.navigation.screen, Screen::Workbench);
        assert_eq!(app.details.as_ref().unwrap().selected_round, Some(1));
        assert!(app.historical_diff_selected());
        assert_eq!(app.input.text, "draft 👩‍💻 é");
    }

    #[test]
    fn draw_keeps_graph_viewport_in_sync_and_guards_small_terminals() {
        let mut app = App::test_app();
        for (width, height) in [
            (140, 30),
            (120, 24),
            (119, 24),
            (100, 24),
            (99, 24),
            (85, 24),
            (84, 24),
            (12, 5),
        ] {
            for focus in [Focus::Chat, Focus::Graph] {
                app.set_focus(focus);
                let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
                let theme = Theme::new(true, false);
                terminal
                    .draw(|frame| app.draw_with_theme(frame, &theme))
                    .unwrap();
                assert_eq!(app.terminal_area, Rect::new(0, 0, width, height));
                let graph_area = app.graph_area.expect("Canvas always renders");
                assert_eq!(
                    app.graph_viewport,
                    Some((graph_area.width, graph_area.height))
                );
                let reserved = match width {
                    120.. => 2 + 3 + 41,
                    100..=119 => 2,
                    40..=99 => 1,
                    _ => 0,
                };
                assert_eq!(graph_area.right(), width - reserved);
            }
        }

        app.now_click_targets
            .push(Some(("stale-agent".into(), true)));
        let mut tiny = Terminal::new(TestBackend::new(11, 4)).unwrap();
        tiny.draw(|frame| app.draw(frame)).unwrap();
        assert!(app.graph_area.is_none());
        assert!(app.text_area.is_none());
        assert!(app.now_click_targets.is_empty());
        let rendered = (0..4)
            .map(|row| {
                (0..11)
                    .map(|column| tiny.backend().buffer()[(column, row)].symbol())
                    .collect::<String>()
            })
            .collect::<Vec<_>>()
            .join(" ");
        let rendered = rendered.split_whitespace().collect::<Vec<_>>().join(" ");
        assert!(rendered.contains("Terminal too small"));
    }

    #[test]
    fn scope_decision_waits_for_resize_below_minimum_terminal_size() {
        let mut app = App::test_app();
        app.view.workflow_phase = Some("interview".into());
        app.view.user_decision = true;
        app.view.scope_confirmation_summary = Some("FULL-SCOPE-CONTENT".into());
        let question = serde_json::from_value(serde_json::json!({
            "id":"scope-confirmation",
            "context":"Confirm scope.",
            "question":"Proceed?",
            "options":["Confirm scope", "Request changes"]
        }))
        .unwrap();
        app.view.interview_question = Some((42, question));

        let mut terminal = Terminal::new(TestBackend::new(11, 4)).unwrap();
        terminal.draw(|frame| app.draw(frame)).unwrap();
        let text = terminal
            .backend()
            .buffer()
            .content
            .iter()
            .map(|cell| cell.symbol())
            .collect::<String>()
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ");
        assert!(text.contains("Terminal too small"));
        assert!(!text.contains("FULL-SCOPE-CONTENT"));
        assert!(!text.contains("Confirm scope"));
    }

    #[test]
    fn short_multiline_editor_preserves_overlay_precedence() {
        let mut app = App::test_app();
        app.editor = Some(Editor {
            diff_anchor: None,
            target: "plan:p1".into(),
            input: InputBuffer::with_text("\n\n\n\n"),
        });
        app.help = Some(Help::Comment);
        let mut terminal = Terminal::new(TestBackend::new(20, 7)).unwrap();

        terminal.draw(|frame| app.draw(frame)).unwrap();

        let rendered = (0..7)
            .map(|row| {
                (0..20)
                    .map(|column| terminal.backend().buffer()[(column, row)].symbol())
                    .collect::<String>()
            })
            .collect::<String>();
        assert!(!rendered.contains("Enter, Ctrl+S"));
    }

    /// The row the dock painted for one head option, so a test clicks where the
    /// user sees rather than recomputing the dock's layout.
    fn find_choice(app: &App, action: super::super::direction::Action) -> Rect {
        app.direction_choices
            .iter()
            .find(|(_, painted)| *painted == action)
            .unwrap_or_else(|| panic!("the dock painted no row for {action:?}"))
            .0
    }

    #[test]
    fn direction_edits_in_place_and_questions_preserve_the_background_draft() {
        for (width, height) in [(80, 24), (160, 50)] {
            let mut app = App::test_app();
            app.input = InputBuffer::with_text("direction draft 👩‍💻é");
            app.key(event::KeyEvent::new(KeyCode::Char('i'), KeyModifiers::NONE));
            let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
            terminal.draw(|frame| app.draw(frame)).unwrap();
            assert!(app.direction_input_area.y >= height - 8);
            assert!(
                app.direction_input_area
                    .contains(terminal.get_cursor_position().unwrap())
            );
            let input_bottom = app.direction_area.bottom();
            assert!(
                app.chrome_keys
                    .iter()
                    .any(|(rect, code, _)| rect.y == input_bottom && *code == KeyCode::Enter)
            );
            assert!(app.graph_area.unwrap().bottom() <= app.direction_area.y);
            if width == 160 {
                assert!(
                    app.chrome_keys
                        .iter()
                        .all(|(_, code, _)| *code != KeyCode::Char('?'))
                );
                let send = app.direction_actions.unwrap().0;
                app.show_help(Help::Chat);
                assert!(app.help.is_some());
                app.mouse(event::MouseEvent {
                    kind: event::MouseEventKind::Down(event::MouseButton::Left),
                    column: send.x,
                    row: send.y,
                    modifiers: KeyModifiers::NONE,
                });
                assert!(
                    !app.sending,
                    "a covering dialog isolates the dock's Send action"
                );
                app.key(event::KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
            }
            app.view.apply(
                &serde_json::json!({"seq":1, "kind":"user_decision_requested", "payload":{
                "id":"scope", "question":"Which scope?", "context":"Choose the scope to implement.",
                "options":[{"label":"Small"},{"label":"Full"}]}}),
            );
            terminal.draw(|frame| app.draw(frame)).unwrap();
            assert_eq!(app.navigation.focus, NavigationFocus::Composer);
            assert!(
                !app.interview_visible(),
                "incoming questions do not steal focus"
            );
            // The dock highlights the first option, so a row for any other
            // option only raises it: no surface opens and nothing is asked.
            let raise_own = find_choice(&app, super::super::direction::Action::Highlight(2));
            app.mouse(event::MouseEvent {
                kind: event::MouseEventKind::Down(event::MouseButton::Left),
                column: raise_own.x,
                row: raise_own.y,
                modifiers: KeyModifiers::NONE,
            });
            assert!(
                !app.interview_visible(),
                "a first click raises an option, it does not open the answer surface"
            );
            terminal.draw(|frame| app.draw(frame)).unwrap();
            // The raised option now carries the confirm, and confirming the
            // own-answer option opens the surface for a typed reply.
            let own = find_choice(&app, super::super::direction::Action::Answer(2));
            app.mouse(event::MouseEvent {
                kind: event::MouseEventKind::Down(event::MouseButton::Left),
                column: own.x,
                row: own.y,
                modifiers: KeyModifiers::NONE,
            });
            assert!(app.interview_visible());
            app.paste("custom answer 👩\u{200d}💻e\u{301}");
            terminal.draw(|frame| app.draw(frame)).unwrap();
            assert!(
                app.direction_input_area
                    .contains(terminal.get_cursor_position().unwrap())
            );
            // The open form scrolled to the option it highlights, so bring the
            // first option back into view the way the user would.
            let review = find_choice(&app, super::super::direction::Action::Review);
            app.mouse(event::MouseEvent {
                kind: event::MouseEventKind::ScrollUp,
                column: review.x + 1,
                row: review.y + 1,
                modifiers: KeyModifiers::NONE,
            });
            terminal.draw(|frame| app.draw(frame)).unwrap();
            let raise_first = find_choice(&app, super::super::direction::Action::Highlight(0));
            app.mouse(event::MouseEvent {
                kind: event::MouseEventKind::Down(event::MouseButton::Left),
                column: raise_first.x,
                row: raise_first.y,
                modifiers: KeyModifiers::NONE,
            });
            let active = app.active_conversation_key();
            assert!(
                !app.interview_forms[&active].sending,
                "a first click on an option never posts"
            );
            terminal.draw(|frame| app.draw(frame)).unwrap();
            let first = find_choice(&app, super::super::direction::Action::Answer(0));
            app.mouse(event::MouseEvent {
                kind: event::MouseEventKind::Down(event::MouseButton::Left),
                column: first.x,
                row: first.y,
                modifiers: KeyModifiers::NONE,
            });
            assert_eq!(app.interview_forms[&active].selected, 0);
            assert!(
                app.interview_forms[&active].sending,
                "the second click on the highlighted option posts its answer"
            );
            app.key(event::KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
            assert!(!app.interview_visible());
            assert_eq!(app.input.text, "direction draft 👩‍💻é");
            assert_eq!(app.interview_forms[&active].input.text, "custom answer 👩‍💻é");
            // Leaving the answer surface leaves the draft it was given, and the
            // keys go back to the composer, not to a surface over it.
            assert_eq!(app.input_owner(InputKind::Key), InputOwner::Composer);
        }
    }

    #[test]
    fn session_header_shows_project_branch_status_and_total_time_without_collisions() {
        for width in [40, 80, 160] {
            for ascii in [false, true] {
                let theme = Theme::new(true, ascii);
                let mut app = App::test_app();
                app.view.idle = true;
                app.projects.push(workspace::ProjectConn {
                    path: "test".into(),
                    name: "test".into(),
                    client: app.client.clone(),
                    branch: Some("main".into()),
                    conversations: Vec::new(),
                });
                for (seq, kind, timestamp) in
                    [(1, "turn_started", 1_000), (2, "turn_finished", 61_000)]
                {
                    app.view.apply(&serde_json::json!({"seq":seq, "kind":kind, "turn_id":"header-turn", "created_ms":timestamp,
                        "payload":{"role":"orchestrator", "status":"done"}}));
                }
                let mut terminal = Terminal::new(TestBackend::new(width, 40)).unwrap();
                terminal
                    .draw(|frame| app.draw_with_theme(frame, &theme))
                    .unwrap();
                let row = |terminal: &Terminal<TestBackend>| {
                    (0..width)
                        .map(|x| terminal.backend().buffer()[(x, 1)].symbol())
                        .collect::<String>()
                };
                assert!(row(&terminal).contains("> antislop  test  main"));
                assert!(row(&terminal).contains("ready"));
                assert!(row(&terminal).contains("01:00"));
                app.view.session_branch = Some(format!("feat/👩‍💻é{}", "-long".repeat(80)));
                app.view.paused = true;
                app.navigation.screen = Screen::Workbench;
                app.details = Some(Details::new("conversation".into()));
                terminal
                    .draw(|frame| app.draw_with_theme(frame, &theme))
                    .unwrap();
                let header = row(&terminal);
                assert!(header.contains("> antislop  test  fe"), "{width}: {header}");
                if width >= 80 {
                    assert!(header.contains("feat/👩‍💻"), "{width}: {header}");
                    assert!(header.contains("é"), "{width}: {header}");
                }
                assert!(header.contains("paused"), "{header}");
                assert!(header.contains("01:00"), "{header}");
                assert!(!header.contains("Canvas") && !header.contains("/ session"));

                app.projects[0].name = format!("👩‍💻é{}", "-project".repeat(80));
                terminal
                    .draw(|frame| app.draw_with_theme(frame, &theme))
                    .unwrap();
                let header = row(&terminal);
                assert!(header.contains("> antislop  👩‍💻"), "{width}: {header}");
                assert!(header.contains("é"), "{width}: {header}");
                assert!(header.contains("fe"), "{width}: {header}");
                assert!(header.contains("paused") && header.contains("01:00"));
            }
        }
    }

    #[test]
    fn header_links_open_pickers_and_current_session_stays_underlined() {
        let mut app = App::test_app();
        app.conversation = "active".into();
        app.view.team = Some(crate::lean::tasks::Team::SmallChange);
        app.projects.push(workspace::ProjectConn {
            path: "test".into(),
            name: "Project 👩‍💻é".into(),
            client: app.client.clone(),
            branch: Some("main".into()),
            conversations: vec![
                serde_json::json!({"id":"other", "goal":"Other session"}),
                serde_json::json!({"id":"active", "goal":"Active session 👩‍💻é"}),
            ],
        });
        app.input = InputBuffer::with_text("unsent draft");
        let theme = Theme::new(false, false);
        let mut terminal = Terminal::new(TestBackend::new(120, 40)).unwrap();
        for (command, kind, label) in [
            (Command::Projects, Kind::Projects, "Project 👩‍💻é"),
            (Command::OpenRigorPicker, Kind::Rigor, "small-change"),
            (
                Command::SwitchConversation,
                Kind::Conversations,
                "Active session 👩‍💻é",
            ),
        ] {
            terminal
                .draw(|frame| app.draw_with_theme(frame, &theme))
                .unwrap();
            let hit = app
                .brand_actions
                .iter()
                .find(|(_, action)| *action == command)
                .unwrap()
                .0;
            let displayed = (hit.x..hit.right())
                .map(|x| terminal.backend().buffer()[(x, hit.y)].symbol())
                .collect::<String>();
            assert_eq!(displayed.replace("👩‍💻 ", "👩‍💻"), label);
            app.mouse(event::MouseEvent {
                kind: event::MouseEventKind::Down(event::MouseButton::Left),
                column: hit.x,
                row: hit.y,
                modifiers: KeyModifiers::NONE,
            });
            assert_eq!(app.picker.as_ref().unwrap().kind, kind);
            if kind == Kind::Conversations {
                assert_eq!(app.picker.as_ref().unwrap().selected, 1);
                app.key(event::KeyEvent::new(KeyCode::Up, KeyModifiers::NONE));
                terminal
                    .draw(|frame| app.draw_with_theme(frame, &theme))
                    .unwrap();
                let buffer = terminal.backend().buffer();
                assert!(buffer.content.iter().any(
                    |cell| cell.symbol() == "(" && cell.modifier.contains(Modifier::UNDERLINED)
                ));
            }
            app.key(event::KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
            assert_eq!(app.input.text, "unsent draft");
        }
    }

    #[test]
    fn approved_reference_spacing_and_surfaces_at_160_by_50() {
        let theme = Theme::new(true, false);
        let mut app = App::test_app();
        let mut terminal = Terminal::new(TestBackend::new(160, 50)).unwrap();
        terminal
            .draw(|frame| app.draw_with_theme(frame, &theme))
            .unwrap();
        let buffer = terminal.backend().buffer();
        assert_eq!(buffer[(2, 1)].symbol(), ">");
        assert_eq!(buffer[(2, 1)].fg, crate::lean::tui::theme::ayu::CYAN);
        assert_eq!(buffer[(117, 3)].bg, crate::lean::tui::theme::ayu::PANEL);
        assert_eq!(buffer[(116, 3)].bg, crate::lean::tui::theme::ayu::BG);
        assert_eq!(buffer[(2, 45)].bg, crate::lean::tui::theme::ayu::RAISED);
        assert_eq!(buffer[(2, 46)].bg, crate::lean::tui::theme::ayu::RAISED);
        assert_eq!(buffer[(2, 47)].bg, crate::lean::tui::theme::ayu::RAISED);
        assert_eq!(buffer[(4, 46)].symbol(), ":");
        assert_eq!(buffer[(2, 48)].symbol(), ":");
        assert!(app.composer_opener.is_some_and(|rect| rect.height == 3));
        app.view.tasks.push(view::TaskRow {
            id: "t1".into(),
            title: "Create PR".into(),
            change_kind: crate::lean::tasks::ChangeKind::Code,
            ..Default::default()
        });
        app.open_details("worker:t1".into());
        app.workbench_select_tab(WorkbenchTab::Summary);
        terminal
            .draw(|frame| app.draw_with_theme(frame, &theme))
            .unwrap();
        let areas = app.workbench_areas;
        assert_eq!(areas.header.height, 2);
        let buffer = terminal.backend().buffer();
        assert!(
            (areas.header.x..areas.header.right())
                .all(|x| buffer[(x, areas.header.bottom() - 1)].symbol() == " ")
        );
        assert_eq!(areas.content.y, areas.header.bottom());
        assert_eq!(areas.list.width, 30);
        assert_eq!(areas.content.x, 35);
        assert!(areas.terminal.is_empty());
        let buffer = terminal.backend().buffer();
        assert_eq!(
            buffer[(areas.content.x, areas.content.y)].bg,
            crate::lean::tui::theme::ayu::WORKBENCH_TAB_BAR
        );
        assert_eq!(
            buffer[(areas.content.x, areas.content.y + 2)].bg,
            crate::lean::tui::theme::ayu::WORKBENCH_TAB_BAR
        );
        assert_eq!(
            buffer[(areas.content.x, areas.content.y + 3)].bg,
            crate::lean::tui::theme::ayu::PANEL
        );
        assert_eq!(
            buffer[(areas.content.x - 1, areas.content.y)].bg,
            crate::lean::tui::theme::ayu::BG
        );
        app.workbench_select_tab(WorkbenchTab::Pty);
        terminal
            .draw(|frame| app.draw_with_theme(frame, &theme))
            .unwrap();
        let areas = app.workbench_areas;
        let buffer = terminal.backend().buffer();
        assert_eq!(
            buffer[(areas.terminal.x, areas.terminal.y)].bg,
            crate::lean::tui::theme::ayu::TERMINAL
        );
        assert_eq!(
            buffer[(areas.terminal.x, areas.terminal.y + 3)].bg,
            crate::lean::tui::theme::ayu::TERMINAL
        );
    }
}
