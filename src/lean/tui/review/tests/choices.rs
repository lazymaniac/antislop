//! How many reviewers work and which severities they report: chosen on the form
//! before a review starts, and by keys while it runs.

use super::findings::{letter, named_review, press};
use super::*;
use crate::lean::code_review::{Choices, DEFAULT_REVIEWERS, Topic};

fn choices(reviewers: u32, trifles: bool) -> Choices {
    Choices {
        reviewers,
        trifles,
        topic: Topic::Everything,
    }
}

fn reviewing() -> ReviewScreen {
    let mut review = named_review();
    review.choices = Some(choices(4, false));
    ReviewScreen {
        held: Held::Review(review.into()),
        ..Default::default()
    }
}

#[test]
fn the_keys_change_how_a_review_goes_on() {
    let mut screen = reviewing();
    assert_eq!(letter(&mut screen, '+'), Act::Choose(choices(5, false)));
    // The next key builds on it without waiting for the daemon.
    assert_eq!(letter(&mut screen, '='), Act::Choose(choices(6, false)));
    assert_eq!(letter(&mut screen, '-'), Act::Choose(choices(5, false)));
    assert_eq!(letter(&mut screen, 's'), Act::Choose(choices(5, true)));
    assert_eq!(letter(&mut screen, 's'), Act::Choose(choices(5, false)));
}

#[test]
fn whoever_only_watches_changes_nothing() {
    let mut screen = reviewing();
    screen.observer = true;
    for key in ['+', '-', 's'] {
        assert_eq!(letter(&mut screen, key), Act::None);
    }
    assert!(screen.hint.is_some());
}

#[test]
fn the_form_starts_with_the_usual_choices_and_keeps_those_of_the_user() {
    let mut screen = ReviewScreen {
        held: Held::Nothing,
        ..Default::default()
    };
    assert_eq!(screen.form.choices(), choices(DEFAULT_REVIEWERS, false));

    press(&mut screen, KeyCode::Tab);
    assert_eq!(screen.form.focus, Some(Field::Topic));
    press(&mut screen, KeyCode::Tab);
    assert_eq!(screen.form.focus, Some(Field::Reviewers));
    press(&mut screen, KeyCode::Right);
    press(&mut screen, KeyCode::Tab);
    assert_eq!(screen.form.focus, Some(Field::Trifles));
    press(&mut screen, KeyCode::Left);
    assert_eq!(screen.form.choices(), choices(20, true));

    // Another kind of scope has other usual choices, but not other wishes.
    press(&mut screen, KeyCode::Right);
    screen.form.turn(false);
    assert_eq!(screen.form.choices(), choices(20, false));
}
