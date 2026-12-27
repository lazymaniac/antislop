use super::*;

fn release(fixture: &Fixture, session: &Legacy) {
    let worktree = session.worktree(fixture, &session.digest);
    in_project(
        fixture,
        &["worktree", "remove", "--force", worktree.to_str().unwrap()],
    );
    in_project(fixture, &["branch", "-D", &session.branch]);
    fixture
        .store()
        .append_event(
            &session.conversation,
            None,
            None,
            "session_completed",
            &json!({"branch": session.branch, "cleanup_complete": true}),
        )
        .unwrap();
}

#[test]
fn a_branch_name_used_again_moves_with_the_later_session() {
    let fixture = Fixture::new(1);
    let first = Legacy::add(&fixture, &fixture.conversation, LONG_BRANCH);
    release(&fixture, &first);
    let other = fixture
        .store()
        .create_conversation(fixture.project.to_str().unwrap())
        .unwrap()
        .id;
    let second = Legacy::add(&fixture, &other, LONG_BRANCH);
    let work = second.work(&second.worktree(&fixture, &second.digest));

    let reports = fixture.migrate();

    assert!(reports.is_empty(), "{reports:?}");
    second.assert_moved(&fixture, &work, &second.new_branch());
    assert_eq!(
        first.record(&fixture, first.compact())["branch"],
        first.branch
    );
    assert_eq!(
        git::branches(&fixture.project, "refactor/").unwrap(),
        [second.new_branch()]
    );
}

#[test]
fn a_failure_after_the_rename_is_not_reported_as_a_kept_name() {
    let fixture = Fixture::new(1);
    let session = Legacy::first(&fixture);
    let work = session.work(&session.worktree(&fixture, &session.digest));
    fixture
        .store()
        .db()
        .execute_batch(
            "CREATE TRIGGER block_started BEFORE INSERT ON events
             WHEN NEW.kind='session_started' BEGIN SELECT RAISE(ABORT,'blocked'); END",
        )
        .unwrap();

    let reports = fixture.migrate();

    assert_eq!(reports.len(), 1, "{reports:?}");
    let text = &reports[0].text;
    assert!(text.contains("could not finish renaming"), "{text}");
    assert!(!text.contains("keeps its name"), "{text}");
    session.assert_moved(&fixture, &work, &session.new_branch());

    fixture
        .store()
        .db()
        .execute_batch("DROP TRIGGER block_started")
        .unwrap();
    assert!(fixture.migrate().is_empty());
    assert_eq!(
        session.started(&fixture),
        [session.branch.clone(), session.new_branch()]
    );
}
