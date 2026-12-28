//! How the listed rows are loaded, page by page, and what a failure keeps.

use super::findings::{finding, letter, listing, mixed, named_review, page, press};
use super::*;

fn read(request: u64) -> Reply {
    Reply::Read {
        request,
        result: Ok(Some(named_review())),
    }
}

/// A screen that asked for the first page.
fn loading() -> ReviewScreen {
    let mut screen = holding_nothing();
    assert_eq!(screen.apply(read(1)), Act::Load { after: (0, 0) });
    screen
}

#[test]
fn rows_are_loaded_after_the_last_listed_pair_one_request_at_a_time() {
    let mut screen = loading();
    assert_eq!(screen.apply(read(2)), Act::None, "one request is out");
    let rows = vec![finding(3, "R053", "high", "a.rs", 1)];
    let next = screen.apply(Reply::Findings(Ok(page(rows, false))));
    assert_eq!(next, Act::Load { after: (1, 3) });
}

#[test]
fn a_failed_page_keeps_the_pages_before_it_and_can_be_read_again() {
    let mut screen = loading();
    let rows = vec![finding(3, "R053", "high", "a.rs", 1)];
    let next = screen.apply(Reply::Findings(Ok(page(rows, true))));
    assert_eq!(next, Act::Load { after: (1, 3) });
    assert!(!screen.findings.listing.loaded);
    let failed = screen.apply(Reply::Findings(Err("daemon gone".into())));
    assert_eq!(failed, Act::None);
    press(&mut screen, KeyCode::Down);
    let listing = &screen.findings.listing;
    assert_eq!(listing.failed.as_deref(), Some("daemon gone"));
    assert_eq!(listing.rows.len(), 1);
    assert_eq!(letter(&mut screen, 'r'), Act::Load { after: (1, 3) });
    assert_eq!(screen.findings.listing.failed, None);
    assert_eq!(letter(&mut screen, 'r'), Act::None);
}

#[test]
fn a_load_without_news_leaves_the_index_alone() {
    let mut screen = listing(mixed());
    let known = screen.findings.listing.rows.clone();
    assert!(!screen.findings.listing.merge(page(known, false)));
    assert!(!screen.findings.listing.merge(page(Vec::new(), false)));
    let new = vec![finding(9, "R053", "low", "a.rs", 1)];
    assert!(screen.findings.listing.merge(page(new, false)));
}

fn holding_nothing() -> ReviewScreen {
    ReviewScreen {
        held: Held::Nothing,
        ..Default::default()
    }
}

#[test]
fn a_finding_that_was_asked_for_opens_once_it_is_listed_whatever_was_hidden() {
    let mut screen = loading();
    screen.findings.show_only_check("R260");
    screen.findings.show("f3".into());
    assert!(!screen.findings.detail.open);
    let rows = vec![
        finding(2, "R260", "low", "a.rs", 1),
        finding(3, "R053", "high", "a.rs", 1),
    ];
    let id = rows[1].id.clone();
    screen.findings.show(id.clone());

    screen.apply(Reply::Findings(Ok(page(rows, false))));

    assert!(screen.findings.detail.open);
    assert_eq!(screen.findings.current().map(|row| &row.id), Some(&id));
    assert!(!screen.findings.waits_for(&id));
}
