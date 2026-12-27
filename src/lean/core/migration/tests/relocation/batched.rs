use super::*;
use crate::lean::git::test_observation::{self, Counts};
use crate::lean::paths::project_identity;

type Checkouts = Vec<(PathBuf, Vec<String>)>;

/// Dirty checkouts of one repository under a renamed state directory, in repair order.
fn renamed(count: usize) -> (Fixture, Checkouts) {
    let mut fixture = Fixture::new(1);
    let names: Vec<_> = (0..count)
        .map(|number| format!("checkout-{number}"))
        .collect();
    let before: Vec<_> = names
        .iter()
        .map(|name| work(&dirty_checkout(&fixture, "worktrees", name)))
        .collect();
    rename_state(&mut fixture);
    let paths = names.iter().map(|name| fixture.worktree(name));
    let checkouts = paths.zip(before).collect();
    (fixture, checkouts)
}

/// Git commands of the repair alone: the run stops at the step of the last checkout.
fn repair_counts(count: usize, refusing: &[usize]) -> Counts {
    let (fixture, checkouts) = renamed(count);
    for &number in refusing {
        refuse_repair(&checkouts[number].0, true);
    }
    test_observation::take();
    assert!(fixture.run(stop_after(count + 1)).is_err());
    let counts = test_observation::take();
    assert_eq!(pending(&fixture).len(), refusing.len());
    counts
}

#[test]
fn repairs_of_one_repository_share_git_commands() {
    for count in [2, 7] {
        let clean = repair_counts(count, &[]);
        // identity, the repository for the worktree lock, repair and view
        // histories, then one status per checkout
        assert_eq!((clean.commands, clean.histories), (count + 4, 1));
        for refusing in [0, count / 2, count - 1] {
            let refused = repair_counts(count, &[refusing]);
            // status, and another repair with its lookup for the lock
            assert!(refused.commands <= clean.commands + 3, "{refused:?}");
            assert_eq!(refused.histories, 1);
        }
    }
    let two_refused = repair_counts(7, &[1, 4]);
    assert!(two_refused.commands <= 7 + 4 + 6, "{two_refused:?}");
}

fn repair_notices(reports: &[Report]) -> Vec<&str> {
    reports
        .iter()
        .map(|report| report.text.as_str())
        .filter(|text| text.contains("still needs its Git link repaired"))
        .collect()
}

#[test]
fn a_refused_checkout_does_not_hold_back_the_ones_after_it() {
    let (fixture, checkouts) = renamed(5);
    let (stuck, before) = &checkouts[1];
    refuse_repair(stuck, true);

    let reports = fixture.migrate();

    let notices = repair_notices(&reports);
    assert_eq!(notices.len(), 1, "{reports:?}");
    let notice = notices[0];
    assert!(notice.contains(stuck.to_str().unwrap()), "{notice}");
    assert!(notice.contains("Permission denied"), "{notice}");
    for (path, before) in checkouts.iter().filter(|(path, _)| path != stuck) {
        let name = path.file_name().unwrap().to_str().unwrap();
        assert!(!notice.contains(name), "{notice}");
        assert_checkout(path, before);
    }
    assert_eq!(pending(&fixture), [stuck.to_str().unwrap()]);
    assert_eq!(
        fixture.lines("SELECT repository FROM runtime_moves WHERE done=0"),
        [project_identity(&fixture.project).unwrap()]
    );
    refuse_repair(stuck, false);
    fixture.migrate();
    assert!(pending(&fixture).is_empty());
    assert_checkout(stuck, before);
}

#[test]
fn a_failed_identity_write_holds_back_only_its_checkout() {
    let (fixture, checkouts) = renamed(3);
    let (stuck, before) = &checkouts[0];
    let execute = |sql: &str| fixture.store().db().execute_batch(sql).unwrap();
    execute(
        "CREATE TRIGGER refuse_identity BEFORE UPDATE OF repository ON runtime_moves
         WHEN OLD.current LIKE '%/checkout-0'
         BEGIN SELECT RAISE(ABORT, 'identity write refused'); END",
    );

    let reports = fixture.migrate();

    let notices = repair_notices(&reports);
    assert_eq!(notices.len(), 1, "{reports:?}");
    assert!(notices[0].contains(stuck.to_str().unwrap()), "{reports:?}");
    assert!(notices[0].contains("identity write refused"), "{reports:?}");
    for (path, before) in &checkouts[1..] {
        assert_checkout(path, before);
    }
    assert_eq!(pending(&fixture), [stuck.to_str().unwrap()]);
    execute("DROP TRIGGER refuse_identity");
    fixture.migrate();
    assert!(pending(&fixture).is_empty());
    assert_checkout(stuck, before);
}

#[test]
fn a_damaged_bare_repository_stays_unknown() {
    let mut fixture = Fixture::new(1);
    let project = fixture.project.to_str().unwrap();
    git::ok(
        &fixture.root,
        &["clone", "--quiet", "--bare", project, "bare"],
    )
    .unwrap();
    let bare = fixture.root.join("bare");
    record_identity(&fixture, &bare);
    git::add_worktree(&bare, &fixture.worktree("there"), "there", &fixture.commit).unwrap();
    rename_state(&mut fixture);
    fs::rename(bare.join("objects"), fixture.root.join("objects")).unwrap();

    fixture.migrate();

    assert_eq!(pending(&fixture).len(), 1);
    assert!(!fixture.store().may_prune(&fixture.project));
}

#[test]
fn an_unavailable_repository_does_not_hold_back_another() {
    let mut fixture = Fixture::new(1);
    let here = work(&dirty_checkout(&fixture, "worktrees", "here"));
    let project = fixture.project.to_str().unwrap();
    git::ok(&fixture.root, &["clone", "--quiet", project, "other"]).unwrap();
    let other = fixture.root.join("other");
    record_identity(&fixture, &other);
    let there = fixture.worktree("there");
    git::add_worktree(&other, &there, "there", &fixture.commit).unwrap();
    Fixture::dirty(&there);
    let there = work(&there);
    let gone = fixture.root.join("gone");
    git::add_worktree(&fixture.project, &gone, "gone", &fixture.commit).unwrap();
    fs::remove_dir_all(&gone).unwrap();
    rename_state(&mut fixture);
    let away = fixture.root.join("away");
    fs::rename(other.join(".git"), &away).unwrap();
    let prunes = || {
        prune_worktrees(&fixture.store(), &fixture.project).unwrap();
        !git::is_registered_worktree(&fixture.project, &gone).unwrap()
    };

    fixture.migrate();

    assert_checkout(&fixture.worktree("here"), &here);
    let stuck = fixture.worktree("there");
    assert_eq!(pending(&fixture), [stuck.to_str().unwrap()]);
    assert!(!prunes(), "an unknown repository blocks pruning");
    fs::rename(&away, other.join(".git")).unwrap();
    fixture.migrate();
    assert_checkout(&stuck, &there);
    assert!(pending(&fixture).is_empty());
    assert!(prunes());
}
