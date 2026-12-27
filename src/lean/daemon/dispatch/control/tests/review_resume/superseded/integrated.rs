use super::*;

/// Each writer leaves its own line in the source; the repair of their conflict
/// waits for the release.
fn conflicting_writers(fixture: &Fixture) {
    let root = root(fixture);
    let cli = root.join("fake-codex");
    let script = format!(
        r#"#!/bin/sh
echo fresh >> '{root}/launches'
for prompt; do :; done
if [ -f source.txt ] && [ "$PWD" != '{root}/project' ]; then
  echo $$ > source.txt
fi
case "$prompt" in *'Integration conflict repair.'*)
  touch '{root}/repairing'
  while [ ! -f '{root}/release' ]; do sleep 0.01; done
  echo resolved > source.txt
esac
echo '{{"type":"thread.started","thread_id":"review"}}'
printf '%s\n' '{{"type":"item.completed","item":{{"type":"agent_message","text":"```verdict\n{{\"approved\":true,\"findings\":[]}}\n```"}}}}'
echo '{{"type":"turn.completed"}}'
"#,
        root = root.display()
    );
    std::fs::write(&cli, script).unwrap();
    interactive(&cli);
}

fn batch_specs() -> Vec<Value> {
    let mut last = writer_spec("integration");
    last["integration_batch"] = json!(true);
    last["depends_on"] = json!(["t1", "t2"]);
    vec![writer_spec("t1"), writer_spec("t2"), last]
}

/// Holds the final integration task whose conflict repair a forced stop cut off.
fn held_batch_repair() -> (Fixture, String) {
    let fixture = fixture(Team::NoQualityGates);
    commit_source(&fixture);
    conflicting_writers(&fixture);
    let plan = start_planned(&fixture, &batch_specs())[0].plan_id.clone();
    wait_for("the conflict repair did not start", || {
        root(&fixture).join("repairing").exists()
    });
    force_stop(&fixture);
    wait_for("stopped work did not settle", || !fixture.core.busy());
    (restart(fixture), plan)
}

/// A stop before the delivery is answered would hold the session for it.
fn delivered(fixture: &Fixture) {
    wait_for("the delivery was not answered", || {
        !events(fixture, "plan_report_replied").is_empty() && !fixture.core.busy()
    });
}

#[test]
fn a_repair_cut_off_by_a_forced_stop_runs_again_and_leaves_no_claim() {
    let (fixture, plan) = held_batch_repair();
    assert_eq!(claims(&fixture), ["turn", "repair"]);

    release(&fixture);
    continue_session(&fixture);
    delivered(&fixture);

    let integration = fixture.core.task(&plan, "integration").unwrap();
    assert_eq!(integration.status, "approved");
    let project = root(&fixture).join("project");
    let source = format!("{}:source.txt", integration.result.unwrap());
    let landed = git::git(&project, &["show", &source]).unwrap().stdout;
    assert_eq!(landed, b"resolved\n", "a producer was dropped unrepaired");
    assert!(claims(&fixture).is_empty(), "{:?}", claims(&fixture));
    assert_quiet_restart(fixture);
}
