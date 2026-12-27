use super::*;
use std::time::SystemTime;

/// A task directory holding one cited and one uncited file.
fn task_files(fixture: &Fixture) -> PathBuf {
    let owner = fixture.state.join("task-state").join(&fixture.tasks[0]);
    for path in [owner.parent().unwrap(), &owner, &owner.join("g0")] {
        daemon::private_directory(path).unwrap();
    }
    for name in ["cited", "uncited"] {
        fs::write(owner.join("g0").join(name), name).unwrap();
    }
    owner
}

#[test]
fn a_file_cited_before_both_renames_survives_the_sweep() {
    let mut fixture = Fixture::new(1);
    fixture.legacy_writer(0, &fixture.long_name(0));
    let first = task_files(&fixture);
    rename_state(&mut fixture);

    fixture.migrate();

    let store = fixture.store();
    let task = store.task_by_id(&fixture.tasks[0]).unwrap().unwrap();
    let owner = fixture.state.join("task-state").join(&task.checkout);
    assert_eq!(store.former_paths(&owner).unwrap()[0], first);
    let citations = format!("See {}", first.join("g0/cited").display());
    let cutoff = SystemTime::now() + Duration::from_secs(5);
    let sweep =
        runtime::sweep_uncited(&store, &fixture.state, &task.id, &citations, cutoff).unwrap();
    assert_eq!(sweep.removed, [owner.join("g0/uncited")]);
    assert!(owner.join("g0/cited").is_file());
}
