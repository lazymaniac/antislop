//! The trust of a repository, as a CLI asks about it below the main folder.
use super::*;
use crate::lean::PLANNER;

const REPOSITORY: &str =
    include_str!("../../../../../tests/fixtures/approvals/claude/trust_repository_live.txt");
const REPOSITORY_WRAPPED: &str = include_str!(
    "../../../../../tests/fixtures/approvals/claude/trust_repository_wrapped_live.txt"
);
const REPOSITORY_SUBFOLDER: &str = include_str!(
    "../../../../../tests/fixtures/approvals/claude/trust_repository_subfolder_live.txt"
);

/// Settles the dialog for an agent working in `opened`, which only the user
/// can then answer.
fn assert_user_decides(fixture: &str, opened: &str, mode: &str, single_agent: bool, role: &str) {
    let (_directory, core, conversation) = Core::example_session();
    let mut config = (*core.config_snapshot()).clone();
    config.policy.single_agent = single_agent;
    core.replace_config(config);
    core.set_approval_mode(&conversation, mode).unwrap();
    let mut seat = seat(&core, &conversation, role);
    seat.directories = vec![PathBuf::from(opened)];
    let approval = dialog(fixture);
    assert!(automatic_choice(&seat, &approval).is_none());
    let done = settle(&core, &seat, approval, true);
    let (request, decider) = open_request(&core, &conversation);
    assert_eq!(decider, "user", "{mode} {single_agent} {role}");
    assert!(done.try_recv().is_err(), "nobody answered yet");
    core.answer_approval(&conversation, &request, "2").unwrap();
    let (verdict, _) = done.recv_timeout(Duration::from_secs(120)).unwrap();
    assert_eq!(verdict.unwrap(), Verdict::Choose("2".into()));
}

#[test]
fn an_agent_in_the_opened_folder_leaves_repository_trust_to_the_user() {
    let long = format!("/private/tmp/claude358/{}/lane", "m".repeat(130));
    for (fixture, opened) in [
        (REPOSITORY, "/private/tmp/claude358/lane"),
        (REPOSITORY_WRAPPED, long.as_str()),
        (REPOSITORY_SUBFOLDER, "/private/tmp/claude358/main/sub"),
    ] {
        for (mode, single_agent, role) in [
            ("supervised", false, "worker:t1"),
            ("supervised", true, "worker:t1"),
            ("automatic", false, "worker:t1"),
            ("automatic", true, "worker:t1"),
            ("autonomous", true, "worker:t1"),
            ("autonomous", false, PLANNER),
        ] {
            assert_user_decides(fixture, opened, mode, single_agent, role);
        }
    }
}

#[test]
fn repository_trust_in_autonomous_mode_goes_to_the_orchestrator_like_other_folders() {
    let (_directory, core, conversation) = Core::example_session();
    assert!(core.activity.start_orchestrator(&conversation).is_some());
    core.set_approval_mode(&conversation, "autonomous").unwrap();
    let mut seat = seat(&core, &conversation, "worker:t1");
    seat.directories = vec![PathBuf::from("/private/tmp/claude358/lane")];
    let done = settle(&core, &seat, dialog(REPOSITORY), true);
    let (request, decider) = open_request(&core, &conversation);
    assert_eq!(decider, "orchestrator");
    core.decide_approval_tool(&conversation, &json!({"request":request,"choice":"1"}))
        .unwrap();
    let (verdict, _) = done.recv_timeout(Duration::from_secs(120)).unwrap();
    assert_eq!(verdict.unwrap(), Verdict::Choose("1".into()));
    core.activity.running.lock().unwrap().remove(&conversation);
}

#[test]
fn repository_trust_compares_only_the_main_folder_with_the_agents_directories() {
    let (_directory, core, conversation) = Core::example_session();
    let mut seat = seat(&core, &conversation, "worker:t1");
    seat.directories = vec![PathBuf::from("/private/tmp/claude358/main")];
    for fixture in [REPOSITORY, REPOSITORY_SUBFOLDER] {
        let approval = dialog(fixture);
        assert_eq!(automatic_choice(&seat, &approval).as_deref(), Some("2"));
    }
}
