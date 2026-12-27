//! Who waits in front of a room, and who has not been heard of for long.

use super::*;
use crate::lean::store::now_ms;

const VIEWPORT: (u16, u16) = (118, 44);

/// The task `office` holds back `docs` and `print`; `checks` only `docs`.
fn waiting() -> View {
    let mut view = team();
    let mut print = view.tasks[3].clone();
    print.id = "print".into();
    print.depends_on = vec!["office".into()];
    view.tasks.push(print);
    view
}

/// `worker:office` has been silent for `minutes`.
fn quiet(view: &mut View, minutes: i64) {
    let since = now_ms() - minutes * 60_000 - 1_000;
    view.quiet_since.insert("worker:office".into(), since);
}

#[test]
fn a_queue_forms_where_more_wait_than_anywhere_else() {
    let mut view = waiting();
    assert_eq!(view.most_awaited(), Some(("office", 2)));
    let shown = text(&view, VIEWPORT, 0);
    assert_eq!(shown.matches("2 wait for this").count(), 1, "{shown}");
    // As many wait for another one: none of them stands out.
    view.tasks[4].depends_on.push("checks".into());
    assert_eq!(view.most_awaited(), None);
    assert!(!text(&view, VIEWPORT, 0).contains("wait for this"));
    // A single one is no queue, and nobody waits for what is done.
    let mut view = waiting();
    view.tasks[4].status = "cancelled".into();
    assert_eq!(view.most_awaited(), None);
    let mut view = waiting();
    view.tasks[1].status = "approved".into();
    assert_eq!(view.most_awaited(), None);
}

#[test]
fn nobody_stands_in_front_of_a_room_where_the_work_has_not_begun() {
    let mut view = waiting();
    view.agents.get_mut("worker:office").unwrap().running = false;
    set(&mut view, "office", "queued", false);
    assert_eq!(view.most_awaited(), Some(("office", 2)));
    let queue = |view: &View| {
        with_brief(view, "worker:office", |brief| {
            brief.queue(view.most_awaited())
        })
    };
    assert_eq!(queue(&view), 0);
    set(&mut view, "office", "working", true);
    assert_eq!(queue(&view), 2);
}

#[test]
fn an_agent_that_was_not_heard_of_for_long_dozes_and_asks_for_a_look() {
    let mut view = team();
    let look = |view: &View| {
        with_brief(view, "worker:office", |brief| {
            let standing = brief.standing(&office()).1.into_owned();
            (standing, brief.dozes())
        })
    };
    let usual = look(&view);
    let said = says(&view, "worker:office");
    quiet(&mut view, 9);
    assert_eq!(look(&view), usual, "models think for minutes");
    quiet(&mut view, 14);
    assert_eq!(look(&view), ("quiet for 14 min".into(), true));
    let asks = says(&view, "worker:office");
    assert_eq!(asks, "Am I stuck? Press t and look at my terminal.");
    assert_ne!(asks, said);
    // Whoever waits for a command of their own is awake.
    view.doing.insert("worker:office".into(), Doing::Running);
    assert_eq!(look(&view), ("quiet for 14 min".into(), false));
    let waits = says(&view, "worker:office");
    assert!(waits.starts_with("My command takes its time."), "{waits}");
    // Whoever is paused has nothing to show.
    view.paused = true;
    assert_ne!(look(&view).0, "quiet for 14 min");
    view.paused = false;
    // The checks of the project run without the agent.
    check(&mut view, running("./cargo.sh test", false));
    assert_ne!(look(&view).0, "quiet for 14 min");
    view.tasks[1].check = None;
    // It is over with the turn.
    view.agents.get_mut("worker:office").unwrap().running = false;
    assert_ne!(look(&view).0, "quiet for 14 min");
}
