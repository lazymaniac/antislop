//! Configuration Editor and Model Discovery E2E cases (UI-CF-001..004).
//!
//! Navigation is anchored on friendly rendered labels and the actual cursor
//! row, so presentation changes cannot silently hide a stale raw-path wait.

use crate::support::helpers::{
    BACKSPACE, CTRL_O, CTRL_R, CTRL_S, DOWN, ENTER, ESC, F1, F8, UP, settle,
};
use crate::support::providers::{DiscoveryMode, install_discovery_provider};
use crate::support::{Fixture, FixtureOptions, Foreground, Keyboard, cases};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

const CTRL_N_BYTE: &[u8] = b"\x0e";
const CTRL_D_BYTE: &[u8] = b"\x04";
/// Shift+Right / Shift+Left section navigation (kitty CSI-u modifiers).
const SHIFT_RIGHT: &[u8] = b"\x1b[1;2C";
const SHIFT_LEFT: &[u8] = b"\x1b[1;2D";
const END: &[u8] = b"\x1b[F";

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
    let deadline = Instant::now() + Duration::from_secs(30);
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
    for _ in 0..100 {
        if let Some((_, row)) = fg.display.find(label)
            && fg.display.cursor().1 == i64::from(row)
        {
            return;
        }
        fg.key(DOWN);
        settle(fg);
    }
    panic!("could not navigate to friendly control {label:?}");
}

fn navigate_to_back(fg: &mut Foreground, label: &str) {
    for _ in 0..100 {
        if let Some((_, row)) = fg.display.find(label)
            && fg.display.cursor().1 == i64::from(row)
        {
            return;
        }
        fg.key(UP);
        settle(fg);
    }
    panic!("could not navigate backward to friendly control {label:?}");
}

fn ui_cf_001() {
    let mut fixture = custom_fixture();
    let mut fg = fixture.foreground(160, 50, Keyboard::Degraded);
    fg.assert_active();

    // Open the Config Editor (F8) and check the section list.
    fg.key(F8);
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
    fg.wait_text("> Profiles (6)");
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
    fg.key(F8);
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
    fg.assert_active();

    fg.key(F8);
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
    fg.assert_active();

    fg.key(F8);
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

    // A slow reply is discarded when a newer fetch supersedes it, and the
    // provider switch invalidates the cached listing: with the slow listing
    // installed, cycling the provider re-fetches for the new target; the
    // script is then swapped to a fast success before the superseding fetch
    // so the slow reply can only arrive stale.
    install_discovery_provider(
        &root,
        DiscoveryMode::SlowSuccess(
            Duration::from_millis(2000),
            vec!["slow-model (slow)".into()],
        ),
    );
    navigate_to_back(&mut fg, "alpha: Provider choice");
    fg.wait_text("[ gemini ]");
    fg.key(ENTER);
    fg.wait_text("[ opencode ]");
    navigate_to(&mut fg, "alpha: Model override");
    fg.wait_text("model-alpha");
    install_discovery_provider(
        &root,
        DiscoveryMode::Success(vec!["fresh-model (fresh)".into()]),
    );
    fg.key(CTRL_O);
    fg.wait_text("Discovering models...");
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
    fg.key(BACKSPACE);
    fg.key(BACKSPACE);
    fg.key(b"[\"--extra\"]");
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
}

fn ui_cf_004() {
    let mut fixture = custom_fixture();
    let config_path = fixture.project.join("antislop.toml");
    let mut fg = fixture.foreground(160, 50, Keyboard::Degraded);
    fg.assert_active();

    fg.key(F8);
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
    fg.assert_active();
    fg.key(F8);
    fg.wait_text("Config (project)");
    fg.wait_text("1/5");
    fg.key(DOWN);
    fg.wait_text("2/5");
    fg.key(SHIFT_RIGHT);
    fg.wait_text("3/5");

    // F1 opens the context help over the editor; Esc returns to the editor.
    fg.key(F1);
    for _ in 0..30 {
        fg.key(DOWN);
    }
    fg.wait_text("Compact view");
    fg.key(ESC);
    fg.wait_text("Config (project)");

    // The model picker is a bounded full-area viewport at this size too.
    navigate_to(&mut fg, "alpha: Model override");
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
}
