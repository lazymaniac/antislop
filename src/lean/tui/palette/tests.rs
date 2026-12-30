use super::catalog::COMMANDS;

use super::*;

fn buffer_row(buffer: &ratatui::buffer::Buffer, y: u16) -> String {
    (0..buffer.area.width)
        .map(|x| buffer[(x, y)].symbol())
        .collect()
}

fn buffer_rows(buffer: &ratatui::buffer::Buffer) -> Vec<String> {
    (0..buffer.area.height)
        .map(|y| buffer_row(buffer, y))
        .collect()
}

#[test]
fn typing_narrows_commands_by_every_word() {
    let view = View::default();
    let mut picker = Picker::new(Kind::Commands);
    picker.query = "approvals orchestrator".into();
    let items = picker.items(&view);
    assert_eq!(items.len(), 1);
    assert_eq!(items[0].1, Action::Run(Command::ApprovalsAutonomous));
}

#[test]
fn command_palette_keeps_only_actions_without_a_direct_route() {
    let view = View::default();
    let picker = Picker::new(Kind::Commands);
    let items = picker.items(&view);
    let actions: Vec<_> = items.into_iter().map(|(_, action)| action).collect();

    assert_eq!(
        actions,
        [
            Action::Run(Command::ApprovalsSupervised),
            Action::Run(Command::ApprovalsAutonomous),
            Action::Run(Command::ApprovalsAutomatic),
            Action::Run(Command::ConversationDetails),
            Action::Run(Command::CodeReview),
            Action::Run(Command::SecurityReview),
            Action::Run(Command::TakeControl),
            Action::Run(Command::Projects),
            Action::Run(Command::SwitchConversation),
            Action::Run(Command::NewConversation),
            Action::Run(Command::ToggleOfficeView),
            Action::Run(Command::ToggleFinePixels),
            Action::Run(Command::WhileAway),
            Action::Run(Command::ToggleNotifications),
            Action::Run(Command::Attention),
        ]
    );
    assert_eq!(COMMANDS.len(), 15);
    assert!(
        Help::Chat
            .lines_for_width(100)
            .iter()
            .any(|line| line.starts_with("w ") && line.contains("Workbench"))
    );
    // The help names both send chords beside plain Enter: Ctrl+Enter, and
    // the one a terminal without enhanced keyboard reporting can still tell
    // from Enter.
    for chord in ["Ctrl+Enter", "Ctrl+S"] {
        assert!(
            Help::Chat
                .lines_for_width(100)
                .iter()
                .any(|line| line.starts_with(chord) && line.contains("send")),
            "chat help named no {chord} send"
        );
    }
    assert!(
        Help::Graph
            .lines_for_width(100)
            .iter()
            .any(|line| line.starts_with("w ") && line.contains("Workbench"))
    );
}

#[test]
fn small_change_picker_labels_share_the_options_summary() {
    let view = View::default();
    let expected = "planner alone; options when enabled; static analysis + tests";

    let mut commands = Picker::new(Kind::Commands);
    commands.query = "small-change".into();
    assert_eq!(
        commands.items(&view)[0].0,
        format!("Rigor: small-change · {expected}")
    );

    let rigor = Picker::new(Kind::Rigor);
    assert!(
        rigor.items(&view).iter().any(|(label, _)| {
            label == &format!("small-change · light ceremony · {expected}")
        })
    );
}

#[test]
fn code_review_is_visible_and_selected_in_every_rigor_surface() {
    use crate::lean::tasks::Team;
    let mut view = View::default();
    let action = Action::Run(Command::SelectTeam(Team::CodeReview));

    let rigor = Picker::new(Kind::Rigor).items(&view);
    assert!(rigor.iter().any(|(label, item)| {
        label == "code-review · review code changes · no generated quality gates" && *item == action
    }));

    let mut commands = Picker::new(Kind::Commands);
    commands.query = "code-review".into();
    assert!(commands.items(&view).iter().any(|(label, item)| {
        label == "Rigor: code-review · code review without generated quality gates"
            && *item == action
    }));

    view.apply(
        &serde_json::json!({"seq": 1, "kind": "team_selected", "payload": {
            "team": "code-review", "reason": "Review-only run", "origin": "user"
        }}),
    );
    assert_eq!(view.rigor_label(), "code-review");
    let rigor = Picker::new(Kind::Rigor).items(&view);
    assert!(rigor.iter().any(|(label, item)| {
        label == "code-review (current) · review code changes · no generated quality gates"
            && *item == action
    }));
}

#[test]
fn no_quality_gates_is_visible_and_selected_in_every_rigor_surface() {
    use crate::lean::tasks::Team;
    let mut view = View::default();
    let action = Action::Run(Command::SelectTeam(Team::NoQualityGates));
    assert!(Picker::new(Kind::Rigor).items(&view).iter().any(|(label, item)| {
        label == "no-quality-gates · requested work · ordinary acceptance + final integration only"
            && *item == action
    }));
    let mut commands = Picker::new(Kind::Commands);
    commands.query = "no-quality-gates".into();
    assert!(commands.items(&view).iter().any(|(label, item)| {
        label == "Rigor: no-quality-gates · requested work + final integration only"
            && *item == action
    }));
    view.apply(
        &serde_json::json!({"seq": 1, "kind": "team_selected", "payload": {
            "team":"no-quality-gates", "reason":"No gates", "origin":"user"
        }}),
    );
    assert_eq!(view.rigor_label(), "no-quality-gates");
}

#[test]
fn direct_rigors_and_former_slash_commands_are_selectable_from_the_palette() {
    use crate::lean::tasks::Team;

    let view = View::default();
    let rigors = [
        ("small-change", Team::SmallChange),
        ("feature", Team::Feature),
        ("refactoring", Team::Refactoring),
        ("security-fix", Team::SecurityFix),
        ("code-review", Team::CodeReview),
        ("no-quality-gates", Team::NoQualityGates),
        ("research", Team::Research),
        ("document", Team::Document),
    ];
    for (name, team) in rigors {
        let action = Action::Run(Command::SelectTeam(team));
        let mut picker = Picker::new(Kind::Commands);
        picker.query = name.into();
        assert!(
            picker
                .items(&view)
                .iter()
                .any(|(_, candidate)| *candidate == action),
            "{name} is available from the palette"
        );
    }

    let direct = Action::Run(Command::DirectExecute);
    let mut palette = Picker::new(Kind::Commands);
    palette.query = "direct".into();
    assert!(
        palette
            .items(&view)
            .iter()
            .any(|(_, action)| *action == direct)
    );

    for (query, command) in [
        ("rigor", Command::OpenRigorPicker),
        ("edit", Command::EditTask),
        ("add dependent", Command::AddDependentTask),
        ("split", Command::SplitTask),
        ("hold", Command::HoldTask),
        ("retire", Command::RetireTask),
        ("link", Command::LinkTask),
        ("steer", Command::SteerAgent),
        ("plan document", Command::Plan),
        ("plan history", Command::Plans),
        ("accept", Command::AcceptPlan),
        ("reject", Command::Reject),
        ("unblock", Command::TaskActions),
        ("pause", Command::PauseOrContinue),
    ] {
        palette.query = query.into();
        assert!(
            palette
                .items(&view)
                .iter()
                .any(|(_, action)| *action == Action::Run(command)),
            "{command:?} is not reachable by typing {query}"
        );
    }
}

#[test]
fn rigor_picker_offers_only_compatible_choices_for_an_unfinished_plan() {
    use crate::lean::tasks::{ChangeKind, Team};

    let mut view = View::default();
    view.plan = Some("plan".into());
    view.tasks.push(crate::lean::tui::view::TaskRow {
        id: "writer".into(),
        kind: "implementation".into(),
        change_kind: ChangeKind::Code,
        status: "proposed".into(),
        ..Default::default()
    });
    let picker = Picker::new(Kind::Rigor);
    let actions = |view: &View| {
        picker
            .items(view)
            .into_iter()
            .map(|(_, action)| action)
            .collect::<Vec<_>>()
    };
    assert_eq!(
        actions(&view),
        [
            Team::SmallChange,
            Team::Feature,
            Team::Refactoring,
            Team::SecurityFix,
            Team::NoQualityGates
        ]
        .map(|team| Action::Run(Command::SelectTeam(team)))
    );
    view.tasks[0].status = "approved".into();
    assert_eq!(actions(&view).len(), Team::ALL.len());
}

#[test]
fn the_conversation_is_searched_newest_first() {
    let mut view = View::default();
    for (seq, text) in [(1, "plan importu"), (2, "inne"), (3, "Import gotowy")] {
        view.apply(&serde_json::json!({"seq": seq, "kind": "message",
                "payload": {"author": "orchestrator", "text": text}}));
    }
    let mut picker = Picker::new(Kind::History);
    picker.query = "import".into();
    let shown: Vec<Action> = picker
        .items(&view)
        .into_iter()
        .map(|(_, action)| action)
        .collect();
    assert_eq!(shown.len(), 2);
    let Action::Show(newest) = shown[0] else {
        panic!("{shown:?}")
    };
    assert!(view.transcript[newest].text.contains("Import gotowy"));
}

#[test]
fn agents_are_found_by_role_or_task_title() {
    let mut view = View::default();
    view.apply(
        &serde_json::json!({"seq": 1, "kind": "plan_proposed", "payload": {
            "plan": "p",
            "tasks": [{"change_kind":"none","id": "t1", "title": "Parser", "reviewer":{"summary":"Review parser"}}, {"change_kind":"none","id": "t2", "title": "Docs"}]}}),
    );
    let mut picker = Picker::new(Kind::Agents);
    picker.query = "pars revi".into();
    let items = picker.items(&view);
    assert_eq!(
        items,
        [(
            "t1 task · Parser · reviewer".to_owned(),
            Action::Select("reviewer:t1".into())
        )]
    );
}

#[test]
fn picker_cursor_bounded_and_display_width_aware() {
    use ratatui::Terminal;
    use ratatui::backend::TestBackend;

    let view = View::default();
    let mut picker = Picker::new(Kind::Commands);

    // 1. Standard ASCII query
    picker.query = "pla".into();
    let backend = TestBackend::new(80, 24);
    let mut terminal = Terminal::new(backend).unwrap();
    terminal
        .draw(|frame| {
            picker.draw(frame, &view);
        })
        .unwrap();
    // The list content is capped at 72 columns; the surrounding box adds two.
    // Inner cursor follows "> " plus the three query columns.
    let (cursor_x, cursor_y) = terminal.get_cursor_position().unwrap().into();
    assert_eq!(cursor_x, 9);
    let query_row: String = (0..80)
        .map(|x| terminal.backend().buffer()[(x, cursor_y)].symbol())
        .collect();
    assert!(query_row.contains("> pla"));

    // 2. Double-width CJK character takes 2 visual columns
    picker.query = "漢".into();
    terminal
        .draw(|frame| {
            picker.draw(frame, &view);
        })
        .unwrap();
    let (cursor_x, _) = terminal.get_cursor_position().unwrap().into();
    // "> " (2) + "漢" (2) = 4 display columns.
    assert_eq!(cursor_x, 8);

    // 3. Overflowing long query: cursor must be bounded within box interior!
    picker.query = "a".repeat(200);
    terminal
        .draw(|frame| {
            picker.draw(frame, &view);
        })
        .unwrap();
    let (cursor_x, _) = terminal.get_cursor_position().unwrap().into();
    // The 72-column inner query keeps the cursor inside the box.
    assert_eq!(cursor_x, 75);
    assert!(cursor_x < 3 + 74 - 1);
}

#[test]
fn picker_and_help_render_deterministically_on_narrow_and_tiny_terminals() {
    use ratatui::Terminal;
    use ratatui::backend::TestBackend;

    let view = View::default();
    let mut picker = Picker::new(Kind::Commands);

    // Narrow terminal: 40x12
    let backend = TestBackend::new(40, 12);
    let mut terminal = Terminal::new(backend).unwrap();
    terminal
        .draw(|frame| {
            picker.draw(frame, &view);
        })
        .unwrap();
    let buffer = terminal.backend().buffer().clone();
    assert!(buffer.area.width == 40 && buffer.area.height == 12);

    // Tiny terminal: 10x4
    let backend = TestBackend::new(10, 4);
    let mut terminal = Terminal::new(backend).unwrap();
    terminal
        .draw(|frame| {
            picker.draw(frame, &view);
        })
        .unwrap();

    // Extreme tiny terminal: 2x2 (should not panic)
    let backend = TestBackend::new(2, 2);
    let mut terminal = Terminal::new(backend).unwrap();
    terminal
        .draw(|frame| {
            picker.draw(frame, &view);
            Help::Chat.draw(frame);
        })
        .unwrap();
}

#[test]
fn picker_empty_state_and_narrow_title() {
    use ratatui::Terminal;
    use ratatui::backend::TestBackend;

    let view = View::default();
    let mut picker = Picker::new(Kind::History);
    assert!(picker.items(&view).is_empty());

    let backend = TestBackend::new(60, 15);
    let mut terminal = Terminal::new(backend).unwrap();
    terminal
        .draw(|frame| {
            picker.draw(frame, &view);
        })
        .unwrap();

    let buffer = terminal.backend().buffer();
    let rendered: String = buffer.content.iter().map(|c| c.symbol()).collect();
    // Empty state for history
    assert!(
        rendered.contains("No entries in conversation history") || rendered.contains("No entries")
    );
}

#[test]
fn picker_at_60x12_keeps_selected_item_visible_with_compact_command_list() {
    use ratatui::Terminal;
    use ratatui::backend::TestBackend;

    let view = View::default();
    let mut picker = Picker::new(Kind::Commands);
    let items = picker.items(&view);
    assert_eq!(
        items.len(),
        COMMANDS.len(),
        "All core commands remain available"
    );

    // Select the last item.
    picker.selected = items.len() - 1;

    let backend = TestBackend::new(60, 12);
    let mut terminal = Terminal::new(backend).unwrap();
    terminal
        .draw(|frame| {
            picker.draw(frame, &view);
        })
        .unwrap();

    let buffer = terminal.backend().buffer();
    // Selection uses the shared filled surface, or reverse in monochrome.
    let mut found_reversed_selected = false;
    let last_item_label = &items[picker.selected].0;
    let last_word = last_item_label.split_whitespace().next().unwrap();

    for y in 0..12 {
        let row_chars: String = (0..60).map(|x| buffer[(x, y)].symbol()).collect();
        if row_chars.contains(last_word) {
            for x in 0..60 {
                let cell = &buffer[(x, y)];
                if cell.modifier.contains(Modifier::REVERSED)
                    || cell.bg == crate::lean::tui::theme::ayu::SELECTION
                {
                    found_reversed_selected = true;
                    break;
                }
            }
        }
    }
    assert!(
        found_reversed_selected,
        "Selected item at index {} must be visible with REVERSED modifier at 60x12",
        picker.selected
    );
}

#[test]
fn picker_layout_keeps_large_lists_compact_and_last_selection_visible() {
    let area = ratatui::layout::Rect::new(0, 0, 120, 40);
    let layout = super::picker_layout::PickerLayout::new(area, 1_000, 999, 1).unwrap();
    assert_eq!(layout.inner, 72);
    // Available height is 40 - 4 frame margins; one header row plus the
    // title, footer and slack rows leave 32 item rows.
    assert_eq!(layout.visible_rows, 32);
    assert_eq!(layout.box_area.height, 36);
    assert_eq!(layout.start, 968);
    assert_eq!(layout.start + layout.visible_rows, 1_000);
    assert!(layout.start <= 999 && 999 < layout.start + layout.visible_rows);
    assert_eq!(layout.box_area, ratatui::layout::Rect::new(23, 2, 74, 36));
    assert!(layout.box_area.right() <= area.right());
    assert!(layout.box_area.bottom() <= area.bottom());
}

#[test]
fn picker_layout_fits_short_lists_and_shrinks_after_filtering() {
    use super::picker_layout::HeaderSpec;
    let query_only = HeaderSpec {
        status: false,
        recommendation_rows: 0,
        query: true,
    };
    let tall = ratatui::layout::Rect::new(0, 0, 160, 50);
    let all = super::picker_layout::PickerLayout::new_with_headers(tall, 9, 8, query_only).unwrap();
    assert_eq!(all.inner, 72);
    assert_eq!(all.visible_rows, 9);
    assert_eq!(all.box_area, ratatui::layout::Rect::new(43, 18, 74, 13));
    assert_eq!(all.start, 0);
    assert!(all.box_area.right() <= tall.right() && all.box_area.bottom() <= tall.bottom());

    let filtered =
        super::picker_layout::PickerLayout::new_with_headers(tall, 1, 0, query_only).unwrap();
    assert_eq!(filtered.visible_rows, 1);
    assert_eq!(filtered.box_area, ratatui::layout::Rect::new(43, 22, 74, 5));
    assert!(filtered.box_area.height < all.box_area.height);

    // Centering is relative to an offset frame, not to the origin.
    let offset = ratatui::layout::Rect::new(10, 5, 120, 40);
    let shifted =
        super::picker_layout::PickerLayout::new_with_headers(offset, 9, 8, query_only).unwrap();
    assert_eq!(shifted.box_area, ratatui::layout::Rect::new(33, 18, 74, 13));
    assert!(shifted.box_area.right() <= offset.right());
    assert!(shifted.box_area.bottom() <= offset.bottom());
    // A selection past the end is clamped into the rendered window.
    let clamped =
        super::picker_layout::PickerLayout::new_with_headers(offset, 9, 999, query_only).unwrap();
    assert_eq!(clamped.start, 0);
    assert!(clamped.start <= 8 && 8 < clamped.start + clamped.visible_rows);
}

#[test]
fn picker_on_a_tall_terminal_renders_all_core_commands_and_a_filtered_list() {
    use ratatui::Terminal;
    use ratatui::backend::TestBackend;

    let view = View::default();
    let theme = crate::lean::tui::theme::Theme::new(true, false);
    let mut picker = Picker::new(Kind::Commands);
    let items = picker.items(&view);
    assert_eq!(items.len(), 15);
    picker.selected = items.len() - 1;
    let mut terminal = Terminal::new(TestBackend::new(160, 50)).unwrap();
    terminal
        .draw(|frame| picker.draw_themed(frame, &view, true, &theme))
        .unwrap();
    let rows = buffer_rows(terminal.backend().buffer());
    for (label, _) in &items {
        assert!(
            rows.iter().any(|row| row.contains(label)),
            "missing {label:?} in {rows:?}"
        );
    }
    let (cursor_x, cursor_y) = terminal.get_cursor_position().unwrap().into();
    assert!(cursor_x < 160 && cursor_y < 50);

    picker.query = "approvals orchestrator".into();
    picker.selected = 0;
    let filtered = picker.items(&view);
    assert_eq!(filtered.len(), 1);
    terminal
        .draw(|frame| picker.draw_themed(frame, &view, true, &theme))
        .unwrap();
    let rows = buffer_rows(terminal.backend().buffer());
    assert!(rows.iter().any(|row| row.contains(&filtered[0].0)));
    assert!(!rows.iter().any(|row| row.contains("New session")));
    assert!(
        terminal
            .backend()
            .buffer()
            .content
            .iter()
            .any(|cell| cell.bg == crate::lean::tui::theme::ayu::SELECTION)
    );
}

#[test]
fn picker_tiny_frames_keep_the_selected_item_and_bound_the_cursor() {
    use super::picker_layout::HeaderSpec;
    use ratatui::Terminal;
    use ratatui::backend::TestBackend;

    // 12x5 with status and a two-line recommendation: the reason line is
    // dropped, the first recommendation line, status and query remain,
    // and the single item row is the selected item.
    let spec = HeaderSpec {
        status: true,
        recommendation_rows: 2,
        query: true,
    };
    let layout = super::picker_layout::PickerLayout::new_with_headers(
        ratatui::layout::Rect::new(0, 0, 12, 5),
        8,
        0,
        spec,
    )
    .unwrap();
    assert_eq!(layout.header_rows, 3);
    assert!(layout.show_status);
    assert_eq!(layout.recommendation_rows, 1);
    assert!(layout.show_query && layout.show_title && !layout.show_footer);
    assert_eq!(layout.visible_rows, 1);
    assert_eq!(layout.box_area, ratatui::layout::Rect::new(0, 0, 12, 5));

    for color in [true, false] {
        let theme = crate::lean::tui::theme::Theme::new(color, false);
        let mut picker = Picker::new(Kind::Rigor);
        picker.status = Some("STATUS-MARKER".into());
        picker.recommendation = Some((crate::lean::tasks::Team::Feature, "Reason text".into()));
        picker.selected = 0;
        let mut terminal = Terminal::new(TestBackend::new(12, 5)).unwrap();
        terminal
            .draw(|frame| picker.draw_themed(frame, &View::default(), true, &theme))
            .unwrap();
        let buffer = terminal.backend().buffer();
        let rows = buffer_rows(buffer);
        assert!(rows[1].contains("STATUS"), "status row: {rows:?}");
        assert!(rows[2].contains("Orch"), "recommendation row: {rows:?}");
        assert!(rows[3].contains(">"), "query row: {rows:?}");
        assert!(rows[4].contains("small"), "selected row: {rows:?}");
        assert!(
            (0..12).any(|x| {
                let cell = &buffer[(x, 4)];
                cell.bg == crate::lean::tui::theme::ayu::SELECTION
                    || cell.modifier.contains(Modifier::REVERSED)
            }),
            "selected 12x5 row has no selection style: {rows:?}"
        );
        let (cursor_x, cursor_y) = terminal.get_cursor_position().unwrap().into();
        assert_eq!((cursor_x, cursor_y), (3, 3));
    }

    // 10x4: title, query, selected item and footer exactly fill the frame.
    let query_only = HeaderSpec {
        status: false,
        recommendation_rows: 0,
        query: true,
    };
    let layout = super::picker_layout::PickerLayout::new_with_headers(
        ratatui::layout::Rect::new(0, 0, 10, 4),
        11,
        9,
        query_only,
    )
    .unwrap();
    assert_eq!(layout.visible_rows, 1);
    assert_eq!(layout.start, 9);
    assert_eq!(layout.box_area, ratatui::layout::Rect::new(0, 0, 10, 4));
    assert!(layout.show_title && layout.show_query && layout.show_footer);
    let mut picker = Picker::new(Kind::Commands);
    picker.selected = 10;
    let mut terminal = Terminal::new(TestBackend::new(10, 4)).unwrap();
    terminal
        .draw(|frame| picker.draw(frame, &View::default()))
        .unwrap();
    let buffer = terminal.backend().buffer();
    let rows = buffer_rows(buffer);
    assert!(rows.iter().any(|row| row.contains("Graph")), "{rows:?}");
    let (cursor_x, cursor_y) = terminal.get_cursor_position().unwrap().into();
    assert!(cursor_x < 10 && cursor_y < 4);

    // 2x2: padding relaxes so a two-column item row exists; the title is
    // omitted in favour of the query and the selected item.
    let layout = super::picker_layout::PickerLayout::new_with_headers(
        ratatui::layout::Rect::new(0, 0, 2, 2),
        9,
        8,
        query_only,
    )
    .unwrap();
    assert_eq!(layout.horizontal_padding, 0);
    assert_eq!(layout.inner, 2);
    assert_eq!(layout.visible_rows, 1);
    assert_eq!(layout.start, 8);
    assert!(!layout.show_title && layout.show_query);
    assert_eq!(layout.box_area, ratatui::layout::Rect::new(0, 0, 2, 2));
    let mut picker = Picker::new(Kind::Commands);
    picker.selected = 8;
    let mut terminal = Terminal::new(TestBackend::new(2, 2)).unwrap();
    terminal
        .draw(|frame| picker.draw(frame, &View::default()))
        .unwrap();
    let (cursor_x, cursor_y) = terminal.get_cursor_position().unwrap().into();
    assert_eq!((cursor_x, cursor_y), (1, 0));

    // Degenerate frames still report a logical row, and empty frames
    // report no layout at all.
    let layout = super::picker_layout::PickerLayout::new_with_headers(
        ratatui::layout::Rect::new(0, 0, 1, 1),
        9,
        8,
        query_only,
    )
    .unwrap();
    assert_eq!(layout.visible_rows, 1);
    assert_eq!(layout.box_area, ratatui::layout::Rect::new(0, 0, 1, 1));
    assert!(!layout.show_title && !layout.show_query);
    assert!(
        super::picker_layout::PickerLayout::new_with_headers(
            ratatui::layout::Rect::new(0, 0, 0, 5),
            9,
            0,
            query_only
        )
        .is_none()
    );
    assert!(
        super::picker_layout::PickerLayout::new_with_headers(
            ratatui::layout::Rect::new(0, 0, 5, 0),
            9,
            0,
            query_only
        )
        .is_none()
    );
}

#[test]
fn actions_palette_is_a_compact_flat_surface_in_color_and_monochrome() {
    use ratatui::{Terminal, backend::TestBackend};
    for color in [true, false] {
        let theme = crate::lean::tui::theme::Theme::new(color, false);
        let mut picker = Picker::new(Kind::Commands);
        let mut terminal = Terminal::new(TestBackend::new(160, 50)).unwrap();
        terminal
            .draw(|frame| picker.draw_themed(frame, &View::default(), true, &theme))
            .unwrap();
        let buffer = terminal.backend().buffer();
        let painted = buffer
            .content
            .iter()
            .filter(|cell| cell.bg != ratatui::style::Color::Reset)
            .count();
        if color {
            assert!(painted > 0 && painted < 160 * 15);
        }
        assert!(
            buffer
                .content
                .iter()
                .all(|cell| !matches!(cell.symbol(), "┌" | "┐" | "└" | "┘" | "─" | "│"))
        );
        assert!(buffer.content.iter().any(|cell| if color {
            cell.bg == crate::lean::tui::theme::ayu::SELECTION
        } else {
            cell.modifier.contains(Modifier::REVERSED)
        }));
    }
}

#[test]
fn help_at_60x12_renders_all_controls_and_documents_shortcuts() {
    use ratatui::Terminal;
    use ratatui::backend::TestBackend;

    let backend = TestBackend::new(60, 12);
    let mut terminal = Terminal::new(backend).unwrap();

    // 1. Initial page (scroll = 0): review first set of shortcuts and full descriptions
    terminal
        .draw(|frame| {
            Help::Chat.draw(frame);
        })
        .unwrap();

    let buffer = terminal.backend().buffer();
    let rendered: String = buffer.content.iter().map(|c| c.symbol()).collect();

    // Check shortcuts and their complete descriptions
    assert!(rendered.contains("send to the displayed recipient"));
    assert!(rendered.contains("newline in draft"));
    assert!(rendered.contains("line in draft"));
    assert!(rendered.contains("scroll conversation"));

    // Review every scroll position so new help entries cannot make an
    // earlier shortcut disappear from the coverage of the final page.
    let mut rendered2 = String::new();
    for scroll in 0..=Help::Chat.max_scroll(Rect::new(0, 0, 60, 12)) {
        terminal
            .draw(|frame| Help::Chat.draw_scroll(frame, scroll))
            .unwrap();
        rendered2.extend(
            terminal
                .backend()
                .buffer()
                .content
                .iter()
                .map(|cell| cell.symbol()),
        );
    }

    assert!(rendered2.contains("line start / end"));
    assert!(rendered2.contains("delete to start / end"));
    assert!(rendered2.contains("attach an image from the system clipboard"));
    assert!(rendered2.contains("remove the latest pending image"));
    assert!(rendered2.contains("cancel work"));
    assert!(rendered2.contains("pause / continue"));
    assert!(rendered2.contains("always sent as chat"));
    assert!(rendered2.contains("search conversation"));
    assert!(rendered2.contains("command palette"));
    assert!(rendered2.contains("close composer and retain draft"));

    // 3. Graph help at 60x12: review long filter relation description is fully accessible without clipping
    let mut rendered_graph = String::new();
    for scroll in 0..=Help::Graph.max_scroll(Rect::new(0, 0, 60, 12)) {
        terminal
            .draw(|frame| Help::Graph.draw_scroll(frame, scroll))
            .unwrap();
        rendered_graph.extend(
            terminal
                .backend()
                .buffer()
                .content
                .iter()
                .map(|cell| cell.symbol()),
        );
    }
    assert!(rendered_graph.contains("show / hide"));
    assert!(rendered_graph.contains("dependencies"));
    assert!(rendered_graph.contains("review"));
    assert!(rendered_graph.contains("messages"));
    assert!(rendered_graph.contains("supervision"));
}

#[test]
fn a_wide_help_box_wraps_a_long_description_under_its_column() {
    let lines = Help::Graph.lines_for_width(68);
    assert!(lines.iter().all(|line| line.chars().count() <= 68));
    assert!(!lines.iter().any(|line| line.contains('…')));
    let at = lines
        .iter()
        .position(|line| line.starts_with("u "))
        .unwrap();
    let column = lines[at].find("agent").unwrap();
    let next = &lines[at + 1];
    assert!(next[..column].trim().is_empty() && !next[column..].starts_with(' '));
}

#[test]
fn workbench_help_documents_navigation_and_native_key_ownership() {
    let help = Help::Details.lines_for_width(200).join("\n");
    for entry in [
        "Shift+Left/Right",
        "Tab/Shift+Tab",
        "show / hide task and agent list",
        "Alt+Up/Down",
        "pin terminal owner",
        "Alt+Left/Right",
        "Ctrl+]",
        "command palette",
        "switch session",
        "open projects",
        "plan history",
        "pause / continue",
        "reject proposed plan",
        "Ctrl+Y",
        "Ctrl+C",
    ] {
        assert!(help.contains(entry), "missing {entry}");
    }
    assert!(!help.contains("1–4, Tab/Shift+Tab"));
    assert!(help.contains("other keys go to CLI"));
}

#[test]
fn configuration_help_documents_compact_config_pager_and_stays_width_bounded() {
    for inner in [20, 39, 60, 100] {
        let lines = Help::Config.lines_for_width(inner);
        assert!(
            lines
                .iter()
                .all(|line| unicode_width::UnicodeWidthStr::width(line.as_str()) <= inner),
            "help line exceeds inner width {inner}: {lines:?}"
        );
        assert!(
            lines.iter().any(|line| line.contains("Compact view")),
            "compact config help missing at width {inner}: {lines:?}"
        );
        assert!(
            lines
                .iter()
                .any(|line| line.contains('?') && line.contains("help")),
            "the help key is missing at width {inner}: {lines:?}"
        );
    }
    let help = Help::Config.lines_for_width(100).join("\n");
    for entry in ["Shift+←/→", "Ctrl+N / Ctrl+D", "Ctrl+O", "Ctrl+S", "Ctrl+R"] {
        assert!(help.contains(entry), "missing {entry}");
    }
    // Ctrl+R is an explicit reload that discards a dirty draft on success;
    // Reopening is the draft-preserving refresh. The help must not
    // conflate them.
    assert!(
        help.contains("Ctrl+R") && help.contains("discards a dirty draft on success"),
        "Ctrl+R reload semantics missing: {help}"
    );
    assert!(
        help.contains("Reopen") && help.contains("preserves a dirty draft"),
        "draft-preserving refresh missing: {help}"
    );
    assert!(
        help.contains("failed reload keeps the draft"),
        "failed-reload draft preservation missing: {help}"
    );
    assert!(
        !help.contains("refresh without losing a dirty draft"),
        "stale Ctrl+R wording remains: {help}"
    );
    // The warning is reachable by scrolling at both compact sizes.
    for (width, height) in [(12, 5), (39, 12)] {
        let mut terminal =
            ratatui::Terminal::new(ratatui::backend::TestBackend::new(width, height)).unwrap();
        let max = Help::Config.max_scroll(Rect::new(0, 0, width, height));
        let mut text = String::new();
        for scroll in 0..=max {
            terminal
                .draw(|frame| Help::Config.draw_scroll(frame, scroll))
                .unwrap();
            let buffer = terminal.backend().buffer();
            text.extend(buffer.content.iter().map(|cell| cell.symbol()));
        }
        for entry in ["Ctrl+R", "discards", "F2", "optional"] {
            assert!(
                text.contains(entry),
                "{entry} not reachable at {width}x{height}: {text}"
            );
        }
    }
}
