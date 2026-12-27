use crate::lean::code_review::Part;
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
/// Ends an interview turn by preparing the review screen; it starts no review.
pub(crate) const OPEN_CODE_REVIEW: &str = "open_code_review";
/// Ends an eligible orchestrator interview turn with a one-per-entry reframing.
pub(crate) const SUBMIT_REFRAMING: &str = "submit_reframing";
/// Ends a review turn with its findings; the runtime derives the verdict.
pub(crate) const REVIEW: &str = "review";
/// Ends a check agent's turn with its statuses and findings.
pub(crate) const REPORT_FINDINGS: &str = "report_findings";
/// Ends a confirm agent's turn with one decision per candidate.
pub(crate) const CONFIRM_FINDINGS: &str = "confirm_findings";
/// The tools that end a task turn with its result.
pub(crate) const TASK_RESULTS: [&str; 4] = ["complete", "select", REVIEW, "report_blocker"];

/// Whether a successful call of `name` ends the turn.
pub(super) fn is_terminal(name: &str) -> bool {
    matches!(
        name,
        TOOL | SUBMIT_PLAN
            | WAIT
            | ASK_USER
            | SUBMIT_REQUIREMENTS
            | OPEN_CODE_REVIEW
            | SUBMIT_REFRAMING
            | REPORT_FINDINGS
            | CONFIRM_FINDINGS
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
pub(crate) type AcknowledgementObserver =
    dyn Fn(&str, &Value) -> Result<()> + Send + Sync + 'static;
pub(crate) type Handler = dyn Fn(&str, &Value) -> Result<Value> + Send + Sync;
/// The error of a turn the runtime cancelled while it waited.
pub(crate) const CANCELLED: &str = "agent turn cancelled";
/// Largest request body accepted; an answer is text, not a repository.
pub(super) const BODY: u64 = crate::transport::MCP_BODY as u64;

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
    /// A tool call was accepted for the open turn.
    pub(super) used_tools: bool,
    /// The CLI asked for the tool list: it is running and can use the tool.
    pub(super) listed: bool,
    pub(super) handler: Option<Arc<Handler>>,
    pub(super) protocol_observer: Option<Arc<ProtocolObserver>>,
    pub(super) acknowledgement_observer: Option<Arc<AcknowledgementObserver>>,
    pub(super) role: String,
    /// A completed session with a preserved branch exists; the session
    /// action tools apply only from that state on.
    pub(super) session_actions: bool,
    /// A planning consultant has its required planning reports on disk, or
    /// the auditor's bound plan declares planning references.
    pub(super) planning_reports: bool,
    /// The conversation has a bound plan; the plan-reading tools are
    /// refused in the runtime without one.
    pub(super) has_plan: bool,
    /// A prior audit of the bound plan exists, so `read_audit` has a valid
    /// `audit_ref` to offer.
    pub(super) has_prior_audit: bool,
    /// The provider reads MCP images and the conversation retains one;
    /// every role that lists `get_images` may use it in this state.
    pub(super) images: bool,
    /// The orchestrator interview is open; `submit_requirements` and the
    /// requirements flow are the only phase-correct additions.
    pub(super) interviewing: bool,
    /// The session's rigor is `code-review`, so its interview may prepare the
    /// review screen.
    pub(super) review_screen: bool,
    /// The scoped reframing mode: `submit_reframing` is offered only when
    /// this is set (by the turn boundary) alongside an open interview.
    pub(super) reframing: bool,
    /// The Planner works on an accepted plan, so revision tools apply;
    /// when `plan_running` is also true, `submit_plan` is refused.
    pub(super) planner_revision: bool,
    pub(super) plan_running: bool,
    pub(super) contract: Option<crate::lean::tasks::TaskContract>,
    /// Pinned reviewer risk selection for the current reviewer turn;
    /// the `review` schema is built from it, never from live defaults.
    pub(super) review_selection: Option<Vec<(String, String)>>,
    /// The part a check or confirm agent works on; its result tool is built
    /// from it and checked against it.
    pub(super) review_part: Option<Part>,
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

    /// The result-tool names of the current scope, rendered for the CLI
    /// (Pi prefixes every tool with its alias).
    fn result_tool_names(&self, pi_alias: Option<&str>) -> Result<Vec<String>> {
        let prefix = pi_alias.map_or_else(String::new, |alias| format!("mcp__{alias}__"));
        let names = {
            let state = self.shared.state.lock().map_err(invalid)?;
            super::tools::scoped_tools(&state)
        };
        let results = names
            .iter()
            .filter(|name| is_terminal(name))
            .map(|name| {
                format!(
                    prompts::template!(INLINE_TOOL_NAME),
                    name = format_args!("{prefix}{name}")
                )
            })
            .collect::<Vec<_>>();
        crate::require(
            !results.is_empty(),
            "this role has no result tool in its current phase",
        )?;
        Ok(results)
    }

    /// Advertise result tools allowed for the role and workflow phase.
    pub(crate) fn completion_footer(&self, pi_alias: Option<&str>, turn: &str) -> Result<String> {
        let results = self.result_tool_names(pi_alias)?;
        let server = pi_alias.unwrap_or(SERVER);
        Ok(if results.len() == 1 {
            format!(
                prompts::template!(SINGLE_RESULT_FOOTER),
                server = server,
                results = results[0],
                turn = turn
            )
        } else {
            format!(
                prompts::template!(MULTI_RESULT_FOOTER),
                server = server,
                results = results.join(", "),
                turn = turn
            )
        })
    }

    /// The dedicated idle reminder: two sentences with the open turn and the
    /// current result tools, without repeating the whole footer.
    pub(crate) fn reminder(&self, pi_alias: Option<&str>, turn: &str) -> Result<String> {
        let results = self.result_tool_names(pi_alias)?;
        let server = pi_alias.unwrap_or(SERVER);
        Ok(if results.len() == 1 {
            format!(
                prompts::template!(RESULT_TOOL_REMINDER),
                turn = turn,
                server = server,
                results = results[0]
            )
        } else {
            format!(
                prompts::template!(RESULT_TOOL_REMINDER_MULTI),
                turn = turn,
                server = server,
                results = results.join(", ")
            )
        })
    }

    /// Opens `turn`; an answer to an earlier turn can no longer be accepted.
    pub(crate) fn begin(&self, turn: &str) -> Result<()> {
        let mut state = self.shared.state.lock().map_err(invalid)?;
        state.expected = Some(turn.into());
        state.finished = None;
        state.used_tools = false;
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

    /// Records what the session's conversation and provider allow: planning
    /// reports for consultants and image access for any role listing
    /// `get_images`.
    pub(crate) fn set_capability_inputs(&self, reports: bool, images: bool) -> Result<()> {
        let mut state = self.shared.state.lock().map_err(invalid)?;
        state.planning_reports = reports;
        state.images = images;
        Ok(())
    }

    pub(crate) fn set_planner_planning_reports(&self, reports: bool) -> Result<()> {
        let mut state = self.shared.state.lock().map_err(invalid)?;
        if state.role == crate::lean::PLANNER {
            state.planning_reports = reports;
        }
        Ok(())
    }

    /// Records what the auditor's bound plan allows: the plan tools exist
    /// only with a plan, and `read_audit` only once a prior audit retained
    /// its report.
    pub(crate) fn set_audit_inputs(&self, has_plan: bool, has_prior_audit: bool) -> Result<()> {
        let mut state = self.shared.state.lock().map_err(invalid)?;
        state.has_plan = has_plan;
        state.has_prior_audit = has_prior_audit;
        Ok(())
    }

    /// Whether the conversation holds a completed session, which is the only
    /// state the session action tools accept.
    pub(crate) fn set_session_actions(&self, open: bool) -> Result<()> {
        self.shared.state.lock().map_err(invalid)?.session_actions = open;
        Ok(())
    }

    /// Records the workflow phase the role's session runs in, so the tool
    /// list and footer expose exactly the actions the runtime accepts.
    pub(crate) fn set_tool_phase(
        &self,
        interviewing: bool,
        planner_revision: bool,
        plan_running: bool,
    ) -> Result<()> {
        let mut state = self.shared.state.lock().map_err(invalid)?;
        state.interviewing = interviewing;
        state.planner_revision = planner_revision;
        state.plan_running = plan_running;
        Ok(())
    }

    /// Whether the session's review requests go to the review screen.
    pub(crate) fn set_screen_offer(&self, offered: bool) -> Result<()> {
        self.shared.state.lock().map_err(invalid)?.review_screen = offered;
        Ok(())
    }

    /// Set from the running turn's boundary; see `Core::reframing_eligible`.
    pub(crate) fn set_reframing_mode(&self, enabled: bool) -> Result<()> {
        self.shared.state.lock().map_err(invalid)?.reframing = enabled;
        Ok(())
    }

    pub(crate) fn set_task_contract(
        &self,
        contract: crate::lean::tasks::TaskContract,
    ) -> Result<()> {
        self.shared.state.lock().map_err(invalid)?.contract = Some(contract);
        Ok(())
    }

    /// Records the pinned reviewer risk selection for the current turn,
    /// so the `review` schema requires exactly those checks.
    pub(crate) fn set_review_selection(&self, selection: Vec<(String, String)>) -> Result<()> {
        let mut state = self.shared.state.lock().map_err(invalid)?;
        if let Some(contract) = state.contract.clone() {
            super::tools::validate_review_transport(&contract, &selection)?;
        }
        state.review_selection = Some(selection);
        Ok(())
    }

    /// Clears any reviewer selection for a non-reviewer turn.
    pub(crate) fn clear_review_selection(&self) -> Result<()> {
        self.shared.state.lock().map_err(invalid)?.review_selection = None;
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

    pub(crate) fn set_acknowledgement_observer(
        &self,
        observer: Arc<AcknowledgementObserver>,
    ) -> Result<()> {
        self.shared
            .state
            .lock()
            .map_err(invalid)?
            .acknowledgement_observer = Some(observer);
        Ok(())
    }

    pub(crate) fn completion_receipt(&self, turn: &str) -> Option<Value> {
        self.shared
            .state
            .lock()
            .ok()?
            .receipt
            .as_ref()
            .and_then(|(recorded, payload)| (recorded == turn).then(|| payload.clone()))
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

    pub(crate) fn used_tools(&self) -> bool {
        self.shared.state.lock().is_ok_and(|state| state.used_tools)
    }

    #[cfg(test)]
    pub(crate) fn set_session_for_test(&self, id: &str) {
        if let Ok(mut state) = self.shared.state.lock() {
            state.session = Some(id.into());
        }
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
