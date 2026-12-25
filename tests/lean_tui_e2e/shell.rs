use super::*;
use crate::support::helpers::leave_autofocused_composer;

cases! {
    ui_sh_001_branch_and_clock => ("UI-SH-001", "branch-and-clock", branch_and_clock);
    ui_sh_001_non_git_fallback => ("UI-SH-001", "non-git-fallback", non_git_fallback);
    ui_sh_001_unicode_branch_clip => ("UI-SH-001", "unicode-branch-clip", unicode_branch_clip);
    ui_sh_002_min_viewport_guard => ("UI-SH-002", "min-viewport-guard", min_viewport_guard);
    ui_sh_003_responsive_breakpoints => ("UI-SH-003", "responsive-breakpoints", responsive_breakpoints);
    ui_sh_004_no_color_monochrome => ("UI-SH-004", "no-color-monochrome", no_color_monochrome);
    ui_sh_005_ascii_chrome_unicode_content => ("UI-SH-005", "ascii-chrome-unicode-content", ascii_chrome_unicode_content);
    ui_sh_006_truecolor_vs_256 => ("UI-SH-006", "truecolor-vs-256", truecolor_vs_256);
    ui_sh_007_top_level_q => ("UI-SH-007", "top-level-q", top_level_q);
    ui_sh_007_composer_q_ctrl_c => ("UI-SH-007", "composer-q-ctrl-c", composer_q);
    ui_sh_007_plan_view_q => ("UI-SH-007", "plan-view-q", plan_view_q);
    ui_sh_008_keybar_chords_and_click => ("UI-SH-008", "keybar-chords-and-click", keybar_chords_and_click);
    ui_sh_009_outcome_and_observer_badge => ("UI-SH-009", "outcome-and-observer-badge", outcome_and_observer_badge);
    sigwinch_burst_frame_loop_progress => ("foreground-contract", "sigwinch-burst-progress", run_sigwinch_burst_progress);
}

fn top_level_q() {
    let mut fixture = Fixture::new(|_, _| {});
    let mut tui = fixture.foreground(100, 26, Keyboard::Enhanced);
    leave_autofocused_composer(&mut tui);
    tui.wait_text("i type");
    tui.assert_active();
    tui.key(b"q");
    tui.assert_restored();
    drop(tui);
    fixture.stop();
}

fn composer_q() {
    let mut fixture = Fixture::new(|_, _| {});
    let mut tui = fixture.foreground(100, 26, Keyboard::Enhanced);
    leave_autofocused_composer(&mut tui);
    tui.wait_text("i type");
    tui.assert_active();
    tui.key(b"i");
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

/// A daemon restarted in the same state directory must not inherit the
/// previous process's `stopped` sentinel: a real frontend launch clears it
/// before spawning (`Client::connect`), and `restart_daemon` spawns `__core`
/// directly. While the sentinel exists the daemon refuses every request
/// except Identity/Shutdown, which would silently starve the frontend.
fn clear_stopped_sentinel(fixture: &Fixture) {
    let _ = std::fs::remove_file(fixture.state.join("stopped"));
}

fn branch_and_clock() {
    let mut seqs = Vec::new();
    let mut fixture = Fixture::new(|store, conversation| {
        // Two overlapping 10s intervals: [base..base+10s] and [base+2s..base+10s]
        // union to 10s (00:10), not 00:20.
        let s1 = store
            .append_event(
                conversation,
                Some("a1"),
                None,
                "turn_started",
                &json!({"role": "worker"}),
            )
            .unwrap();
        let s2 = store
            .append_event(
                conversation,
                Some("a2"),
                None,
                "turn_started",
                &json!({"role": "worker"}),
            )
            .unwrap();
        let s3 = store
            .append_event(
                conversation,
                Some("a1"),
                None,
                "turn_finished",
                &json!({"role": "worker", "status": "done"}),
            )
            .unwrap();
        let s4 = store
            .append_event(
                conversation,
                Some("a2"),
                None,
                "turn_finished",
                &json!({"role": "worker", "status": "done"}),
            )
            .unwrap();
        let base = 2_000_000_000_000_i64;
        seqs.push((s1, "t1", base));
        seqs.push((s2, "t2", base + 2_000));
        seqs.push((s3, "t1", base + 10_000));
        seqs.push((s4, "t2", base + 10_000));
    });
    {
        let db_path: String = fixture
            .db()
            .query_row("PRAGMA database_list", [], |r| r.get(2))
            .unwrap();
        let db = helpers::open_writable(std::path::Path::new(&db_path));
        for (seq, turn_id, ts) in seqs {
            db.execute(
                "UPDATE events SET created_ms = ?1, turn_id = ?2 WHERE seq = ?3",
                rusqlite::params![ts, turn_id, seq as i64],
            )
            .unwrap();
        }
        let base = 2_000_000_000_000_i64;
        for (id, start, end) in [
            ("t1", base, base + 10_000),
            ("t2", base + 2_000, base + 10_000),
        ] {
            db.execute(
                "INSERT OR REPLACE INTO turns (id, conversation_id, role, provider, status, upto_message, started_ms, finished_ms) VALUES (?1, ?2, 'worker', 'claude', 'done', 0, ?3, ?4)",
                rusqlite::params![id, fixture.conversation, start, end],
            )
            .unwrap();
        }
    }
    fixture.restart_daemon();
    clear_stopped_sentinel(&fixture);
    let columns_fitting_full_branch = 220;
    let mut tui = fixture.foreground(columns_fitting_full_branch, 26, Keyboard::Enhanced);
    tui.wait_for("project branch and unioned 00:10 clock in header", |d| {
        let text = d.text();
        let first_line = text.lines().next().unwrap_or("");
        first_line.contains("antislop  p  main")
            && first_line.contains("00:10")
            && !first_line.contains("00:20")
    });
    // Transition from the cached project branch to the session branch. Work
    // materializes the session branch: the daemon recovers the durable
    // `antislop/session/<conversation>` name recorded in the latest
    // `session_started` event, and the header must follow it.
    let session_branch = format!("antislop/session/{}", fixture.conversation);
    let db_path: String = fixture
        .db()
        .query_row("PRAGMA database_list", [], |r| r.get(2))
        .unwrap();
    let db = helpers::open_writable(std::path::Path::new(&db_path));
    db.execute(
        "INSERT INTO events (conversation_id, kind, payload, created_ms) VALUES (?1, 'session_started', ?2, 1011000)",
        rusqlite::params![
            fixture.conversation,
            format!("{{\"branch\":\"{session_branch}\"}}")
        ],
    )
    .unwrap();
    drop(db);
    fixture.restart_daemon();
    clear_stopped_sentinel(&fixture);
    tui.wait_for("session branch in header", move |d| {
        d.text()
            .lines()
            .next()
            .unwrap_or("")
            .contains(&session_branch)
    });
    helpers::quit(tui, &mut fixture);
}

fn non_git_fallback() {
    let mut fixture = Fixture::with_options(
        FixtureOptions {
            git: false,
            ..Default::default()
        },
        |_, _| {},
        |_, _| {},
    );
    let mut tui = fixture.foreground(80, 24, Keyboard::Enhanced);
    leave_autofocused_composer(&mut tui);
    tui.wait_text("antislop  p  —");
    tui.key(b"q");
    tui.assert_restored();
    drop(tui);

    let mut ascii_tui = fixture.foreground_with(80, 24, Keyboard::Enhanced, |cmd| {
        cmd.env("ANTISLOP_ASCII", "1");
    });
    leave_autofocused_composer(&mut ascii_tui);
    ascii_tui.wait_text("antislop  p  -");
    helpers::quit(ascii_tui, &mut fixture);
}

fn unicode_branch_clip() {
    let mut fixture = Fixture::new(|_, _| {});
    let branch = "feature/👩‍💻-very-long-branch-name-exceeding-width";
    let status = std::process::Command::new("git")
        .args(["checkout", "-b", branch])
        .current_dir(&fixture.project)
        .status()
        .unwrap();
    assert!(status.success());

    let mut tui = fixture.foreground(40, 12, Keyboard::Enhanced);
    leave_autofocused_composer(&mut tui);
    tui.wait_for("clipped unicode branch with right status", |d| {
        let text = d.text();
        let first_line = text.lines().next().unwrap_or("");
        first_line.contains("antislop  p  featur") && first_line.contains("00:00")
    });
    helpers::quit(tui, &mut fixture);
}

/// Wait until the brand header sits exactly at `(x, y)`, so the two chrome
/// inset thresholds are asserted by the rendered position, not by prose.
fn assert_brand_position(tui: &mut crate::support::Foreground, x: u16, y: u16) {
    tui.wait_for("brand header inset", |d| d.find("antislop") == Some((x, y)));
}

/// Resize, then let the window-size change fully settle before the test's
/// next resize or key. This test walks twelve window sizes in quick succession;
/// under parallel load a SIGWINCH from the test's own burst can still be in
/// flight when the next interaction lands, and crossterm 0.29's event loop is
/// fragile around undigested SIGWINCH (macOS: `event::poll` can stall in the
/// mio/kevent loop and the frozen frame loop then swallows queued keys — the
/// open upstream defect behind the UI-SH-003 resize flake). The pump removes
/// that incidental test-induced signal interleaving; every breakpoint assertion
/// itself stays exactly as documented.
fn resize_settled(tui: &mut crate::support::Foreground, cols: u16, rows: u16) {
    tui.resize(cols, rows);
    tui.pump_for(std::time::Duration::from_millis(250));
}

/// The macOS SIGWINCH input livelock that `resize_settled` above only papers
/// over. After a burst of window-size changes, crossterm 0.29's default mio
/// event source can stop delivering tty readiness: the frame loop keeps
/// cycling inside `handle_events -> event::poll` (99% of samples in the
/// mio/kevent SIGNAL_TOKEN path, no frame progress, ~2% CPU) while queued
/// key bytes sit unread in the tty until some later keystroke shakes the
/// loop loose. This is the failure mode the product event path must make
/// impossible; it flaked ui_sh_003 in 25-50% of full runs under parallel
/// load before the fix.
///
/// The test drives resize bursts with input queued with no settle, so a
/// SIGWINCH burst is in flight exactly when the key bytes land — the
/// interleaving that starves the mio signal path. Every burst's marker must
/// render inside the bounded wait deadline, proving the frame loop kept
/// processing input; without the product fix this manifests the stall as a
/// marker-wait timeout with the input log showing the bytes never consumed.
fn run_sigwinch_burst_progress() {
    let mut fixture = Fixture::new(|_, _| {});
    let mut tui = fixture.foreground(120, 30, Keyboard::Enhanced);
    leave_autofocused_composer(&mut tui);
    tui.wait_text("i type");
    tui.assert_active();
    // Focus the composer so bracketed paste lands in the chat input buffer
    // regardless of which surface owns focus at launch.
    let composer = tui.wait_text("Give direction");
    tui.click(composer.0.saturating_add(4), composer.1);
    tui.wait_for("composer focused", |display| {
        display.find("enter send").is_some()
    });

    for round in 0..16 {
        // Two back-to-back resizes with no settle, then input queued
        // immediately: the SIGWINCH from the resizes is still in flight
        // when the `b` and paste bytes land in the tty.
        tui.resize(119, 30);
        tui.resize(120, 30);
        tui.key(b"b");
        let marker = format!("burst-{round:02}");
        tui.paste(&marker);
        tui.wait_text(&marker);
        // Clear the composer so each round's witness stays a single short
        // line: accumulated markers would eventually wrap or scroll and the
        // newest marker could split across composer lines.
        tui.key(&vec![0x7f; marker.len()]);
    }

    tui.key(b"\x03");
    tui.assert_restored();
    drop(tui);
    fixture.stop();
}

fn min_viewport_guard() {
    let mut fixture = Fixture::new(|store, conversation| {
        // Selectable transcript text for the drag-selection witness; the
        // transcript projects `message` events.
        store
            .append_event(
                conversation,
                None,
                None,
                "message",
                &json!({"author": "user", "text": "guard-select-witness text"}),
            )
            .unwrap();
        // A queued approval decision: it survives the shrink without owning an
        // interview form.
        store
            .append_event(
                conversation,
                None,
                None,
                "approval_requested",
                &json!({
                    "request": "guard-approval",
                    "role": "worker:guard",
                    "provider": "codex",
                    "decider": "user",
                    "summary": "Guard approval fixture",
                    "options": [
                        {"id": "allow", "label": "Allow", "decision": "allow_once"},
                        {"id": "deny", "label": "Deny", "decision": "deny"}
                    ]
                }),
            )
            .unwrap();
    });
    let mut tui = fixture.foreground(80, 24, Keyboard::Enhanced);
    // The queued decision is visible before any shrink.
    tui.wait_text("Guard approval fixture");
    // Release the decision dock focus so navigation and the composer take
    // input; the Canvas keybar returns once the head no longer owns keys.
    tui.key(helpers::ESC);
    tui.wait_text("h history");
    // Text selection lives on the Workbench conversation transcript.
    tui.key(b"w");
    tui.wait_text("Summary");
    tui.key(b"3");
    let transcript_row_not_title = "▌ guard-select-witness";
    let (ox, oy) = tui.wait_text(transcript_row_not_title);
    let ox = ox + 2;
    // SGR tracking reports movement under a held button as a fresh press.
    tui.mouse(0, ox, oy, true);
    tui.mouse(0, ox + 5, oy, true);
    tui.mouse(0, ox + 5, oy, false);
    tui.wait_for("selection highlighted before shrink", |d| {
        d.cells().iter().any(|c| {
            c.y == oy as usize
                && c.x >= ox as usize
                && c.x <= (ox + 5) as usize
                && c.style.reverse()
        })
    });
    tui.key(b"i");
    tui.wait_text("enter send");
    tui.paste("unsent-draft-text");
    tui.wait_text("unsent-draft-text");

    // Shrink below 12x5: 11x5 (width < 12).
    tui.resize(11, 5);
    tui.wait_for("11x5 min viewport guard", |d| {
        let text = d.text();
        text.contains("Terminal") && text.contains("12x5") && text.contains("required")
    });
    // The guard frame is cleared: no stale highlight and no hit target survives.
    tui.wait_for("no selection highlight below 12x5", |d| {
        !d.cells().iter().any(|c| c.style.reverse())
    });
    tui.click(2, 2);

    // 12x4 (height < 5).
    tui.resize(12, 4);
    tui.wait_for("12x4 min viewport guard", |d| {
        let text = d.text();
        text.contains("Terminal") && text.contains("12x5") && text.contains("required")
    });
    tui.click(3, 1);

    // Restore to 12x5, then 80x24: draft and queued decision survive, and the
    // old selection rectangle stays clear.
    tui.resize(12, 5);
    tui.pump_for(std::time::Duration::from_millis(100));
    tui.resize(80, 24);
    tui.wait_text("unsent-draft-text");
    // The queued decision survived the whole shrink cycle.
    tui.wait_text("Guard approval fixture");
    tui.wait_for("text_selection cleared after min viewport guard", |d| {
        !d.cells().iter().any(|c| {
            c.y == oy as usize
                && c.x >= ox as usize
                && c.x <= (ox + 5) as usize
                && c.style.reverse()
        })
    });
    helpers::quit(tui, &mut fixture);
}

fn responsive_breakpoints() {
    let mut fixture = Fixture::new(|store, conversation| {
        let spec = json!({
            "id": "bp-task",
            "title": "Breakpoint task",
            "goal": "Check responsive breakpoints",
            "kind": "analysis",
            "change_kind": "none"
        });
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
                // automatic: the runtime published this plan, so the frontend
                // must not pop the Plan View over the Canvas under test.
                &json!({"plan": plan, "document": "# Plan", "tasks": [spec], "automatic": true}),
            )
            .unwrap();
    });
    let mut tui = fixture.foreground(120, 30, Keyboard::Enhanced);
    tui.wait_text("Breakpoint task");

    // 120 <-> 119: the Canvas Inspector is a side pane at >= 120 columns and
    // collapses below; `b` toggles it explicitly in compact view.
    tui.key(b"b");
    tui.wait_for("120x30 Canvas Inspector side pane", |d| {
        d.text().contains("No messages yet.") && d.text().contains("Breakpoint task")
    });
    resize_settled(&mut tui, 119, 30);
    tui.wait_for("119x30 Canvas Inspector collapsed", |d| {
        d.text().contains("Breakpoint task") && !d.text().contains("No messages yet.")
    });
    let inspector_open =
        |d: &Display| d.text().contains("No messages yet.") || d.text().contains("Current plan");
    tui.key(b"b");
    tui.wait_for("119x30 compact Inspector toggled on", inspector_open);
    tui.key(helpers::ESC);
    tui.wait_for("119x30 compact Inspector closed", |d| !inspector_open(d));

    // 100 <-> 99 and 40 <-> 39 tighten the horizontal inset (2 -> 1 -> 0
    // columns); 30 <-> 29 drops the one-row vertical inset on Canvas.
    resize_settled(&mut tui, 100, 30);
    assert_brand_position(&mut tui, 4, 1);
    resize_settled(&mut tui, 99, 30);
    assert_brand_position(&mut tui, 3, 1);
    resize_settled(&mut tui, 100, 29);
    assert_brand_position(&mut tui, 4, 0);
    resize_settled(&mut tui, 40, 30);
    assert_brand_position(&mut tui, 3, 1);
    resize_settled(&mut tui, 39, 30);
    assert_brand_position(&mut tui, 2, 1);

    // Workbench sidebar: side-by-side at 120, collapsed at 119 unless
    // requested; a requested list stays side-by-side down to 90 and becomes a
    // full-width overlay below 90. The workbench header carries the same
    // 30 <-> 29 vertical inset.
    resize_settled(&mut tui, 120, 30);
    tui.key(b"w");
    tui.wait_text("SESSION TASKS");
    resize_settled(&mut tui, 119, 30);
    tui.wait_for("119x30 Workbench sidebar collapsed", |d| {
        !d.text().contains("SESSION TASKS")
    });
    tui.key(b"b");
    tui.wait_for("119x30 requested sidebar side-by-side", |d| {
        d.text().contains("SESSION TASKS") && d.text().contains("Summary")
    });
    resize_settled(&mut tui, 89, 30);
    tui.wait_for("89x30 full-width sidebar overlay", |d| {
        d.text().contains("SESSION TASKS") && !d.text().contains("Summary")
    });
    assert_brand_position(&mut tui, 3, 1);
    resize_settled(&mut tui, 89, 29);
    assert_brand_position(&mut tui, 3, 0);
    tui.wait_text("SESSION TASKS");
    tui.key(helpers::ESC);

    // 30 <-> 29 across a live PTY: the terminal panel survives the row
    // threshold cleanly (the split separator itself is a synthetic-presentation
    // state covered by the src workbench unit tests).
    let pty_root = tempfile::tempdir().unwrap();
    let pty_bin = providers::install_interactive_pty_provider(pty_root.path());
    let config_toml = interactive_config(&pty_bin);
    let mut pty_fixture = Fixture::with_options(
        FixtureOptions {
            git: true,
            custom_config_toml: Some(config_toml),
        },
        |_, _| {},
        |_, _| {},
    );
    let mut pty_tui = pty_fixture.foreground(120, 30, Keyboard::Enhanced);
    leave_autofocused_composer(&mut pty_tui);
    pty_tui.wait_text("i type");
    pty_tui.key(b"i");
    pty_tui.key(b"hello pty");
    pty_tui.key(helpers::ENTER);
    pty_tui.wait_text("2 PTY");
    pty_tui.key(b"2");
    pty_tui.wait_text("PTY-READY");
    // These two resizes deliberately skip the settle pump above: PTY-READY is
    // one-shot session output, and a pump gives the session's task prompt time
    // to flow past it, so a later wait would search for a banner that has
    // already scrolled out of the terminal tail.
    pty_tui.resize(120, 29);
    pty_tui.wait_text("PTY-READY");
    pty_tui.resize(120, 30);
    pty_tui.wait_text("PTY-READY");
    std::fs::write(pty_root.path().join("pty-exit"), "stop").unwrap();
    helpers::quit(pty_tui, &mut pty_fixture);

    helpers::quit(tui, &mut fixture);
}

fn no_color_monochrome() {
    use wezterm_term::color::ColorAttribute;

    let mut fixture = Fixture::new(|store, conversation| {
        let spec = json!({
            "id": "nc-task",
            "title": "NoColor task",
            "goal": "Verify monochrome attributes",
            "kind": "analysis",
            "change_kind": "none"
        });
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
                &json!({"plan": plan, "document": "# Plan", "tasks": [spec]}),
            )
            .unwrap();
    });
    let mut tui = fixture.foreground_with(100, 26, Keyboard::Enhanced, |cmd| {
        cmd.env("NO_COLOR", "1");
    });
    tui.wait_text("NoColor task");
    tui.wait_for("all non-PTY cells default fg/bg under NO_COLOR=1", |d| {
        let all_default = d.cells().iter().all(|c| {
            c.style.foreground() == ColorAttribute::Default
                && c.style.background() == ColorAttribute::Default
        });
        let has_hierarchy = d
            .cells()
            .iter()
            .any(|c| c.style.reverse() || c.style.intensity() != wezterm_term::Intensity::Normal);
        all_default && has_hierarchy
    });
    helpers::quit(tui, &mut fixture);

    // Live PTY cells retain their truecolor fg/bg even under NO_COLOR=1,
    // while the surrounding chrome stays default.
    let pty_root = tempfile::tempdir().unwrap();
    let pty_bin = providers::install_interactive_pty_provider(pty_root.path());
    let config_toml = interactive_config(&pty_bin);
    let mut pty_fixture = Fixture::with_options(
        FixtureOptions {
            git: true,
            custom_config_toml: Some(config_toml),
        },
        |_, _| {},
        |_, _| {},
    );
    let mut pty_tui = pty_fixture.foreground_with(100, 26, Keyboard::Enhanced, |cmd| {
        cmd.env("NO_COLOR", "1");
        cmd.env("COLORTERM", "truecolor");
    });
    leave_autofocused_composer(&mut pty_tui);
    pty_tui.wait_text("i type");
    pty_tui.key(b"i");
    pty_tui.key(b"hello pty");
    pty_tui.key(helpers::ENTER);
    pty_tui.wait_text("2 PTY");
    pty_tui.key(b"2");
    pty_tui.wait_text("PTY-READY");
    pty_tui.wait_for(
        "live PTY RGB survives while non-PTY stays default under NO_COLOR=1",
        |d| {
            let Some((px, py)) = d.find("PTY-READY") else {
                return false;
            };
            let cells = d.cells();
            // The provider paints PTY-READY with truecolor fg and bg; each of
            // its nine graphemes must carry non-default RGB colors.
            let pty_cells: Vec<_> = cells
                .iter()
                .filter(|c| {
                    c.y == py as usize
                        && c.x >= px as usize
                        && c.x < (px + 9) as usize
                        && c.continuation_of.is_none()
                })
                .collect();
            let pty_rgb = pty_cells.len() == 9
                && pty_cells.iter().all(|c| {
                    matches!(
                        c.style.foreground(),
                        ColorAttribute::TrueColorWithDefaultFallback(_)
                            | ColorAttribute::TrueColorWithPaletteFallback(_, _)
                    ) && matches!(
                        c.style.background(),
                        ColorAttribute::TrueColorWithDefaultFallback(_)
                            | ColorAttribute::TrueColorWithPaletteFallback(_, _)
                    )
                });
            let header_default = cells.iter().filter(|c| c.y == 0).all(|c| {
                c.style.foreground() == ColorAttribute::Default
                    && c.style.background() == ColorAttribute::Default
            });
            pty_rgb && header_default
        },
    );
    std::fs::write(pty_root.path().join("pty-exit"), "stop").unwrap();
    helpers::quit(pty_tui, &mut pty_fixture);
}

fn ascii_chrome_unicode_content() {
    let mut fixture = Fixture::new(|store, conversation| {
        let spec = json!({
            "id": "unicode-task",
            "title": "café 👩‍💻 日本語",
            "goal": "Preserve Unicode content",
            "kind": "analysis",
            "change_kind": "none"
        });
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
                &json!({"plan": plan, "document": "# Unicode plan", "tasks": [spec]}),
            )
            .unwrap();
    });
    // Only user-authored content may leave 7-bit ASCII; every other grapheme
    // on screen must be plain ASCII chrome.
    const CONTENT: &str = "café\u{fe0f}\u{200d}👩\u{200d}💻日本語é\u{301}";
    for (env_key, env_val) in [("ANTISLOP_ASCII", "1"), ("LC_ALL", "C")] {
        let mut tui = fixture.foreground_with(100, 26, Keyboard::Enhanced, |cmd| {
            cmd.env(env_key, env_val);
        });
        tui.wait_text("café");
        tui.wait_for(
            &format!("7-bit ASCII chrome under {env_key}={env_val}"),
            |d| {
                d.cells().iter().all(|c| {
                    c.text
                        .chars()
                        .all(|ch| ch.is_ascii() || CONTENT.contains(ch))
                }) && d.text().contains("café")
                    && d.text().contains("👩\u{200d}💻")
                    && d.text().contains("日本語")
                    && d.text().lines().next().unwrap_or("").is_ascii()
            },
        );
        tui.key(b"\x03");
        tui.assert_restored();
        drop(tui);
    }
    fixture.stop();
}

fn truecolor_vs_256() {
    use wezterm_term::color::ColorAttribute;

    let mut fixture = Fixture::new(|store, conversation| {
        let spec = json!({
            "id": "tc-task",
            "title": "Truecolor task",
            "goal": "Check color fallback",
            "kind": "analysis",
            "change_kind": "none"
        });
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
                &json!({"plan": plan, "document": "# Plan", "tasks": [spec]}),
            )
            .unwrap();
    });

    let mut tc_tui = fixture.foreground_with(100, 26, Keyboard::Enhanced, |cmd| {
        cmd.env("COLORTERM", "truecolor");
    });
    tc_tui.wait_text("Truecolor task");
    tc_tui.wait_for("truecolor cells present", |d| {
        d.cells().iter().any(|c| {
            matches!(
                c.style.foreground(),
                ColorAttribute::TrueColorWithDefaultFallback(_)
                    | ColorAttribute::TrueColorWithPaletteFallback(_, _)
            ) || matches!(
                c.style.background(),
                ColorAttribute::TrueColorWithDefaultFallback(_)
                    | ColorAttribute::TrueColorWithPaletteFallback(_, _)
            )
        })
    });
    tc_tui.key(b"\x03");
    tc_tui.assert_restored();
    drop(tc_tui);

    let mut p256_tui = fixture.foreground_with(100, 26, Keyboard::Enhanced, |cmd| {
        cmd.env_remove("COLORTERM");
        cmd.env_remove("ANTISLOP_TRUECOLOR");
    });
    p256_tui.wait_text("Truecolor task");
    p256_tui.wait_for("palette index cells present", |d| {
        let cells = d.cells();
        let has_palette = cells.iter().any(|c| {
            matches!(c.style.foreground(), ColorAttribute::PaletteIndex(_))
                || matches!(c.style.background(), ColorAttribute::PaletteIndex(_))
        });
        let no_truecolor = !cells.iter().any(|c| {
            matches!(
                c.style.foreground(),
                ColorAttribute::TrueColorWithDefaultFallback(_)
                    | ColorAttribute::TrueColorWithPaletteFallback(_, _)
            )
        });
        has_palette && no_truecolor
    });
    helpers::quit(p256_tui, &mut fixture);
}

fn keybar_chords_and_click() {
    let mut fixture = Fixture::new(|store, conversation| {
        store
            .append_event(
                conversation,
                None,
                None,
                "approval_requested",
                &json!({
                    "request": "keybar-approval",
                    "role": "worker:keybar",
                    "provider": "codex",
                    "decider": "user",
                    "summary": "Keybar decision fixture",
                    "options": [
                        {"id": "allow", "label": "Allow", "decision": "allow_once"},
                        {"id": "deny", "label": "Deny", "decision": "deny"}
                    ]
                }),
            )
            .unwrap();
    });

    // Enhanced keyboard: a Canvas keybar click works once the decision dock
    // releases, and with a queued decision the composer send chord is
    // Ctrl+Enter.
    let mut tui = fixture.foreground(100, 26, Keyboard::Enhanced);
    tui.wait_text("Keybar decision fixture");
    tui.key(helpers::ESC);
    let (hx, hy) = tui.wait_text("h history");
    tui.click(hx, hy);
    tui.wait_text("History");
    tui.key(b"q");
    tui.wait_text("h history");
    tui.key(b"i");
    tui.wait_text("ctrl enter send");
    tui.key(helpers::ESC);
    helpers::quit(tui, &mut fixture);

    // Degraded keyboard with the same queued decision: the send chord is
    // Ctrl+S.
    let mut deg_tui = fixture.foreground(100, 26, Keyboard::Degraded);
    deg_tui.wait_text("Keybar decision fixture");
    deg_tui.key(helpers::ESC);
    deg_tui.wait_text("h history");
    deg_tui.key(b"i");
    deg_tui.wait_text("ctrl s send");
    helpers::quit(deg_tui, &mut fixture);

    // Clicking a keybar item while focused in a live PTY releases native
    // focus instead of being forwarded to the CLI.
    let pty_root = tempfile::tempdir().unwrap();
    let pty_bin = providers::install_interactive_pty_provider(pty_root.path());
    let config_toml = interactive_config(&pty_bin);
    let mut pty_fixture = Fixture::with_options(
        FixtureOptions {
            git: true,
            custom_config_toml: Some(config_toml),
        },
        |_, _| {},
        |_, _| {},
    );
    let mut pty_tui = pty_fixture.foreground(120, 30, Keyboard::Enhanced);
    leave_autofocused_composer(&mut pty_tui);
    pty_tui.wait_text("i type");
    pty_tui.key(b"i");
    pty_tui.key(b"hello pty");
    pty_tui.key(helpers::ENTER);
    pty_tui.wait_text("2 PTY");
    pty_tui.key(b"2");
    pty_tui.wait_text("PTY-READY");
    // t enters native terminal input inside the Pty tab: the CLI itself
    // receives the pasted word and echoes it back as PASTE:ping, which only
    // the native PTY path can produce.
    let events = pty_root.path().join("pty-events.log");
    helpers::wait_for_prompt_read(&mut pty_tui, &events, "hello pty");
    pty_tui.key(b"t");
    pty_tui.paste("ping");
    pty_tui.wait_text("PASTE:ping");
    // Clicking the PTY keybar's "release" item leaves native input, so Esc
    // then returns to the Canvas, whose keybar offers `? help`. A click or Esc
    // forwarded to the CLI instead would keep the PTY keybar and the workbench
    // (with its SESSION TASKS list) on screen.
    let (rx, ry) = pty_tui.wait_text("ctrl ] release");
    pty_tui.click(rx, ry);
    pty_tui.wait_text("NAV");
    pty_tui.key(helpers::ESC);
    pty_tui.wait_for("keybar click released native focus to the Canvas", |d| {
        d.text().contains("? help") && !d.text().contains("SESSION TASKS")
    });
    std::fs::write(pty_root.path().join("pty-exit"), "stop").unwrap();
    helpers::quit(pty_tui, &mut pty_fixture);

    fixture.stop();
}

fn outcome_and_observer_badge() {
    let mut fixture = Fixture::new(|store, conversation| {
        store
            .append_event(
                conversation,
                None,
                None,
                "session_action_result",
                &json!({
                    "action": "create_pr",
                    "result": {"status": "succeeded", "summary": "Compacted session"}
                }),
            )
            .unwrap();
    });
    let mut tui = fixture.foreground_with(100, 26, Keyboard::Enhanced, |cmd| {
        cmd.env("NO_COLOR", "1");
        cmd.env("ANTISLOP_ASCII", "1");
    });
    leave_autofocused_composer(&mut tui);
    // The header outcome banner row from the session action result; ASCII
    // chrome replaces the middle dot with a hyphen.
    tui.wait_text("Create PR - succeeded: Compacted session");

    // Another *named* frontend takes control; leases are held only by
    // frontends that carry an identity, so the fixture builds a named client
    // instead of the anonymous fixture client. This window then follows as an
    // observer.
    Client::at(&fixture.state)
        .named()
        .call(&Request::Conversation(
            antislop::lean::daemon::ConversationRequest::TakeControl {
                conversation: fixture.conversation.clone(),
            },
        ))
        .unwrap();
    tui.wait_text("observer - ready - 00:00");
    // Compact width keeps the badge but drops the full status line.
    tui.resize(30, 12);
    tui.wait_for("compact observer badge", |d| {
        d.find("observer").is_some() && d.find("observer - ready").is_none()
    });
    // The outcome banner survives the compact width, fitted to the column.
    tui.wait_for("compact outcome banner", |d| {
        d.text().contains("Create PR - succeeded")
    });
    tui.resize(100, 26);
    tui.wait_text("Create PR - succeeded: Compacted session");
    tui.wait_text("observer - ready - 00:00");

    // Take control back through the palette; the badge clears.
    tui.key(b":");
    tui.paste("Take control");
    tui.key(helpers::ENTER);
    tui.wait_for("observer badge cleared", |d| !d.text().contains("observer"));
    helpers::quit(tui, &mut fixture);
}

fn interactive_config(pty_bin: &std::path::Path) -> String {
    format!(
        r#"schema_version = 6
[providers.claude]
command = "{}"
[profiles.default]
provider = "claude"
model = "sonnet"
effort = "medium"
[policy]
local_commits = false
[orchestrator]
profile = "default"
[routing]
orchestration = {{ executor = "default", reviewer = "default" }}
options = {{ executor = "default", reviewer = "default" }}
planning = {{ executor = "default", reviewer = "default" }}
code_quality = {{ executor = "default", reviewer = "default" }}
testing = {{ executor = "default", reviewer = "default" }}
security_performance = {{ executor = "default", reviewer = "default" }}
analysis = {{ executor = "default", reviewer = "default" }}
architecture = {{ executor = "default", reviewer = "default" }}
"#,
        pty_bin.display()
    )
}
