use super::*;

cases! {
    ui_sh_007_top_level_q => ("UI-SH-007", "top-level-q", top_level_q);
    ui_sh_007_composer_q_ctrl_c => ("UI-SH-007", "composer-q-ctrl-c", composer_q);
    ui_sh_007_plan_view_q => ("UI-SH-007", "plan-view-q", plan_view_q);
}

fn top_level_q() {
    let mut fixture = Fixture::new(|_, _| {});
    let mut tui = fixture.foreground(100, 26, Keyboard::Enhanced);
    tui.wait_text("ctrl k");
    tui.assert_active();
    tui.key(b"q");
    tui.assert_restored();
    drop(tui);
    fixture.stop();
}

fn composer_q() {
    let mut fixture = Fixture::new(|_, _| {});
    let mut tui = fixture.foreground(100, 26, Keyboard::Enhanced);
    tui.wait_text("ctrl k");
    tui.assert_active();
    tui.key(b"\x0b");
    tui.wait_text("enter send");
    tui.paste("literal-marker-");
    tui.key(b"q");
    tui.wait_text("literal-marker-q");
    assert_eq!(fixture.sent_count("literal-marker-q"), 0);
    tui.key(b"\x03");
    tui.assert_restored();
    drop(tui);
    fixture.stop();
}

fn plan_view_q() {
    let mut fixture = Fixture::new(|store, conversation| {
        let spec = json!({"id": "shell-fixture", "title": "Shell fixture task", "goal": "Check the shell", "kind":"analysis", "change_kind":"none"});
        let tasks = store
            .add_plan(conversation, std::slice::from_ref(&spec))
            .unwrap();
        let plan = &tasks[0].plan_id;
        store
            .append_event(
                conversation,
                None,
                Some(plan),
                "plan_proposed",
                &json!({
                    "plan": plan, "document": "# Foreground plan witness", "tasks": [spec]
                }),
            )
            .unwrap();
    });
    let mut tui = fixture.foreground(110, 30, Keyboard::Enhanced);
    tui.wait_text("Shell fixture task");
    tui.assert_active();
    tui.key(b"p");
    tui.wait_text("Foreground plan witness");
    tui.key(b"q");
    tui.wait_for("Plan View dismissed", |display| {
        display.find("Foreground plan witness").is_none()
            && display.find("Shell fixture task").is_some()
    });
    tui.key(b"\x03");
    tui.assert_restored();
    drop(tui);
    fixture.stop();
}
