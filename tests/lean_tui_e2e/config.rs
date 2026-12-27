//! Configuration Editor and Model Discovery E2E cases (UI-CF-001..005).
//!
//! Navigation is anchored on friendly rendered labels and the actual cursor
//! row, so presentation changes cannot silently hide a stale raw-path wait.

use crate::support::helpers::{
    BACKSPACE, CTRL_O, CTRL_R, CTRL_S, DOWN, ENTER, ESC, TAB, UP, escape,
    leave_autofocused_composer, settle,
};
use crate::support::providers::{DiscoveryMode, install_discovery_provider};
use crate::support::{Fixture, FixtureOptions, Foreground, Keyboard, MultiProjectFixture, cases};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

const CTRL_N_BYTE: &[u8] = b"\x0e";
const CTRL_D_BYTE: &[u8] = b"\x04";
/// Shift+Right / Shift+Left section navigation (kitty CSI-u modifiers).
const SHIFT_RIGHT: &[u8] = b"\x1b[1;2C";
const SHIFT_LEFT: &[u8] = b"\x1b[1;2D";
const HOME: &[u8] = b"\x1b[H";
const END: &[u8] = b"\x1b[F";
const F2: &[u8] = b"\x1b[12~";

cases! {
    ui_cf_001_navigation_and_save => ("UI-CF-001", "nav_gemini_hint_comment_save", ui_cf_001);
    ui_cf_002_structural_edits => ("UI-CF-002", "add_delete_and_orchestration_guard", ui_cf_002);
    ui_cf_003_model_discovery => ("UI-CF-003", "async_cache_invalidation_and_error", ui_cf_003);
    ui_cf_004_validation_conflict_reload => ("UI-CF-004", "validation_conflict_and_reload", ui_cf_004);
    ui_cf_005_compact_and_help => ("UI-CF-005", "compact_pager_help_and_picker", ui_cf_005);
}

/// The UI-CF-001 workspace TOML: comments to preserve, a Gemini profile with
/// model and effort fields, and the routing baseline the guard needs.
const CUSTOM_TOML: &str = r#"# User preserved comment
schema_version = 6

[orchestrator]
profile = "default"

[policy]
local_commits = true
single_agent = false

[providers.gemini]
binary = "echo"

[profiles.default]
provider = "gemini"
model = "gemini-2.5-pro"
effort = "high"

[routing.orchestration]
executor = "default"
reviewer = "default"

[routing.options]
executor = "default"
reviewer = "default"

[routing.planning]
executor = "default"
reviewer = "default"

[routing.code_quality]
executor = "default"
reviewer = "default"

[routing.security_performance]
executor = "default"
reviewer = "default"

[routing.testing]
executor = "default"
reviewer = "default"

[routing.implementation]
executor = "default"
reviewer = "default"

[routing.analysis]
executor = "default"
reviewer = "default"

[routing.architecture]
executor = "default"
reviewer = "default"
"#;

fn custom_fixture() -> Fixture {
    Fixture::with_options(
        FixtureOptions {
            custom_config_toml: Some(CUSTOM_TOML.to_string()),
            ..FixtureOptions::default()
        },
        |_, _| {},
        |_, _| {},
    )
}

/// Wait until the config file on disk contains every needle.
fn wait_for_file(fixture: &Fixture, needles: &[&str]) -> String {
    let path = fixture.project.join("antislop.toml");
    let deadline = Instant::now() + Duration::from_secs(120);
    loop {
        let content = std::fs::read_to_string(&path).unwrap();
        if needles.iter().all(|needle| content.contains(needle)) {
            return content;
        }
        assert!(
            Instant::now() < deadline,
            "antislop.toml never contained {needles:?}"
        );
        std::thread::sleep(Duration::from_millis(100));
    }
}

/// Derive canonical leaf counts from the fixture rather than pinning a
/// presentation-specific number in the PTY test. Optional launch leaves are
/// synthesized by ConfigEditor just as they are in the live panel.
fn fixture_field_count(fixture: &Fixture, section: &str) -> usize {
    let path = fixture.project.join("antislop.toml");
    let source = std::fs::read_to_string(&path).unwrap();
    let editor = antislop::lean::tui::config::ConfigEditor::new(
        &source,
        path.to_string_lossy().into_owned(),
    )
    .unwrap();
    editor
        .fields
        .iter()
        .filter(|field| field.path.first().map(String::as_str) == Some(section))
        .count()
}

/// Navigate by the friendly control label and its actual cursor row.  This
/// avoids coupling UI behavior to alphabetical flattening or raw TOML paths.
fn navigate_to(fg: &mut Foreground, label: &str) {
    // A half-drawn frame can show the cursor elsewhere, and this only moves down.
    settle(fg);
    for _ in 0..100 {
        if let Some((_, row)) = fg.display.find(label)
            && fg.display.cursor().1 == i64::from(row)
        {
            return;
        }
        fg.key(DOWN);
        settle(fg);
    }
    panic!(
        "could not navigate to friendly control {label:?}; screen:\n{}",
        fg.display.text()
    );
}

/// Navigate by the visible value on a compact field row. Compact rendering
/// intentionally shortens the friendly label, so a full `profile: field`
/// label is not a reliable cursor anchor at 39x12 or 12x5.
fn navigate_to_value(fg: &mut Foreground, value: &str) {
    // A half-drawn frame can show the cursor elsewhere, and this only moves down.
    settle(fg);
    for _ in 0..100 {
        if let Some((_, row)) = fg.display.find(value)
            && fg.display.cursor().1 == i64::from(row)
        {
            return;
        }
        fg.key(DOWN);
        settle(fg);
    }
    panic!(
        "could not navigate to visible compact value {value:?}; screen:\n{}",
        fg.display.text()
    );
}

fn select_section(fg: &mut Foreground, marker: &str) {
    for _ in 0..6 {
        if fg.display.find(marker).is_some() {
            return;
        }
        fg.key(SHIFT_RIGHT);
        settle(fg);
    }
    panic!(
        "could not select section {marker:?}; screen:\n{}",
        fg.display.text()
    );
}

fn select_compact_section(fg: &mut Foreground, position: usize) {
    select_section(fg, &format!("{position}/6"));
}

fn navigate_to_back(fg: &mut Foreground, label: &str) {
    // A half-drawn frame can show the cursor elsewhere, and this only moves up.
    settle(fg);
    for _ in 0..100 {
        if let Some((_, row)) = fg.display.find(label)
            && fg.display.cursor().1 == i64::from(row)
        {
            return;
        }
        fg.key(UP);
        settle(fg);
    }
    panic!(
        "could not navigate backward to friendly control {label:?}; screen:\n{}",
        fg.display.text()
    );
}

fn ui_cf_001() {
    let mut fixture = custom_fixture();
    let mut fg = fixture.foreground(160, 50, Keyboard::Degraded);
    leave_autofocused_composer(&mut fg);
    fg.assert_active();

    // Open the Config Editor (`C`) and check the section list.
    fg.key(b"C");
    fg.wait_text("Configuration (project)");
    fg.wait_text("> Orchestrator (1)");

    // Field navigation into policy; cycle a boolean choice field.
    fg.key(DOWN);
    fg.wait_text("> Policy (2)");
    fg.wait_text("Local commits");
    fg.key(ENTER);
    fg.wait_text("[ Off ]");

    // Section navigation with Shift+Right/Shift+Left.
    fg.key(SHIFT_RIGHT);
    fg.wait_text("> Profiles (7)");
    fg.key(SHIFT_RIGHT);
    fg.wait_text("> Providers (3)");
    fg.key(SHIFT_LEFT);
    fg.key(SHIFT_LEFT);
    fg.wait_text("> Policy (2)");
    fg.key(SHIFT_LEFT);
    fg.wait_text("> Orchestrator (1)");

    // Navigate to the default profile's effort control and observe the
    // Gemini advisory.
    navigate_to(&mut fg, "default: Reasoning effort choice");
    fg.wait_text("Gemini CLI has no effort control; it is ignored.");

    // Cycle the effort choice field: high -> xhigh -> low -> medium -> high.
    fg.key(ENTER);
    fg.wait_text("[ Xhigh ]");
    fg.key(ENTER);
    fg.wait_text("[ Low ]");
    fg.key(ENTER);
    fg.wait_text("[ Medium ]");
    fg.key(ENTER);
    fg.wait_text("[ High ]");

    // Dirty the model field, hide with Esc, and reopen: the dirty draft is
    // retained rather than reloaded from disk.
    navigate_to(&mut fg, "default: Model override");
    fg.key(BACKSPACE);
    fg.wait_for("model field dirtied", |display| {
        display.find("gemini-2.5-pro").is_none()
    });
    fg.key(ESC);
    fg.wait_for("editor hidden", |display| {
        display.find("Configuration (project)").is_none()
    });
    fg.key(b"C");
    fg.wait_text("Configuration (project)");
    settle(&mut fg);
    assert!(
        fg.display.find("gemini-2.5-pro").is_none(),
        "reopening must retain the dirty draft, not reload the saved value"
    );

    // Ctrl+S saves: comments and formatting are preserved and the dirty edit
    // is the one persisted.
    fg.key(CTRL_S);
    let on_disk = wait_for_file(&fixture, &["# User preserved comment", "gemini-2.5-pr\""]);
    assert!(
        on_disk.contains("single_agent = false"),
        "the cycled choice field must be persisted"
    );
}

fn ui_cf_002() {
    let mut fixture = Fixture::new(|_, _| {});
    let profile_fields = fixture_field_count(&fixture, "profiles");
    let routing_fields = fixture_field_count(&fixture, "routing");
    let mut fg = fixture.foreground(160, 50, Keyboard::Degraded);
    leave_autofocused_composer(&mut fg);
    fg.assert_active();

    fg.key(b"C");
    fg.wait_text("Configuration (project)");

    // Adding a profile with Ctrl+N appends the entry immediately.
    fg.key(SHIFT_RIGHT);
    fg.key(SHIFT_RIGHT);
    fg.wait_text(&format!("> Profiles ({profile_fields})"));
    fg.key(CTRL_N_BYTE);
    fg.wait_text("new-profile-1");
    fg.key(CTRL_S);
    let on_disk = wait_for_file(&fixture, &["new-profile-1"]);
    assert!(
        on_disk.contains("[profiles.new-profile-1]"),
        "the added profile must serialize cleanly on save"
    );
    // The daemon writes the file before its reply reaches the editor, and the
    // editor drops every key while that reply is pending. The saved status is
    // set together with the pending flag, so waiting for it is the only sound
    // point to send the next navigation keys.
    fg.wait_text("Saved and applied live.");

    // Navigate to the baseline orchestration route by its friendly control.
    fg.key(SHIFT_RIGHT);
    fg.key(SHIFT_RIGHT);
    fg.wait_text(&format!("> Routing ({routing_fields})"));
    navigate_to(&mut fg, "Orchestration: Executor profile");

    // Deleting the entry removes it from the field list...
    fg.key(CTRL_D_BYTE);
    fg.wait_text(&format!("> Routing ({})", routing_fields - 2));

    // ...but saving is rejected by the baseline routing.orchestration guard,
    // and the file on disk keeps the entry.
    fg.key(CTRL_S);
    fg.wait_text("Cannot remove routing.orchestration.");
    settle(&mut fg);
    let on_disk = std::fs::read_to_string(fixture.project.join("antislop.toml")).unwrap();
    assert!(
        on_disk.contains("[routing.orchestration]"),
        "the rejected save must not modify the file"
    );
}

/// A two-profile workspace whose every provider resolves to the fixture's
/// discovery-provider launcher, so Ctrl+O discovery is deterministic.
const DISCOVERY_TOML: &str = r#"schema_version = 6

[orchestrator]
profile = "alpha"

[policy]
local_commits = true
single_agent = false

[providers.agy]
binary = "codex"

[providers.gemini]
binary = "codex"

[providers.opencode]
binary = "codex"

[providers.pi]
binary = "codex"

[profiles.alpha]
provider = "gemini"
model = "base-model"
effort = "high"

[profiles.beta]
provider = "agy"
model = "beta-model"
effort = "high"

[routing.orchestration]
executor = "alpha"
reviewer = "beta"

[routing.options]
executor = "alpha"
reviewer = "beta"

[routing.planning]
executor = "alpha"
reviewer = "beta"

[routing.code_quality]
executor = "alpha"
reviewer = "beta"

[routing.security_performance]
executor = "alpha"
reviewer = "beta"

[routing.testing]
executor = "alpha"
reviewer = "beta"

[routing.implementation]
executor = "alpha"
reviewer = "beta"

[routing.analysis]
executor = "alpha"
reviewer = "beta"

[routing.architecture]
executor = "alpha"
reviewer = "beta"
"#;

fn ui_cf_003() {
    let mut fixture = Fixture::with_options(
        FixtureOptions {
            custom_config_toml: Some(DISCOVERY_TOML.to_string()),
            ..FixtureOptions::default()
        },
        |_, _| {},
        |_, _| {},
    );
    // Route every provider launch through the deterministic discovery
    // provider, which answers `models`/`--list-models` and logs each call.
    let root: PathBuf = fixture.project.parent().unwrap().to_path_buf();
    install_discovery_provider(
        &root,
        DiscoveryMode::Success(vec![
            "model-alpha (alpha)".into(),
            "model-beta (beta)".into(),
        ]),
    );
    let launcher = root.join("codex");
    std::fs::write(
        &launcher,
        "#!/bin/sh\nroot=$(dirname -- \"$0\")\nprintf '%s\\n' \"$$\" >> \"$root/provider-pids.log\"\nexec \"$root/discovery-provider\" \"$@\"\n",
    )
    .unwrap();
    set_executable(&launcher);

    let mut fg = fixture.foreground(160, 50, Keyboard::Degraded);
    leave_autofocused_composer(&mut fg);
    fg.assert_active();

    fg.key(b"C");
    fg.wait_text("Configuration (project)");

    // Navigate to the alpha model control and run discovery (Ctrl+O).
    fg.key(SHIFT_RIGHT);
    fg.key(SHIFT_RIGHT);
    navigate_to(&mut fg, "alpha: Model override");
    fg.wait_text("base-model");
    fg.key(CTRL_O);
    fg.wait_text("Models for alpha profile");
    fg.wait_text("model-alpha");
    fg.wait_text("model-beta");
    let calls_after_success = fixture.provider_pids().len();
    assert!(
        calls_after_success >= 1,
        "discovery must invoke the provider"
    );

    // Confirming a candidate writes it into the model field.
    fg.key(ENTER);
    fg.wait_for("picker closed after pick", |display| {
        display.find("Models for alpha profile").is_none()
    });
    fg.wait_text("alpha: Model override");
    fg.wait_text("model-alpha");

    // Reopening uses the cache: no redundant provider invocation.
    fg.key(CTRL_O);
    fg.wait_text("Models for alpha profile");
    fg.wait_text("model-alpha");
    fg.pump_for(Duration::from_millis(1500));
    assert_eq!(
        fixture.provider_pids().len(),
        calls_after_success,
        "a cached discovery must not re-invoke the provider CLI"
    );
    fg.key(ESC);
    fg.wait_text("Model picker closed; the model field is unchanged.");

    install_discovery_provider(
        &root,
        DiscoveryMode::SlowSuccess(
            Duration::from_millis(2000),
            vec!["slow-model (slow)".into()],
        ),
    );
    let calls_before_slow = fixture.provider_pids().len();
    navigate_to_back(&mut fg, "alpha: Provider choice");
    fg.wait_text("[ gemini ]");
    fg.key(ENTER);
    fg.wait_text("[ opencode ]");
    navigate_to(&mut fg, "alpha: Model override");
    fg.wait_text("model-alpha");
    fg.pump_for(Duration::from_millis(400));
    assert_eq!(
        fixture.provider_pids().len(),
        calls_before_slow,
        "editing and navigating must not launch a listing"
    );
    fg.key(CTRL_O);
    fg.wait_text("Discovering models...");
    let deadline = Instant::now() + Duration::from_secs(120);
    while fixture.provider_pids().len() == calls_before_slow {
        assert!(Instant::now() < deadline, "Ctrl+O must start the listing");
        fg.pump_for(Duration::from_millis(50));
    }
    escape(&mut fg);
    fg.wait_text("Model picker closed; the model field is unchanged.");
    navigate_to_back(&mut fg, "alpha: Profile arguments");
    fg.key(END);
    fg.key(BACKSPACE);
    fg.key(BACKSPACE);
    fg.key(b"[\"--extra\"]");
    install_discovery_provider(
        &root,
        DiscoveryMode::Success(vec!["fresh-model (fresh)".into()]),
    );
    navigate_to(&mut fg, "alpha: Model override");
    fg.wait_text("model-alpha");
    fg.key(CTRL_O);
    fg.wait_text("fresh-model");
    fg.pump_for(Duration::from_millis(3000));
    assert!(
        fg.display.find("slow-model").is_none(),
        "the stale slow reply must be discarded, not shown"
    );
    fg.wait_text("fresh-model");
    fg.key(ESC);
    fg.wait_text("Model picker closed; the model field is unchanged.");

    // A failing CLI surfaces the raw error inside the open picker. Pointing
    // the profile binary at a failing executable targets an uncached listing.
    let failing = fixture.project.join("failing-cli");
    std::fs::write(
        &failing,
        "#!/bin/sh\nprintf '%s\\n' \"$$\" >> \"$(dirname -- \"$0\")/../provider-pids.log\"\necho discovery-failed-err >&2\nexit 1\n",
    )
    .unwrap();
    set_executable(&failing);
    navigate_to_back(&mut fg, "alpha: Binary override");
    fg.wait_text("(not set)");
    fg.key(b"./failing-cli");
    navigate_to(&mut fg, "alpha: Model override");
    fg.wait_text("model-alpha");
    fg.key(CTRL_O);
    fg.wait_text("discovery-failed-err");
    // The failed live listing falls back to the built-in catalog (the profile
    // provider is opencode at this point): the open picker carries the raw
    // stderr line, the catalog source line AND the catalog candidates
    // together — the status never hides the list.
    fg.wait_text("Source: built-in catalog (live listing failed)");
    fg.wait_text("opencode/big-pickle");
    fg.key(ESC);
    fg.wait_text("Model picker closed; the model field is unchanged.");
    // Reopening serves the cached fallback: the picker opens again with the
    // raw failure, the catalog source line and the catalog candidates.
    fg.key(CTRL_O);
    fg.wait_text("discovery-failed-err");
    fg.wait_text("Enter pick");
    fg.wait_text("Source: built-in catalog (live listing failed)");
    fg.wait_text("opencode/big-pickle");
    // The overlay intentionally occludes part of the underlying card. Close
    // it before checking the friendly model control: the cached failed and
    // stale listings must not have changed the confirmed model draft.
    fg.key(ESC);
    fg.wait_text("Model picker closed; the model field is unchanged.");
    fg.wait_text("alpha: Model override");
    fg.wait_text("model-alpha");

    // Changing only the profile args targets a different command, so the
    // cached failing listing must not be served: reopening re-invokes the
    // CLI (now logged) and the raw failure still shows without moving the
    // confirmed model.
    let calls_before_args = fixture.provider_pids().len();
    navigate_to_back(&mut fg, "alpha: Profile arguments");
    fg.key(END);
    for _ in 0.."[\"--extra\"]".len() {
        fg.key(BACKSPACE);
    }
    fg.key(b"[\"--extra-2\"]");
    navigate_to(&mut fg, "alpha: Model override");
    fg.wait_text("model-alpha");
    fg.key(CTRL_O);
    fg.wait_text("discovery-failed-err");
    assert!(
        fixture.provider_pids().len() > calls_before_args,
        "an args change must invalidate the cached listing and re-invoke"
    );
    fg.key(ESC);
    fg.wait_text("Model picker closed; the model field is unchanged.");
    fg.wait_text("alpha: Model override");
    fg.wait_text("model-alpha");

    workspace_switch_discovery_phase();
}

/// Per-project config whose gemini provider launches a workspace-relative
/// wrapper, so discovery must run in the owning project directory.
fn workspace_config(wrapper: &str, model: &str) -> String {
    format!(
        "schema_version = 6\n\n[orchestrator]\nprofile = \"default\"\n\n[policy]\nlocal_commits = true\nsingle_agent = false\n\n[providers.gemini]\nbinary = \"{wrapper}\"\n\n[profiles.default]\nprovider = \"gemini\"\nmodel = \"{model}\"\neffort = \"high\"\n\n[routing.orchestration]\nexecutor = \"default\"\nreviewer = \"default\"\n\n[routing.options]\nexecutor = \"default\"\nreviewer = \"default\"\n\n[routing.planning]\nexecutor = \"default\"\nreviewer = \"default\"\n\n[routing.code_quality]\nexecutor = \"default\"\nreviewer = \"default\"\n\n[routing.security_performance]\nexecutor = \"default\"\nreviewer = \"default\"\n\n[routing.testing]\nexecutor = \"default\"\nreviewer = \"default\"\n\n[routing.implementation]\nexecutor = \"default\"\nreviewer = \"default\"\n\n[routing.analysis]\nexecutor = \"default\"\nreviewer = \"default\"\n\n[routing.architecture]\nexecutor = \"default\"\nreviewer = \"default\"\n"
    )
}

/// A harmless wrapper that records its cwd and arguments in the owning
/// project's `discovery.log`, then answers a listing after `delay_secs`.
fn install_workspace_wrapper(project: &Path, name: &str, delay_secs: u64, models: &[&str]) {
    let quoted = models
        .iter()
        .map(|model| format!("'{model}'"))
        .collect::<Vec<_>>()
        .join(" ");
    let script = format!(
        "#!/bin/sh\nprintf '%s %s\\n' \"$(pwd)\" \"$*\" >> discovery.log\nsleep {delay_secs}\nprintf '%s\\n' {quoted}\n"
    );
    let path = project.join(name);
    std::fs::write(&path, script).unwrap();
    set_executable(&path);
}

fn wait_for_log_line(project: &Path, needle: &str) -> String {
    let deadline = Instant::now() + Duration::from_secs(120);
    loop {
        if let Ok(content) = std::fs::read_to_string(project.join("discovery.log"))
            && content.contains(needle)
        {
            return content;
        }
        assert!(
            Instant::now() < deadline,
            "discovery.log in {} never contained {needle:?}",
            project.display()
        );
        std::thread::sleep(Duration::from_millis(100));
    }
}

fn open_help_from_detail(fg: &mut Foreground) {
    fg.key(F2);
    fg.wait_text("Esc back");
    fg.key(b"?");
    fg.wait_for("help over the detail page", |display| {
        display.find("Esc back").is_none()
    });
}

fn close_help_and_detail(fg: &mut Foreground) {
    escape(fg);
    fg.wait_text("Esc back");
    escape(fg);
    fg.wait_for("detail page closed", |display| {
        display.find("Esc back").is_none()
    });
}

/// Genuine PTY workspace switch: a slow discovery started in project A must
/// stay isolated while project B (switched to through the `O` picker)
/// discovers through its own relative wrapper, and an explicit B pick
/// persists only in B's file.
fn workspace_switch_discovery_phase() {
    let mut mp = MultiProjectFixture::with_configs(
        &workspace_config("./wrapper-a", "a-base"),
        &workspace_config("./wrapper-b", "b-base"),
        |_, _| {},
        |_, _| {},
    );
    let a = mp.project_dir(0).to_path_buf();
    let b = mp.project_dir(1).to_path_buf();
    install_workspace_wrapper(&a, "wrapper-a", 8, &["a-model (a)"]);
    install_workspace_wrapper(&b, "wrapper-b", 0, &["b-model-1 (one)", "b-model-2 (two)"]);
    let a_config_before = std::fs::read_to_string(a.join("antislop.toml")).unwrap();

    let mut fg = mp.foreground(0, 160, 50, Keyboard::Degraded);
    leave_autofocused_composer(&mut fg);
    fg.assert_active();
    fg.key(b"C");
    fg.wait_text("Configuration (project)");
    navigate_to(&mut fg, "default: Model override");
    fg.wait_text("a-base");
    fg.key(CTRL_O);
    fg.wait_text("Discovering models...");
    // A's wrapper is genuinely running (slow) in A's directory.
    let a_log = wait_for_log_line(&a, &a.display().to_string());
    assert!(
        a_log.contains("--list-models"),
        "A wrapper must receive the gemini listing argument: {a_log}"
    );
    assert!(
        !b.join("discovery.log").exists(),
        "A's discovery must not run in B"
    );

    // Switch workspace through the UI while A's fetch is still in flight.
    // Escape is deliberately settled: batching it with `O` would make
    // the terminal parser consume it as an escape prefix. The first Escape
    // closes only the picker; the second closes the editor so the global
    // project shortcut is reachable.
    escape(&mut fg);
    fg.wait_for("A model picker closed", |display| {
        display.find("Models for default profile").is_none()
    });
    escape(&mut fg);
    fg.wait_for("A config editor hidden", |display| {
        display.find("Configuration (project)").is_none()
    });
    fg.key(b"O");
    fg.wait_text("projects · Enter open · type a path");
    fg.key(b"/p1");
    fg.key(ENTER);
    fg.wait_text("antislop  p1");
    leave_autofocused_composer(&mut fg);
    fg.key(b"C");
    fg.wait_text("Configuration (project)");
    navigate_to(&mut fg, "default: Model override");
    fg.wait_text("b-base");

    // Type a draft value, then discover in B: B's own wrapper runs in B.
    fg.key(b"X");
    fg.wait_text("b-baseX");
    fg.key(CTRL_O);
    fg.wait_text("b-model-1");
    fg.wait_text("b-model-2");
    let b_log = wait_for_log_line(&b, &b.display().to_string());
    assert!(
        b_log.contains("--list-models"),
        "B wrapper must receive the gemini listing argument: {b_log}"
    );
    assert!(
        fg.display.find("a-model").is_none(),
        "B's picker must not show A's candidates"
    );

    // A's slow reply arrives during the B session: it must stay isolated
    // from B's screen and write nothing to either file.
    fg.pump_for(Duration::from_millis(9000));
    assert!(
        fg.display.find("a-model").is_none(),
        "the stale A reply must not surface in B"
    );
    assert_eq!(
        std::fs::read_to_string(a.join("antislop.toml")).unwrap(),
        a_config_before,
        "A's background reply must not write A's config"
    );

    // An explicit B selection persists the chosen B value in B only.
    fg.key(ENTER);
    fg.wait_for("picker closed after B pick", |display| {
        display.find("Models for default profile").is_none()
    });
    fg.wait_text("b-model-1");
    fg.key(CTRL_S);
    let b_on_disk = wait_for_file_at(&b, &["model = \"b-model-1\""]);
    assert!(
        !b_on_disk.contains("b-baseX"),
        "the picked value, not the typed draft, must be persisted"
    );
    assert_eq!(
        std::fs::read_to_string(a.join("antislop.toml")).unwrap(),
        a_config_before,
        "saving in B must not touch A's config"
    );
    fg.wait_text("Saved and applied live.");

    // Escape from the picker preserves a typed draft value.
    navigate_to_back(&mut fg, "default: Model override");
    fg.key(END);
    for _ in 0.."b-model-1".len() {
        fg.key(BACKSPACE);
    }
    fg.key(b"typed-b");
    fg.wait_text("typed-b");
    fg.key(CTRL_O);
    fg.wait_text("b-model-1");
    escape(&mut fg);
    fg.wait_text("Model picker closed; the model field is unchanged.");
    fg.wait_text("typed-b");

    mp.stop();
}

/// [`wait_for_file`] against an explicit project directory.
fn wait_for_file_at(project: &Path, needles: &[&str]) -> String {
    let path = project.join("antislop.toml");
    let deadline = Instant::now() + Duration::from_secs(120);
    loop {
        let content = std::fs::read_to_string(&path).unwrap();
        if needles.iter().all(|needle| content.contains(needle)) {
            return content;
        }
        assert!(
            Instant::now() < deadline,
            "antislop.toml in {} never contained {needles:?}",
            project.display()
        );
        std::thread::sleep(Duration::from_millis(100));
    }
}

fn ui_cf_004() {
    let mut fixture = custom_fixture();
    let config_path = fixture.project.join("antislop.toml");
    let mut fg = fixture.foreground(160, 50, Keyboard::Degraded);
    leave_autofocused_composer(&mut fg);
    fg.assert_active();

    fg.key(b"C");
    fg.wait_text("Configuration (project)");

    // Dirty an early field with an invalid boolean, then a routing field with
    // an unknown profile reference, leaving the cursor on the routing field.
    navigate_to(&mut fg, "Single agent");
    fg.key(b"tru");
    navigate_to(&mut fg, "Orchestration: Executor profile");
    fg.wait_text("[ default ]");
    fg.key(END);
    for _ in 0..7 {
        fg.key(BACKSPACE);
    }
    fg.key(b"ghost");
    fg.wait_text("[ ghost ]");

    // Ctrl+S fails validation: the cursor jumps to the first errored field
    // and the blocked save leaves the file untouched.
    let untouched = std::fs::read_to_string(&config_path).unwrap();
    let cursor_before = fg.display.cursor().1;
    fg.key(CTRL_S);
    fg.wait_text("ERROR:");
    // Settle so the jump frame is complete before reading the cursor row.
    settle(&mut fg);
    let (_, error_row) = fg
        .display
        .find("ERROR:")
        .expect("the errored field renders its error inline");
    let cursor_after = fg.display.cursor().1;
    assert_ne!(
        cursor_before, cursor_after,
        "the validation error must jump the cursor to the offending field"
    );
    assert_eq!(
        cursor_after as u16, error_row,
        "the cursor must land on the errored field's row"
    );
    let after_failed_save = std::fs::read_to_string(&config_path).unwrap();
    assert_eq!(
        after_failed_save, untouched,
        "the failed save must not write to disk"
    );

    // Repair the draft into a valid state (still dirty) so the next Ctrl+S
    // reaches the external-conflict guard instead of validation. The jump
    // left the selection on the errored field.
    fg.wait_text("Single agent");
    fg.wait_text("[ falsetru ]");
    fg.key(END);
    for _ in 0..8 {
        fg.key(BACKSPACE);
    }
    fg.key(b"true");
    fg.wait_text("[ On ]");
    navigate_to(&mut fg, "Orchestration: Executor profile");
    fg.wait_text("[ ghost ]");
    fg.key(END);
    for _ in 0..5 {
        fg.key(BACKSPACE);
    }
    fg.key(b"default");
    fg.wait_text("[ default ]");

    // External modification blocks Ctrl+S without overwriting the file.
    std::fs::write(
        &config_path,
        format!("{untouched}\n# external modification\n"),
    )
    .unwrap();
    fg.key(CTRL_S);
    fg.wait_text("Configuration changed externally");
    settle(&mut fg);
    let on_disk = std::fs::read_to_string(&config_path).unwrap();
    assert!(
        on_disk.contains("# external modification"),
        "the conflict must block the save from clobbering external changes"
    );
    assert!(
        !on_disk.contains("ghost"),
        "the blocked save must not persist the draft"
    );

    // Ctrl+R reloads cleanly and clears the conflict and the draft.
    fg.key(CTRL_R);
    fg.wait_for("reload replaces the draft", |display| {
        display.find("ERROR:").is_none()
    });
    fg.wait_text("Orchestrator profile");
    fg.wait_text("[ default ]");
    settle(&mut fg);
    let after = std::fs::read_to_string(&config_path).unwrap();
    assert!(
        after.contains("# external modification"),
        "a reload must not rewrite the file"
    );
}

fn set_executable(path: &Path) {
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
}

fn ui_cf_005() {
    let mut fixture = Fixture::with_options(
        FixtureOptions {
            custom_config_toml: Some(DISCOVERY_TOML.to_string()),
            ..FixtureOptions::default()
        },
        |_, _| {},
        |_, _| {},
    );
    let root: PathBuf = fixture.project.parent().unwrap().to_path_buf();
    install_discovery_provider(
        &root,
        DiscoveryMode::Success(vec!["model-alpha (alpha)".into()]),
    );
    let launcher = root.join("codex");
    std::fs::write(
        &launcher,
        "#!/bin/sh\nroot=$(dirname -- \"$0\")\nprintf '%s\\n' \"$$\" >> \"$root/provider-pids.log\"\nexec \"$root/discovery-provider\" \"$@\"\n",
    )
    .unwrap();
    set_executable(&launcher);

    // Compact geometry: below 40 columns, so the pager + field window
    // renders instead of the side-by-side panel.
    let mut fg = fixture.foreground(39, 12, Keyboard::Degraded);
    leave_autofocused_composer(&mut fg);
    fg.assert_active();
    fg.key(b"C");
    fg.wait_text("Config (project)");
    fg.wait_text("1/6");
    fg.key(DOWN);
    fg.wait_text("2/6");
    fg.key(SHIFT_RIGHT);
    fg.wait_text("3/6");

    // `?` is text in a field, so the context help opens from a detail page.
    open_help_from_detail(&mut fg);
    for _ in 0..30 {
        fg.key(DOWN);
    }
    fg.wait_text("Compact view");
    close_help_and_detail(&mut fg);
    fg.wait_text("Config (project)");

    // The model picker is a bounded full-area viewport at this size too.
    // Compact rows use shortened labels, so anchor on the actual value and
    // explicitly select the Profiles section before walking its fields.
    for _ in 0..5 {
        if fg.display.find("3/6").is_some() {
            break;
        }
        fg.key(SHIFT_RIGHT);
        settle(&mut fg);
    }
    fg.wait_text("3/6");
    navigate_to_value(&mut fg, "base-model");
    fg.key(CTRL_O);
    fg.wait_text("Models for alpha profile");
    fg.wait_text("model-alpha");
    fg.key(ENTER);
    fg.wait_for("picker closed after pick", |display| {
        display.find("Models for alpha profile").is_none()
    });
    fg.wait_text("model-alpha");

    // Save from the compact view, then close with Esc.
    fg.key(CTRL_S);
    let on_disk = wait_for_file(&fixture, &["model-alpha"]);
    assert!(
        on_disk.contains("model = \"model-alpha\""),
        "compact save must persist the picked model"
    );
    fg.wait_text("Saved and applied live.");
    fg.key(ESC);
    fg.wait_for("editor hidden", |display| {
        display.find("Config (project)").is_none()
    });

    compact_actions_phase();
    compact_tiny_phase();
    compact_add_delete_phase(12, 5);
    compact_add_delete_phase(39, 12);
    compact_edit_reload_phase();
    compact_error_phase();
    unicode_theme_phase();
    audited_sizes_phase();
}

fn compact_actions_phase() {
    let mut fixture = Fixture::with_options(
        FixtureOptions {
            custom_config_toml: Some(DISCOVERY_TOML.to_string()),
            ..FixtureOptions::default()
        },
        |_, _| {},
        |_, _| {},
    );
    let mut fg = fixture.foreground(39, 12, Keyboard::Degraded);
    leave_autofocused_composer(&mut fg);
    fg.assert_active();
    fg.key(b"C");
    fg.wait_text("Config (project)");
    select_compact_section(&mut fg, 3);
    navigate_to_value(&mut fg, "base-model");
    fg.key(END);
    fg.key(b"-zq");
    for (columns, rows) in [(39, 12), (60, 8)] {
        fg.resize(columns, rows);
        settle(&mut fg);
        fg.wait_text("base-model-zq");
        println!("--- config {columns}x{rows} ---\n{}", fg.display.text());
        for action in [
            "Ctrl+S save",
            "Ctrl+R reload",
            "Ctrl+O models",
            "Ctrl+D delete",
            "F2 detail",
            "Esc close",
            "Shift+←/→ sections",
            "↑/↓ fields",
        ] {
            assert!(
                fg.display.find(action).is_some(),
                "{columns}x{rows} must show {action:?} in full:\n{}",
                fg.display.text()
            );
        }
        assert!(cursor_line(&fg).contains("base-model-zq"));
    }

    fg.resize(12, 5);
    settle(&mut fg);
    fg.wait_text("F2 detail");
    println!("--- config 12x5 ---\n{}", fg.display.text());
    assert!(cursor_line(&fg).contains("-zq"), "{}", fg.display.text());
    open_help_from_detail(&mut fg);
    fg.wait_text("help ↑/↓ Esc");
    println!("--- help 12x5 ---\n{}", fg.display.text());
    let mut missing = vec![
        "Ctrl+S:",
        "save/apply:",
        "Ctrl+R:",
        "discards a",
        "Esc: close;",
        "Shift+←/→:",
        "Ctrl+D:",
        "Ctrl+O:",
        "F2: detail",
        "?: this",
    ];
    for _ in 0..90 {
        let screen = fg.display.text();
        missing.retain(|action| !screen.contains(action));
        if missing.is_empty() {
            break;
        }
        fg.key(DOWN);
        settle(&mut fg);
    }
    assert!(missing.is_empty(), "unreachable in help: {missing:?}");
    close_help_and_detail(&mut fg);
    fg.wait_text("F2 detail");
    assert!(cursor_line(&fg).contains("-zq"), "{}", fg.display.text());
}

/// Exercise the actual minimum-size PTY surface, not just its cursor: choice
/// values must change visibly, help and detail pages must be scrollable, and
/// the model overlay must leave the typed draft untouched on Escape.
fn compact_tiny_phase() {
    let mut fixture = Fixture::with_options(
        FixtureOptions {
            custom_config_toml: Some(DISCOVERY_TOML.to_string()),
            ..FixtureOptions::default()
        },
        |_, _| {},
        |_, _| {},
    );
    let root: PathBuf = fixture.project.parent().unwrap().to_path_buf();
    install_discovery_provider(
        &root,
        DiscoveryMode::Success(vec!["model-alpha (alpha)".into()]),
    );
    let launcher = root.join("codex");
    std::fs::write(
        &launcher,
        "#!/bin/sh\nroot=$(dirname -- \"$0\")\nprintf '%s\\n' \"$$\" >> \"$root/provider-pids.log\"\nexec \"$root/discovery-provider\" \"$@\"\n",
    )
    .unwrap();
    set_executable(&launcher);

    let mut fg = fixture.foreground(12, 5, Keyboard::Degraded);
    leave_autofocused_composer(&mut fg);
    fg.assert_active();
    fg.key(b"C");
    fg.wait_text("Config (pro");
    fg.key(DOWN);
    settle(&mut fg);
    fg.wait_text("2/6");
    fg.wait_text("[ On ]");
    let on_screen = fg.display.text();
    fg.key(ENTER);
    settle(&mut fg);
    fg.wait_text("[ Off ]");
    assert_ne!(
        on_screen,
        fg.display.text(),
        "On/Off must be visible, not just a cursor"
    );

    // Section and field traversal remain usable with only one body row.
    fg.key(SHIFT_RIGHT);
    settle(&mut fg);
    fg.wait_text("3/6");
    navigate_to_value(&mut fg, "base");
    fg.key(END);
    for _ in 0.."base-model".len() {
        fg.key(BACKSPACE);
    }
    fg.key(b"tiny");
    fg.wait_text("tiny");
    fg.key(CTRL_O);
    fg.wait_text("Models for");
    fg.wait_text("model");
    escape(&mut fg);
    fg.wait_text("Model picke");
    fg.wait_text("tiny");

    // The help is a real scrolling modal at 12x5. Reach its compact-view
    // entry, then return without losing the editor draft.
    open_help_from_detail(&mut fg);
    let mut saw_compact_help = false;
    for _ in 0..180 {
        if fg.display.find("Compact").is_some() {
            saw_compact_help = true;
            break;
        }
        fg.key(DOWN);
        settle(&mut fg);
    }
    assert!(
        saw_compact_help,
        "compact help entry unreachable:\n{}",
        fg.display.text()
    );
    close_help_and_detail(&mut fg);
    fg.wait_text("Config (pro");
    fg.wait_text("tiny");

    // F2 detail pages: Diagnostics -> Source -> Actions. Source paging must
    // expose the actual path even though the tiny body has one row.
    fg.key(F2);
    fg.wait_text("Diagnostics");
    fg.key(TAB);
    fg.wait_text("Source");
    fg.wait_text("Origin:");
    let mut saw_source_path = false;
    for _ in 0..30 {
        if fg.display.find("Path:").is_some() {
            saw_source_path = true;
            break;
        }
        fg.key(DOWN);
        settle(&mut fg);
    }
    assert!(
        saw_source_path,
        "source path unreachable:\n{}",
        fg.display.text()
    );
    fg.key(TAB);
    fg.wait_text("Actions");
    let mut saw_reload_action = false;
    for _ in 0..12 {
        if fg.display.find("Ctrl+R").is_some() {
            saw_reload_action = true;
            break;
        }
        fg.key(DOWN);
        settle(&mut fg);
    }
    assert!(
        saw_reload_action,
        "reload action unreachable:\n{}",
        fg.display.text()
    );
    escape(&mut fg);
    fg.wait_text("Config (pro");
    fg.wait_text("tiny");
}

/// Structural actions use a real chooser and persist the resulting entry;
/// the fixture starts with one provider absent so the choice is nonempty.
fn compact_add_delete_phase(columns: u16, rows: u16) {
    let config = DISCOVERY_TOML
        .replace("[providers.agy]\nbinary = \"codex\"\n\n", "")
        .replace(
            "[profiles.beta]\nprovider = \"agy\"",
            "[profiles.beta]\nprovider = \"gemini\"",
        );
    let mut fixture = Fixture::with_options(
        FixtureOptions {
            custom_config_toml: Some(config),
            ..FixtureOptions::default()
        },
        |_, _| {},
        |_, _| {},
    );
    let mut fg = fixture.foreground(columns, rows, Keyboard::Degraded);
    leave_autofocused_composer(&mut fg);
    fg.assert_active();
    fg.key(b"C");
    fg.wait_text("Config (pro");
    select_compact_section(&mut fg, 4);
    fg.key(CTRL_N_BYTE);
    settle(&mut fg);
    fg.wait_text("Add");
    fg.wait_text("> agy");

    // Moving the selection must show a different choice, not only a moved
    // cursor; moving back restores the first one.
    fg.key(DOWN);
    fg.wait_for("another add choice", |display| {
        let text = display.text();
        text.contains("> ") && !text.contains("> agy")
    });
    fg.key(UP);
    fg.wait_text("> agy");

    // Help is a modal above the chooser; closing it must not discard the
    // chooser or any draft, and the same choice remains available.
    fg.key(b"?");
    fg.wait_text("help ");
    escape(&mut fg);
    fg.wait_text("Add");
    fg.wait_text("> agy");

    fg.key(ENTER);
    settle(&mut fg);
    fg.key(CTRL_S);
    let added = wait_for_file(&fixture, &["[providers.agy]"]);
    assert!(added.contains("binary = \"agy\""));
    fg.wait_text("Saved and a");

    // Select the Providers card again and delete the added entry. Saving the
    // deletion must remove it from disk as well as from the visible draft.
    select_compact_section(&mut fg, 4);
    fg.key(CTRL_D_BYTE);
    settle(&mut fg);
    fg.key(CTRL_S);
    let deadline = Instant::now() + Duration::from_secs(120);
    loop {
        let content = std::fs::read_to_string(fixture.project.join("antislop.toml")).unwrap();
        if !content.contains("[providers.agy]") {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "provider deletion was not persisted"
        );
        std::thread::sleep(Duration::from_millis(100));
    }
    fg.wait_text("Saved and a");
}

/// Save/read-back and both reload outcomes are behavioral checks: a dirty
/// value must be discarded only by a successful explicit reload, while a
/// malformed reload reply leaves that value and the external file intact.
fn compact_edit_reload_phase() {
    let mut fixture = Fixture::with_options(
        FixtureOptions {
            custom_config_toml: Some(DISCOVERY_TOML.to_string()),
            ..FixtureOptions::default()
        },
        |_, _| {},
        |_, _| {},
    );
    let mut fg = fixture.foreground(39, 12, Keyboard::Degraded);
    leave_autofocused_composer(&mut fg);
    fg.assert_active();
    fg.key(b"C");
    fg.wait_text("Config (project)");
    select_compact_section(&mut fg, 2);
    navigate_to_value(&mut fg, "On");
    fg.key(ENTER);
    settle(&mut fg);
    fg.wait_text("[ Off ]");
    fg.key(CTRL_S);
    let saved = wait_for_file(&fixture, &["local_commits = false"]);
    assert!(saved.contains("local_commits = false"));
    fg.wait_text("Saved and applied live.");

    // A successful Ctrl+R replaces the dirty draft with the saved value.
    select_compact_section(&mut fg, 2);
    navigate_to_value(&mut fg, "Off");
    fg.key(END);
    for _ in 0.."false".len() {
        fg.key(BACKSPACE);
    }
    fg.key(b"true");
    fg.wait_text("[ On ]");
    fg.key(CTRL_R);
    fg.wait_text("1/6");
    select_compact_section(&mut fg, 2);
    navigate_to_value(&mut fg, "Off");
    assert_eq!(
        std::fs::read_to_string(fixture.project.join("antislop.toml")).unwrap(),
        saved,
        "a successful reload must not rewrite the saved file"
    );

    // Make a dirty draft, then make the next reload fail at the daemon's
    // parser boundary. The draft must survive and the malformed external
    // file must not be overwritten by the frontend.
    select_compact_section(&mut fg, 2);
    navigate_to_value(&mut fg, "Off");
    fg.key(END);
    for _ in 0.."false".len() {
        fg.key(BACKSPACE);
    }
    fg.key(b"keep-draft");
    fg.wait_text("keep-draft");
    let original = std::fs::read_to_string(fixture.project.join("antislop.toml")).unwrap();
    let malformed = format!("{original}\ninvalid = [\n");
    std::fs::write(fixture.project.join("antislop.toml"), &malformed).unwrap();
    let reload_failed = |text: &str| {
        ["TOML", "parse", "invalid", "expected", "ERROR"]
            .iter()
            .any(|needle| text.contains(needle))
    };
    assert!(
        !reload_failed(&fg.display.text()),
        "the reload diagnostic must not predate the reload:\n{}",
        fg.display.text()
    );
    fg.key(CTRL_R);
    fg.wait_for("failed reload diagnostic", |display| {
        reload_failed(&display.text())
    });
    fg.wait_text("keep-draft");
    assert_eq!(
        std::fs::read_to_string(fixture.project.join("antislop.toml")).unwrap(),
        malformed,
        "failed reload must preserve the draft without writing the file"
    );

    // Restoring a valid file makes the same explicit reload succeed again.
    std::fs::write(fixture.project.join("antislop.toml"), original).unwrap();
    fg.key(CTRL_R);
    fg.wait_text("1/6");
    select_compact_section(&mut fg, 2);
    navigate_to_value(&mut fg, "Off");
}

/// A long validation diagnostic must remain reachable independently of the
/// tiny cursor viewport, including after a live resize and modal page open.
fn compact_error_phase() {
    let mut fixture = Fixture::with_options(
        FixtureOptions {
            custom_config_toml: Some(DISCOVERY_TOML.to_string()),
            ..FixtureOptions::default()
        },
        |_, _| {},
        |_, _| {},
    );
    let mut fg = fixture.foreground(39, 12, Keyboard::Degraded);
    leave_autofocused_composer(&mut fg);
    fg.assert_active();
    fg.key(b"C");
    fg.wait_text("Config (project)");
    select_compact_section(&mut fg, 3);
    navigate_to_value(&mut fg, "gemini");
    fg.key(END);
    for _ in 0.."gemini".len() {
        fg.key(BACKSPACE);
    }
    fg.key(b"bad-value-with-a-long-diagnostic-ending-ZZZTAIL");
    fg.key(CTRL_S);
    fg.wait_text("ZZZTAIL");

    fg.resize(12, 5);
    settle(&mut fg);
    fg.key(F2);
    fg.wait_text("Diagnostics");
    let mut saw_error_tail = false;
    for _ in 0..80 {
        if fg.display.find("ZZZTAIL").is_some() {
            saw_error_tail = true;
            break;
        }
        fg.key(DOWN);
        settle(&mut fg);
    }
    assert!(
        saw_error_tail,
        "error tail unreachable at 12x5:\n{}",
        fg.display.text()
    );
    escape(&mut fg);
    fg.wait_text("Config (pro");
}

/// Launch with the documented theme/ASCII environment and verify that
/// grapheme-containing draft text survives modals, resizing, and a real save.
fn unicode_theme_phase() {
    let mut fixture = Fixture::with_options(
        FixtureOptions {
            custom_config_toml: Some(DISCOVERY_TOML.to_string()),
            ..FixtureOptions::default()
        },
        |_, _| {},
        |_, _| {},
    );
    let mut fg = fixture.foreground_with(39, 12, Keyboard::Degraded, |command| {
        command.env("NO_COLOR", "1");
        command.env("ANTISLOP_ASCII", "1");
    });
    leave_autofocused_composer(&mut fg);
    fg.assert_active();
    fg.key(b"C");
    fg.wait_text("Config (project)");
    select_compact_section(&mut fg, 3);
    navigate_to_value(&mut fg, "base-model");
    fg.key(END);
    for _ in 0.."base-model".len() {
        fg.key(BACKSPACE);
    }
    let unicode = "zażółć 👩\u{200d}💻 e\u{301} 中文";
    fg.key(unicode.as_bytes());
    fg.wait_text("zażółć");

    // Help and the model picker are separate modals; neither may erase the
    // Unicode draft when they close.
    open_help_from_detail(&mut fg);
    close_help_and_detail(&mut fg);
    fg.wait_text("zażółć");
    fg.key(CTRL_O);
    fg.wait_text("Models for");
    escape(&mut fg);
    fg.wait_text("zażółć");

    fg.resize(12, 5);
    settle(&mut fg);
    fg.wait_text("中文");
    fg.key(HOME);
    fg.wait_text("zażółć");
    fg.key(END);
    fg.resize(160, 50);
    settle(&mut fg);
    fg.wait_text("Model override");
    fg.wait_text("zażółć");
    fg.key(CTRL_S);
    let saved = wait_for_file(&fixture, &[unicode]);
    assert!(
        saved.contains(unicode),
        "Unicode draft was not persisted intact"
    );
    fg.wait_text("Saved and applied live.");
}

const FOOTER_KEYS: [&str; 8] = [
    "Ctrl+S save/apply",
    "Ctrl+R reload: discards dirty on success",
    "Ctrl+O models",
    "Ctrl+D delete",
    "Ctrl+N add",
    "F2 detail",
    "Shift+Left/Right section",
    "Esc close",
];

fn navigate_to_field_or_stacked_value(fg: &mut Foreground, label: &str) {
    for _ in 0..40 {
        if let Some((_, row)) = fg.display.find(label)
            && (0..=1).contains(&(fg.display.cursor().1 - i64::from(row)))
        {
            return;
        }
        fg.key(DOWN);
        settle(fg);
    }
    panic!(
        "could not navigate to field {label:?}; screen:\n{}",
        fg.display.text()
    );
}

fn cursor_line(fg: &Foreground) -> String {
    let row = usize::try_from(fg.display.cursor().1).unwrap();
    fg.display.text().lines().nth(row).unwrap().to_owned()
}

fn audited_sizes_phase() {
    let mut fixture = Fixture::new(|_, _| {});
    for (columns, rows) in [(80, 24), (60, 20), (40, 12), (160, 50)] {
        let mut fg = fixture.foreground(columns, rows, Keyboard::Degraded);
        leave_autofocused_composer(&mut fg);
        fg.assert_active();
        fg.key(b"C");
        fg.wait_text("Configuration (project)");
        settle(&mut fg);
        println!("--- config {columns}x{rows} ---\n{}", fg.display.text());
        for key in FOOTER_KEYS {
            assert!(
                fg.display.find(key).is_some(),
                "{columns}x{rows} must show {key:?} in full:\n{}",
                fg.display.text()
            );
        }

        if (columns, rows) == (40, 12) {
            navigate_to_field_or_stacked_value(&mut fg, "Orchestrator profile");
            fg.wait_text("[ agent ]");

            select_section(&mut fg, "> Profiles");
            navigate_to_field_or_stacked_value(&mut fg, "agent: Profile arguments");
            assert_eq!(
                cursor_line(&fg).split_whitespace().last(),
                Some("[]"),
                "{}",
                fg.display.text()
            );
            println!("--- empty arguments 40x12 ---\n{}", fg.display.text());
            fg.key(END);
            fg.key(b"typed");
            fg.wait_text("[]typed");
            settle(&mut fg);
            let line = cursor_line(&fg);
            assert!(line.contains("[]typed"), "{}", fg.display.text());
            println!("--- typed arguments 40x12 ---\n{}", fg.display.text());
        }

        if (columns, rows) == (80, 24) {
            select_section(&mut fg, "> Profiles");
            navigate_to_field_or_stacked_value(&mut fg, "agent: Profile arguments");
            fg.key(END);
            fg.key(b"oops");
            fg.wait_text("[]oops");
            fg.key(CTRL_S);
            fg.wait_text("ERROR: JSON array");
            settle(&mut fg);
            println!("--- malformed arguments 80x24 ---\n{}", fg.display.text());
            assert!(
                fg.display.find("JSON array of strings expected").is_some(),
                "{}",
                fg.display.text()
            );
        }
    }
}
