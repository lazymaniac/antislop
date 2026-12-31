//! The security review: how it is opened, prepared and shown.

use super::rendering::lines;
use super::typed::submit;
use super::*;
use crate::lean::code_review::{Scope, Topic};
use std::time::Instant;

const LATER: Duration = Duration::from_secs(5);

fn holding(topic: &str, state: &str) -> ReviewInfo {
    let choices = json!({"reviewers": 4, "trifles": true, "topic": topic});
    let mut review = review_info(state, 0);
    review.choices = serde_json::from_value(choices).unwrap();
    review
}

/// The command typed into a session whose review is not read yet.
fn asked() -> App {
    let mut app = test_app();
    submit(&mut app, "/security-review");
    app
}

fn is_checking(app: &mut App) -> bool {
    matches!(screen(app).check, ScopeCheck::Checking(_))
}

#[test]
fn the_command_checks_the_whole_project_for_a_security_review() {
    let mut app = asked();
    assert!(app.review_visible() && app.input.is_empty() && !app.sending);
    assert!(!is_checking(&mut app), "the session may hold a review");

    read(&mut app, None);

    assert!(is_checking(&mut app));
    let form = &screen(&mut app).form;
    assert_eq!(
        (form.scope(), form.topic),
        (Scope::Project, Topic::Security)
    );
    assert!(form.choices().trifles, "every outdated dependency counts");
    let drawn = lines(&mut app, (120, 20)).join("\n");
    for expected in [
        "Security review / scope",
        "Looks for",
        "Every file of the project.",
    ] {
        assert!(drawn.contains(expected), "{expected:?} missing in\n{drawn}");
    }
}

#[test]
fn a_held_enter_does_not_start_what_the_command_checked() {
    let mut app = asked();
    read(&mut app, None);
    let ScopeCheck::Checking(request) = screen(&mut app).check else {
        panic!("the command did not check the scope");
    };
    let result = Ok(preview());
    screen(&mut app).apply(Reply::Checked { request, result });
    let enter = key_press(KeyCode::Enter);
    let now = Instant::now();
    assert_eq!(screen(&mut app).key(enter, now, false), Act::None);
    let started = screen(&mut app).key(enter, now + LATER, false);
    let Act::Start { choices, .. } = started else {
        panic!("{started:?}");
    };
    assert_eq!(choices.topic, Topic::Security);
}

#[test]
fn the_command_shows_the_security_review_that_the_session_holds() {
    let mut app = asked();
    read(&mut app, Some(holding("both", "complete")));
    assert!(
        !screen(&mut app).on_scope_step(),
        "it asked about security too"
    );

    let mut app = asked();
    read(&mut app, Some(holding("security", "complete")));
    assert!(!screen(&mut app).on_scope_step());
    let drawn = lines(&mut app, (120, 20)).join("\n");
    assert!(drawn.contains("Security review / project"), "{drawn}");

    // Another one of its kind.
    screen(&mut app).key(key_press(KeyCode::Char('n')), Instant::now(), false);
    assert!(screen(&mut app).on_scope_step());
    assert_eq!(screen(&mut app).form.topic, Topic::Security);
}

#[test]
fn a_finished_code_review_gives_way_and_a_running_one_stays() {
    for (state, gives_way) in [("complete", true), ("running", false)] {
        let mut app = asked();
        read(&mut app, Some(holding("everything", state)));
        assert_eq!(screen(&mut app).on_scope_step(), gives_way, "{state}");
        assert_eq!(is_checking(&mut app), gives_way, "{state}");
    }
}

#[test]
fn another_topic_needs_another_check() {
    let mut held = ReviewScreen {
        held: Held::Nothing,
        check: ScopeCheck::Checked(Box::new(preview())),
        ..Default::default()
    };
    held.form.focus = Some(Field::Topic);
    held.key(key_press(KeyCode::Right), Instant::now(), false);
    assert_eq!(held.form.topic, Topic::Security);
    assert_eq!(held.check, ScopeCheck::Unchecked);
    let act = held.key(key_press(KeyCode::Enter), Instant::now(), false);
    let Act::Check { topic, .. } = act else {
        panic!("{act:?}");
    };
    assert_eq!(topic, Topic::Security);
}

#[test]
fn quality_and_security_are_chosen_together() {
    let mut app = asked();
    read(&mut app, None);
    let form = &mut screen(&mut app).form;
    form.choose(Field::Topic, false);
    assert_eq!(form.topic, Topic::Both);
    assert!(
        !form.choices().trifles,
        "a whole project would bury the rest"
    );
    let drawn = lines(&mut app, (120, 20)).join("\n");
    for expected in ["Quality and security review", "Both in one review."] {
        assert!(drawn.contains(expected), "{expected:?} missing in\n{drawn}");
    }
}
