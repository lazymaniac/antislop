use super::super::unanswered::PendingOrchestration;
use crate::config::Config;
use crate::lean::content::Content;
use crate::lean::native::fixture::interactive;
use crate::lean::store::{Turn, TurnStatus};
use crate::lean::*;
use serde_json::Value;
use std::fs::{self, Permissions};
use std::os::unix::fs::PermissionsExt;
use tempfile::TempDir;

const ROLES: [&str; 2] = [ORCHESTRATOR, PLANNER];
const HISTORY: &str = "Retained conversation history";

struct Fixture {
    directory: TempDir,
    core: Arc<Core>,
    conversation: String,
}

fn plain_words_cli(directory: &Path, provider: &str) -> PathBuf {
    let thread = if provider == "codex" {
        r#"printf '{"type":"thread.started","thread_id":"%s"}\n' "$session""#
    } else {
        ""
    };
    let script = directory.join(format!("fake-{provider}"));
    let body = format!(
        r#"#!/bin/sh
session="session-$$"
for arg; do case "$arg" in session-*) session="$arg" ;; esac; done
{thread}
echo '{{"type":"item.completed","item":{{"type":"agent_message","text":"noted"}}}}'
"#
    );
    fs::write(&script, body).unwrap();
    fs::set_permissions(&script, Permissions::from_mode(0o755)).unwrap();
    interactive(&script);
    script
}

fn fixture_with_unscoped_plan(provider: &str) -> Fixture {
    let directory = tempfile::tempdir().unwrap();
    let binary = plain_words_cli(directory.path(), provider);
    let config = crate::config::EXAMPLE_TOML
        .replace(
            &format!("binary = \"{provider}\""),
            &format!("binary = {:?}", binary.to_str().unwrap()),
        )
        .replace("provider = \"agy\"", &format!("provider = \"{provider}\""));
    let config = Config::from_toml(&config).unwrap();
    let core = Core::open(&directory.path().join("state"), config).unwrap();
    let project = directory.path().to_str().unwrap();
    let conversation = core.store.create_conversation(project).unwrap().id;
    let task = json!({"id":"inspect","title":"Inspect","goal":"Check","kind":"analysis",
        "change_kind":"none","acceptance_criteria":[{"id":"C1","text":"Checked"}]});
    core.store.add_plan(&conversation, &[task]).unwrap();
    // The planner is then the only agent that is asked.
    let nobody = tasks::AgentSet::NONE;
    core.store.choose_agents(&conversation, nobody).unwrap();
    Fixture {
        directory,
        core,
        conversation,
    }
}

impl Fixture {
    fn message(&self, text: &str) -> u64 {
        let message = self
            .core
            .store
            .add_message(&self.conversation, "user", text);
        message.unwrap().seq
    }

    fn ask(&self, role: &str, text: &str) -> Turn {
        let request = PendingOrchestration {
            role: role.into(),
            upto: self.message(text),
            recovery_origin: None,
            assignment: None,
        };
        let cancel = AtomicBool::new(false);
        let conversation = &self.conversation;
        if role == PLANNER {
            self.core
                .planner_turn_request(conversation, request, &cancel)
        } else {
            self.core
                .orchestrator_turn_request(conversation, request, &cancel)
        }
        .unwrap();
        let turn = self.core.store.last_turn(conversation, role);
        turn.unwrap().unwrap()
    }

    fn assert_nothing_else_reads_old_messages(&self) {
        let store = &self.core.store;
        let plan = &store.latest_plan(&self.conversation).unwrap()[0].plan_id;
        assert!(store.plan_scope_id(plan).unwrap().is_none(), "scoped");
        let decision = store.latest_user_decision(&self.conversation).unwrap();
        assert!(decision.is_none(), "a recorded user decision");
    }

    fn finish_interview_so_the_orchestrator_sees_the_scope(&self) {
        let db = self.core.store.db();
        let update = "UPDATE session_workflow SET phase='planning' WHERE conversation_id=?1";
        db.execute(update, [&self.conversation]).unwrap();
    }

    fn prompts(&self) -> Vec<String> {
        let entries = fs::read_dir(self.directory.path()).unwrap();
        let log = entries
            .map(|entry| entry.unwrap().path())
            .find(|path| path.to_string_lossy().ends_with(".prompts"));
        let Some(log) = log else {
            return Vec::new();
        };
        let lines = fs::read_to_string(log).unwrap();
        let prompt = |line: &str| serde_json::from_str::<Value>(line).unwrap();
        lines
            .lines()
            .map(|line| prompt(line)["prompt"].as_str().unwrap().to_owned())
            .collect()
    }

    fn move_content_aside(&self, message: u64) -> (PathBuf, PathBuf) {
        let stored: String = self
            .core
            .store
            .db()
            .query_row(
                "SELECT text FROM messages WHERE seq=?1",
                [message as i64],
                |row| row.get(0),
            )
            .unwrap();
        let reference = Content::reference(&stored).unwrap();
        let path = self.core.store.content.path(&reference).unwrap();
        let away = path.with_extension("away");
        fs::rename(&path, &away).unwrap();
        (path, away)
    }
}

#[test]
fn a_resumed_turn_does_not_read_the_retained_history() {
    for role in ROLES {
        let fixture = fixture_with_unscoped_plan("codex");
        let first = fixture.ask(role, "OLD REQUEST");
        assert_eq!(first.status, TurnStatus::Done, "{:?}", first.error);
        // An open interview looks up the request it started from.
        fixture.finish_interview_so_the_orchestrator_sees_the_scope();
        fixture.assert_nothing_else_reads_old_messages();
        fixture.move_content_aside(1);

        let turn = fixture.ask(role, "NEXT REQUEST");

        assert_eq!(turn.status, TurnStatus::Done, "{role}: {:?}", turn.error);
        assert_eq!(turn.session_id, first.session_id, "{role}: not resumed");
        let prompt = fixture.prompts().pop().unwrap();
        assert!(prompt.contains("NEXT REQUEST"), "{role}: {prompt}");
        assert!(!prompt.contains(HISTORY), "{role}: {prompt}");
    }
}

#[test]
fn a_resumed_turn_of_a_scoped_plan_keeps_the_accepted_scope() {
    for role in ROLES {
        let fixture = fixture_with_unscoped_plan("codex");
        fixture.finish_interview_so_the_orchestrator_sees_the_scope();
        let first = fixture.ask(role, "ORIGINAL REQUEST");
        let store = &fixture.core.store;
        let plan = store.latest_plan(&fixture.conversation).unwrap()[0]
            .plan_id
            .clone();
        let scope = store
            .create_scope(&fixture.conversation, "ACCEPTED SCOPE")
            .unwrap();
        store
            .bind_plan_scope(&fixture.conversation, &plan, &scope.id)
            .unwrap();

        let turn = fixture.ask(role, "NEXT REQUEST");

        assert_eq!(turn.session_id, first.session_id, "{role}: not resumed");
        let prompt = fixture.prompts().pop().unwrap();
        assert!(prompt.contains("ACCEPTED SCOPE"), "{role}: {prompt}");
        assert!(prompt.contains("ORIGINAL REQUEST"), "{role}: {prompt}");
        assert!(!prompt.contains(HISTORY), "{role}: {prompt}");
    }
}

fn answered_without_a_session(fixture: &Fixture, role: &str, provider: &str) -> u64 {
    let message = fixture.message("OLD REQUEST");
    let store = &fixture.core.store;
    let turn = store
        .start_turn(&fixture.conversation, role, provider, message, None)
        .unwrap();
    store.finish_turn(&turn.id, TurnStatus::Done, None).unwrap();
    message
}

#[test]
fn a_failed_history_read_sends_no_prompt_and_the_next_fresh_session_gets_it() {
    for (provider, role) in ["codex", "claude"]
        .into_iter()
        .flat_map(|provider| ROLES.map(|role| (provider, role)))
    {
        let fixture = fixture_with_unscoped_plan(provider);
        let old = answered_without_a_session(&fixture, role, provider);
        let (path, away) = fixture.move_content_aside(old);

        let failed = fixture.ask(role, "NEXT REQUEST");

        assert_eq!(failed.status, TurnStatus::Failed, "{provider} {role}");
        let error = failed.error.unwrap();
        assert!(error.contains("No such file or directory"), "{error}");
        assert!(fixture.prompts().is_empty(), "{provider} {role}");

        fs::rename(away, path).unwrap();
        let retried = fixture.ask(role, "RETRY REQUEST");

        assert_eq!(retried.status, TurnStatus::Done, "{:?}", retried.error);
        let prompt = fixture.prompts().pop().unwrap();
        assert!(prompt.contains(HISTORY), "{provider} {role}: {prompt}");
        assert!(prompt.contains("OLD REQUEST"), "{provider} {role}");
    }
}
