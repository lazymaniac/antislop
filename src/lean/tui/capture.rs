//! Opt-in, test-only capture adapter for the real TUI renderer.
//!
//! Run with `ANTISLOP_CAPTURE_DIR=/absolute/new/run ./cargo.sh test --lib \
//! lean::tui::capture::export_catalog -- --exact --ignored --test-threads=1`.
//! The directory must be new; the final-renders.json object contains every
//! TestBackend cell, and manifest.json maps the captured families to section 2.

use super::input_owner::InputOwner;
use super::*;
use crate::lean::native::Doing;
use ratatui::{Terminal, backend::TestBackend, style::Color};
use serde_json::{Value, json};
use std::{
    io::{BufWriter, Write},
    path::Path,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Geometry {
    id: &'static str,
    width: u16,
    height: u16,
}

const GEOMETRIES: &[Geometry] = &[
    Geometry {
        id: "minimum-12x5",
        width: 12,
        height: 5,
    },
    Geometry {
        id: "compact-40x12",
        width: 40,
        height: 12,
    },
    Geometry {
        id: "standard-80x24",
        width: 80,
        height: 24,
    },
    Geometry {
        id: "wide-100x30",
        width: 120,
        height: 30,
    },
    Geometry {
        id: "large-120x40",
        width: 120,
        height: 40,
    },
    Geometry {
        id: "large-160x50",
        width: 160,
        height: 50,
    },
    Geometry {
        id: "inspector-below-width",
        width: 119,
        height: 16,
    },
    Geometry {
        id: "inspector-at-width",
        width: 120,
        height: 16,
    },
    Geometry {
        id: "inspector-above-width",
        width: 121,
        height: 16,
    },
    Geometry {
        id: "inspector-below-height",
        width: 120,
        height: 15,
    },
    Geometry {
        id: "inspector-above-height",
        width: 120,
        height: 17,
    },
    Geometry {
        id: "list-below-width",
        width: 119,
        height: 30,
    },
    Geometry {
        id: "list-at-width",
        width: 120,
        height: 30,
    },
    Geometry {
        id: "list-above-width",
        width: 121,
        height: 30,
    },
    Geometry {
        id: "list-below-height",
        width: 120,
        height: 29,
    },
    Geometry {
        id: "list-above-height",
        width: 120,
        height: 31,
    },
    Geometry {
        id: "split-below-height",
        width: 80,
        height: 29,
    },
    Geometry {
        id: "split-at-height",
        width: 80,
        height: 30,
    },
    Geometry {
        id: "split-above-height",
        width: 80,
        height: 31,
    },
    Geometry {
        id: "diff-below-width",
        width: 95,
        height: 30,
    },
    Geometry {
        id: "diff-at-width",
        width: 96,
        height: 30,
    },
    Geometry {
        id: "diff-above-width",
        width: 97,
        height: 30,
    },
    Geometry {
        id: "below-minimal-11x4",
        width: 11,
        height: 4,
    },
];

const BASE_GEOMETRY_COUNT: usize = 6;

#[derive(Clone, Copy)]
struct Fixture {
    id: &'static str,
    view: &'static str,
    state: &'static str,
}

const SECTION_2_CATALOG: &[(&str, &[&str])] = &[
    (
        "01 graph D1/D2",
        &[
            "graph-ordinary",
            "graph-empty",
            "graph-compact",
            "graph-waiting",
            "graph-error",
            "office-empty",
            "office-idle",
            "office-initial",
            "office-single",
            "office-sparse",
            "office-team",
            "office-review",
            "office-waiting",
            "office-blocked",
            "office-intervention",
            "office-failed",
            "office-completed",
            "office-complex",
            "office-crowded",
            "office-selected",
            "office-focus",
            "office-navigated",
            "office-expanded",
            "office-menu",
            "office-transition",
            "office-resize",
            "office-octant",
            "office-ascii",
            "office-no-color",
            "office-below-minimal",
        ],
    ),
    (
        "02 Workbench agent and session shell",
        &[
            "workbench-summary",
            "summary-compact",
            "workbench-agent",
            "native-pty",
            "native-pty-error",
            "native-pty-empty-history",
            "shell-session-empty",
            "session-completion",
        ],
    ),
    (
        "03 Workbench Summary tab",
        &[
            "workbench-summary",
            "summary-compact",
            "session-completion",
            "summary-empty",
            "summary-waiting",
            "recovery-summary",
            "recovery-integrated",
        ],
    ),
    (
        "04 Workbench Conversation tab",
        &[
            "workbench-tab-conversation",
            "conversation-compact",
            "conversation-no-history",
            "conversation-attachment-waiting",
            "conversation-attachment-error",
        ],
    ),
    (
        "05 Workbench Checks tab",
        &[
            "workbench-tab-checks",
            "checks-compact",
            "checks-empty",
            "checks-waiting",
            "checks-error",
        ],
    ),
    (
        "06 Workbench Diff tab",
        &[
            "workbench-tab-diff",
            "diff-compact",
            "diff-empty",
            "diff-waiting",
            "diff-error",
            "diff-no-history",
        ],
    ),
    (
        "07 Plan and plan history",
        &[
            "plan-view",
            "plan-view-held",
            "plan-history-ordinary",
            "plan-history-loading",
            "plan-history-empty",
            "plan-history-error",
        ],
    ),
    (
        "08 Configuration",
        &[
            "config-error",
            "config-ordinary",
            "config-empty",
            "config-waiting",
            "config-compact",
            "config-model-picker",
            "config-discovery-error",
        ],
    ),
    (
        "09 Decision queue",
        &[
            "decision-queue-head",
            "decision-queue-no-options",
            "decision-queue-failure",
            "decision-queue-12x5",
        ],
    ),
    (
        "10 Message composer",
        &[
            "workbench-chat-empty",
            "send-empty",
            "send-pending",
            "send-error",
            "composer-attachment",
            "composer-broadcast",
            "composer-steer",
            "composer-interrupt",
        ],
    ),
    (
        "11 Comment, rejection, and recovery editors",
        &[
            "comment-editor",
            "comment-editor-empty",
            "reject-reason-editor",
            "recovery-guidance-editor",
        ],
    ),
    (
        "12 Question and scope confirmation",
        &["interview-question", "interview-scope", "interview-error"],
    ),
    ("13 CLI consent", &["cli-approval"]),
    (
        "14 Stopped task actions and recovery",
        &["unblock", "unblock-manual-fix", "unblock-error"],
    ),
    (
        "15 Flow editor",
        &[
            "flow-editor",
            "flow-editor-empty",
            "flow-editor-waiting",
            "flow-editor-error",
        ],
    ),
    (
        "16 Palette and existing picker variants",
        &[
            "palette",
            "palette-empty",
            "new-session",
            "palette-projects",
            "palette-sessions",
            "session-list-loading",
            "session-list-error",
            "session-delete-pending",
            "session-delete-error",
            "palette-agents",
            "palette-recipients",
            "palette-history",
            "rigor-small-change",
            "rigor-feature",
            "rigor-refactoring",
            "rigor-security",
            "rigor-code-review",
            "rigor-no-quality-gates",
            "rigor-research",
            "rigor-document",
        ],
    ),
    ("17 Graph filters", &["graph-filters"]),
    ("18 Contextual help", &["help"]),
    ("19 Delete confirmation", &["delete-confirmation"]),
    (
        "20 New session",
        &["new-session-empty", "new-session-composer"],
    ),
    (
        "21 Attention badge and actionable list",
        &[
            "attention-badge-decision",
            "attention-list-mixed",
            "attention-list-empty",
            "attention-list-error",
            "attention-list-compact",
            "attention-stopped-workbench",
            "attention-badge-unavailable",
            "attention-badge-stale",
            "attention-list-unavailable",
            "attention-list-stale",
        ],
    ),
];

const FIXTURES: &[Fixture] = &[
    Fixture {
        id: "session-list-loading",
        view: "picker-sessions",
        state: "waiting",
    },
    Fixture {
        id: "session-list-error",
        view: "picker-sessions",
        state: "error",
    },
    Fixture {
        id: "session-delete-pending",
        view: "picker-sessions",
        state: "waiting",
    },
    Fixture {
        id: "session-delete-error",
        view: "picker-sessions",
        state: "error",
    },
    Fixture {
        id: "plan-history-ordinary",
        view: "plan-history",
        state: "ordinary",
    },
    Fixture {
        id: "unblock-error",
        view: "unblock",
        state: "error",
    },
    Fixture {
        id: "summary-compact",
        view: "workbench-summary",
        state: "compact",
    },
    Fixture {
        id: "conversation-compact",
        view: "workbench-conversation",
        state: "compact",
    },
    Fixture {
        id: "checks-compact",
        view: "workbench-checks",
        state: "compact",
    },
    Fixture {
        id: "diff-compact",
        view: "workbench-diff",
        state: "compact",
    },
    Fixture {
        id: "config-compact",
        view: "configuration",
        state: "compact",
    },
    Fixture {
        id: "graph-waiting",
        view: "graph",
        state: "waiting",
    },
    Fixture {
        id: "graph-error",
        view: "graph",
        state: "error",
    },
    Fixture {
        id: "session-completion",
        view: "workbench-summary",
        state: "ordinary",
    },
    Fixture {
        id: "new-session-empty",
        view: "new-session",
        state: "empty",
    },
    Fixture {
        id: "shell-session-empty",
        view: "workbench",
        state: "empty",
    },
    Fixture {
        id: "interview-error",
        view: "questions-scope",
        state: "error",
    },
    Fixture {
        id: "decision-queue-failure",
        view: "decision-queue-head",
        state: "error",
    },
    Fixture {
        id: "flow-editor-empty",
        view: "flow-editor",
        state: "empty",
    },
    Fixture {
        id: "summary-empty",
        view: "workbench-summary",
        state: "empty",
    },
    Fixture {
        id: "summary-waiting",
        view: "workbench-summary",
        state: "waiting",
    },
    Fixture {
        id: "conversation-no-history",
        view: "workbench-conversation",
        state: "no_history",
    },
    Fixture {
        id: "conversation-attachment-waiting",
        view: "workbench-conversation",
        state: "waiting",
    },
    Fixture {
        id: "conversation-attachment-error",
        view: "workbench-conversation",
        state: "error",
    },
    Fixture {
        id: "checks-empty",
        view: "workbench-checks",
        state: "empty",
    },
    Fixture {
        id: "checks-waiting",
        view: "workbench-checks",
        state: "waiting",
    },
    Fixture {
        id: "checks-error",
        view: "workbench-checks",
        state: "error",
    },
    Fixture {
        id: "diff-empty",
        view: "workbench-diff",
        state: "empty",
    },
    Fixture {
        id: "diff-waiting",
        view: "workbench-diff",
        state: "waiting",
    },
    Fixture {
        id: "diff-error",
        view: "workbench-diff",
        state: "error",
    },
    Fixture {
        id: "diff-no-history",
        view: "workbench-diff",
        state: "no_history",
    },
    Fixture {
        id: "config-ordinary",
        view: "configuration",
        state: "ordinary",
    },
    Fixture {
        id: "config-empty",
        view: "configuration",
        state: "empty",
    },
    Fixture {
        id: "config-waiting",
        view: "configuration",
        state: "waiting",
    },
    Fixture {
        id: "decision-queue-no-options",
        view: "decision-queue-head",
        state: "empty",
    },
    Fixture {
        id: "comment-editor-empty",
        view: "comment-editor",
        state: "empty",
    },
    Fixture {
        id: "flow-editor-waiting",
        view: "flow-editor",
        state: "waiting",
    },
    Fixture {
        id: "flow-editor-error",
        view: "flow-editor",
        state: "error",
    },
    Fixture {
        id: "palette-empty",
        view: "picker-projects",
        state: "empty",
    },
    Fixture {
        id: "graph-ordinary",
        view: "graph",
        state: "ordinary",
    },
    Fixture {
        id: "graph-empty",
        view: "graph",
        state: "empty",
    },
    Fixture {
        id: "graph-compact",
        view: "graph",
        state: "compact",
    },
    // Office fixtures share the graph view; the office look is selected by
    // `office_view`, a pinned scene tick and an explicit pixel mode, not by
    // the host environment. States reuse the catalog's six data states:
    // blocked maps to waiting (a decision owed), failed to error.
    Fixture {
        id: "office-empty",
        view: "graph",
        state: "empty",
    },
    Fixture {
        id: "office-idle",
        view: "graph",
        state: "ordinary",
    },
    Fixture {
        id: "office-initial",
        view: "graph",
        state: "ordinary",
    },
    Fixture {
        id: "office-single",
        view: "graph",
        state: "ordinary",
    },
    Fixture {
        id: "office-sparse",
        view: "graph",
        state: "ordinary",
    },
    Fixture {
        id: "office-team",
        view: "graph",
        state: "ordinary",
    },
    Fixture {
        id: "office-review",
        view: "graph",
        state: "ordinary",
    },
    Fixture {
        id: "office-waiting",
        view: "graph",
        state: "waiting",
    },
    Fixture {
        id: "office-blocked",
        view: "graph",
        state: "waiting",
    },
    Fixture {
        id: "office-intervention",
        view: "graph",
        state: "waiting",
    },
    Fixture {
        id: "office-failed",
        view: "graph",
        state: "error",
    },
    Fixture {
        id: "office-completed",
        view: "graph",
        state: "ordinary",
    },
    Fixture {
        id: "office-complex",
        view: "graph",
        state: "ordinary",
    },
    Fixture {
        id: "office-crowded",
        view: "graph",
        state: "ordinary",
    },
    Fixture {
        id: "office-selected",
        view: "graph",
        state: "ordinary",
    },
    Fixture {
        id: "office-focus",
        view: "graph",
        state: "ordinary",
    },
    Fixture {
        id: "office-expanded",
        view: "graph",
        state: "ordinary",
    },
    Fixture {
        id: "office-menu",
        view: "graph",
        state: "ordinary",
    },
    Fixture {
        id: "office-navigated",
        view: "graph",
        state: "ordinary",
    },
    Fixture {
        id: "office-transition",
        view: "graph",
        state: "ordinary",
    },
    Fixture {
        id: "office-resize",
        view: "graph",
        state: "ordinary",
    },
    Fixture {
        id: "office-octant",
        view: "graph",
        state: "ordinary",
    },
    Fixture {
        id: "office-ascii",
        view: "graph",
        state: "ordinary",
    },
    Fixture {
        id: "office-no-color",
        view: "graph",
        state: "ordinary",
    },
    Fixture {
        id: "office-below-minimal",
        view: "graph",
        state: "ordinary",
    },
    Fixture {
        id: "workbench-summary",
        view: "workbench-summary",
        state: "ordinary",
    },
    Fixture {
        id: "workbench-agent",
        view: "workbench-agent",
        state: "ordinary",
    },
    Fixture {
        id: "workbench-chat-empty",
        view: "workbench-chat",
        state: "empty",
    },
    Fixture {
        id: "decision-queue-head",
        view: "decision-queue-head",
        state: "waiting",
    },
    Fixture {
        id: "decision-queue-12x5",
        view: "decision-queue-head",
        state: "waiting",
    },
    Fixture {
        id: "interview-question",
        view: "questions-scope",
        state: "waiting",
    },
    Fixture {
        id: "interview-scope",
        view: "questions-scope",
        state: "ordinary",
    },
    Fixture {
        id: "cli-approval",
        view: "cli-consent",
        state: "waiting",
    },
    Fixture {
        id: "flow-editor",
        view: "flow-editor",
        state: "ordinary",
    },
    Fixture {
        id: "graph-filters",
        view: "filters",
        state: "ordinary",
    },
    Fixture {
        id: "delete-confirmation",
        view: "delete-confirmation",
        state: "waiting",
    },
    Fixture {
        id: "new-session",
        view: "picker-sessions",
        state: "empty",
    },
    Fixture {
        id: "native-pty",
        view: "session-native-pty",
        state: "ordinary",
    },
    Fixture {
        id: "native-pty-empty-history",
        view: "session-native-pty",
        state: "no_history",
    },
    Fixture {
        id: "native-pty-error",
        view: "session-native-pty",
        state: "error",
    },
    Fixture {
        id: "send-error",
        view: "composer",
        state: "error",
    },
    Fixture {
        id: "send-pending",
        view: "composer",
        state: "waiting",
    },
    Fixture {
        id: "send-empty",
        view: "composer",
        state: "empty",
    },
    Fixture {
        id: "config-error",
        view: "configuration",
        state: "error",
    },
    Fixture {
        id: "config-model-picker",
        view: "configuration",
        state: "ordinary",
    },
    Fixture {
        id: "config-discovery-error",
        view: "configuration",
        state: "error",
    },
    Fixture {
        id: "plan-history-loading",
        view: "plan-history",
        state: "waiting",
    },
    Fixture {
        id: "plan-history-empty",
        view: "plan-history",
        state: "empty",
    },
    Fixture {
        id: "plan-history-error",
        view: "plan-history",
        state: "error",
    },
    Fixture {
        id: "help",
        view: "help",
        state: "ordinary",
    },
    Fixture {
        id: "palette",
        view: "palette",
        state: "ordinary",
    },
    Fixture {
        id: "comment-editor",
        view: "comment-editor",
        state: "ordinary",
    },
    Fixture {
        id: "unblock",
        view: "unblock",
        state: "waiting",
    },
    Fixture {
        id: "unblock-manual-fix",
        view: "unblock",
        state: "waiting",
    },
    Fixture {
        id: "recovery-summary",
        view: "workbench-summary",
        state: "error",
    },
    Fixture {
        id: "recovery-integrated",
        view: "workbench-summary",
        state: "ordinary",
    },
    Fixture {
        id: "workbench-tab-conversation",
        view: "workbench-conversation",
        state: "ordinary",
    },
    Fixture {
        id: "workbench-tab-checks",
        view: "workbench-checks",
        state: "ordinary",
    },
    Fixture {
        id: "workbench-tab-diff",
        view: "workbench-diff",
        state: "ordinary",
    },
    Fixture {
        id: "plan-view",
        view: "plan",
        state: "ordinary",
    },
    Fixture {
        id: "plan-view-held",
        view: "plan",
        state: "waiting",
    },
    Fixture {
        id: "new-session-composer",
        view: "new-session",
        state: "ordinary",
    },
    Fixture {
        id: "composer-attachment",
        view: "composer",
        state: "ordinary",
    },
    Fixture {
        id: "composer-broadcast",
        view: "composer",
        state: "ordinary",
    },
    Fixture {
        id: "composer-steer",
        view: "composer",
        state: "ordinary",
    },
    Fixture {
        id: "composer-interrupt",
        view: "composer",
        state: "ordinary",
    },
    Fixture {
        id: "reject-reason-editor",
        view: "comment-editor",
        state: "ordinary",
    },
    Fixture {
        id: "recovery-guidance-editor",
        view: "comment-editor",
        state: "ordinary",
    },
    Fixture {
        id: "palette-projects",
        view: "picker-projects",
        state: "ordinary",
    },
    Fixture {
        id: "palette-sessions",
        view: "picker-sessions",
        state: "ordinary",
    },
    Fixture {
        id: "palette-agents",
        view: "picker-agents",
        state: "ordinary",
    },
    Fixture {
        id: "palette-recipients",
        view: "picker-recipients",
        state: "ordinary",
    },
    Fixture {
        id: "palette-history",
        view: "picker-history",
        state: "ordinary",
    },
    Fixture {
        id: "rigor-small-change",
        view: "rigor-picker",
        state: "ordinary",
    },
    Fixture {
        id: "rigor-feature",
        view: "rigor-picker",
        state: "ordinary",
    },
    Fixture {
        id: "rigor-refactoring",
        view: "rigor-picker",
        state: "ordinary",
    },
    Fixture {
        id: "rigor-security",
        view: "rigor-picker",
        state: "ordinary",
    },
    Fixture {
        id: "rigor-code-review",
        view: "rigor-picker",
        state: "ordinary",
    },
    Fixture {
        id: "rigor-no-quality-gates",
        view: "rigor-picker",
        state: "ordinary",
    },
    Fixture {
        id: "rigor-research",
        view: "rigor-picker",
        state: "ordinary",
    },
    Fixture {
        id: "rigor-document",
        view: "rigor-picker",
        state: "ordinary",
    },
    Fixture {
        id: "attention-badge-decision",
        view: "attention",
        state: "waiting",
    },
    Fixture {
        id: "attention-list-mixed",
        view: "attention",
        state: "ordinary",
    },
    Fixture {
        id: "attention-list-empty",
        view: "attention",
        state: "empty",
    },
    Fixture {
        id: "attention-list-error",
        view: "attention",
        state: "error",
    },
    Fixture {
        id: "attention-list-compact",
        view: "attention",
        state: "compact",
    },
    Fixture {
        id: "attention-stopped-workbench",
        view: "attention-workbench",
        state: "ordinary",
    },
    Fixture {
        id: "attention-badge-unavailable",
        view: "attention",
        state: "error",
    },
    Fixture {
        id: "attention-badge-stale",
        view: "attention",
        state: "error",
    },
    Fixture {
        id: "attention-list-unavailable",
        view: "attention",
        state: "error",
    },
    Fixture {
        id: "attention-list-stale",
        view: "attention",
        state: "error",
    },
];

/// Pinned scene tick for every office fixture: `scene_clock` stays unset in
/// `App::test_app`, so `scene_tick()` returns `tick` exactly.
const OFFICE_TICK: u64 = 42;

fn is_office_fixture(id: &str) -> bool {
    id.starts_with("office-")
}

#[derive(Clone, Copy)]
struct OfficeMode {
    id: &'static str,
    pixels: &'static str,
    ascii: bool,
    no_color: bool,
}

/// Every office capture names its rendering capability explicitly. Quadrant
/// is canonical; octant is a representative higher-resolution sample.
fn office_mode(id: &str) -> OfficeMode {
    match id {
        "office-octant" => OfficeMode {
            id: "octant",
            pixels: "octant",
            ascii: false,
            no_color: false,
        },
        "office-ascii" => OfficeMode {
            id: "ascii",
            pixels: "quadrant",
            ascii: true,
            no_color: false,
        },
        "office-no-color" => OfficeMode {
            id: "no-color",
            pixels: "quadrant",
            ascii: false,
            no_color: true,
        },
        _ => OfficeMode {
            id: "quadrant",
            pixels: "quadrant",
            ascii: false,
            no_color: false,
        },
    }
}

fn office_theme(id: &str) -> Theme {
    let mode = office_mode(id);
    Theme::new(!mode.no_color, mode.ascii).with_office(true)
}

/// Pins the variables behind both `App::draw`'s theme and the pixel choice to
/// this thread; dropping it releases them even when an assertion panics.
struct OfficeEnvironment;

impl OfficeEnvironment {
    fn new(id: &str) -> Self {
        let mode = office_mode(id);
        super::theme::PINNED_VARIABLES.set(vec![
            ("ANTISLOP_PIXELS", Some(mode.pixels)),
            ("ANTISLOP_ASCII", mode.ascii.then_some("1")),
            ("NO_COLOR", mode.no_color.then_some("1")),
            // The locale decides between Unicode and ASCII glyphs.
            ("LC_ALL", Some("C.UTF-8")),
        ]);
        Self
    }
}

impl Drop for OfficeEnvironment {
    fn drop(&mut self) {
        super::theme::PINNED_VARIABLES.take();
    }
}

fn office_task(id: &str, title: &str, kind: &str, deps: &[&str]) -> Value {
    json!({"id": id, "title": title, "goal": title, "kind": kind,
        "depends_on": deps, "change_kind": "code"})
}

fn office_agent(app: &mut App, key: &str, running: bool, activity: &str, provider: &str) {
    app.view.agents.insert(
        key.into(),
        view::Agent {
            running,
            activity: activity.into(),
            turns: 1,
            busy_ms: 14_000,
            provider: provider.into(),
            model: Some("opus".into()),
            ..Default::default()
        },
    );
}

/// Propose the fixture plan through the real View event.
fn office_plan(app: &mut App, tasks: &[Value]) {
    app.view.apply(
        &json!({"seq": 1, "kind": "plan_proposed", "plan_id": "p-office",
            "payload": {"tasks": tasks}}),
    );
}

fn office_reason(app: &mut App, id: &str, reason: &str) {
    if let Some(task) = app.view.tasks.iter_mut().find(|task| task.id == id) {
        task.reason = Some(reason.into());
    }
}

fn office_key(app: &mut App, code: crossterm::event::KeyCode) {
    app.key(crossterm::event::KeyEvent::new(
        code,
        crossterm::event::KeyModifiers::NONE,
    ));
}

/// Draft typed while the chat holds the focus on the graph screen.
const OFFICE_DRAFT: &str = "status?";

fn office_status(app: &mut App, id: &str, status: &str, round: u64) {
    if let Some(task) = app.view.tasks.iter_mut().find(|task| task.id == id) {
        task.status = status.into();
        task.round = round;
    }
}

/// The shared mixed team: one approved, one working, one failed, one queued.
fn apply_office_team(app: &mut App) {
    office_plan(
        app,
        &[
            office_task("map", "Map the module", "research", &[]),
            office_task("office", "Draw the office", "implementation", &["map"]),
            office_task("checks", "Test the kitchen", "testing", &["map"]),
            office_task(
                "docs",
                "Describe the look",
                "writing",
                &["office", "checks"],
            ),
        ],
    );
    app.view.plan = Some("p-office".into());
    office_status(app, "map", "approved", 1);
    office_status(app, "office", "working", 2);
    office_status(app, "checks", "failed", 1);
    office_status(app, "docs", "queued", 0);
    office_agent(app, ORCHESTRATOR, true, "starting turn", "claude");
    office_agent(app, crate::lean::PLANNER, false, "plan accepted", "claude");
    office_agent(app, "worker:office", true, "starting turn", "claude");
    office_agent(
        app,
        "worker:checks",
        false,
        "✗ fixture check failed",
        "claude",
    );
    app.view
        .doing
        .insert("worker:office".into(), Doing::Editing);
}

fn apply_office_single(app: &mut App) {
    office_plan(
        app,
        &[office_task(
            "solo",
            "Solo implementation",
            "implementation",
            &[],
        )],
    );
    office_status(app, "solo", "working", 1);
    office_agent(app, ORCHESTRATOR, true, "starting turn", "claude");
    office_agent(app, "worker:solo", true, "starting turn", "claude");
    app.view.doing.insert("worker:solo".into(), Doing::Editing);
    app.select_node("worker:solo".into());
}

fn apply_office_fixture(app: &mut App, id: &str) {
    app.office_view = true;
    app.tick = OFFICE_TICK;
    app.navigation.screen = Screen::Graph;
    app.set_focus(Focus::Graph);
    app.graph_inspector_visible = true;
    match id {
        "office-empty" => {}
        "office-idle" => {
            app.view.idle = true;
            office_agent(app, ORCHESTRATOR, false, "idle", "claude");
        }
        "office-initial" => {
            office_plan(
                app,
                &[office_task("first", "First task", "implementation", &[])],
            );
            office_status(app, "first", "queued", 0);
            office_agent(app, ORCHESTRATOR, false, "idle", "claude");
        }
        "office-single" | "office-transition" => apply_office_single(app),
        "office-sparse" => {
            office_plan(
                app,
                &[
                    office_task("alpha", "Sparse alpha", "implementation", &[]),
                    office_task("beta", "Sparse beta", "research", &[]),
                ],
            );
            office_status(app, "alpha", "working", 1);
            office_status(app, "beta", "queued", 0);
            office_agent(app, ORCHESTRATOR, false, "plan accepted", "claude");
            office_agent(app, "worker:alpha", true, "starting turn", "claude");
            app.view.doing.insert("worker:alpha".into(), Doing::Reading);
            app.select_node("worker:alpha".into());
        }
        "office-team"
        | "office-resize"
        | "office-octant"
        | "office-ascii"
        | "office-no-color"
        | "office-below-minimal" => {
            apply_office_team(app);
            app.select_node("worker:office".into());
        }
        "office-review" => {
            office_plan(
                app,
                &[
                    office_task("build", "Build the feature", "implementation", &[]),
                    office_task("check", "Review the feature", "testing", &["build"]),
                ],
            );
            office_status(app, "build", "reviewing", 1);
            office_agent(app, ORCHESTRATOR, false, "plan accepted", "claude");
            office_agent(app, "worker:build", false, "round handed over", "claude");
            office_agent(app, "reviewer:build", true, "starting turn", "claude");
            app.view
                .doing
                .insert("reviewer:build".into(), Doing::Searching);
            app.select_node("reviewer:build".into());
        }
        "office-waiting" => {
            office_plan(
                app,
                &[
                    office_task("up", "Upstream work", "implementation", &[]),
                    office_task("down", "Downstream work", "implementation", &["up"]),
                ],
            );
            office_status(app, "up", "working", 1);
            office_status(app, "down", "waiting", 0);
            office_reason(app, "down", "Waiting for upstream capture");
            office_agent(app, ORCHESTRATOR, true, "starting turn", "claude");
            office_agent(app, "worker:up", true, "starting turn", "claude");
            app.select_node("worker:down".into());
        }
        "office-blocked" => {
            office_plan(
                app,
                &[office_task("held", "Held task", "implementation", &[])],
            );
            office_status(app, "held", "needs_user", 1);
            office_reason(app, "held", "Needs a decision before continuing");
            office_agent(app, ORCHESTRATOR, false, "plan accepted", "claude");
            office_agent(app, "worker:held", false, "waiting for decision", "claude");
            app.view.approvals.push(view::PendingApproval {
                request: "approval-office-42".into(),
                seq: 42,
                role: "worker:held".into(),
                provider: "claude".into(),
                summary: "Run the fixture check".into(),
                options: vec![
                    ("1".into(), "Allow once".into(), "allow_once".into()),
                    ("2".into(), "Deny".into(), "deny".into()),
                ],
                orchestrator: false,
            });
            app.select_node("worker:held".into());
        }
        "office-intervention" => {
            office_plan(
                app,
                &[office_task(
                    "held",
                    "Awaiting intervention",
                    "implementation",
                    &[],
                )],
            );
            office_status(app, "held", "queued", 1);
            app.view.paused = true;
            office_agent(
                app,
                ORCHESTRATOR,
                false,
                "paused for intervention",
                "claude",
            );
            // A paused live turn is the office's intervention pose; keeping
            // the agent live lets the room render "paused" rather than idle.
            office_agent(
                app,
                "worker:held",
                true,
                "paused for intervention",
                "claude",
            );
            app.select_node("worker:held".into());
        }
        "office-failed" => {
            office_plan(
                app,
                &[office_task("broken", "Broken task", "implementation", &[])],
            );
            office_status(app, "broken", "failed", 1);
            office_reason(app, "broken", "Fixture worker process failed");
            office_agent(app, ORCHESTRATOR, false, "plan accepted", "claude");
            office_agent(
                app,
                "worker:broken",
                false,
                "✗ fixture worker failed",
                "claude",
            );
            app.select_node("worker:broken".into());
        }
        "office-completed" => {
            office_plan(
                app,
                &[
                    office_task("one", "First completed task", "implementation", &[]),
                    office_task("two", "Second completed task", "testing", &["one"]),
                ],
            );
            office_status(app, "one", "approved", 1);
            office_status(app, "two", "approved", 1);
            office_agent(app, ORCHESTRATOR, false, "plan accepted", "claude");
            office_agent(app, "worker:one", false, "done", "claude");
            office_agent(app, "worker:two", false, "done", "claude");
            app.select_node("worker:two".into());
        }
        "office-complex" => {
            office_plan(
                app,
                &[
                    office_task("a", "Foundation", "implementation", &[]),
                    office_task("b", "Left branch", "implementation", &["a"]),
                    office_task("c", "Right branch", "research", &["a"]),
                    office_task("d", "Join branches", "implementation", &["b", "c"]),
                    office_task("e", "Left delivery", "delivery", &["d"]),
                    office_task("f", "Right delivery", "writing", &["d"]),
                    office_task("g", "Final assembly", "implementation", &["e", "f"]),
                ],
            );
            office_status(app, "a", "approved", 1);
            office_status(app, "b", "working", 1);
            office_status(app, "c", "working", 1);
            office_status(app, "d", "queued", 0);
            office_status(app, "e", "queued", 0);
            office_status(app, "f", "queued", 0);
            office_status(app, "g", "queued", 0);
            office_agent(app, ORCHESTRATOR, true, "starting turn", "claude");
            office_agent(app, crate::lean::PLANNER, false, "plan accepted", "claude");
            office_agent(app, "worker:b", true, "starting turn", "claude");
            office_agent(app, "worker:c", true, "starting turn", "claude");
            app.view.doing.insert("worker:b".into(), Doing::Editing);
            app.view.doing.insert("worker:c".into(), Doing::Reading);
            app.select_node("worker:d".into());
        }
        "office-crowded" => {
            let tasks: Vec<Value> = (0..12)
                .map(|index| {
                    let deps: Vec<String> = if index == 0 {
                        Vec::new()
                    } else {
                        vec![format!("crowd-{}", index - 1)]
                    };
                    json!({"id": format!("crowd-{index}"),
                        "title": format!("Crowded task {index}"),
                        "goal": format!("Crowded task {index}"),
                        "kind": if index % 3 == 0 { "implementation" } else if index % 3 == 1 { "testing" } else { "writing" },
                        "depends_on": deps, "change_kind": "code"})
                })
                .collect();
            office_plan(app, &tasks);
            for index in 0..12 {
                let status = match index {
                    0..=3 => "approved",
                    4..=6 => "working",
                    7 => "failed",
                    _ => "queued",
                };
                office_status(app, &format!("crowd-{index}"), status, 1);
                office_agent(
                    app,
                    &format!("worker:crowd-{index}"),
                    (4..=6).contains(&index),
                    if index == 7 {
                        "✗ fixture failure"
                    } else {
                        "starting turn"
                    },
                    "claude",
                );
            }
            office_agent(app, ORCHESTRATOR, true, "starting turn", "claude");
            office_agent(app, crate::lean::PLANNER, false, "plan accepted", "claude");
            app.select_node("worker:crowd-5".into());
        }
        "office-selected" => {
            apply_office_team(app);
            app.select_node("worker:checks".into());
        }
        "office-focus" => {
            apply_office_team(app);
            app.select_node("worker:office".into());
            app.set_focus(Focus::Graph);
            office_key(app, crossterm::event::KeyCode::Char('i'));
            for character in OFFICE_DRAFT.chars() {
                office_key(app, crossterm::event::KeyCode::Char(character));
            }
        }
        "office-expanded" => {
            apply_office_team(app);
            app.select_node("worker:office".into());
            app.graph_expanded = Some("worker:office".into());
            app.details = Some(Details::new("worker:office".into()));
            app.graph_tab = 0;
        }
        "office-menu" => {
            apply_office_team(app);
            app.select_node("worker:office".into());
            app.set_focus(Focus::Graph);
            office_key(app, crossterm::event::KeyCode::Char('m'));
        }
        // The arrow keys are sent between frames, once a draw has laid out
        // the graph they move over.
        "office-navigated" => {
            apply_office_team(app);
            app.select_node("worker:office".into());
        }
        _ => unreachable!("unregistered office fixture {id}"),
    }
}

/// Advance the transition fixture through real View task events. The agent
/// rows change with the same round handoff so the office pose and the classic
/// fallback describe the same state.
fn apply_office_transition_step(app: &mut App, step: usize) {
    match step {
        1 => {
            app.view
                .apply(&json!({"seq": 2, "kind": "task", "payload": {
                "id": "solo", "task": "solo-round-1", "status": "reviewing", "round": 2}}));
            office_agent(app, ORCHESTRATOR, false, "plan accepted", "claude");
            office_agent(app, "worker:solo", false, "round handed over", "claude");
            office_agent(app, "reviewer:solo", true, "starting turn", "claude");
            app.select_node("reviewer:solo".into());
        }
        2 => {
            app.view
                .apply(&json!({"seq": 3, "kind": "task", "payload": {
                "id": "solo", "task": "solo-round-2", "status": "approved", "round": 2}}));
            office_agent(app, "reviewer:solo", false, "done", "claude");
            office_agent(app, "worker:solo", false, "done", "claude");
            app.select_node("worker:solo".into());
        }
        _ => unreachable!("office transition step {step}"),
    }
}

/// The input that leads from one frame of a sequence fixture to the next.
fn apply_office_step(app: &mut App, id: &str, step: usize) {
    use crossterm::event::KeyCode;
    match (id, step) {
        ("office-transition", _) => apply_office_transition_step(app, step),
        ("office-focus", 1) => office_key(app, KeyCode::Esc),
        ("office-focus", 2) => office_key(app, KeyCode::Char('i')),
        ("office-navigated", 1) => office_key(app, KeyCode::Down),
        ("office-navigated", 2 | 3) => office_key(app, KeyCode::Up),
        ("office-resize", _) => {}
        _ => unreachable!("{id} has no step {step}"),
    }
}

pub(super) fn apply_fixture(app: &mut App, id: &str) {
    match id {
        id if is_office_fixture(id) => apply_office_fixture(app, id),
        "summary-compact" => apply_fixture(app, "workbench-summary"),
        "conversation-compact" => apply_fixture(app, "workbench-tab-conversation"),
        "checks-compact" => apply_fixture(app, "workbench-tab-checks"),
        "diff-compact" => apply_fixture(app, "workbench-tab-diff"),
        "config-compact" => apply_fixture(app, "config-ordinary"),
        "graph-waiting" | "graph-error" => {
            apply_fixture(app, "graph-ordinary");
            app.selected = "worker:t1".into();
            let task = app
                .view
                .tasks
                .iter_mut()
                .find(|task| task.id == "t1")
                .expect("graph task");
            task.status = if id == "graph-waiting" {
                "waiting"
            } else {
                "failed"
            }
            .into();
            task.reason = Some(
                if id == "graph-waiting" {
                    "Waiting for upstream capture"
                } else {
                    "Fixture capture operation failed"
                }
                .into(),
            );
            if let Some(agent) = app.view.agents.get_mut("worker:t1") {
                agent.running = false;
            }
        }
        "session-completion" => {
            apply_fixture(app, "shell-session-empty");
            app.details.as_mut().expect("session details").scroll = usize::MAX;
            app.view.cards.push(TranscriptCard::Completion {
                sent_at: None,
                seq: 42,
                branch: Some("feature/capture".into()),
                summary: "Capture session completed".into(),
                actions: [
                    crate::lean::daemon::SessionActionKind::ContinueWork,
                    crate::lean::daemon::SessionActionKind::CreatePr,
                    crate::lean::daemon::SessionActionKind::MergeWithMain,
                ]
                .into_iter()
                .map(|kind| view::CompletionActionState { kind, result: None })
                .collect(),
                selected: 0,
                latest_result: None,
            });
        }
        "graph-ordinary" | "workbench-summary" => {
            app.view.apply(&json!({"seq":1,"kind":"plan_proposed","payload":{"plan":"p-fixture","tasks":[
                {"id":"t1","title":"Prepare implementation","goal":"Implement the requested change","kind":"implementation","change_kind":"code","acceptance_criteria":[{"id":"C1","text":"Behavior is verified"}],"depends_on":[]},
                {"id":"t2","title":"Verify rendering","goal":"Check captured output","kind":"testing","change_kind":"none","acceptance_criteria":[{"id":"C1","text":"Capture is complete"}],"depends_on":["t1"]}
            ]}}));
            app.navigation.screen = Screen::Graph;
            app.set_focus(Focus::Graph);
            app.graph_inspector_visible = true;
            if id == "graph-ordinary" {
                app.view.tasks.insert(
                    0,
                    view::TaskRow {
                        id: "options-t1".into(),
                        title: "Choose implementation approach".into(),
                        kind: "options".into(),
                        status: "approved".into(),
                        ..Default::default()
                    },
                );
                app.view
                    .task_meta
                    .entry("options-t1".into())
                    .or_default()
                    .options_for = Some("t1".into());
                app.view.tasks[1].depends_on.push("options-t1".into());
                app.view.tasks[1].reviewer_summary = Some("Review implementation".into());
                app.view.tasks[1].status = "working".into();
                app.view.tasks[1].round = 2;
                for role in [
                    ORCHESTRATOR,
                    crate::lean::PLANNER,
                    view::PLAN_REVIEWER,
                    "worker:options-t1",
                ] {
                    app.view.agents.insert(
                        role.into(),
                        view::Agent {
                            turns: 1,
                            busy_ms: 14_000,
                            activity: "Completed".into(),
                            ..Default::default()
                        },
                    );
                }
                app.view.agents.insert(
                    "worker:t1".into(),
                    view::Agent {
                        running: true,
                        busy_ms: 82_000,
                        activity: "Checking the implementation".into(),
                        ..Default::default()
                    },
                );
                app.select_node("worker:t1".into());
            }
            if id == "workbench-summary" {
                app.navigation.screen = Screen::Workbench;
                app.navigation.target = WorkbenchTarget::Agent("worker:t1".into());
                let mut details = Details::new("worker:t1".into());
                details.bind(app.active_conversation_key());
                app.details = Some(details);
            }
        }
        "graph-empty" | "graph-compact" => {
            app.navigation.screen = Screen::Graph;
            app.set_focus(Focus::Graph);
        }
        "workbench-agent" => {
            app.view.apply(&json!({"seq":1,"kind":"plan_proposed","payload":{"plan":"p-fixture","tasks":[
                {"id":"t1","title":"Prepare implementation","goal":"Implement the requested change","kind":"implementation","change_kind":"code","acceptance_criteria":[{"id":"C1","text":"Behavior is verified"}],"depends_on":[]}
            ]}}));
            app.navigation.screen = Screen::Workbench;
            app.navigation.target = WorkbenchTarget::Agent("worker:t1".into());
            let mut details = Details::new("worker:t1".into());
            details.bind(app.active_conversation_key());
            app.details = Some(details);
        }
        "new-session-empty" => {
            apply_fixture(app, "new-session-composer");
            let details = app.details.as_mut().expect("new session details");
            details
                .drafts
                .borrow_mut()
                .get_mut(&details.composer_key())
                .expect("session draft")
                .input = InputBuffer::with_text("");
        }
        "shell-session-empty" => {
            app.navigation.screen = Screen::Workbench;
            app.navigation.target = WorkbenchTarget::Session;
            app.navigation
                .update_presentation(|presentation| presentation.tab = WorkbenchTab::Summary);
            let mut details = Details::new("conversation".into());
            details.bind(app.active_conversation_key());
            app.details = Some(details);
        }
        "workbench-chat-empty" | "new-session-composer" => {
            app.navigation.screen = Screen::Workbench;
            app.navigation.focus = NavigationFocus::Composer;
            if id == "new-session-composer" {
                app.navigation.target = WorkbenchTarget::Session;
                let mut details = Details::new("orchestrator".into());
                details.bind(app.active_conversation_key());
                details.editing = true;
                let composer_key = details.composer_key();
                details.drafts.borrow_mut().insert(
                    composer_key,
                    details::Composer {
                        input: InputBuffer::with_text("Describe the goal for this new session"),
                        ..details::Composer::default()
                    },
                );
                app.details = Some(details);
            } else {
                app.input = InputBuffer::with_text("");
            }
        }
        "composer-broadcast" | "composer-steer" | "composer-interrupt" => {
            app.view.apply(&json!({"seq":1,"kind":"plan_proposed","payload":{"plan":"p-fixture","tasks":[
                {"id":"t1","title":"Prepare implementation","goal":"Implement the requested change","kind":"implementation","change_kind":"code","acceptance_criteria":[{"id":"C1","text":"Behavior is verified"}],"depends_on":[]}
            ]}}));
            app.navigation.screen = Screen::Workbench;
            app.navigation.target = WorkbenchTarget::Agent("worker:t1".into());
            app.navigation.focus = NavigationFocus::Composer;
            let mut details = Details::new("worker:t1".into());
            details.bind(app.active_conversation_key());
            details.editing = true;
            let mode = match id {
                "composer-steer" => crate::lean::store::Delivery::Steer,
                "composer-interrupt" => crate::lean::store::Delivery::Interrupt,
                _ => crate::lean::store::Delivery::Queue,
            };
            details.drafts.borrow_mut().insert(
                (app.active_conversation_key(), "worker:t1".into()),
                details::Composer {
                    input: InputBuffer::with_text("Please coordinate with the other agents"),
                    mode,
                    address: (id == "composer-broadcast").then(|| "all".into()),
                    ..details::Composer::default()
                },
            );
            app.details = Some(details);
        }
        "workbench-tab-conversation"
        | "conversation-no-history"
        | "conversation-attachment-waiting"
        | "conversation-attachment-error"
        | "workbench-tab-checks"
        | "checks-empty"
        | "checks-waiting"
        | "checks-error"
        | "workbench-tab-diff"
        | "diff-empty"
        | "diff-waiting"
        | "diff-error"
        | "diff-no-history"
        | "summary-empty"
        | "summary-waiting" => apply_workbench_fixture(app, id),
        "recovery-summary" => {
            app.view.apply(&json!({"seq":1,"kind":"plan_proposed","payload":{"plan":"p-fixture","tasks":[
                {"id":"t4","title":"Integrate reviewed change","goal":"Preserve and integrate the approved output","kind":"implementation","change_kind":"code","acceptance_criteria":[{"id":"C1","text":"Review and integration are resolved"}],"depends_on":[]}
            ]}}));
            if let Some(task) = app.view.tasks.first_mut() {
                task.status = "needs_user".into();
                task.reason = Some("Manual changes overlap with the reviewed worker branch".into());
            }
            app.navigation.screen = Screen::Workbench;
            app.navigation.target = WorkbenchTarget::Agent("worker:t4".into());
            let mut details = Details::new("worker:t4".into());
            details.bind(app.active_conversation_key());
            details.task = Some(
                json!({"id":"t4","title":"Integrate reviewed change","goal":"Preserve and integrate the approved output","status":"needs_user","round":1,"change_kind":"code","reason":"Manual changes overlap with the reviewed worker branch"}),
            );
            app.details = Some(details);
        }
        "recovery-integrated" => {
            app.view.apply(&json!({"seq":1,"kind":"plan_proposed","payload":{"plan":"p-fixture","tasks":[
                {"id":"t4","title":"Integrate reviewed change","goal":"Preserve and integrate the approved output","kind":"implementation","change_kind":"code","acceptance_criteria":[{"id":"C1","text":"Review and integration are resolved"}],"depends_on":[]}
            ]}}));
            if let Some(task) = app.view.tasks.first_mut() {
                task.status = "approved".into();
                task.integration = Some(
                    json!({"outcome":"integrated","source":"task_branch","detail":"Reviewed branch merged into the session"}),
                );
            }
            app.navigation.screen = Screen::Workbench;
            app.navigation.target = WorkbenchTarget::Agent("worker:t4".into());
            let mut details = Details::new("worker:t4".into());
            details.bind(app.active_conversation_key());
            details.task = Some(
                json!({"id":"t4","title":"Integrate reviewed change","goal":"Preserve and integrate the approved output","status":"approved","round":1,"change_kind":"code","integration":{"outcome":"integrated","source":"task_branch","detail":"Reviewed branch merged into the session"}}),
            );
            app.details = Some(details);
        }
        "decision-queue-head" | "interview-question" | "interview-scope" => {
            let question: crate::lean::interview::Question = serde_json::from_value(json!({
                "id":"scope-confirmation","context":"Confirm the work scope.",
                "question":"Should the adapter include every remaining section 2 view?",
                "options":["Include all listed views","Limit to named surfaces"]
            }))
            .expect("fixture question deserializes");
            let mut form = interview::Form::new(42, question);
            if id == "interview-scope" {
                form.visible = false;
                form.set_scope_summary(Some(
                    "TUI capture adapter: all renderer families and six terminal geometries.",
                ));
                app.view.scope_confirmation_summary = Some(
                    "TUI capture adapter: all renderer families and six terminal geometries."
                        .into(),
                );
                app.view.user_decision = true;
            }
            app.interview_forms
                .insert(app.active_conversation_key(), form);
            app.view.workflow_phase = Some("interview".into());
            app.view.interview_question = Some((42, serde_json::from_value(json!({
                "id":"scope-confirmation","context":"Confirm the work scope.","question":"Should the adapter include every remaining section 2 view?","options":["Include all listed views","Limit to named surfaces"]
            })).expect("fixture question deserializes")));
        }
        "cli-approval" => {
            app.view
                .approvals
                .push(crate::lean::tui::view::PendingApproval {
                    request: "approval-fixture-42".into(),
                    seq: 42,
                    role: "worker:t1".into(),
                    provider: "codex".into(),
                    summary: "Run the focused renderer capture check".into(),
                    options: vec![
                        ("1".into(), "Allow once".into(), "allow_once".into()),
                        ("2".into(), "Deny".into(), "deny".into()),
                    ],
                    orchestrator: false,
                });
        }
        // The minimum-viewport sample of the queue: a second decision waits
        // behind the head, so the head line has a position it must keep when
        // the row cuts everything else, and the head's option is ASCII so the
        // painted line can be read back at any width or glyph set.
        "decision-queue-12x5" => {
            apply_fixture(app, "cli-approval");
            app.view
                .approvals
                .push(crate::lean::tui::view::PendingApproval {
                    request: "approval-fixture-43".into(),
                    seq: 43,
                    role: "worker:t1".into(),
                    provider: "codex".into(),
                    summary: "Publish the capture run".into(),
                    options: vec![
                        ("1".into(), "Publish now".into(), "allow_once".into()),
                        ("2".into(), "Deny".into(), "deny".into()),
                    ],
                    orchestrator: false,
                });
        }
        "flow-editor" => {
            app.view.apply(&json!({"seq":1,"kind":"plan_proposed","payload":{"plan":"p-fixture","tasks":[
                {"id":"t1","title":"Prepare implementation","goal":"Implement the requested change","kind":"implementation","change_kind":"code","acceptance_criteria":[{"id":"C1","text":"Behavior is verified"}],"depends_on":[]}
            ]}}));
            app.flow_editor = Some(FlowEditor::edit_task(&app.view, &app.view.tasks[0]));
        }
        "plan-view" => {
            apply_fixture(app, "workbench-summary");
            app.navigation.screen = Screen::Graph;
            app.details = None;
            app.view.session_branch = Some("feature/plan-review".into());
            app.view.plan = Some("p-fixture".into());
            app.view.plan_doc =
                "# Plan\n\nImplement the requested change with verified acceptance criteria."
                    .into();
            app.plan_view = Some(PlanView::new("p-fixture".into()));
        }
        "graph-filters" => app.graph_filters = Some(graph_filters::FilterMenu::default()),
        "plan-view-held" => {
            apply_fixture(app, "plan-view");
            app.hold_returned(vec![InputOwner::Plan]);
        }
        "delete-confirmation" => {
            let mut picker = Picker::new(Kind::Conversations);
            picker.conversations.push(palette::ConversationItem {
                id: "old-session".into(),
                project: app.project.clone(),
                title: "Prior review session".into(),
            });
            picker.confirm_delete = true;
            picker.delete_target = picker.conversations.first().cloned();
            app.picker = Some(picker);
        }
        "session-list-loading"
        | "session-list-error"
        | "session-delete-pending"
        | "session-delete-error" => {
            let target = palette::ConversationItem {
                id: "old-session".into(),
                project: app.project.clone(),
                title: "Prior review session".into(),
            };
            let mut picker = Picker::new(Kind::Conversations);
            picker.conversations.push(target.clone());
            picker.status = Some(
                if id.starts_with("session-delete") {
                    "Deleting session..."
                } else {
                    "Loading sessions..."
                }
                .into(),
            );
            if id.starts_with("session-delete") {
                picker.delete_target = Some(target.clone());
                app.conversation_deletions
                    .insert(app.conversation_key(&target.id));
            }
            app.picker = Some(picker);
            app.conversations_request_id = 7;
            if id == "session-list-error" {
                app.apply_update(Update::Conversations {
                    state_dir: app.client.state_dir().to_string_lossy().into_owned(),
                    request_id: 7,
                    result: Err("RAW list failure".into()),
                });
            } else if id == "session-delete-error" {
                app.apply_update(Update::ConversationDeleted {
                    conversation: app.conversation_key(&target.id),
                    project: target.project,
                    result: Err("RAW delete failure".into()),
                });
            }
        }
        "new-session" => app.picker = Some(Picker::new(Kind::Conversations)),
        "palette-projects" | "palette-sessions" | "palette-agents" | "palette-recipients"
        | "palette-history" => {
            let kind = match id {
                "palette-projects" => Kind::Projects,
                "palette-sessions" => Kind::Conversations,
                "palette-agents" => Kind::Agents,
                "palette-recipients" => Kind::Recipients,
                _ => Kind::History,
            };
            let mut picker = Picker::new(kind);
            picker.projects.push(palette::ProjectItem {
                path: "/workspace/antislop".into(),
                title: "antislop · main".into(),
            });
            picker.conversations.push(palette::ConversationItem {
                id: "session-fixture".into(),
                project: app.project.clone(),
                title: "Session fixture".into(),
            });
            app.history
                .push("Previously reviewed capture adapter".into());
            app.view.apply(&json!({"seq":1,"kind":"plan_proposed","payload":{"plan":"p-fixture","tasks":[
                {"id":"t1","title":"Prepare implementation","goal":"Implement the requested change","kind":"implementation","change_kind":"code","acceptance_criteria":[{"id":"C1","text":"Behavior is verified"}],"depends_on":[]}
            ]}}));
            app.picker = Some(picker);
        }
        "rigor-small-change"
        | "rigor-feature"
        | "rigor-refactoring"
        | "rigor-security"
        | "rigor-code-review"
        | "rigor-no-quality-gates"
        | "rigor-research"
        | "rigor-document" => {
            let team = match id {
                "rigor-small-change" => crate::lean::tasks::Team::SmallChange,
                "rigor-feature" => crate::lean::tasks::Team::Feature,
                "rigor-refactoring" => crate::lean::tasks::Team::Refactoring,
                "rigor-security" => crate::lean::tasks::Team::SecurityFix,
                "rigor-code-review" => crate::lean::tasks::Team::CodeReview,
                "rigor-no-quality-gates" => crate::lean::tasks::Team::NoQualityGates,
                "rigor-research" => crate::lean::tasks::Team::Research,
                _ => crate::lean::tasks::Team::Document,
            };
            app.view.team = Some(team);
            app.view.team_recommended = true;
            app.view.team_reason = "Selected for the deterministic render fixture".into();
            app.picker = Some(Picker::rigor(&app.view));
        }
        "native-pty-empty-history" => {
            apply_fixture(app, "native-pty");
            let details = app.details.as_mut().expect("native details");
            details.selected_round = Some(0);
            details.history_unavailable = true;
        }
        "native-pty" | "native-pty-error" => {
            app.navigation.screen = Screen::Workbench;
            app.navigation.target = WorkbenchTarget::Session;
            app.navigation.focus = NavigationFocus::WorkbenchTerminal;
            app.navigation.update_presentation(|presentation| {
                presentation.split = false;
                presentation.tab = WorkbenchTab::Pty;
            });
            let mut details = Details::new("orchestrator".into());
            details.bind(app.active_conversation_key());
            details.native_areas[0] = Rect::new(25, 2, 50, 10);
            details.editing = false;
            app.details = Some(details);
            app.workbench_sessions
                .push(crate::lean::store::SessionInfo {
                    turn_id: "capture-turn".into(),
                    plan_id: None,
                    role: "orchestrator".into(),
                    provider: "codex".into(),
                    session_id: Some("capture-session".into()),
                    status: "running".into(),
                    error: None,
                    upto_message: 1,
                    started_ms: 0,
                    finished_ms: None,
                    pid: None,
                    profile: None,
                    switched_to: None,
                });
            let cells = vec![
                crate::lean::terminal::Cell {
                    x: 0,
                    y: 0,
                    text: "codex - deterministic capture fixture".into(),
                    width: 38,
                    foreground: Some([210, 220, 230]),
                    background: Some([24, 28, 36]),
                    modifiers: 1,
                },
                crate::lean::terminal::Cell {
                    x: 0,
                    y: 2,
                    text: "Please inspect the captured session state".into(),
                    width: 41,
                    foreground: Some([150, 220, 170]),
                    background: Some([24, 28, 36]),
                    modifiers: 0,
                },
                crate::lean::terminal::Cell {
                    x: 0,
                    y: 4,
                    text: "✓ approval and routing remain deterministic".into(),
                    width: 42,
                    foreground: Some([120, 180, 240]),
                    background: Some([24, 28, 36]),
                    modifiers: 0,
                },
            ];
            let screen = crate::lean::terminal::Screen {
                handle: "capture-terminal".into(),
                revision: 1,
                columns: 50,
                rows: 10,
                cursor: Some((28, 2)),
                cells,
                error: None,
            };
            app.native_views.insert(
                (app.active_conversation_key(), "orchestrator".into()),
                native_view::capture_fixture_view(
                    screen,
                    (id == "native-pty-error")
                        .then(|| "Fixture terminal attachment failed".to_owned()),
                ),
            );
        }
        "send-error" => {
            app.navigation.screen = Screen::Workbench;
            app.navigation.focus = NavigationFocus::Composer;
            app.failed_send = Some("CLI request failed: deterministic fixture error".into());
            app.input = InputBuffer::with_text("Keep this draft 👩‍💻");
        }
        "send-pending" => {
            app.navigation.screen = Screen::Workbench;
            app.navigation.focus = NavigationFocus::Composer;
            app.sending = true;
            app.pending_send = Some("Render the requested view".into());
        }
        "send-empty" => {
            app.navigation.screen = Screen::Workbench;
            app.navigation.focus = NavigationFocus::Composer;
        }
        "composer-attachment" => {
            app.navigation.screen = Screen::Workbench;
            app.navigation.focus = NavigationFocus::Composer;
            app.input = InputBuffer::with_text("Summarize this attached design note");
            app.image_drafts.insert(
                app.active_conversation_key(),
                vec![std::path::PathBuf::from("/capture/architecture-note.png")],
            );
        }
        "config-error"
        | "config-ordinary"
        | "config-empty"
        | "config-waiting"
        | "config-model-picker"
        | "config-discovery-error" => {
            app.project = "/capture/project".into();
            let mut editor = config::ConfigEditor::new(
                include_str!("../../../examples/antislop.toml"),
                "/capture/project/antislop.toml".into(),
            )
            .expect("config fixture parses");
            if id == "config-error" {
                let index = editor
                    .fields
                    .iter()
                    .position(|field| field.path == ["policy", "local_commits"])
                    .expect("policy fixture field");
                editor.selected = index;
                editor.fields[index].error = Some("Fixture validation error".into());
            }
            if id == "config-empty" {
                // An unsaved draft with no provider/profile entries still has scalar settings.
                editor
                    .fields
                    .retain(|field| !matches!(field.path[0].as_str(), "providers" | "profiles"));
                editor.status = "No provider or profile entries in this draft".into();
            }
            if id == "config-model-picker" {
                editor.capture_discovery(
                    true,
                    crate::config::ListingSource::Live,
                    vec!["capture-model-one".into(), "capture-model-two".into()],
                    None,
                );
            }
            if id == "config-discovery-error" {
                // A failed live listing falls back to the built-in catalog:
                // the fixture carries the raw failure AND non-empty catalog
                // candidates so the capture contract pins the composite
                // rendering (failure + source line + candidate list).
                editor.capture_discovery(
                    true,
                    crate::config::ListingSource::Catalog,
                    crate::config::catalog_models(&crate::config::ProviderKind::Agy)
                        .iter()
                        .map(|model| (*model).to_owned())
                        .collect(),
                    Some("discovery failed: RAW provider listing error".into()),
                );
            }
            editor.pending = id == "config-waiting";
            app.config_editor = Some(editor);
        }
        "plan-history-ordinary" => {
            let mut browser = planhistory::Browser::new();
            browser.loaded(crate::lean::store::PlansPage {
                plans: vec![crate::lean::store::PlanHistory {
                    scope_id: None,
                    id: "capture-history".into(),
                    conversation_id: app.conversation.clone(),
                    created_ms: 0,
                    status: "approved".into(),
                    is_active: false,
                    tasks: vec![],
                    agents: vec![],
                    turns: vec![],
                    reports: vec![],
                    verdicts: vec![],
                }],
                offset: 0,
                limit: 1,
                total: 1,
                has_more: false,
                active_plan_id: None,
            });
            app.plan_history = Some(browser);
        }
        "plan-history-loading" | "plan-history-empty" | "plan-history-error" => {
            let mut browser = planhistory::Browser::new();
            if id == "plan-history-empty" {
                browser.loaded(crate::lean::store::PlansPage {
                    plans: vec![],
                    offset: 0,
                    limit: 1,
                    total: 0,
                    has_more: false,
                    active_plan_id: None,
                });
            }
            if id == "plan-history-error" {
                browser.loading = false;
                browser.error = Some("Fixture history read failed".into());
            }
            app.plan_history = Some(browser);
        }
        "interview-error" => {
            apply_fixture(app, "interview-question");
            let active = app.active_conversation_key();
            let form = app
                .interview_forms
                .get_mut(&active)
                .expect("question fixture");
            form.error = Some("Fixture answer delivery failed".into());
            form.scroll_by(true, usize::MAX);
        }
        "decision-queue-failure" => {
            apply_fixture(app, "cli-approval");
            // The dock writes a rejected answer on the composer's status row,
            // which only exists while the composer holds the dock.
            app.navigation.focus = NavigationFocus::Composer;
            // The dock carries a failed answer on the head itself, so the
            // fixture only has to put the decision into that state: the same
            // state the confirm path reaches when the daemon refuses.
            app.decision_submissions.insert(
                (
                    app.active_conversation_key(),
                    decision_queue::QueueId::Approval("approval-fixture-42".into()),
                ),
                decision_queue::Submit::Failed {
                    operation_id: "capture-approval-operation".into(),
                    answer: "1".into(),
                    error: "Fixture approval delivery failed".into(),
                },
            );
        }
        "flow-editor-empty" => {
            apply_fixture(app, "flow-editor");
            app.flow_editor = Some(flow_editor::FlowEditor::add_dependent(&app.view, "t1"));
        }
        "decision-queue-no-options" => {
            // The queue's empty head: a decision is queued and offers nothing
            // to confirm, which is the one thing the head line has no option
            // word for. This is the state an approval arrives with before its
            // options are projected, and what a confirm on it must not invent.
            apply_fixture(app, "cli-approval");
            for approval in &mut app.view.approvals {
                approval.options.clear();
            }
        }
        "comment-editor-empty" => {
            app.editor = Some(Editor {
                diff_anchor: None,
                target: "task:t1".into(),
                input: InputBuffer::with_text(""),
            })
        }
        "palette-empty" => app.picker = Some(Picker::new(Kind::Projects)),
        "flow-editor-waiting" | "flow-editor-error" => {
            apply_fixture(app, "flow-editor");
            let editor = app.flow_editor.as_mut().expect("flow editor fixture");
            editor.sending = id == "flow-editor-waiting";
            editor.error = (id == "flow-editor-error").then(|| "Fixture flow update failed".into());
        }
        "help" => app.help = Some(Help::Graph),
        "palette" => app.picker = Some(Picker::new(Kind::Rigor)),
        "comment-editor" => {
            app.editor = Some(Editor {
                diff_anchor: None,
                target: "task:t1".into(),
                input: InputBuffer::with_text("Review this exact task range 👩‍💻"),
            })
        }
        "reject-reason-editor" => {
            app.editor = Some(Editor {
                diff_anchor: None,
                target: "reject:task:t1".into(),
                input: InputBuffer::with_text(
                    "The acceptance evidence does not cover the required behavior.",
                ),
            })
        }
        "recovery-guidance-editor" => {
            app.editor = Some(Editor {
                diff_anchor: None,
                target: "recovery:task:t4".into(),
                input: InputBuffer::with_text(
                    "Keep the existing branch and rerun the focused checks.",
                ),
            })
        }
        "unblock" | "unblock-manual-fix" | "unblock-error" => {
            app.unblock = Some(unblock::Unblock::new(
                "p-fixture",
                &crate::lean::tui::view::TaskRow {
                    id: "t4".into(),
                    title: "Integrate reviewed change".into(),
                    status: if id == "unblock-error" {
                        "failed"
                    } else {
                        "needs_user"
                    }
                    .into(),
                    reason: Some(
                        if id == "unblock-error" {
                            "Fixture worker process failed"
                        } else {
                            "Manual changes overlap with the reviewed worker branch"
                        }
                        .into(),
                    ),
                    change_kind: crate::lean::tasks::ChangeKind::Code,
                    ..crate::lean::tui::view::TaskRow::default()
                },
            ));
            if id == "unblock-manual-fix"
                && let Some(unblock) = app.unblock.as_mut()
            {
                unblock.selected = 3;
            }
        }
        "attention-badge-decision"
        | "attention-list-mixed"
        | "attention-list-empty"
        | "attention-list-error"
        | "attention-list-compact"
        | "attention-stopped-workbench"
        | "attention-badge-unavailable"
        | "attention-badge-stale"
        | "attention-list-unavailable"
        | "attention-list-stale" => apply_attention_fixture(app, id),
        _ => unreachable!("registered fixture {id}"),
    }
}

fn apply_attention_fixture(app: &mut App, id: &str) {
    let daemon = app.daemon_key();
    app.attention.register(&daemon, Path::new("/owner/shop"));
    let bg_decision = json!({
        "conversation": "bg-billing",
        "project": "/owner/billing",
        "label": "Billing migration",
        "kind": "user_decision",
        "role": "orchestrator",
        "identity": "decision:5",
        "arrival_seq": 5,
        "created_ms": 5,
        "title": "Approve schema migration",
        "status": "waiting",
        "reason": "Requires production downtime window"
    });
    let task_failed = json!({
        "conversation": "bg-api",
        "project": "/owner/api",
        "label": "API refactor",
        "kind": "task_stop",
        "role": "worker",
        "identity": "task:p1:t2",
        "arrival_seq": 12,
        "created_ms": 12,
        "title": "task t2",
        "status": "failed",
        "reason": "raw E_BOOM 👩\u{200d}💻e\u{301} assertion failed in auth\nsecond detail line\nTAIL"
    });
    let task_needs_user = json!({
        "conversation": "bg-api",
        "project": "/owner/api",
        "label": "API refactor",
        "kind": "task_stop",
        "role": "worker",
        "identity": "task:p1:t3",
        "arrival_seq": 13,
        "created_ms": 13,
        "title": "task t3",
        "status": "needs_user",
        "reason": "merge conflict in src/auth.rs"
    });
    let session_interrupted = json!({
        "conversation": "bg-web",
        "project": "/owner/web",
        "label": "Web checkout",
        "kind": "session_stop",
        "role": "planner",
        "identity": "session:planner:t9",
        "arrival_seq": 14,
        "created_ms": 14,
        "title": "planner t9",
        "status": "interrupted",
        "reason": "raw socket EOF from provider"
    });
    let poll = |app: &mut App, serial, reply: std::result::Result<(Value, u64), String>| {
        app.apply_update(Update::Attention {
            daemon: daemon.clone(),
            generation: 1,
            serial,
            reply: reply.map(|(items, watermark)| {
                json!({"items": items, "watermark": watermark, "complete": true})
            }),
        });
    };
    match id {
        "attention-badge-decision" => {
            apply_fixture(app, "graph-ordinary");
            app.view.approvals.push(view::PendingApproval {
                request: "orch-held-1".into(),
                seq: 11,
                role: "worker:t1".into(),
                provider: "claude".into(),
                summary: "Orchestrator reviewing tool call".into(),
                orchestrator: true,
                options: vec![("allow".into(), "Allow".into(), "allow".into())],
            });
            poll(app, 1, Ok((json!([bg_decision, task_failed]), 12)));
        }
        "attention-list-mixed" => {
            apply_fixture(app, "graph-ordinary");
            poll(
                app,
                1,
                Ok((
                    json!([
                        bg_decision,
                        task_failed,
                        task_needs_user,
                        session_interrupted
                    ]),
                    14,
                )),
            );
            app.toggle_attention();
        }
        "attention-list-empty" => {
            apply_fixture(app, "graph-ordinary");
            poll(app, 1, Ok((json!([]), 1)));
            app.toggle_attention();
        }
        "attention-list-error" => {
            apply_fixture(app, "graph-ordinary");
            poll(app, 1, Ok((json!([task_failed, session_interrupted]), 14)));
            poll(app, 2, Err("connection refused".into()));
            app.toggle_attention();
        }
        "attention-list-compact" => {
            apply_fixture(app, "graph-ordinary");
            poll(app, 1, Ok((json!([task_failed, session_interrupted]), 14)));
            app.toggle_attention();
        }
        "attention-stopped-workbench" => {
            apply_fixture(app, "workbench-summary");
            if let Some(task) = app.view.tasks.first_mut() {
                task.status = "failed".into();
                task.reason = Some("raw socket EOF from provider".into());
            }
            poll(app, 1, Ok((json!([task_failed]), 14)));
            app.workbench_select_tab(WorkbenchTab::Summary);
        }
        "attention-badge-unavailable" | "attention-list-unavailable" => {
            apply_fixture(app, "graph-ordinary");
            poll(app, 1, Err("unknown operation: attention".into()));
            if id == "attention-list-unavailable" {
                app.toggle_attention();
            }
        }
        "attention-badge-stale" | "attention-list-stale" => {
            apply_fixture(app, "graph-ordinary");
            poll(app, 1, Ok((json!([bg_decision, task_failed]), 12)));
            let other = app
                .attention
                .register(Path::new("/nonexistent/infra"), Path::new("/owner/infra"));
            app.apply_update(Update::Attention {
                daemon: other.daemon.clone(),
                generation: 1,
                serial: 1,
                reply: Ok(json!({"items": [], "watermark": 1, "complete": false,
                    "failures": [{"conversation": "conv-release", "project": "/owner/infra",
                        "label": "Release notes",
                        "error": "raw database disk image is malformed"}]})),
            });
            if id == "attention-list-stale" {
                app.toggle_attention();
            }
        }
        _ => unreachable!("registered attention fixture {id}"),
    }
}

/// Sets the actual Details tab as the input handler does, including role policy.
fn apply_workbench_fixture(app: &mut App, id: &str) {
    if id == "workbench-tab-diff" {
        apply_fixture(app, "native-pty");
        let active = app.active_conversation_key();
        if let Some(mut native) = app
            .native_views
            .remove(&(active.clone(), "orchestrator".into()))
        {
            native_view::bind_capture_owner(&mut native, "capture-session:1");
            app.native_views
                .insert((active, "worker:t1".into()), native);
        }
        for session in &mut app.workbench_sessions {
            session.role = "worker:t1".into();
        }
        app.navigation.focus = NavigationFocus::WorkbenchContent;
    }
    let tab = match id {
        "workbench-tab-conversation"
        | "conversation-no-history"
        | "conversation-attachment-waiting"
        | "conversation-attachment-error" => WorkbenchTab::Conversation,
        "workbench-tab-checks" | "checks-empty" | "checks-waiting" | "checks-error" => {
            WorkbenchTab::Summary
        }
        "summary-empty" | "summary-waiting" => WorkbenchTab::Summary,
        _ => WorkbenchTab::Diff,
    };
    let key = if id.starts_with("checks-") || id == "workbench-tab-checks" {
        "reviewer:t1"
    } else {
        "worker:t1"
    };
    let spec = json!({"id":"t1","title":"Prepare implementation","goal":"Implement the requested change","kind":"implementation","change_kind":"code","acceptance_criteria":[{"id":"C1","text":"Capture behavior verified"}],"depends_on":[]});
    app.view.apply(
        &json!({"seq":1,"kind":"plan_proposed","payload":{"plan":"p-fixture","tasks":[spec]}}),
    );
    app.navigation.screen = Screen::Workbench;
    app.navigation.target = WorkbenchTarget::Agent(key.into());
    app.navigation.update_presentation(|presentation| {
        presentation.tab = tab;
        presentation.split = id == "workbench-tab-diff";
    });
    let mut details = Details::new(key.into());
    details.bind(app.active_conversation_key());
    details.task = Some(
        json!({"id":"t1","title":"Prepare implementation","status":"working","round":1,"spec":spec}),
    );
    if id == "workbench-tab-diff" {
        details.native_areas[0] = Rect::new(35, 26, 120, 16);
        app.view.tasks[0].round = 1;
    }
    details.prepare_workbench_details(None, tab);
    match id {
        "workbench-tab-conversation" => {
            app.view.messages.push(MessageEntry {
                id: "capture-message".into(),
                sent_at: None,
                sender: "user".into(),
                target: key.into(),
                text: "Capture dialogue t1".into(),
                state: "sent".into(),
                kind: "message".into(),
            });
            app.view.comments.insert(
                42,
                view::Comment {
                    id: 42,
                    plan_id: Some("p-fixture".into()),
                    target: "worker:t1".into(),
                    text: "Capture comment belongs to t1".into(),
                    status: "open".into(),
                },
            );
            details.task.as_mut().unwrap()["report"] = json!("Capture result report verified");
        }
        "conversation-no-history" => details.history_unavailable = true,
        "conversation-attachment-waiting" | "conversation-attachment-error" => {
            details.task.as_mut().unwrap()["_result_documents"] =
                json!([{"id":"capture-output","path":"capture-output.md"}]);
            details.rebuild_result_index();
            let selected = details
                .selected_result_document
                .clone()
                .expect("result document selected");
            if id == "conversation-attachment-waiting" {
                details.result_loading = Some((selected, details.result_selection_generation, 0));
            } else {
                details.result_error = Some((selected, "Fixture result read failed".into()));
            }
        }
        "workbench-tab-checks" | "checks-error" => {
            details.task.as_mut().unwrap()["checks"] = json!([
                {"id":"goal","state":"settled","status":"ok","note":"Capture goal verified"},
                {"id":"C1","state":"settled","status":if id == "checks-error" {"issue"} else {"ok"},"note":if id == "checks-error" {"Fixture check failed"} else {"Capture criterion verified"}}
            ]);
        }
        "checks-waiting" => details.task = None,
        "checks-empty" => details.task = Some(json!({"id":"t1","round":1})),
        "summary-empty" => {
            app.view.tasks.clear();
            details.task = None;
        }
        "summary-waiting" => {
            app.view.tasks[0].status = "queued".into();
            app.view.tasks[0].reason = Some("Waiting for task dependencies".into());
            details.scroll = usize::MAX;
        }
        _ => {}
    }
    if tab == WorkbenchTab::Diff {
        let mut diff = DiffView::new("t1".into());
        match id {
            "diff-waiting" => {}
            "diff-error" => diff.load(Err("Fixture diff read failed".into())),
            "diff-empty" => diff.load(Ok(json!({"files":[]}))),
            "diff-no-history" => { details.selected_round = Some(0); }
            _ => diff.load(Ok(json!({
                "base":"0123456789abcdef", "head":"fedcba9876543210",
                "files":[{"path":"capture.rs","old_path":null,"status":"modified","added":1,"removed":1,"binary":false,
                    "lines":[{"kind":"hunk","old":1,"new":1,"text":"@@ -1,2 +1,2 @@"},
                    {"kind":"del","old":1,"new":null,"text":"old capture state"},
                    {"kind":"add","old":null,"new":1,"text":"verified capture state"},
                    {"kind":"context","old":2,"new":2,"text":"unchanged context"}]}]
            }))),
        }
        app.diff = Some(diff);
    }
    app.details = Some(details);
}

fn workbench_identity(app: &App, fixture: Fixture) -> bool {
    if fixture.id == "session-completion" {
        return app.navigation.screen == Screen::Workbench
            && app.navigation.target == WorkbenchTarget::Session
            && app.navigation.presentation().tab == WorkbenchTab::Summary
            && app
                .details
                .as_ref()
                .is_some_and(|details| details.key == "conversation");
    }
    let expected_tab = match fixture.view {
        "workbench-conversation" => WorkbenchTab::Conversation,
        "workbench-checks" => WorkbenchTab::Summary,
        "workbench-diff" => WorkbenchTab::Diff,
        "workbench-summary" => WorkbenchTab::Summary,
        _ => return false,
    };
    let key = if fixture.view == "workbench-checks" {
        "reviewer:t1"
    } else {
        "worker:t1"
    };
    app.navigation.screen == Screen::Workbench
        && agent_selected(app, key)
        && app.navigation.presentation().tab == expected_tab
        && app.details.as_ref().is_some_and(|details| {
            details.key == key
                && workbench::tabs_for(key, true).contains(&expected_tab)
                && details.content_tab() == Some(expected_tab)
        })
        && (expected_tab != WorkbenchTab::Diff
            || app.diff.as_ref().is_some_and(|diff| diff.task == "t1"))
        && !app.workbench_areas.content.is_empty()
}

fn additional_state_reached(app: &App, fixture: Fixture) -> bool {
    match fixture.id {
        "graph-waiting" => app
            .view
            .tasks
            .iter()
            .find(|task| task.id == "t1")
            .is_some_and(|task| task.status == "waiting" && task.reason.is_some()),
        "graph-error" => app
            .view
            .tasks
            .iter()
            .find(|task| task.id == "t1")
            .is_some_and(|task| task.status == "failed" && task.reason.is_some()),
        "session-completion" => {
            matches!(workbench_summary::project(&app.view, "conversation"), workbench_summary::Summary::Completion(completion) if completion.actions.len() == 3 && completion.branch.as_deref() == Some("feature/capture"))
        }
        "plan-history-ordinary" => app.plan_history.as_ref().is_some_and(|browser| {
            !browser.loading && browser.total == 1 && browser.error.is_none()
        }),
        "unblock-error" => app.unblock.as_ref().is_some_and(|unblock| {
            unblock.status == "failed" && unblock.reason == "Fixture worker process failed"
        }),
        "interview-error" => app
            .interview_forms
            .get(&app.active_conversation_key())
            .is_some_and(|form| form.error.is_some()),
        "decision-queue-failure" => app
            .decision_submissions
            .get(&(
                app.active_conversation_key(),
                decision_queue::QueueId::Approval("approval-fixture-42".into()),
            ))
            .is_some_and(|submit| matches!(submit, decision_queue::Submit::Failed { .. })),
        "flow-editor-empty" => app.flow_editor.as_ref().is_some_and(|editor| {
            editor.title_input.text.is_empty() && editor.goal_input.text.is_empty()
        }),
        "shell-session-empty" => app.view.tasks.is_empty() && app.view.messages.is_empty(),
        "new-session-empty" => app.details.as_ref().is_some_and(|details| {
            details
                .drafts
                .borrow()
                .get(&details.composer_key())
                .is_some_and(|draft| draft.input.text.is_empty())
        }),
        "summary-empty" => app.view.tasks.is_empty(),
        "summary-waiting" => app
            .view
            .tasks
            .first()
            .is_some_and(|task| task.status == "queued"),
        "conversation-no-history" => {
            app.view.messages.is_empty()
                && app
                    .details
                    .as_ref()
                    .is_some_and(|details| details.history_unavailable)
        }
        "conversation-attachment-waiting" => app.details.as_ref().is_some_and(|details| {
            details.result_loading.is_some() && details.result_error.is_none()
        }),
        "conversation-attachment-error" => app.details.as_ref().is_some_and(|details| {
            details.result_error.is_some() && details.result_loading.is_none()
        }),
        "checks-empty" => app.details.as_ref().is_some_and(|details| {
            details
                .task
                .as_ref()
                .is_some_and(|task| task.get("spec").is_none() && task.get("verdict").is_none())
        }),
        "checks-waiting" => app
            .details
            .as_ref()
            .is_some_and(|details| details.task.is_none()),
        "checks-error" => app.details.as_ref().is_some_and(|details| {
            details.task.as_ref().is_some_and(|task| {
                details::check_rows(task)
                    .iter()
                    .any(|row| row.status.as_deref() == Some("issue"))
            })
        }),
        "diff-empty" | "diff-waiting" | "diff-error" => {
            app.diff.as_ref().is_some_and(|diff| diff.task == "t1")
                && !app.historical_diff_selected()
        }
        "diff-no-history" => app.historical_diff_selected(),
        "config-ordinary" => app.config_editor.as_ref().is_some_and(|editor| {
            !editor.fields.is_empty() && !editor.pending && !editor.is_dirty()
        }),
        "config-empty" => app.config_editor.as_ref().is_some_and(|editor| {
            !editor.fields.is_empty()
                && editor
                    .fields
                    .iter()
                    .all(|field| !matches!(field.path[0].as_str(), "providers" | "profiles"))
        }),
        "config-waiting" => app
            .config_editor
            .as_ref()
            .is_some_and(|editor| editor.pending),
        "config-model-picker" => app.config_editor.as_ref().is_some_and(|editor| {
            editor.model_picker.is_some()
                && editor.discovery.as_ref().is_some_and(|discovery| {
                    !discovery.inflight && !discovery.candidates.is_empty()
                })
        }),
        "config-discovery-error" => app.config_editor.as_ref().is_some_and(|editor| {
            editor
                .discovery
                .as_ref()
                .is_some_and(|discovery| !discovery.inflight && discovery.status.is_some())
        }),
        "decision-queue-no-options" => {
            // Empty in the only sense this surface has: a decision waits at the
            // head and it offers no option to confirm.
            app.decision_queue()
                .first()
                .is_some_and(|head| head.option_count() == 0)
        }
        "comment-editor-empty" => app
            .editor
            .as_ref()
            .is_some_and(|editor| editor.target == "task:t1" && editor.input.text.is_empty()),
        "palette-empty" => app
            .picker
            .as_ref()
            .is_some_and(|picker| picker.kind == Kind::Projects && picker.projects.is_empty()),
        "flow-editor-waiting" => app
            .flow_editor
            .as_ref()
            .is_some_and(|editor| editor.sending && editor.error.is_none()),
        "flow-editor-error" => app
            .flow_editor
            .as_ref()
            .is_some_and(|editor| !editor.sending && editor.error.is_some()),
        "attention-badge-decision" => {
            app.attention_list.is_none()
                && app.attention_queue().count() == 2
                && app.decisions_waiting() == 1
        }
        "attention-list-mixed" => {
            app.attention_list.is_some() && app.attention_queue().count() == 4
        }
        "attention-list-empty" => {
            app.attention_list.is_some() && app.attention_queue().count() == 0
        }
        "attention-list-error" => {
            app.attention_list.is_some()
                && app
                    .attention_queue()
                    .records()
                    .iter()
                    .all(|record| record.stale)
        }
        "attention-badge-unavailable" | "attention-list-unavailable" => {
            app.attention_list.is_some() == (fixture.id == "attention-list-unavailable")
                && app.attention_queue().count() == 0
                && app.attention_queue().problems().len() == 1
        }
        "attention-badge-stale" | "attention-list-stale" => {
            app.attention_list.is_some() == (fixture.id == "attention-list-stale")
                && app.attention_queue().count() == 2
                && app.attention_queue().problems().len() == 1
        }
        "attention-stopped-workbench" => {
            app.navigation.screen == Screen::Workbench
                && agent_selected(app, "worker:t1")
                && app.navigation.presentation().tab == WorkbenchTab::Summary
                && app.attention_queue().count() == 1
        }
        _ => false,
    }
}

fn state_marker(id: &str, geometry: Geometry) -> Option<&'static str> {
    let id = match id {
        "summary-compact" => "workbench-summary",
        "conversation-compact" => "workbench-tab-conversation",
        "checks-compact" => "workbench-tab-checks",
        "diff-compact" => "workbench-tab-diff",
        "config-compact" => return Some("Config"),
        _ => id,
    };
    Some(match id {
        "session-list-loading" => "Loading",
        "session-list-error" | "session-delete-error" => "RAW",
        "session-delete-pending" => "Deleting",
        "graph-waiting" => "waiting",
        "graph-error" => "failed",
        "session-completion" => "Capture session completed",
        "flow-editor-waiting" if geometry.width == 12 => "Saving...",
        "flow-editor-waiting" => "Saving graph changes",
        "flow-editor-empty" => "add task after",
        "interview-error" => "Fixture answer delivery failed",
        "decision-queue-failure" => "Fixture approval delivery failed",
        "palette-empty" => "No other projects yet",
        "new-session" => "No other conversations",
        "unblock-error" => "Fixture worker process failed",
        "native-pty-empty-history" => "Historical PTY is read-only",
        "plan-history-ordinary" => "Plan capture-history",
        "plan-history-empty" => "No plan records are retained",
        "plan-history-loading" => "loading",
        "plan-history-error" => "Fixture history read failed",
        "summary-empty" => "No task description is available",
        "shell-session-empty" => "No work description is available",
        "workbench-tab-conversation" if geometry.height <= 12 => "Capture result report verified",
        "workbench-tab-conversation" => "Capture dialogue t1",
        "conversation-no-history" => "No retained conversation history",
        "conversation-attachment-waiting" => "Loading result document",
        "conversation-attachment-error" => "Fixture result read failed",
        "workbench-tab-checks" => "checks settled",
        "checks-empty" => "Reviewer has not started yet",
        "checks-waiting" => "Loading",
        "checks-error" => "with issues",
        "workbench-tab-diff" => "verified capture state",
        "diff-empty" => "No changes in this task",
        "diff-waiting" => "Loading task diff from daemon",
        "diff-error" => "Error loading changes",
        "diff-no-history" => "No historical diff is retained",
        "summary-waiting" => "Implement the requested change",
        "config-ordinary" => "Orchestrator",
        "config-empty" => "No provider",
        "config-error" => "Policy",
        "config-waiting" => "Applying...",
        "config-model-picker" => "Models for",
        "config-discovery-error" => "discovery failed",
        "decision-queue-no-options" => "nothing to confirm",
        // The queue position the head line keeps when it cuts the label: in
        // words wherever the row has room for them, in the short form the
        // 12-column minimum leaves.
        "decision-queue-12x5" if geometry.width < 13 => "1/2",
        "decision-queue-12x5" => "1 of 2",
        "comment-editor-empty" => "Comment",
        "flow-editor-error" if geometry.width == 12 => "Err PgUp/D",
        "flow-editor-error" => "Err PgUp/Dn",
        // Office markers name the painted state. The 12-column minimum keeps
        // only a cut status word.
        "office-empty" if geometry.width >= 80 => "· queued",
        "office-empty" if geometry.width >= 40 => "○ que",
        "office-empty" => "que",
        // Idle and initial share the manager's "done" row; the header tells
        // them apart, and only wide rooms reach the queued task.
        "office-idle" if geometry.width >= 40 => "ready ·",
        "office-initial" if geometry.width >= 40 => "running ·",
        "office-idle" | "office-initial" => "done",
        "office-crowded" if geometry.width >= 40 => "Crowded task 5",
        "office-crowded" => "wri",
        "office-navigated" if geometry.width >= 40 => "Map the module",
        "office-navigated" => "don",
        "office-waiting" if geometry.width < 40 => "wai",
        "office-waiting" if geometry.width < 80 => "Waiting for upstream capture",
        "office-waiting" if geometry.width < 120 => "· waiting",
        "office-blocked" if geometry.width < 40 => "Allow o",
        "office-blocked" if geometry.width < 80 => "Run the fixture che",
        "office-blocked" if geometry.width < 120 => "Run the fixture check",
        "office-failed" if geometry.width < 40 => "fai",
        "office-failed" if geometry.width < 120 => "Fixture worker process fail",
        "office-focus" if geometry.width >= 80 => "enter send",
        "office-menu" if geometry.width >= 40 && geometry.height >= 12 => "Draw the office",
        // Below this, the rooms do not fit (54x14) and the classic cards carry
        // the same View, so the remaining markers start where the room fits.
        "office-team" | "office-resize" | "office-octant" | "office-selected"
        | "office-complex"
            if geometry.width >= 54 && geometry.height >= 14 =>
        {
            "Engineer"
        }
        "office-single" | "office-sparse" if geometry.width >= 54 && geometry.height >= 14 => {
            if id == "office-sparse" {
                "reading files"
            } else {
                "editing files"
            }
        }
        "office-review" if geometry.width >= 54 && geometry.height >= 14 => "searching the code",
        "office-completed" | "office-transition"
            if geometry.width >= 54 && geometry.height >= 14 =>
        {
            "done"
        }
        "office-intervention" if geometry.width >= 54 && geometry.height >= 14 => "paused",
        "office-expanded" if geometry.width >= 80 && geometry.height >= 14 => "Draw the office",
        "office-waiting" if geometry.width >= 120 && geometry.height >= 16 => {
            "Waiting for upstream capture"
        }
        "office-blocked" if geometry.width >= 120 && geometry.height >= 16 => {
            "Run the fixture check"
        }
        "office-failed" if geometry.width >= 120 && geometry.height >= 16 => {
            "Fixture worker process failed"
        }
        "office-ascii" | "office-no-color" if geometry.width >= 80 => "Draw the office",
        "attention-badge-decision" if geometry.width < 60 => "Attn:2",
        "attention-badge-decision" => "[F9 Attention: 2]",
        "attention-list-mixed" if geometry.width < 24 => "Attn: 4",
        "attention-list-mixed" => "Attention: 4",
        "attention-list-empty" => "No sessions",
        "attention-list-error" if geometry.width < 24 => "E_BOOM",
        "attention-list-error" => "(stale)",
        "attention-list-compact" => "Attn: 2",
        "attention-badge-unavailable" if geometry.width < 60 => "F9 Attn:?",
        "attention-badge-unavailable" => "[F9 Attention: unavailable]",
        "attention-badge-stale" if geometry.width < 60 => "F9 Attn:2?",
        "attention-badge-stale" => "[F9 Attention: 2 (stale)]",
        "attention-list-unavailable" if geometry.width < 24 => "Attn: ?",
        "attention-list-unavailable" => "Attention: unavailable",
        "attention-list-stale" if geometry.width < 24 => "Attn: 2?",
        "attention-list-stale" => "Attention: 2 (stale)",
        "attention-stopped-workbench" if geometry.width < 24 => "raw",
        "attention-stopped-workbench" if geometry.width < 60 => "raw socket",
        "attention-stopped-workbench" => "raw socket EOF from provider",
        "plan-view-held" => "first",
        _ => return None,
    })
}

fn color(color: ratatui::style::Color) -> String {
    format!("{color:?}")
}

fn responsive_na(fixture: Fixture, geometry: Geometry) -> Option<&'static str> {
    let Geometry { width, height, .. } = geometry;
    if fixture.state == "compact" && fixture.id != "graph-compact" {
        return if fixture.id == "config-compact" {
            (width != 12 || height != 5).then_some("The compact Configuration renderer is selected only below 40 columns or 9 rows; among the six baseline geometries only 12x5 takes that path.")
        } else if fixture.id == "attention-list-compact" {
            (width != 12 || height != 5).then_some("The compact Attention modal specimen targets the 12x5 minimum viewport; other geometries render the full list.")
        } else {
            (width != 40 || height != 12).then_some("This compact Workbench specimen requires the 40x12 layout with neither agent list nor terminal split; other geometries retain their own data-state samples.")
        };
    }
    match fixture.id {
        "flow-editor-error"
        | "flow-editor-waiting"
        | "plan-history-loading"
        | "session-list-loading"
        | "session-list-error"
        | "session-delete-pending"
        | "session-delete-error" => None,
        "flow-editor" | "graph-filters" | "delete-confirmation" if width < 40 => {
            Some("Modal viewport is below the 40-column minimum for its full surface")
        }
        // The model picker is a bounded full-area viewport below 40 columns
        // or 9 rows as well as a centred box above them, so it is asserted
        // at every geometry including the 12x5 minimum.
        "config-model-picker" => None,
        // The head line writes the option a confirm would send. With none to
        // name it says so in words, and a row this narrow cuts them off; the
        // state is required wherever the row has room for the sentence.
        "decision-queue-no-options" if width < 45 => Some(
            "The head line's queue position fills a row this narrow, so the words that name the missing option are cut",
        ),
        // A dock row is not a modal, so the queue is asserted at the narrow
        // geometries rather than skipped. Only what the head line has no room
        // to say stays excluded, and each reason names the row that got cut.
        "decision-queue-failure" if width < 40 => Some(
            "The dock keeps its head rows before the status row, so this width cuts the words that name the failed answer",
        ),
        "decision-queue-head" | "decision-queue-12x5" => None,
        "native-pty" | "native-pty-empty-history" | "native-pty-error" if height < 24 => {
            Some("Workbench compact layout has no native terminal panel below 24 rows")
        }
        "graph-compact" if width != 40 || height != 12 => {
            Some("The compact graph sample is defined only at its 40x12 responsive geometry")
        }
        "new-session-composer" | "new-session-empty" if height < 24 => {
            Some("Workbench compact layout replaces the session composer below 24 rows")
        }
        _ if width < 12 || height < 5 => {
            Some("Below the 12x5 minimum terminal guard: only the guard message is painted")
        }
        _ if width == 12 && height == 5 => Some(
            "12x5 is the minimum terminal guard viewport; full surface content and semantic styling are intentionally not applicable",
        ),
        _ => None,
    }
}

fn rendering_finding(_fixture: Fixture, _geometry: Geometry) -> Option<&'static str> {
    // compact-status-repair exposes these required statuses. Contracts below now
    // require their painted markers at every geometry, including 12x5.
    None
}

/// Measure the square form border from actual painted cells, not a second layout.
fn rendered_form_rect(cells: &[Value], title_prefix: &str) -> Option<Value> {
    // Background graph panels can also have square corners. Locate the form
    // title first, then measure its own corners rather than their global union.
    let left = cells.iter().enumerate().find_map(|(index, cell)| {
        if !matches!(cell["text"].as_str(), Some("┌" | "+")) {
            return None;
        }
        let title = cells
            .iter()
            .skip(index + 1)
            .take(title_prefix.len())
            .filter_map(|c| c["text"].as_str())
            .collect::<String>();
        title.starts_with(title_prefix).then_some(cell)
    })?;
    let x = left["x"].as_u64()?;
    let y = left["y"].as_u64()?;
    let right = cells.iter().find(|c| {
        c["y"] == y
            && c["x"].as_u64().is_some_and(|v| v > x)
            && matches!(c["text"].as_str(), Some("┐" | "+"))
    })?["x"]
        .as_u64()?;
    let bottom = cells.iter().find(|c| {
        c["x"] == x
            && c["y"].as_u64().is_some_and(|v| v > y)
            && matches!(c["text"].as_str(), Some("└" | "+"))
    })?["y"]
        .as_u64()?;
    Some(json!({"x":x,"y":y,"width":right-x+1,"height":bottom-y+1}))
}

fn buffer_cells(buffer: &ratatui::buffer::Buffer, width: u16, height: u16) -> Vec<Value> {
    buffer
        .content
        .iter()
        .enumerate()
        .map(|(index, cell)| {
            json!({
                "x": index % usize::from(width), "y": index / usize::from(width),
                "text":cell.symbol(), "fg":color(cell.fg), "bg":color(cell.bg),
                "modifiers":format!("{:?}",cell.modifier),
            })
        })
        .take(usize::from(width) * usize::from(height))
        .collect()
}

fn resize_terminal(terminal: &mut Terminal<TestBackend>, width: u16, height: u16) {
    terminal.backend_mut().resize(width, height);
    terminal
        .resize(ratatui::layout::Rect::new(0, 0, width, height))
        .expect("TestBackend resize succeeds");
}

struct OfficeFrame {
    geometry: Geometry,
    number: u64,
    tick: u64,
    state: &'static str,
}

/// Draw one office frame until it settles: the first draw learns the
/// viewport, the last two must have identical cell data.
fn draw_office_frame(
    app: &mut App,
    terminal: &mut Terminal<TestBackend>,
    fixture: Fixture,
    frame: &OfficeFrame,
) -> Value {
    app.tick = frame.tick;
    let mut draw = || {
        terminal
            .draw(|frame| app.draw(frame))
            .expect("App::draw succeeds");
        terminal.backend().buffer().clone()
    };
    draw();
    let settled = draw();
    let repeated = draw();
    assert_eq!(
        settled, repeated,
        "{} frame {} changed on an identical redraw",
        fixture.id, frame.number
    );
    let Geometry { id, width, height } = frame.geometry;
    let mode = office_mode(fixture.id);
    json!({
        "frame": frame.number,
        "state": frame.state,
        "geometry": id,
        "width": width,
        "height": height,
        "tick": frame.tick,
        "mode": mode.id,
        "pixels": mode.pixels,
        "selected": app.selected,
        "offset": [app.offset.0, app.offset.1],
        "focus": format!("{:?}", app.navigation.focus),
        "draft": app.input.text,
        "cells": buffer_cells(&repeated, width, height),
    })
}

/// The frames an office fixture draws, in order; the last one is the capture.
fn office_frames(fixture: Fixture, geometry: Geometry) -> Vec<OfficeFrame> {
    let frame = |number, geometry, tick, state| OfficeFrame {
        geometry,
        number,
        tick,
        state,
    };
    match fixture.id {
        "office-transition" => vec![
            frame(1, geometry, OFFICE_TICK, "active"),
            frame(2, geometry, OFFICE_TICK + 1, "review"),
            frame(3, geometry, OFFICE_TICK + 2, "completed"),
        ],
        "office-resize" => {
            // Every step really shrinks: the smallest geometry has nothing
            // below it but the minimum terminal guard.
            let (width, height) = match (geometry.width, geometry.height) {
                (12, 5) => (11, 4),
                (40, 12) => (12, 5),
                _ => (40, 12),
            };
            let shrink = Geometry {
                id: "shrink",
                width,
                height,
            };
            vec![
                frame(1, geometry, OFFICE_TICK, "initial"),
                frame(2, shrink, OFFICE_TICK, "shrunk"),
                frame(3, geometry, OFFICE_TICK, "restored"),
            ]
        }
        "office-focus" => ["chat", "graph", "chat-restored"]
            .into_iter()
            .zip(1..)
            .map(|(state, number)| frame(number, geometry, OFFICE_TICK, state))
            .collect(),
        "office-navigated" => ["start", "down", "up", "up-again"]
            .into_iter()
            .zip(1..)
            .map(|(state, number)| frame(number, geometry, OFFICE_TICK, state))
            .collect(),
        _ => vec![frame(1, geometry, OFFICE_TICK, fixture.state)],
    }
}

fn capture(fixture: Fixture, geometry: Geometry) -> Value {
    let Geometry {
        id: geometry_id,
        width,
        height,
    } = geometry;
    let _office_environment =
        is_office_fixture(fixture.id).then(|| OfficeEnvironment::new(fixture.id));
    let mut app = App::test_app();
    apply_fixture(&mut app, fixture.id);
    let conversation = app.active_conversation_key();
    if let Some(details) = &mut app.details {
        details.bind(conversation);
    }
    let native_fixture_state = app
        .native_views
        .values()
        .map(native_view::capture_fixture_state)
        .next()
        .unwrap_or((false, false, false));
    let mut terminal = Terminal::new(TestBackend::new(width, height)).expect("TestBackend creates");
    let mut sequence = Vec::new();
    if is_office_fixture(fixture.id) {
        for (step, frame) in office_frames(fixture, geometry).iter().enumerate() {
            if step > 0 {
                apply_office_step(&mut app, fixture.id, step);
            }
            resize_terminal(&mut terminal, frame.geometry.width, frame.geometry.height);
            sequence.push(draw_office_frame(&mut app, &mut terminal, fixture, frame));
        }
    } else {
        terminal
            .draw(|frame| app.draw(frame))
            .expect("App::draw succeeds");
    }
    let frame_count = sequence.len().max(1);
    if frame_count == 1 {
        // A single frame is the capture itself; do not export it twice.
        sequence.clear();
    }
    let buffer = terminal.backend().buffer();
    let header_area = app.workbench_areas.header;
    let workbench_header = buffer
        .content
        .iter()
        .enumerate()
        .filter(|(index, _)| {
            header_area.contains(
                (
                    (*index % usize::from(width)) as u16,
                    (*index / usize::from(width)) as u16,
                )
                    .into(),
            )
        })
        .map(|(_, cell)| cell.symbol())
        .collect::<String>();
    let cells = buffer_cells(buffer, width, height);
    let na_reason = responsive_na(fixture, geometry);
    let native_panel = fixture.view == "session-native-pty"
        && height >= 24
        && app.details.as_ref().is_some_and(|details| {
            details.native.contains_key("orchestrator") && !details.native_areas[0].is_empty()
        });
    let graph_inspector = fixture.view == "graph"
        && app
            .inspector_hits
            .iter()
            .any(|(_, action)| matches!(action, super::work_units::InspectorAction::Pty(_)));
    let diff_file_list_rendered = fixture.id == "workbench-tab-diff"
        && cells.chunks(usize::from(width)).any(|row| {
            let line = row
                .iter()
                .filter_map(|cell| cell["text"].as_str())
                .collect::<String>();
            line.contains("capture.rs")
                && line.contains("+1")
                && line.contains(if Theme::from_env().ascii {
                    "-1"
                } else {
                    "−1"
                })
        });
    let workbench_renderer_reached = app.navigation.screen == Screen::Workbench
        && app.details.is_some()
        && !app.workbench_areas.header.is_empty()
        && !app.workbench_areas.content.is_empty()
        && workbench_header.contains("antislop");
    let reached_view = match fixture.id {
        "graph-ordinary" | "graph-empty" | "graph-compact" => {
            app.navigation.screen == Screen::Graph
                && app.graph_area.is_some_and(|area| !area.is_empty())
        }
        "workbench-summary" => workbench_renderer_reached && agent_selected(&app, "worker:t1"),
        "workbench-chat-empty" | "native-pty" | "native-pty-empty-history" | "native-pty-error" => {
            app.navigation.screen == Screen::Workbench
        }
        "workbench-agent" => {
            app.navigation.screen == Screen::Workbench && agent_selected(&app, "worker:t1")
        }
        "recovery-summary" | "recovery-integrated" => {
            app.navigation.screen == Screen::Workbench && agent_selected(&app, "worker:t4")
        }
        "workbench-tab-conversation" | "workbench-tab-checks" | "workbench-tab-diff" => {
            workbench_identity(&app, fixture)
        }
        "decision-queue-head" => !app.decision_queue().is_empty(),
        "interview-question" | "interview-scope" => app.view.interview_question.is_some(),
        "cli-approval" => !app.decision_queue().is_empty(),
        "flow-editor" => app.flow_editor.is_some(),
        "graph-filters" => app.graph_filters.is_some(),
        "delete-confirmation" => app
            .picker
            .as_ref()
            .is_some_and(|picker| picker.confirm_delete && picker.delete_target.is_some()),
        "new-session" => app
            .picker
            .as_ref()
            .is_some_and(|picker| picker.kind == Kind::Conversations),
        "new-session-composer" => {
            workbench_renderer_reached && app.navigation.target == WorkbenchTarget::Session
        }
        "session-list-loading"
        | "session-list-error"
        | "session-delete-pending"
        | "session-delete-error" => app
            .picker
            .as_ref()
            .is_some_and(|picker| picker.kind == Kind::Conversations),
        "palette"
        | "palette-projects"
        | "palette-sessions"
        | "palette-agents"
        | "palette-recipients"
        | "palette-history"
        | "rigor-small-change"
        | "rigor-feature"
        | "rigor-refactoring"
        | "rigor-security"
        | "rigor-code-review"
        | "rigor-no-quality-gates"
        | "rigor-research"
        | "rigor-document" => app.picker.is_some(),
        "plan-view" | "plan-view-held" => app.plan_view.is_some(),
        "plan-history-loading" | "plan-history-empty" | "plan-history-error" => {
            app.plan_history.is_some()
        }
        "config-error" => app.config_editor.is_some(),
        "help" => app.help == Some(Help::Graph),
        "comment-editor" | "reject-reason-editor" | "recovery-guidance-editor" => {
            app.editor.is_some()
        }
        "unblock" => app
            .unblock
            .as_ref()
            .is_some_and(|unblock| unblock.selected == 0),
        "unblock-manual-fix" => app
            .unblock
            .as_ref()
            .is_some_and(|unblock| unblock.selected == 3),
        "send-empty"
        | "send-pending"
        | "send-error"
        | "composer-attachment"
        | "composer-broadcast"
        | "composer-steer"
        | "composer-interrupt" => {
            app.navigation.screen == Screen::Workbench
                && app.navigation.focus == NavigationFocus::Composer
        }
        id if is_office_fixture(id) => {
            app.navigation.screen == Screen::Graph
                && app.graph_area.is_some_and(|area| !area.is_empty())
        }
        _ => match fixture.view {
            "workbench" | "new-session" => {
                app.navigation.screen == Screen::Workbench
                    && app.navigation.target == WorkbenchTarget::Session
                    && app.details.is_some()
            }
            "graph" => {
                app.navigation.screen == Screen::Graph
                    && app.graph_area.is_some_and(|area| !area.is_empty())
            }
            "questions-scope" => app.view.interview_question.is_some(),
            "configuration" => app.config_editor.is_some(),
            "decision-queue-head" => !app.decision_queue().is_empty(),
            "comment-editor" => app.editor.is_some(),
            "flow-editor" => app.flow_editor.is_some(),
            "plan-history" => app.plan_history.is_some(),
            "unblock" => app.unblock.is_some(),
            "picker-projects" => app
                .picker
                .as_ref()
                .is_some_and(|picker| picker.kind == Kind::Projects),
            "attention" => {
                if fixture.id.starts_with("attention-badge-") {
                    app.navigation.screen == Screen::Graph
                        && app
                            .brand_actions
                            .iter()
                            .any(|(_, cmd)| *cmd == Command::Attention)
                } else {
                    app.attention_list.is_some()
                }
            }
            "attention-workbench" => {
                app.navigation.screen == Screen::Workbench && app.details.is_some()
            }
            view if view.starts_with("workbench-") => workbench_identity(&app, fixture),
            _ => false,
        },
    };
    let reached_state = match fixture.id {
        "session-list-loading" => app.picker.as_ref().is_some_and(|picker| picker.status.as_deref() == Some("Loading sessions...")),
        "session-list-error" => app.picker.as_ref().is_some_and(|picker| picker.status.as_deref() == Some("RAW list failure")),
        "session-delete-pending" => app.picker.as_ref().is_some_and(|picker| picker.status.as_deref() == Some("Deleting session...") && picker.delete_target.as_ref().is_some_and(|target| target.id == "old-session")) && !app.conversation_deletions.is_empty(),
        "session-delete-error" => app.picker.as_ref().is_some_and(|picker| picker.status.as_deref() == Some("RAW delete failure")) && app.conversation_deletions.is_empty(),
        "graph-empty" => app.view.tasks.is_empty(),
        "graph-compact" => width == 40 && height == 12 && !graph_inspector,
        "workbench-chat-empty" => app.input.text.is_empty() && app.navigation.focus == NavigationFocus::Composer,
        "decision-queue-head" => app
            .decision_queue()
            .first()
            .is_some_and(|head| head.id == decision_queue::QueueId::Question(42)),
        // The declared state is a head with another decision behind it: the
        // queue position the narrow head line has to keep.
        "decision-queue-12x5" => {
            app.decision_queue().len() == 2
                && app.decision_queue().first().is_some_and(|head| {
                    head.id == decision_queue::QueueId::Approval("approval-fixture-42".into())
                })
        }
        "interview-question" => app.view.interview_question.as_ref().is_some_and(|(_, question)| question.id == "scope-confirmation") && !app.view.user_decision,
        "interview-scope" => app.view.user_decision && app.view.scope_confirmation_summary.is_some(),
        "cli-approval" => app.decision_queue().first().is_some_and(|head| head.id == decision_queue::QueueId::Approval("approval-fixture-42".into())) && app.view.approvals.iter().any(|approval| approval.request == "approval-fixture-42" && approval.options.len() == 2),
        "flow-editor" => app.flow_editor.as_ref().is_some_and(|editor| matches!(&editor.mode, flow_editor::FlowEditMode::Edit { original_id } if original_id == "t1")),
        "graph-filters" => app.graph_filters.is_some(),
        "delete-confirmation" => app.picker.as_ref().is_some_and(|picker| picker.confirm_delete && picker.delete_target.as_ref().is_some_and(|item| item.id == "old-session")),
        "new-session" => app.picker.as_ref().is_some_and(|picker| picker.kind == Kind::Conversations),
        "new-session-composer" => app.navigation.focus == NavigationFocus::Composer
            && app.details.as_ref().is_some_and(|details| {
                details.editing
                    && details.drafts.borrow().get(&details.composer_key())
                        .is_some_and(|draft| draft.input.text.contains("new session"))
            }),
        "native-pty" => native_panel && native_fixture_state.0,
        "native-pty-empty-history" => !app.workbench_areas.terminal.is_empty() && app.details.as_ref().is_some_and(|details| details.selected_round == Some(0) && details.history_unavailable && !details.resume_round),
        "native-pty-error" => native_panel && native_fixture_state.2,
        "send-empty" => app.input.text.is_empty() && app.failed_send.is_none() && !app.sending,
        "send-pending" => app.sending && app.pending_send.is_some(),
        "send-error" => app.failed_send.is_some() && app.input.text.contains("Keep this draft"),
        "config-error" => app.config_editor.as_ref().is_some_and(|editor| editor.fields.iter().any(|field| field.error.is_some())),
        "help" => app.help == Some(Help::Graph),
        "plan-history-loading" => app.plan_history.as_ref().is_some_and(|browser| browser.loading),
        "plan-history-empty" => app.plan_history.as_ref().is_some_and(|browser| !browser.loading && browser.total == 0 && browser.error.is_none()),
        "plan-history-error" => app.plan_history.as_ref().is_some_and(|browser| browser.error.is_some()),
        "recovery-summary" => app.view.tasks.first().is_some_and(|task| task.status == "needs_user" && task.reason.is_some()) && agent_selected(&app, "worker:t4"),
        "recovery-integrated" => app.view.tasks.first().and_then(|task| task.integration.as_ref()).is_some_and(|value| value["outcome"] == "integrated") && agent_selected(&app, "worker:t4"),
        "unblock" | "unblock-manual-fix" => app.unblock.is_some(),
        "composer-attachment" => app.image_drafts.get(&app.active_conversation_key()).is_some_and(|paths| !paths.is_empty()),
        "composer-broadcast" | "composer-steer" | "composer-interrupt" => app.details.as_ref().is_some_and(|details| details.drafts.borrow().values().any(|draft| match fixture.id { "composer-broadcast" => draft.address.as_deref() == Some("all"), "composer-steer" => draft.mode == crate::lean::store::Delivery::Steer, _ => draft.mode == crate::lean::store::Delivery::Interrupt })),
        "workbench-tab-conversation" => app.navigation.presentation().tab == WorkbenchTab::Conversation,
        "workbench-tab-checks" => app.navigation.presentation().tab == WorkbenchTab::Summary,
        "workbench-tab-diff" => app.navigation.presentation().tab == WorkbenchTab::Diff,
        "comment-editor" => app.editor.as_ref().is_some_and(|editor| editor.target == "task:t1"),
        "reject-reason-editor" => app.editor.as_ref().is_some_and(|editor| editor.target.starts_with("reject:")),
        "recovery-guidance-editor" => app.editor.as_ref().is_some_and(|editor| editor.target.starts_with("recovery:")),
        "palette" => app.picker.as_ref().is_some_and(|picker| picker.kind == Kind::Rigor),
        "palette-projects" => app.picker.as_ref().is_some_and(|picker| picker.kind == Kind::Projects),
        "palette-sessions" => app.picker.as_ref().is_some_and(|picker| picker.kind == Kind::Conversations),
        "palette-agents" => app.picker.as_ref().is_some_and(|picker| picker.kind == Kind::Agents),
        "palette-recipients" => app.picker.as_ref().is_some_and(|picker| picker.kind == Kind::Recipients),
        "palette-history" => app.picker.as_ref().is_some_and(|picker| picker.kind == Kind::History),
        "rigor-small-change" => app.view.team == Some(crate::lean::tasks::Team::SmallChange) && app.picker.as_ref().is_some_and(|picker| picker.kind == Kind::Rigor),
        "rigor-feature" => app.view.team == Some(crate::lean::tasks::Team::Feature) && app.picker.as_ref().is_some_and(|picker| picker.kind == Kind::Rigor),
        "rigor-refactoring" => app.view.team == Some(crate::lean::tasks::Team::Refactoring) && app.picker.as_ref().is_some_and(|picker| picker.kind == Kind::Rigor),
        "rigor-security" => app.view.team == Some(crate::lean::tasks::Team::SecurityFix) && app.picker.as_ref().is_some_and(|picker| picker.kind == Kind::Rigor),
        "rigor-code-review" => app.view.team == Some(crate::lean::tasks::Team::CodeReview) && app.picker.as_ref().is_some_and(|picker| picker.kind == Kind::Rigor),
        "rigor-no-quality-gates" => app.view.team == Some(crate::lean::tasks::Team::NoQualityGates) && app.picker.as_ref().is_some_and(|picker| picker.kind == Kind::Rigor),
        "rigor-research" => app.view.team == Some(crate::lean::tasks::Team::Research) && app.picker.as_ref().is_some_and(|picker| picker.kind == Kind::Rigor),
        "rigor-document" => app.view.team == Some(crate::lean::tasks::Team::Document) && app.picker.as_ref().is_some_and(|picker| picker.kind == Kind::Rigor),
        "plan-view" => app.plan_view.is_some() && !app.view.plan_doc.is_empty(),
        "plan-view-held" => app.is_held(InputOwner::Plan),
        "workbench-summary" => {
            !app.view.tasks.is_empty()
                && app.navigation.presentation().tab == WorkbenchTab::Summary
        }
        "workbench-agent" => !app.view.tasks.is_empty() && agent_selected(&app, "worker:t1"),
        "graph-ordinary" => !app.view.tasks.is_empty(),
        id if is_office_fixture(id) => office_reached_state(&app, id),
        _ => additional_state_reached(&app, fixture),
    };
    let reached_state = if fixture.state == "compact" && fixture.id != "graph-compact" {
        if fixture.id == "config-compact" {
            width == 12 && height == 5 && app.config_editor.is_some()
        } else if fixture.id == "attention-list-compact" {
            width == 12 && height == 5 && app.attention_list.is_some()
        } else {
            width == 40
                && height == 12
                && !app.workbench_areas.split
                && !app.workbench_areas.list_visible
                && workbench_identity(&app, fixture)
        }
    } else {
        reached_state
    };
    let rendered_text = cells
        .chunks(usize::from(width))
        .map(|row| {
            row.iter()
                .filter_map(|cell| cell["text"].as_str())
                .collect::<String>()
        })
        .collect::<Vec<_>>()
        .join(" ");
    let rendered_text = rendered_text
        // Scrollbars can fall between the wrapped lines of a status message.
        // They are chrome, rather than words in its visibility marker.
        .replace(['┃', '│', '#', '|'], " ")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    let state_marker_visible =
        state_marker(fixture.id, geometry).map(|marker| rendered_text.contains(marker));
    let mut record = json!({"schema":1,"fixture":fixture.id,"target":fixture.view,"view":fixture.view,"state":fixture.state,
        "geometry":geometry_id,
        "sample":format!("{}@{}",fixture.id,geometry_id),
        "name":format!("{}.{}.{}.{}.{}x{}",fixture.id,fixture.view,fixture.state,geometry_id,width,height),
        "width":width,"height":height,"cell_count":cells.len(),"cells":cells,
        "na_reason":na_reason,"native_panel":native_panel,
        "rendering_finding":rendering_finding(fixture,geometry),
        "flow_form_rect":fixture.view.eq("flow-editor").then(|| rendered_form_rect(&cells, " Flow")).flatten(),
        "panels":{"workbench_list_visible":app.workbench_areas.list_visible,
            "workbench_split":app.workbench_areas.split,
            "workbench_content":{"x":app.workbench_areas.content.x,"y":app.workbench_areas.content.y,"width":app.workbench_areas.content.width,"height":app.workbench_areas.content.height},
            "graph_inspector_rendered":graph_inspector,
            "diff_file_list_rendered":diff_file_list_rendered},
        "model_state":{"tasks":app.view.tasks.len(),"messages":app.view.messages.len(),"comments":app.view.comments.len(),
            "task_present":app.details.as_ref().map(|details| details.task.is_some()),
            "result_loading":app.details.as_ref().map(|details| details.result_loading.is_some()),
            "result_error":app.details.as_ref().and_then(|details| details.result_error.as_ref().map(|(_,error)|error.as_str())),
            "flow_sending":app.flow_editor.as_ref().map(|editor|editor.sending),
            "flow_error":app.flow_editor.as_ref().and_then(|editor|editor.error.as_deref()),
            "history_loading":app.plan_history.as_ref().map(|browser|browser.loading),
            "history_total":app.plan_history.as_ref().map(|browser|browser.total),
            "config_pending":app.config_editor.as_ref().map(|editor|editor.pending),
            "config_entry_fields":app.config_editor.as_ref().map(|editor|editor.fields.iter().filter(|field|matches!(field.path[0].as_str(),"providers"|"profiles")).count()),
            "config_editable_leaves":app.config_editor.as_ref().map(|editor|editor.fields.len()),
            "config_sections":app.config_editor.as_ref().map(|editor|editor.panel().sections.len())},
        "identity":{"screen":format!("{:?}",app.navigation.screen),"target":format!("{:?}",app.navigation.target),
            "details_key":app.details.as_ref().map(|details| details.key.as_str()),
            "details_tab":app.details.as_ref().map(|details| details.tab),
            "selected_round":app.details.as_ref().and_then(|details| details.selected_round)},
        "active_tab":format!("{:?}",app.navigation.presentation().tab),
        "workbench_header":workbench_header,
        "reached_view":reached_view,"reached_state":reached_state,"state_marker":state_marker(fixture.id, geometry),"state_marker_visible":state_marker_visible,
        "office":is_office_fixture(fixture.id),"office_view":app.office_view,
        "scene_tick":if is_office_fixture(fixture.id) { Some(app.tick) } else { None },
        "mode":if is_office_fixture(fixture.id) { Some(office_mode(fixture.id).id) } else { None },
        "pixels":if is_office_fixture(fixture.id) { Some(office_mode(fixture.id).pixels) } else { None },
        "color":if is_office_fixture(fixture.id) { Some(!office_mode(fixture.id).no_color) } else { None },
        "ascii":if is_office_fixture(fixture.id) { Some(office_mode(fixture.id).ascii) } else { None },
        "office_cards":if is_office_fixture(fixture.id) { Some(office_theme(fixture.id).office_cards()) } else { None },
        "frame":frame_count,
        "repeat_stable":if is_office_fixture(fixture.id) { Some(true) } else { None },
        "elapsed_inputs":is_office_fixture(fixture.id).then(|| office_elapsed_inputs(&app)),
        "sequence":if sequence.is_empty() { Value::Null } else { json!(sequence) },
        "decision_queue_head":app.decision_queue().first().map(|head| match &head.id {
            decision_queue::QueueId::Approval(request) => format!("approval:{request}"),
            decision_queue::QueueId::Question(event) => format!("question:{event}"),
            decision_queue::QueueId::Completion(_) => "completion".to_owned(),
            decision_queue::QueueId::Offer => "offer".to_owned(),
        }),"flow_editor":app.flow_editor.is_some(),
        "unblock":app.unblock.is_some(),
        "task_integration":app.view.tasks.first().and_then(|task| task.integration.clone())});
    if matches!(
        fixture.id,
        "session-list-loading"
            | "session-list-error"
            | "session-delete-pending"
            | "session-delete-error"
    ) {
        record["model_state"]["picker_status"] = json!(
            app.picker
                .as_ref()
                .and_then(|picker| picker.status.as_deref())
        );
        record["model_state"]["delete_target"] = json!(app.picker.as_ref().and_then(|picker| {
            picker
                .delete_target
                .as_ref()
                .map(|target| target.id.as_str())
        }));
        record["model_state"]["deletion_pending"] = json!(!app.conversation_deletions.is_empty());
    }
    record
}

/// The elapsed inputs the View actually holds, per agent.
fn office_elapsed_inputs(app: &App) -> Value {
    let agents = app
        .view
        .agents
        .iter()
        .map(|(key, agent)| {
            let inputs = json!({"busy_ms": agent.busy_ms, "started_ms": agent.started_ms});
            (key.clone(), inputs)
        })
        .collect::<serde_json::Map<_, _>>();
    json!({"tick": app.tick, "agents": agents})
}

fn office_task_status<'a>(app: &'a App, id: &str) -> Option<&'a str> {
    app.view
        .tasks
        .iter()
        .find(|task| task.id == id)
        .map(|task| task.status.as_str())
}

/// The View invariants an office fixture declares, independent of whether the
/// room or the classic cards painted it at this geometry.
fn office_reached_state(app: &App, id: &str) -> bool {
    if !app.office_view || !(OFFICE_TICK..=OFFICE_TICK + 2).contains(&app.tick) {
        return false;
    }
    let running = |key: &str| app.view.agents.get(key).is_some_and(|agent| agent.running);
    match id {
        "office-empty" => app.view.tasks.is_empty(),
        "office-idle" => app.view.tasks.is_empty() && app.view.idle && !running(ORCHESTRATOR),
        "office-initial" => {
            office_task_status(app, "first") == Some("queued") && !running(ORCHESTRATOR)
        }
        "office-single" => {
            office_task_status(app, "solo") == Some("working")
                && running("worker:solo")
                && app.selected == "worker:solo"
        }
        "office-sparse" => {
            app.view.tasks.len() == 2
                && app.view.tasks.iter().all(|task| task.depends_on.is_empty())
                && office_task_status(app, "alpha") == Some("working")
                && running("worker:alpha")
        }
        "office-team"
        | "office-resize"
        | "office-octant"
        | "office-ascii"
        | "office-no-color"
        | "office-below-minimal" => {
            office_task_status(app, "map") == Some("approved")
                && office_task_status(app, "office") == Some("working")
                && office_task_status(app, "checks") == Some("failed")
                && office_task_status(app, "docs") == Some("queued")
                && running("worker:office")
                && app.view.doing.get("worker:office") == Some(&Doing::Editing)
        }
        "office-review" => {
            office_task_status(app, "build") == Some("reviewing")
                && running("reviewer:build")
                && ["reviewer:build", "worker:build"].contains(&app.selected.as_str())
        }
        "office-waiting" => {
            office_task_status(app, "down") == Some("waiting")
                && app
                    .view
                    .tasks
                    .iter()
                    .find(|task| task.id == "down")
                    .is_some_and(|task| task.reason.is_some())
                && app.selected == "worker:down"
        }
        "office-blocked" => {
            office_task_status(app, "held") == Some("needs_user")
                && app.view.approvals.iter().any(|approval| {
                    approval.request == "approval-office-42" && approval.options.len() == 2
                })
        }
        "office-intervention" => {
            app.view.paused
                && office_task_status(app, "held") == Some("queued")
                && running("worker:held")
        }
        "office-failed" => {
            office_task_status(app, "broken") == Some("failed")
                && app
                    .view
                    .tasks
                    .iter()
                    .find(|task| task.id == "broken")
                    .is_some_and(|task| task.reason.is_some())
        }
        "office-completed" => {
            office_task_status(app, "one") == Some("approved")
                && office_task_status(app, "two") == Some("approved")
                && !running(ORCHESTRATOR)
        }
        "office-complex" => {
            app.view.tasks.len() == 7
                && office_task_status(app, "d") == Some("queued")
                && app
                    .view
                    .tasks
                    .iter()
                    .find(|task| task.id == "d")
                    .is_some_and(|task| task.depends_on.len() == 2)
                && running("worker:b")
                && running("worker:c")
        }
        "office-crowded" => {
            app.view.tasks.len() == 12
                && office_task_status(app, "crowd-7") == Some("failed")
                && app.selected == "worker:crowd-5"
        }
        "office-selected" => {
            office_task_status(app, "checks") == Some("failed") && app.selected == "worker:checks"
        }
        "office-focus" => {
            app.navigation.focus == NavigationFocus::Composer
                && app.selected == "worker:office"
                && app.input.text == OFFICE_DRAFT
                && office_task_status(app, "office") == Some("working")
        }
        "office-transition" => {
            office_task_status(app, "solo") == Some("approved")
                && !running("worker:solo")
                && !running("reviewer:solo")
                && !running(ORCHESTRATOR)
                && app.tick == OFFICE_TICK + 2
        }
        "office-expanded" => {
            app.graph_expanded.as_deref() == Some("worker:office")
                && app
                    .details
                    .as_ref()
                    .is_some_and(|details| details.key == "worker:office")
        }
        "office-menu" => app.agent_menu.is_some() && app.selected == "worker:office",
        "office-navigated" => {
            app.selected == "worker:map" && app.navigation.focus == NavigationFocus::Graph
        }
        _ => false,
    }
}

fn agent_selected(app: &App, key: &str) -> bool {
    matches!(&app.navigation.target, WorkbenchTarget::Agent(selected) if selected == key)
}

/// Whether the dock painted the queue head's own line: the label naming the
/// decision where the row has room for it, and the marker plus queue position
/// the narrow dock keeps when it cuts everything else. The head line replaced
/// the bordered modal title, so presence of its words — measured in the painted
/// buffer, never in a rectangle the dock never draws — is the contract.
fn head_line_reached(text: &str, waiting: usize) -> bool {
    text.contains("orchestrator question")
        || text.contains(&format!("1 of {waiting}"))
        || text.contains(&format!("? 1/{waiting}"))
}

fn assert_capture_contract(record: &Value, fixture: Fixture, geometry: Geometry) {
    if matches!(
        fixture.id,
        "session-list-loading"
            | "session-list-error"
            | "session-delete-pending"
            | "session-delete-error"
    ) {
        let expected = match fixture.id {
            "session-list-loading" => "Loading sessions...",
            "session-list-error" => "RAW list failure",
            "session-delete-pending" => "Deleting session...",
            _ => "RAW delete failure",
        };
        assert_eq!(record["model_state"]["picker_status"], expected);
        assert_eq!(
            record["model_state"]["deletion_pending"],
            fixture.id == "session-delete-pending"
        );
        assert_eq!(
            record["model_state"]["delete_target"],
            if fixture.id == "session-delete-pending" {
                json!("old-session")
            } else {
                Value::Null
            }
        );
    }
    let Geometry { id, width, height } = geometry;
    assert_eq!(record["na_reason"], json!(responsive_na(fixture, geometry)));
    assert_eq!(record["fixture"], fixture.id);
    assert_eq!(record["target"], fixture.view);
    assert_eq!(record["view"], fixture.view);
    assert_eq!(record["state"], fixture.state);
    assert_eq!(record["geometry"], id);
    assert_eq!(record["sample"], format!("{}@{}", fixture.id, id));
    for (index, cell) in record["cells"].as_array().unwrap().iter().enumerate() {
        assert_eq!(cell["x"], index % usize::from(width));
        assert_eq!(cell["y"], index / usize::from(width));
        for key in ["text", "fg", "bg", "modifiers"] {
            assert!(cell[key].is_string(), "cell {index} lacks {key}");
        }
    }
    assert!(!record["name"].as_str().unwrap().is_empty());
    assert!(record["na_reason"].is_null() || !record["na_reason"].as_str().unwrap().is_empty());
    assert_eq!(record["width"], width);
    assert_eq!(record["height"], height);
    assert_eq!(
        record["cell_count"],
        usize::from(width) * usize::from(height)
    );
    if is_office_fixture(fixture.id) {
        let mode = office_mode(fixture.id);
        assert_eq!(record["office_view"], true);
        assert_eq!(record["mode"], mode.id);
        assert_eq!(record["pixels"], mode.pixels);
        assert_eq!(record["color"], !mode.no_color);
        assert_eq!(record["ascii"], mode.ascii);
        assert_eq!(
            record["office_cards"],
            office_theme(fixture.id).office_cards()
        );
        assert_eq!(record["repeat_stable"], true);
        let agents = record["elapsed_inputs"]["agents"]
            .as_object()
            .expect("elapsed inputs per agent");
        assert_eq!(agents.is_empty(), fixture.id == "office-empty");
        for (key, agent) in agents {
            assert_eq!(agent["busy_ms"], 14_000, "{key} elapsed input");
            assert!(
                agent["started_ms"].is_null(),
                "{key} has a wall-clock start"
            );
        }
        assert!((OFFICE_TICK..=OFFICE_TICK + 2).contains(&record["scene_tick"].as_u64().unwrap()));
        let sequence = record["sequence"].as_array();
        let frames = office_frames(fixture, geometry).len();
        if frames > 1 {
            let sequence = sequence.expect("office sequence frames");
            assert_eq!(sequence.len(), frames);
            assert_eq!(record["frame"], frames);
            let each = |key: &str| {
                sequence
                    .iter()
                    .map(|frame| frame[key].as_str().unwrap())
                    .collect::<Vec<_>>()
            };
            if fixture.id == "office-navigated" {
                assert_eq!(
                    each("selected"),
                    [
                        "worker:office",
                        "worker:checks",
                        "worker:office",
                        "worker:map"
                    ]
                );
            }
            if fixture.id == "office-focus" {
                assert_eq!(each("focus"), ["Composer", "Graph", "Composer"]);
                assert_eq!(each("draft"), [OFFICE_DRAFT; 3]);
                assert_ne!(
                    sequence[0]["cells"], sequence[1]["cells"],
                    "focus paint at {width}x{height}"
                );
                assert_eq!(sequence[0]["cells"], sequence[2]["cells"]);
            }
            for (index, frame) in sequence.iter().enumerate() {
                assert_eq!(frame["frame"], index + 1);
                assert_eq!(frame["mode"], mode.id);
                assert_eq!(frame["pixels"], mode.pixels);
                let expected_tick = if fixture.id == "office-transition" {
                    OFFICE_TICK + index as u64
                } else {
                    OFFICE_TICK
                };
                assert_eq!(frame["tick"], expected_tick);
                let frame_width = frame["width"].as_u64().unwrap() as u16;
                let frame_height = frame["height"].as_u64().unwrap() as u16;
                assert_eq!(
                    frame["cells"].as_array().unwrap().len(),
                    usize::from(frame_width) * usize::from(frame_height)
                );
                for (cell_index, cell) in frame["cells"].as_array().unwrap().iter().enumerate() {
                    assert_eq!(cell["x"], cell_index % usize::from(frame_width));
                    assert_eq!(cell["y"], cell_index / usize::from(frame_width));
                }
            }
            assert_eq!(&sequence.last().unwrap()["cells"], &record["cells"]);
        } else {
            assert!(record["sequence"].is_null());
            assert_eq!(record["frame"], 1);
        }
    }
    if record["na_reason"].is_null() {
        assert!(
            record["reached_view"].as_bool().unwrap_or(false),
            "{} did not reach its actual view",
            fixture.id
        );
        assert!(
            record["reached_state"].as_bool().unwrap_or(false),
            "{} did not reach its declared state",
            fixture.id
        );
    }
    if matches!(fixture.id, "workbench-summary" | "new-session-composer")
        && record["na_reason"].is_null()
    {
        assert!(
            record["workbench_header"]
                .as_str()
                .is_some_and(|header| header.starts_with("> antislop")),
            "{} did not render the Workbench session header",
            fixture.id
        );
    }
    assert_eq!(
        record["cells"].as_array().unwrap().len(),
        usize::from(width) * usize::from(height)
    );
    if let Some(finding) = rendering_finding(fixture, geometry) {
        assert!(
            record["na_reason"].is_null(),
            "a production rendering limitation must not become N/A"
        );
        assert_eq!(record["rendering_finding"], finding);
        assert_eq!(
            record["state_marker_visible"], false,
            "remove the finding if the renderer now exposes its status"
        );
        if fixture.view == "flow-editor" {
            assert!(
                record["flow_form_rect"].is_object(),
                "finding lacks measured form rectangle"
            );
        }
    } else if record["na_reason"].is_null() && record["state_marker"].is_string() {
        assert_eq!(
            record["state_marker_visible"],
            true,
            "{} did not render {:?} at {}x{}: {}",
            fixture.id,
            record["state_marker"],
            width,
            height,
            record["cells"]
                .as_array()
                .unwrap()
                .iter()
                .filter_map(|cell| cell["text"].as_str())
                .collect::<String>()
        );
    }
    if matches!(
        fixture.id,
        "attention-badge-unavailable" | "attention-badge-stale"
    ) {
        let warning = Theme::from_env().warning();
        for cell in semantic_surface_cells(record, fixture).expect("painted badge") {
            assert_eq!(
                cell["fg"],
                color(warning.fg.unwrap_or(Color::Reset)),
                "{} badge foreground at {width}x{height}",
                fixture.id
            );
            assert!(
                cell["modifiers"]
                    .as_str()
                    .unwrap()
                    .contains(&format!("{:?}", warning.add_modifier))
                    || warning.add_modifier.is_empty(),
                "{} badge modifiers at {width}x{height}",
                fixture.id
            );
        }
    }
    match fixture.id {
        "flow-editor-waiting" => {
            assert_eq!(record["model_state"]["flow_sending"], true);
            assert!(record["model_state"]["flow_error"].is_null());
        }
        "flow-editor-error" => {
            assert_eq!(record["model_state"]["flow_sending"], false);
            assert_eq!(
                record["model_state"]["flow_error"],
                "Fixture flow update failed"
            );
        }
        "plan-history-loading" => assert_eq!(record["model_state"]["history_loading"], true),
        _ => {}
    }
    if fixture.id == "flow-editor-error" {
        let painted = record["cells"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|cell| cell["text"].as_str())
            .collect::<String>();
        assert!(
            painted.contains(if width == 12 {
                "Fixture"
            } else {
                "Fixture flow update failed"
            }),
            "the visible error label must accompany the actual cause"
        );
    }
    let geometry_id = geometry.id;
    let panels = &record["panels"];
    match geometry_id {
        "inspector-below-width"
        | "inspector-at-width"
        | "inspector-above-width"
        | "inspector-below-height"
        | "inspector-above-height" => {
            let expected = !matches!(
                geometry_id,
                "inspector-below-width" | "inspector-below-height"
            );
            assert_eq!(
                panels["graph_inspector_rendered"], expected,
                "inspector boundary must be checked against the rendered inspector panel"
            );
        }
        "list-below-width" | "list-at-width" | "list-above-width" | "list-below-height"
        | "list-above-height" => {
            let expected = width >= 120;
            assert_eq!(
                panels["workbench_list_visible"], expected,
                "Workbench list boundary must use the actual post-draw layout"
            );
        }
        "split-below-height" | "split-at-height" | "split-above-height" => {
            assert_eq!(
                panels["workbench_split"], false,
                "PTY uses its own tab at every viewport height"
            );
        }
        "diff-below-width" | "diff-at-width" | "diff-above-width" => {
            assert_eq!(
                panels["workbench_content"]["width"],
                width.saturating_sub(2),
                "diff threshold sample records the real content panel width"
            );
            assert_eq!(
                panels["diff_file_list_rendered"],
                geometry_id != "diff-below-width",
                "diff file-list threshold must be reached by the loaded real diff panel"
            );
        }
        _ => {}
    }
    let text = record["cells"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|cell| cell["text"].as_str())
        .collect::<String>();
    if fixture.id == "new-session-composer" && record["na_reason"].is_null() {
        let rendered = record["cells"]
            .as_array()
            .unwrap()
            .chunks(usize::from(width))
            .map(|row| {
                row.iter()
                    .filter_map(|cell| cell["text"].as_str())
                    .collect::<String>()
            })
            .collect::<Vec<_>>()
            .join(" ")
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ");
        assert!(
            rendered.contains("Describe the goal for this new session"),
            "new-session composer fixture text is absent from the {}x{} rendered buffer: {rendered:?}",
            width,
            height
        );
    }
    match fixture.id {
        "decision-queue-head" | "decision-queue-12x5" => {
            // The head line is the surface now, so what it must say is the
            // queue's own reading: which decision is at the head, in the dock's
            // words rather than a modal title that no longer exists.
            let question = fixture.id == "decision-queue-head";
            // The first sample queues one decision; the minimum-viewport sample
            // queues a second behind it so the head line has a position to keep.
            let waiting = usize::from(!question) + 1;
            assert_eq!(
                record["decision_queue_head"].as_str(),
                Some(if question {
                    "question:42"
                } else {
                    "approval:approval-fixture-42"
                }),
                "{} did not put its decision at the queue head",
                fixture.id
            );
            assert!(
                head_line_reached(&text, waiting) || record["na_reason"].is_string(),
                "{} painted no decision queue head line at {width}x{height}: {text:?}",
                fixture.id
            );
            // Where the row has room the head names the decision and the option
            // a confirm sends; a 12-column row keeps only the queue position,
            // which the state marker contract already requires.
            if width >= 80 {
                assert!(
                    text.contains("orchestrator question"),
                    "{} lost the label naming the queued decision at {width}x{height}: {text:?}",
                    fixture.id
                );
                assert!(
                    text.contains(if question {
                        "Include all listed views"
                    } else {
                        "Allow once"
                    }),
                    "{} lost the option a confirm sends at {width}x{height}: {text:?}",
                    fixture.id
                );
            }
        }
        "flow-editor" => {
            assert!(
                record["flow_editor"].as_bool().unwrap(),
                "flow editor fixture failed to reach the editor renderer"
            );
            assert!(
                text.contains("Flow Editor") || record["na_reason"].is_string(),
                "flow editor not reached"
            );
        }
        "unblock" => assert!(
            record["unblock"].as_bool().unwrap(),
            "stopped-task fixture failed to reach recovery actions"
        ),
        "recovery-integrated" => assert!(
            record["task_integration"]["outcome"] == "integrated",
            "integrated recovery state is not present in the task fixture"
        ),
        "workbench-tab-conversation" => {
            assert_eq!(record["active_tab"], "Conversation");
            if width >= 80 && height >= 24 {
                for message in [
                    "Capture dialogue t1",
                    "Capture comment belongs to t1",
                    "Capture result report verified",
                ] {
                    assert!(
                        text.contains(message),
                        "missing Conversation entry: {message}"
                    );
                }
            }
        }
        "workbench-tab-checks" => assert_eq!(record["active_tab"], "Summary"),
        "workbench-tab-diff" => {
            assert_eq!(record["active_tab"], "Diff");
            if height >= 30 {
                assert!(
                    text.contains("Please inspect"),
                    "split diff must retain its live PTY"
                );
            }
        }
        "cli-approval" => assert!(
            text.contains("Allow once") || record["na_reason"].is_string(),
            "CLI approval option never reached the queue head"
        ),
        "graph-filters" => assert!(
            text.contains("Graph filters") || record["na_reason"].is_string(),
            "filter overlay not reached"
        ),
        "delete-confirmation" => assert!(
            text.contains("delete") || record["na_reason"].is_string(),
            "delete confirmation not reached"
        ),
        "native-pty" if height >= 24 => {
            assert!(
                record["native_panel"].as_bool().unwrap(),
                "native panel routing was not reached"
            );
            assert!(
                text.contains("Please inspect"),
                "native PTY fixture content not reached at {width}x{height}: {text}"
            );
        }
        "native-pty-empty-history" if height >= 24 => {
            assert_eq!(record["identity"]["selected_round"], 0);
            assert!(
                text.contains("Historical PTY is read-only"),
                "missing historical PTY availability notice"
            );
            assert!(
                !text.contains("Please inspect"),
                "an unavailable historical PTY must not display live terminal cells"
            );
        }
        "native-pty-error" if height >= 24 => {
            assert!(
                record["native_panel"].as_bool().unwrap(),
                "failed native panel route was not reached"
            );
            assert!(
                text.contains("Fixture terminal attachment failed"),
                "native attachment failure state was not rendered"
            );
        }
        _ => {}
    }
    if record["na_reason"].is_null() {
        let visible = record["cells"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|cell| {
                cell["text"]
                    .as_str()
                    .is_some_and(|text| !text.trim().is_empty())
            })
            .collect::<Vec<_>>();
        assert!(
            !visible.is_empty(),
            "{} rendered no visible content at {width}x{height}",
            fixture.id
        );
        let theme = if is_office_fixture(fixture.id) {
            office_theme(fixture.id)
        } else {
            Theme::from_env()
        };
        let expected = expected_surface_style(fixture, &theme);
        let badge = matches!(
            fixture.id,
            "attention-badge-unavailable" | "attention-badge-stale"
        );
        let semantic_cells = semantic_surface_cells(record, fixture).filter(|_| !badge);
        let visible = semantic_cells.as_ref().unwrap_or(&visible);
        // A card is a filled surface: its blank cells carry the fill too.
        let filled: Vec<&Value> = record["cells"].as_array().unwrap().iter().collect();
        let visible = if semantic_cells.is_none() && filled_surface(&expected, &theme) {
            &filled
        } else {
            visible
        };
        if semantic_cells.is_some() {
            for cell in visible {
                assert_eq!(
                    cell["fg"],
                    color(expected.fg.unwrap_or(ratatui::style::Color::Reset)),
                    "{} semantic element foreground",
                    fixture.id
                );
                assert_eq!(
                    cell["bg"],
                    color(expected.bg.unwrap_or(ratatui::style::Color::Reset)),
                    "{} semantic element background",
                    fixture.id
                );
                assert_eq!(
                    cell["modifiers"],
                    format!("{:?}", expected.add_modifier),
                    "{} semantic element modifiers",
                    fixture.id
                );
            }
        }
        // A card surface is identified by its fill: states that show only dim,
        // accent or diff-coloured text on it have no plain-foreground cell.
        let card_surface = filled_surface(&expected, &theme);
        let expected_fg = expected
            .fg
            .filter(|_| !card_surface)
            .map(|color| format!("{color:?}"));
        let expected_bg = expected.bg.map(|color| format!("{color:?}"));
        let expected_modifiers = format!("{:?}", expected.add_modifier);
        let style_matches = |cell: &&Value| {
            if expected == ratatui::style::Style::default() {
                return cell["fg"] == "Reset"
                    && cell["bg"] == "Reset"
                    && cell["modifiers"] == "NONE";
            }
            expected_fg.as_ref().is_none_or(|fg| cell["fg"] == *fg)
                && expected_bg.as_ref().is_none_or(|bg| cell["bg"] == *bg)
                && (expected.add_modifier.is_empty()
                    || expected_modifiers.split(" | ").all(|modifier| {
                        cell["modifiers"].as_str().is_some_and(|actual| {
                            actual.split(" | ").any(|actual| actual == modifier)
                        })
                    }))
        };
        let expected_style_present = if semantic_cells.is_some() {
            visible.iter().all(style_matches)
        } else {
            visible.iter().any(style_matches)
        };
        let observed_styles = visible
            .iter()
            .map(|cell| {
                format!(
                    "fg={} bg={} modifiers={}",
                    cell["fg"].as_str().unwrap_or_default(),
                    cell["bg"].as_str().unwrap_or_default(),
                    cell["modifiers"].as_str().unwrap_or_default()
                )
            })
            .collect::<std::collections::BTreeSet<_>>();
        let observed_styles = observed_styles.into_iter().take(12).collect::<Vec<_>>();
        assert!(
            expected_style_present,
            "{} did not render its expected {:?} style at {width}x{height}; expected fg={expected_fg:?}, bg={expected_bg:?}, modifiers={expected_modifiers}; observed styles: {observed_styles:?}",
            fixture.id, expected
        );
    }
}

/// Select the painted semantic element, never unrelated document/native cells.
fn semantic_surface_cells(record: &Value, fixture: Fixture) -> Option<Vec<&Value>> {
    let cells = record["cells"].as_array().unwrap();
    if matches!(fixture.id, "flow-editor-empty" | "graph-filters") {
        let rect = if fixture.id == "graph-filters" {
            rendered_form_rect(cells, " Graph filters").expect("painted filter panel")
        } else {
            record["flow_form_rect"].clone()
        };
        let x = rect["x"].as_u64().expect("painted form x");
        let y = rect["y"].as_u64().expect("painted form y");
        return Some(vec![
            cells.iter().find(|c| c["x"] == x && c["y"] == y).unwrap(),
        ]);
    }
    let marker = match fixture.id {
        "flow-editor-waiting" => record["state_marker"].as_str().unwrap(),
        "flow-editor-error" => record["state_marker"].as_str().unwrap(),
        "unblock-error" => "Fixture worker process failed",
        "plan-history-loading" => "loading",
        "decision-queue-12x5" | "attention-badge-unavailable" | "attention-badge-stale" => {
            record["state_marker"].as_str().unwrap()
        }
        _ => return None,
    };
    let width = record["width"].as_u64().unwrap() as usize;
    for row in cells.chunks(width) {
        for start in 0..row.len() {
            let mut text = String::new();
            for end in start..row.len() {
                text.push_str(row[end]["text"].as_str().unwrap());
                if text == marker {
                    return Some(row[start..=end].iter().collect());
                }
                if !marker.starts_with(&text) {
                    break;
                }
            }
        }
    }
    panic!("{} lacks painted semantic marker {marker:?}", fixture.id);
}

fn expected_surface_style(fixture: Fixture, theme: &Theme) -> ratatui::style::Style {
    if fixture.id == "office-no-color" {
        // Drawn with a NO_COLOR theme, so every application cell is Reset;
        // the host Theme::from_env used for the contract must not leak color.
        return ratatui::style::Style::default();
    }
    if matches!(
        fixture.id,
        "palette-empty" | "new-session" | "workbench-chat-empty" | "send-pending" | "send-empty"
    ) {
        return theme.dim();
    }
    if matches!(
        fixture.id,
        "flow-editor-empty" | "flow-editor-waiting" | "flow-editor-error"
    ) {
        return match fixture.id {
            "flow-editor-waiting" => theme.accent(),
            "flow-editor-error" => theme.error(),
            _ => theme.separator(true),
        };
    }
    match fixture.view {
        // The dock's head line: an unbordered extension of the composer, with
        // the head painted in the decision colour on the background the dock
        // itself fills, rather than a card's border or fill.
        "decision-queue-head" | "cli-consent" => {
            let mut head = theme.decision();
            head.bg = theme.panel().bg;
            head
        }
        "questions-scope" => theme.title(),
        "composer" => theme.dim(),
        "flow-editor" => ratatui::style::Style::default()
            .add_modifier(ratatui::style::Modifier::BOLD | ratatui::style::Modifier::REVERSED),
        "filters" => theme.separator(true),
        "new-session" => theme.dim(),
        "palette"
        | "picker-projects"
        | "picker-sessions"
        | "picker-agents"
        | "picker-recipients"
        | "picker-history"
        | "rigor-picker"
        | "delete-confirmation" => theme.selected(),
        "unblock" => theme.error(),
        // The graph draws its cards on the flat canvas.
        "graph" => theme.text().bg(crate::lean::tui::theme::ayu::BG),
        "workbench"
        | "workbench-agent"
        | "workbench-chat"
        | "workbench-summary"
        | "workbench-conversation"
        | "workbench-checks"
        | "workbench-diff"
        | "session-native-pty" => theme.card(),
        "configuration" => theme.title(),
        // History navigation uses the same flat canvas as the plan shell.
        "plan-history" if fixture.id == "plan-history-loading" => {
            theme.overlay().patch(theme.accent())
        }
        "plan-history" => theme.accent(),
        "comment-editor" => theme.accent(),
        "plan" => theme.accent(),
        "help" => theme.title(),
        "attention" if fixture.id == "attention-badge-decision" => theme.decision(),
        "attention"
            if matches!(
                fixture.id,
                "attention-badge-unavailable" | "attention-badge-stale"
            ) =>
        {
            theme.warning()
        }
        "attention" if fixture.id == "attention-list-empty" => theme.title(),
        "attention" => theme.selected(),
        "attention-workbench" => theme.card(),
        other => panic!("no semantic style contract for fixture view {other}"),
    }
}

fn geometries_for(fixture: Fixture) -> Vec<Geometry> {
    let mut geometries = GEOMETRIES[..BASE_GEOMETRY_COUNT].to_vec();
    let boundary_prefix = match fixture.id {
        "graph-ordinary" => Some("inspector-"),
        "workbench-summary" => Some("list-"),
        "native-pty" => Some("split-"),
        "workbench-tab-diff" => Some("diff-"),
        _ => None,
    };
    if let Some(prefix) = boundary_prefix {
        geometries.extend(
            GEOMETRIES
                .iter()
                .copied()
                .filter(|geometry| geometry.id.starts_with(prefix)),
        );
    }
    if fixture.id == "office-below-minimal" {
        geometries.push(GEOMETRIES[GEOMETRIES.len() - 1]);
    }
    geometries
}

fn selected_samples() -> Vec<(Fixture, Geometry)> {
    let requested = std::env::var("ANTISLOP_CAPTURE_SELECT").ok();
    let all = FIXTURES
        .iter()
        .flat_map(|fixture| {
            geometries_for(*fixture)
                .into_iter()
                .map(|geometry| (*fixture, geometry))
        })
        .collect::<Vec<_>>();
    let Some(requested) = requested else {
        return all;
    };
    let mut selected = Vec::new();
    for key in requested
        .split(',')
        .map(str::trim)
        .filter(|key| !key.is_empty())
    {
        let (fixture_id, geometry_id) = key
            .split_once('@')
            .unwrap_or_else(|| panic!("capture selection must be fixture@geometry: {key}"));
        let fixture = FIXTURES
            .iter()
            .find(|fixture| fixture.id == fixture_id)
            .unwrap_or_else(|| panic!("unknown capture fixture in selection: {fixture_id}"));
        let geometry = geometries_for(*fixture)
            .into_iter()
            .find(|geometry| geometry.id == geometry_id)
            .unwrap_or_else(|| {
                panic!("geometry {geometry_id} is not applicable to fixture {fixture_id}")
            });
        assert!(
            !selected.iter().any(
                |(old_fixture, old_geometry): &(Fixture, Geometry)| old_fixture.id == fixture.id
                    && old_geometry.id == geometry.id
            ),
            "duplicate capture selection: {key}"
        );
        selected.push((*fixture, geometry));
    }
    assert!(
        !selected.is_empty(),
        "ANTISLOP_CAPTURE_SELECT selected no samples"
    );
    selected
}

const CATALOG_STATES: [&str; 6] = [
    "ordinary",
    "empty",
    "waiting",
    "error",
    "no_history",
    "compact",
];

/// Absence of a fixture never decides applicability. Each row describes the
/// surface's own model; child surfaces (tabs, PTY, composer) have their own rows.
fn semantic_na(catalog: usize, state: &str) -> Option<&'static str> {
    if state == "compact" && !matches!(catalog, 0..=5 | 7 | 20) {
        return Some(
            "Compact is a responsive geometry, not a separate data state of this surface. Its applicable data states are rendered at compact-40x12; responsive exclusions are recorded separately.",
        );
    }
    match (catalog, state) {
        (0, "no_history") => Some(
            "Graph projects the current task graph; retained conversation and historical plans belong to their own views.",
        ),
        (1, "waiting") => Some(
            "The shell owns target and layout only; operation waiting belongs to its tabs, composer, and terminal. This row does not alias a tab's loading state.",
        ),
        (2, "no_history") => Some(
            "Summary projects current status, recovery, and completion. Retained dialogue and historical diff availability belong to separate tabs.",
        ),
        (3, "empty") => Some(
            "The Conversation renderer defines an absent retained transcript as no_history, not an independently distinguishable empty state.",
        ),
        (4, "no_history") => {
            Some("Checks shows an empty state when no recorded checks are available.")
        }
        (6, "no_history") => Some(
            "No retained plan records is the existing empty history state; there is no distinct second no-history renderer.",
        ),
        (7, "no_history") => Some(
            "Configuration edits a current draft; historical session retention is not part of its model.",
        ),
        (8, "ordinary") => Some(
            "An open decision is intrinsically waiting for an answer; the settled state closes the decision rather than becoming an ordinary decision.",
        ),
        (8, "no_history") => Some(
            "The decision queue shows the decisions still open, not retained decision history.",
        ),
        (9, "no_history") => Some(
            "Composer owns an unsent draft and delivery status; retained conversation belongs to the Conversation tab.",
        ),
        (10, "waiting" | "error") => Some(
            "The comment/rejection/recovery text overlay owns target and input only; transport status is outside this Editor model.",
        ),
        (10, "no_history") => Some("An input editor does not own retained history."),
        (11, "empty") => Some(
            "A question or scope confirmation requires an actual question. An empty answer is part of the waiting fixture, not an empty question surface.",
        ),
        (11, "no_history") => {
            Some("Only the current unanswered question is displayed by the form.")
        }
        (12, "ordinary" | "empty" | "error" | "no_history") => Some(
            "The CLI consent card requires a pending approval and its choices. It owns no ordinary/empty/history or error state; a rejected answer is written on the dock's status line, which is the same row for every queued decision.",
        ),
        (13, "ordinary" | "empty" | "no_history") => Some(
            "Recovery actions require a concrete stopped task and await a choice. No task means no recovery surface; integrated results belong to Summary, not this dialog.",
        ),
        (14, "no_history") => {
            Some("Flow editor edits the current task contract, not retained history.")
        }
        (15, "no_history") => Some(
            "Session lists expose asynchronous fetch/deletion status, but no distinct history-availability flag. An empty history picker is the empty state.",
        ),
        (16, "empty" | "waiting" | "error" | "no_history") => Some(
            "Graph filters are a fixed set of local toggles; no empty collection, request lifecycle, or historical data is owned by this menu.",
        ),
        (17, "empty" | "waiting" | "error" | "no_history") => Some(
            "Contextual help is static local content selected by context, without an empty, asynchronous, or historical state.",
        ),
        (18, "ordinary" | "empty" | "error" | "no_history") => Some(
            "Delete confirmation exists only while waiting for a choice about a selected session; absence of a target closes it. It does not own deletion transport status.",
        ),
        (19, "waiting" | "error" | "no_history") => Some(
            "New session owns the initial goal draft before sending. Sending/errors belong to Message composer, and a new session has no retained history to lose.",
        ),
        (20, "no_history") => Some(
            "Attention lists only currently open items awaiting user action, not retained history.",
        ),
        _ => None,
    }
}

fn catalog_owns_fixture(catalog: usize, fixture: Fixture) -> bool {
    let views: &[&[&str]] = &[
        &["graph"],
        &[
            "workbench",
            "workbench-summary",
            "workbench-agent",
            "session-native-pty",
        ],
        &["workbench-summary"],
        &["workbench-conversation"],
        &["workbench-checks"],
        &["workbench-diff"],
        &["plan", "plan-history"],
        &["configuration"],
        &["decision-queue-head"],
        &["composer", "workbench-chat"],
        &["comment-editor"],
        &["questions-scope"],
        &["cli-consent"],
        &["unblock"],
        &["flow-editor"],
        &[
            "palette",
            "picker-projects",
            "picker-sessions",
            "picker-agents",
            "picker-recipients",
            "picker-history",
            "rigor-picker",
        ],
        &["filters"],
        &["help"],
        &["delete-confirmation"],
        &["new-session"],
        &["attention", "attention-workbench"],
    ];
    views[catalog].contains(&fixture.view)
}

fn combination_index(samples: &[(Fixture, Geometry)]) -> Vec<Value> {
    SECTION_2_CATALOG.iter().enumerate().flat_map(|(catalog, (view, ids))| {
        CATALOG_STATES.into_iter().flat_map(move |state| {
            let fixtures = FIXTURES.iter().filter(|fixture| ids.contains(&fixture.id) && fixture.state == state).collect::<Vec<_>>();
            assert!(fixtures.iter().all(|fixture| catalog_owns_fixture(catalog, **fixture)), "catalog {view} aliases another surface");
            let reason = semantic_na(catalog, state);
            assert_eq!(fixtures.is_empty(), reason.is_some(), "catalog {view}, state {state}: semantic policy and fixture registration disagree");
            GEOMETRIES[..BASE_GEOMETRY_COUNT].iter().map(move |geometry| {
                let captures = fixtures.iter().map(|fixture| {
                    let responsive = responsive_na(**fixture, *geometry);
                    let selected = samples.iter().any(|(f,g)| f.id == fixture.id && g == geometry);
                    json!({"fixture":fixture.id,"view":fixture.view,"state":fixture.state,
                        "sample":format!("{}@{}",fixture.id,geometry.id),
                        "status": if responsive.is_some() {"responsive_na"} else if !selected {"not_selected"} else if rendering_finding(**fixture,*geometry).is_some() {"captured_with_finding"} else {"captured"},
                        "reason":responsive,"rendering_finding":rendering_finding(**fixture,*geometry)})
                }).collect::<Vec<_>>();
                json!({"catalog":view,"state":state,"geometry":geometry.id,
                    "width":geometry.width,"height":geometry.height,"semantic_na":reason,"samples":captures})
            })
        })
    }).collect()
}

#[test]
fn fixture_contracts_reach_the_requested_views_and_export_full_buffers() {
    assert_eq!(SECTION_2_CATALOG.len(), 21);
    let fixture_ids = FIXTURES
        .iter()
        .map(|fixture| fixture.id)
        .collect::<std::collections::HashSet<_>>();
    let catalog_fixture_ids = SECTION_2_CATALOG
        .iter()
        .flat_map(|(_, fixture_ids)| fixture_ids.iter().copied())
        .collect::<std::collections::HashSet<_>>();
    assert!(
        catalog_fixture_ids
            .iter()
            .all(|id| fixture_ids.contains(id)),
        "catalog references an unregistered fixture"
    );
    assert!(
        fixture_ids
            .iter()
            .all(|id| catalog_fixture_ids.contains(id)),
        "fixture is omitted from the section 2 map"
    );
    let samples = selected_samples();
    assert_eq!(
        combination_index(&samples).len(),
        SECTION_2_CATALOG.len() * 6 * 6
    );
    for (fixture, geometry) in samples {
        let record = capture(fixture, geometry);
        assert_capture_contract(&record, fixture, geometry);
    }
}

#[test]
fn office_capture_sequences_are_reproducible_and_resize() {
    let transition = *FIXTURES
        .iter()
        .find(|fixture| fixture.id == "office-transition")
        .unwrap();
    let geometry = GEOMETRIES[5];
    let first = capture(transition, geometry);
    let second = capture(transition, geometry);
    assert_eq!(first["cells"], second["cells"]);
    assert_eq!(first["sequence"], second["sequence"]);
    let states = first["sequence"]
        .as_array()
        .unwrap()
        .iter()
        .map(|frame| frame["state"].as_str().unwrap())
        .collect::<Vec<_>>();
    assert_eq!(states, ["active", "review", "completed"]);

    let resize = *FIXTURES
        .iter()
        .find(|fixture| fixture.id == "office-resize")
        .unwrap();
    let first = capture(resize, geometry);
    let second = capture(resize, geometry);
    assert_eq!(first["cells"], second["cells"]);
    assert_eq!(first["sequence"], second["sequence"]);
    let frames = first["sequence"].as_array().unwrap();
    assert_eq!(frames.len(), 3);
    assert_eq!(frames[0]["geometry"], geometry.id);
    assert_eq!(frames[1]["geometry"], "shrink");
    assert_eq!(frames[2]["geometry"], geometry.id);
    assert_eq!(
        (frames[0]["width"].as_u64(), frames[0]["height"].as_u64()),
        (Some(160), Some(50))
    );
    assert_eq!(
        (frames[1]["width"].as_u64(), frames[1]["height"].as_u64()),
        (Some(40), Some(12))
    );
    assert_eq!(
        (frames[2]["width"].as_u64(), frames[2]["height"].as_u64()),
        (Some(160), Some(50))
    );
    assert_ne!(frames[0]["cells"], frames[1]["cells"]);
    assert_eq!(frames[2]["cells"], first["cells"]);

    // The shrink keeps the selection, and restoring returns to the same view.
    for geometry in &GEOMETRIES[..BASE_GEOMETRY_COUNT] {
        let record = capture(resize, *geometry);
        let frames = record["sequence"].as_array().unwrap();
        let (initial, restored) = (&frames[0], &frames[2]);
        assert_eq!(initial["selected"], "worker:office");
        assert_eq!(restored["selected"], "worker:office");
        for key in ["offset", "cells"] {
            assert_eq!(
                initial[key], restored[key],
                "restored {key} against initial at {}",
                geometry.id
            );
        }
        if geometry.width >= 80 {
            let painted = restored["cells"]
                .as_array()
                .unwrap()
                .iter()
                .filter_map(|cell| cell["text"].as_str())
                .collect::<String>();
            assert!(
                painted.contains("Draw the office"),
                "selected room left the restored view at {}",
                geometry.id
            );
        }
    }
}

/// The reversed cells of a rendered buffer as (x, y, text, modifiers), without
/// the mode badge that ends the last row.
fn reversed_cells(cells: &Value) -> Vec<(u64, u64, &str, &str)> {
    let cells = cells.as_array().unwrap();
    cells[..cells.len() - 3]
        .iter()
        .map(|cell| {
            (
                cell["x"].as_u64().unwrap(),
                cell["y"].as_u64().unwrap(),
                cell["text"].as_str().unwrap(),
                cell["modifiers"].as_str().unwrap(),
            )
        })
        .filter(|(.., modifiers)| modifiers.contains("REVERSED"))
        .collect()
}

#[test]
fn graph_scroll_markers_stay_out_of_the_dock_at_minimum_size() {
    let sample = |id: &str| {
        let fixture = *FIXTURES.iter().find(|fixture| fixture.id == id).unwrap();
        capture(fixture, GEOMETRIES[0])
    };
    let focus = sample("office-focus");
    let frames = focus["sequence"].as_array().unwrap();
    // The draft and the approval leave the graph no margin row; the graph
    // focus between the draft frames does, and keeps its marker there.
    let marker = vec![(6, 2, "↓", "BOLD | REVERSED")];
    for (frame, expected) in frames.iter().zip([vec![], marker, vec![]]) {
        assert_eq!(
            reversed_cells(&frame["cells"]),
            expected,
            "office-focus {}",
            frame["state"]
        );
    }
    assert_eq!(reversed_cells(&sample("office-blocked")["cells"]), []);
}

#[test]
fn graph_scroll_markers_stay_out_of_header_outcome_and_hidden_graph() {
    // (case, width, height, outcome row, full-width inspector, upper marker)
    for (case, width, height, outcome, inspector, upper) in [
        ("one-row header", 120, 16, false, false, false),
        ("outcome row", 80, 24, true, false, false),
        ("outcome under a tall header", 120, 40, true, false, false),
        ("full-width inspector", 80, 24, false, true, false),
        ("blank spacer", 80, 24, false, false, true),
        ("two-row header", 120, 40, false, false, true),
    ] {
        let _environment = OfficeEnvironment::new("office-crowded");
        let mut app = App::test_app();
        apply_fixture(&mut app, "office-crowded");
        if outcome {
            app.view.apply(
                &json!({"seq": 7, "kind": "session_action_result", "payload": {
                    "action": "create_pr",
                    "result": {"status": "succeeded", "summary": "x".repeat(120)}}}),
            );
            assert!(app.view.session_action_outcome().is_some(), "{case}");
        }
        let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
        let mut draw = |app: &mut App| {
            terminal.draw(|frame| app.draw(frame)).unwrap();
            buffer_cells(terminal.backend().buffer(), width, height)
        };
        draw(&mut app);
        app.offset.1 = 0;
        let top = draw(&mut app);
        let area = app.graph_area.unwrap();
        app.navigation.compact_secondary = inspector;
        // A few rows down hide the top of the graph and keep its end below.
        app.offset.1 = 9;
        let scrolled = draw(&mut app);
        let marker_x = u64::from(area.x + area.width / 2);
        let (above, below) = (u64::from(area.y - 1), u64::from(area.bottom()));
        let reversed = Value::from(scrolled.clone());
        let reversed = reversed_cells(&reversed);
        if inspector {
            assert!(app.graph_area.unwrap().is_empty(), "{case}");
            assert_eq!(reversed, [], "{case}");
        } else {
            assert_eq!(app.offset.1, 9, "{case} did not scroll");
            let mut expected = vec![(marker_x, below, "↓", "BOLD | REVERSED")];
            if upper {
                expected.insert(0, (marker_x, above, "↑", "BOLD | REVERSED"));
            }
            assert_eq!(reversed, expected, "{case}");
        }
        // Scrolling changes nothing above the graph but the marker's cell and
        // what is beside it; the summary goes with the graph.
        let rows_above = usize::from(width) * usize::from(area.y);
        for (before, after) in top.iter().zip(&scrolled).take(rows_above) {
            let beside = after["y"] == above && after["x"].as_u64() > Some(marker_x);
            if upper && after["x"] == marker_x && after["y"] == above {
                assert_eq!(before["text"], " ", "{case} marker replaced text");
            } else if !(upper && beside || inspector && after["y"] == above) {
                assert_eq!(before, after, "{case}");
            }
        }
    }
}

#[test]
fn office_modes_reach_the_painted_cells_and_are_released() {
    let sample = |id: &str| {
        let fixture = *FIXTURES.iter().find(|fixture| fixture.id == id).unwrap();
        capture(fixture, GEOMETRIES[5])["cells"].clone()
    };
    let every =
        |cells: &Value, holds: &dyn Fn(&Value) -> bool| cells.as_array().unwrap().iter().all(holds);
    let host = Theme::from_env();
    let quadrant = sample("office-team");
    // ASCII mode replaces chrome only. The failed agent's activity keeps the
    // ✗ it was reported with, which also marks it as failed.
    let is_ascii = |cell: &Value| {
        let text = cell["text"].as_str().unwrap();
        text.is_ascii() || text == "✗"
    };
    let is_plain = |cell: &Value| cell["fg"] == "Reset" && cell["bg"] == "Reset";
    assert!(!every(&quadrant, &is_ascii) && !every(&quadrant, &is_plain));
    assert_ne!(quadrant, sample("office-octant"));
    assert!(every(&sample("office-ascii"), &is_ascii));
    assert!(every(&sample("office-no-color"), &is_plain));
    let released = Theme::from_env();
    assert_eq!((host.color, host.ascii), (released.color, released.ascii));
}

#[test]
fn semantic_contracts_reject_corrupted_capture_evidence() {
    for id in [
        "session-list-loading",
        "session-list-error",
        "session-delete-pending",
        "session-delete-error",
    ] {
        let fixture = *FIXTURES.iter().find(|fixture| fixture.id == id).unwrap();
        let geometry = GEOMETRIES[2];
        let mut corrupted = capture(fixture, geometry);
        assert_capture_contract(&corrupted, fixture, geometry);
        corrupted["model_state"]["picker_status"] = json!("invented status");
        assert!(
            std::panic::catch_unwind(|| assert_capture_contract(&corrupted, fixture, geometry))
                .is_err()
        );
    }
    let fixture = *FIXTURES.iter().find(|f| f.id == "unblock-error").unwrap();
    let geometry = GEOMETRIES[1];
    let record = capture(fixture, geometry);
    assert_capture_contract(&record, fixture, geometry);
    let reject = |bad: Value| {
        assert!(
            std::panic::catch_unwind(|| assert_capture_contract(&bad, fixture, geometry)).is_err()
        );
    };
    // An unrelated correctly styled cell cannot rescue a warning-colored reason.
    let mut bad = record.clone();
    let coordinates = semantic_surface_cells(&record, fixture)
        .unwrap()
        .iter()
        .map(|c| (c["x"].clone(), c["y"].clone()))
        .collect::<Vec<_>>();
    for cell in bad["cells"].as_array_mut().unwrap() {
        if coordinates
            .iter()
            .any(|(x, y)| cell["x"] == *x && cell["y"] == *y)
        {
            cell["fg"] = json!("Rgb(255, 180, 84)");
            cell["modifiers"] = json!("NONE");
        }
    }
    let unrelated = bad["cells"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .find(|cell| {
            !coordinates
                .iter()
                .any(|(x, y)| cell["x"] == *x && cell["y"] == *y)
        })
        .unwrap();
    let error = Theme::from_env().error();
    unrelated["text"] = json!("X");
    unrelated["fg"] = json!(color(error.fg.unwrap_or(ratatui::style::Color::Reset)));
    unrelated["bg"] = json!("Reset");
    unrelated["modifiers"] = json!(format!("{:?}", error.add_modifier));
    reject(bad);
    for (key, value) in [
        ("reached_state", json!(false)),
        ("reached_view", json!(false)),
        ("state_marker_visible", json!(false)),
        ("width", json!(41)),
        ("target", json!("plan-history")),
        ("sample", json!("wrong@compact-40x12")),
        ("na_reason", json!("invented responsive exclusion")),
    ] {
        let mut bad = record.clone();
        bad[key] = value;
        reject(bad);
    }
    let mut bad = record.clone();
    bad["cells"].as_array_mut().unwrap().pop();
    reject(bad);
    // Even forged marker metadata cannot hide removal from the actual buffer.
    let mut bad = record.clone();
    for cell in bad["cells"].as_array_mut().unwrap() {
        if coordinates
            .iter()
            .any(|(x, y)| cell["x"] == *x && cell["y"] == *y)
        {
            cell["text"] = json!(" ");
        }
    }
    reject(bad);
    // The queue head at the 12x5 minimum is an asserted sample, not a skip: the
    // painted position is measured in the buffer, and an invented responsive
    // exclusion or a position the dock never painted is rejected.
    let queue = *FIXTURES
        .iter()
        .find(|f| f.id == "decision-queue-12x5")
        .unwrap();
    let minimum = GEOMETRIES[0];
    assert_eq!((minimum.width, minimum.height), (12, 5));
    let queue_record = capture(queue, minimum);
    assert_capture_contract(&queue_record, queue, minimum);
    assert!(
        queue_record["na_reason"].is_null(),
        "the queue head must be asserted at the minimum viewport, not marked not applicable"
    );
    let reject_queue = |bad: Value| {
        assert!(
            std::panic::catch_unwind(|| assert_capture_contract(&bad, queue, minimum)).is_err()
        );
    };
    let mut bad = queue_record.clone();
    bad["na_reason"] = json!("12x5 is the minimum terminal guard viewport");
    reject_queue(bad);
    for key in ["reached_view", "reached_state", "state_marker_visible"] {
        let mut bad = queue_record.clone();
        bad[key] = json!(false);
        reject_queue(bad);
    }
    let mut bad = queue_record.clone();
    bad["state_marker"] = json!("1/3");
    reject_queue(bad);
    let mut bad = queue_record.clone();
    let queue_cells = semantic_surface_cells(&queue_record, queue)
        .unwrap()
        .iter()
        .map(|cell| (cell["x"].clone(), cell["y"].clone()))
        .collect::<Vec<_>>();
    assert!(
        !queue_cells.is_empty(),
        "the 12x5 head line selected no painted semantic element"
    );
    for cell in bad["cells"].as_array_mut().unwrap() {
        if queue_cells
            .iter()
            .any(|(x, y)| cell["x"] == *x && cell["y"] == *y)
        {
            cell["text"] = json!(" ");
        }
    }
    reject_queue(bad);
}

/// Serialize one production buffer at a time; memory never holds the catalog's
/// complete cell tree. The wire format remains the original cells-v1 object.
struct RenderSamples<'a>(&'a [(Fixture, Geometry)]);

impl serde::Serialize for RenderSamples<'_> {
    fn serialize<S: serde::Serializer>(
        &self,
        serializer: S,
    ) -> std::result::Result<S::Ok, S::Error> {
        use serde::ser::SerializeSeq;
        let mut sequence = serializer.serialize_seq(Some(self.0.len()))?;
        for &(fixture, geometry) in self.0 {
            let record = capture(fixture, geometry);
            assert_capture_contract(&record, fixture, geometry);
            sequence.serialize_element(&record)?;
        }
        sequence.end()
    }
}

#[derive(serde::Serialize)]
struct RenderCatalog<'a> {
    format: &'static str,
    renders: RenderSamples<'a>,
    source: &'static str,
    states_note: &'static str,
}

#[test]
#[ignore = "writes a new durable capture run; set ANTISLOP_CAPTURE_DIR to a new directory"]
fn export_catalog() {
    let directory = std::env::var_os("ANTISLOP_CAPTURE_DIR")
        .expect("set ANTISLOP_CAPTURE_DIR to a new run directory");
    let path = Path::new(&directory);
    std::fs::create_dir(path).expect("capture output directory must not already exist");
    let samples = selected_samples();
    let combinations = combination_index(&samples);
    let mut file = BufWriter::new(
        std::fs::File::create(path.join("final-renders.json"))
            .expect("create final render catalog"),
    );
    serde_json::to_writer_pretty(&mut file, &RenderCatalog {
        format: "antislop-ratatui-testbackend-cells-v1",
        renders: RenderSamples(&samples),
        source: "App::draw on ratatui::Terminal<TestBackend>",
        states_note: "Fixture-level ordinary, empty, waiting, error, no_history, and compact states are separate real App fixtures where applicable. Office records pin scene ticks, elapsed inputs, pixel/mode identifiers, and repeated redraws; transition and resize records include every settled frame. Each record includes na_reason for unavailable responsive states or surfaces. PTY panels use deterministic native terminal snapshots; no CLI provider starts.",
    }).expect("serialize capture catalog");
    file.flush().expect("flush capture catalog");
    let mut manifest = BufWriter::new(
        std::fs::File::create(path.join("manifest.json")).expect("create capture manifest"),
    );
    serde_json::to_writer_pretty(
        &mut manifest,
        &json!({
            "format":"antislop-ratatui-testbackend-cells-v1",
            "source":"App::draw on ratatui::Terminal<TestBackend>",
            "schema":1,
            "combinations":combinations,
            "geometries":GEOMETRIES.iter().map(|g| json!({"id":g.id,"width":g.width,"height":g.height})).collect::<Vec<_>>(),
            "fixtures":FIXTURES.iter().map(|f| json!({"fixture":f.id,"view":f.view,"state":f.state,
                "mode":if is_office_fixture(f.id) { Some(office_mode(f.id).id) } else { None },
                "scene_tick":if is_office_fixture(f.id) { Some(OFFICE_TICK) } else { None }})).collect::<Vec<_>>(),
            "office_capture":{
                "canonical_mode":"quadrant",
                "representative_modes":["octant","ascii","no-color"],
                "transition_fixture":"office-transition",
                "resize_fixture":"office-resize",
                "fixed_agent_elapsed_inputs":{"busy_ms":14_000,"started_ms":null}
            },
            "section_2_catalog":SECTION_2_CATALOG.iter().map(|(view,fixtures)| json!({"view":view,"fixtures":fixtures})).collect::<Vec<_>>(),
            "geometry_applicability":[
                {"geometries":["inspector-below-width","inspector-at-width","inspector-above-width","inspector-below-height","inspector-above-height"],"fixtures":["graph-ordinary"],"not_applicable_reason":"The inspector threshold belongs to the Graph renderer; other targets have no graph inspector panel."},
                {"geometries":["list-below-width","list-at-width","list-above-width","list-below-height","list-above-height"],"fixtures":["workbench-summary"],"not_applicable_reason":"The 120-column target is the Workbench agent list; other surfaces do not render that list."},
                {"geometries":["split-below-height","split-at-height","split-above-height"],"fixtures":["native-pty"],"not_applicable_reason":"The split threshold is exercised by a session with a real native terminal panel; other surfaces do not own that panel."},
                {"geometries":["diff-below-width","diff-at-width","diff-above-width"],"fixtures":["workbench-tab-diff"],"not_applicable_reason":"The 90-column threshold applies to the loaded Workbench Diff content panel; other tabs have no changed-file list."},
                {"geometries":["below-minimal-11x4"],"fixtures":["office-below-minimal"],"not_applicable_reason":"The 11x4 sample intentionally exercises only the production minimum-terminal guard; full graph semantics are not applicable below 12x5."}
            ],
            "not_applicable":[
                {"item":"native OS clipboard integration","reason":"App::draw capture does not read or write the host clipboard; the clipboard is an external interaction surface, not a rendered view."},
                {"item":"external CLI broadcast/steer/interrupt execution","reason":"No CLI provider or daemon is started by a deterministic renderer capture. Rendered recipient and approval states are captured; transport behavior remains covered by existing tests."}
                ,{"item":"persisted manual repair and branch integration effects","reason":"The visible recovery choice, manual-fix selection, and integrated summary are separate captured App states. Applying them mutates daemon and worktree state, which is outside this render-only adapter."}
            ]
        }),
    ).expect("write capture manifest");
    manifest.flush().expect("flush capture manifest");
}

/// Card and panel surfaces are identified by their fill.
fn filled_surface(style: &ratatui::style::Style, theme: &Theme) -> bool {
    *style == theme.card()
}
