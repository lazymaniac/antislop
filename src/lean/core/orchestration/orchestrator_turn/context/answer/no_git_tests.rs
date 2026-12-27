//! A session of a project in no Git repository is given no branch name.

use super::*;
use std::fs;

#[test]
fn requirements_name_no_branch_without_git() {
    let directory = tempfile::tempdir().unwrap();
    let project = directory.path().join("project");
    fs::create_dir(&project).unwrap();
    let config = include_str!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/examples/antislop.toml"
    ));
    let config = Config::from_toml(config).unwrap();
    let core = Core::open(&directory.path().join("state"), config).unwrap();
    let conversation = core.start(&project).unwrap().id;
    let asked = core
        .store
        .add_message(&conversation, "user", "Review it")
        .unwrap();
    let context = prepare(&core, &conversation, asked.seq, None).unwrap();
    let requirements = TurnResult::Requirements {
        markdown: "Review the project.".into(),
        title: "Review".into(),
        branch: "feat/review".into(),
    };

    let answer = requirements.encode().unwrap();
    finish(&core, &context, &answer, &AtomicBool::new(false)).unwrap();

    let named = core.store.session_branch_name(&conversation).unwrap();
    assert_eq!(named, None);
}
