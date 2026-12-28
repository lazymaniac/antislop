//! The size of the pixels of the office is chosen by hand and kept.

use super::*;
use crate::lean::preferences::Kept;

#[test]
fn the_pixels_are_switched_by_hand_and_stay_so() {
    let config = tempfile::tempdir().unwrap();
    let start = || {
        let mut app = App::test_app();
        app.keep_preferences(Kept::at(config.path()));
        app
    };
    let mut app = start();
    assert_eq!(app.fine_pixels, None, "the terminal decides");

    app.run_workflow(Command::ToggleFinePixels);
    let chosen = app.fine_pixels.unwrap();
    assert_eq!(start().fine_pixels, Some(chosen));

    app.run_workflow(Command::ToggleFinePixels);
    assert_eq!(start().fine_pixels, Some(!chosen));
    let words = if chosen { "coarse" } else { "fine" };
    let notice = app.notice.unwrap();
    assert!(notice.contains(words), "{notice}");
}
