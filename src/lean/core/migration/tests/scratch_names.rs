use super::*;

#[test]
fn specifications_are_read_only_to_recognise_an_unowned_scratch_checkout() {
    let fixture = Fixture::new(1);
    let owned = legacy_base_name(&fixture.plan, "t1");
    fixture.add_checkout(&owned, &format!("antislop/combine-{owned}"));
    let identity = CheckoutIdentity::base(&fixture.plan, "t1");
    let request = NameRequest::new(Namespace::Checkout, &identity, Some("base"));
    runtime_names::register(&fixture.store(), &request, &owned, true).unwrap();
    // A specification id that is not UTF-8 makes any read of the ids fail.
    fixture
        .store()
        .db()
        .execute(
            "UPDATE tasks SET spec=CAST(x'7b226964223a22ff227d' AS TEXT)",
            [],
        )
        .unwrap();

    let reports = fixture.migrate();
    assert!(reports.is_empty(), "{reports:?}");

    let unowned = legacy_base_name(&fixture.plan, "gone");
    fs::create_dir_all(fixture.worktree(&unowned)).unwrap();
    let reports = fixture.migrate();
    assert_eq!(reports.len(), 1, "{reports:?}");
    assert!(reports[0].text.contains("could not register"));
}
