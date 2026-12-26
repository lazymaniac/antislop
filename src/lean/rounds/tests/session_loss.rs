use super::*;
use crate::lean::native::fixture;
use std::os::unix::fs::PermissionsExt;

/// A CLI whose resumed runs end without a result and report a lost session.
/// With `--call-tool` it first reads its task contract through the gateway.
fn losing_cli(dir: &Path) -> PathBuf {
    let binary = dir.join("losing-codex");
    std::fs::write(
        &binary,
        r#"#!/bin/sh
session="session-$$"
resumed=false
call_tool=false
for arg; do
  case "$arg" in session-*) session="$arg"; resumed=true ;; --call-tool) call_tool=true ;; esac
done
printf '{"type":"thread.started","thread_id":"%s"}\n' "$session"
if [ "$resumed" = true ]; then
  if [ "$call_tool" = true ]; then
    python3 -c 'import json, os, urllib.request
body = {"jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": {"name": "read_task_contract",
    "arguments": {"turn": os.environ["FIXTURE_TURN"]}}}
reply = urllib.request.urlopen(urllib.request.Request(os.environ["ANTISLOP_MCP_URL"], json.dumps(body).encode(),
    {"Authorization": "Bearer " + os.environ["ANTISLOP_MCP_TOKEN"], "Content-Type": "application/json"}), timeout=30).read()
assert not json.loads(reply)["result"].get("isError"), reply' || exit 3
  fi
  echo 'session not found' >&2
  exit 1
fi
echo '{"type":"item.completed","item":{"type":"agent_message","text":"complete report"}}'
echo '{"type":"turn.completed"}'
"#,
    )
    .unwrap();
    std::fs::set_permissions(&binary, PermissionsExt::from_mode(0o755)).unwrap();
    fixture::interactive(&binary);
    binary
}

struct Resumed {
    _dir: tempfile::TempDir,
    core: Arc<Core>,
    conversation: String,
    role: String,
    session: String,
    report: Option<String>,
}

impl Resumed {
    fn finish_then_resume(reviewer: bool, extra: &[&str]) -> Self {
        let (dir, core, conversation, mut task) = fixture();
        task.round = 1;
        core.store.update_task(&task).unwrap();
        let mut profile = fake_profile(&core, &losing_cli(dir.path()));
        profile.args.extend(extra.iter().map(|arg| arg.to_string()));
        execute(&core, &conversation, &task, profile.clone(), reviewer).unwrap();
        let kind = if reviewer { "reviewer" } else { "worker" };
        let role = format!("{kind}:{}", task.id);
        let first = core.store.last_turn(&conversation, &role).unwrap().unwrap();
        let report = run_turn(&core, &conversation, &task, profile, reviewer).unwrap();
        Self {
            _dir: dir,
            core,
            conversation,
            role,
            session: first.session_id.unwrap(),
            report,
        }
    }

    fn last_turn(&self) -> store::Turn {
        let turn = self.core.store.last_turn(&self.conversation, &self.role);
        turn.unwrap().unwrap()
    }

    fn lost_events(&self) -> usize {
        let events = self.core.store.events_since(&self.conversation, 0, 500);
        let lost = |event: &&store::Event| event.kind == "provider_session_lost";
        events.unwrap().iter().filter(lost).count()
    }

    fn rejected(&self) -> bool {
        self.core
            .store
            .session_rejected(&self.conversation, "codex", &self.session)
            .unwrap()
    }
}

#[test]
fn a_resumed_task_role_keeps_its_session_after_a_tool_call() {
    for reviewer in [false, true] {
        let resumed = Resumed::finish_then_resume(reviewer, &["--call-tool"]);
        let turn = resumed.last_turn();
        let error = turn.error.unwrap();
        assert!(error.contains("session not found"), "{error}");
        assert_eq!(resumed.lost_events(), 0, "{}", resumed.role);
        assert_eq!(turn.session_id, Some(resumed.session.clone()));
        assert!(!resumed.rejected(), "{}", resumed.role);
    }
}

#[test]
fn a_task_role_refused_before_any_tool_call_runs_again_in_a_fresh_session() {
    for reviewer in [false, true] {
        let resumed = Resumed::finish_then_resume(reviewer, &[]);
        assert!(resumed.report.is_some(), "{}", resumed.role);
        assert_eq!(resumed.lost_events(), 1, "{}", resumed.role);
        let fresh = resumed.last_turn().session_id.unwrap();
        assert_ne!(fresh, resumed.session, "{}", resumed.role);
        assert!(resumed.rejected(), "{}", resumed.role);
    }
}
