//! What the drawn screen shows for requests that failed, wait or are refused.

use super::findings::{finding, listing, with};
use super::rendering::{lines, themed};
use super::*;
use crate::lean::tui::review::Finding;
use crate::lean::tui::theme::Theme;
use std::iter;
use std::sync::mpsc::channel;

fn show(app: &mut App, rows: Vec<Finding>) {
    *screen(app) = ReviewScreen {
        visible: true,
        ..listing(rows)
    };
}

fn drawn(app: &mut App, size: (u16, u16)) -> String {
    lines(app, size).join("\n")
}

fn fail(app: &mut App, reason: &str) {
    screen(app).apply(Reply::Findings(Err(reason.into())));
}

#[test]
fn a_failed_first_load_says_why_until_it_is_read_again() {
    let mut app = opened();
    show(&mut app, Vec::new());
    screen(&mut app).findings = Default::default();
    fail(&mut app, "daemon gone");
    app.key(key_press(KeyCode::Down));
    let text = drawn(&mut app, (80, 24));
    for part in ["daemon gone", "r reads the findings again", "r read again"] {
        assert!(text.contains(part), "{part:?} missing in\n{text}");
    }
    assert!(!text.contains("Reading the findings"), "{text}");
}

#[test]
fn a_stale_list_keeps_its_rows_under_the_reason() {
    let mut app = opened();
    show(&mut app, vec![finding(1, "R053", "high", "a.rs", 1)]);
    fail(&mut app, "daemon gone");
    app.key(key_press(KeyCode::Down));
    for size in [(80, 24), (12, 5)] {
        let text = drawn(&mut app, size);
        assert!(text.contains("daemon"), "{size:?}\n{text}");
        assert!(text.contains("a.rs:1"), "{size:?}\n{text}");
    }
}

#[test]
fn failing_and_left_keep_their_word_and_the_paths_line_up() {
    let rows = vec![
        with(
            finding(1, "R053", "critical", "a.rs", 1),
            "outcome",
            "failing",
        ),
        with(finding(2, "R053", "low", "b.rs", 2), "outcome", "left"),
        with(finding(3, "R053", "low", "c.rs", 3), "outcome", "fixing"),
    ];
    let mut app = opened();
    show(&mut app, rows);
    let narrow = themed(&mut app, (20, 9), Theme::new(true, false)).join("\n");
    assert!(narrow.contains("[ ]Cfaila.rs:1"), "{narrow}");
    assert!(narrow.contains("[ ]Lleftb.rs:2"), "{narrow}");
    assert!(narrow.contains("fixL c.rs:3"), "{narrow}");
    let wide = lines(&mut app, (80, 24));
    let column = |path: &str| {
        let row = wide.iter().find(|row| row.contains(path)).unwrap();
        row[..row.find(path).unwrap()].chars().count()
    };
    assert_eq!(column("a.rs:1"), column("b.rs:2"), "{wide:?}");
    assert_eq!(column("a.rs:1"), column("c.rs:3"), "{wide:?}");
    assert!(wide.join("\n").contains("a.rs:1  failing"), "{wide:?}");
}

fn marked_reply(updates: &UpdateReceiver, wait: Duration) -> bool {
    let replies = iter::from_fn(|| updates.recv_timeout(wait).ok());
    let mut marked = replies.filter(|update| {
        matches!(
            update,
            Update::Review {
                reply: Reply::Marked { .. },
                ..
            }
        )
    });
    marked.next().is_some()
}

#[test]
fn a_mark_leaves_after_the_ones_sent_before_it() {
    let (mut app, updates) = connected();
    open(&mut app);
    show(&mut app, vec![finding(1, "R053", "high", "a.rs", 1)]);
    let (release, held) = channel::<()>();
    app.mark_sender.run(move || {
        let _ = held.recv();
    });
    app.key(key_press(KeyCode::Char(' ')));
    assert!(!marked_reply(&updates, Duration::from_millis(200)));
    release.send(()).unwrap();
    assert!(marked_reply(&updates, Duration::from_secs(10)));
}
