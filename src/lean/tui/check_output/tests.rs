use super::*;
use crate::lean::terminal::Input;
use crate::lean::tui::view::{CheckStep, ProjectCheck, TaskRow};
use ratatui::{Terminal, backend::TestBackend};
use std::io::Write;

fn shown(output: &mut CheckOutput, log: &Path) -> Vec<String> {
    output.read_at = None;
    let mut terminal = Terminal::new(TestBackend::new(20, 3)).unwrap();
    terminal
        .draw(|frame| output.draw(frame, frame.area(), log, &Theme::new(true, false)))
        .unwrap();
    let cells = &terminal.backend().buffer().content;
    cells
        .chunks(20)
        .map(|row| row.iter().map(|cell| cell.symbol()).collect::<String>())
        .map(|row| row.trim_end().to_owned())
        .collect()
}

#[test]
fn the_end_of_the_output_is_followed_until_the_user_scrolls_up() {
    let directory = tempfile::tempdir().unwrap();
    let log = directory.path().join("check.log");
    std::fs::write(&log, "").unwrap();
    let mut output = CheckOutput::default();
    assert_eq!(shown(&mut output, &log)[0], "no output yet");
    let mut file = std::fs::OpenOptions::new().append(true).open(&log).unwrap();
    file.write_all("1\n2\n3\n10%\r50%\r\u{1b}[32m👩‍💻 ok\u{1b}[0m\n".as_bytes())
        .unwrap();
    let rows = shown(&mut output, &log);
    assert_eq!(rows[..2], ["2", "3"]);
    assert!(rows[2].contains("ok") && !rows[2].contains('%'), "{rows:?}");
    output.scroll(1);
    assert_eq!(shown(&mut output, &log)[..], ["1", "2", "3"]);
    file.write_all(b"5\n6\n").unwrap();
    assert_eq!(
        shown(&mut output, &log)[..],
        ["1", "2", "3"],
        "held in place"
    );
    output.scroll(500);
    assert_eq!(shown(&mut output, &log)[0], "1", "stops at the oldest row");
    output.follow();
    assert_eq!(shown(&mut output, &log)[1..], ["5", "6"]);

    let next = directory.path().join("next.log");
    std::fs::write(&next, "other\n").unwrap();
    assert_eq!(shown(&mut output, &next)[0], "other");
}

#[test]
fn only_the_end_of_a_long_log_is_kept() {
    let directory = tempfile::tempdir().unwrap();
    let log = directory.path().join("check.log");
    std::fs::write(&log, "żółw line\n".repeat(100_000)).unwrap();
    let mut output = CheckOutput::default();
    assert_eq!(shown(&mut output, &log)[2], "żółw line");
    assert!(output.lines.iter().map(String::len).sum::<usize>() <= TAIL as usize);
    assert_eq!(output.lines[0], "żółw line", "no part of a line");
}

#[test]
fn input_scrolls_the_check_and_never_reaches_the_hidden_agent() {
    let mut app = App::test_app();
    app.view.tasks = vec![TaskRow {
        id: "t1".into(),
        status: "working".into(),
        ..TaskRow::default()
    }];
    app.details = Some(Details::new("worker:t1".into()));
    let page_up = Input::Key {
        event: event::KeyEvent::new(KeyCode::PageUp, KeyModifiers::NONE),
    };
    assert!(!app.check_output_takes("worker:t1", &page_up));
    app.view.tasks[0].check = Some(ProjectCheck {
        step: CheckStep::Running {
            command: "make test".into(),
            position: 1,
            total: 1,
            at_base: false,
            log: "/tmp/check.log".into(),
        },
        since_ms: None,
    });
    assert!(app.check_output_takes("worker:t1", &page_up));
    assert!(app.details.as_ref().unwrap().check_output.above_end > 0);
    assert!(
        !app.check_output_takes("worker:t1#r1", &page_up),
        "an earlier round keeps its own terminal"
    );
    assert!(app.notice.is_none());
    let text = Input::Paste {
        text: "keep me".into(),
    };
    assert!(app.check_output_takes("worker:t1", &text));
    assert!(app.notice.as_deref().unwrap().contains("read-only"));
    let drafts = app.agent_drafts.borrow();
    let draft = &drafts[&(app.active_conversation_key(), "worker:t1".to_owned())];
    assert_eq!(draft.input.text, "keep me");
}

#[test]
fn the_pty_tab_shows_the_running_check_with_its_command() {
    let directory = tempfile::tempdir().unwrap();
    let log = directory.path().join("check.log");
    std::fs::write(&log, "compiling\n12 tests passed\n").unwrap();
    let mut app = App::test_app();
    app.view.tasks = vec![TaskRow {
        id: "t1".into(),
        status: "working".into(),
        check: Some(ProjectCheck {
            step: CheckStep::Running {
                command: "make test".into(),
                position: 2,
                total: 3,
                at_base: false,
                log,
            },
            since_ms: None,
        }),
        ..TaskRow::default()
    }];
    app.navigation.screen = Screen::Workbench;
    app.navigation.target = WorkbenchTarget::Agent("worker:t1".into());
    app.details = Some(Details::new("worker:t1".into()));
    app.workbench_select_tab(WorkbenchTab::Pty);
    let mut terminal = Terminal::new(TestBackend::new(170, 40)).unwrap();
    terminal.draw(|frame| app.draw(frame)).unwrap();
    let cells = &terminal.backend().buffer().content;
    let text: String = cells.iter().map(|cell| cell.symbol()).collect();
    for expected in ["12 tests passed", "check 2/3 running", "make test"] {
        assert!(text.contains(expected), "{expected}: {text}");
    }
}
