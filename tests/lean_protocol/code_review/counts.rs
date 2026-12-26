//! The read-only numbers the review screen shows before and after a start.

use super::{Screen, commit, resolve, start};
use serde_json::{Value, json};

fn mark(screen: &Screen, conversation: &str, ids: &[Value], marked: bool) {
    screen.ok(
        json!({"op":"mark_findings","conversation":conversation,"ids":ids,
        "marked":marked}),
    );
}

#[test]
fn a_code_review_counts_its_marked_findings_also_after_a_restart() {
    let mut screen = Screen::new(|_| "true".into());
    let conversation = screen.session();
    start(&screen, &conversation);
    screen.ended(&conversation);
    assert_eq!(screen.review(&conversation)["marked"], 0);

    let findings = screen.findings(&conversation, 500);
    let ids: Vec<Value> = findings[..3].iter().map(|row| row["id"].clone()).collect();
    mark(&screen, &conversation, &ids, true);
    assert_eq!(screen.review(&conversation)["marked"], 3);
    mark(&screen, &conversation, &ids[..1], false);
    assert_eq!(screen.review(&conversation)["marked"], 2);

    screen.restart();
    assert_eq!(screen.review(&conversation)["marked"], 2);
}

/// One changed, one new and one deleted file beside the committed ones.
fn change_the_project(screen: &Screen) {
    let path = |name: &str| screen.project.join(name);
    std::fs::write(path("src/locked.rs"), "fn changed() {}\n").unwrap();
    std::fs::write(path("new.rs"), "fn new() {}\n").unwrap();
    std::fs::remove_file(path("src/spaces.rs")).unwrap();
}

fn pending(preview: &Value) -> (&Value, &Value) {
    (&preview["uncommitted"], &preview["new"])
}

#[test]
fn a_preview_names_its_files_and_counts_the_uncommitted_ones_in_scope() {
    let screen = Screen::new(|_| "true".into());
    let conversation = screen.session();
    change_the_project(&screen);
    let preview = resolve(&screen, None, &conversation, json!("project"));
    assert_eq!(pending(&preview), (&json!(1), &json!(1)), "{preview}");
    assert_eq!(preview["paths"], json!(["new.rs", "src/locked.rs"]));
    assert_eq!(preview["files"], 2, "{preview}");

    let below = resolve(&screen, None, &conversation, json!({"paths":["src"]}));
    assert_eq!(pending(&below), (&json!(1), &json!(0)), "{below}");

    commit(&screen.project);
    let committed = resolve(&screen, None, &conversation, json!({"commit":"HEAD"}));
    assert_eq!(
        pending(&committed),
        (&Value::Null, &Value::Null),
        "{committed}"
    );
}

#[test]
fn a_preview_lists_a_limited_number_of_paths() {
    let screen = Screen::new(|_| "true".into());
    let conversation = screen.session();
    for number in 0..60 {
        let name = format!("src/file{number:02}.rs");
        std::fs::write(screen.project.join(name), "fn f() {}\n").unwrap();
    }
    let preview = resolve(&screen, None, &conversation, json!({"paths":["src"]}));
    assert_eq!(preview["paths"].as_array().unwrap().len(), 50, "{preview}");
    assert_eq!(preview["files"], 62, "{preview}");
}
