use super::model::kind_names;

use super::*;
use crate::config::ListingSource;
use crate::lean::tui::{App, Help};
use ratatui::{Terminal, backend::TestBackend};
use std::fs;
use unicode_segmentation::UnicodeSegmentation;
use unicode_width::UnicodeWidthStr;
#[test]
fn kind_names_rejects_an_empty_variant_without_panicking() {
    #[derive(serde::Deserialize)]
    enum EmptyKind {
        #[serde(rename = "")]
        Empty,
    }
    assert_eq!(
        kind_names::<EmptyKind>().unwrap_err(),
        "Cannot list configuration kinds: empty variant names are unsupported."
    );
}

#[test]
fn kind_names_reports_other_deserialization_errors() {
    let error = kind_names::<u64>().unwrap_err();
    assert!(error.starts_with("Cannot list configuration kinds: "));
    assert!(error.contains("invalid type"), "{error}");
}

#[test]
fn panel_descriptors_cover_fields_empty_sections_and_application_metadata() {
    use std::path::Path;

    let source = include_str!("../../../../examples/antislop.toml");
    let editor = ConfigEditor::new(source, "/project/antislop.toml".into()).unwrap();
    let panel = editor.panel_with_locations(
        Some(Path::new("/global/antislop.toml")),
        Some(Path::new("/project")),
    );
    assert_eq!(panel.origin, Origin::Project);
    assert_eq!(panel.path, "/project/antislop.toml");

    let expected = editor
        .fields
        .iter()
        .map(|field| field.path.clone())
        .collect::<Vec<_>>();
    let actual = panel
        .editable_fields()
        .map(|field| field.path().to_vec())
        .collect::<Vec<_>>();
    assert_eq!(actual.len(), expected.len());
    for path in &expected {
        assert_eq!(
            actual.iter().filter(|candidate| *candidate == path).count(),
            1,
            "field path must occur exactly once: {path:?}"
        );
    }
    for path in [
        vec!["providers", "codex", "command"],
        vec!["profiles", "agent", "model"],
        vec!["routing", "options", "executor"],
        vec!["routing", "options", "reviewer"],
    ] {
        let path = path.into_iter().map(str::to_owned).collect::<Vec<_>>();
        assert!(
            actual.contains(&path),
            "missing optional/routing leaf {path:?}"
        );
    }
    assert_eq!(panel.section("providers").unwrap().label, "Providers");
    assert!(panel.section("routing").unwrap().advanced);
    assert!(
        panel
            .fields()
            .any(|field| field.label.ends_with("Model override") && field.advanced)
    );

    let schema = FieldKey(vec!["schema_version".into()]);
    let application = panel.application_field(&schema).unwrap();
    assert!(!application.editable);
    assert_eq!(application.managed_by, "application");
    assert!(panel.editable_fields().all(|field| field.key != schema));

    let mut empty = ConfigEditor::new(source, "empty.toml".into()).unwrap();
    empty.fields.clear();
    let empty_panel = empty.panel_with_global(None);
    for name in ["providers", "profiles", "routing"] {
        let section = empty_panel.section(name).unwrap();
        assert!(section.empty, "known empty section {name} is missing");
        assert!(section.fields.is_empty());
    }

    let global = ConfigEditor::new(source, "/global/antislop.toml".into()).unwrap();
    assert_eq!(
        global
            .panel_with_global(Some(Path::new("/global/antislop.toml")))
            .origin,
        Origin::Global
    );
    let custom = ConfigEditor::new(source, "/tmp/custom.toml".into()).unwrap();
    assert_eq!(
        custom
            .panel_with_locations(None, Some(Path::new("/project")))
            .origin,
        Origin::Custom
    );
    let unknown = ConfigEditor::new(source, "relative.toml".into()).unwrap();
    assert_eq!(
        unknown
            .panel_with_locations(None, Some(Path::new("/project")))
            .origin,
        Origin::Unknown
    );
}

#[test]
fn relative_paths_are_unknown_even_when_they_canonicalize_to_the_project_file() {
    let cwd = std::env::current_dir().unwrap();
    let temp = tempfile::tempdir_in(&cwd).unwrap();
    let project = temp.path().join("project");
    std::fs::create_dir(&project).unwrap();
    let config = project.join("antislop.toml");
    std::fs::write(&config, include_str!("../../../../examples/antislop.toml")).unwrap();
    let relative = config.strip_prefix(&cwd).unwrap();
    assert!(!relative.is_absolute());
    let absolute = ConfigEditor::new(
        include_str!("../../../../examples/antislop.toml"),
        config.to_string_lossy().into_owned(),
    )
    .unwrap();
    assert_eq!(
        absolute.panel_with_locations(None, Some(&project)).origin,
        Origin::Project
    );
    let relative_editor = ConfigEditor::new(
        include_str!("../../../../examples/antislop.toml"),
        relative.to_string_lossy().into_owned(),
    )
    .unwrap();
    assert_eq!(
        relative_editor
            .panel_with_locations(None, Some(&project))
            .origin,
        Origin::Unknown
    );
}

#[test]
fn absolute_noncanonical_paths_do_not_inherit_a_known_origin() {
    let cwd = std::env::current_dir().unwrap();
    let temp = tempfile::tempdir_in(&cwd).unwrap();
    let project = temp.path().join("project");
    std::fs::create_dir(&project).unwrap();
    let config = project.join("antislop.toml");
    std::fs::write(&config, include_str!("../../../../examples/antislop.toml")).unwrap();
    let canonical = ConfigEditor::new(
        include_str!("../../../../examples/antislop.toml"),
        config.to_string_lossy().into_owned(),
    )
    .unwrap();

    let noncanonical_paths = [
        project.join("..").join("project").join("antislop.toml"),
        std::path::PathBuf::from(format!("{}/./antislop.toml", project.display())),
        std::path::PathBuf::from(format!("{}//antislop.toml", project.display())),
    ];
    for noncanonical in noncanonical_paths {
        assert!(noncanonical.is_absolute());
        let editor = ConfigEditor::new(
            include_str!("../../../../examples/antislop.toml"),
            noncanonical.to_string_lossy().into_owned(),
        )
        .unwrap();
        assert_eq!(
            editor.panel_with_locations(None, Some(&project)).origin,
            Origin::Custom
        );
        assert_eq!(
            canonical
                .panel_with_locations(Some(&noncanonical), None)
                .origin,
            Origin::Custom
        );
    }

    let noncanonical_projects = [
        project.join("..").join("project"),
        std::path::PathBuf::from(format!("{}/.", project.display())),
        std::path::PathBuf::from(format!("{}//", project.display())),
    ];
    for noncanonical_project in noncanonical_projects {
        assert_eq!(
            canonical
                .panel_with_locations(None, Some(&noncanonical_project))
                .origin,
            Origin::Custom
        );
    }
}

#[test]
fn all_fields_round_trip_and_invalid_values_stay_in_draft() {
    let source = include_str!("../../../../examples/antislop.toml");
    let mut editor = ConfigEditor::new(source, "antislop.toml".into()).unwrap();
    let saved = editor.source().unwrap();
    // The example documents the catalog only in comments; a round trip
    // must preserve those comments without materializing an active
    // `review_risks` table (parsed as no overrides).
    assert!(
        saved.lines().all(|line| {
            let trimmed = line.trim_start();
            trimmed.starts_with('#') || !trimmed.contains("review_risks")
        }),
        "editor materialized an active review_risks entry"
    );
    assert!(Config::from_toml(&saved).unwrap().review_risks.is_empty());
    assert_eq!(
        Config::from_toml(&saved).unwrap(),
        Config::from_toml(source).unwrap()
    );
    let index = editor
        .fields
        .iter()
        .position(|f| f.path.last().unwrap() == "local_commits")
        .unwrap();
    editor.fields[index].input = InputBuffer::with_text("wrong");
    assert!(editor.source().is_none());
    assert!(editor.fields[index].error.is_some());
    assert_eq!(editor.fields[index].input.text, "wrong");
}
#[test]
fn optional_overrides_commands_and_field_errors_round_trip() {
    let mut editor = ConfigEditor::new(
        include_str!("../../../../examples/antislop.toml"),
        "antislop.toml".into(),
    )
    .unwrap();
    let binary = editor
        .fields
        .iter()
        .position(|f| f.path == ["providers", "codex", "binary"])
        .unwrap();
    let command = editor
        .fields
        .iter()
        .position(|f| f.path == ["providers", "codex", "command"])
        .unwrap();
    editor.fields[binary].input.clear();
    editor.fields[command].input = InputBuffer::with_text(r#"["wrapper", "path with spaces"]"#);
    let source = editor.source().unwrap();
    let parsed = Config::from_toml(&source).unwrap();
    assert_eq!(
        parsed.providers[&crate::config::ProviderKind::Codex]
            .command
            .as_ref()
            .unwrap()
            .0,
        ["wrapper", "path with spaces"]
    );
    editor.fields[command].input = InputBuffer::with_text("[]");
    assert!(editor.source().is_none());
    assert!(editor.fields[command].error.is_some());
    let route = editor
        .fields
        .iter()
        .position(|f| f.path == ["orchestrator", "profile"])
        .unwrap();
    editor.fields[command].input = InputBuffer::with_text(r#"["wrapper"]"#);
    editor.fields[route].input = InputBuffer::with_text("unknown-profile");
    assert!(editor.source().is_none());
    assert!(editor.fields[route].error.is_some());
}

#[test]
fn malformed_args_and_command_state_the_expected_json_array() {
    const TYPED: &str = "--model example --verbose --sandbox read-only --search";
    let detail = serde_json::from_str::<Vec<String>>(TYPED)
        .unwrap_err()
        .to_string();
    for leaf in ["args", "command"] {
        let mut editor = ConfigEditor::new(
            include_str!("../../../../examples/antislop.toml"),
            "/project/antislop.toml".into(),
        )
        .unwrap();
        let index = field_index(&editor, ["providers", "codex", leaf]);
        editor.fields[index].input = InputBuffer::with_text(TYPED);
        assert!(editor.source().is_none(), "{leaf} save must be refused");
        let error = editor.fields[index].error.clone().unwrap();
        assert!(
            error.starts_with("JSON array of strings expected"),
            "{error}"
        );
        assert!(error.contains(&detail), "{error}");
        assert_eq!(editor.status, error);
        assert_eq!(editor.selected, index);
        assert_eq!(editor.fields[index].input.text, TYPED);

        let (_, text) = render_config(&editor, 80, 24);
        assert!(
            text.contains(" ERROR: JSON array"),
            "{leaf} inline error: {text}"
        );
        editor.key(KeyEvent::new(KeyCode::F(2), KeyModifiers::NONE));
        let (terminal, _) = render_config(&editor, 80, 24);
        let shown = screen_rows(&terminal, 80).join("\n");
        let squashed = |text: &str| text.split_whitespace().collect::<String>();
        let pane: String = shown
            .lines()
            .map(|line| line.chars().skip(22).collect::<String>())
            .map(|line| line.trim_matches([' ', '│']).to_owned())
            .collect::<Vec<_>>()
            .join(" ");
        assert!(
            squashed(&pane).contains(&squashed(&format!("Error: {error}"))),
            "{leaf}: full error unreachable:\n{shown}"
        );
        assert_eq!(editor.fields[index].input.text, TYPED);
    }
}

#[test]
fn same_field_semantic_issues_keep_every_raw_diagnostic() {
    let mut editor = ConfigEditor::new(
        include_str!("../../../../examples/antislop.toml"),
        "antislop.toml".into(),
    )
    .unwrap();
    let index = editor
        .fields
        .iter()
        .position(|field| field.path == ["routing", "orchestration", "executor"])
        .unwrap();
    editor.fields[index].input = InputBuffer::with_text("ghost");

    assert!(editor.source().is_none());
    let error = editor.fields[index].error.as_deref().unwrap();
    assert!(
        error.contains("routing.orchestration.executor must match orchestrator.profile"),
        "{error}"
    );
    assert!(
        error.contains("routing.orchestration.executor refers to a missing profile"),
        "{error}"
    );
    let matching = editor
        .issues
        .iter()
        .filter(|issue| issue.path == ["routing", "orchestration", "executor"])
        .collect::<Vec<_>>();
    assert_eq!(
        matching.len(),
        2,
        "both semantic issues must remain structured"
    );
}

#[test]
fn conflict_guidance_is_restored_after_an_edit() {
    let source = include_str!("../../../../examples/antislop.toml");
    let mut editor = ConfigEditor::new(source, "antislop.toml".into()).unwrap();
    let index = editor
        .fields
        .iter()
        .position(|field| field.path == ["policy", "local_commits"])
        .unwrap();
    editor.fields[index].input = InputBuffer::with_text("false");
    let fresh = ConfigEditor::new(
        &source.replace("local_commits = true", "local_commits = false"),
        "antislop.toml".into(),
    )
    .unwrap();
    editor.refresh(fresh);
    assert!(editor.conflict);

    editor.selected = index;
    editor.key(KeyEvent::new(KeyCode::Char('x'), KeyModifiers::NONE));
    assert_eq!(editor.status, "Unsaved changes");
    let before = editor.inputs();
    let base = editor.base_source.clone();
    assert!(editor.source().is_none());
    assert!(
        editor
            .status
            .contains("Configuration changed externally. Ctrl+R: reload and discard this draft."),
        "{}",
        editor.status
    );
    assert_eq!(editor.inputs(), before);
    assert_eq!(editor.base_source, base);
    // A stale field diagnostic must not hide the recovery action in the
    // status surface; the inline field error remains independently rendered.
    editor.fields[index].error = Some("stale field error".into());
    let (_, text) = render_config(&editor, 160, 40);
    assert!(text.contains("Ctrl+R"), "{text}");
    assert!(text.contains("stale field error"), "{text}");
}

#[test]
fn raw_rendering_status_precedes_a_selected_field_diagnostic() {
    let source = include_str!("../../../../examples/antislop.toml");
    let mut editor = ConfigEditor::new(source, "/project/antislop.toml".into()).unwrap();
    let index = editor
        .fields
        .iter()
        .position(|field| field.path == ["policy", "local_commits"])
        .unwrap();
    editor.selected = index;
    editor.fields[index].error = Some("stale field diagnostic".into());
    editor.status = "raw terminal draw failure".into();
    for (width, height) in [(160, 40), (30, 8)] {
        let (_, text) = render_config(&editor, width, height);
        assert!(
            text.contains("raw terminal draw failure"),
            "raw rendering error hidden at {width}x{height}: {text}"
        );
    }
}

#[test]
fn deleting_an_entry_keeps_focus_in_its_structural_card() {
    let source = include_str!("../../../../examples/antislop.toml");
    let mut editor = ConfigEditor::new(source, "antislop.toml".into()).unwrap();
    let selected = editor
        .fields
        .iter()
        .rposition(|field| field.path.first().map(String::as_str) == Some("providers"))
        .unwrap();
    editor.selected = selected;
    editor.key(KeyEvent::new(KeyCode::Char('d'), KeyModifiers::CONTROL));
    assert!(
        editor
            .fields
            .iter()
            .any(|field| field.path.first().map(String::as_str) == Some("providers")),
        "the fixture must leave another provider for this regression"
    );
    let selected_path = &editor.fields[editor.selected].path;
    assert_eq!(
        selected_path.first().map(String::as_str),
        Some("providers"),
        "deletion must not move focus into a later card: {selected_path:?}"
    );
    editor.key(KeyEvent::new(KeyCode::Char('n'), KeyModifiers::CONTROL));
    assert!(
        editor.status.starts_with("Add providers:")
            || editor.status == "Cannot add to providers: all kinds are configured.",
        "the next add action must belong to Providers: {}",
        editor.status
    );
}

#[test]
fn sections_navigate_without_changing_the_configuration_draft() {
    use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
    let source = include_str!("../../../../examples/antislop.toml");
    let mut editor = ConfigEditor::new(source, "project.toml".into()).unwrap();
    let initial = editor.selected;
    let section = editor.fields[initial].path[0].clone();
    editor.key(KeyEvent::new(KeyCode::Right, KeyModifiers::SHIFT));
    assert_ne!(editor.fields[editor.selected].path[0], section);
    assert_eq!(
        Config::from_toml(&editor.source().unwrap()).unwrap(),
        Config::from_toml(source).unwrap()
    );
}

#[test]
fn d3_configuration_screen_shows_sections_fields_errors_and_actions() {
    use ratatui::{Terminal, backend::TestBackend};
    use std::path::Path;
    let mut editor = ConfigEditor::new(
        include_str!("../../../../examples/antislop.toml"),
        "/project/antislop.toml".into(),
    )
    .unwrap();
    editor.fields[editor.selected].error = Some("invalid value".into());
    let mut terminal = Terminal::new(TestBackend::new(100, 30)).unwrap();
    terminal
        .draw(|frame| {
            editor.draw_with_theme_for_project(
                frame,
                &Theme::from_env(),
                None,
                Some(Path::new("/project")),
            )
        })
        .unwrap();
    let text: String = terminal
        .backend()
        .buffer()
        .content
        .iter()
        .map(|cell| cell.symbol())
        .collect();
    assert!(text.contains("Configuration (project): /project/antislop.toml"));
    assert!(text.contains("Providers"));
    assert!(text.contains("Profiles"));
    assert!(text.contains("Orchestrator profile"));
    assert!(text.contains("ERROR: invalid value"));
    assert!(!text.contains("orchestrator.profile ="));
    assert!(text.contains("Ctrl+S save/apply"));
    assert!(text.contains("Ctrl+R reload"), "{text}");
}

fn render_config(
    editor: &ConfigEditor,
    width: u16,
    height: u16,
) -> (ratatui::Terminal<ratatui::backend::TestBackend>, String) {
    let mut terminal =
        ratatui::Terminal::new(ratatui::backend::TestBackend::new(width, height)).unwrap();
    terminal
        .draw(|frame| {
            editor.draw_with_theme_for_project(
                frame,
                &Theme::from_env(),
                None,
                Some(std::path::Path::new("/project")),
            )
        })
        .unwrap();
    let text = terminal
        .backend()
        .buffer()
        .content
        .iter()
        .map(|cell| cell.symbol())
        .collect();
    (terminal, text)
}

#[test]
fn friendly_cards_show_origin_labels_and_no_raw_dotted_rows() {
    let source = include_str!("../../../../examples/antislop.toml");
    let mut editor = ConfigEditor::new(source, "/project/antislop.toml".into()).unwrap();
    let (_, text) = render_config(&editor, 160, 40);
    assert!(text.contains("Configuration (project): /project/antislop.toml"));
    for label in [
        "Orchestrator",
        "Policy",
        "Profiles",
        "Providers",
        "Routing",
        "Project checks",
    ] {
        assert!(
            text.contains(label),
            "missing friendly section {label}: {text}"
        );
    }

    editor.selected = editor
        .fields
        .iter()
        .position(|field| field.path == ["policy", "local_commits"])
        .unwrap();
    let (_, text) = render_config(&editor, 160, 40);
    for label in [
        "Policy",
        "Local commits",
        "Single agent",
        "[ On ]",
        "[ Off ]",
    ] {
        assert!(
            text.contains(label),
            "missing friendly policy control {label}: {text}"
        );
    }
    assert!(!text.contains("policy.local_commits ="));
    assert!(!text.contains("policy.single_agent ="));

    let global = ConfigEditor::new(source, "/global/antislop.toml".into()).unwrap();
    let mut terminal = ratatui::Terminal::new(ratatui::backend::TestBackend::new(160, 40)).unwrap();
    terminal
        .draw(|frame| {
            global.draw_with_theme_for_project(
                frame,
                &Theme::from_env(),
                Some(std::path::Path::new("/global/antislop.toml")),
                Some(std::path::Path::new("/project")),
            )
        })
        .unwrap();
    let text: String = terminal
        .backend()
        .buffer()
        .content
        .iter()
        .map(|cell| cell.symbol())
        .collect();
    assert!(text.contains("Configuration (global): /global/antislop.toml"));

    let custom = ConfigEditor::new(source, "/tmp/custom.toml".into()).unwrap();
    let (_, text) = render_config(&custom, 160, 40);
    assert!(text.contains("Configuration (custom): /tmp/custom.toml"));
    let unknown = ConfigEditor::new(source, "relative.toml".into()).unwrap();
    let (_, text) = render_config(&unknown, 160, 40);
    assert!(text.contains("Configuration (unknown): relative.toml"));
}

#[test]
fn friendly_panel_walks_every_leaf_through_the_viewport() {
    let source = include_str!("../../../../examples/antislop.toml");
    let mut editor = ConfigEditor::new(source, "/project/antislop.toml".into()).unwrap();
    let mut labels = std::collections::BTreeSet::new();
    for index in 0..editor.fields.len() {
        editor.selected = index;
        let (mut terminal, text) = render_config(&editor, 120, 40);
        let panel = editor.panel_with_locations(None, Some(std::path::Path::new("/project")));
        let descriptor = panel
            .fields()
            .find(|descriptor| descriptor.field.path == editor.fields[index].path)
            .unwrap();
        assert!(
            text.contains(&descriptor.label),
            "leaf {:?} is not reachable with label {:?}: {text}",
            descriptor.path(),
            descriptor.label
        );
        assert!(
            terminal.get_cursor_position().is_ok(),
            "leaf {:?} has no viewport cursor",
            descriptor.path()
        );
        assert!(
            !text.contains(&format!("{} = ", descriptor.key.dotted())),
            "raw dotted row remains for {:?}: {text}",
            descriptor.path()
        );
        labels.insert(descriptor.label.clone());
    }
    for label in [
        "Provider binary",
        "Provider arguments",
        "Provider command override",
        "Binary override",
        "Profile arguments",
        "Profile command override",
        "Executor profile",
        "Reviewer profile",
    ] {
        assert!(
            labels.iter().any(|candidate| candidate.ends_with(label)),
            "missing advanced/routing control {label}"
        );
    }
}

#[test]
fn config_key_lines_stay_whole_at_narrow_widths() {
    use ratatui::{Terminal, backend::TestBackend};
    let editor = ConfigEditor::new(
        include_str!("../../../../examples/antislop.toml"),
        "project.toml".into(),
    )
    .unwrap();
    for (width, height) in [(12, 5), (30, 8), (40, 9), (60, 20), (100, 30)] {
        let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
        terminal
            .draw(|frame| editor.draw_with_theme(frame, &Theme::from_env(), None))
            .unwrap();
        let cells = &terminal.backend().buffer().content;
        let text: String = cells.iter().map(|cell| cell.symbol()).collect();
        let add = ["Ctrl+N add", "^N"];
        let delete = ["Ctrl+D delete", "^D"];
        if width >= 40 && height >= 9 {
            assert!(text.contains("Configuration"), "{width}x{height}: {text}");
        }
        // The compact view has no room for every key; the detail pages list them.
        let listed_on_detail_page = width < 40 && text.contains("F2 detail");
        for keys in [add, delete] {
            assert!(
                listed_on_detail_page || keys.iter().any(|key| text.contains(key)),
                "{width}x{height} lost {keys:?}: {text}"
            );
        }
    }
}

#[test]
fn selected_long_field_keeps_its_cursor_segment_visible() {
    use ratatui::{Terminal, backend::TestBackend};
    let mut editor = ConfigEditor::new(
        include_str!("../../../../examples/antislop.toml"),
        "project.toml".into(),
    )
    .unwrap();
    let value = "x".repeat(200);
    editor.fields[editor.selected].input = InputBuffer::with_text(&value);
    let mut terminal = Terminal::new(TestBackend::new(100, 16)).unwrap();
    terminal
        .draw(|frame| editor.draw_with_theme(frame, &Theme::from_env(), None))
        .unwrap();
    let (x, y) = terminal.get_cursor_position().unwrap().into();
    assert!(x < 100 && y < 16);
    let row: String = (0..100)
        .map(|column| terminal.backend().buffer()[(column, y)].symbol())
        .collect();
    assert!(row.contains("xxx"));
}
#[test]
fn decorated_controls_project_the_cursor_in_display_coordinates() {
    use ratatui::{Terminal, backend::TestBackend};
    let source = include_str!("../../../../examples/antislop.toml");
    let cases: &[(&[&str], &str, &str, usize)] = &[
        (&["policy", "local_commits"], "false", "[ Off ]", 5),
        (&["profiles", "agent", "effort"], "high", "[ High ]", 6),
        (&["orchestrator", "profile"], "agent", "[ agent ]", 7),
        (&["profiles", "agent", "provider"], "", "[ (choose) ]", 2),
        (&["profiles", "agent", "effort"], "ß", "[ SS ]", 4),
    ];
    for &(path, raw, displayed, expected_offset) in cases {
        let mut editor = ConfigEditor::new(source, "/project/antislop.toml".into()).unwrap();
        let index = editor
            .fields
            .iter()
            .position(|field| {
                field
                    .path
                    .iter()
                    .map(String::as_str)
                    .eq(path.iter().copied())
            })
            .unwrap();
        editor.selected = index;
        editor.fields[index].input = InputBuffer::with_text(raw);
        let mut terminal = Terminal::new(TestBackend::new(160, 40)).unwrap();
        terminal
            .draw(|frame| {
                editor.draw_with_theme_for_project(
                    frame,
                    &Theme::from_env(),
                    None,
                    Some(std::path::Path::new("/project")),
                )
            })
            .unwrap();
        let (x, y) = terminal.get_cursor_position().unwrap().into();
        let row: String = (0..160)
            .map(|column| terminal.backend().buffer()[(column, y)].symbol())
            .collect();
        let value_start = row
            .find(displayed)
            .unwrap_or_else(|| panic!("missing displayed control {displayed:?} on row {row:?}"));
        let cursor = usize::from(x);
        assert_eq!(
            cursor,
            value_start + expected_offset,
            "wrong cursor for {path:?} raw={raw:?}: row={row:?}, cursor={cursor}"
        );
        assert_ne!(row.as_bytes().get(cursor), Some(&b']'));
    }
}

#[test]
fn document_patching_preserves_comments_and_reports_invalid_boolean_at_the_field() {
    let source = include_str!("../../../../examples/antislop.toml").replace(
        "local_commits = true",
        "local_commits = true # keep this comment",
    );
    let mut editor = ConfigEditor::new(&source, "antislop.toml".into()).unwrap();
    let index = editor
        .fields
        .iter()
        .position(|f| f.path == ["policy", "local_commits"])
        .unwrap();
    editor.fields[index].input = InputBuffer::with_text("false");
    assert!(
        editor
            .source()
            .unwrap()
            .contains("local_commits = false # keep this comment")
    );
    editor.fields[index].input = InputBuffer::with_text("18446744073709551615");
    assert!(editor.source().is_none());
    assert!(editor.fields[index].error.is_some());
}

#[test]
fn legacy_context_route_is_rejected_by_config_editor() {
    let source = format!(
        "{}\n# Legacy route\n[routing.context]\nexecutor = \"deleted-agent\"\nreviewer = \"deleted-reviewer\"\n",
        include_str!("../../../../examples/antislop.toml")
    );
    let error = ConfigEditor::new(&source, "antislop.toml".into())
        .expect_err("legacy [routing.context] should be rejected");
    assert!(
        error.to_string().contains("retired routing work kind"),
        "{error}"
    );
}

#[test]
fn pi_selection_and_wrapper_command_survive_editor_save_and_reload() {
    use crate::config::{ProviderKind, RoleKind, WorkKind};
    assert!(kind_names::<ProviderKind>().unwrap().contains(&"pi".into()));
    let source = include_str!("../../../../examples/antislop.toml")
        .replace("[providers.pi]\nbinary = \"pi\"\n", "");
    let mut editor = ConfigEditor::new(&source, "antislop.toml".into()).unwrap();
    editor.selected = editor
        .fields
        .iter()
        .position(|field| field.path[0] == "providers")
        .unwrap();
    editor.key(KeyEvent::new(KeyCode::Char('n'), KeyModifiers::CONTROL));
    let (_, choices, index) = editor.adding.as_mut().unwrap();
    *index = choices.iter().position(|choice| choice == "pi").unwrap();
    editor.key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
    for field in &mut editor.fields {
        if field.path == ["profiles", "agent", "provider"] {
            assert!(field.choices.contains(&"pi".into()));
            field.input = InputBuffer::with_text("pi");
        }
        if field.path == ["providers", "pi", "command"] {
            field.input = InputBuffer::with_text(r#"["unsloth","launch","pi"]"#);
        }
        if field.path == ["providers", "pi", "args"] {
            field.input = InputBuffer::with_text(r#"["--custom","zażółć 👩‍💻"]"#);
        }
    }
    let saved = editor.source().unwrap();
    let mut reloaded = ConfigEditor::new(&saved, "antislop.toml".into()).unwrap();
    let config = Config::from_toml(&reloaded.source().unwrap()).unwrap();
    let resolved = config
        .resolve(WorkKind::Orchestration, RoleKind::Orchestrator)
        .unwrap();
    assert_eq!(resolved.provider, ProviderKind::Pi);
    assert_eq!(resolved.binary, std::path::PathBuf::from("unsloth"));
    assert_eq!(resolved.args, ["launch", "pi", "--custom", "zażółć 👩‍💻"]);
}

// --- Model discovery and picker ---

use super::spawn_discovery_fetch;
use crate::lean::tui::{Update, update_channel};
use std::time::Duration;

fn executable_script(directory: &std::path::Path, name: &str, body: &str) -> std::path::PathBuf {
    let path = directory.join(name);
    std::fs::write(&path, format!("#!/bin/sh\n{body}")).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    path
}

/// The example configuration with every provider binary the test needs
/// replaced by a fixture script; the draft stays a valid configuration.
fn picker_source(directory: &std::path::Path) -> (String, std::path::PathBuf, std::path::PathBuf) {
    let list_a = executable_script(directory, "list-a", "printf 'alpha-model\\nbeta-model\\n'");
    let list_b = executable_script(directory, "list-b", "printf 'lab/omega\\nlab/sigma\\n'");
    let source = include_str!("../../../../examples/antislop.toml")
        .replace(
            "binary = \"agy\"",
            &format!("binary = \"{}\"", list_a.display()),
        )
        .replace(
            "binary = \"opencode\"",
            &format!("binary = \"{}\"", list_b.display()),
        );
    (source, list_a, list_b)
}

fn ctrl_o() -> KeyEvent {
    KeyEvent::new(KeyCode::Char('o'), KeyModifiers::CONTROL)
}

fn field_index(editor: &ConfigEditor, path: [&str; 3]) -> usize {
    editor
        .fields
        .iter()
        .position(|field| {
            field.path.len() == 3
                && field
                    .path
                    .iter()
                    .zip(path)
                    .all(|(component, expected)| component == expected)
        })
        .unwrap_or_else(|| panic!("no field {path:?}"))
}

fn model_index(editor: &ConfigEditor) -> usize {
    field_index(editor, ["profiles", "agent", "model"])
}

/// Spawn the queued fetch through the production path and deliver the reply
/// through the same guard the frontend uses.
fn run_discovery(
    editor: &mut ConfigEditor,
    updates: &crate::lean::tui::UpdateSender,
    receiver: &crate::lean::tui::UpdateReceiver,
) {
    let fetch = editor.take_discovery_fetch().expect("a queued fetch");
    let _retirement = editor.take_discovery_retirement();
    let _run = spawn_discovery_fetch(fetch, updates.clone());
    let update = receiver.recv_timeout(Duration::from_secs(120)).unwrap();
    let Update::ModelCandidates {
        editor_path,
        profile_path,
        target,
        generation,
        result,
        ..
    } = update
    else {
        panic!("discovery delivered a different update");
    };
    assert!(editor.deliver_model_candidates(
        profile_path,
        target,
        &editor_path,
        generation,
        result
    ));
}

/// Spawn the queued fetch and hand back its raw reply, without delivering
/// it, so a test can mutate the draft target before the reply lands.
fn inflight_reply(
    editor: &mut ConfigEditor,
    updates: &crate::lean::tui::UpdateSender,
    receiver: &crate::lean::tui::UpdateReceiver,
) -> (
    Vec<String>,
    super::model::DiscoveryTarget,
    String,
    u64,
    crate::config::ModelListing,
) {
    let fetch = editor.take_discovery_fetch().expect("a queued fetch");
    let _retirement = editor.take_discovery_retirement();
    let _run = spawn_discovery_fetch(fetch, updates.clone());
    let update = receiver.recv_timeout(Duration::from_secs(120)).unwrap();
    let Update::ModelCandidates {
        editor_path,
        profile_path,
        target,
        generation,
        result,
        ..
    } = update
    else {
        panic!("discovery delivered a different update");
    };
    (profile_path, target, editor_path, generation, result)
}

fn set_field(editor: &mut ConfigEditor, path: [&str; 3], text: &str) {
    let index = field_index(editor, path);
    editor.fields[index].input = InputBuffer::with_text(text);
}

#[test]
fn stacked_add_and_model_picker_escape_preserves_the_draft() {
    let mut editor = ConfigEditor::new(
        include_str!("../../../../examples/antislop.toml"),
        "antislop.toml".into(),
    )
    .unwrap();
    let model = model_index(&editor);
    editor.fields[model].input = InputBuffer::with_text("typed-model");
    editor.selected = model;
    editor.adding = Some(("providers".into(), vec!["agy".into()], 0));
    editor.model_picker = Some(super::model::ModelPicker {
        profile_path: vec!["profiles".into(), "agent".into()],
        selected: 0,
    });
    editor.pending = true;
    let before = editor.inputs();

    editor.key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
    assert!(editor.adding.is_none());
    assert!(editor.model_picker.is_some());
    assert!(editor.preserve_on_reply);
    assert_eq!(editor.inputs(), before);
    editor.key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
    assert!(editor.model_picker.is_none());
    assert!(editor.visible);
    assert_eq!(editor.inputs(), before);
    editor.key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
    assert!(!editor.visible);
    assert_eq!(editor.inputs(), before);
}

#[test]
fn model_picker_lists_candidates_for_the_profiles_provider() {
    let dir = tempfile::tempdir().unwrap();
    let (source, _list_a, _list_b) = picker_source(dir.path());
    let mut editor = ConfigEditor::new(&source, "picker.toml".into()).unwrap();
    let model = model_index(&editor);
    editor.selected = model;
    editor.key(ctrl_o());
    assert!(
        editor.model_picker.is_some(),
        "Ctrl+O opened the picker: status={} target={:?}",
        editor.status,
        editor.discovery.as_ref().map(|state| &state.target)
    );
    assert!(editor.discovery.as_ref().unwrap().inflight);
    assert!(
        editor.fields[model].input.text.is_empty(),
        "discovery must not write into the input"
    );
    let (updates, receiver) = update_channel(4);
    run_discovery(&mut editor, &updates, &receiver);
    let discovery = editor.discovery.as_ref().unwrap();
    assert!(!discovery.inflight);
    assert_eq!(discovery.candidates, ["alpha-model", "beta-model"]);
    assert_eq!(
        editor.fields[model].input.text, "",
        "listing alone never writes into the field"
    );
}

#[test]
fn provider_change_replaces_model_candidates() {
    let dir = tempfile::tempdir().unwrap();
    let (source, _list_a, _list_b) = picker_source(dir.path());
    let mut editor = ConfigEditor::new(&source, "picker.toml".into()).unwrap();
    let model = model_index(&editor);
    let provider = field_index(&editor, ["profiles", "agent", "provider"]);
    editor.selected = model;
    editor.key(ctrl_o());
    let (updates, receiver) = update_channel(4);
    run_discovery(&mut editor, &updates, &receiver);
    assert_eq!(
        editor.discovery.as_ref().unwrap().candidates,
        ["alpha-model", "beta-model"]
    );
    editor.key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
    editor.selected = provider;
    for expected in ["codex", "claude", "gemini", "opencode"] {
        editor.key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
        assert_eq!(editor.fields[provider].input.text, expected);
        assert!(editor.take_discovery_fetch().is_none());
        let _retirement = editor.take_discovery_retirement();
    }
    editor.selected = model;
    editor.key(ctrl_o());
    run_discovery(&mut editor, &updates, &receiver);
    assert_eq!(
        editor.discovery.as_ref().unwrap().candidates,
        ["lab/omega", "lab/sigma"],
        "the switched provider replaced the candidates"
    );
    // Reopening serves the new provider's cached listing.
    editor.key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
    editor.selected = model;
    editor.key(ctrl_o());
    assert!(editor.model_picker.is_some());
    assert!(!editor.discovery.as_ref().unwrap().inflight);
    assert!(editor.take_discovery_fetch().is_none());
    assert_eq!(
        editor.discovery.as_ref().unwrap().candidates,
        ["lab/omega", "lab/sigma"]
    );
}

#[test]
fn picker_confirm_writes_candidate_into_model_input() {
    let dir = tempfile::tempdir().unwrap();
    let (source, _list_a, _list_b) = picker_source(dir.path());
    let mut editor = ConfigEditor::new(&source, "picker.toml".into()).unwrap();
    let model = model_index(&editor);
    editor.selected = model;
    editor.key(ctrl_o());
    let (updates, receiver) = update_channel(4);
    run_discovery(&mut editor, &updates, &receiver);
    editor.key(KeyEvent::new(KeyCode::Down, KeyModifiers::NONE));
    editor.key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
    assert!(editor.model_picker.is_none());
    assert_eq!(editor.fields[model].input.text, "beta-model");
    let saved = editor.source().unwrap();
    let config = Config::from_toml(&saved).unwrap();
    assert_eq!(
        config.profiles["agent"].model.as_deref(),
        Some("beta-model")
    );
}

#[test]
fn picker_dismiss_leaves_typed_model_untouched() {
    let dir = tempfile::tempdir().unwrap();
    let (source, _list_a, _list_b) = picker_source(dir.path());
    let mut editor = ConfigEditor::new(&source, "picker.toml".into()).unwrap();
    let model = model_index(&editor);
    editor.fields[model].input = InputBuffer::with_text("typed-model");
    editor.selected = model;
    editor.key(ctrl_o());
    let (updates, receiver) = update_channel(4);
    run_discovery(&mut editor, &updates, &receiver);
    editor.key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
    assert!(editor.model_picker.is_none());
    assert_eq!(editor.fields[model].input.text, "typed-model");
    let saved = editor.source().unwrap();
    let config = Config::from_toml(&saved).unwrap();
    assert_eq!(
        config.profiles["agent"].model.as_deref(),
        Some("typed-model")
    );
    // Free text and an empty model both stay valid.
    editor.fields[model].input = InputBuffer::new();
    let config = Config::from_toml(&editor.source().unwrap()).unwrap();
    assert_eq!(config.profiles["agent"].model, None);
}

fn failed_provider_source(directory: &std::path::Path) -> String {
    let broken = executable_script(
        directory,
        "broken-list",
        "echo listing exploded >&2; exit 1",
    );
    include_str!("../../../../examples/antislop.toml").replace(
        "binary = \"agy\"",
        &format!("binary = \"{}\"", broken.display()),
    )
}

#[test]
fn failed_discovery_typed_model_saves_unchanged() {
    let dir = tempfile::tempdir().unwrap();
    let source = failed_provider_source(dir.path());
    let mut editor = ConfigEditor::new(&source, "picker.toml".into()).unwrap();
    let model = model_index(&editor);
    editor.fields[model].input = InputBuffer::with_text("typed-model");
    editor.selected = model;
    editor.key(ctrl_o());
    let (updates, receiver) = update_channel(4);
    run_discovery(&mut editor, &updates, &receiver);
    assert_eq!(editor.fields[model].input.text, "typed-model");
    let saved = editor.source().unwrap();
    let config = Config::from_toml(&saved).unwrap();
    assert_eq!(
        config.profiles["agent"].model.as_deref(),
        Some("typed-model")
    );
    assert!(
        editor.status.contains("listing exploded"),
        "{}",
        editor.status
    );
}

#[test]
fn failed_discovery_shows_raw_error_and_save_still_works() {
    let dir = tempfile::tempdir().unwrap();
    let source = failed_provider_source(dir.path());
    let mut editor = ConfigEditor::new(&source, "picker.toml".into()).unwrap();
    let model = model_index(&editor);
    editor.selected = model;
    editor.key(ctrl_o());
    let (updates, receiver) = update_channel(4);
    run_discovery(&mut editor, &updates, &receiver);
    // The raw failure reason reaches the status surface verbatim...
    assert!(
        editor.status.contains("listing exploded"),
        "{}",
        editor.status
    );
    // ...and the failed live listing falls back to the catalog, so the
    // candidate list is never empty.
    assert_eq!(
        editor.discovery.as_ref().unwrap().source,
        crate::config::ListingSource::Catalog
    );
    assert_eq!(
        editor.discovery.as_ref().unwrap().candidates,
        crate::config::catalog_models(&crate::config::ProviderKind::Agy)
    );
    // ...and a field error keeps its status-line precedence, unclobbered by
    // the discovery note: the drawn line shows the field error.
    editor.fields[model].error = Some("field error".into());
    let mut terminal = ratatui::Terminal::new(ratatui::backend::TestBackend::new(100, 30)).unwrap();
    terminal
        .draw(|frame| editor.draw_with_theme(frame, &Theme::from_env(), None))
        .unwrap();
    let text: String = terminal
        .backend()
        .buffer()
        .content
        .iter()
        .map(|cell| cell.symbol())
        .collect();
    assert!(text.contains("field error"), "{text}");
    // Discovery never latches saving: pending stays clear and source() runs.
    assert!(!editor.pending);
    assert!(editor.source().is_some());
}

#[test]
fn model_editing_is_unblocked_while_discovery_inflight() {
    let dir = tempfile::tempdir().unwrap();
    let (source, _list_a, _list_b) = picker_source(dir.path());
    let mut editor = ConfigEditor::new(&source, "picker.toml".into()).unwrap();
    let model = model_index(&editor);
    editor.selected = model;
    editor.key(ctrl_o());
    assert!(editor.discovery.as_ref().unwrap().inflight);
    // The inflight fetch is not the `pending` latch: keys keep editing.
    assert!(!editor.pending);
    editor.key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
    for ch in "still typing".chars() {
        editor.key(KeyEvent::new(KeyCode::Char(ch), KeyModifiers::NONE));
    }
    assert_eq!(editor.fields[model].input.text, "still typing");
    assert!(!editor.pending);
    assert!(editor.source().is_some());
}

#[test]
fn provider_cycle_away_and_back_with_failed_fetch_preserves_model_text() {
    let dir = tempfile::tempdir().unwrap();
    let source = failed_provider_source(dir.path());
    let mut editor = ConfigEditor::new(&source, "picker.toml".into()).unwrap();
    let model = model_index(&editor);
    let provider = field_index(&editor, ["profiles", "agent", "provider"]);
    editor.fields[model].input = InputBuffer::with_text("typed-model");
    editor.selected = model;
    editor.key(ctrl_o());
    let (updates, receiver) = update_channel(8);
    run_discovery(&mut editor, &updates, &receiver);
    editor.key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
    editor.selected = provider;
    editor.key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
    assert_eq!(editor.fields[provider].input.text, "codex");
    assert!(editor.take_discovery_fetch().is_none());
    let _retirement = editor.take_discovery_retirement();
    for expected in ["claude", "gemini", "opencode", "pi", "agy"] {
        editor.key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
        assert_eq!(editor.fields[provider].input.text, expected);
        assert!(editor.take_discovery_fetch().is_none());
        let _retirement = editor.take_discovery_retirement();
    }
    editor.selected = model;
    editor.key(ctrl_o());
    assert!(editor.take_discovery_fetch().is_none());
    let discovery = editor.discovery.as_ref().unwrap();
    assert_eq!(discovery.source, ListingSource::Catalog);
    assert_eq!(
        discovery.candidates,
        crate::config::catalog_models(&crate::config::ProviderKind::Agy)
    );
    assert!(
        discovery
            .status
            .as_deref()
            .is_some_and(|failure| failure.contains("listing exploded")),
        "{:?}",
        discovery.status
    );
    assert_eq!(editor.fields[model].input.text, "typed-model");
    let config = Config::from_toml(&editor.source().unwrap()).unwrap();
    assert_eq!(
        config.profiles["agent"].model.as_deref(),
        Some("typed-model")
    );
}

#[test]
fn failed_catalog_listing_renders_reason_source_and_candidates_together() {
    let dir = tempfile::tempdir().unwrap();
    let source = failed_provider_source(dir.path());
    let mut editor = ConfigEditor::new(&source, "picker.toml".into()).unwrap();
    let model = model_index(&editor);
    editor.selected = model;
    editor.key(ctrl_o());
    let (updates, receiver) = update_channel(4);
    run_discovery(&mut editor, &updates, &receiver);
    let discovery = editor.discovery.as_ref().unwrap();
    assert_eq!(discovery.source, crate::config::ListingSource::Catalog);
    assert!(!discovery.candidates.is_empty());
    let mut terminal = ratatui::Terminal::new(ratatui::backend::TestBackend::new(100, 40)).unwrap();
    terminal
        .draw(|frame| editor.draw_with_theme(frame, &Theme::from_env(), None))
        .unwrap();
    let text: String = terminal
        .backend()
        .buffer()
        .content
        .iter()
        .map(|cell| cell.symbol())
        .collect();
    // The raw failure, the catalog source line AND the catalog candidates all
    // render together: the status never replaces the candidate list.
    assert!(text.contains("listing exploded"), "{text}");
    assert!(
        text.contains("Source: built-in catalog (live listing failed)"),
        "{text}"
    );
    for candidate in crate::config::catalog_models(&crate::config::ProviderKind::Agy) {
        assert!(
            text.contains(candidate),
            "missing candidate {candidate}: {text}"
        );
    }
}

#[test]
fn ctrl_o_on_codex_profile_opens_picker_with_catalog_models() {
    ctrl_o_opens_picker_with_catalog_models("codex", crate::config::ProviderKind::Codex);
}

#[test]
fn ctrl_o_on_claude_profile_opens_picker_with_catalog_models() {
    ctrl_o_opens_picker_with_catalog_models("claude", crate::config::ProviderKind::Claude);
}

/// Ctrl+O on a catalog-primary provider opens the picker listing the
/// catalog's models without spawning anything: the dead-end "no model
/// listing" note is gone, and a catalog listing carries no failure line.
fn ctrl_o_opens_picker_with_catalog_models(
    provider_text: &str,
    provider: crate::config::ProviderKind,
) {
    let dir = tempfile::tempdir().unwrap();
    let (source, _list_a, _list_b) = picker_source(dir.path());
    let mut editor = ConfigEditor::new(&source, "picker.toml".into()).unwrap();
    let model = model_index(&editor);
    let provider_field = field_index(&editor, ["profiles", "agent", "provider"]);
    editor.fields[provider_field].input = InputBuffer::with_text(provider_text);
    editor.selected = model;
    editor.key(ctrl_o());
    let (updates, receiver) = update_channel(4);
    run_discovery(&mut editor, &updates, &receiver);
    assert!(
        editor.model_picker.is_some(),
        "Ctrl+O opened the picker: status={} target={:?}",
        editor.status,
        editor.discovery.as_ref().map(|state| &state.target)
    );
    let discovery = editor.discovery.as_ref().unwrap();
    assert_eq!(discovery.source, crate::config::ListingSource::Catalog);
    assert_eq!(
        discovery.status, None,
        "a catalog listing has no failure line"
    );
    assert_eq!(
        discovery.candidates,
        crate::config::catalog_models(&provider)
    );
    assert!(
        editor.fields[model].input.text.is_empty(),
        "discovery must not write into the input"
    );
}

#[test]
fn effort_field_cycles_all_four_levels_in_order() {
    let source = include_str!("../../../../examples/antislop.toml");
    let mut editor = ConfigEditor::new(source, "effort.toml".into()).unwrap();
    let effort = field_index(&editor, ["profiles", "agent", "effort"]);
    editor.fields[effort].input = InputBuffer::with_text("low");
    editor.selected = effort;
    let mut seen = vec!["low".to_owned()];
    for _ in 0..3 {
        editor.key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
        seen.push(editor.fields[effort].input.text.clone());
    }
    assert_eq!(seen, ["low", "medium", "high", "xhigh"]);
    editor.key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
    assert_eq!(editor.fields[effort].input.text, "low");
}

#[test]
fn gemini_provider_shows_effort_hint_and_save_succeeds() {
    use ratatui::{Terminal, backend::TestBackend};
    let source = include_str!("../../../../examples/antislop.toml");
    let mut editor = ConfigEditor::new(source, "gemini.toml".into()).unwrap();
    let provider = field_index(&editor, ["profiles", "agent", "provider"]);
    editor.fields[provider].input = InputBuffer::with_text("gemini");
    let effort = field_index(&editor, ["profiles", "agent", "effort"]);
    editor.selected = effort;
    let mut terminal = Terminal::new(TestBackend::new(100, 30)).unwrap();
    terminal
        .draw(|frame| editor.draw_with_theme(frame, &Theme::from_env(), None))
        .unwrap();
    let text: String = terminal
        .backend()
        .buffer()
        .content
        .iter()
        .map(|cell| cell.symbol())
        .collect();
    assert!(text.contains("Gemini CLI has no effort control"), "{text}");
    // The hint is advisory only: saving still succeeds.
    let saved = editor.source().unwrap();
    let config = Config::from_toml(&saved).unwrap();
    assert_eq!(
        config.profiles["agent"].provider,
        crate::config::ProviderKind::Gemini
    );
    assert_eq!(config.profiles["agent"].effort, crate::config::Effort::High);
}

#[test]
fn picker_confirm_does_not_refresh_base_source() {
    let dir = tempfile::tempdir().unwrap();
    let (source, _list_a, _list_b) = picker_source(dir.path());
    let mut editor = ConfigEditor::new(&source, "picker.toml".into()).unwrap();
    let model = model_index(&editor);
    let base = editor.base_source.clone();
    editor.selected = model;
    editor.key(ctrl_o());
    let (updates, receiver) = update_channel(4);
    run_discovery(&mut editor, &updates, &receiver);
    editor.key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
    assert_eq!(editor.fields[model].input.text, "alpha-model");
    assert_eq!(editor.base_source, base, "confirm keeps the save guard");
    assert!(editor.is_dirty());
}

fn open_inflight_picker(
    dir: &tempfile::TempDir,
) -> (
    ConfigEditor,
    crate::lean::tui::UpdateSender,
    crate::lean::tui::UpdateReceiver,
    std::path::PathBuf,
    std::path::PathBuf,
) {
    let (source, list_a, list_b) = picker_source(dir.path());
    let mut editor = ConfigEditor::new(&source, "picker.toml".into()).unwrap();
    let model = model_index(&editor);
    editor.fields[model].input = InputBuffer::with_text("typed-model");
    editor.selected = model;
    editor.key(ctrl_o());
    let (updates, receiver) = update_channel(4);
    (editor, updates, receiver, list_a, list_b)
}

/// A reply fetched for the old target must be dropped once the draft
/// resolves to a different one. Navigation retires that request without
/// launching anything; the next explicit Ctrl+O fetches and lands without
/// touching the typed model.
fn assert_stale_reply_then_refetch(
    mut editor: ConfigEditor,
    updates: &crate::lean::tui::UpdateSender,
    receiver: &crate::lean::tui::UpdateReceiver,
    mutate: impl FnOnce(&mut ConfigEditor, &std::path::PathBuf),
    list_b: &std::path::PathBuf,
    expected: &[&str],
) -> ConfigEditor {
    let (profile_path, target, editor_path, generation, result) =
        inflight_reply(&mut editor, updates, receiver);
    editor.key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
    mutate(&mut editor, list_b);
    editor.key(KeyEvent::new(KeyCode::Down, KeyModifiers::NONE));
    assert!(
        editor.take_discovery_fetch().is_none(),
        "navigation must not queue a replacement"
    );
    assert!(editor.take_discovery_retirement());
    assert!(
        !editor.deliver_model_candidates(profile_path, target, &editor_path, generation, result),
        "retired reply must be dropped"
    );
    assert!(editor.discovery.as_ref().unwrap().candidates.is_empty());
    assert_eq!(
        editor.fields[model_index(&editor)].input.text,
        "typed-model"
    );
    editor.selected = model_index(&editor);
    editor.key(ctrl_o());
    run_discovery(&mut editor, updates, receiver);
    assert_eq!(editor.discovery.as_ref().unwrap().candidates, expected);
    assert_eq!(
        editor.fields[model_index(&editor)].input.text,
        "typed-model"
    );
    editor
}

#[test]
fn stale_provider_reply_is_dropped_and_refetch_replaces_it() {
    let dir = tempfile::tempdir().unwrap();
    let (editor, updates, receiver, _list_a, list_b) = open_inflight_picker(&dir);
    assert_stale_reply_then_refetch(
        editor,
        &updates,
        &receiver,
        |editor, _| set_field(editor, ["profiles", "agent", "provider"], "opencode"),
        &list_b,
        &["lab/omega", "lab/sigma"],
    );
}

#[test]
fn discovery_reply_from_before_reload_is_dropped() {
    let dir = tempfile::tempdir().unwrap();
    let (mut editor, updates, receiver, _, _) = open_inflight_picker(&dir);
    let (profile_path, target, editor_path, generation, result) =
        inflight_reply(&mut editor, &updates, &receiver);
    editor.reload_requested = true;
    editor.refresh(ConfigEditor::new(&editor.base_source, editor.path.clone()).unwrap());
    editor.selected = model_index(&editor);
    editor.open_model_picker();

    assert!(!editor.deliver_model_candidates(
        profile_path,
        target,
        &editor_path,
        generation,
        result
    ));
    assert!(editor.discovery.as_ref().unwrap().inflight);
    run_discovery(&mut editor, &updates, &receiver);
    assert!(!editor.discovery.as_ref().unwrap().inflight);
}

#[test]
fn reply_rejected_for_a_reverted_edit_does_not_block_the_next_ctrl_o() {
    let dir = tempfile::tempdir().unwrap();
    let (mut editor, updates, receiver, _, _) = open_inflight_picker(&dir);
    let (profile_path, target, editor_path, generation, result) =
        inflight_reply(&mut editor, &updates, &receiver);
    editor.key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
    let args = field_index(&editor, ["profiles", "agent", "args"]);
    let original = editor.fields[args].input.text.clone();
    set_field(&mut editor, ["profiles", "agent", "args"], "[\"--moved\"]");
    assert!(!editor.deliver_model_candidates(
        profile_path,
        target,
        &editor_path,
        generation,
        result
    ));
    set_field(&mut editor, ["profiles", "agent", "args"], &original);
    editor.key(KeyEvent::new(KeyCode::Down, KeyModifiers::NONE));
    editor.selected = model_index(&editor);
    editor.key(ctrl_o());
    run_discovery(&mut editor, &updates, &receiver);
    assert_eq!(
        editor.discovery.as_ref().unwrap().candidates,
        ["alpha-model", "beta-model"]
    );
}

#[test]
fn stale_binary_reply_is_dropped_and_refetch_replaces_it() {
    let dir = tempfile::tempdir().unwrap();
    let (editor, updates, receiver, _list_a, list_b) = open_inflight_picker(&dir);
    let list_b_text = list_b.display().to_string();
    assert_stale_reply_then_refetch(
        editor,
        &updates,
        &receiver,
        move |editor, _| set_field(editor, ["profiles", "agent", "binary"], &list_b_text),
        &list_b,
        &["lab/omega", "lab/sigma"],
    );
}

#[test]
fn stale_command_reply_is_dropped_and_refetch_replaces_it() {
    let dir = tempfile::tempdir().unwrap();
    let (editor, updates, receiver, _list_a, list_b) = open_inflight_picker(&dir);
    let command = format!(r#"["{}", "extra"]"#, list_b.display());
    assert_stale_reply_then_refetch(
        editor,
        &updates,
        &receiver,
        move |editor, _| set_field(editor, ["profiles", "agent", "command"], &command),
        &list_b,
        &["lab/omega", "lab/sigma"],
    );
}

#[test]
fn stale_args_reply_is_dropped_and_args_do_not_share_the_cache() {
    let dir = tempfile::tempdir().unwrap();
    let (editor, updates, receiver, _list_a, list_b) = open_inflight_picker(&dir);
    let mut editor = assert_stale_reply_then_refetch(
        editor,
        &updates,
        &receiver,
        |editor, _| set_field(editor, ["profiles", "agent", "args"], r#"["--changed"]"#),
        &list_b,
        &["alpha-model", "beta-model"],
    );
    // A different args vector must not hit the listing cached for the
    // previous one: reopening queues a fresh fetch instead of serving it.
    set_field(&mut editor, ["profiles", "agent", "args"], r#"["--other"]"#);
    editor.selected = model_index(&editor);
    editor.open_model_picker();
    assert!(editor.discovery.as_ref().unwrap().inflight);
    assert!(editor.take_discovery_fetch().is_some());
}

#[test]
fn long_candidate_list_scrolls_keeping_selection_visible() {
    let mut editor = ConfigEditor::new(
        include_str!("../../../../examples/antislop.toml"),
        "picker.toml".into(),
    )
    .unwrap();
    editor.capture_discovery(
        true,
        crate::config::ListingSource::Live,
        (0..20).map(|i| format!("candidate-{i:02}")).collect(),
        None,
    );
    for _ in 0..15 {
        editor.key(KeyEvent::new(KeyCode::Down, KeyModifiers::NONE));
    }
    let mut terminal = ratatui::Terminal::new(ratatui::backend::TestBackend::new(60, 12)).unwrap();
    terminal
        .draw(|frame| editor.draw_with_theme(frame, &Theme::from_env(), None))
        .unwrap();
    let text: String = terminal
        .backend()
        .buffer()
        .content
        .iter()
        .map(|cell| cell.symbol())
        .collect();
    assert!(
        text.contains("candidate-15"),
        "selection must stay visible: {text}"
    );
    assert!(!text.contains("candidate-00"), "list must scroll: {text}");
    assert!(text.contains("Source: provider CLI"), "{text}");
}

#[test]
fn draft_discovery_target_matches_command_resolution_precedence() {
    use crate::config::{CommandLine, Effort, Profile, ProviderConfig, resolve_command};
    let source = include_str!("../../../../examples/antislop.toml");
    let mut editor = ConfigEditor::new(source, "precedence.toml".into()).unwrap();
    let set = |editor: &mut ConfigEditor, path: [&str; 3], text: &str| {
        let index = field_index(editor, path);
        editor.fields[index].input = InputBuffer::with_text(text);
    };
    let config = Config::from_toml(source).unwrap();
    // Provider binary: the plain case resolves exactly like resolve_command.
    let target = editor.profile_target("agent").unwrap();
    assert_eq!(
        resolve_command(
            &config.providers[&crate::config::ProviderKind::Agy],
            &config.profiles["agent"]
        )
        .unwrap(),
        (target.binary, target.args)
    );
    // Provider command + merged args, mirroring the resolution anchor.
    set(
        &mut editor,
        ["providers", "agy", "command"],
        r#"["provider-wrapper", "base"]"#,
    );
    set(
        &mut editor,
        ["providers", "agy", "args"],
        r#"["provider-arg"]"#,
    );
    set(
        &mut editor,
        ["profiles", "agent", "args"],
        r#"["profile-arg"]"#,
    );
    let provider = ProviderConfig {
        binary: "provider".into(),
        args: vec!["provider-arg".into()],
        command: Some(CommandLine(vec!["provider-wrapper".into(), "base".into()])),
    };
    let profile = Profile {
        provider: crate::config::ProviderKind::Agy,
        binary: None,
        args: vec!["profile-arg".into()],
        command: None,
        model: None,
        effort: Effort::High,
        fallback: vec![],
    };
    let target = editor.profile_target("agent").unwrap();
    assert_eq!(
        resolve_command(&provider, &profile).unwrap(),
        (target.binary, target.args)
    );
    // Profile binary wins over the provider command.
    set(
        &mut editor,
        ["profiles", "agent", "binary"],
        "profile-binary",
    );
    let mut profile = profile;
    profile.binary = Some("profile-binary".into());
    let target = editor.profile_target("agent").unwrap();
    assert_eq!(
        resolve_command(&provider, &profile).unwrap(),
        (target.binary, target.args)
    );
    // Profile command wins over everything.
    set(
        &mut editor,
        ["profiles", "agent", "command"],
        r#"["profile-wrapper", "command"]"#,
    );
    profile.command = Some(CommandLine(vec![
        "profile-wrapper".into(),
        "command".into(),
    ]));
    let target = editor.profile_target("agent").unwrap();
    assert_eq!(
        resolve_command(&provider, &profile).unwrap(),
        (target.binary, target.args)
    );
    // A mid-edit draft degrades to None instead of hard-erroring, and a
    // whitespace-separated command is not a JSON array: no permissive
    // fallback may resolve it.
    set(&mut editor, ["profiles", "agent", "command"], "[\"unclosed");
    assert!(editor.profile_target("agent").is_none());
    set(
        &mut editor,
        ["profiles", "agent", "command"],
        "profile-wrapper command",
    );
    assert!(editor.profile_target("agent").is_none());
    set(
        &mut editor,
        ["profiles", "agent", "provider"],
        "not-a-provider",
    );
    assert!(editor.profile_target("agent").is_none());
}

#[test]
fn compact_pager_reaches_every_field_at_39x12_and_12x5_without_panic() {
    let source = include_str!("../../../../examples/antislop.toml");
    let mut editor = ConfigEditor::new(source, "/project/antislop.toml".into()).unwrap();
    for index in 0..editor.fields.len() {
        editor.selected = index;
        for (width, height) in [(39, 12), (12, 5)] {
            let (mut terminal, text) = render_config(&editor, width, height);
            assert!(
                terminal.get_cursor_position().is_ok(),
                "field {index} has no cursor at {width}x{height}: {text}"
            );
            // The section pager names the active section at both sizes.
            let section = &editor.fields[index].path[0];
            let panel = editor.panel_with_locations(None, Some(std::path::Path::new("/project")));
            let label = panel
                .section(section)
                .map(|s| s.label.clone())
                .unwrap_or_default();
            assert!(
                text.contains(&label.chars().take(4).collect::<String>()),
                "pager missing section {label:?} at {width}x{height}: {text}"
            );
        }
    }
    // The 40x12 and 80x24 full-panel paths keep a cursor for every field too.
    for index in 0..editor.fields.len() {
        editor.selected = index;
        for (width, height) in [(40, 12), (80, 24)] {
            let (mut terminal, text) = render_config(&editor, width, height);
            assert!(
                terminal.get_cursor_position().is_ok(),
                "field {index} has no cursor at {width}x{height}: {text}"
            );
        }
    }
    // Below the 12x5 minimum the guard path renders nothing and never panics.
    let _ = render_config(&editor, 11, 4);
}

#[test]
fn compact_long_error_wraps_below_selected_field_and_keeps_unicode_intact() {
    let mut editor = ConfigEditor::new(
        include_str!("../../../../examples/antislop.toml"),
        "/project/antislop.toml".into(),
    )
    .unwrap();
    let index = editor
        .fields
        .iter()
        .position(|f| f.path == ["policy", "local_commits"])
        .unwrap();
    editor.selected = index;
    editor.fields[index].input = InputBuffer::with_text("zażółć 👩‍💻 e\u{301} 中文");
    editor.fields[index].error = Some(
        "invalid boolean value for local_commits: expected true or false, got a very long diagnostic that must wrap".into(),
    );
    let (_, text) = render_config(&editor, 39, 12);
    assert!(text.contains("invalid boolean"), "error not shown: {text}");
    assert!(text.contains("zażółć"), "combining/ZWJ value split: {text}");
    assert!(text.contains("👩‍💻"), "ZWJ sequence split: {text}");
    // First error line is visible; the wrapped continuation is in the window.
    assert!(
        text.contains("expected true"),
        "error continuation missing: {text}"
    );
}

#[test]
fn compact_long_error_visible_for_deep_and_last_fields_at_39x12() {
    // Regression: late fields used to panic on wrapped-error insertion
    // (insertion index > len) and deep fields hid the error continuation
    // because the window placed the selected row last.
    let mut editor = ConfigEditor::new(
        include_str!("../../../../examples/antislop.toml"),
        "/project/antislop.toml".into(),
    )
    .unwrap();
    for index in [40usize, 45, 50, 51, 52] {
        editor.selected = index;
        editor.fields[index].error = Some(
            "invalid value for this field: expected a recognised profile, got a very long diagnostic that must wrap across several lines and end with ZZZTAIL".into(),
        );
        let (mut terminal, text) = render_config(&editor, 39, 12);
        assert!(
            terminal.get_cursor_position().is_ok(),
            "field {index} ({:?}) has no cursor at 39x12: {text}",
            editor.fields[index].path
        );
        assert!(
            text.contains("ZZZTAIL"),
            "field {index} ({:?}) error tail not visible at 39x12: {text}",
            editor.fields[index].path
        );
        editor.fields[index].error = None;
    }
    // At the 12x5 minimum the same late fields must not panic, even
    // though only one body row fits; the selected row stays visible.
    for index in [51usize, 52] {
        editor.selected = index;
        editor.fields[index].error =
            Some("invalid value: a very long diagnostic ending with ZZZTAIL".into());
        let (mut terminal, text) = render_config(&editor, 12, 5);
        assert!(
            terminal.get_cursor_position().is_ok(),
            "field {index} has no cursor at 12x5: {text}"
        );
        editor.fields[index].error = None;
    }
}

#[test]
fn compact_model_picker_is_a_bounded_full_area_viewport() {
    let mut editor = ConfigEditor::new(
        include_str!("../../../../examples/antislop.toml"),
        "picker.toml".into(),
    )
    .unwrap();
    editor.capture_discovery(
        true,
        crate::config::ListingSource::Live,
        (0..20).map(|i| format!("candidate-{i:02}")).collect(),
        None,
    );
    for _ in 0..15 {
        editor.key(KeyEvent::new(KeyCode::Down, KeyModifiers::NONE));
    }
    for (width, height) in [(39, 12), (12, 5)] {
        let (_, text) = render_config(&editor, width, height);
        assert!(
            text.contains("Models for"),
            "picker hidden at {width}x{height}: {text}"
        );
        // At 12 columns the candidate name itself is clipped by the
        // viewport, but the selected row (and its marker) is the one shown.
        if width >= 20 {
            assert!(
                text.contains("candidate-15"),
                "selection not visible at {width}x{height}: {text}"
            );
        } else {
            assert!(
                text.contains("candidat"),
                "selected row not visible at {width}x{height}: {text}"
            );
        }
        assert!(
            !text.contains("candidate-00"),
            "picker did not scroll at {width}x{height}: {text}"
        );
    }

    let state = editor.discovery.as_mut().unwrap();
    state.source = crate::config::ListingSource::Catalog;
    state.status = Some("raw listing error".into());
    let (_, text) = render_config(&editor, 12, 5);
    assert!(text.contains("raw listing"), "{text}");
    assert!(text.contains("Source:"), "{text}");
    assert!(
        text.contains("> candidat"),
        "selected fallback model hidden: {text}"
    );
    assert!(text.contains("? help"), "picker controls hidden: {text}");
}

#[test]
fn compact_policy_on_off_states_differ_at_12x5_and_39x12() {
    let source = include_str!("../../../../examples/antislop.toml");
    for (width, height) in [(12, 5), (39, 12)] {
        let mut texts = Vec::new();
        for value in ["true", "false"] {
            let mut editor = ConfigEditor::new(source, "/project/antislop.toml".into()).unwrap();
            let index = editor
                .fields
                .iter()
                .position(|f| f.path == ["policy", "local_commits"])
                .unwrap();
            editor.selected = index;
            editor.fields[index].input = InputBuffer::with_text(value);
            let (mut terminal, text) = render_config(&editor, width, height);
            assert!(
                terminal.get_cursor_position().is_ok(),
                "no cursor at {width}x{height} for {value}: {text}"
            );
            texts.push(text);
        }
        assert!(
            texts[0].contains("On"),
            "true not shown as On at {width}x{height}: {}",
            texts[0]
        );
        assert!(
            texts[1].contains("Off"),
            "false not shown as Off at {width}x{height}: {}",
            texts[1]
        );
        assert_ne!(texts[0], texts[1], "On/Off states must visibly differ");
    }
}

#[test]
fn compact_model_text_and_cursor_remain_usable_at_12x5() {
    let mut editor = ConfigEditor::new(
        include_str!("../../../../examples/antislop.toml"),
        "/project/antislop.toml".into(),
    )
    .unwrap();
    let index = model_index(&editor);
    editor.selected = index;
    editor.fields[index].input = InputBuffer::with_text("beta-model");
    for (width, height) in [(12, 5), (39, 12)] {
        let (mut terminal, text) = render_config(&editor, width, height);
        assert!(
            terminal.get_cursor_position().is_ok(),
            "model field has no cursor at {width}x{height}: {text}"
        );
        assert!(
            text.contains("beta"),
            "model text not visible at {width}x{height}: {text}"
        );
    }
    // Editing the value still works after rendering.
    editor.key(KeyEvent::new(KeyCode::Char('x'), KeyModifiers::NONE));
    assert!(editor.fields[index].input.text.contains('x'));
}

#[test]
fn compact_add_choices_are_distinct_and_selection_moves() {
    let mut editor = ConfigEditor::new(
        include_str!("../../../../examples/antislop.toml"),
        "/project/antislop.toml".into(),
    )
    .unwrap();
    // Delete one provider first so the Add overlay has a distinct choice.
    editor.selected = editor
        .fields
        .iter()
        .rposition(|f| f.path.first().map(String::as_str) == Some("providers"))
        .unwrap();
    editor.key(KeyEvent::new(KeyCode::Char('d'), KeyModifiers::CONTROL));
    editor.key(KeyEvent::new(KeyCode::Char('n'), KeyModifiers::CONTROL));
    assert!(
        editor.adding.is_some(),
        "Ctrl+N opens the Add overlay: {}",
        editor.status
    );
    let first_choice = editor.adding.as_ref().unwrap().1[0].clone();
    for (width, height) in [(12, 5), (39, 12)] {
        let (_, text) = render_config(&editor, width, height);
        assert!(
            text.contains("Add provider"),
            "Add title missing at {width}x{height}: {text}"
        );
        assert!(
            text.contains(&first_choice),
            "first choice not visible at {width}x{height}: {text}"
        );
    }
    editor.key(KeyEvent::new(KeyCode::Down, KeyModifiers::NONE));
    let (_, text) = render_config(&editor, 39, 12);
    let (_, choices, selected) = editor.adding.as_ref().unwrap();
    assert!(*selected < choices.len());
    assert!(
        text.contains(&choices[*selected]),
        "selected choice not visible: {text}"
    );
    assert!(
        text.contains(&format!("> {}", choices[*selected])),
        "selection marker missing: {text}"
    );
    editor.key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
    assert!(editor.adding.is_none());
}

#[test]
fn compact_detail_pages_reach_error_tail_and_source_and_keep_draft() {
    let mut editor = ConfigEditor::new(
        include_str!("../../../../examples/antislop.toml"),
        "/project/antislop.toml".into(),
    )
    .unwrap();
    let index = editor
        .fields
        .iter()
        .position(|f| f.path == ["policy", "local_commits"])
        .unwrap();
    editor.selected = index;
    editor.fields[index].input = InputBuffer::with_text("zażółć 👩‍💻 e\u{301} 中文");
    editor.fields[index].error = Some(
        "invalid boolean value for local_commits: expected true or false, got a very long diagnostic that must wrap across several lines and end with ZZZTAIL".into(),
    );
    let before = editor.inputs();
    editor.key(KeyEvent::new(KeyCode::F(2), KeyModifiers::NONE));
    assert!(editor.pager_detail.is_some());
    let mut reached = false;
    for _ in 0..12 {
        let (_, text) = render_config(&editor, 12, 5);
        if text.contains("ZZZTAIL") {
            reached = true;
            break;
        }
        editor.key(KeyEvent::new(KeyCode::PageDown, KeyModifiers::NONE));
    }
    assert!(reached, "diagnostics tail unreachable at 12x5");
    assert_eq!(editor.selected, index);
    assert_eq!(editor.inputs(), before);
    // Cycle to Source: origin and full path are paged, not truncated away.
    editor.key(KeyEvent::new(KeyCode::Tab, KeyModifiers::NONE));
    let mut saw_path = false;
    for _ in 0..12 {
        let (_, text) = render_config(&editor, 39, 12);
        if text.contains("/project/antislop.toml") {
            saw_path = true;
            break;
        }
        editor.key(KeyEvent::new(KeyCode::PageDown, KeyModifiers::NONE));
    }
    assert!(saw_path, "full source path unreachable via detail pages");
    editor.key(KeyEvent::new(KeyCode::Tab, KeyModifiers::NONE));
    let (_, text) = render_config(&editor, 39, 12);
    assert!(
        text.contains("Ctrl+R"),
        "actions page missing reload: {text}"
    );
    editor.key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
    assert!(editor.pager_detail.is_none());
    assert_eq!(editor.inputs(), before);
    assert_eq!(editor.selected, index);
}

#[test]
fn compact_empty_card_and_unicode_value_stay_intact() {
    let mut editor = ConfigEditor::new(
        include_str!("../../../../examples/antislop.toml"),
        "/project/antislop.toml".into(),
    )
    .unwrap();
    editor
        .fields
        .retain(|f| f.path.first().map(String::as_str) != Some("providers"));
    editor.selected_section = Some("providers".into());
    let (_, text) = render_config(&editor, 39, 12);
    assert!(text.contains("No entries"), "empty card not shown: {text}");
    editor.selected_section = None;
    let index = model_index(&editor);
    editor.selected = index;
    editor.fields[index].input = InputBuffer::with_text("zażółć 👩‍💻 e\u{301} 中文");
    for (width, height) in [(12, 5), (39, 12)] {
        editor.fields[index].input.move_end();
        let (before, _, rows) = cursor_row(&editor, width, height);
        assert!(before.ends_with("e\u{301} 中文"), "{before:?} {rows:#?}");
        editor.fields[index].input.move_home();
        let (_, row, rows) = cursor_row(&editor, width, height);
        assert!(row.contains("zażółć"), "{width}x{height}: {rows:#?}");
    }
}

#[test]
fn presentation_order_scales_linearly_and_stays_correct_after_edits() {
    let base = include_str!("../../../../examples/antislop.toml");
    let count_visits = |editor: &mut ConfigEditor| {
        view::FIELD_VISITS.set(0);
        let stops = editor.presentation_stops();
        (stops, view::FIELD_VISITS.get())
    };
    let build = |count: usize| -> ConfigEditor {
        let mut source = base.to_owned();
        for i in 0..count {
            source.push_str(&format!(
                "[profiles.gen-{i}]\nprovider = \"codex\"\neffort = \"high\"\n\n"
            ));
        }
        ConfigEditor::new(&source, "antislop.toml".into()).unwrap()
    };
    let mut mid = build(1000);
    let (mid_stops, mid_visits) = count_visits(&mut mid);
    let mut large = build(10000);
    let (large_stops, large_visits) = count_visits(&mut large);
    assert_eq!(mid_stops.len(), mid.fields.len());
    assert_eq!(large_stops.len(), large.fields.len());
    assert!(mid_visits >= mid.fields.len(), "field visits not counted");
    assert!(
        large_visits.div_ceil(large.fields.len()) <= mid_visits.div_ceil(mid.fields.len()),
        "presentation order looks super-linear: {mid_visits} visits for {} fields, {large_visits} for {}",
        mid.fields.len(),
        large.fields.len()
    );
    let (cached_stops, cached_visits) = count_visits(&mut large);
    assert_eq!(cached_stops.len(), large_stops.len());
    assert_eq!(cached_visits, 0, "second lookup rebuilt the order");
    // Rendering the last field of a huge draft stays bounded and finds its cursor.
    large.selected = large.fields.len() - 1;
    let (mut terminal, _) = render_config(&large, 12, 5);
    assert!(terminal.get_cursor_position().is_ok());
    // Add/delete keep the shared order and selection inside the section.
    let mut editor = build(3);
    editor.selected = editor
        .fields
        .iter()
        .position(|f| f.path.first().map(String::as_str) == Some("profiles"))
        .unwrap();
    editor.key(KeyEvent::new(KeyCode::Char('n'), KeyModifiers::CONTROL));
    let added = editor.fields.len();
    assert!(added > 3 * 6, "profile add did not append fields");
    editor.key(KeyEvent::new(KeyCode::Char('d'), KeyModifiers::CONTROL));
    assert_eq!(
        editor.fields[editor.selected]
            .path
            .first()
            .map(String::as_str),
        Some("profiles")
    );
    assert_eq!(editor.presentation_stops().len(), editor.fields.len());
}

fn logging_wrapper(
    directory: &std::path::Path,
    name: &str,
    log: &std::path::Path,
    model: &str,
) -> std::path::PathBuf {
    executable_script(
        directory,
        name,
        &format!(
            "printf 'invoked\\n' >> {}\nprintf '%s\\n' {}",
            log.display(),
            model
        ),
    )
}

fn log_count(path: &std::path::Path) -> usize {
    std::fs::read_to_string(path)
        .map(|text| text.lines().count())
        .unwrap_or(0)
}

fn relative_wrapper_source() -> String {
    include_str!("../../../../examples/antislop.toml")
        .replace("binary = \"agy\"", "binary = \"./wrapper\"")
}

#[test]
fn discovery_uses_owner_directory_for_relative_binary_and_cache_is_owner_scoped() {
    let a = tempfile::tempdir().unwrap();
    let b = tempfile::tempdir().unwrap();
    executable_script(a.path(), "wrapper", "printf 'a-model\\n'");
    executable_script(b.path(), "wrapper", "printf 'b-model\\n'");
    let source = relative_wrapper_source();
    // The same global config path for both owners: the config file's
    // directory must not decide where the relative binary runs.
    let mut editor = ConfigEditor::new(&source, "/global/antislop.toml".into()).unwrap();
    editor.set_owner_directory(a.path());
    let model = model_index(&editor);
    editor.fields[model].input = InputBuffer::with_text("typed-model");
    editor.selected = model;
    editor.key(ctrl_o());
    let (updates, receiver) = update_channel(4);
    run_discovery(&mut editor, &updates, &receiver);
    assert_eq!(
        editor.discovery.as_ref().unwrap().candidates,
        ["a-model"],
        "owner A must return A's wrapper model; status={:?} target={:?} owner={:?}",
        editor.discovery.as_ref().unwrap().status,
        editor.discovery.as_ref().map(|state| &state.target),
        editor.owner_directory,
    );
    assert_eq!(editor.fields[model].input.text, "typed-model");
    // Switching owner re-fetches instead of serving A's cached listing.
    editor.set_owner_directory(b.path());
    editor.key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
    editor.key(ctrl_o());
    assert!(
        editor.discovery.as_ref().unwrap().inflight,
        "owner change must not hit the A cache"
    );
    run_discovery(&mut editor, &updates, &receiver);
    assert_eq!(editor.discovery.as_ref().unwrap().candidates, ["b-model"]);
    assert_eq!(
        editor.fields[model].input.text, "typed-model",
        "typed model stays until Enter"
    );
    editor.key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
    assert_eq!(editor.fields[model].input.text, "b-model");
}

#[test]
fn invalid_discovery_targets_queue_no_fetch_and_invoke_no_wrapper() {
    let dir = tempfile::tempdir().unwrap();
    let log = dir.path().join("invocations.log");
    let wrapper = logging_wrapper(dir.path(), "wrapper", &log, "logged-model");
    let base = include_str!("../../../../examples/antislop.toml").replace(
        "binary = \"agy\"",
        &format!("binary = \"{}\"", wrapper.display()),
    );
    let cases: &[(&[&str; 3], &str)] = &[
        (&["profiles", "agent", "command"], "[]"),
        (&["profiles", "agent", "command"], r#"[""]"#),
        (&["profiles", "agent", "command"], r#"["wrapper", ""]"#),
        (
            &["profiles", "agent", "command"],
            "[\"wrapper\", \"bad\u{1}\"]",
        ),
        (&["profiles", "agent", "command"], r#"["unclosed"#),
        (&["profiles", "agent", "command"], "wrapper arg"),
        (&["profiles", "agent", "command"], r#"["wrapper", 42]"#),
        (&["profiles", "agent", "args"], r#"[""]"#),
        (&["profiles", "agent", "args"], r#"["ok", ""]"#),
        (&["profiles", "agent", "args"], "[\"ok\", \"bad\u{1}\"]"),
        (&["profiles", "agent", "args"], r#"["unclosed"#),
        (&["profiles", "agent", "args"], "--flag"),
        (&["profiles", "agent", "binary"], "bad\u{1}"),
        (&["profiles", "agent", "binary"], "   "),
        (&["providers", "agy", "binary"], "bad\u{1}"),
        (&["providers", "agy", "command"], r#"["unclosed"#),
        (&["providers", "agy", "args"], r#"[""]"#),
    ];
    for (path, text) in cases {
        let mut editor = ConfigEditor::new(&base, "picker.toml".into()).unwrap();
        let model = model_index(&editor);
        editor.fields[model].input = InputBuffer::with_text("typed-model");
        set_field(&mut editor, **path, text);
        editor.selected = model;
        editor.key(ctrl_o());
        assert!(
            editor.take_discovery_fetch().is_none(),
            "invalid {path:?}={text:?} must queue no fetch"
        );
        assert!(
            editor.model_picker.is_none(),
            "invalid target opened a picker"
        );
        assert_eq!(editor.fields[model].input.text, "typed-model");
        assert!(
            editor.status.contains("Cannot discover models"),
            "invalid {path:?}: status={}",
            editor.status
        );
        assert_eq!(
            log_count(&log),
            0,
            "invalid {path:?}={text:?} invoked the wrapper"
        );
    }
    // A valid explicit profile command resolves even when the unused
    // provider args are malformed: validation follows the selected launch.
    let mut editor = ConfigEditor::new(&base, "picker.toml".into()).unwrap();
    set_field(&mut editor, ["providers", "agy", "args"], r#"["unclosed"#);
    set_field(
        &mut editor,
        ["profiles", "agent", "command"],
        r#"["profile-wrapper", "x"]"#,
    );
    let target = editor.profile_target("agent").unwrap();
    assert_eq!(target.binary, std::path::PathBuf::from("profile-wrapper"));
    assert_eq!(target.args, ["x"]);
}

#[test]
fn invalid_target_after_valid_change_queues_nothing_on_navigation_or_dismissal() {
    let dir = tempfile::tempdir().unwrap();
    let log_a = dir.path().join("a.log");
    let log_b = dir.path().join("b.log");
    let wrapper_a = logging_wrapper(dir.path(), "wrapper-a", &log_a, "a-model");
    let wrapper_b = logging_wrapper(dir.path(), "wrapper-b", &log_b, "b-model");
    let source = include_str!("../../../../examples/antislop.toml").replace(
        "binary = \"agy\"",
        &format!("binary = \"{}\"", wrapper_a.display()),
    );
    let mut editor = ConfigEditor::new(&source, "picker.toml".into()).unwrap();
    let model = model_index(&editor);
    editor.fields[model].input = InputBuffer::with_text("typed-model");
    editor.selected = model;
    editor.key(ctrl_o());
    let (updates, receiver) = update_channel(8);
    run_discovery(&mut editor, &updates, &receiver);
    assert_eq!(log_count(&log_a), 1);
    editor.key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
    assert!(
        editor.take_discovery_fetch().is_none(),
        "closing the picker queues nothing"
    );
    set_field(
        &mut editor,
        ["profiles", "agent", "binary"],
        &wrapper_b.display().to_string(),
    );
    editor.key(KeyEvent::new(KeyCode::Down, KeyModifiers::NONE));
    assert!(editor.take_discovery_fetch().is_none());
    let _retirement = editor.take_discovery_retirement();
    assert_eq!(log_count(&log_b), 0);
    editor.selected = model;
    editor.key(ctrl_o());
    run_discovery(&mut editor, &updates, &receiver);
    assert_eq!(log_count(&log_b), 1);
    assert_eq!(editor.discovery.as_ref().unwrap().candidates, ["b-model"]);
    editor.key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
    assert!(editor.take_discovery_fetch().is_none());
    // Now make the target invalid: navigation and Ctrl+O queue nothing,
    // and neither wrapper runs again.
    set_field(&mut editor, ["profiles", "agent", "binary"], "bad\u{1}");
    editor.key(KeyEvent::new(KeyCode::Down, KeyModifiers::NONE));
    assert!(
        editor.take_discovery_fetch().is_none(),
        "navigation with an invalid target must queue nothing"
    );
    let _retirement = editor.take_discovery_retirement();
    editor.selected = model;
    editor.key(ctrl_o());
    assert!(editor.take_discovery_fetch().is_none());
    let _retirement = editor.take_discovery_retirement();
    editor.key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
    assert!(editor.take_discovery_fetch().is_none());
    let _retirement = editor.take_discovery_retirement();
    assert_eq!(log_count(&log_a), 1);
    assert_eq!(log_count(&log_b), 1);
    assert_eq!(editor.fields[model].input.text, "typed-model");
}

#[test]
fn navigation_does_not_launch_an_unsaved_discovery_target() {
    let dir = tempfile::tempdir().unwrap();
    let log_a = dir.path().join("a.log");
    let log_b = dir.path().join("b.log");
    let wrapper_a = logging_wrapper(dir.path(), "wrapper-a", &log_a, "a-model");
    let wrapper_b = logging_wrapper(dir.path(), "wrapper-b", &log_b, "b-model");
    let wrapper_a = wrapper_a.display().to_string();
    let wrapper_b = wrapper_b.display().to_string();
    let source = include_str!("../../../../examples/antislop.toml")
        .replace("binary = \"agy\"", &format!("binary = \"{wrapper_a}\""))
        .replace(
            "binary = \"opencode\"",
            &format!("binary = \"{wrapper_b}\""),
        );
    let command = format!(r#"["{wrapper_b}"]"#);
    let cases = [
        ("provider", "opencode", &log_b, 0),
        ("binary", wrapper_b.as_str(), &log_b, 0),
        ("command", command.as_str(), &log_b, 0),
        ("args", r#"["--changed"]"#, &log_a, 1),
    ];
    for (field, text, log, earlier) in cases {
        for key in [KeyCode::Up, KeyCode::Down, KeyCode::Tab, KeyCode::Esc] {
            let _ = fs::remove_file(&log_a);
            let _ = fs::remove_file(&log_b);
            let mut editor = ConfigEditor::new(&source, "picker.toml".into()).unwrap();
            editor.selected = model_index(&editor);
            editor.key(ctrl_o());
            let (updates, receiver) = update_channel(8);
            run_discovery(&mut editor, &updates, &receiver);
            assert_eq!(log_count(&log_a), 1);
            editor.key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));

            set_field(&mut editor, ["profiles", "agent", field], text);
            editor.key(KeyEvent::new(key, KeyModifiers::NONE));
            let queued = editor.take_discovery_fetch();
            let launched = queued.is_some();
            if let Some(fetch) = queued {
                let _run = spawn_discovery_fetch(fetch, updates.clone());
                let _ = receiver.recv_timeout(Duration::from_secs(120));
            }
            assert_eq!(log_count(log), earlier, "{field} then {key:?}");
            assert!(!launched, "{field} then {key:?} queued a fetch");
            let _retirement = editor.take_discovery_retirement();

            editor.visible = true;
            editor.selected = model_index(&editor);
            editor.key(ctrl_o());
            run_discovery(&mut editor, &updates, &receiver);
            assert_eq!(log_count(log), earlier + 1, "{field} then {key:?}");
        }
    }
}

#[test]
fn repeated_open_coalesces_identical_inflight_and_queued_targets() {
    let dir = tempfile::tempdir().unwrap();
    let (source, _list_a, _list_b) = picker_source(dir.path());
    let mut editor = ConfigEditor::new(&source, "picker.toml".into()).unwrap();
    editor.selected = model_index(&editor);
    editor.key(ctrl_o());
    let generation = editor.discovery.as_ref().unwrap().generation;
    assert!(editor.discovery.as_ref().unwrap().inflight);
    // The frontend takes the queued fetch (simulating a spawned run);
    // reopening while it is in flight must not queue a second one.
    assert!(editor.take_discovery_fetch().is_some());
    editor.key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
    editor.key(ctrl_o());
    assert!(editor.model_picker.is_some());
    assert!(editor.discovery.as_ref().unwrap().inflight);
    assert_eq!(editor.discovery.as_ref().unwrap().generation, generation);
    assert!(editor.take_discovery_fetch().is_none());
    // Navigation with an unchanged target queues nothing either.
    editor.key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
    editor.key(KeyEvent::new(KeyCode::Down, KeyModifiers::NONE));
    assert!(editor.take_discovery_fetch().is_none());
    assert!(!editor.take_discovery_retirement());

    // Queued-but-not-yet-spawned duplicates coalesce the same way.
    let mut editor = ConfigEditor::new(&source, "picker.toml".into()).unwrap();
    editor.selected = model_index(&editor);
    editor.key(ctrl_o());
    let generation = editor.discovery.as_ref().unwrap().generation;
    editor.key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
    editor.key(ctrl_o());
    assert_eq!(editor.discovery.as_ref().unwrap().generation, generation);
    assert!(editor.take_discovery_fetch().is_some());
    assert!(editor.take_discovery_fetch().is_none());
}

#[test]
fn invalid_navigation_requests_retirement_and_returning_refetches_same_target() {
    let dir = tempfile::tempdir().unwrap();
    let (source, list_a, _list_b) = picker_source(dir.path());
    let mut editor = ConfigEditor::new(&source, "picker.toml".into()).unwrap();
    editor.selected = model_index(&editor);
    editor.key(ctrl_o());
    let generation = editor.discovery.as_ref().unwrap().generation;
    assert!(editor.take_discovery_fetch().is_some());
    editor.key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
    // An invalid binary queues nothing and asks the frontend to retire
    // the in-flight run instead of leaving it to deliver stale.
    set_field(&mut editor, ["profiles", "agent", "binary"], "bad\u{1}");
    editor.key(KeyEvent::new(KeyCode::Down, KeyModifiers::NONE));
    assert!(editor.take_discovery_fetch().is_none());
    assert!(editor.take_discovery_retirement());
    assert!(!editor.take_discovery_retirement());
    assert!(!editor.discovery.as_ref().unwrap().inflight);
    set_field(
        &mut editor,
        ["profiles", "agent", "binary"],
        &list_a.display().to_string(),
    );
    editor.key(KeyEvent::new(KeyCode::Down, KeyModifiers::NONE));
    assert!(editor.take_discovery_fetch().is_none());
    editor.selected = model_index(&editor);
    editor.key(ctrl_o());
    let fetch = editor
        .take_discovery_fetch()
        .expect("explicit fetch after retirement");
    assert_eq!(fetch.target.binary, list_a);
    assert_ne!(fetch.generation, generation);
    assert!(editor.take_discovery_fetch().is_none());
}

#[test]
fn alternating_valid_args_retire_queued_work_until_explicit_ctrl_o() {
    let dir = tempfile::tempdir().unwrap();
    let (source, _list_a, _list_b) = picker_source(dir.path());
    let mut editor = ConfigEditor::new(&source, "picker.toml".into()).unwrap();
    editor.selected = model_index(&editor);
    editor.key(ctrl_o());
    let original_generation = editor.discovery.as_ref().unwrap().generation;
    assert!(editor.take_discovery_fetch().is_some());
    editor.key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
    set_field(
        &mut editor,
        ["profiles", "agent", "args"],
        r#"["--changed"]"#,
    );
    editor.key(KeyEvent::new(KeyCode::Down, KeyModifiers::NONE));
    assert!(editor.take_discovery_fetch().is_none());
    assert!(editor.take_discovery_retirement());

    editor.selected = model_index(&editor);
    editor.key(ctrl_o());
    assert!(editor.discovery.as_ref().unwrap().inflight);
    editor.key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
    set_field(&mut editor, ["profiles", "agent", "args"], "[]");
    editor.key(KeyEvent::new(KeyCode::Down, KeyModifiers::NONE));
    assert!(editor.take_discovery_fetch().is_none());
    assert!(editor.take_discovery_retirement());

    editor.selected = model_index(&editor);
    editor.key(ctrl_o());
    let fetch = editor
        .take_discovery_fetch()
        .expect("explicit fetch for the latest args");
    assert!(fetch.target.args.is_empty());
    assert_ne!(fetch.generation, original_generation);
    assert!(editor.take_discovery_fetch().is_none());
}

#[test]
fn cache_pruning_bounds_growth_across_distinct_args_and_hits_only_current_target() {
    let dir = tempfile::tempdir().unwrap();
    let log = dir.path().join("invocations.log");
    let wrapper = logging_wrapper(dir.path(), "wrapper", &log, "variant-model");
    let source = include_str!("../../../../examples/antislop.toml").replace(
        "binary = \"agy\"",
        &format!("binary = \"{}\"", wrapper.display()),
    );
    let mut editor = ConfigEditor::new(&source, "picker.toml".into()).unwrap();
    let (updates, receiver) = update_channel(4);
    editor.selected = model_index(&editor);
    editor.key(ctrl_o());
    run_discovery(&mut editor, &updates, &receiver);
    assert_eq!(editor.discovery_cache_len(), 1);
    for variant in 1..12 {
        editor.key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
        set_field(
            &mut editor,
            ["profiles", "agent", "args"],
            &format!(r#"["--v{variant}"]"#),
        );
        editor.key(KeyEvent::new(KeyCode::Down, KeyModifiers::NONE));
        assert!(
            editor.take_discovery_fetch().is_none(),
            "navigation must not launch variant {variant}"
        );
        let _retirement = editor.take_discovery_retirement();
        editor.selected = model_index(&editor);
        editor.key(ctrl_o());
        run_discovery(&mut editor, &updates, &receiver);
        assert_eq!(
            editor.discovery_cache_len(),
            1,
            "variant {variant} must prune every obsolete args entry"
        );
    }
    assert_eq!(log_count(&log), 12);
    // Same current target: a cache hit, no launch.
    editor.key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
    editor.selected = model_index(&editor);
    editor.key(ctrl_o());
    assert!(!editor.discovery.as_ref().unwrap().inflight);
    assert!(editor.take_discovery_fetch().is_none());
    assert_eq!(log_count(&log), 12);
    assert_eq!(
        editor.discovery.as_ref().unwrap().candidates,
        ["variant-model"]
    );
    // Changed args: a miss queues a fresh fetch.
    editor.key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
    set_field(&mut editor, ["profiles", "agent", "args"], r#"["--new"]"#);
    editor.selected = model_index(&editor);
    editor.key(ctrl_o());
    assert!(editor.discovery.as_ref().unwrap().inflight);
    assert!(editor.take_discovery_fetch().is_some());
    let _retirement = editor.take_discovery_retirement();
    // Owner change: entries keyed by the old workspace are pruned.
    let other = tempfile::tempdir().unwrap();
    editor.set_owner_directory(other.path());
    assert_eq!(editor.discovery_cache_len(), 0);
}

#[test]
fn structural_removal_prunes_cache_and_requests_retirement() {
    let dir = tempfile::tempdir().unwrap();
    let (source, _list_a, _list_b) = picker_source(dir.path());
    let mut editor = ConfigEditor::new(&source, "picker.toml".into()).unwrap();
    let (updates, receiver) = update_channel(4);
    editor.selected = model_index(&editor);
    editor.key(ctrl_o());
    run_discovery(&mut editor, &updates, &receiver);
    assert_eq!(editor.discovery_cache_len(), 1);
    editor.key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
    editor.selected = field_index(&editor, ["profiles", "agent", "provider"]);
    editor.key(KeyEvent::new(KeyCode::Char('d'), KeyModifiers::CONTROL));
    assert_eq!(editor.discovery_cache_len(), 0);
    assert!(editor.take_discovery_retirement());
}

#[test]
fn cache_pruning_preserves_catalog_fallback_and_raw_failure() {
    let dir = tempfile::tempdir().unwrap();
    let source = failed_provider_source(dir.path());
    let mut editor = ConfigEditor::new(&source, "picker.toml".into()).unwrap();
    let (updates, receiver) = update_channel(4);
    editor.selected = model_index(&editor);
    editor.key(ctrl_o());
    run_discovery(&mut editor, &updates, &receiver);
    assert_eq!(editor.discovery_cache_len(), 1);
    assert_eq!(
        editor.discovery.as_ref().unwrap().source,
        crate::config::ListingSource::Catalog
    );
    assert!(
        editor
            .discovery
            .as_ref()
            .unwrap()
            .status
            .as_deref()
            .unwrap_or_default()
            .contains("listing exploded")
    );
    editor.key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
    set_field(&mut editor, ["profiles", "agent", "args"], r#"["--v1"]"#);
    editor.key(KeyEvent::new(KeyCode::Down, KeyModifiers::NONE));
    assert!(editor.take_discovery_fetch().is_none());
    let _retirement = editor.take_discovery_retirement();
    editor.selected = model_index(&editor);
    editor.key(ctrl_o());
    run_discovery(&mut editor, &updates, &receiver);
    assert_eq!(editor.discovery_cache_len(), 1);
    assert_eq!(
        editor.discovery.as_ref().unwrap().source,
        crate::config::ListingSource::Catalog
    );
    // The cached failure survives a hit for the same target.
    editor.key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
    editor.selected = model_index(&editor);
    editor.key(ctrl_o());
    assert!(!editor.discovery.as_ref().unwrap().inflight);
    assert!(editor.take_discovery_fetch().is_none());
    assert!(
        editor
            .discovery
            .as_ref()
            .unwrap()
            .status
            .as_deref()
            .unwrap_or_default()
            .contains("listing exploded")
    );
}

#[test]
fn detail_pager_stays_on_the_last_line_so_up_moves_immediately() {
    let mut editor = ConfigEditor::new(
        include_str!("../../../../examples/antislop.toml"),
        "/project/antislop.toml".into(),
    )
    .unwrap();
    let index = editor
        .fields
        .iter()
        .position(|f| f.path == ["policy", "local_commits"])
        .unwrap();
    editor.selected = index;
    let rows: String = (0..40).map(|row| format!("\nrow-{row:02}")).collect();
    editor.fields[index].error = Some(format!("{}{rows}", "x".repeat(100)));
    let before = editor.inputs();
    editor.key(KeyEvent::new(KeyCode::F(2), KeyModifiers::NONE));
    editor.status.clear();

    let press = |editor: &mut ConfigEditor, code: KeyCode, (width, height): (u16, u16)| {
        editor.key(KeyEvent::new(code, KeyModifiers::NONE));
        let (_, text) = render_config(editor, width, height);
        text.match_indices("row-")
            .map(|(at, _)| text[at + 4..at + 6].parse::<usize>().unwrap())
            .collect::<Vec<_>>()
    };
    for size in [(12, 5), (80, 24)] {
        assert_eq!(press(&mut editor, KeyCode::End, size), [39], "{size:?}");
        let up = press(&mut editor, KeyCode::Up, size);
        assert_eq!(up.first(), Some(&38), "Up is dead after End at {size:?}");
        let paged = press(&mut editor, KeyCode::PageUp, size);
        assert_eq!(paged.first(), Some(&34), "PageUp at {size:?}");
        for code in [KeyCode::Down, KeyCode::PageDown] {
            for _ in 0..80 {
                press(&mut editor, code, size);
            }
            let up = press(&mut editor, KeyCode::Up, size);
            assert_eq!(up.first(), Some(&38), "Up after {code:?} at {size:?}");
        }
    }

    press(&mut editor, KeyCode::End, (12, 5));
    render_config(&editor, 80, 24);
    let up = press(&mut editor, KeyCode::Up, (80, 24));
    assert_eq!(up.first(), Some(&38), "Up after widening");
    press(&mut editor, KeyCode::End, (80, 24));
    let (_, resized) = render_config(&editor, 12, 5);
    editor.key(KeyEvent::new(KeyCode::Up, KeyModifiers::NONE));
    assert_ne!(
        render_config(&editor, 12, 5).1,
        resized,
        "Up after narrowing"
    );
    assert_eq!(
        press(&mut editor, KeyCode::Home, (80, 24)).first(),
        Some(&0)
    );
    assert_eq!(editor.selected, index);
    assert_eq!(editor.inputs(), before);
}

#[test]
fn normal_view_footer_shows_every_action_whole() {
    const ACTIONS: [&str; 8] = [
        "Ctrl+S save/apply",
        "Ctrl+R reload: discards dirty on success",
        "Ctrl+O models",
        "Esc close",
        "Ctrl+N add",
        "Ctrl+D delete",
        "F2 detail",
        "Shift+Left/Right section",
    ];
    let mut editor = ConfigEditor::new(
        include_str!("../../../../examples/antislop.toml"),
        "/project/antislop.toml".into(),
    )
    .unwrap();
    editor.selected = editor
        .fields
        .iter()
        .position(|field| field.path == ["policy", "local_commits"])
        .unwrap();
    editor.status = "status-marker".into();

    for (width, height) in [(80, 24), (60, 20), (160, 40), (40, 12), (40, 9)] {
        let size = (width, height);
        let (mut terminal, _) = render_config(&editor, width, height);
        let cursor = terminal.get_cursor_position().unwrap();
        let rows = screen_rows(&terminal, width);
        let status = rows
            .iter()
            .position(|row| row.contains("status-marker"))
            .unwrap_or_else(|| panic!("no status row at {size:?}: {rows:#?}"));
        let first = rows
            .iter()
            .position(|row| row.contains(ACTIONS[0]))
            .unwrap_or_else(|| panic!("no footer at {size:?}: {rows:#?}"));
        let shown: Vec<&str> = rows[first..status]
            .iter()
            .flat_map(|row| row.trim().split(" | "))
            .collect();
        assert_eq!(shown, ACTIONS, "{size:?}");
        assert!(usize::from(cursor.y) < first, "{size:?}");
        assert!(rows[usize::from(cursor.y)].contains("Local"), "{size:?}");
        assert!(
            rows[..first]
                .iter()
                .any(|row| row.trim_start().starts_with('>')),
            "active section hidden at {size:?}: {rows:#?}"
        );
    }

    editor.pending = true;
    let (_, text) = render_config(&editor, 80, 24);
    assert!(text.contains("Applying..."), "{text}");
    assert!(!text.contains("Ctrl+S"), "{text}");
}

fn screen_rows(terminal: &Terminal<TestBackend>, width: u16) -> Vec<String> {
    terminal
        .backend()
        .buffer()
        .content
        .chunks(usize::from(width))
        .map(|row| {
            let mut skip = 0;
            row.iter()
                .filter_map(|cell| {
                    if skip > 0 {
                        skip -= 1;
                        return None;
                    }
                    skip = cell.symbol().width().saturating_sub(1);
                    Some(cell.symbol())
                })
                .collect()
        })
        .collect()
}

fn cursor_row(editor: &ConfigEditor, width: u16, height: u16) -> (String, String, Vec<String>) {
    let (mut terminal, _) = render_config(editor, width, height);
    let cursor = terminal.get_cursor_position().unwrap();
    let rows = screen_rows(&terminal, width);
    let row = rows[usize::from(cursor.y)].clone();
    let mut column = 0;
    let before = row
        .graphemes(true)
        .take_while(|grapheme| {
            column += grapheme.width();
            column <= usize::from(cursor.x)
        })
        .collect();
    (before, row, rows)
}

fn example_editor(path: &[&str]) -> (ConfigEditor, usize) {
    let mut editor = ConfigEditor::new(
        include_str!("../../../../examples/antislop.toml"),
        "/project/antislop.toml".into(),
    )
    .unwrap();
    let index = editor
        .fields
        .iter()
        .position(|field| {
            field
                .path
                .iter()
                .map(String::as_str)
                .eq(path.iter().copied())
        })
        .unwrap();
    editor.selected = index;
    (editor, index)
}

#[test]
fn narrow_profile_arguments_show_value_and_typed_text_at_the_cursor() {
    let (mut editor, index) = example_editor(&["profiles", "agent", "args"]);
    let (_, row, rows) = cursor_row(&editor, 40, 12);
    assert!(row.contains("[]"), "{rows:#?}");
    assert!(
        rows.iter()
            .any(|row| row.contains("agent: Profile arguments")),
        "{rows:#?}"
    );
    for character in "zq7".chars() {
        editor.key(KeyEvent::new(KeyCode::Char(character), KeyModifiers::NONE));
    }
    let input = &editor.fields[index].input;
    let typed = input.text[..input.cursor].to_owned();
    assert!(typed.ends_with("zq7"), "{typed}");
    let (before, row, rows) = cursor_row(&editor, 40, 12);
    assert!(before.ends_with(&typed), "{before:?} {rows:#?}");
    assert!(row.contains(&editor.fields[index].input.text), "{rows:#?}");
}

#[test]
fn narrow_orchestrator_profile_choice_shows_its_whole_value() {
    let (mut editor, index) = example_editor(&["orchestrator", "profile"]);
    for error in [None, Some("invalid value")] {
        editor.fields[index].error = error.map(Into::into);
        for (width, height) in [(40, 12), (60, 20), (40, 9)] {
            let (before, row, rows) = cursor_row(&editor, width, height);
            assert!(row.contains("[ agent ]"), "{width}x{height}: {rows:#?}");
            assert!(before.ends_with("[ agent"), "{width}x{height}: {before:?}");
        }
    }
}

#[test]
fn long_labels_and_values_keep_the_active_segment_and_cursor_visible() {
    let values = [
        format!("{}TAIL", "long-value ".repeat(20)),
        format!("{}终点", "漢字".repeat(60)),
        format!("{}👩‍💻", "👩‍💻".repeat(50)),
        format!("{}e\u{301}", "a\u{308}".repeat(90)),
    ];
    for path in [
        ["profiles", "agent", "args"],
        ["profiles", "agent", "command"],
        ["profiles", "agent", "model"],
    ] {
        let (mut editor, index) = example_editor(&path);
        for value in &values {
            let tail = value.graphemes(true).next_back().unwrap();
            editor.fields[index].input = InputBuffer::with_text(value);
            for error in [None, Some("invalid value")] {
                editor.fields[index].error = error.map(Into::into);
                for (width, height) in [(40, 12), (60, 20), (80, 24), (160, 40), (40, 9)] {
                    let (before, row, rows) = cursor_row(&editor, width, height);
                    assert!(
                        before.ends_with(tail),
                        "{path:?} {tail:?} {width}x{height}: {row:?} {rows:#?}"
                    );
                }
            }
        }
    }
}

#[test]
fn end_cursor_follows_a_typed_value_of_every_length() {
    for path in [
        ["profiles", "agent", "args"].as_slice(),
        &["orchestrator", "profile"],
    ] {
        let (mut editor, index) = example_editor(path);
        for length in 1..150 {
            editor.fields[index].input = InputBuffer::with_text("x".repeat(length));
            for (width, height) in [(40, 12), (60, 20), (80, 24), (160, 40), (40, 9)] {
                let (before, row, rows) = cursor_row(&editor, width, height);
                assert!(
                    before.ends_with('x') && !row[before.len()..].starts_with('x'),
                    "{path:?} {length} {width}x{height}: {before:?} {rows:#?}"
                );
            }
        }
    }
}

#[test]
fn long_entry_names_keep_the_setting_name_in_a_stacked_label() {
    let source = include_str!("../../../../examples/antislop.toml")
        .replace("profiles.agent", "profiles.quality-reviewer")
        .replace("\"agent\"", "\"quality-reviewer\"");
    let mut editor = ConfigEditor::new(&source, "/project/antislop.toml".into()).unwrap();
    let mut checked = 0;
    for index in 0..editor.fields.len() {
        let path = editor.fields[index].path.join(".");
        let setting = match path.as_str() {
            "profiles.quality-reviewer.args" => "Profile arguments",
            "profiles.quality-reviewer.command" => "Profile command",
            "routing.security_performance.executor" => "Executor profile",
            "routing.security_performance.reviewer" => "Reviewer profile",
            _ => continue,
        };
        editor.selected = index;
        let (_, _, rows) = cursor_row(&editor, 40, 12);
        assert!(
            rows.iter().any(|row| row.contains(setting)),
            "{path}: {rows:#?}"
        );
        checked += 1;
    }
    assert_eq!(checked, 4);
}

const SWEEP: [(u16, u16); 6] = [(12, 5), (39, 12), (39, 8), (60, 8), (40, 9), (40, 12)];

fn assert_whole_hints(rows: &[String], context: &str) {
    const HINTS: [&str; 44] = [
        "Enter edit",
        "Enter edits the list.",
        "Enter apply",
        "a add",
        "x/Del remove",
        "u/d move",
        "↑/↓ select",
        "^/v select",
        "Ctrl+S save/apply",
        "Ctrl+R reload: discards dirty on success",
        "Ctrl+O models",
        "Ctrl+D delete",
        "Shift+Left/Right section",
        "Ctrl+S save",
        "Ctrl+R reload",
        "? help",
        "F2 detail",
        "F2 next",
        "Esc close",
        "Esc back",
        "Esc cancel",
        "Enter add",
        "Enter pick",
        "Up/Down/Tab choose",
        "Up/Down move",
        "PgUp/PgDn page",
        "Shift+←/→ sections",
        "Shift+</> sections",
        "↑/↓ fields",
        "^/v fields",
        "↑/↓ scroll",
        "^/v scroll",
        "↑/↓ choose",
        "^/v choose",
        "↑/↓ move",
        "^/v move",
        "Ctrl+N add",
        "Ctrl+N: Add provider",
        "Ctrl+N: Add profile",
        "Ctrl+N: Add profile (global action)",
        "Ctrl+N: Add route",
        "Enter cycles the choice.",
        "Enter cycles the choices.",
        "Enter cycles the available choices.",
    ];
    const KEYS: [&str; 10] = [
        "Ctr", "Shift", "Esc", "Ente", "?", "F2", "PgU", "Up/", "↑", "^/",
    ];
    for row in rows {
        for part in row.split(" | ").flat_map(|part| part.split("  ")) {
            let part = part.rsplit("; ").next().unwrap().trim();
            assert!(
                !KEYS.iter().any(|key| part.starts_with(key)) || HINTS.contains(&part),
                "{context}: cut hint {part:?} in {rows:#?}"
            );
        }
    }
}

fn shown_rows(editor: &ConfigEditor, (width, height): (u16, u16), context: &str) -> Vec<String> {
    let rows = screen_rows(&render_config(editor, width, height).0, width);
    println!("--- {context} {width}x{height} ---\n{}", rows.join("\n"));
    rows
}

fn has(rows: &[String], hint: &str) -> bool {
    rows.iter().any(|row| row.contains(hint))
}

#[test]
fn compact_view_shows_every_action_whole_or_points_to_the_full_list() {
    let count = example_editor(&["policy", "local_commits"]).0.fields.len();
    for index in 0..count {
        let (mut editor, _) = example_editor(&["policy", "local_commits"]);
        editor.selected = index;
        for size in SWEEP {
            let context = format!("field {index}");
            let rows = shown_rows(&editor, size, &context);
            assert_whole_hints(&rows, &format!("{context} {size:?}"));
            assert!(has(&rows, "F2 detail"), "{context} {size:?}: {rows:#?}");
            if matches!(size, (39, 12 | 8) | (60, 8)) {
                let list = editor.fields[index].is_fallback_list();
                for hint in COMPACT_HINTS {
                    let hint = match hint {
                        "Ctrl+O models" if list => "Enter edit",
                        hint => hint,
                    };
                    assert!(has(&rows, hint), "{hint} {context} {size:?}: {rows:#?}");
                }
            }
        }
    }
}

const COMPACT_HINTS: [&str; 8] = [
    "Ctrl+S save",
    "Ctrl+R reload",
    "Ctrl+O models",
    "Ctrl+D delete",
    "F2 detail",
    "Esc close",
    "Shift+←/→ sections",
    "↑/↓ fields",
];

#[test]
fn small_views_keep_value_typed_text_and_error_with_the_hints() {
    for path in [
        ["profiles", "agent", "args"].as_slice(),
        &["profiles", "agent", "model"],
        &["orchestrator", "profile"],
    ] {
        for (width, height) in [(39, 12), (60, 8), (39, 8), (12, 5)] {
            let (mut editor, index) = example_editor(path);
            for length in 1..90 {
                editor.fields[index].input = InputBuffer::with_text("x".repeat(length));
                editor.key(KeyEvent::new(KeyCode::Char('q'), KeyModifiers::NONE));
                for error in [None, Some("invalid value")] {
                    editor.fields[index].error = error.map(Into::into);
                    let (before, _, rows) = cursor_row(&editor, width, height);
                    assert!(
                        before.ends_with('q'),
                        "{path:?} {length} {width}x{height}: {before:?} {rows:#?}"
                    );
                    assert!(has(&rows, "F2 detail"), "{width}x{height}: {rows:#?}");
                }
            }
        }
    }

    for size in [(39, 12), (60, 8), (12, 5)] {
        let (mut editor, index) = example_editor(&["profiles", "agent", "args"]);
        editor.fields[index].input = InputBuffer::with_text("[]");
        for character in "zq".chars() {
            editor.key(KeyEvent::new(KeyCode::Char(character), KeyModifiers::NONE));
        }
        assert!(editor.source().is_none());
        let (before, _, rows) = cursor_row(&editor, size.0, size.1);
        assert!(before.ends_with("[]zq"), "{size:?}: {rows:#?}");
        assert!(has(&rows, "JSON array"), "{size:?}: {rows:#?}");
        let error = editor.fields[index].error.clone().unwrap();
        let tail = error.rsplit(' ').next().unwrap();
        editor.key(KeyEvent::new(KeyCode::F(2), KeyModifiers::NONE));
        assert!(
            (0..40).any(|_| {
                let found = has(&shown_rows(&editor, size, "error page"), tail);
                editor.key(KeyEvent::new(KeyCode::Down, KeyModifiers::NONE));
                found
            }),
            "{size:?}"
        );
        editor.key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
        assert_eq!(editor.fields[index].input.text, "[]zq");
    }
}

#[test]
fn overlays_and_detail_pages_show_whole_hints_at_every_boundary_size() {
    let open_picker = |status: Option<&str>, count: usize| {
        let (mut editor, _) = example_editor(&["profiles", "agent", "model"]);
        editor.capture_discovery(
            true,
            ListingSource::Live,
            (0..count).map(|i| format!("model-{i}")).collect(),
            status.map(Into::into),
        );
        editor
    };
    let (mut adding, _) = example_editor(&["policy", "local_commits"]);
    adding.adding = Some((
        "providers".into(),
        ["codex", "gemini", "claude"].map(String::from).to_vec(),
        1,
    ));
    for (name, editor, keys) in [
        ("add", &adding, ["choose", "Enter add", "Esc cancel"]),
        (
            "picker",
            &open_picker(None, 9),
            ["move", "Enter pick", "Esc cancel"],
        ),
        (
            "picker error",
            &open_picker(Some("raw listing error"), 9),
            ["move", "Enter pick", "Esc cancel"],
        ),
        (
            "picker empty",
            &open_picker(None, 0),
            ["move", "Enter pick", "Esc cancel"],
        ),
    ] {
        for size in SWEEP {
            let rows = shown_rows(editor, size, name);
            assert_whole_hints(&rows, &format!("{name} {size:?}"));
            assert!(has(&rows, ">") || name == "picker empty", "{rows:#?}");
            assert!(
                keys.iter().all(|key| has(&rows, key)) || has(&rows, "? help"),
                "{name} {size:?}: {rows:#?}"
            );
            if size != (12, 5) {
                assert!(has(&rows, "Esc cancel"), "{name} {size:?}: {rows:#?}");
            }
        }
    }

    let (mut editor, _) = example_editor(&["policy", "local_commits"]);
    for page in ["Diagnostics", "Source", "Actions"] {
        editor.key(KeyEvent::new(KeyCode::F(2), KeyModifiers::NONE));
        for size in SWEEP {
            let rows = shown_rows(&editor, size, page);
            let hints = rows
                .iter()
                .position(|row| row.contains("Esc back"))
                .unwrap_or_else(|| panic!("{page} {size:?}: {rows:#?}"));
            assert_whole_hints(&rows[hints..], &format!("{page} {size:?}"));
            assert!(has(&rows, "? help"), "{page} {size:?}: {rows:#?}");
        }
    }
}

fn scrolled(mut draw: impl FnMut(usize) -> Vec<String>) -> Vec<String> {
    (0..120).flat_map(&mut draw).collect()
}

#[test]
fn full_action_lists_are_reachable_at_every_boundary_size() {
    for (width, height) in SWEEP {
        let help = scrolled(|scroll| {
            let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
            terminal
                .draw(|frame| Help::Config.draw_scroll(frame, scroll))
                .unwrap();
            let rows = screen_rows(&terminal, width);
            if scroll == 0 {
                println!("--- help {width}x{height} ---\n{}", rows.join("\n"));
                assert!(rows[0].contains("Esc"), "{rows:#?}");
            }
            rows
        });
        let (mut editor, _) = example_editor(&["policy", "local_commits"]);
        for _ in 0..3 {
            editor.key(KeyEvent::new(KeyCode::F(2), KeyModifiers::NONE));
        }
        let page = scrolled(|_| {
            let rows = screen_rows(&render_config(&editor, width, height).0, width);
            editor.key(KeyEvent::new(KeyCode::Down, KeyModifiers::NONE));
            rows
        });
        for (name, rows) in [("help", &help), ("F2 Actions", &page)] {
            for key in [
                "Ctrl+S",
                "Ctrl+R",
                "Ctrl+O",
                "Ctrl+N",
                "Ctrl+D",
                "?",
                "F2",
                "Esc",
                "Shift+←/→",
                "save/apply",
                "reload",
                "discards",
                "delete",
                "help",
                "close",
                "section",
            ] {
                assert!(has(rows, key), "{name} {width}x{height} lacks {key}");
            }
        }
        let words = Help::Config.lines_for_width(200).join(" ");
        let words: Vec<_> = words
            .split_whitespace()
            .flat_map(|word| word.split('/'))
            .map(|word| word.trim_end_matches(':'))
            .collect();
        let inner = usize::from(if width < 40 { width } else { width - 4 });
        for line in Help::Config.lines_for_width(inner) {
            assert!(line.width() <= inner, "{line:?}");
            for word in line.split_whitespace().flat_map(|word| word.split('/')) {
                assert!(
                    words.contains(&word.trim_end_matches(':')),
                    "{width}: {word:?} is cut in {line:?}"
                );
            }
        }
    }
}

#[test]
fn hints_stay_whole_in_ascii_without_color() {
    let (editor, _) = example_editor(&["policy", "local_commits"]);
    for (width, height) in SWEEP {
        let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
        let theme = Theme::new(false, true);
        terminal
            .draw(|frame| {
                editor.draw_with_theme_for_project(frame, &theme, None, Some("/project".as_ref()))
            })
            .unwrap();
        let rows = screen_rows(&terminal, width);
        assert!(rows.iter().all(|row| row.is_ascii()), "{rows:#?}");
        assert_whole_hints(&rows, &format!("ascii {width}x{height}"));
        assert!(has(&rows, "F2 detail"), "{rows:#?}");
    }
}

#[test]
fn conflict_guidance_keeps_its_key_whole_and_is_readable_on_the_detail_page() {
    let (mut editor, _) = example_editor(&["policy", "local_commits"]);
    editor.conflict = true;
    for size in SWEEP {
        assert_whole_hints(&shown_rows(&editor, size, "conflict"), "conflict");
    }
    editor.key(KeyEvent::new(KeyCode::F(2), KeyModifiers::NONE));
    let page = scrolled(|_| {
        let rows = screen_rows(&render_config(&editor, 12, 5).0, 12);
        editor.key(KeyEvent::new(KeyCode::Down, KeyModifiers::NONE));
        rows
    });
    for word in ["externally.", "Ctrl+R:", "discard"] {
        assert!(has(&page, word), "{word}");
    }
}

#[test]
fn saving_keeps_fallback_lists_and_comments_and_warns_about_a_shared_provider() {
    let source = format!(
        "{}\n# The first backup.\n[profiles.backup]\nprovider = \"agy\"\neffort = \"high\"\nfallback = [\"last\"] # then this one\n\n[profiles.last]\nprovider = \"codex\"\neffort = \"high\"\n",
        include_str!("../../../../examples/antislop.toml")
    );
    let mut editor = ConfigEditor::new(&source, "antislop.toml".into()).unwrap();
    assert!(editor.draft_warnings().is_empty());

    set_field(&mut editor, ["profiles", "last", "effort"], "low");
    let saved = editor.source().unwrap();
    assert!(saved.contains("# The first backup.\n[profiles.backup]"));
    assert!(saved.contains("fallback = [\"last\"] # then this one\n"));

    set_field(
        &mut editor,
        ["profiles", "agent", "fallback"],
        r#"["backup"]"#,
    );
    let saved = editor.source().unwrap();
    let config = Config::from_toml(&saved).unwrap();
    assert_eq!(config.profiles["agent"].fallback, ["backup"]);
    assert_eq!(config.profiles["backup"].fallback, ["last"]);
    assert!(config.profiles["last"].fallback.is_empty());
    let keys = saved.lines().filter(|line| line.starts_with("fallback = "));
    assert_eq!(keys.count(), 2, "{saved}");
    assert!(saved.contains("fallback = [\"last\"] # then this one\n"));
    assert!(saved.contains("# The first backup."));
    assert!(saved.contains("# Copy to your project"));
    assert_eq!(editor.draft_warnings(), config.warnings());
    assert_eq!(editor.draft_warnings().len(), 1);

    editor.selected = field_index(&editor, ["profiles", "agent", "fallback"]);
    for (width, height) in [(120, 30), (39, 12)] {
        let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
        terminal.draw(|frame| editor.draw(frame)).unwrap();
        let text: String = terminal
            .backend()
            .buffer()
            .content
            .iter()
            .map(|cell| cell.symbol())
            .collect();
        assert!(text.contains("Warning: profiles."), "{text}");
    }

    set_field(
        &mut editor,
        ["profiles", "last", "fallback"],
        r#"["agent"]"#,
    );
    assert!(editor.source().is_none());
    let index = field_index(&editor, ["profiles", "last", "fallback"]);
    assert_eq!(editor.selected, index);
    let error = editor.fields[index].error.as_deref().unwrap();
    assert!(
        error.contains("fallback cycle agent -> backup -> last -> agent"),
        "{error}"
    );
}

fn fallback_source() -> String {
    format!(
        "{}\n# The spare login.\n[profiles.spare]\nprovider = \"codex\"\neffort = \"high\"\n\n[profiles.last]\nprovider = \"claude\"\neffort = \"high\"\n\n[profiles.kept]\nprovider = \"codex\"\neffort = \"high\"\nfallback = [ # keep this layout\n  \"last\",   # and this note\n]\n",
        include_str!("../../../../examples/antislop.toml")
    )
}

const UNTOUCHED_LIST: &str = "fallback = [ # keep this layout\n  \"last\",   # and this note\n]\n";

fn press_keys(editor: &mut ConfigEditor, keys: &[KeyCode]) {
    for code in keys {
        editor.key(KeyEvent::new(*code, KeyModifiers::NONE));
    }
}

fn fallback_editor(source: &str, profile: &str) -> (ConfigEditor, usize) {
    let mut editor = ConfigEditor::new(source, "antislop.toml".into()).unwrap();
    let index = field_index(&editor, ["profiles", profile, "fallback"]);
    editor.selected = index;
    (editor, index)
}

fn choose_fallback(editor: &mut ConfigEditor, name: &str) {
    press_keys(editor, &[KeyCode::Char('a')]);
    let list = editor.fallback_editor.as_ref().expect("open overlay");
    let position = editor
        .fallback_candidates(list)
        .iter()
        .position(|candidate| candidate == name)
        .unwrap_or_else(|| panic!("{name} is not offered"));
    press_keys(editor, &vec![KeyCode::Down; position]);
    press_keys(editor, &[KeyCode::Enter]);
}

fn listed(editor: &ConfigEditor) -> Vec<String> {
    editor.fallback_editor.as_ref().unwrap().entries.clone()
}

#[test]
fn fallback_editor_adds_reorders_removes_and_saves_the_applied_list() {
    let source = fallback_source();
    let (mut editor, index) = fallback_editor(&source, "agent");
    press_keys(&mut editor, &[KeyCode::Enter]);
    assert!(listed(&editor).is_empty());
    for name in ["spare", "last", "kept"] {
        choose_fallback(&mut editor, name);
    }
    assert_eq!(listed(&editor), ["spare", "last", "kept"]);
    let list = editor.fallback_editor.as_ref().unwrap();
    let offered = editor.fallback_candidates(list);
    assert!(
        ["agent", "spare", "last", "kept"]
            .iter()
            .all(|name| !offered.iter().any(|offer| offer == name)),
        "self and listed profiles are not offered: {offered:?}"
    );
    assert_eq!(editor.fields[index].input.text, "[]", "not applied yet");

    press_keys(&mut editor, &[KeyCode::Char('u')]);
    editor.key(KeyEvent::new(KeyCode::Up, KeyModifiers::SHIFT));
    assert_eq!(listed(&editor), ["kept", "spare", "last"]);
    press_keys(&mut editor, &[KeyCode::Char('u'), KeyCode::Char('d')]);
    editor.key(KeyEvent::new(KeyCode::Down, KeyModifiers::SHIFT));
    assert_eq!(listed(&editor), ["spare", "last", "kept"]);
    press_keys(
        &mut editor,
        &[KeyCode::Char('d'), KeyCode::Up, KeyCode::Delete],
    );
    assert_eq!(listed(&editor), ["spare", "kept"]);
    press_keys(&mut editor, &[KeyCode::Char('x')]);
    assert_eq!(listed(&editor), ["spare"]);
    choose_fallback(&mut editor, "last");
    press_keys(&mut editor, &[KeyCode::Backspace]);
    choose_fallback(&mut editor, "last");
    press_keys(&mut editor, &[KeyCode::Enter]);

    assert!(editor.fallback_editor.is_none());
    assert_eq!(editor.selected, index);
    assert_eq!(editor.fields[index].input.text, r#"["spare","last"]"#);
    assert_eq!(editor.status, "Unsaved changes");
    let saved = editor.source().unwrap();
    assert_eq!(
        Config::from_toml(&saved).unwrap().profiles["agent"].fallback,
        ["spare", "last"]
    );
    assert!(
        saved.contains("fallback = [\"spare\", \"last\"]\n"),
        "{saved}"
    );
    assert!(saved.contains(UNTOUCHED_LIST), "{saved}");
    assert!(saved.contains("# The spare login.\n[profiles.spare]"));
    assert!(saved.contains("# Copy to your project"));
}

#[test]
fn fallback_editor_cancel_and_unchanged_apply_leave_the_draft_clean() {
    let (mut editor, index) = fallback_editor(&fallback_source(), "kept");
    let before = editor.inputs();
    press_keys(&mut editor, &[KeyCode::Enter]);
    choose_fallback(&mut editor, "spare");
    press_keys(&mut editor, &[KeyCode::Char('a'), KeyCode::Esc]);
    assert_eq!(listed(&editor), ["last", "spare"], "Esc leaves the chooser");
    press_keys(&mut editor, &[KeyCode::Esc]);
    assert!(editor.fallback_editor.is_none());
    assert!(editor.visible);
    assert_eq!(editor.inputs(), before);

    press_keys(&mut editor, &[KeyCode::Enter, KeyCode::Enter]);
    assert!(!editor.is_dirty());
    assert_eq!(editor.selected, index);
    assert_eq!(editor.source().unwrap(), fallback_source());
}

#[test]
fn fallback_edits_keep_each_entrys_comments_in_a_multiline_list() {
    let source = fallback_source().replace(
        UNTOUCHED_LIST,
        "fallback = [ # cheapest first\n    \"last\", # try this\n    # then the paid one\n    \"spare\",\n]\n",
    );
    for (keys, expected) in [
        (
            &[KeyCode::Char('d')][..],
            "fallback = [ # cheapest first\n    # then the paid one\n    \"spare\",\n    \"last\", # try this\n]\n",
        ),
        (
            &[KeyCode::Delete],
            "fallback = [ # cheapest first\n    # then the paid one\n    \"spare\",\n]\n",
        ),
        (
            &[KeyCode::Delete, KeyCode::Delete],
            "fallback = [ # cheapest first\n]\n",
        ),
    ] {
        let (mut editor, _) = fallback_editor(&source, "kept");
        press_keys(&mut editor, &[KeyCode::Enter]);
        press_keys(&mut editor, keys);
        press_keys(&mut editor, &[KeyCode::Enter]);
        let saved = editor.source().unwrap();
        assert!(saved.contains(expected), "{keys:?}: {saved}");
    }
}

#[test]
fn fallback_edits_keep_comments_written_before_a_leading_comma() {
    let source = fallback_source().replace(
        UNTOUCHED_LIST,
        "fallback = [\n    \"last\"   # primary\n    # the paid one\n  , \"spare\"   # secondary\n]\n",
    );
    let (mut editor, _) = fallback_editor(&source, "kept");
    press_keys(&mut editor, &[KeyCode::Enter]);
    choose_fallback(&mut editor, "agent");
    press_keys(
        &mut editor,
        &[KeyCode::Char('u'), KeyCode::Char('u'), KeyCode::Enter],
    );
    let saved = editor.source().unwrap();
    let expected = "fallback = [\n    \"agent\",\n    \"last\",   # primary\n    # the paid one\n    \"spare\",   # secondary\n]\n";
    assert!(saved.contains(expected), "{saved}");
}

#[test]
fn a_fallback_field_is_changed_only_through_its_list() {
    let (mut editor, index) = fallback_editor(&fallback_source(), "kept");
    let before = editor.inputs();
    press_keys(
        &mut editor,
        &[
            KeyCode::Char('x'),
            KeyCode::Backspace,
            KeyCode::Delete,
            KeyCode::Home,
            KeyCode::Left,
        ],
    );
    editor.paste("[\"spare\"]");
    assert_eq!(editor.inputs(), before);
    assert_eq!(editor.status, "Enter edits the fallback list.");
    assert_eq!(editor.selected, index);
    press_keys(&mut editor, &[KeyCode::Up]);
    assert_ne!(editor.selected, index, "navigation still leaves the field");
}

#[test]
fn invalid_fallbacks_are_reported_at_the_field_and_block_saving() {
    for (text, problem) in [
        (r#"["agent"]"#, "names its own profile"),
        (r#"["gone"]"#, "\"gone\" is not a profile"),
        (r#"["spare","spare"]"#, "is already listed"),
    ] {
        let (mut editor, index) = fallback_editor(&fallback_source(), "agent");
        set_field(&mut editor, ["profiles", "agent", "fallback"], text);
        assert!(editor.source().is_none(), "{text}");
        assert_eq!(editor.selected, index);
        let error = editor.fields[index].error.as_deref().unwrap();
        assert!(error.contains(problem), "{error}");
        press_keys(&mut editor, &[KeyCode::Enter]);
        let (_, shown) = render_config(&editor, 100, 30);
        assert!(shown.contains("ERROR: profiles."), "{shown}");
    }
}

#[test]
fn fallback_cycles_and_deleted_profiles_are_repaired_in_the_list() {
    let (mut editor, index) = fallback_editor(&fallback_source(), "last");
    press_keys(&mut editor, &[KeyCode::Enter]);
    choose_fallback(&mut editor, "kept");
    press_keys(&mut editor, &[KeyCode::Enter]);
    assert!(editor.source().is_none());
    let cycle = editor.fields[editor.selected].error.clone().unwrap();
    assert!(cycle.contains("fallback cycle"), "{cycle}");
    assert!(editor.fields[editor.selected].is_fallback_list());
    editor.selected = index;
    press_keys(
        &mut editor,
        &[KeyCode::Enter, KeyCode::Delete, KeyCode::Enter],
    );
    assert!(editor.source().is_some());

    editor.selected = field_index(&editor, ["profiles", "last", "effort"]);
    editor.key(KeyEvent::new(KeyCode::Char('d'), KeyModifiers::CONTROL));
    assert!(editor.source().is_none());
    let unknown = editor.fields[editor.selected].error.clone().unwrap();
    assert!(unknown.contains("\"last\" is not a profile"), "{unknown}");
    press_keys(
        &mut editor,
        &[KeyCode::Enter, KeyCode::Delete, KeyCode::Enter],
    );
    let saved = editor.source().unwrap();
    assert!(
        Config::from_toml(&saved).unwrap().profiles["kept"]
            .fallback
            .is_empty()
    );
}

#[test]
fn a_same_provider_fallback_warns_in_the_list_without_blocking() {
    let (mut editor, _) = fallback_editor(&fallback_source(), "kept");
    press_keys(&mut editor, &[KeyCode::Enter]);
    let (_, shown) = render_config(&editor, 100, 30);
    assert!(!shown.contains("Warning:"), "{shown}");
    choose_fallback(&mut editor, "spare");
    let (_, shown) = render_config(&editor, 100, 30);
    assert!(shown.contains("Warning: profiles."), "{shown}");
    press_keys(&mut editor, &[KeyCode::Enter]);
    assert!(editor.source().is_some());
    assert_eq!(editor.draft_warnings().len(), 1);
}

#[test]
fn fallback_overlay_captures_delete_and_structural_keys() {
    let (mut editor, index) = fallback_editor(&fallback_source(), "kept");
    editor.status = "before".into();
    let before = editor.inputs();
    let control = |code| KeyEvent::new(code, KeyModifiers::CONTROL);
    press_keys(&mut editor, &[KeyCode::Enter]);
    for chooser in [false, true] {
        if chooser {
            press_keys(&mut editor, &[KeyCode::Char('a')]);
        }
        for code in ['d', 'o', 'u', 'x'] {
            editor.key(control(KeyCode::Char(code)));
        }
        editor.key(control(KeyCode::Enter));
        press_keys(&mut editor, &[KeyCode::F(2), KeyCode::PageDown]);
        editor.paste("pasted");
        assert_eq!(listed(&editor), ["last"]);
        assert!(editor.adding.is_none() && editor.pager_detail.is_none());
        assert_eq!(editor.inputs(), before);
    }
    press_keys(&mut editor, &[KeyCode::Esc]);
    editor.key(control(KeyCode::Char('n')));
    assert!(editor.fallback_editor.as_ref().unwrap().adding.is_some());
    press_keys(&mut editor, &[KeyCode::Esc, KeyCode::Esc]);
    assert!(editor.fallback_editor.is_none());
    assert_eq!(editor.selected, index);
    assert_eq!(editor.inputs(), before);

    press_keys(&mut editor, &[KeyCode::Enter]);
    editor.pending = true;
    press_keys(&mut editor, &[KeyCode::Esc]);
    assert!(editor.fallback_editor.is_none());
    assert!(editor.visible && editor.preserve_on_reply);
    assert_eq!(editor.inputs(), before);
}

#[test]
fn fallback_overlay_keeps_the_application_shortcuts_out() {
    let mut app = App::test_app();
    let (mut editor, _) = fallback_editor(&fallback_source(), "kept");
    press_keys(&mut editor, &[KeyCode::Enter]);
    app.config_editor = Some(editor);
    for code in ['p', 'r', 's', 'd'] {
        app.key(KeyEvent::new(KeyCode::Char(code), KeyModifiers::CONTROL));
    }
    let editor = app.config_editor.as_ref().unwrap();
    assert!(!editor.pending && app.picker.is_none());
    assert_eq!(listed(editor), ["last"]);
    app.key(KeyEvent::new(KeyCode::Char('?'), KeyModifiers::NONE));
    assert!(app.help.is_some());
}

#[test]
fn fallback_field_shows_ordered_names_or_an_empty_state_and_its_key() {
    for (profile, value) in [("kept", "[ last ]"), ("agent", "[ (none) ]")] {
        let (editor, _) = fallback_editor(&fallback_source(), profile);
        for (width, height) in [(80, 24), (39, 12), (40, 9)] {
            let (_, row, rows) = cursor_row(&editor, width, height);
            assert!(row.contains(value), "{width}x{height}: {rows:#?}");
            assert!(has(&rows, "Enter edit"), "{width}x{height}: {rows:#?}");
            assert!(!has(&rows, "Ctrl+O"), "{width}x{height}: {rows:#?}");
        }
    }
}

#[test]
fn fallback_overlay_renders_at_every_boundary_size() {
    let long = "a-very-long-profile-name-that-does-not-fit-a-narrow-box";
    let source = format!(
        "{}\n[profiles.{long}]\nprovider = \"codex\"\neffort = \"high\"\n\n[profiles.unlisted]\nprovider = \"codex\"\neffort = \"high\"\n",
        fallback_source()
    );
    let (mut editor, _) = fallback_editor(&source, "agent");
    press_keys(&mut editor, &[KeyCode::Enter]);
    for size in SWEEP {
        let rows = shown_rows(&editor, size, "empty list");
        assert!(has(&rows, "No fallbacks"), "{size:?}: {rows:#?}");
    }
    for name in ["spare", "last", "kept", long] {
        choose_fallback(&mut editor, name);
    }
    for (chooser, hints) in [
        (
            false,
            [
                "a add",
                "x/Del remove",
                "u/d move",
                "Enter apply",
                "Esc cancel",
            ]
            .as_slice(),
        ),
        (true, &["choose", "Enter add", "Esc cancel"]),
    ] {
        if chooser {
            press_keys(&mut editor, &[KeyCode::Char('a')]);
        }
        for size in SWEEP.into_iter().chain([(80, 24)]) {
            let (mut terminal, _) = render_config(&editor, size.0, size.1);
            assert_eq!(
                terminal.get_cursor_position().unwrap(),
                Default::default(),
                "no cursor behind the overlay at {size:?}"
            );
            let rows = shown_rows(&editor, size, "fallback overlay");
            assert_whole_hints(&rows, &format!("fallback {chooser} {size:?}"));
            assert!(has(&rows, "> "), "selection hidden {size:?}: {rows:#?}");
            assert!(has(&rows, "? help") || size.0 >= 39, "{rows:#?}");
            if size.0 >= 39 {
                for hint in hints {
                    assert!(has(&rows, hint), "{hint} {size:?}: {rows:#?}");
                }
            }
            let mut terminal = Terminal::new(TestBackend::new(size.0, size.1)).unwrap();
            let theme = Theme::new(false, true);
            terminal
                .draw(|frame| {
                    editor.draw_with_theme_for_project(
                        frame,
                        &theme,
                        None,
                        Some("/project".as_ref()),
                    )
                })
                .unwrap();
            let ascii = screen_rows(&terminal, size.0);
            assert!(ascii.iter().all(|row| row.is_ascii()), "{ascii:#?}");
            assert_whole_hints(&ascii, &format!("ascii fallback {chooser} {size:?}"));
        }
    }
    let rows = shown_rows(&editor, (80, 24), "chooser");
    assert!(has(&rows, "Add to agent"), "{rows:#?}");
    press_keys(&mut editor, &[KeyCode::Esc]);
    let rows = shown_rows(&editor, (80, 24), "list");
    assert!(has(&rows, "Fallbacks of agent"), "{rows:#?}");
    assert!(has(&rows, "  1. spare"), "{rows:#?}");
    assert!(has(&rows, &format!("> 4. {long}")), "{rows:#?}");
    let rows = shown_rows(&editor, (12, 5), "tiny list");
    assert!(has(&rows, "> 4."), "{rows:#?}");
    press_keys(&mut editor, &[KeyCode::Down]);
    let rows = shown_rows(&editor, (12, 5), "tiny list top");
    assert!(has(&rows, "> 1. spare"), "{rows:#?}");
}

#[test]
fn a_binary_beside_a_command_is_said_to_be_unused_while_it_is_typed() {
    let source = include_str!("../../../../examples/antislop.toml");
    let mut editor = ConfigEditor::new(source, "antislop.toml".into()).unwrap();
    assert!(editor.draft_warnings().is_empty());
    set_field(&mut editor, ["providers", "agy", "command"], "[\"agy\"]");
    let warnings = editor.draft_warnings();
    let [warning] = &warnings[..] else {
        panic!("{warnings:?}");
    };
    assert!(warning.message.contains("is not used"), "{warning:?}");
    set_field(&mut editor, ["providers", "agy", "binary"], "");
    assert!(editor.draft_warnings().is_empty());
}
