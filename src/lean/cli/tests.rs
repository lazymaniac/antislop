use super::*;
use serde_json::{Value, json};

fn test_tempdir() -> crate::test_resources::TestDir {
    crate::test_resources::tempdir()
}

#[test]
fn removed_trust_flag_is_rejected_without_a_compatibility_mode() {
    let error = ParsedArgs::parse(&["--trust".into()]).err().unwrap();
    assert!(error.to_string().contains("unknown option --trust"));
}

#[test]
fn parsing_the_options_creates_nothing() {
    let fixture = test_tempdir();
    let state = fixture.path().join("state");
    let arguments = ["--state", state.to_str().unwrap(), "hi"].map(str::to_owned);
    let options = Options::parse(&arguments).unwrap();
    assert_eq!(
        options.config,
        crate::lean::paths::shared_settings().unwrap()
    );
    assert_eq!(options.state.as_ref(), Some(&state));
    assert!(!state.exists());
    assert_eq!(options.message.as_deref(), Some("hi"));
}

#[test]
fn chat_says_where_the_findings_of_a_started_code_review_are() {
    let started = |moved_to: Value| {
        let event = json!({"kind":"code_review_started", "payload":{
            "scope":{"commit":"HEAD~1"},"note":"That commit.","review":"r","moved_to":moved_to}});
        presentation::describe(&event).unwrap()
    };
    let line = started(Value::Null);
    assert!(line.contains("commit `HEAD~1` started."), "{line}");
    assert!(line.contains("findings with /review"), "{line}");
    assert!(line.contains("written report without that list"), "{line}");
    let line = started(json!({"conversation":"s2","project":"/p"}));
    assert!(line.contains("started in a new session, s2."), "{line}");
}
