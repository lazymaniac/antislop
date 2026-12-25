//! Diff View & Code Review Comments E2E cases (`UI-DF-001`..`UI-DF-004`).

use crate::support::{
    Fixture, FixtureOptions, Foreground, Keyboard, cases,
    helpers::{
        self, DOWN, ENTER, PAGE_DOWN, PAGE_UP, TAB, UP, escape, gone, open_writable, quit, settle,
    },
};
use antislop::lean::{content::Content, store::Store, tui::diffview::DiffView, tui::view::View};
use ratatui::{Terminal, backend::TestBackend};
use serde_json::json;
use std::path::Path;

cases! {
    ui_df_001_wide_and_compact_file_picker => (
        "UI-DF-001",
        "wide-and-compact-file-picker",
        wide_and_compact_file_picker
    );
    ui_df_002_states_and_long_unicode_wrap => (
        "UI-DF-002",
        "states-and-long-unicode-wrap",
        states_and_long_unicode_wrap
    );
    ui_df_003_comment_anchors_draft_and_review => (
        "UI-DF-003",
        "comment-anchors-draft-and-review",
        comment_anchors_draft_and_review
    );
    ui_df_004_historical_round_diff_guardrails => (
        "UI-DF-004",
        "historical-round-diff-guardrails",
        historical_round_diff_guardrails
    );
}

const CTRL_D: &[u8] = b"\x04";
const CTRL_U: &[u8] = b"\x15";
const HOME: &[u8] = b"\x1b[H";
const END: &[u8] = b"\x1b[F";

fn git(project: &Path, args: &[&str]) -> String {
    let output = std::process::Command::new("git")
        .args(args)
        .current_dir(project)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8_lossy(&output.stdout).trim().to_owned()
}

fn commit_files(project: &Path, message: &str, files: &[(&str, Option<&str>)]) -> String {
    for (rel, contents) in files {
        let path = project.join(rel);
        if let Some(text) = contents {
            if let Some(parent) = path.parent() {
                std::fs::create_dir_all(parent).unwrap();
            }
            std::fs::write(&path, text).unwrap();
        } else if path.exists() {
            std::fs::remove_file(&path).unwrap();
        }
    }
    git(project, &["add", "-A"]);
    git(project, &["commit", "-m", message]);
    git(project, &["rev-parse", "HEAD"])
}

fn seed_code_task(
    store: &Store,
    conversation: &str,
    id: &str,
    title: &str,
    commits: Option<(&str, &str)>,
    round: u32,
    status: &str,
) -> (String, String) {
    let base = commits.map(|(b, _)| b);
    let result = commits.map(|(_, r)| r);
    let spec = json!({
        "id": id,
        "title": title,
        "goal": format!("Deliver {title}"),
        "kind": "implementation",
        "change_kind": "code",
        "acceptance_criteria": [{"id": "C1", "text": "The task goal is verified"}],
    });
    let run = store
        .create_scope(conversation, &format!("Deliver {title}"))
        .unwrap();
    let mut tasks = store
        .add_plan(conversation, std::slice::from_ref(&spec))
        .unwrap();
    let mut task = tasks.remove(0);
    let plan = task.plan_id.clone();
    let uuid = task.id.clone();
    store.bind_plan_scope(conversation, &plan, &run.id).unwrap();
    store
        .append_event(
            conversation,
            None,
            Some(&plan),
            "plan_proposed",
            &json!({"plan": plan, "document": "# Diff fixture plan", "tasks": [spec], "review": {"approved": true}}),
        )
        .unwrap();
    store.finish_interview(conversation).unwrap();
    store.queue_plan(conversation, &plan).unwrap();
    store
        .append_event(
            conversation,
            None,
            Some(&plan),
            "plan_accepted",
            &json!({"plan": plan}),
        )
        .unwrap();
    if round > 1 {
        for prior in 1..round {
            task.round = prior;
            task.status = "failed".into();
            task.base = base.map(str::to_owned);
            task.result = result.map(str::to_owned);
            task.report = Some(format!("Round {prior} attempt"));
            store.update_task(&task).unwrap();
            store
                .append_event(
                    conversation,
                    None,
                    Some(&plan),
                    "task",
                    &json!({"id": id, "task": uuid, "status": "failed", "round": prior}),
                )
                .unwrap();
        }
    }
    task.round = round;
    task.status = status.into();
    task.base = base.map(str::to_owned);
    task.result = result.map(str::to_owned);
    if status == "approved" {
        task.report = Some("Delivered diff changes".into());
    }
    store.update_task(&task).unwrap();
    store
        .append_event(
            conversation,
            None,
            Some(&plan),
            "task",
            &json!({"id": id, "task": uuid, "status": status, "round": round}),
        )
        .unwrap();
    (plan, uuid)
}

fn open_task_diff(tui: &mut Foreground, title: &str) {
    tui.wait_text(title);
    let (x, y) = tui.display.find(title).expect("task card visible");
    tui.click(x, y);
    settle(tui);
    tui.key(ENTER);
    tui.wait_text("3 Diff");
    tui.key(b"3");
}

fn wide_and_compact_file_picker() {
    let base_sha = std::cell::RefCell::new(String::new());
    let head_sha = std::cell::RefCell::new(String::new());
    let codex_only = FixtureOptions {
        custom_config_toml: Some(
            include_str!("../../examples/antislop.toml")
                .replace("provider = \"agy\"", "provider = \"codex\""),
        ),
        ..FixtureOptions::default()
    };
    let mut fixture = Fixture::with_options(
        codex_only,
        |_, project| {
            let base = commit_files(
                project,
                "base files",
                &[
                    ("src/alpha.rs", Some("fn alpha() { old_alpha(); }\n")),
                    ("src/beta.rs", Some("fn beta() { old_beta(); }\n")),
                    ("src/gamma.rs", Some("fn gamma() {}\n")),
                    ("src/old_name.rs", Some("fn renamed() {}\n")),
                ],
            );
            git(project, &["mv", "src/old_name.rs", "src/renamed.rs"]);
            let head = commit_files(
                project,
                "five file changes",
                &[
                    ("src/alpha.rs", Some("fn alpha() { new_alpha_marker(); }\n")),
                    ("src/beta.rs", Some("fn beta() { new_beta_marker(); }\n")),
                    ("src/gamma.rs", None),
                    ("src/delta.rs", Some("fn delta() { new_delta_marker(); }\n")),
                    (
                        "src/epsilon.rs",
                        Some("fn epsilon() { new_epsilon_marker(); }\n"),
                    ),
                ],
            );
            *base_sha.borrow_mut() = base;
            *head_sha.borrow_mut() = head;
        },
        |store, conversation| {
            let base = base_sha.borrow();
            let head = head_sha.borrow();
            seed_code_task(
                store,
                conversation,
                "t1",
                "Multi-file diff task",
                Some((&base, &head)),
                1,
                "approved",
            );
        },
    );

    let mut tui = fixture.foreground(160, 50, Keyboard::Enhanced);
    open_task_diff(&mut tui, "Multi-file diff task");

    // Wide (>= 90 cols): side-by-side file list and diff lines.
    tui.wait_text("src/alpha.rs");
    tui.wait_text("src/beta.rs");
    tui.wait_text("new_alpha_marker");

    // Navigate files with `]` / `n` and `[` / `p`.
    tui.key(b"]");
    tui.wait_text("new_beta_marker");
    tui.key(b"[");
    tui.wait_text("new_alpha_marker");

    // Focus file list via `Tab`, move down with arrows, switch back with `Tab`.
    tui.key(TAB);
    tui.key(DOWN);
    tui.wait_text("new_beta_marker");
    tui.key(TAB);

    // Click a file directly in the side list.
    let (fx, fy) = tui.wait_text("src/delta.rs");
    tui.click(fx, fy);
    tui.wait_text("new_delta_marker");

    // `f` hides the side file list; `f` again restores it.
    tui.key(b"f");
    gone(&mut tui, "src/epsilon.rs");
    tui.key(b"f");
    tui.wait_text("src/epsilon.rs");

    // Resize to compact (< 90 cols): single-pane with file-picker header button.
    tui.resize(80, 24);
    tui.wait_text("new_delta_marker");
    tui.wait_for("compact file picker header", |display| {
        display.find("src/delta.rs").is_some() && display.find("src/epsilon.rs").is_none()
    });

    // Click the compact file-picker header button to open full-width file list.
    let (px, py) = tui.wait_text("src/delta.rs");
    tui.click(px, py);
    tui.wait_text("src/epsilon.rs");
    let (ex, ey) = tui.wait_text("src/epsilon.rs");
    tui.click(ex, ey);
    tui.wait_text("new_epsilon_marker");

    // Esc from Workbench Diff returns to Summary tab.
    escape(&mut tui);
    tui.wait_text("Deliver Multi-file diff task");

    quit(tui, &mut fixture);
}

fn states_and_long_unicode_wrap() {
    // 1. Deterministic loading state check via DiffView before daemon response.
    {
        let mut loading = DiffView::new("t1".into());
        let view = View::default();
        let mut terminal = Terminal::new(TestBackend::new(80, 12)).unwrap();
        terminal.draw(|frame| loading.draw(frame, &view)).unwrap();
        let rendered: String = terminal
            .backend()
            .buffer()
            .content
            .iter()
            .map(|c| c.symbol())
            .collect();
        assert!(
            rendered.contains("Loading task diff from daemon…"),
            "loading placeholder missing: {rendered}"
        );
    }

    // 2. Error state: task without base/result commits.
    {
        let mut fixture = Fixture::new(|store, conversation| {
            seed_code_task(
                store,
                conversation,
                "t-err",
                "Broken diff task",
                None,
                1,
                "failed",
            );
        });
        let mut tui = fixture.foreground(120, 35, Keyboard::Enhanced);
        open_task_diff(&mut tui, "Broken diff task");
        tui.wait_text("Error loading changes:");
        // Retry with `r` keeps surfacing the raw daemon error cleanly.
        tui.key(b"r");
        settle(&mut tui);
        tui.wait_text("Error loading changes:");
        quit(tui, &mut fixture);
    }

    // 3. Empty state: base == result (0 modified files).
    {
        let sha = std::cell::RefCell::new(String::new());
        let mut fixture = Fixture::configured(
            |_, project| {
                *sha.borrow_mut() = git(project, &["rev-parse", "HEAD"]);
            },
            |store, conversation| {
                let head = sha.borrow();
                seed_code_task(
                    store,
                    conversation,
                    "t-empty",
                    "Empty diff task",
                    Some((&head, &head)),
                    1,
                    "approved",
                );
            },
        );
        let mut tui = fixture.foreground(120, 35, Keyboard::Enhanced);
        open_task_diff(&mut tui, "Empty diff task");
        tui.wait_text("No changes in this task. The task did not modify any files.");
        quit(tui, &mut fixture);
    }

    // 4. Long Unicode line (>160 cols) with ZWJ emoji, combining marks, CJK across
    //    80x24 + 160x50, NO_COLOR=1, and ANTISLOP_ASCII=1.
    let base_sha = std::cell::RefCell::new(String::new());
    let head_sha = std::cell::RefCell::new(String::new());
    let codex_only = FixtureOptions {
        custom_config_toml: Some(
            include_str!("../../examples/antislop.toml")
                .replace("provider = \"agy\"", "provider = \"codex\""),
        ),
        ..FixtureOptions::default()
    };
    let mut fixture = Fixture::with_options(
        codex_only,
        |_, project| {
            let base = commit_files(
                project,
                "unicode base",
                &[("src/unicode.rs", Some("fn old_line() {}\n"))],
            );
            let mut body = String::from("fn updated() {\n");
            body.push_str(&format!(
                "    let long = \"{}cafe\u{0301}日本語\"; // UNICODE-TAIL-MARKER\n",
                "👩‍💻日本語e\u{0301}".repeat(22)
            ));
            for i in 1..=35 {
                body.push_str(&format!("    let line_{i} = {i};\n"));
            }
            body.push_str("    let bottom_sentinel = 999;\n}\n");
            let head = commit_files(
                project,
                "unicode long line",
                &[("src/unicode.rs", Some(&body))],
            );
            *base_sha.borrow_mut() = base;
            *head_sha.borrow_mut() = head;
        },
        |store, conversation| {
            let base = base_sha.borrow();
            let head = head_sha.borrow();
            seed_code_task(
                store,
                conversation,
                "t-uni",
                "Unicode diff task",
                Some((&base, &head)),
                1,
                "approved",
            );
        },
    );

    // Run under NO_COLOR=1 and ANTISLOP_ASCII=1 at 80x24.
    let mut tui = fixture.foreground_with(80, 24, Keyboard::Enhanced, |cmd| {
        cmd.env("NO_COLOR", "1");
        cmd.env("ANTISLOP_ASCII", "1");
    });
    open_task_diff(&mut tui, "Unicode diff task");
    tui.wait_text("UNICODE-TAIL-MARKER");
    // Continuation gutter marker in ASCII mode (`|`) and zero broken UTF-8.
    let screen = tui.display.text();
    assert!(
        screen.contains("|"),
        "expected ASCII continuation gutter marker:\n{screen}"
    );
    assert!(
        screen.contains("日本語"),
        "expected CJK text preserved:\n{screen}"
    );

    // Scroll controls: Down, Up, Ctrl+D, Ctrl+U, PgDn, PgUp, End, Home.
    tui.key(DOWN);
    tui.key(CTRL_D);
    tui.key(PAGE_DOWN);
    tui.key(END);
    tui.wait_text("bottom_sentinel");
    tui.key(CTRL_U);
    tui.key(PAGE_UP);
    tui.key(HOME);
    tui.wait_text("UNICODE-TAIL-MARKER");

    // Resize to 160x50 and verify still clean.
    tui.resize(160, 50);
    tui.wait_text("UNICODE-TAIL-MARKER");
    tui.wait_text("src/unicode.rs");

    quit(tui, &mut fixture);
}

fn comment_anchors_draft_and_review() {
    let base_sha = std::cell::RefCell::new(String::new());
    let head_sha = std::cell::RefCell::new(String::new());
    let codex_only = FixtureOptions {
        custom_config_toml: Some(
            include_str!("../../examples/antislop.toml")
                .replace("provider = \"agy\"", "provider = \"codex\""),
        ),
        ..FixtureOptions::default()
    };
    let plan_id = std::cell::RefCell::new(String::new());
    let mut fixture = Fixture::with_options(
        codex_only,
        |_, project| {
            let base = commit_files(
                project,
                "comment base",
                &[(
                    "src/lib.rs",
                    Some("fn keep_top() {}\nfn deleted_line() {}\nfn keep_bottom() {}\n"),
                )],
            );
            let head = commit_files(
                project,
                "comment head",
                &[(
                    "src/lib.rs",
                    Some("fn keep_top() {}\nfn added_line() {}\nfn keep_bottom() {}\n"),
                )],
            );
            *base_sha.borrow_mut() = base;
            *head_sha.borrow_mut() = head;
        },
        |store, conversation| {
            let base = base_sha.borrow();
            let head = head_sha.borrow();
            let (plan, _) = seed_code_task(
                store,
                conversation,
                "t1",
                "Comment anchor task",
                Some((&base, &head)),
                1,
                "approved",
            );
            *plan_id.borrow_mut() = plan;
        },
    );

    let conn = open_writable(&fixture.state.join("core.db"));
    conn.execute(
        "UPDATE session_workflow SET phase='implementation' WHERE conversation_id=?1",
        [&fixture.conversation],
    )
    .unwrap();
    drop(conn);

    let mut tui = fixture.foreground(140, 40, Keyboard::Enhanced);
    open_task_diff(&mut tui, "Comment anchor task");
    tui.wait_text("deleted_line");
    tui.wait_text("added_line");

    // Line 0 is hunk header, line 1 is context `fn keep_top()`, line 2 is del `fn deleted_line()`,
    // line 3 is add `fn added_line()`.
    // Move to line 3 (added line), open comment editor `c`, type draft, press Esc, reopen `c`.
    tui.key(DOWN);
    tui.key(DOWN);
    tui.key(DOWN);
    tui.key(b"c");
    tui.wait_text("Comment on t1 diff src/lib.rs:2:");
    tui.key(b"draft add comment");
    tui.wait_text("draft add comment");
    escape(&mut tui);
    gone(&mut tui, "Enter send");

    // Reopen `c` on the same anchor -> draft is restored!
    tui.key(b"c");
    tui.wait_text("draft add comment");
    tui.key(ENTER);
    gone(&mut tui, "Enter send");
    tui.wait_text("#1 draft add comment");
    settle(&mut tui);
    assert!(
        tui.display.find("Enter send").is_none(),
        "comment #1 unexpectedly reopened editor:\n{}",
        tui.display.text()
    );

    // Move up to deleted line (line 2) -> old-line anchor `diff:t1:src/lib.rs:old2`.
    tui.key(UP);
    tui.key(b"c");
    tui.wait_text("Comment on t1 diff src/lib.rs:old2:");
    tui.key(b"old line note");
    tui.wait_text("old line note");
    tui.key(ENTER);
    gone(&mut tui, "Enter send");
    tui.wait_text("#2 old line note");

    // Focus file list with `Tab` and press `c` -> file-level anchor `diff:t1:src/lib.rs`.
    tui.key(TAB);
    tui.key(b"c");
    tui.wait_text("Comment on t1 diff src/lib.rs:");
    tui.key(b"file level note");
    tui.wait_text("file level note");
    tui.key(ENTER);
    gone(&mut tui, "Enter send");
    tui.wait_text("#3 file level note");

    // Verify all three comments persisted durably with exact anchors.
    let db = fixture.db();
    let content = Content::new(&fixture.state.join("core.db"));
    let mut stmt = db
        .prepare("SELECT target, text FROM comments WHERE conversation_id=?1 ORDER BY id")
        .unwrap();
    let rows: Vec<(String, String)> = stmt
        .query_map([&fixture.conversation], |row| {
            Ok((row.get(0)?, content.sql_text(row, 1)?))
        })
        .unwrap()
        .map(Result::unwrap)
        .collect();
    assert_eq!(
        rows,
        vec![
            ("diff:t1:src/lib.rs:2".into(), "draft add comment".into()),
            ("diff:t1:src/lib.rs:old2".into(), "old line note".into()),
            ("diff:t1:src/lib.rs".into(), "file level note".into()),
        ]
    );
    drop(stmt);
    drop(db);

    // Refresh diff with `r` and trigger code review with `R`.
    tui.key(b"r");
    settle(&mut tui);
    tui.key(b"R");
    tui.wait_for(
        "code review confirmation or raw daemon response",
        |display| {
            display.find("code review started").is_some()
                || display.find("review").is_some()
                || display.find("cannot").is_some()
        },
    );

    quit(tui, &mut fixture);
}

fn historical_round_diff_guardrails() {
    let base_sha = std::cell::RefCell::new(String::new());
    let head_sha = std::cell::RefCell::new(String::new());
    let codex_only = FixtureOptions {
        custom_config_toml: Some(
            include_str!("../../examples/antislop.toml")
                .replace("provider = \"agy\"", "provider = \"codex\""),
        ),
        ..FixtureOptions::default()
    };
    let mut fixture = Fixture::with_options(
        codex_only,
        |_, project| {
            let base = commit_files(project, "hist base", &[("src/a.rs", Some("fn a() {}\n"))]);
            let head = commit_files(
                project,
                "hist head",
                &[("src/a.rs", Some("fn a() { round_two(); }\n"))],
            );
            *base_sha.borrow_mut() = base;
            *head_sha.borrow_mut() = head;
        },
        |store, conversation| {
            let base = base_sha.borrow();
            let head = head_sha.borrow();
            seed_code_task(
                store,
                conversation,
                "t1",
                "Multi-round diff task",
                Some((&base, &head)),
                2,
                "approved",
            );
        },
    );

    let conn = open_writable(&fixture.state.join("core.db"));
    conn.execute(
        "UPDATE session_workflow SET phase='implementation' WHERE conversation_id=?1",
        [&fixture.conversation],
    )
    .unwrap();
    drop(conn);

    let mut tui = fixture.foreground(140, 40, Keyboard::Enhanced);
    open_task_diff(&mut tui, "Multi-round diff task");
    tui.wait_text("round_two");

    // Step back to historical Round 1 using `,`.
    helpers::press_until(
        &mut tui,
        b",",
        "No historical diff is retained for this round.",
        "there is no other round to show",
    );

    // `c`, `r`, and `R` must all be blocked with an explanatory notice and send nothing.
    for key in [b"c".as_slice(), b"r".as_slice(), b"R".as_slice()] {
        tui.key(key);
        tui.wait_text("No historical diff is retained for the selected round.");
        assert!(
            tui.display.find("Enter send").is_none(),
            "comment editor must not open on historical round"
        );
    }

    // Verify 0 comments were created in SQLite.
    let count: i64 = fixture
        .db()
        .query_row(
            "SELECT COUNT(*) FROM comments WHERE conversation_id=?1",
            [&fixture.conversation],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(count, 0, "no comment should be sent on historical round");

    quit(tui, &mut fixture);
}
