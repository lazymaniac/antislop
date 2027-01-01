mod app;
mod badge;
mod choices;
mod coverage;
mod coverage_drawn;
mod coverage_files;
mod coverage_rows;
mod coverage_run;
mod findings;
mod findings_loading;
mod findings_marks;
mod findings_panes;
mod findings_replies;
mod findings_view;
mod fix;
mod fix_batches;
mod fix_confirm;
mod fix_drawn;
mod fix_rounds;
mod fix_rows;
mod fix_session;
mod over;
mod rendering;
mod requested;
mod security;
mod shortcut;
mod start;
mod state;
mod suggest;
mod tap;
mod typed;

use super::{Act, Held, Preview, Reply, ReviewInfo, ReviewScreen, ScopeCheck};
use crate::lean::tui::review::Field;
use crate::lean::tui::tests::{key_press, test_app};
use crate::lean::tui::{App, Client, Update, UpdateReceiver};
use crossterm::event::{KeyCode, KeyModifiers};
use serde_json::json;
use std::iter;
use std::path::Path;
use std::time::Duration;

fn preview() -> Preview {
    serde_json::from_value(json!({
        "commit": "4f1c2ab0000000", "files": 142, "lines": 48_210,
        "paths": ["src/zażółć/👩‍💻/pointer.rs"],
        "uncommitted": 3, "new": 1,
        "skipped": [{"path": "src/old.bin", "reason": "permission denied", "unreadable": true}],
        "checks": {"size": 5, "command": 2, "risk": 89, "hygiene": 5, "gate": 3},
        "switched_off": []
    }))
    .unwrap()
}

fn review_info(state: &str, marked: u64) -> ReviewInfo {
    serde_json::from_value(json!({
        "scope": "project", "state": state, "reason": null, "marked": marked,
        "results": [{"check": "R053", "status": "passed",
                     "findings": {"open": 2, "note": 1}},
                    {"check": "R054", "status": "not_reached", "findings": {}}],
        "files": 2, "skipped": 0, "unreadable": 0, "missing": 1
    }))
    .unwrap()
}

fn screen(app: &mut App) -> &mut ReviewScreen {
    app.review.as_mut().unwrap()
}

/// An app with the review screen open on the scope step of a session that
/// holds no review.
fn opened() -> App {
    let mut app = test_app();
    open(&mut app);
    app
}

fn open(app: &mut App) {
    app.open_code_review();
    screen(app).held = Held::Nothing;
}

/// The daemon answers a read of the screen.
fn read(app: &mut App, held: Option<ReviewInfo>) {
    let request = screen(app).next_read();
    app.apply_update(Update::Review {
        conversation: app.active_conversation_key(),
        reply: Reply::Read {
            request,
            result: Ok(held),
        },
    });
}

fn type_text(app: &mut App, text: &str) {
    for character in text.chars() {
        assert!(app.key(key_press(KeyCode::Char(character))));
    }
}

/// Chooses the path kind and focuses its field.
fn focus_path(app: &mut App) {
    app.key(key_press(KeyCode::Right));
    app.key(key_press(KeyCode::Tab));
}

fn path(app: &mut App) -> (String, usize) {
    let text = screen(app).form.text(Field::Path);
    (text.text.clone(), text.cursor)
}

/// An app whose requests answer on the returned channel.
fn connected() -> (App, UpdateReceiver) {
    App::test_app_with_client(Client::at(Path::new("/dev/null")))
}

fn notices(updates: &UpdateReceiver) -> usize {
    let wait = Duration::from_millis(400);
    let replies = iter::from_fn(|| updates.recv_timeout(wait).ok());
    replies
        .filter(|update| matches!(update, Update::Notice(_)))
        .count()
}
