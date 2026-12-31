use super::*;
use crate::lean::tui::Editor;
use crate::lean::tui::app::confirm::destructive_keys_confirm::{daemon_app, one_sent};
use crate::lean::tui::tests::{drawn_app, key_press, painted_at, send_mouse, terminal_text};
use crate::lean::tui::{App, Command, Update};
use crossterm::event::{KeyCode, MouseButton, MouseEventKind};
use ratatui::{Terminal, backend::TestBackend};
use serde_json::json;

fn plan(app: &mut App) {
    let task = |id: &str, title: &str, status: &str, after: &[&str]| {
        json!({"id": id, "title": title, "goal": format!("{title}, so that it works"),
            "status": status, "kind": "implementation", "change_kind": "code",
            "depends_on": after, "acceptance_criteria": [
                {"id": "C1", "text": "It reads every file"},
                {"id": "C2", "text": "It names the bad line"}]})
    };
    app.view.apply(
        &json!({"seq": 1, "kind": "plan_proposed", "payload": {"plan": "p", "tasks": [
        task("scan", "Scan the folder", "approved", &[]),
        task("parser", "Write the parser", "working", &["scan"]),
        task("docs", "Describe the parser", "pending", &["parser"])]}}),
    );
    for (task, status) in app
        .view
        .tasks
        .iter_mut()
        .zip(["approved", "working", "pending"])
    {
        task.status = status.into();
    }
    app.selected = "worker:parser".into();
}

fn window(change: &str, text: &str) -> App {
    let mut app = App::test_app();
    plan(&mut app);
    let target = format!("change:{change}:p:parser");
    app.editor = Some(Editor::new(target, InputBuffer::with_text(text)));
    app
}

fn shown(app: &mut App, width: u16, height: u16) -> String {
    terminal_text(&drawn_app(app, width, height))
}

#[test]
fn a_target_says_what_changes_where() {
    for target in ["change:split:p:t1", "change:add:p:"] {
        assert_eq!(ChangeTarget::parse(target).unwrap().target(), target);
    }
    assert_eq!(ChangeTarget::parse("change:add:p:").unwrap().task, None);
    for other in ["change:rename:p:t1", "change:edit", "plan:p:line:1"] {
        assert_eq!(ChangeTarget::parse(other), None, "{other}");
    }
}

#[test]
fn the_window_shows_which_task_it_changes() {
    let mut app = window("split", "");
    let text = shown(&mut app, 120, 40);
    for expected in [
        "Split task parser",
        "parser  Write the parser",
        "implementation",
        "Write the parser, so that it works",
        "scan",
        "docs",
        "C1: It reads every file",
        "How should this task be split?",
        "for example",
        "starts again",
        "Enter send",
        "Esc close",
    ] {
        assert!(text.contains(expected), "{expected}: {text}");
    }
    // Where there is little room the name of the task and the text stay.
    let mut app = window("edit", "typed");
    for (width, height) in [(12, 5), (40, 9), (60, 14)] {
        let text = shown(&mut app, width, height);
        assert!(text.contains("parser"), "{width}x{height}: {text}");
        assert!(text.contains("typed"), "{width}x{height}: {text}");
    }
}

#[test]
fn a_long_text_keeps_its_cursor_in_the_window() {
    let theme = Theme::new(false, true);
    let mut app = window("edit", &"many words of a long wish ".repeat(40));
    for (width, height) in [(12, 5), (40, 12), (120, 40)] {
        let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
        terminal
            .draw(|frame| app.draw_with_theme(frame, &theme))
            .unwrap();
        let text = terminal_text(&terminal);
        assert!(text.is_ascii(), "{width}x{height}: {text}");
        let cursor = terminal.get_cursor_position().unwrap();
        assert!(
            cursor.y > 0 && cursor.y < height,
            "{width}x{height}: {cursor}"
        );
    }
}

#[test]
fn the_described_change_goes_to_the_planner() {
    let (mut app, requests, _directory) = daemon_app();
    plan(&mut app);
    app.run_workflow(Command::SplitTask);
    // Without a text there is nothing to do yet.
    app.key(key_press(KeyCode::Enter));
    assert!(app.editor.is_some());
    assert!(shown(&mut app, 120, 40).contains("write first what should change"));
    app.paste("First the reader, then the writer");
    app.key(key_press(KeyCode::Enter));
    let request = one_sent(&requests);
    assert_eq!(request["op"], "change_task");
    assert_eq!(request["plan"], "p");
    assert_eq!(request["task"], "parser");
    assert_eq!(request["change"], "split");
    assert_eq!(request["text"], "First the reader, then the writer");
    assert!(app.editor.is_none());
}

#[test]
fn a_task_leaves_the_plan_at_once_or_with_the_planner() {
    let (mut app, requests, _directory) = daemon_app();
    plan(&mut app);
    app.run_workflow(Command::RetireTask);
    assert!(shown(&mut app, 120, 40).contains("Enter retire it now"));
    app.key(key_press(KeyCode::Enter));
    let request = one_sent(&requests);
    assert_eq!(request["op"], "revise_plan");
    assert_eq!(request["revision"]["retire"], json!(["parser"]));
    app.run_workflow(Command::RetireTask);
    app.paste("The docs describe the scan instead");
    assert!(!shown(&mut app, 120, 40).contains("retire it now"));
    app.key(key_press(KeyCode::Enter));
    let request = one_sent(&requests);
    assert_eq!(request["op"], "change_task");
    assert_eq!(request["change"], "retire");
}

#[test]
fn a_change_does_not_reach_another_plan_or_finished_work_unseen() {
    let mut app = window("edit", "wish");
    app.view.plan = Some("newer".into());
    app.key(key_press(KeyCode::Enter));
    let editor = app.editor.as_ref().expect("the user checks the task first");
    assert_eq!(editor.target, "change:edit:newer:parser");
    assert_eq!(editor.input.text, "wish");
    assert!(shown(&mut app, 120, 40).contains("plan was replaced"));
    app.view.tasks[1].status = "approved".into();
    app.key(key_press(KeyCode::Enter));
    assert!(shown(&mut app, 120, 40).contains("parser is finished"));
    app.view.tasks.remove(1);
    app.key(key_press(KeyCode::Enter));
    assert!(shown(&mut app, 120, 40).contains("no task parser any more"));
    assert_eq!(app.editor.as_ref().unwrap().input.text, "wish");
}

#[test]
fn a_task_can_be_added_to_the_whole_plan() {
    let mut app = window("add", "");
    app.editor = None;
    app.selected = "orchestrator".into();
    app.run_workflow(Command::AddDependentTask);
    assert_eq!(app.editor.as_ref().unwrap().target, "change:add:p:");
    let text = shown(&mut app, 120, 40);
    assert!(text.contains("3 tasks, 1 finished"), "{text}");
}

#[test]
fn a_refused_change_comes_back_with_its_text() {
    let mut app = window("split", "");
    app.editor = None;
    let delivered = |app: &mut App, result: Result<(), String>| {
        app.apply_update(Update::CommentResult {
            conversation: app.active_conversation_key(),
            plan: Some("p".into()),
            operation_id: "operation".into(),
            generation: app.generation,
            request_id: app.comment_request_id,
            editor: Editor::new("change:split:p:parser", InputBuffer::with_text("wish")),
            result,
        });
    };
    delivered(&mut app, Err("the daemon is gone".into()));
    assert_eq!(app.editor.as_ref().unwrap().input.text, "wish");
    assert!(shown(&mut app, 120, 40).contains("the daemon is gone (your text is kept)"));
    app.editor = None;
    delivered(&mut app, Ok(()));
    assert!(app.editor.is_none());
    assert!(app.notice.as_deref().unwrap().contains("the planner works"));
}

#[test]
fn what_was_asked_for_shows_with_the_task() {
    let mut app = window("edit", "");
    let target = "plan:p:task:parser";
    for (id, status, text) in [(4, "open", "Read zip files"), (5, "draft", "Say why")] {
        app.view.apply(
            &json!({"seq": id, "kind": "comment", "plan_id": "p", "payload": {
            "id": id, "target": if id == 4 { target } else { "plan:p:line:1" },
            "label": "", "text": text, "status": status}}),
        );
    }
    let text = shown(&mut app, 120, 44);
    assert!(
        text.contains("Asked for") && text.contains("Read zip files"),
        "{text}"
    );
    assert!(
        text.contains("Your comment that waits on the plan goes with"),
        "{text}"
    );
    assert_eq!(
        crate::lean::tui::target_name(target),
        "Task parser in the plan"
    );
}

#[test]
fn the_words_of_the_window_can_be_pressed() {
    let mut app = window("edit", "");
    let left = MouseEventKind::Down(MouseButton::Left);
    let terminal = drawn_app(&mut app, 120, 40);
    let whole = *terminal.backend().buffer().area();
    let send = painted_at(&terminal, whole, "Enter send");
    let close = painted_at(&terminal, whole, "Esc close");
    send_mouse(&mut app, left, send);
    assert!(app.notice.as_deref().unwrap().contains("write first"));
    let terminal = drawn_app(&mut app, 120, 40);
    let moved = painted_at(&terminal, whole, "Esc close");
    assert!(moved.0 == close.0);
    send_mouse(&mut app, left, moved);
    assert!(app.editor.is_none());
}
