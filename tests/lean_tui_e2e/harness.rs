use crate::support::helpers::leave_autofocused_composer;
use crate::support::{
    Display, Fixture, FixtureOptions, Keyboard, MultiProjectFixture, cases, helpers, providers,
};
use antislop::lean::daemon::{Client, ControlRequest, Request, socket};
use serde_json::json;
use wezterm_term::{Intensity, Underline, color::ColorAttribute};

const DRAFT: &str = "foreground 👩‍💻 e\u{301} witness";
const ORIGINAL: &str = include_str!("original-cases.txt");

mod foreground_contract {
    use super::*;

    cases! {
        enhanced => ("foreground-contract", "enhanced", || exercise(Keyboard::Enhanced));
        degraded => ("foreground-contract", "degraded", || exercise(Keyboard::Degraded));
        split_stream => ("foreground-contract", "split-stream", assert_split_stream);
        grapheme_lookup => ("foreground-contract", "grapheme-lookup", assert_grapheme_lookup);
        abandoned_frame => ("foreground-contract", "abandoned-frame", abandon_foreground);
        non_git_options_and_restart => (
            "foreground-contract",
            "non-git-options-and-restart",
            run_non_git_options_and_restart
        );
        multi_project_lifecycle => (
            "foreground-contract",
            "multi-project-lifecycle",
            run_multi_project_lifecycle
        );
        provider_installers_contract => (
            "foreground-contract",
            "provider-installers-contract",
            run_provider_installers_contract
        );
    }

    fn assert_grapheme_lookup() {
        let mut display = Display::new(30, 6);
        display.feed("\x1b[2;4H👩‍💻 💻 e\u{301} e!".as_bytes());
        assert_eq!(display.find("💻"), Some((6, 1)));
        assert_eq!(display.find("👩"), None);
        assert_eq!(display.find("e"), Some((11, 1)));
        assert_eq!(display.find("💻 e\u{301}"), Some((6, 1)));
        assert_eq!(display.find("e!"), Some((11, 1)));
    }

    fn abandon_foreground() {
        let mut fixture = Fixture::new(|_, _| {});
        let mut tui = fixture.foreground(180, 45, Keyboard::Enhanced);
        leave_autofocused_composer(&mut tui);
        tui.wait_text("antislop");
        let status = tui.abort_and_reap().expect("abort and reap owned frontend");
        assert!(
            status.signal().is_some(),
            "unexpected abort status: {status}"
        );
        let captured = tui.display.raw.len();
        drop(tui);
        eprintln!("abandoned frontend reaped with {status}; saved at least {captured} PTY bytes");
        fixture.stop();
    }

    fn exercise(keyboard: Keyboard) {
        let mut fixture =
            Fixture::new(|store, conversation| {
                store.append_event(conversation, None, None, "approval_requested", &json!({
                "request": "foreground-seed", "role": "worker:fixture", "provider": "codex",
                "decider": "user", "summary": "Foreground decision fixture",
                "options": [
                    {"id":"allow", "label":"Allow", "decision":"allow_once"},
                    {"id":"deny", "label":"Deny", "decision":"deny"}
                ]
            })).unwrap();
            });
        let mut tui = fixture.foreground(120, 27, keyboard);
        tui.wait_text("Foreground decision fixture");
        tui.assert_active();
        let dismiss = tui.wait_text("esc back");
        tui.click(dismiss.0, dismiss.1);
        tui.wait_for("decision relinquishes input on mouse click", |display| {
            display.find("enter confirm").is_none()
        });
        let compose = tui.wait_text("i type");
        tui.click(compose.0, compose.1);
        let (hint, send): (&str, &[u8]) = match keyboard {
            Keyboard::Enhanced => ("ctrl enter send", b"\x1b[13;5u"),
            Keyboard::Degraded => ("ctrl s send", b"\x13"),
        };
        tui.wait_text(hint);
        tui.paste(DRAFT);
        let (x, y) = tui.wait_text(DRAFT);
        assert!(
            tui.display
                .cells()
                .iter()
                .any(|cell| cell.x == x as usize + "foreground ".len()
                    && cell.y == y as usize
                    && cell.text == "👩‍💻"
                    && cell.width == 2)
        );
        assert_eq!(fixture.sent_count(DRAFT), 0);
        tui.resize(44, 4);
        tui.wait_text("Terminal too small (min. 12x5 required)");
        tui.resize(100, 25);
        tui.wait_text(DRAFT);
        tui.wait_text("enter send");
        tui.key(send);
        tui.wait_for("submitted draft clears visibly", |display| {
            display.find(DRAFT).is_none()
        });
        crate::common::wait_until("pasted message missing from durable history", || {
            fixture.sent_count(DRAFT) == 1
        });
        crate::common::wait_until("the owned provider did not start", || {
            fixture.provider_started()
        });
        tui.key(b"\x03");
        tui.assert_restored();
        drop(tui);
        fixture.stop();
    }

    fn run_non_git_options_and_restart() {
        let custom = include_str!("../../examples/antislop.toml")
            .replace("local_commits = true", "local_commits = false");
        let mut fixture = Fixture::with_options(
            FixtureOptions {
                git: false,
                custom_config_toml: Some(custom),
            },
            |_, _| {},
            |store, conversation| {
                store
                    .add_message(conversation, "user", "non-git-seed")
                    .unwrap();
            },
        );
        assert!(
            !fixture.project.join(".git").exists(),
            "non-Git fixture must not initialize .git"
        );
        let config_text = std::fs::read_to_string(fixture.project.join("antislop.toml")).unwrap();
        assert!(
            config_text.contains("local_commits = false"),
            "custom_config_toml was not written"
        );
        let pid_before = fixture
            .client()
            .call(&Request::Control(ControlRequest::Identity))
            .unwrap()["pid"]
            .as_i64()
            .expect("daemon pid before restart");
        assert_eq!(fixture.sent_count("non-git-seed"), 1);

        fixture.restart_daemon();

        let pid_after = fixture
            .client()
            .call(&Request::Control(ControlRequest::Identity))
            .unwrap()["pid"]
            .as_i64()
            .expect("daemon pid after restart");
        assert_ne!(
            pid_before, pid_after,
            "restart_daemon must launch a fresh daemon process"
        );
        assert_eq!(
            fixture.sent_count("non-git-seed"),
            1,
            "SQLite state must be preserved across restart_daemon"
        );
        fixture.stop();
    }

    fn run_multi_project_lifecycle() {
        let mut mp = MultiProjectFixture::new();
        assert_ne!(mp.project_dir(0), mp.project_dir(1));
        assert_ne!(mp.project_dir(0), mp.unopened_dir());
        assert!(mp.unopened_dir().join("antislop.toml").is_file());

        let pid0 = mp
            .client(0)
            .call(&Request::Control(ControlRequest::Identity))
            .unwrap()["pid"]
            .as_i64()
            .expect("project 0 daemon pid");
        let pid1 = mp
            .client(1)
            .call(&Request::Control(ControlRequest::Identity))
            .unwrap()["pid"]
            .as_i64()
            .expect("project 1 daemon pid");
        assert_ne!(pid0, pid1, "pre-launched daemons must be distinct");

        let mut tui = mp.foreground(0, 120, 30, Keyboard::Enhanced);
        helpers::leave_autofocused_composer(&mut tui);
        tui.wait_text("i type");
        tui.assert_active();

        // Open the third unopened directory via `O`, which dynamically
        // spawns a third daemon under the isolated ANTISLOP_STATE_ROOT.
        tui.key(b"O");
        tui.wait_text("p1");
        tui.paste(&mp.unopened_dir().display().to_string());
        tui.key(helpers::ENTER);

        let unopened_state = mp.unopened_state_dir();
        crate::common::wait_until("unopened_dir daemon dynamically spawned", || {
            unopened_state.exists()
                && Client::at(&unopened_state)
                    .call(&Request::Control(ControlRequest::Identity))
                    .is_ok()
        });
        let pid2 = Client::at(&unopened_state)
            .call(&Request::Control(ControlRequest::Identity))
            .unwrap()["pid"]
            .as_i64()
            .expect("unopened_dir daemon pid");
        assert_ne!(pid2, pid0);
        assert_ne!(pid2, pid1);

        tui.key(helpers::QUIT);
        tui.assert_restored();
        drop(tui);

        mp.stop();
        assert!(
            !socket(&unopened_state).exists(),
            "unopened_dir daemon socket must be removed by MultiProjectFixture::stop"
        );
    }

    fn run_provider_installers_contract() {
        // Verify cases! emitted REGISTERED_IDS for this module.
        assert!(REGISTERED_IDS.contains(&"foreground-contract"));

        let mut fixture = Fixture::configured(
            |root, _| {
                let disc_ok = providers::install_discovery_provider(
                    root,
                    providers::DiscoveryMode::Success(vec![
                        "model-alpha".into(),
                        "model-beta".into(),
                    ]),
                );
                let out = std::process::Command::new(&disc_ok)
                    .arg("models")
                    .output()
                    .unwrap();
                assert!(out.status.success());
                let stdout = String::from_utf8_lossy(&out.stdout);
                assert!(stdout.contains("model-alpha") && stdout.contains("model-beta"));

                let disc_fail = providers::install_discovery_provider(
                    root,
                    providers::DiscoveryMode::Failure("synthetic discovery failure".into()),
                );
                let out = std::process::Command::new(&disc_fail)
                    .arg("--list-models")
                    .output()
                    .unwrap();
                assert!(!out.status.success());
                assert!(
                    String::from_utf8_lossy(&out.stderr).contains("synthetic discovery failure")
                );

                // Verify interactive PTY provider logs PID and exits on sentinel.
                let pty_bin = providers::install_interactive_pty_provider(root);
                std::fs::write(root.join("pty-exit"), "stop").unwrap();
                let out = std::process::Command::new(&pty_bin).output().unwrap();
                assert!(out.status.success());
                assert!(String::from_utf8_lossy(&out.stdout).contains("PTY-READY"));
                std::fs::remove_file(root.join("pty-exit")).unwrap();

                // Verify approval and workflow installers produce executable launchers.
                let approval_bin = providers::install_approval_provider(root);
                assert!(approval_bin.is_file());
                let workflow_bin = providers::install_workflow_provider(
                    root,
                    r#"print(json.dumps({"type":"item.completed","item":{"type":"agent_message","text":"workflow ok"}}))"#,
                );
                assert!(workflow_bin.is_file());
            },
            |_, _| {},
        );
        assert!(
            fixture.provider_pids().len() >= 3,
            "discovery and interactive providers must append PIDs to provider-pids.log"
        );
        fixture.stop();
    }
}

fn assert_split_stream() {
    const OSC: &[u8] = b"\x1b]52;c;Zml4dHVyZQ==\x1b\\";
    let input = [
        b"\x1b[2;4H\x1b[1;3;4;38;2;17;34;51;48;5;123m".as_slice(),
        "👩‍💻e\u{301}界".as_bytes(),
        b"\x1b[0mX\x1b[?25l",
        OSC,
    ]
    .concat();
    for mut cuts in [
        vec![input.len()],
        vec![
            1,
            5,
            14,
            33,
            39,
            43,
            46,
            49,
            51,
            input.len() - 1,
            input.len(),
        ],
        (1..=input.len()).collect(),
    ] {
        cuts.sort_unstable();
        let mut display = Display::new(30, 6);
        let mut start = 0;
        for &end in &cuts {
            display.feed(&input[start..end]);
            // Publish cells between reads, including partial UTF-8/CSI/OSC.
            let _ = display.cells();
            start = end;
        }
        let cells = display.cells();
        let row: Vec<_> = cells
            .iter()
            .filter(|cell| cell.y == 1 && (3..9).contains(&cell.x))
            .map(|cell| (cell.x, cell.text.as_str(), cell.width, cell.continuation_of))
            .collect();
        assert_eq!(
            row,
            [
                (3, "👩‍💻", 2, None),
                (4, "", 0, Some(3)),
                (5, "e\u{301}", 1, None),
                (6, "界", 2, None),
                (7, "", 0, Some(6)),
                (8, "X", 1, None),
            ],
            "split points {cuts:?}"
        );
        assert_eq!(display.cursor(), (9, 1, false), "split points {cuts:?}");
        let style = &cells
            .iter()
            .find(|cell| cell.x == 3 && cell.y == 1)
            .unwrap()
            .style;
        assert_eq!(style.intensity(), Intensity::Bold);
        assert!(style.italic());
        assert_eq!(style.underline(), Underline::Single);
        assert_eq!(
            style.foreground(),
            ColorAttribute::TrueColorWithDefaultFallback((17u8, 34u8, 51u8).into())
        );
        assert_eq!(style.background(), ColorAttribute::PaletteIndex(123));
        assert_eq!(display.raw, input);
        assert!(display.raw.ends_with(OSC));
    }
}

#[path = "shell.rs"]
mod shell;

#[path = "editor.rs"]
mod editor;

/// Aggregated `REGISTERED_IDS` emitted by `support::cases!` from every E2E
/// module. This is the single place the coverage ledger is reconciled.
fn all_registered_ids() -> Vec<&'static str> {
    let mut ids = Vec::new();
    for module_ids in [
        shell::REGISTERED_IDS,
        editor::REGISTERED_IDS,
        super::canvas::REGISTERED_IDS,
        super::workbench::REGISTERED_IDS,
        super::diff::REGISTERED_IDS,
        super::decision_queue::REGISTERED_IDS,
        super::plan::REGISTERED_IDS,
        super::flow::REGISTERED_IDS,
        super::recovery::REGISTERED_IDS,
        super::pickers::REGISTERED_IDS,
        super::config::REGISTERED_IDS,
        super::modals::REGISTERED_IDS,
        super::faults::REGISTERED_IDS,
        super::delivery_faults::REGISTERED_IDS,
        super::review::REGISTERED_IDS,
    ] {
        ids.extend(module_ids.iter().copied());
    }
    ids
}

/// The 13 valid surface prefixes for registered E2E case IDs.
const VALID_SURFACE_PREFIXES: [&str; 13] = [
    "UI-SH-", "UI-CV-", "UI-WB-", "UI-DF-", "UI-ED-", "UI-DQ-", "UI-PL-", "UI-FL-", "UI-RC-",
    "UI-PK-", "UI-CF-", "UI-MO-", "UI-RV-",
];

#[test]
fn all_original_cases_registered() {
    let registered = all_registered_ids();

    // Every frozen baseline case must have at least one compiled executable
    // test in the aggregated ledger.
    let frozen: Vec<&str> = ORIGINAL.lines().collect();
    let missing: Vec<&&str> = frozen
        .iter()
        .filter(|id| !registered.contains(id))
        .collect();
    assert!(
        missing.is_empty(),
        "baseline cases without a registered E2E test: {missing:?}"
    );

    // Every registered `UI-*` ID must use one of the 13 valid surface
    // prefixes (non-`UI-` identities such as harness contract cases are
    // outside the surface ledger).
    let invalid_prefixes: Vec<&&str> = registered
        .iter()
        .filter(|id| {
            id.starts_with("UI-")
                && !VALID_SURFACE_PREFIXES
                    .iter()
                    .any(|prefix| id.starts_with(prefix))
        })
        .collect();
    assert!(
        invalid_prefixes.is_empty(),
        "registered IDs with invalid surface prefixes: {invalid_prefixes:?}"
    );

    // The frozen ledger itself must stay untouched: 70 unique baseline IDs,
    // reconciled by `original_case_contract` against the case document.
    assert_eq!(
        frozen.len(),
        70,
        "original-cases.txt must stay frozen at 70 IDs"
    );
    let unique: std::collections::BTreeSet<&&str> = frozen.iter().collect();
    assert_eq!(
        unique.len(),
        70,
        "original-cases.txt must not contain duplicates"
    );
}

#[test]
fn original_case_contract() {
    let source = include_str!("../../docs/ui-e2e-test-cases.md");
    let headings: Vec<_> = source
        .lines()
        .filter_map(|line| {
            let (id, _) = line.strip_prefix("### `")?.split_once("`: ")?;
            id.starts_with("UI-").then_some(id)
        })
        .collect();
    let frozen: Vec<_> = ORIGINAL.lines().collect();
    assert_eq!(frozen.len(), 70);
    assert_eq!(
        frozen
            .iter()
            .copied()
            .collect::<std::collections::BTreeSet<_>>()
            .len(),
        70
    );
    assert_eq!(frozen, headings);
}
