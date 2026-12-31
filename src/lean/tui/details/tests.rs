use super::*;
use crate::lean::store::SessionInfo;
use crate::lean::tui::WorkbenchTab;

use crate::lean::tui::tests::terminal_text as screen;

#[test]
fn a_panel_without_a_terminal_says_what_it_waits_for() {
    let view = View::default();
    let mut details = Details::new("worker:t1".into());
    let mut terminal = Terminal::new(TestBackend::new(120, 20)).unwrap();
    terminal.draw(|frame| details.draw(frame, &view)).unwrap();
    assert!(screen(&terminal).contains("Attaching terminal"));
    details.native.insert(
        "worker:t1".into(),
        super::super::native_view::Snapshot {
            absent: None,
            screen: None,
            error: Some("claude exited (exit status: 1): login required".into()),
        },
    );
    terminal.draw(|frame| details.draw(frame, &view)).unwrap();
    let drawn = screen(&terminal);
    assert!(drawn.contains("login required"), "the raw failure is shown");
    details.native.clear();
    details.selected_round = Some(1);
    terminal.draw(|frame| details.draw(frame, &view)).unwrap();
    assert!(screen(&terminal).contains("t opens its session again"));
}

#[test]
fn an_attached_terminal_fills_the_session_panel() {
    let view = View::default();
    let mut details = Details::new("worker:t1".into());
    let mut terminal = Terminal::new(TestBackend::new(120, 20)).unwrap();
    // The first draw tells the panel how large its terminal may be.
    terminal.draw(|frame| details.draw(frame, &view)).unwrap();
    let area = details.native_areas[0];
    assert!(area.width > 0 && area.height > 0);
    details.native.insert(
        "worker:t1".into(),
        super::super::native_view::Snapshot {
            absent: None,
            screen: Some(crate::lean::terminal::Screen {
                handle: "h".into(),
                revision: 1,
                columns: area.width,
                rows: area.height,
                cursor: None,
                cells: "agent says hello"
                    .chars()
                    .enumerate()
                    .map(|(x, ch)| crate::lean::terminal::Cell {
                        x: x as u16,
                        y: 0,
                        text: ch.to_string(),
                        width: 1,
                        foreground: None,
                        background: None,
                        modifiers: 0,
                    })
                    .collect(),
                error: None,
            }),
            error: None,
        },
    );
    terminal.draw(|frame| details.draw(frame, &view)).unwrap();
    let drawn = screen(&terminal);
    assert!(drawn.contains("agent says hello"));
    assert!(drawn.contains("t terminal"));
}

#[test]
fn footer_numbers_match_each_keys_visible_tabs() {
    for key in [
        "worker:t1",
        "reviewer:t1",
        "auditor",
        "plan-reviewer",
        "planner",
        "orchestrator",
        "conversation",
    ] {
        for tab in tabs_for(key) {
            for width in [45, 65, 80, 120] {
                let hint = details_footer_hint_for(key, tab, width);
                assert!(
                    hint.starts_with(&format!("1–{} /", tabs_for(key).len())),
                    "{key}: {hint}"
                );
            }
            assert!(!details_footer_hint_for(key, tab, 30).contains("1–"));
        }
    }
}

fn reviewer_task(extra: Value) -> Value {
    let mut task = serde_json::json!({
        "spec": {"id": "t1", "title": "T", "acceptance_criteria":[{"id":"C1","text":"The task goal is verified"}],"goal": "g", "change_kind": "none", "kind": "analysis"},
    });
    task.as_object_mut()
        .unwrap()
        .extend(extra.as_object().unwrap().clone());
    task
}

#[test]
fn checks_show_live_progress_before_any_verdict() {
    let task = reviewer_task(serde_json::json!({
        "obligations": [
            {"id": "goal", "text": "The goal is met: g"},
            {"id": "C1", "text": "The task goal is verified"},
            {"id": "R900", "text": "Custom edited risk. How to check: inspect the edit"},
            {"id": "R901", "text": "Another pinned risk. How to check: read the source"}
        ],
        "checks": [
        {"id": "goal", "state": "settled", "status": "ok", "note": "a.rs:3"},
        {"id": "C1", "state": "checking", "status": null, "note": ""},
        {"id": "R900", "state": "checking", "status": null, "note": ""},
    ]}));
    let rows = check_rows(&task);
    // Daemon-provided projection, in order, with exact rendered text;
    // shipped-default risks that were removed from the pin are absent.
    assert_eq!(
        rows.iter().map(|row| row.id.as_str()).collect::<Vec<_>>(),
        ["goal", "C1", "R900", "R901"]
    );
    assert_eq!(
        rows[2].text,
        "Custom edited risk. How to check: inspect the edit"
    );
    assert_eq!(
        rows[3].text,
        "Another pinned risk. How to check: read the source"
    );
    assert_eq!(rows[0].state, "settled");
    assert_eq!(rows[0].note.as_deref(), Some("a.rs:3"));
    assert_eq!(rows[1].state, "checking");
    assert_eq!(rows[2].state, "checking");
    assert_eq!(rows[3].state, "pending");
}

#[test]
fn an_applicable_code_task_lists_the_hygiene_checks() {
    let mut task = reviewer_task(serde_json::json!({}));
    let ids = |task: &Value| {
        check_rows(task)
            .into_iter()
            .map(|row| row.id)
            .filter(|id| id.starts_with('H'))
            .collect::<Vec<_>>()
    };
    let texts = [crate::lean::tasks::CONTEXT_CHECK];
    assert_eq!(ids(&task), texts, "without code changes only texts");
    task["spec"]["change_kind"] = "code".into();
    task["spec"]["kind"] = "implementation".into();
    assert_eq!(ids(&task), crate::lean::tasks::HYGIENE_OBLIGATION_IDS);
}

#[test]
fn checks_fall_back_to_the_verdict_and_flag_what_it_skipped() {
    let task = reviewer_task(serde_json::json!({
    "obligations": [
        {"id": "goal", "text": "The goal is met: g"},
        {"id": "C1", "text": "The task goal is verified"},
        {"id": "R900", "text": "Custom edited risk. How to check: inspect the edit"},
        {"id": "R901", "text": "Another pinned risk. How to check: read the source"}
    ],
    "verdict": {"coverage": {
        "goal": {"status": "issue", "note": "broken"},
        "R900": {"status": "ok", "note": "checked"}
    }}}));
    let rows = check_rows(&task);
    assert_eq!(rows[0].status.as_deref(), Some("issue"));
    assert_eq!(rows[0].note.as_deref(), Some("broken"));
    assert_eq!(rows[1].state, "unaccounted");
    assert_eq!(rows[2].state, "settled");
    assert_eq!(rows[2].status.as_deref(), Some("ok"));
    assert_eq!(rows[2].note.as_deref(), Some("checked"));
    assert_eq!(
        rows[2].text,
        "Custom edited risk. How to check: inspect the edit"
    );
    assert_eq!(rows[3].state, "unaccounted");
    // Removed shipped defaults are not rebuilt from local defaults.
    assert!(
        rows.iter()
            .all(|row| row.id == "goal" || row.id == "C1" || row.id.starts_with("R9")),
        "{rows:?}"
    );
}

#[test]
fn check_rows_index_live_rows_once_preserving_obligation_order() {
    // Large catalog: goal + 120 criteria + 120 risks, in obligation order.
    let mut obligations = vec![serde_json::json!({"id": "goal", "text": "The goal is met: g"})];
    for i in 1..=120 {
        obligations
            .push(serde_json::json!({"id": format!("C{i}"), "text": format!("Criterion {i}")}));
    }
    for i in 1000..1120 {
        obligations.push(serde_json::json!({"id": format!("R{i}"), "text": format!("Risk {i}")}));
    }
    // Live rows in reverse obligation order. Even positions settle (with an
    // upper-case status to pin lower-casing); odd positions are checking.
    // C10 and R1005 are missing; an unknown id must not create a row.
    let mut checks: Vec<Value> = Vec::new();
    for (pos, entry) in obligations.iter().rev().enumerate() {
        let id = entry["id"].as_str().unwrap();
        if id == "C10" || id == "R1005" {
            continue;
        }
        if pos % 2 == 0 {
            checks.push(serde_json::json!({"id": id, "state": "settled", "status": "OK", "note": format!("settled-{id}")}));
        } else {
            checks.push(
                serde_json::json!({"id": id, "state": "checking", "status": "issue", "note": ""}),
            );
        }
    }
    checks.push(
        serde_json::json!({"id": "X999", "state": "settled", "status": "ok", "note": "unknown"}),
    );
    // Duplicate of the first live row (goal, settled): first occurrence wins.
    checks.push(serde_json::json!({"id": "goal", "state": "checking", "status": "issue", "note": "duplicate"}));
    let task = reviewer_task(serde_json::json!({
        "obligations": obligations,
        "checks": checks,
    }));
    let expected_ids: Vec<String> = std::iter::once("goal".to_owned())
        .chain((1..=120).map(|i| format!("C{i}")))
        .chain((1000..1120).map(|i| format!("R{i}")))
        .collect();
    let rows = check_rows(&task);
    assert_eq!(rows.len(), 241);
    assert_eq!(
        rows.iter().map(|row| row.id.as_str()).collect::<Vec<_>>(),
        expected_ids.iter().map(String::as_str).collect::<Vec<_>>()
    );
    for (pos, row) in rows.iter().enumerate() {
        match row.id.as_str() {
            "C10" | "R1005" => {
                assert_eq!(
                    (row.state, row.status.clone(), row.note.clone()),
                    ("pending", None, None),
                    "missing {}",
                    row.id
                );
            }
            _ if pos % 2 == 0 => {
                // Reverse-order position parity: rows whose live entry was
                // at an even reverse position settled.
                assert_eq!(row.state, "settled", "{}", row.id);
                assert_eq!(row.status.as_deref(), Some("ok"), "{}", row.id);
                assert_eq!(
                    row.note.as_deref(),
                    Some(&format!("settled-{}", row.id)[..]),
                    "{}",
                    row.id
                );
            }
            _ => {
                assert_eq!(row.state, "checking", "{}", row.id);
                assert_eq!(row.status, None, "checking discards status: {}", row.id);
                assert_eq!(row.note, None, "empty note: {}", row.id);
            }
        }
    }
    // Duplicate precedence and exact text.
    assert_eq!(rows[0].state, "settled");
    assert_eq!(rows[0].note.as_deref(), Some("settled-goal"));
    assert_eq!(rows[1].text, "Criterion 1");
    assert_eq!(rows[241 - 1].text, "Risk 1119");
}

#[test]
fn check_rows_verdict_supersedes_live_rows_and_flags_unaccounted() {
    let task = reviewer_task(serde_json::json!({
        "obligations": [
            {"id": "goal", "text": "The goal is met: g"},
            {"id": "C1", "text": "The task goal is verified"},
            {"id": "R900", "text": "Custom edited risk"}
        ],
        "checks": [
            {"id": "goal", "state": "checking", "note": "live"},
            {"id": "C1", "state": "settled", "status": "ok", "note": "live"},
            {"id": "R900", "state": "checking", "note": "live"}
        ],
        "verdict": {"coverage": {
            "goal": {"status": "ISSUE", "note": "broken"},
            "R900": {"status": "ok", "note": "checked"}
        }}
    }));
    let rows = check_rows(&task);
    assert_eq!(
        rows.iter().map(|row| row.id.as_str()).collect::<Vec<_>>(),
        ["goal", "C1", "R900"]
    );
    assert_eq!(
        (
            rows[0].state,
            rows[0].status.as_deref(),
            rows[0].note.as_deref()
        ),
        ("settled", Some("issue"), Some("broken"))
    );
    assert_eq!(
        (rows[1].state, rows[1].status.clone(), rows[1].note.clone()),
        ("unaccounted", None, None)
    );
    assert_eq!(
        (
            rows[2].state,
            rows[2].status.as_deref(),
            rows[2].note.as_deref()
        ),
        ("settled", Some("ok"), Some("checked"))
    );
}

#[test]
fn checks_with_explicit_empty_pinned_risks_show_only_goal_and_criteria() {
    let task = reviewer_task(serde_json::json!({
        "obligations": [
            {"id": "goal", "text": "The goal is met: g"},
            {"id": "C1", "text": "The task goal is verified"}
        ]
    }));
    let rows = check_rows(&task);
    assert_eq!(
        rows.iter().map(|row| row.id.as_str()).collect::<Vec<_>>(),
        ["goal", "C1"]
    );
    assert!(rows.iter().all(|row| row.state == "pending"));
}

use ratatui::Terminal;
use ratatui::backend::TestBackend;

#[test]
fn ac_copy_01_tab_names_preserved_and_windowed_when_narrow() {
    // Wide: 100 columns -> all tabs rendered
    let line = format_tabs("orchestrator", 0, 100);
    let rendered: String = line.spans.iter().map(|s| s.content.as_ref()).collect();
    for tab in tabs_for("orchestrator") {
        let tab = tab_name("orchestrator", tab);
        assert!(rendered.contains(tab), "missing tab {tab} in {rendered}");
    }
    assert!(rendered.contains("Conversation") && !rendered.contains("Checks"));

    // Narrow: 50 columns -> active tab still visible
    let line = format_tabs("worker:t1", CONVERSATION, 50);
    let rendered: String = line.spans.iter().map(|s| s.content.as_ref()).collect();
    assert!(
        rendered.contains("[Conversation]"),
        "active tab Conversation missing in {rendered}"
    );
}

#[test]
fn tab_window_keeps_the_active_tab_visible_at_minimum_width() {
    let line = format_tabs("worker:t1", CONVERSATION, 12);
    let rendered: String = line
        .spans
        .iter()
        .map(|span| span.content.as_ref())
        .collect();
    assert!(
        rendered.contains("[Conversation]"),
        "active tab missing: {rendered}"
    );
}

#[test]
fn details_footer_hints_prioritized_by_width() {
    // CONVERSATION tab
    assert!(details_footer_hint(CONVERSATION, 100).contains("v changes"));
    assert!(!details_footer_hint(CONVERSATION, 30).contains("v changes"));
    assert!(details_footer_hint(CONVERSATION, 30).contains("Esc"));

    // Other tabs
    assert!(details_footer_hint(0, 100).contains("PgUp/PgDn"));
    assert!(!details_footer_hint(0, 40).contains("PgUp/PgDn"));
    assert!(details_footer_hint(0, 40).contains("Esc"));
}

#[test]
fn planner_plan_preview_tracks_submitted_and_published_versions() {
    let mut view = View::default();
    let mut details = Details::new("planner".into());
    details.switch_tab(CONVERSATION);
    let mut terminal = Terminal::new(TestBackend::new(80, 16)).unwrap();
    terminal.draw(|frame| details.draw(frame, &view)).unwrap();
    assert!(screen(&terminal).contains("No retained conversation history"));
    view.apply(&serde_json::json!({"seq":1,"turn_id":"p","kind":"turn_started","payload":{"role":"planner"}}));
    let draft = |seq, document| {
        serde_json::json!({
            "seq":seq, "turn_id":"p", "kind":"agent_final", "payload":{
                "text":serde_json::json!({"type":"plan","document":document,"tasks":[]}).to_string()
            }
        })
    };
    view.apply(&draft(2, "# First draft"));
    terminal.draw(|frame| details.draw(frame, &view)).unwrap();
    assert!(screen(&terminal).contains("First draft"));
    assert!(view.plan_doc.is_empty());
    view.apply(&draft(3, "# Updated draft"));
    terminal.draw(|frame| details.draw(frame, &view)).unwrap();
    let drawn = screen(&terminal);
    assert!(drawn.contains("Updated draft"));
    assert!(!drawn.contains("First draft"));
    view.apply(
        &serde_json::json!({"seq":4,"kind":"plan_proposed","payload":{
            "plan":"plan1","document":"# Published plan","tasks":[]
        }}),
    );
    terminal.draw(|frame| details.draw(frame, &view)).unwrap();
    let drawn = screen(&terminal);
    assert!(drawn.contains("Published plan"));
    assert!(drawn.contains("Current plan"));
    assert!(!drawn.contains("Updated draft"));
    for (width, height) in [(11, 4), (2, 2)] {
        let mut tiny = Terminal::new(TestBackend::new(width, height)).unwrap();
        tiny.draw(|frame| details.draw(frame, &view)).unwrap();
    }
}

#[test]
fn details_empty_states() {
    let view = View::default();
    let mut details = Details::new("worker:t1".into());

    details.tab = CONVERSATION;
    let lines = details.lines(&view);
    assert!(
        lines
            .iter()
            .any(|(_, text)| text.contains("No retained conversation history"))
    );
}

#[test]
fn details_draw_on_tiny_terminals() {
    let view = View::default();
    let mut details = Details::new("orchestrator".into());

    // 60x12 guard floor
    let backend = TestBackend::new(60, 12);
    let mut terminal = Terminal::new(backend).unwrap();
    terminal
        .draw(|frame| {
            details.draw(frame, &view);
        })
        .unwrap();

    // 10x4 tiny terminal (must not panic)
    let backend = TestBackend::new(10, 4);
    let mut terminal = Terminal::new(backend).unwrap();
    terminal
        .draw(|frame| {
            details.draw(frame, &view);
        })
        .unwrap();

    // 2x2 extreme tiny terminal (must not panic)
    let backend = TestBackend::new(2, 2);
    let mut terminal = Terminal::new(backend).unwrap();
    terminal
        .draw(|frame| {
            details.draw(frame, &view);
        })
        .unwrap();
}

#[test]
fn each_agent_has_only_the_tabs_that_mean_something_for_it() {
    let names = |key: &str| -> Vec<&str> {
        tabs_for(key)
            .into_iter()
            .map(|tab| tab_name(key, tab))
            .collect()
    };
    assert_eq!(names("worker:t1"), ["Worker", "Conversation"]);
    assert_eq!(names("reviewer:t1"), ["Reviewer", "Conversation", "Checks"]);
    for key in ["auditor", "plan-reviewer", "conversation", "planner"] {
        assert_eq!(names(key), ["Overview", "Conversation"]);
    }

    for key in ["worker:t1", "reviewer:t1"] {
        let mut details = Details::new(key.into());
        let tabs = tabs_for(key);
        assert_eq!(details.tab, tabs[0]);
        assert_eq!(details.session_keys(), [key]);
        for tab in tabs.iter().skip(1).chain(tabs.first()) {
            details.switch_tab(details.neighbour_tab(1));
            assert_eq!(details.tab, *tab);
        }
        details.switch_tab(details.neighbour_tab(-1));
        assert_eq!(details.tab, *tabs.last().unwrap());
        for (n, tab) in tabs.iter().enumerate() {
            assert_eq!(details.nth_tab(n), Some(*tab));
        }
        assert_eq!(details.nth_tab(tabs.len()), None);
        let hidden = PLAN;
        details.switch_tab(hidden);
        assert_eq!(
            details.tab,
            *tabs.last().unwrap(),
            "hidden tabs cannot be selected"
        );
        let rendered = format_tabs(key, tabs[0], 120)
            .spans
            .iter()
            .map(|span| span.content.to_string())
            .collect::<String>();
        assert!(!rendered.contains(if key.starts_with("worker:") {
            "Reviewer"
        } else {
            "Worker"
        }));
    }
}

#[test]
fn switching_roles_preserves_round_and_each_roles_search() {
    let mut details = Details::new("worker:t1".into());
    details.task_uuid = Some("uuid".into());
    details.selected_round = Some(2);
    details.query = "worker query".into();
    details.scroll = 8;
    details.fetch_in_flight = true;
    details.switch_role();
    assert!(!details.fetch_in_flight);
    assert_eq!(details.key, "reviewer:t1");
    assert_eq!(details.tab, REVIEWER);
    assert_eq!(details.selected_round, Some(2));
    assert!(details.query.is_empty());
    details.query = "reviewer query".into();
    details.switch_role();
    assert_eq!(details.key, "worker:t1");
    assert_eq!(details.tab, 0);
    assert_eq!(details.query, "worker query");
    assert_eq!(details.scroll, 8);
    details.switch_key("reviewer:t2".into());
    assert_eq!(details.tab, REVIEWER);
    assert_eq!(details.session_keys(), ["reviewer:t2"]);
}

#[test]
fn reviewers_show_their_latest_verdict_in_conversation() {
    let mut view = View::default();
    view.reviews
        .insert("auditor".into(), vec!["✗ failed: missing tests".into()]);
    let mut details = Details::new("auditor".into());
    details.switch_tab(CONVERSATION);
    let shown: Vec<String> = details.lines(&view).into_iter().map(|(_, l)| l).collect();
    assert!(shown.iter().any(|line| line == "✗ failed: missing tests"));
    details.switch_tab(0);
    assert!(
        details
            .lines(&view)
            .iter()
            .all(|(_, line)| !line.contains("missing tests"))
    );
    let mut empty = Details::new("plan-reviewer".into());
    empty.switch_tab(CONVERSATION);
    assert!(
        empty.lines(&View::default())[0]
            .1
            .contains("No retained conversation history")
    );
}

#[test]
fn every_agent_shows_its_own_report_in_conversation() {
    let roles = [
        "orchestrator",
        "planner",
        "plan-reviewer",
        "auditor",
        "comment-orchestrator",
        "worker:t1",
        "reviewer:t1",
    ];
    let state = tempfile::tempdir().unwrap();
    for key in roles {
        let mut details = Details::new(key.into());
        assert_eq!(details.nth_tab(1), Some(CONVERSATION), "{key}");
        details.switch_tab(CONVERSATION);
        let mut builder = super::super::document::Builder::new(state.path()).unwrap();
        builder
            .append("", |sink| sink("Own result: café 👩‍💻"))
            .unwrap();
        let own = builder.finish().unwrap();
        let mut other = super::super::document::Builder::new(state.path()).unwrap();
        other
            .append("", |sink| sink("Another agent's report"))
            .unwrap();
        if key.starts_with("reviewer:") {
            details
                .documents
                .insert("result".into(), other.finish().unwrap());
            details.documents.insert("reviewer_result".into(), own);
        } else {
            details.documents.insert("result".into(), own);
        }
        let view = View::default();
        let mut terminal = Terminal::new(TestBackend::new(100, 20)).unwrap();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(120);
        loop {
            terminal.draw(|frame| details.draw(frame, &view)).unwrap();
            let shown = screen(&terminal);
            if shown.contains("Own result: café") {
                assert!(!shown.contains("Another agent's report"));
                break;
            }
            assert!(std::time::Instant::now() < deadline, "{key}: {shown}");
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
    }
}

#[test]
fn result_documents_are_individually_selectable_and_readable_in_the_session() {
    let state = tempfile::tempdir().unwrap();
    let mut details = Details::new("orchestrator".into());
    details.switch_tab(CONVERSATION);
    let mut result = super::super::document::Builder::new(state.path()).unwrap();
    result
        .append("Session response\n", |sink| sink("Original answer"))
        .unwrap();
    details
        .documents
        .insert("result".into(), result.finish().unwrap());
    for (id, path, text) in [
        ("one", "brief.md", "First output: café"),
        ("two", "notes.txt", "Second output: 👩‍💻"),
    ] {
        let mut builder = super::super::document::Builder::new(state.path()).unwrap();
        builder
            .append(&format!("{path}\n"), |sink| sink(text))
            .unwrap();
        details
            .documents
            .insert(format!("result_document:{id}"), builder.finish().unwrap());
    }
    details.rebuild_result_index();
    let view = View::default();
    let mut terminal = Terminal::new(TestBackend::new(100, 20)).unwrap();
    // Each document is laid out in its own background thread, in any order.
    let mut wait_for = |details: &mut Details, expected: [&str; 3]| {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(120);
        loop {
            terminal.draw(|frame| details.draw(frame, &view)).unwrap();
            let shown = screen(&terminal);
            if expected.iter().all(|text| shown.contains(text)) {
                break;
            }
            assert!(
                std::time::Instant::now() < deadline,
                "missing one of {expected:?}: {shown}"
            );
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
    };
    wait_for(
        &mut details,
        ["First output: café", "brief.md", "Original answer"],
    );
    details.change_result_document(1);
    wait_for(
        &mut details,
        ["Second output:", "notes.txt", "Original answer"],
    );
}

#[test]
fn result_document_loading_state_keeps_document_navigation_visible() {
    let mut details = Details::new("orchestrator".into());
    details.switch_tab(CONVERSATION);
    details.task = Some(serde_json::json!({
        "_result_documents": [
            {"id": "one", "path": "brief.md"},
            {"id": "two", "path": "notes.txt"},
        ],
    }));
    details.rebuild_result_index();
    let selected = details.selected_result_document.clone().unwrap();
    details.result_loading = Some((selected, details.result_selection_generation, 0));

    let mut terminal = Terminal::new(TestBackend::new(140, 16)).unwrap();
    terminal
        .draw(|frame| details.draw(frame, &View::default()))
        .unwrap();
    let shown = screen(&terminal);
    assert!(shown.contains("Loading result document"), "{shown}");
    assert!(shown.contains("Alt+←/→ attachments"), "{shown}");
}

#[test]
fn workbench_summary_and_conversation_keep_independent_scroll_and_search() {
    let mut details = Details::new("conversation".into());
    details.scroll = 7;
    details.query = "summary filter".into();
    details.prepare_workbench_details(
        Some(crate::lean::tui::WorkbenchTab::Summary),
        crate::lean::tui::WorkbenchTab::Conversation,
    );
    assert_eq!(details.scroll, 0);
    assert!(details.query.is_empty());
    details.scroll = 3;
    details.query = "conversation filter".into();
    details.prepare_workbench_details(
        Some(crate::lean::tui::WorkbenchTab::Conversation),
        crate::lean::tui::WorkbenchTab::Summary,
    );
    assert_eq!(details.scroll, 7);
    assert_eq!(details.query, "summary filter");
    details.prepare_workbench_details(
        Some(crate::lean::tui::WorkbenchTab::Summary),
        crate::lean::tui::WorkbenchTab::Conversation,
    );
    assert_eq!(details.scroll, 3);
    assert_eq!(details.query, "conversation filter");
}

#[test]
fn result_index_membership_scales_across_metadata_and_cached_documents() {
    let state = tempfile::tempdir().unwrap();
    let mut builder = super::super::document::Builder::new(state.path()).unwrap();
    builder.append("cached", |_| Ok(())).unwrap();
    let document = builder.finish().unwrap();
    let mut details = Details::new("orchestrator".into());
    details.task = Some(serde_json::json!({
        "_result_documents": (0..3_000).map(|index| serde_json::json!({
            "id": format!("metadata-{index:04}"), "path": "result.md"
        })).collect::<Vec<_>>(),
    }));
    for index in 0..3_000 {
        details.documents.insert(
            format!("result_document:cached-{index:04}"),
            document.clone(),
        );
    }
    details.rebuild_result_index();
    assert_eq!(details.visible_result_keys().len(), 6_000);
    assert!(details.has_result_key("result_document:metadata-2999"));
    assert!(details.has_result_key("result_document:cached-2999"));
    assert!(!details.has_result_key("result_document:missing"));
}

#[test]
fn task_refresh_keeps_open_documents_still_present_in_metadata() {
    let state = tempfile::tempdir().unwrap();
    let mut builder = super::super::document::Builder::new(state.path()).unwrap();
    builder.append("cached", |_| Ok(())).unwrap();
    let cached = builder.finish().unwrap();
    let mut details = Details::new("orchestrator".into());
    details.documents.insert("result".into(), cached.clone());
    details
        .documents
        .insert("result_document:kept".into(), cached.clone());
    details
        .documents
        .insert("result_document:removed".into(), cached);
    details.load_task(serde_json::json!({
        "_result_documents": [{"id":"kept","path":"kept.md"},{"id":"new","path":"new.md"}],
    }));
    assert!(details.documents.contains_key("result"));
    assert!(details.documents.contains_key("result_document:kept"));
    assert!(!details.documents.contains_key("result_document:removed"));
    assert!(details.has_result_key("result_document:new"));
    details.load_documents(Default::default());
    assert!(!details.documents.contains_key("result"));
    assert!(details.documents.contains_key("result_document:kept"));
}

#[test]
fn session_snapshot_loads_result_artifact_from_session_api_for_display() {
    use serde_json::json;
    use std::os::unix::net::UnixListener;

    let state = tempfile::tempdir().unwrap();
    let listener = UnixListener::bind(crate::lean::daemon::socket(state.path())).unwrap();
    let seen = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let server_seen = std::sync::Arc::clone(&seen);
    let server = std::thread::spawn(move || {
        loop {
            let (mut stream, _) = listener.accept().unwrap();
            let envelope: serde_json::Value =
                crate::transport::read(&mut std::io::BufReader::new(stream.try_clone().unwrap()))
                    .unwrap()
                    .unwrap();
            let request = &envelope["request"];
            let op = request["op"].as_str().unwrap().to_owned();
            server_seen.lock().unwrap().push(op.clone());
            let data = match op.as_str() {
                "sessions" => {
                    json!([{"turn_id":"turn-1","role":"orchestrator","status":"completed"}])
                }
                "session_events" => json!({"events":[],"has_more":false}),
                "result_documents" => {
                    json!([{"id":"doc-1","path":"brief.md","source_commit":"abcdef123456"}])
                }
                "result_document_content" => {
                    assert_eq!(request["id"], "doc-1");
                    json!({"text":"Deliverable loaded through the session API: café 👩‍💻","next_offset":45,"done":true})
                }
                other => panic!("unexpected session request {other}"),
            };
            crate::transport::write(&mut stream, &json!({"data":data,"error":null})).unwrap();
            if op == "result_document_content" {
                break;
            }
        }
    });

    let client = crate::lean::daemon::Client::at(state.path());
    let snapshot =
        crate::lean::tui::inspection::run_snapshot(&client, "conversation-1", "orchestrator", None)
            .unwrap();
    assert_eq!(snapshot.task["_result_documents"][0]["id"], "doc-1");
    assert!(
        snapshot.documents.is_empty(),
        "the run has no submitted report"
    );
    assert!(
        !seen
            .lock()
            .unwrap()
            .contains(&"result_document_content".to_owned()),
        "metadata snapshot must not request unopened artifact content"
    );
    let (updates, receiver) = crate::lean::tui::update_channel(8);
    let mut app = crate::lean::tui::tests::test_app();
    app.client = client;
    app.conversation = "conversation-1".into();
    app.updates = updates;
    app.task_request_id = 1;
    let mut details = Details::new("orchestrator".into());
    details.switch_tab(CONVERSATION);
    app.details = Some(details);
    let round = snapshot.task["round"].as_u64().unwrap_or(0);
    app.apply_update(crate::lean::tui::Update::Task {
        conversation: app.conversation_key("conversation-1"),
        plan: None,
        generation: app.generation,
        request_id: 1,
        key: "orchestrator".into(),
        round,
        task: snapshot.task,
        documents: snapshot.documents,
    });
    assert_eq!(
        app.details
            .as_ref()
            .and_then(|details| details.selected_result_document.as_deref()),
        Some("result_document:doc-1"),
        "the visible artifact is selected when metadata arrives"
    );
    let update = receiver
        .recv_timeout(std::time::Duration::from_secs(120))
        .unwrap();
    app.apply_update(update);
    server.join().unwrap();
    let seen = seen.lock().unwrap();
    assert!(seen.contains(&"result_documents".to_owned()));
    assert!(seen.contains(&"result_document_content".to_owned()));

    let details = app.details.as_mut().unwrap();
    assert!(details.documents.contains_key("result_document:doc-1"));
    let view = View::default();
    let mut terminal = Terminal::new(TestBackend::new(100, 20)).unwrap();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(120);
    loop {
        terminal.draw(|frame| details.draw(frame, &view)).unwrap();
        let shown = screen(&terminal);
        if shown.contains("Deliverable loaded through the session API: café") {
            assert!(shown.contains("brief.md"), "{shown}");
            break;
        }
        assert!(std::time::Instant::now() < deadline, "{shown}");
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
}

#[test]
fn result_document_replies_are_scoped_to_the_current_conversation_and_selection() {
    let state = tempfile::tempdir().unwrap();
    let mut builder = super::super::document::Builder::new(state.path()).unwrap();
    builder
        .append("", |sink| sink("foreign stale body"))
        .unwrap();
    let stale_document = builder.finish().unwrap();

    let mut app = crate::lean::tui::tests::test_app();
    app.conversation = "current-conversation".into();
    app.generation = 4;
    let mut details = Details::new("orchestrator".into());
    details.selected_result_document = Some("result_document:doc-current".into());
    details.result_selection_generation = 3;
    details.result_loading = Some(("result_document:doc-current".into(), 3, 4));
    details.result_metadata.insert(
        "result_document:doc-current".into(),
        serde_json::json!({"id":"doc-current","path":"current.md"}),
    );
    app.details = Some(details);

    app.apply_update(crate::lean::tui::Update::ResultDocument {
        conversation: app.conversation_key("previous-conversation"),
        generation: 3,
        key: "orchestrator".into(),
        selection: 3,
        id: "result_document:doc-current".into(),
        result: Ok(stale_document.clone()),
    });
    app.apply_update(crate::lean::tui::Update::ResultDocument {
        conversation: app.conversation_key("current-conversation"),
        generation: 4,
        key: "orchestrator".into(),
        selection: 2,
        id: "result_document:doc-current".into(),
        result: Ok(stale_document),
    });
    let details = app.details.as_ref().unwrap();
    assert!(
        details
            .documents
            .contains_key("result_document:doc-current")
    );
    assert_eq!(details.result_loading.as_ref().unwrap().1, 3);
    app.details
        .as_mut()
        .unwrap()
        .documents
        .remove("result_document:doc-current");

    app.apply_update(crate::lean::tui::Update::ResultDocument {
        conversation: app.conversation_key("current-conversation"),
        generation: 4,
        key: "orchestrator".into(),
        selection: 3,
        id: "result_document:doc-current".into(),
        result: Err("artifact was removed".into()),
    });
    let details = app.details.as_ref().unwrap();
    assert!(details.result_loading.is_none());
    assert_eq!(
        details
            .result_error
            .as_ref()
            .map(|(_, error)| error.as_str()),
        Some("artifact was removed")
    );
    assert!(
        !details
            .documents
            .contains_key("result_document:doc-current")
    );
    let mut details = app.details.take().unwrap();
    details.switch_tab(CONVERSATION);
    details.result_index = vec!["result_document:doc-current".into()];
    let mut terminal = Terminal::new(TestBackend::new(80, 12)).unwrap();
    terminal
        .draw(|frame| details.draw(frame, &View::default()))
        .unwrap();
    assert!(screen(&terminal).contains("artifact was removed"));
}

#[test]
fn the_record_of_a_task_before_its_first_round_is_not_a_round() {
    let mut details = Details::new("worker:t1".into());
    details.load_task(serde_json::json!({
        "round": 1,
        "_rounds": [{"round": 0, "status": "continued"}, {"round": 1, "status": "approved"}],
    }));
    assert_eq!(details.available_rounds, vec![1]);
    // A task not started yet still has its round 0.
    details.load_task(serde_json::json!({
        "round": 0,
        "_rounds": [{"round": 0, "status": "queued"}],
    }));
    assert_eq!(details.available_rounds, vec![0]);
}

#[test]
fn the_footer_hint_fits_beside_the_tab_numbers_and_offers_rounds_to_tasks_and_planning_families() {
    for (key, rounds) in [
        ("worker:t1", true),
        ("planning-analysis", true),
        ("planning-ui_design:consultation", true),
        ("planning-research", false),
        ("orchestrator", false),
        ("conversation", false),
    ] {
        for tab in tabs_for(key) {
            for width in 30..140 {
                let hint = details_footer_hint_for(key, tab, width);
                assert!(
                    unicode_width::UnicodeWidthStr::width(hint.as_str()) <= width,
                    "{key} {tab} {width}: {hint}"
                );
                assert!(
                    hint.ends_with("Esc") || hint.ends_with("Esc back"),
                    "{hint}"
                );
                assert!(!hint.contains("rounds") || rounds, "{key}: {hint}");
                assert!(key != "conversation" || !hint.contains(" m "), "{hint}");
                assert!(
                    hint.contains("rounds") || !rounds || width < 72,
                    "{key}: {hint}"
                );
            }
        }
    }
}

#[test]
fn typed_workbench_tabs_ignore_the_standalone_selection_and_keep_role_identity() {
    use crate::lean::tui::WorkbenchTab;
    for key in ["worker:t1", "reviewer:t1", "conversation"] {
        let mut details = Details::new(key.into());
        let mut previous = None;
        for (index, tab) in [
            WorkbenchTab::Summary,
            WorkbenchTab::Conversation,
            WorkbenchTab::Pty,
            WorkbenchTab::Checks,
            WorkbenchTab::Diff,
        ]
        .into_iter()
        .enumerate()
        {
            // A caller of the legacy API may retain a different integer. It
            // must not decide Workbench records, selection or document fetch.
            details.tab = PLAN;
            details.prepare_workbench_details(previous, tab);
            assert_eq!(details.content_tab(), Some(tab));
            assert_eq!(details.session_keys(), vec![key]);
            assert!(details.selected_check().is_none());
            details.scroll = index + 1;
            details.query = format!("{key} {tab:?} 👩‍💻");
            previous = Some(tab);
        }
        details.save_current_tab();
        details.query.clear();
        details.scroll = 0;
        details.restore_current_tab();
        assert_eq!(details.scroll, 5);
        assert_eq!(details.query, format!("{key} Diff 👩‍💻"));
        assert!(details.scroll_memory.is_empty());
        for tab in [
            WorkbenchTab::Summary,
            WorkbenchTab::Conversation,
            WorkbenchTab::Pty,
            WorkbenchTab::Checks,
            WorkbenchTab::Diff,
        ] {
            details.prepare_workbench_details(None, tab);
            assert_eq!(details.query, format!("{key} {tab:?} 👩‍💻"));
        }
        details.switch_tab(CONVERSATION);
        assert_eq!(details.content_tab(), Some(WorkbenchTab::Conversation));
    }
}

#[test]
fn reviewer_summary_displays_accepted_pending_and_issue_checks() {
    let mut details = Details::new("reviewer:t1".into());
    details.prepare_workbench_details(None, crate::lean::tui::WorkbenchTab::Summary);
    assert_eq!(
        details.content_tab(),
        Some(crate::lean::tui::WorkbenchTab::Summary)
    );
    details.load_task(reviewer_task(serde_json::json!({"checks":[
        {"id":"goal","state":"settled","status":"ok","note":"Verified goal"},
        {"id":"C1","state":"settled","status":"issue","note":"Missing test"}
    ]})));
    assert!(details.shows_checks());
    assert_eq!(details.selected_check().as_deref(), Some("goal"));
    let mut view = View::default();
    view.tasks.push(super::super::view::TaskRow {
        id: "t1".into(),
        ..Default::default()
    });
    details.load_task(reviewer_task(serde_json::json!({})));
    let pending = details
        .lines(&view)
        .into_iter()
        .map(|(_, line)| line)
        .collect::<Vec<_>>()
        .join("\n");
    assert!(pending.starts_with("0/"), "{pending}");
    for row in check_rows(details.task.as_ref().unwrap()) {
        assert!(
            pending.contains(&row.id) && pending.contains(&row.text),
            "{pending}"
        );
        assert_eq!(row.state, "pending");
    }
    assert!(pending.contains("all required checks are listed below"));
    details.load_task(reviewer_task(serde_json::json!({"checks":[
        {"id":"goal","state":"settled","status":"ok","note":"Verified goal"},
        {"id":"C1","state":"settled","status":"issue","note":"Missing test"}
    ]})));

    let text = details
        .records(&view)
        .iter()
        .map(|record| record.search_text.as_str())
        .collect::<Vec<_>>()
        .join("\n");
    assert!(
        text.contains("1 accepted") && text.contains("1 with issues"),
        "{text}"
    );
    assert!(
        text.contains("Verified goal")
            && text.contains("Missing test")
            && text.contains("not checked yet"),
        "{text}"
    );
    let coverage = check_rows(details.task.as_ref().unwrap())
        .into_iter()
        .map(|row| {
            (
                row.id.clone(),
                serde_json::json!({"status":"ok", "note":format!("Final evidence {}", row.id)}),
            )
        })
        .collect::<serde_json::Map<_, _>>();
    details.load_task(reviewer_task(serde_json::json!({
        "checks":[{"id":"goal","state":"checking","note":"Old live evidence"}],
        "verdict":{"approved":true,"coverage":coverage,
            "findings":[{"severity":"low","issue":"Review note café 👩‍💻","where":"a.rs:3"}]}
    })));
    let final_text = details
        .lines(&view)
        .into_iter()
        .map(|(_, line)| line)
        .collect::<Vec<_>>()
        .join("\n");
    assert!(!final_text.contains("Review note café 👩‍💻"), "{final_text}");
    assert_eq!(final_text.matches("Final evidence goal").count(), 1);
    assert!(!final_text.contains("Old live evidence") && !final_text.contains("not checked yet"));
    let report = details
        .project_dialogue_entries(&view)
        .iter()
        .map(|record| record.search_text.as_str())
        .collect::<Vec<_>>()
        .join("\n");
    assert!(
        report.contains("minor notes")
            && report.contains("a.rs:3")
            && report.contains("Review note café 👩‍💻"),
        "{report}"
    );
    for row in check_rows(details.task.as_ref().unwrap()) {
        assert_eq!(row.state, "settled");
        assert_eq!(row.status.as_deref(), Some("ok"));
    }
    let mut rejected = details.task.clone().unwrap();
    rejected["verdict"]["approved"] = serde_json::json!(false);
    rejected["verdict"]["findings"] = serde_json::json!([]);
    rejected["verdict"]["coverage"]["goal"] =
        serde_json::json!({"status":"issue","note":"Goal needs repair"});
    details.load_task(rejected);
    let rejected_text = details
        .lines(&view)
        .into_iter()
        .map(|(_, line)| line)
        .collect::<Vec<_>>()
        .join("\n");
    assert!(rejected_text.contains("1 with issues") && rejected_text.contains("Goal needs repair"));
    assert!(!rejected_text.contains("reviewer approved"));
    assert_eq!(
        check_rows(details.task.as_ref().unwrap())[0]
            .status
            .as_deref(),
        Some("issue")
    );
}

#[test]
fn first_session_run_is_available_as_round_zero_but_pre_task_round_is_hidden() {
    let metadata = serde_json::json!({"round":1,"_rounds":[{"round":0},{"round":1}]});
    let mut orchestrator = Details::new("orchestrator".into());
    orchestrator.load_task(metadata.clone());
    assert_eq!(orchestrator.available_rounds, [0, 1]);
    let mut worker = Details::new("worker:t1".into());
    worker.load_task(metadata);
    assert_eq!(worker.available_rounds, [1]);
}

fn switched_session(
    id: &str,
    role: &str,
    profile: &str,
    provider: &str,
    switched_to: Option<&str>,
) -> SessionInfo {
    let status = if switched_to.is_some() {
        "failed"
    } else {
        "running"
    };
    SessionInfo {
        turn_id: id.into(),
        plan_id: None,
        role: role.into(),
        provider: provider.into(),
        session_id: None,
        status: status.into(),
        error: None,
        upto_message: 0,
        started_ms: 0,
        finished_ms: None,
        pid: None,
        profile: Some(profile.into()),
        switched_to: switched_to.map(Into::into),
    }
}

fn info_text(details: &mut Details, view: &View) -> String {
    details.workbench_tab = Some(WorkbenchTab::Pty);
    details.show_info = true;
    details
        .records(view)
        .iter()
        .flat_map(|record| record.lines.iter().map(|(_, line)| line.as_str()))
        .collect::<Vec<_>>()
        .join("\n")
}

#[test]
fn agent_details_name_the_profile_that_ran_and_each_switched_turn() {
    use serde_json::json;

    let mut view = View::default();
    for event in [
        json!({"seq":1,"kind":"plan_proposed","payload":{"plan":"p","tasks":[
            {"id":"t1","title":"Task","change_kind":"code"},
            {"id":"t2","title":"Other","change_kind":"code"}]}}),
        json!({"seq":2,"kind":"task","payload":{"id":"t1","task":"uuid1","status":"working","round":1}}),
        json!({"seq":3,"kind":"task","payload":{"id":"t2","task":"uuid2","status":"working","round":1}}),
        json!({"seq":4,"turn_id":"blocked","kind":"turn_queued","payload":{"role":"worker:uuid1","provider":"claude"}}),
        json!({"seq":5,"turn_id":"blocked","kind":"turn_finished","payload":{"role":"worker:uuid1","status":"failed","switched_to":"next"}}),
        json!({"seq":6,"turn_id":"blocked","kind":"agent_switched","payload":{
            "role":"worker:uuid1","from_profile":"opus","from_provider":"claude",
            "to_profile":"sonnet","to_provider":"codex","cause":"cli_missing",
            "reason":"claude: command not found","to_turn":"next","launched":false}}),
        json!({"seq":7,"turn_id":"next","kind":"turn_started","payload":{"role":"worker:uuid1","provider":"codex","model":"gpt"}}),
    ] {
        view.apply(&event);
    }
    let turns = json!([
        {"turn_id":"blocked","role":"worker:uuid1","status":"failed","profile":"opus","provider":"claude","switched_to":"next"},
        {"turn_id":"judged","role":"reviewer:uuid1","status":"done","profile":"judge","provider":"gemini"},
        {"turn_id":"next","role":"worker:uuid1","status":"running","profile":"sonnet","provider":"codex"}
    ]);
    let mut from_round = Details::new("worker:t1".into());
    from_round.task = Some(json!({"id":"uuid1","round":1,"turns":turns}));
    let mut from_sessions = Details::new("worker:t1".into());
    from_sessions.sessions = vec![
        switched_session("blocked", "worker:uuid1", "opus", "claude", Some("next")),
        switched_session("next", "worker:uuid1", "sonnet", "codex", None),
        switched_session("judged", "reviewer:uuid1", "judge", "gemini", None),
        switched_session(
            "far",
            "worker:uuid2",
            "elsewhere",
            "claude",
            Some("farther"),
        ),
    ];
    for mut details in [from_round, from_sessions] {
        let text = info_text(&mut details, &view);
        for expected in [
            "CLI: codex · model gpt",
            "Profile: sonnet",
            "opus (claude): switched to another agent",
            "sonnet (codex): running",
        ] {
            assert!(text.contains(expected), "{expected:?} missing from {text}");
        }
        for other in ["judge", "elsewhere"] {
            assert!(!text.contains(other), "{other:?} listed in {text}");
        }
    }
}

#[test]
fn run_agent_details_keep_switched_attempts_after_the_run_snapshot_loads() {
    use serde_json::json;

    let view = View::default();
    let runs = json!([
        {"turn_id":"blocked","role":"orchestrator","status":"failed","profile":"opus","provider":"claude","switched_to":"next"},
        {"turn_id":"next","role":"orchestrator","status":"done","profile":"sonnet","provider":"codex"}
    ]);
    let mut details = Details::new("orchestrator".into());
    details.load_task(json!({"round":1,"turns":[runs[1]],"_runs":runs}));
    let text = info_text(&mut details, &view);
    for expected in [
        "opus (claude): switched to another agent",
        "sonnet (codex): done",
    ] {
        assert!(text.contains(expected), "{expected:?} missing from {text}");
    }
}

/// The Summary of the agent `role`, which has a fixed list of checks, and that
/// list as the session's snapshot brings it.
fn fixed_checks_summary(role: &str) -> (Details, Value) {
    let obligations = crate::lean::tasks::fixed_obligations(role)
        .unwrap()
        .into_iter()
        .map(|(id, text)| serde_json::json!({"id": id, "text": text}))
        .collect();
    let mut details = Details::new(role.into());
    details.prepare_workbench_details(None, WorkbenchTab::Summary);
    (details, obligations)
}

#[test]
fn the_auditors_summary_tells_when_its_approval_did_not_count() {
    let (mut details, obligations) = fixed_checks_summary(super::super::view::AUDITOR);
    let covered: serde_json::Map<_, _> = obligations
        .as_array()
        .unwrap()
        .iter()
        .map(|check| {
            let id = check["id"].as_str().unwrap().to_owned();
            (id, serde_json::json!({"status": "ok", "note": "Ran it"}))
        })
        .collect();
    details.load_task(serde_json::json!({"obligations": obligations, "_run": "t",
        "turns": [{"status": "done"}],
        "verdict": {"approved": true, "findings": [], "coverage": covered}}));
    let mut view = View::default();
    let mut shown = |view: &View| {
        let lines = details.lines(view).into_iter().map(|(_, line)| line);
        lines.collect::<Vec<_>>().join("\n")
    };
    let text = shown(&view);
    assert!(text.contains("✓ verdict: no issues"), "{text}");
    assert!(text.contains("approved without notes"), "{text}");

    let audit = |payload: Value| serde_json::json!({"seq": 1, "kind": "audit", "payload": payload});
    view.apply(&audit(serde_json::json!({"approved": false, "findings": [
        {"severity": "high", "issue": "Tasks in plan were not approved: t2: failed", "where": "plan"}
    ]})));
    let text = shown(&view);
    assert!(text.contains("⚠ verdict: issues found"), "{text}");
    assert!(text.contains("t2: failed (plan)"), "{text}");
    assert!(text.contains("6/6 checks settled · 6 accepted"), "{text}");

    let mut changed = audit(serde_json::json!({"error": "files changed during final audit"}));
    changed["seq"] = 2.into();
    view.apply(&changed);
    let text = shown(&view);
    let refused = "This audit does not count: files changed during final audit";
    assert!(text.contains(refused), "{text}");
}

#[test]
fn the_plan_reviewer_and_the_auditor_list_what_they_check_and_what_they_found() {
    let mut view = View::default();
    let shown = |details: &mut Details, view: &View, task: Value| {
        details.load_task(task);
        let lines = details.lines(view).into_iter().map(|(_, line)| line);
        lines.collect::<Vec<_>>().join("\n")
    };
    for (role, first, checks, title) in [
        (
            super::super::view::PLAN_REVIEWER,
            "P1",
            7,
            "Scope coverage: every requirement",
        ),
        (
            super::super::view::AUDITOR,
            "A1",
            6,
            "Requested outcomes: every obligation",
        ),
    ] {
        let (mut details, obligations) = fixed_checks_summary(role);
        let running = serde_json::json!({"obligations": obligations, "_run": "t",
            "turns": [{"status": "running"}]});
        let text = shown(&mut details, &view, running);
        assert!(
            text.contains(&format!("0/{checks} checks settled")),
            "{text}"
        );
        assert!(text.contains("at the end of the review"), "{text}");
        assert!(text.contains(&format!("{first} check: {title}")), "{text}");
        assert_eq!(details.selected_check().as_deref(), Some(first));
        assert_eq!(details.check_count(), checks);
    }

    let (mut details, obligations) = fixed_checks_summary(super::super::view::PLAN_REVIEWER);
    let mut coverage = serde_json::Map::new();
    for id in ["P1", "P2", "P3", "P4", "P5", "P6", "P7"] {
        coverage.insert(
            id.into(),
            serde_json::json!({"status": "ok", "note": "Read it"}),
        );
    }
    coverage["P2"] = serde_json::json!({"status": "issue", "note": "Two tasks own one file"});
    let finding = serde_json::json!({"check": "P2", "severity": "high",
        "issue": "Merge the two tasks", "where": "t1"});
    let mut done = serde_json::json!({"obligations": obligations, "_run": "t",
        "turns": [{"status": "done"}],
        "verdict": {"approved": false, "findings": [finding], "coverage": coverage}});
    let text = shown(&mut details, &view, done.clone());
    for part in [
        "Merge the two tasks (t1)",
        "7/7 checks settled · 1 with issues · 6 accepted",
        "✗ P2 check: Ownership and dependencies",
        "evidence: Two tasks own one file",
    ] {
        assert!(text.contains(part), "{part}: {text}");
    }

    // A review from before the checks were recorded says so.
    done["verdict"]["coverage"] = serde_json::json!({});
    let text = shown(&mut details, &view, done);
    assert!(text.contains("Merge the two tasks (t1)"), "{text}");
    assert!(text.contains("before the checks were recorded"), "{text}");
    assert!(!text.contains("P1 check"), "{text}");

    view.stop_reasons
        .insert(details.key.clone(), "login required".into());
    let stopped = serde_json::json!({"obligations": obligations, "_run": "t",
        "turns": [{"status": "failed"}]});
    let text = shown(&mut details, &view, stopped);
    assert!(text.contains("Reason: login required"), "{text}");
    assert!(
        text.contains("ended before the checks were settled"),
        "{text}"
    );
}
