use super::*;

struct Obstacle {
    reason: &'static str,
    cause: fn(&Fixture, &Legacy),
    remove: fn(&Fixture, &Legacy),
}

fn foreign_repository(fixture: &Fixture) -> PathBuf {
    let foreign = fixture.root.join("foreign");
    fs::create_dir_all(&foreign).unwrap();
    git::ok(&foreign, &["init", "--quiet", "-b", "main"]).unwrap();
    fs::write(foreign.join("data"), "foreign").unwrap();
    git::commit_all(&foreign, git::CommitPurpose::TestFixture).unwrap();
    foreign
}

fn aside(fixture: &Fixture) -> PathBuf {
    fixture.root.join("aside")
}

const OBSTACLES: &[Obstacle] = &[
    Obstacle {
        reason: "belongs to another repository",
        cause: |f, s| {
            let worktree = s.worktree(f, &s.digest);
            fs::rename(&worktree, aside(f)).unwrap();
            let foreign = foreign_repository(f);
            git::add_worktree(&foreign, &worktree, "theirs", "main").unwrap();
        },
        remove: |f, s| {
            let worktree = s.worktree(f, &s.digest);
            fs::remove_dir_all(&worktree).unwrap();
            fs::rename(aside(f), &worktree).unwrap();
        },
    },
    Obstacle {
        reason: "is a symlink",
        cause: |f, s| {
            let worktree = s.worktree(f, &s.digest);
            fs::rename(&worktree, aside(f)).unwrap();
            symlink(aside(f), &worktree).unwrap();
        },
        remove: |f, s| {
            let worktree = s.worktree(f, &s.digest);
            fs::remove_file(&worktree).unwrap();
            fs::rename(aside(f), &worktree).unwrap();
        },
    },
    Obstacle {
        reason: "is occupied",
        cause: |f, s| fs::create_dir(s.worktree(f, s.compact())).unwrap(),
        remove: |f, s| fs::remove_dir(s.worktree(f, s.compact())).unwrap(),
    },
    Obstacle {
        reason: "is occupied",
        cause: |f, s| fs::write(s.path(f, "session-branches", s.compact()), "theirs").unwrap(),
        remove: |f, s| fs::remove_file(s.path(f, "session-branches", s.compact())).unwrap(),
    },
    Obstacle {
        reason: "git worktree move",
        cause: |f, s| {
            let worktree = s.worktree(f, &s.digest);
            in_project(f, &["worktree", "lock", worktree.to_str().unwrap()]);
        },
        remove: |f, s| {
            let worktree = s.worktree(f, &s.digest);
            in_project(f, &["worktree", "unlock", worktree.to_str().unwrap()]);
        },
    },
    Obstacle {
        reason: "git worktree move",
        cause: |f, s| {
            let merge = s.path(f, "session-merges", &s.digest);
            fs::create_dir_all(merge.parent().unwrap()).unwrap();
            let merge = merge.to_str().unwrap();
            in_project(f, &["worktree", "add", "--quiet", "--detach", merge]);
            in_project(f, &["worktree", "lock", merge]);
        },
        remove: |f, s| {
            let merge = s.path(f, "session-merges", &s.digest);
            in_project(f, &["worktree", "unlock", merge.to_str().unwrap()]);
        },
    },
    Obstacle {
        reason: "git branch -m",
        cause: |f, s| {
            let nested = format!("{}/nested", s.new_branch());
            in_project(f, &["branch", &nested]);
        },
        remove: |f, s| {
            let nested = format!("{}/nested", s.new_branch());
            in_project(f, &["branch", "-D", &nested]);
        },
    },
];

#[test]
fn an_unsafe_session_keeps_its_names_and_reports_why() {
    for obstacle in OBSTACLES {
        let reason = obstacle.reason;
        let fixture = Fixture::new(1);
        let session = Legacy::first(&fixture);
        let work = session.work(&session.worktree(&fixture, &session.digest));
        (obstacle.cause)(&fixture, &session);
        let before = state_of(&fixture);

        let reports = fixture.migrate();

        assert_eq!(reports.len(), 1, "{reason}: {reports:?}");
        assert_eq!(
            reports[0].conversation.as_deref(),
            Some(session.conversation.as_str())
        );
        assert!(reports[0].text.contains(reason), "{}", reports[0].text);
        let kept: Vec<String> = state_of(&fixture)
            .into_iter()
            .filter(|line| !line.starts_with(&session.conversation))
            .filter(|line| !line.starts_with("branch:"))
            .collect();
        assert_eq!(kept, before, "{reason}");

        (obstacle.remove)(&fixture, &session);
        let reports = fixture.migrate();
        assert!(reports.is_empty(), "{reason}: {reports:?}");
        session.assert_moved(&fixture, &work, &session.new_branch());
    }
}

fn assert_kept_for_its_upstream(fixture: &Fixture, session: &Legacy, work: &[String], text: &str) {
    assert!(text.contains("has an upstream"), "{text}");
    assert!(text.contains(&session.branch));
    session.assert_moved(fixture, work, &session.branch);
    assert!(!git::branch_exists(&fixture.project, &session.new_branch()).unwrap());
    assert_eq!(
        session.started(fixture),
        std::slice::from_ref(&session.branch)
    );
}

#[test]
fn a_branch_with_an_upstream_keeps_its_name_while_the_directories_move() {
    let fixture = Fixture::new(1);
    let session = Legacy::first(&fixture);
    let work = session.work(&session.worktree(&fixture, &session.digest));
    in_project(
        &fixture,
        &["branch", "--set-upstream-to=main", &session.branch],
    );

    for start in 0..2 {
        let reports = fixture.migrate();

        assert_eq!(reports.len(), 1, "start {start}: {reports:?}");
        assert_kept_for_its_upstream(&fixture, &session, &work, &reports[0].text);
    }

    in_project(&fixture, &["branch", "--unset-upstream", &session.branch]);
    assert!(fixture.migrate().is_empty());
    session.assert_moved(&fixture, &work, &session.new_branch());
    assert_eq!(
        session.started(&fixture),
        [session.branch.clone(), session.new_branch()]
    );
}

#[test]
fn a_branch_checked_out_elsewhere_keeps_its_name() {
    let fixture = Fixture::new(1);
    let session = Legacy::first(&fixture);
    let worktree = session.worktree(&fixture, &session.digest);
    in_project(
        &fixture,
        &["worktree", "remove", "--force", worktree.to_str().unwrap()],
    );
    in_project(&fixture, &["checkout", "--quiet", &session.branch]);

    let reports = fixture.migrate();

    assert!(reports[0].text.contains("is checked out at"), "{reports:?}");
    assert_eq!(
        git::session_branch(&fixture.project).unwrap(),
        session.branch
    );
    assert_eq!(
        session.record(&fixture, session.compact())["branch"],
        session.branch
    );
}

#[test]
fn user_branches_are_never_renamed_by_their_name_alone() {
    let fixture = Fixture::new(1);
    let own = format!("antislop/session/mine-{}", fixture.conversation);
    let long = format!("feat/{}", "long-".repeat(20) + "name");
    for branch in [&own, &long] {
        in_project(&fixture, &["branch", branch]);
    }
    let session = Legacy::add(&fixture, &fixture.conversation, "feat/short-name");
    fixture
        .store()
        .append_event(
            &fixture.conversation,
            None,
            None,
            "session_started",
            &json!({"branch": long}),
        )
        .unwrap();
    let work = session.work(&session.worktree(&fixture, &session.digest));

    assert!(fixture.migrate().is_empty());

    session.assert_moved(&fixture, &work, "feat/short-name");
    for branch in [&own, &long] {
        assert!(git::branch_exists(&fixture.project, branch).unwrap());
    }
    assert_eq!(session_rows(&fixture).len(), 1);
}

#[test]
fn a_missing_ref_is_reported_and_no_branch_is_created() {
    let fixture = Fixture::new(1);
    let session = Legacy::first(&fixture);
    let worktree = session.worktree(&fixture, &session.digest);
    in_project(
        &fixture,
        &["worktree", "remove", "--force", worktree.to_str().unwrap()],
    );
    in_project(&fixture, &["branch", "-D", &session.branch]);
    let branches = git::branches(&fixture.project, "").unwrap();

    let reports = fixture.migrate();

    assert_eq!(reports.len(), 1, "{reports:?}");
    assert!(
        reports[0].text.contains("restore its Git ref"),
        "{}",
        reports[0].text
    );
    assert_eq!(git::branches(&fixture.project, "").unwrap(), branches);
    assert_eq!(
        session.record(&fixture, session.compact())["branch"],
        session.branch
    );

    in_project(&fixture, &["branch", &session.branch, &session.tip]);
    assert!(fixture.migrate().is_empty());
    assert_eq!(
        git::branches(&fixture.project, "antislop/").unwrap(),
        [session.new_branch()]
    );
}

#[test]
fn a_planned_branch_name_taken_by_someone_else_is_widened() {
    let fixture = Fixture::new(1);
    let session = Legacy::first(&fixture);
    let theirs = session.new_branch();
    assert!(fixture.run(NO_TIME).unwrap().len() == 1);
    in_project(&fixture, &["branch", &theirs]);

    assert!(fixture.migrate().is_empty());

    let wider = format!("antislop/session-{}", &session.digest[..16]);
    assert_eq!(
        git::ok(&fixture.project, &["rev-parse", &theirs]).unwrap(),
        fixture.commit
    );
    assert_eq!(
        git::ok(&fixture.project, &["rev-parse", &wider]).unwrap(),
        session.tip
    );
    assert_eq!(session.record(&fixture, session.compact())["branch"], wider);
}

#[test]
fn a_session_waiting_for_repair_is_skipped() {
    let fixture = Fixture::new(1);
    let session = Legacy::first(&fixture);
    let worktree = session.worktree(&fixture, &session.digest);
    let broken = fixture.root.join("broken");
    fs::create_dir(&broken).unwrap();
    fixture
        .store()
        .db()
        .execute(
            "INSERT INTO runtime_moves(former,current,done) VALUES(?1,?2,0)",
            [worktree.to_str().unwrap(), broken.to_str().unwrap()],
        )
        .unwrap();
    let work = session.work(&worktree);

    let reports = fixture.migrate();

    assert_eq!(reports.len(), 1, "{reports:?}");
    assert!(reports[0].text.contains("Git link repaired"));
    assert_eq!(session.work(&worktree), work);
    assert!(git::branch_exists(&fixture.project, &session.branch).unwrap());
    assert!(present(&session.path(&fixture, "session-branches", &session.digest)).unwrap());
}
