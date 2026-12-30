use super::*;
use crate::lean::daemon::{Client, socket};
use crate::lean::diff;
use crate::lean::store::PlansPage;
use crate::lean::tui::palette::{Command, Help, Kind, Picker};
use crate::lean::tui::planview::PlanView;
use crate::lean::tui::tests::mouse_event;
use crate::lean::tui::tests::terminal_text;
use crate::lean::tui::view::{TaskRow, View};
use crate::lean::tui::{keymap, planhistory};
use crossterm::event::{MouseButton, MouseEventKind};
use ratatui::{Terminal, backend::TestBackend, buffer::Buffer, layout::Rect, style::Style};
use serde_json::{from_value, json};
use std::os::unix::net::UnixListener;
use std::thread;
use std::time::Duration;

#[derive(Debug, Clone, Copy, PartialEq)]
enum Surface {
    Chat,
    Graph,
    Workbench,
    Diff,
    Plan,
    History,
}

const SURFACES: [Surface; 6] = [
    Surface::Chat,
    Surface::Graph,
    Surface::Workbench,
    Surface::Diff,
    Surface::Plan,
    Surface::History,
];

impl Surface {
    fn keys(self) -> Vec<char> {
        let own: keymap::Keys = match self {
            Surface::Chat => &[],
            Surface::Graph => keymap::GRAPH,
            Surface::Workbench => keymap::WORKBENCH,
            Surface::Diff => keymap::DIFF,
            Surface::Plan => keymap::PLAN,
            Surface::History => keymap::HISTORY,
        };
        let global: Vec<char> = match self {
            Surface::Plan => vec![':', '?', 'x', 'y'],
            Surface::History => vec![':', '?'],
            Surface::Diff => keymap::GLOBAL
                .iter()
                .map(|binding| binding.key)
                .filter(|key| !['/', 'y'].contains(key))
                .collect(),
            _ => keymap::GLOBAL.iter().map(|binding| binding.key).collect(),
        };
        let own: Vec<char> = own.iter().map(|(key, _)| *key).collect();
        global
            .into_iter()
            .filter(|key| !own.contains(key))
            .chain(own.iter().copied())
            .collect()
    }
}

fn draw(app: &mut App, width: u16, height: u16) -> String {
    let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
    terminal.draw(|frame| app.draw(frame)).unwrap();
    terminal_text(&terminal)
}

fn drag(app: &mut App, column: u16, row: u16) {
    for (kind, column) in [
        (MouseEventKind::Down(MouseButton::Left), column),
        (MouseEventKind::Drag(MouseButton::Left), column + 3),
        (MouseEventKind::Up(MouseButton::Left), column + 3),
    ] {
        app.text_selection.mouse(mouse_event(kind, column, row));
    }
}

fn history_page() -> PlansPage {
    from_value(json!({
        "plans": [{
            "scope_id": null, "id": "p0", "conversation_id": "c", "created_ms": 0,
            "status": "done", "is_active": false, "agents": [], "turns": [], "reports": [],
            "verdicts": [], "tasks": []
        }],
        "offset": 0, "limit": 1, "total": 3, "has_more": true, "active_plan_id": null
    }))
    .unwrap()
}

fn on(surface: Surface, app: &mut App) {
    app.view.plan = Some("p1".into());
    app.view.plan_doc =
        "# Plan\n\nalpha\n\nbeta\n\n### 1. First [t1]\n- **Task**: `t1`\n\n## Notes\n\ngamma"
            .into();
    app.view.tasks = vec![TaskRow {
        id: "t1".into(),
        title: "First".into(),
        section: Some("1".into()),
        status: "working".into(),
        ..Default::default()
    }];
    app.set_focus(Focus::Graph);
    app.selected = "worker:t1".into();
    match surface {
        Surface::Chat => {
            app.view.apply(&json!({
                "seq": 1, "kind": "message",
                "payload": {"author": "user", "text": "Continue the work", "seq": 1}
            }));
            app.set_focus(Focus::Chat);
        }
        Surface::Graph => {}
        Surface::Workbench => app.open_details("worker:t1".into()),
        Surface::Diff => {
            app.open_diff("worker:t1");
            let files = diff::parse(
                "diff --git a/a.rs b/a.rs\n--- a/a.rs\n+++ b/a.rs\n@@ -1 +1 @@\n-a\n+b\n\
                 diff --git a/b.rs b/b.rs\n--- a/b.rs\n+++ b/b.rs\n@@ -1 +1 @@\n-c\n+d\n",
            );
            let diff = app.diff.as_mut().unwrap();
            diff.load(Ok(json!({ "files": files })));
        }
        Surface::Plan => app.plan_view = Some(PlanView::new("p1".into())),
        Surface::History => {
            let mut browser = planhistory::Browser::new();
            browser.loaded(history_page());
            app.plan_history = Some(browser);
        }
    }
    draw(app, 160, 50);
}

fn observe(app: &mut App) -> String {
    let mut terminal = Terminal::new(TestBackend::new(160, 20)).unwrap();
    terminal.draw(|frame| app.draw(frame)).unwrap();
    let screen = format!("{:?}", terminal.backend().buffer());
    let history = app.plan_history.as_ref().map(|browser| {
        (
            browser.offset,
            browser.loading,
            browser.plan_view.graph_focused,
        )
    });
    let details = app
        .details
        .as_ref()
        .map(|details| (details.key.clone(), details.scroll, details.dash_focus));
    format!(
        "{history:?}|{details:?}|{:?}|{:?}|{:?}|{:?}|{:?}|{}|{:?}|{screen}",
        app.picker.as_ref().map(|picker| picker.kind),
        app.help,
        app.notice,
        app.navigation,
        app.pending_clipboard,
        app.diff_request_id,
        app.graph_expanded,
    )
}

#[test]
fn advertised_keys_act_on_every_surface() {
    let mut silent = Vec::new();
    for surface in SURFACES {
        let keys = surface.keys();
        for (index, key) in keys.iter().enumerate() {
            assert!(
                !keys[index + 1..].contains(key),
                "{surface:?} gives {key:?} two meanings"
            );
            let directory = tempfile::tempdir().unwrap();
            let listener = UnixListener::bind(socket(directory.path())).unwrap();
            listener.set_nonblocking(true).unwrap();
            let (mut app, _updates) = App::test_app_with_client(Client::at(directory.path()));
            on(surface, &mut app);
            let prepare: &[KeyCode] = match (surface, key) {
                (Surface::Plan, 'k') => &[KeyCode::Down],
                (Surface::Plan, 'g') => &[KeyCode::End, KeyCode::Char('g')],
                (Surface::Workbench, 'g') => &[KeyCode::Char('g')],
                (Surface::History, ']') => &[KeyCode::Char('[')],
                (Surface::Diff, '[') => &[KeyCode::Char(']')],
                _ => &[],
            };
            for code in prepare {
                observe(&mut app);
                app.key(key_press(*code));
            }
            if let Some(browser) = app.plan_history.as_mut() {
                browser.loading = false;
                browser.view.tasks = app.view.tasks.clone();
            }
            if let Some(plan) = app.plan_view.as_mut()
                && "jkgG".contains(*key)
            {
                plan.graph_focused = false;
            }
            app.notice = None;
            thread::sleep(Duration::from_millis(20));
            while listener.accept().is_ok() {}
            let before = observe(&mut app);
            if surface == Surface::Workbench && matches!(key, 'g' | 'G') {
                app.details.as_mut().unwrap().scroll = 7;
                app.key(key_press(KeyCode::Char(*key)));
                assert_ne!(
                    app.details.as_ref().unwrap().scroll,
                    7,
                    "{key:?} did not jump"
                );
                continue;
            }
            let kept = app.key(key_press(KeyCode::Char(*key)));
            let changed = observe(&mut app) != before;
            thread::sleep(Duration::from_millis(20));
            if kept && !changed && listener.accept().is_err() {
                silent.push((surface, *key));
            }
        }
    }
    assert_eq!(silent, [], "advertised keys that did nothing");

    for help in [Help::Chat, Help::Graph, Help::Details, Help::Diff] {
        let mut app = test_app();
        app.show_help(help);
        app.key(key_press(KeyCode::Char('?')));
        assert!(app.help.is_none(), "{help:?} did not close");
    }
}

#[test]
fn keys_without_a_target_send_no_request() {
    let directory = tempfile::tempdir().unwrap();
    let listener = UnixListener::bind(socket(directory.path())).unwrap();
    listener.set_nonblocking(true).unwrap();
    for key in "XxuRpIeASDlvcag ".chars() {
        let (mut app, _updates) = App::test_app_with_client(Client::at(directory.path()));
        app.set_focus(Focus::Graph);
        app.notice = None;
        app.key(key_press(KeyCode::Char(key)));
        assert!(
            app.notice.is_some() || app.unblock.is_some() || app.editor.is_some(),
            "{key:?} said nothing"
        );
        thread::sleep(Duration::from_millis(50));
        assert!(listener.accept().is_err(), "{key:?} sent a request");
    }
}

#[test]
fn keys_without_a_target_on_a_surface_say_so() {
    let cases = [
        (Surface::Graph, "z"),
        (Surface::Workbench, "P"),
        (Surface::Diff, "[]"),
        (Surface::Plan, "Db"),
        (Surface::History, "[]b"),
    ];
    for (surface, keys) in cases {
        for key in keys.chars() {
            let directory = tempfile::tempdir().unwrap();
            let listener = UnixListener::bind(socket(directory.path())).unwrap();
            listener.set_nonblocking(true).unwrap();
            let (mut app, _updates) = App::test_app_with_client(Client::at(directory.path()));
            match surface {
                Surface::Chat => app.set_focus(Focus::Chat),
                Surface::Graph => app.set_focus(Focus::Graph),
                Surface::Workbench => app.open_details("conversation".into()),
                Surface::Diff => {
                    app.open_diff("worker:t1");
                    let diff = app.diff.as_mut().unwrap();
                    diff.load(Ok(json!({ "files": [] })));
                }
                Surface::Plan => app.plan_view = Some(PlanView::new("p1".into())),
                Surface::History => {
                    let mut browser = planhistory::Browser::new();
                    browser.loading = false;
                    app.plan_history = Some(browser);
                }
            }
            draw(&mut app, 160, 50);
            thread::sleep(Duration::from_millis(30));
            while listener.accept().is_ok() {}
            app.notice = None;
            app.key(key_press(KeyCode::Char(key)));
            let notice = app.notice.clone().unwrap_or_default();
            assert!(!notice.is_empty(), "{surface:?} {key:?} said nothing");
            assert!(
                draw(&mut app, 160, 50).contains(notice.trim_start_matches("✗ ")),
                "{surface:?} {key:?} hides {notice:?}"
            );
            thread::sleep(Duration::from_millis(50));
            assert!(
                listener.accept().is_err(),
                "{surface:?} {key:?} sent a request"
            );
        }
    }
}

#[test]
fn replaced_chords_are_inert() {
    let chord = |ch| KeyEvent::new(KeyCode::Char(ch), KeyModifiers::CONTROL);
    let replaced: Vec<KeyEvent> = "pktfnoglxmybwudi"
        .chars()
        .map(chord)
        .chain((1..=8).map(|n| key_press(KeyCode::F(n))))
        .collect();
    let mut acted = Vec::new();
    for surface in SURFACES {
        for key in &replaced {
            let mut app = test_app();
            on(surface, &mut app);
            let before = observe(&mut app);
            app.key(*key);
            if observe(&mut app) != before {
                acted.push((surface, key.code, key.modifiers));
            }
        }
    }
    assert_eq!(acted, [], "replaced bindings that still act");

    let mut app = test_app();
    on(Surface::Workbench, &mut app);
    let before = observe(&mut app);
    app.key(key_press(KeyCode::Char('a')));
    assert!(observe(&mut app) == before, "`a` still acts in details");
}

#[test]
fn a_key_that_moved_says_where_and_does_nothing() {
    let cases = [
        (Surface::Graph, "ReASDlag,."),
        (Surface::Workbench, "Rmz,."),
        (Surface::Diff, "Rfrz,."),
        (Surface::Plan, "WVq"),
        (Surface::History, "q"),
    ];
    for (surface, keys) in cases {
        for key in keys.chars() {
            let mut app = test_app();
            on(surface, &mut app);
            app.notice = None;
            let before = observe(&mut app);
            app.key(key_press(KeyCode::Char(key)));
            assert!(app.notice.take().is_some(), "{surface:?} {key:?}");
            assert!(observe(&mut app) == before, "{surface:?} {key:?} acts");
        }
    }
}

#[test]
fn b_and_the_brackets_go_to_the_changes_only_while_they_show_files() {
    let mut app = test_app();
    on(Surface::Diff, &mut app);
    let files = |app: &mut App| draw(app, 160, 50).matches("b.rs").count();
    let shown = files(&mut app);
    assert!(draw(&mut app, 160, 50).contains("b files"));
    app.key(key_press(KeyCode::Char('b')));
    assert!(files(&mut app) < shown);
    assert!(app.navigation.presentation().list_visible);
    // From the list of agents, and once an older round is chosen, `b` is for
    // the list of agents again.
    app.navigation.focus = NavigationFocus::WorkbenchList;
    assert!(draw(&mut app, 160, 50).contains("b tasks"));
    app.key(key_press(KeyCode::Char('b')));
    assert!(!app.navigation.presentation().list_visible);
    app.navigation.focus = NavigationFocus::WorkbenchContent;
    let details = app.details.as_mut().unwrap();
    details.available_rounds = vec![1, 2];
    app.view.tasks[0].round = 2;
    details.selected_round = Some(1);
    app.key(key_press(KeyCode::Char('b')));
    assert!(app.navigation.presentation().list_visible);
    app.key(key_press(KeyCode::Char(']')));
    assert_eq!(app.details.as_ref().unwrap().selected_round, None);
}

#[test]
fn what_left_the_keys_works_from_the_palette() {
    let mut app = test_app();
    on(Surface::Graph, &mut app);
    let run = |app: &mut App, words: &str| {
        app.key(key_press(KeyCode::Char(':')));
        for letter in words.chars() {
            app.key(key_press(KeyCode::Char(letter)));
        }
        app.key(key_press(KeyCode::Enter));
    };
    let grouping = app.graph_grouping;
    run(&mut app, "group the cards");
    assert_ne!(app.graph_grouping, grouping);
    for words in ["split view", "zoom"] {
        app.notice = None;
        run(&mut app, words);
        assert!(app.notice.take().unwrap().contains("Workbench"), "{words}");
    }
    run(&mut app, "whole plan");
    assert_eq!(app.editor.take().unwrap().target, "plan:p1");

    on(Surface::Workbench, &mut app);
    run(&mut app, "split view");
    assert!(app.navigation.presentation().split);
    run(&mut app, "split view");
    run(&mut app, "zoom");
    assert!(app.navigation.presentation().zoomed);
}

#[test]
fn s_writes_to_the_agent_on_the_graph_and_in_the_workbench() {
    for surface in [Surface::Graph, Surface::Workbench] {
        let mut app = test_app();
        on(surface, &mut app);
        app.key(key_press(KeyCode::Char('s')));
        let details = app.details.as_ref().unwrap();
        assert!(details.editing && details.key == "worker:t1", "{surface:?}");
        assert_eq!(app.navigation.focus, NavigationFocus::Composer);
    }
}

#[test]
fn y_copies_the_selection_wherever_copy_is_listed() {
    for surface in [
        Surface::Chat,
        Surface::Graph,
        Surface::Workbench,
        Surface::Plan,
    ] {
        let mut app = test_app();
        on(surface, &mut app);
        if surface == Surface::Chat {
            app.open_details("conversation".into());
            draw(&mut app, 160, 50);
            app.key(key_press(KeyCode::Char('3')));
            draw(&mut app, 160, 50);
        }
        let selected = if surface == Surface::Graph {
            let area = Rect::new(0, 0, 20, 1);
            let mut buffer = Buffer::empty(area);
            buffer.set_string(0, 0, "canvas text", Style::default());
            let context = app.selection_context();
            app.text_selection
                .draw_scrolled(&mut buffer, Some(area), context, 0);
            drag(&mut app, 0, 0);
            app.text_selection
                .draw_scrolled(&mut buffer, Some(area), app.selection_context(), 0);
            app.text_selection.text()
        } else {
            let screen: Vec<char> = draw(&mut app, 160, 50).chars().collect();
            let mut selected = None;
            for start in (0..screen.len()).filter(|index| screen[*index].is_alphabetic()) {
                drag(&mut app, (start % 160) as u16, (start / 160) as u16);
                draw(&mut app, 160, 50);
                selected = app.text_selection.text();
                if selected.is_some() {
                    break;
                }
            }
            selected
        };
        assert!(selected.is_some(), "{surface:?} selected nothing");
        app.key(key_press(KeyCode::Char('y')));
        assert_eq!(app.pending_clipboard, selected, "{surface:?}");
        let help = match surface {
            Surface::Plan => Help::Plan,
            Surface::Workbench => Help::Details,
            Surface::Graph => Help::Graph,
            _ => Help::Chat,
        };
        assert!(
            help.lines_for_width(160)
                .iter()
                .any(|line| line.starts_with("y ") && line.contains("copy")),
            "{help:?} does not list copy"
        );
    }
}

#[test]
fn hints_match_keymap() {
    let removed = [
        "Ctrl+F", "Ctrl+G", "Ctrl+L", "Ctrl+M", "Ctrl+X", "Ctrl+B", "F1", "F3", "F4", "F5", "F6",
        "F7", "F8", "ctrl p", "ctrl b", "ctrl k",
    ];
    let named = |text: &str, place: &str| {
        for command in removed {
            assert!(
                !text.contains(command),
                "{place} still names {command}: {text}"
            );
        }
    };
    for help in [
        Help::Chat,
        Help::Graph,
        Help::Details,
        Help::Diff,
        Help::Comment,
        Help::Plan,
        Help::History,
    ] {
        named(&help.lines_for_width(200).join("\n"), "help");
    }
    let view = View::default();
    for (label, _) in Picker::new(Kind::Commands).items(&view) {
        named(&label, "palette");
    }
    let mut picker = Picker::new(Kind::Commands);
    picker.query = "plan".into();
    let items = picker.items(&view);
    let history = keymap::key_of(Command::Plans).unwrap();
    assert!(
        items
            .iter()
            .any(|(label, _)| label.ends_with(&format!("· {history}"))),
        "{:?}",
        items.iter().map(|(label, _)| label).collect::<Vec<_>>()
    );

    for surface in SURFACES {
        for width in [40, 80, 160] {
            let mut app = test_app();
            on(surface, &mut app);
            let screen = draw(&mut app, width, 30);
            named(&screen, &format!("{surface:?} at {width}"));
            if !matches!(surface, Surface::Plan | Surface::History) {
                assert!(
                    screen.contains("NAV"),
                    "{surface:?} at {width} lost the mode"
                );
                for (_, code, modifiers) in app.chrome_keys.clone() {
                    if let KeyCode::Char(key) = code
                        && modifiers.is_empty()
                    {
                        let works = surface.keys().contains(&key) || {
                            let mut app = test_app();
                            on(surface, &mut app);
                            let before = observe(&mut app);
                            app.key(key_press(KeyCode::Char(key)));
                            observe(&mut app) != before
                        };
                        assert!(
                            works,
                            "{surface:?} hints at {key:?}, which does not work there"
                        );
                    }
                }
            }
        }
    }

    let mut app = test_app();
    app.set_focus(Focus::Chat);
    app.navigation.focus = NavigationFocus::Composer;
    draw(&mut app, 160, 50);
    assert!(
        app.chrome_keys.iter().all(|(_, code, modifiers)| {
            !matches!(code, KeyCode::Char(_)) || !modifiers.is_empty()
        }),
        "a letter hint is clickable while writing"
    );
}
