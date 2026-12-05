use crate::lean::prompts;
// The one channel back from an interactive agent: a loopback MCP server
// with role-scoped tools. The daemon types the prompt into the
// agent's terminal; the agent ends the turn by calling the tool with the
// turn's id and its role-specific result. Answers come through MCP; terminal
// screens are used separately for readiness, approval dialogs and diagnostics.
use crate::invalid;
use crate::{Error, Result};
use serde_json::{Value, json};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};
mod listener;
mod wait;
use wait::take_finish;

pub(crate) const SERVER: &str = "antislop";
pub(crate) const TOOL: &str = "finish_turn";
/// Ends a planning turn with a task graph checked within the turn.
pub(crate) const SUBMIT_PLAN: &str = "submit_plan";
/// Asks the orchestrator a question and waits briefly for the answer.
pub(crate) const ASK: &str = "ask";
/// Ends a task turn until the question asked in it is answered.
pub(crate) const WAIT: &str = "wait_for_answer";
/// Asks the user a question; ends the orchestrator's turn.
pub(crate) const ASK_USER: &str = "ask_user";
/// Ends an interview turn with the requirements summary.
pub(crate) const SUBMIT_REQUIREMENTS: &str = "submit_requirements";
/// Ends a review turn with its findings; the runtime derives the verdict.
pub(crate) const REVIEW: &str = "review";
/// The tools that end a task turn with its result.
pub(crate) const TASK_RESULTS: [&str; 4] = ["complete", "select", REVIEW, "report_blocker"];
pub(crate) const TOOLS: &[&str] = &[
    TOOL,
    SUBMIT_PLAN,
    ASK_USER,
    SUBMIT_REQUIREMENTS,
    "complete",
    "select",
    REVIEW,
    ASK,
    WAIT,
    "read_dependency_result",
    "consult_planning",
    "prepare_validation",
    "complete_validation",
    "invalidate_validation",
    "read_validations",
    "read_planning_result",
    "read_turn_input",
    "read_plan_context",
    "read_task_contract",
    "read_audit",
    "get_images",
    "record_evidence",
    "read_evidence",
    "current_turn",
    "report_blocker",
    "answer_agent",
    "defer_to_user",
    "decide_approval",
    "retry_task",
    "resume_task",
    "revise_plan",
    "preview_plan_revision",
    "request_replan",
    "merge_session_with_main",
];

/// Whether a successful call of `name` ends the turn.
pub(super) fn is_terminal(name: &str) -> bool {
    matches!(
        name,
        TOOL | SUBMIT_PLAN | WAIT | ASK_USER | SUBMIT_REQUIREMENTS
    ) || TASK_RESULTS.contains(&name)
}

/// The typed result a terminal call records, where the arguments alone
/// determine it; the handler supplies the rest.
pub(super) fn terminal_result(
    name: &str,
    args: &Value,
) -> Result<super::super::turn_result::TurnResult> {
    if name == WAIT {
        Err(invalid(format!("{name} needs the runtime's handler")))
    } else {
        super::super::turn_result::tool_result(name, args)
    }
}

/// What a terminal call is recognised by when the agent repeats it.
pub(super) fn receipt_payload(name: &str, args: &Value) -> Value {
    let mut payload = args.clone();
    if let Some(fields) = payload.as_object_mut() {
        fields.remove("turn");
    }
    json!({"tool": name, "args": payload})
}
pub(crate) type ProtocolObserver = dyn Fn(&Value) -> Result<()> + Send + Sync;
pub(crate) type Handler = dyn Fn(&str, &Value) -> Result<Value> + Send + Sync;
/// The error of a turn the runtime cancelled while it waited.
pub(crate) const CANCELLED: &str = "agent turn cancelled";
/// Largest request body accepted; an answer is text, not a repository.
pub(super) const BODY: u64 = 64 * 1024 * 1024;

/// What the agent reported when it ended a turn.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Finish {
    pub text: String,
}

#[derive(Default)]
pub(super) struct State {
    /// The turn the agent is working on; calls for any other turn are refused.
    pub(super) expected: Option<String>,
    pub(super) finished: Option<Finish>,
    /// The CLI's own session identifier, where it announces one (Codex).
    pub(super) session: Option<String>,
    /// The CLI asked for the tool list: it is running and can use the tool.
    pub(super) listed: bool,
    pub(super) handler: Option<Arc<Handler>>,
    pub(super) protocol_observer: Option<Arc<ProtocolObserver>>,
    pub(super) role: String,
    pub(super) planning_reports: bool,
    pub(super) planning_images: bool,
    pub(super) contract: Option<crate::lean::tasks::TaskContract>,
    /// The turn a terminal call ended and that call, so a repeat is
    /// acknowledged instead of refused.
    pub(super) receipt: Option<(String, Value)>,
    pub(super) waiting: Option<Instant>,
    pub(super) rejected_finish: Option<(Instant, String)>,
    /// A malformed/stale result gets a bounded correction window, even if
    /// the CLI keeps redrawing its idle prompt. Repeats never extend it.
    pub(super) protocol_rejected_at: Option<Instant>,
}

pub(super) struct Shared {
    pub(super) token: String,
    pub(super) state: Mutex<State>,
    pub(super) changed: Condvar,
}

pub(crate) struct Gateway {
    pub(super) shared: Arc<Shared>,
    stop: Arc<AtomicBool>,
    address: String,
}

impl Gateway {
    pub(crate) fn start() -> Result<Self> {
        let server = tiny_http::Server::http("127.0.0.1:0").map_err(invalid)?;
        let address = server
            .server_addr()
            .to_ip()
            .ok_or_else(|| invalid("MCP gateway has no TCP address"))?;
        let shared = Arc::new(Shared {
            token: crate::id(),
            state: Mutex::new(State::default()),
            changed: Condvar::new(),
        });
        let stop = Arc::new(AtomicBool::new(false));
        listener::spawn_listener(server, shared.clone(), stop.clone());
        Ok(Self {
            shared,
            stop,
            address: format!("http://{address}/mcp"),
        })
    }

    pub(crate) fn url(&self) -> &str {
        &self.address
    }

    pub(crate) fn token(&self) -> &str {
        &self.shared.token
    }

    /// Advertise result tools allowed for the role and workflow phase.
    pub(crate) fn completion_footer(
        &self,
        pi_alias: Option<&str>,
        interviewing: impl FnOnce() -> Result<bool>,
    ) -> Result<String> {
        let mut names = {
            let state = self.shared.state.lock().map_err(invalid)?;
            super::tools::scoped_tools(&state)
        };
        if names.contains(&SUBMIT_REQUIREMENTS) && !interviewing()? {
            names.retain(|name| *name != SUBMIT_REQUIREMENTS);
        }
        let prefix = pi_alias.map_or_else(String::new, |alias| format!("mcp__{alias}__"));
        let results = names
            .iter()
            .filter(|name| is_terminal(name))
            .map(|name| {
                format!(
                    prompts::template!(INLINE_TOOL_NAME),
                    name = format_args!("{prefix}{name}")
                )
            })
            .collect::<Vec<_>>()
            .join(", ");
        let input_reader = if names.contains(&"read_turn_input") {
            format!(" Read indexed turn inputs with `{prefix}read_turn_input`.")
        } else {
            String::new()
        };
        let recover = if names.contains(&"current_turn") {
            format!(prompts::template!(STALE_TURN_RECOVERY), prefix = prefix)
        } else {
            String::new()
        };
        Ok(format!(
            prompts::template!(RESULT_TOOLS_FOOTER),
            results = results,
            recover = format_args!("{input_reader}{recover}")
        ))
    }

    /// Opens `turn`; an answer to an earlier turn can no longer be accepted.
    pub(crate) fn begin(&self, turn: &str) -> Result<()> {
        let mut state = self.shared.state.lock().map_err(invalid)?;
        state.expected = Some(turn.into());
        state.finished = None;
        state.waiting = None;
        state.rejected_finish = None;
        state.protocol_rejected_at = None;
        Ok(())
    }

    /// Whether the CLI has connected and discovered the tool; every supported
    /// CLI does so while starting, before it takes a prompt.
    pub(crate) fn set_role(&self, role: &str) -> Result<()> {
        self.shared.state.lock().map_err(invalid)?.role = role.into();
        Ok(())
    }

    pub(crate) fn set_planning_inputs(&self, reports: bool, images: bool) -> Result<()> {
        let mut state = self.shared.state.lock().map_err(invalid)?;
        state.planning_reports = reports;
        state.planning_images = images;
        Ok(())
    }

    pub(crate) fn set_task_contract(
        &self,
        contract: crate::lean::tasks::TaskContract,
    ) -> Result<()> {
        self.shared.state.lock().map_err(invalid)?.contract = Some(contract);
        Ok(())
    }

    #[cfg(test)]
    pub(crate) fn tool_names(&self) -> Vec<&'static str> {
        self.shared
            .state
            .lock()
            .map_or_else(|_| vec![TOOL], |s| super::tools::scoped_tools(&s))
    }

    pub(crate) fn set_handler(&self, handler: Arc<Handler>) -> Result<()> {
        self.shared.state.lock().map_err(invalid)?.handler = Some(handler);
        Ok(())
    }

    pub(crate) fn set_protocol_observer(&self, observer: Arc<ProtocolObserver>) -> Result<()> {
        self.shared.state.lock().map_err(invalid)?.protocol_observer = Some(observer);
        Ok(())
    }

    pub(crate) fn connected(&self) -> bool {
        self.shared.state.lock().is_ok_and(|state| state.listed)
    }

    /// Runs a short terminal action while the same MCP turn remains open.
    /// Serializing against tool dispatch prevents a reminder after acceptance.
    pub(crate) fn while_pending(
        &self,
        turn: &str,
        action: impl FnOnce() -> Result<()>,
    ) -> Result<bool> {
        let state = self.shared.state.lock().map_err(invalid)?;
        if state.expected.as_deref() != Some(turn) || state.finished.is_some() {
            return Ok(false);
        }
        action()?;
        Ok(true)
    }

    /// Runs `action` while some turn is open and returns that turn; `None`
    /// when no turn is open, and then nothing runs.
    pub(crate) fn while_open(
        &self,
        action: impl FnOnce(&str) -> Result<bool>,
    ) -> Result<Option<String>> {
        let state = self.shared.state.lock().map_err(invalid)?;
        let Some(turn) = state.expected.clone().filter(|_| state.finished.is_none()) else {
            return Ok(None);
        };
        if !action(&turn)? {
            return Ok(None);
        }
        Ok(Some(turn))
    }

    /// The session identifier the CLI announced, if any.
    pub(crate) fn session(&self) -> Option<String> {
        self.shared.state.lock().ok()?.session.clone()
    }

    /// Waits for the agent to end `turn`, honoring cancellation and liveness.
    pub(crate) fn wait(
        &self,
        turn: &str,
        cancel: &AtomicBool,
        alive: impl Fn() -> Result<()>,
    ) -> Result<Finish> {
        wait_loop(&self.shared, turn, cancel, alive)
    }
}

fn wait_loop(
    shared: &Shared,
    turn: &str,
    cancel: &AtomicBool,
    alive: impl Fn() -> Result<()>,
) -> Result<Finish> {
    let mut state = shared.state.lock().map_err(invalid)?;
    loop {
        if let Some(finish) = wait::poll_wait(&mut state, turn, cancel)? {
            return Ok(finish);
        }
        drop(state);
        if let Err(error) = alive() {
            return agent_exited(shared, turn, error);
        }
        state = shared.state.lock().map_err(invalid)?;
        if state.finished.is_none() {
            state = shared
                .changed
                .wait_timeout(state, Duration::from_millis(100))
                .map_err(invalid)?
                .0;
        }
    }
}

fn agent_exited(shared: &Shared, turn: &str, error: Error) -> Result<Finish> {
    let mut state = shared.state.lock().map_err(invalid)?;
    crate::require(
        state
            .expected
            .as_deref()
            .is_none_or(|expected| expected == turn),
        "the exited CLI belongs to a replaced turn; the active turn is unchanged",
    )?;
    if let Some(finish) = take_finish(&mut state) {
        return Ok(finish);
    }
    let rejection = state
        .rejected_finish
        .as_ref()
        .map_or(String::new(), |(_, reason)| {
            format!("; last rejected result: {reason}")
        });
    state.expected = None;
    Err(invalid(format!("{error}{rejection}")))
}

impl Drop for Gateway {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
    }
}

#[cfg(test)]
mod reminder_tests {
    use super::*;
    use std::sync::atomic::AtomicUsize;

    #[test]
    fn reminder_action_is_serialized_with_mcp_turn_completion() {
        let gateway = Gateway::start().unwrap();
        gateway.begin("active").unwrap();
        let reminders = AtomicUsize::new(0);
        assert!(
            gateway
                .while_pending("active", || {
                    reminders.fetch_add(1, Ordering::SeqCst);
                    Ok(())
                })
                .unwrap()
        );
        assert_eq!(reminders.load(Ordering::SeqCst), 1);
        gateway.shared.state.lock().unwrap().finished = Some(Finish {
            text: "done".into(),
        });
        assert!(
            !gateway
                .while_pending("active", || {
                    reminders.fetch_add(1, Ordering::SeqCst);
                    Ok(())
                })
                .unwrap()
        );
        assert_eq!(reminders.load(Ordering::SeqCst), 1);
    }
}
