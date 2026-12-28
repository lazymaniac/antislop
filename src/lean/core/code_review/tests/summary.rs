//! The written summary is no input of the orchestrator.

use super::*;
use std::fs;

#[test]
fn a_shown_summary_is_nothing_the_orchestrator_has_to_answer() {
    let fixture = Fixture::new();
    fs::write(fixture.project.join("lib.rs"), "fn b() {}\n").unwrap();
    let scope = Scope::WorkingDiff;
    let resolved = resolve(&fixture.project, &scope).unwrap();
    let written = |_: &Job, part: &ReviewPart, _: &Desk| {
        let mut done = passed(part);
        done.text = (part.kind == PartKind::Summary).then(|| "One function.".into());
        Ok(done)
    };
    let core = &fixture.core;
    let conversation = &fixture.conversation;

    let how: (Choices, Dispatch) = (Choices::for_scope(&scope), Arc::new(written));
    core.start_code_review_with(conversation, &scope, &resolved, how)
        .unwrap();
    fixture.finished();

    let events = core.store.events_since(conversation, 0, 1000).unwrap();
    let shown = events.iter().find(|e| e.kind == "code_review_summary");
    assert_eq!(shown.unwrap().payload["report"], "One function.");
    assert_eq!(core.unanswered(conversation).unwrap(), None);
}
