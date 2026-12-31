#![cfg(unix)]

mod common;

#[path = "lean_tui_e2e/canvas.rs"]
mod canvas;
#[path = "lean_tui_e2e/decision_queue.rs"]
mod decision_queue;
#[path = "lean_tui_e2e/delivery_faults.rs"]
mod delivery_faults;
#[path = "lean_tui_e2e/diff.rs"]
mod diff;
#[path = "lean_tui_e2e/faults.rs"]
mod faults;
#[path = "lean_tui_e2e/flow.rs"]
mod flow;
#[path = "lean_tui_e2e/harness.rs"]
mod harness;
#[path = "lean_tui_e2e/modals.rs"]
mod modals;
#[path = "lean_tui_e2e/pickers.rs"]
mod pickers;
#[path = "lean_tui_e2e/plan.rs"]
mod plan;
#[path = "lean_tui_e2e/recovery.rs"]
mod recovery;
#[path = "lean_tui_e2e/review.rs"]
mod review;
#[path = "lean_tui_e2e/settings.rs"]
mod settings;
#[path = "lean_tui_e2e/support/mod.rs"]
mod support;
#[path = "lean_tui_e2e/workbench.rs"]
mod workbench;
