//! The look of the office on every screen, not only on the graph.

use super::*;
use crate::lean::tui::graph::evening;
use crate::lean::tui::palette::{Help, Kind, Picker};
use crate::lean::tui::theme::{PINNED_VARIABLES, ayu};
use crate::lean::tui::{App, PlanView, Screen, contracts::WorkbenchTab};
use ratatui::{Terminal, backend::TestBackend};

const SIZES: [(u16, u16); 6] = [
    (160, 50),
    (120, 40),
    (120, 30),
    (80, 24),
    (60, 40),
    (40, 12),
];

/// Draws with the variables of a terminal that has or lacks something.
fn drawn(app: &mut App, size: (u16, u16), lacks: Option<&'static str>) -> Buffer {
    let mut variables = vec![
        ("ANTISLOP_PIXELS", Some("quadrant")),
        ("ANTISLOP_ASCII", None),
        ("NO_COLOR", None),
        ("LC_ALL", Some("C.UTF-8")),
    ];
    if let Some(lacks) = lacks {
        variables.push((lacks, Some("1")));
        variables.retain(|(name, value)| *name != lacks || value.is_some());
    }
    PINNED_VARIABLES.set(variables);
    let mut terminal = Terminal::new(TestBackend::new(size.0, size.1)).unwrap();
    terminal.draw(|frame| app.draw(frame)).unwrap();
    PINNED_VARIABLES.take();
    terminal.backend().buffer().clone()
}

fn app() -> App {
    let mut app = App::test_app();
    app.view = team();
    app.view.plan_doc = "# The office\n\nEvery screen in pixel art.".into();
    app.navigation.screen = Screen::Graph;
    app.select_node("worker:office".into());
    app
}

/// Opens one of the screens around the graph.
type Opens = fn(&mut App);

const SCREENS: [(&str, Opens); 7] = [
    ("graph", |_| {}),
    ("workbench", |app| {
        app.open_details("worker:office".into());
        app.workbench_select_tab(WorkbenchTab::Summary);
    }),
    ("terminal", |app| {
        app.open_details("worker:office".into());
        app.workbench_select_tab(WorkbenchTab::Pty);
    }),
    ("plan", |app| {
        app.plan_view = Some(PlanView::new("p".into()))
    }),
    ("help", |app| app.help = Some(Help::Graph)),
    ("palette", |app| {
        app.picker = Some(Picker::new(Kind::Commands))
    }),
    ("filters", |app| app.open_graph_filters()),
];

fn is_word(symbol: &str) -> bool {
    symbol.chars().any(char::is_alphanumeric)
}

#[test]
fn no_screen_keeps_a_flat_background() {
    for size in SIZES {
        for (name, open) in SCREENS {
            let mut app = app();
            app.office_view = true;
            open(&mut app);
            let buffer = drawn(&mut app, size, None);
            for (index, cell) in buffer.content.iter().enumerate() {
                let (x, y) = buffer.pos_of(index);
                for tone in [cell.fg, cell.bg] {
                    assert_eq!(evening(tone), tone, "{name} {size:?}: {x},{y} {cell:?}");
                }
                assert_ne!(cell.bg, Color::Reset, "{name} {size:?}: {x},{y}");
            }
        }
    }
}

#[test]
fn nothing_beyond_the_screen_colors_its_edge() {
    let beyond = color(colors::NIGHT);
    for size in SIZES {
        for (name, open) in SCREENS {
            let mut app = app();
            app.office_view = true;
            open(&mut app);
            let buffer = drawn(&mut app, size, None);
            for y in 0..size.1 {
                for x in [0, 1, size.0 - 2, size.0 - 1] {
                    assert_ne!(buffer[(x, y)].bg, beyond, "{name} {size:?}: {x},{y}");
                }
            }
        }
    }
}

#[test]
fn the_look_covers_no_word_and_moves_no_target() {
    // The widest header hangs the name up in lights, and the pictures of the
    // agents take rows from the lists.
    for size in [(80, 24), (60, 24), (40, 12)] {
        for (name, open) in SCREENS.into_iter().filter(|(name, _)| *name != "graph") {
            let mut classic = app();
            open(&mut classic);
            let mut office = app();
            office.office_view = true;
            open(&mut office);
            let plain = drawn(&mut classic, size, None);
            let dressed = drawn(&mut office, size, None);
            let over_graph = matches!(name, "help" | "palette" | "filters");
            for (index, (before, after)) in plain.content.iter().zip(&dressed.content).enumerate() {
                let (x, y) = plain.pos_of(index);
                // What a dialog leaves of the graph is the building there.
                if is_word(before.symbol()) && !(over_graph && before.bg != ayu::PANEL) {
                    let (before, after) = (before.symbol(), after.symbol());
                    assert_eq!(before, after, "{name} {size:?}: {x},{y}");
                }
            }
            assert_eq!(classic.chrome_keys, office.chrome_keys, "{name} {size:?}");
            assert_eq!(classic.composer_opener, office.composer_opener, "{name}");
        }
    }
}

#[test]
fn without_color_or_unicode_every_screen_stays_as_it_is() {
    for lacks in ["NO_COLOR", "ANTISLOP_ASCII"] {
        for size in SIZES {
            for (name, open) in SCREENS {
                let mut classic = app();
                open(&mut classic);
                let mut office = app();
                office.office_view = true;
                open(&mut office);
                let plain = drawn(&mut classic, size, Some(lacks));
                let same = drawn(&mut office, size, Some(lacks));
                assert_eq!(plain, same, "{name} {size:?} {lacks}");
            }
        }
    }
}

#[test]
fn a_panel_about_somebody_shows_them() {
    let faces = |open: Opens| {
        let mut app = app();
        app.office_view = true;
        app.graph_inspector_visible = true;
        open(&mut app);
        let buffer = drawn(&mut app, (160, 50), None);
        let rows = buffer.content.chunks(160);
        let text = |row: &[ratatui::buffer::Cell]| row.iter().map(|c| c.symbol()).collect();
        let rows: Vec<String> = rows.map(text).collect();
        rows.iter()
            .filter(|row| row.contains(" Software Engineer  \u{25cf} "))
            .count()
    };
    assert_eq!(faces(SCREENS[0].1), 1, "inspector");
    assert_eq!(faces(SCREENS[1].1), 1, "list of the workbench");
}

#[test]
fn only_a_hint_that_is_still_seen_gets_a_key() {
    let theme = office();
    let area = Rect::new(0, 0, 30, 3);
    let mut buffer = Buffer::empty(area);
    buffer.set_style(area, theme.backdrop());
    buffer.set_string(2, 1, "shift \u{2192} tabs", theme.dim());
    buffer.set_string(18, 1, "covered", theme.card());
    let mut scenery = Scenery::default();
    scenery.name_key(Rect::new(2, 1, 12, 1), "shift \u{2192} tabs");
    scenery.name_key(Rect::new(18, 1, 7, 1), "m menu.");
    scenery.dress(&mut buffer, &View::default(), (&theme, 0));
    let face = buffer[(2, 1)].bg;
    let capped: Vec<u16> = (0..30).filter(|x| buffer[(*x, 1)].bg == face).collect();
    assert_eq!(capped, (2..9).collect::<Vec<_>>());
    assert_eq!(
        (buffer[(1, 1)].symbol(), buffer[(1, 1)].fg),
        ("\u{2590}", face)
    );
    assert_eq!(
        (buffer[(9, 1)].symbol(), buffer[(9, 1)].fg),
        ("\u{258c}", face)
    );
    assert_eq!(buffer[(18, 1)].bg, evening(ayu::PANEL));
}

#[test]
fn a_hint_can_name_several_keys_or_a_chord() {
    let theme = office();
    for (hint, wide) in [
        ("\u{2191}/\u{2193} move", 3),
        ("1-3 tabs", 3),
        ("+/- reviewers", 3),
        ("ctrl+x stop", 6),
        ("pgup/pgdn scroll", 9),
        ("/ text", 1),
        ("a all shown", 1),
        ("again", 0),
        ("read-only", 0),
    ] {
        let area = Rect::new(0, 0, hint.width() as u16, 1);
        let mut buffer = Buffer::empty(area);
        buffer.set_string(0, 0, hint, theme.bar());
        let ground = evening(ayu::LINE);
        let mut scenery = Scenery::default();
        scenery.name_key(area, hint);
        scenery.dress(&mut buffer, &View::default(), (&theme, 0));
        let capped = buffer.content.iter().filter(|cell| cell.bg != ground);
        assert_eq!(capped.count(), wide, "{hint}");
    }
}

#[test]
fn a_surface_has_an_edge_on_every_side_and_a_colored_row_has_none() {
    let theme = office();
    let area = Rect::new(0, 0, 20, 8);
    let mut buffer = Buffer::empty(area);
    buffer.set_style(area, theme.backdrop());
    buffer.set_style(Rect::new(4, 2, 8, 4), theme.card());
    buffer.set_style(Rect::new(5, 3, 6, 1), theme.selected());
    Scenery::default().dress(&mut buffer, &View::default(), (&theme, 0));
    let edges = |cells: Vec<(u16, u16)>| {
        let symbols = cells.into_iter().map(|at| buffer[at].symbol().to_owned());
        symbols.collect::<String>()
    };
    assert_eq!(
        edges((4..12).map(|x| (x, 1)).collect()),
        "\u{2582}".repeat(8)
    );
    assert_eq!(
        edges((4..12).map(|x| (x, 6)).collect()),
        "\u{2586}".repeat(8)
    );
    assert_eq!(
        edges((2..6).map(|y| (3, y)).collect()),
        "\u{2590}".repeat(4)
    );
    assert_eq!(
        edges((2..6).map(|y| (12, y)).collect()),
        "\u{258c}".repeat(4)
    );
    // The corners stay open, and nothing is drawn around the chosen row.
    let inside = (2..6).flat_map(|y| (4..12).map(move |x| (x, y))).collect();
    assert_eq!(edges(inside), " ".repeat(32));
}
