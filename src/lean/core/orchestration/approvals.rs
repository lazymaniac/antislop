//! Approval dialogs of agent CLIs. The CLI asks; the runtime turns the dialog
//! into a question that the user answers, or, in an autonomous conversation,
//! that the orchestrator decides (or the runtime answers once in automatic mode).
//! The chosen key goes back to the CLI.
use crate::lean::native::approvals::{self, Approval, Decision, Kind, Verdict};
use crate::lean::prompts;
use crate::lean::{Core, store};
use crate::{Error, Result};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

/// Whose dialog it is.
#[derive(Clone)]
pub(in crate::lean) struct ApprovalSeat {
    pub conversation: String,
    pub role: String,
    pub turn: String,
    pub provider: String,
    /// Directories the runtime itself gave this CLI to work in.
    pub directories: Vec<PathBuf>,
}

/// Dialogs the runtime answers itself: the CLI asks to trust a directory the
/// runtime allocated to it. Anything else is a decision for the user or the
/// orchestrator.
fn automatic_choice(seat: &ApprovalSeat, approval: &Approval) -> Option<String> {
    // The runtime's own gateway is how the agent answers the runtime.
    if approval.mcp_server() == Some(crate::lean::mcp::SERVER) {
        return approval
            .choices
            .iter()
            .find(|choice| choice.decision == Decision::Allow)
            .map(|choice| choice.id.clone());
    }
    // The second step of a choice already made.
    if approval.kind == Kind::Confirm {
        return approval
            .choices
            .iter()
            .find(|choice| choice.decision == Decision::Allow)
            .map(|choice| choice.id.clone());
    }
    if approval.kind != Kind::Trust {
        return None;
    }
    let folder = approval.trust_folder.as_deref();
    let target = parse_trust_target(folder.unwrap_or(&approval.summary))?;
    let ours = seat
        .directories
        .iter()
        .any(|directory| same_directory_target(&target, directory));
    ours.then(|| {
        approval
            .choices
            .iter()
            .find(|choice| choice.decision == Decision::Allow)
            .map(|choice| choice.id.clone())
    })
    .flatten()
}

fn automatic_approval_mode(mode: &str, single_agent: bool) -> bool {
    mode == store::AUTOMATIC || single_agent && mode == store::AUTONOMOUS
}

/// Select only a known one-time permission. Trust and remembered permissions
/// have effects beyond the pending operation and need their own decision.
fn one_time_choice(approval: &Approval) -> Option<String> {
    if approval.kind == Kind::Trust {
        return None;
    }
    approval
        .choices
        .iter()
        .find(|choice| {
            choice.decision == Decision::Allow
                && matches!(
                    choice.label.to_ascii_lowercase().as_str(),
                    "yes"
                        | "yes, proceed"
                        | "yes, run command"
                        | "yes, allow tool call"
                        | "yes, accept this change"
                        | "yes, allow access"
                        | "allow"
                        | "allow once"
                        | "proceed"
                )
        })
        .map(|choice| choice.id.clone())
}

/// The one folder a trust dialog asks about. Reject multiline or relative text
/// because it does not identify one unambiguous filesystem target.
fn parse_trust_target(folder: &str) -> Option<PathBuf> {
    let target = folder.trim();
    if target.is_empty() || target.contains('\n') || target.contains('\r') {
        return None;
    }
    let path = Path::new(target);
    path.is_absolute().then(|| path.to_path_buf())
}

fn same_directory_target(target: &Path, allocated: &Path) -> bool {
    target == allocated
        || target
            .canonicalize()
            .ok()
            .zip(allocated.canonicalize().ok())
            .is_some_and(|(target, allocated)| target == allocated)
}

fn decision_name(decision: Decision) -> &'static str {
    match decision {
        Decision::Allow => "allow",
        Decision::AllowAlways => "allow always",
        Decision::Deny => "deny",
        Decision::Other => "other",
    }
}

fn kind_name(kind: Kind) -> &'static str {
    match kind {
        Kind::Command => "command",
        Kind::Mcp => "mcp",
        Kind::Confirm => "confirm",
        Kind::Trust => "trust",
        Kind::Other => "other",
    }
}

impl Core {
    /// Settles one dialog and returns what to press. Blocks until someone
    /// decided, the dialog left the screen, or the turn was cancelled.
    pub(in crate::lean) fn settle_approval(
        self: &Arc<Self>,
        seat: &ApprovalSeat,
        approval: &Approval,
        cancel: &AtomicBool,
        shown: &dyn Fn() -> bool,
    ) -> Result<Verdict> {
        let conversation = &seat.conversation;
        let single_agent = self.config_snapshot().policy.single_agent;
        let mut choice = automatic_choice(seat, approval);
        if choice.is_none()
            && automatic_approval_mode(&self.store.approval_mode(conversation)?, single_agent)
        {
            choice = one_time_choice(approval);
        }
        if let Some(choice) = choice {
            self.store.append_event(
                conversation,
                Some(&seat.turn),
                None,
                "approval_auto",
                &json!({"role":seat.role,"summary":approval.summary,"choice":choice}),
            )?;
            return Ok(Verdict::Choose(choice));
        }
        let suspension = (!single_agent)
            .then(|| self.execution.suspend(&seat.turn))
            .flatten();
        let outcome = self.wait_for_approval(seat, approval, cancel, shown);
        if let Some(suspension) = suspension {
            suspension.resume(|| cancel.load(Ordering::SeqCst))?;
        }
        outcome
    }

    fn wait_for_approval(
        self: &Arc<Self>,
        seat: &ApprovalSeat,
        approval: &Approval,
        cancel: &AtomicBool,
        shown: &dyn Fn() -> bool,
    ) -> Result<Verdict> {
        let conversation = &seat.conversation;
        let options: Vec<Value> = approval
            .choices
            .iter()
            .map(|choice| {
                json!({"id":choice.id,"label":choice.label,"decision":decision_name(choice.decision)})
            })
            .collect();
        // Planning may wait for a specialist or draft review inside its turn.
        // The shared orchestration loop cannot decide these dialogs in time.
        let planning_dependency = seat.role.starts_with("planning-")
            || seat.role == crate::lean::PLAN_REVIEWER
                && self.store.workflow(conversation)?.planning();
        let decider = if !self.config_snapshot().policy.single_agent
            && self.store.approval_mode(conversation)? == store::AUTONOMOUS
            && !crate::lean::ORCHESTRATION_ROLES.contains(&seat.role.as_str())
            && !planning_dependency
        {
            "orchestrator"
        } else {
            "user"
        };
        let options = Value::Array(options);
        let request = self.store.open_approval(
            conversation,
            &store::ApprovalRequest {
                turn: &seat.turn,
                role: &seat.role,
                provider: &seat.provider,
                kind: kind_name(approval.kind),
                summary: &approval.summary,
                options: &options,
                fingerprint: &approval.fingerprint,
                decider,
            },
        )?;
        if decider == "orchestrator" {
            self.ask_orchestrator_to_decide(seat, &request, approval)?;
        }
        loop {
            if cancel.load(Ordering::SeqCst) {
                // Nothing is pressed; the wait loop then handles the cancel.
                self.store
                    .close_approval(conversation, &request, "cancelled")?;
                return Ok(Verdict::AnsweredInTerminal);
            }
            let (state, choice, _) = self.store.approval_state(&request)?;
            match (state.as_str(), choice) {
                ("answered", Some(choice)) => return Ok(Verdict::Choose(choice)),
                ("closed", _) => return Ok(Verdict::AnsweredInTerminal),
                _ => {}
            }
            if !shown() {
                self.store
                    .close_approval(conversation, &request, "answered in the terminal")?;
                return Ok(Verdict::AnsweredInTerminal);
            }
            if let Some(choice) = one_time_choice(approval)
                && automatic_approval_mode(
                    &self.store.approval_mode(conversation)?,
                    self.config_snapshot().policy.single_agent,
                )
            {
                // The user may enable automatic approvals while the dialog is open.
                match self
                    .store
                    .answer_approval(conversation, &request, &choice, "runtime")
                {
                    Ok(()) => return Ok(Verdict::Choose(choice)),
                    Err(error) => {
                        if self.store.approval_state(&request)?.0 == "open"
                            && automatic_approval_mode(
                                &self.store.approval_mode(conversation)?,
                                self.config_snapshot().policy.single_agent,
                            )
                        {
                            return Err(error);
                        }
                    }
                }
            }
            std::thread::sleep(Duration::from_millis(100));
        }
    }

    fn ask_orchestrator_to_decide(
        self: &Arc<Self>,
        seat: &ApprovalSeat,
        request: &str,
        approval: &Approval,
    ) -> Result<()> {
        let choices = approval
            .choices
            .iter()
            .map(|choice| {
                format!(
                    prompts::template!(APPROVAL_CHOICE),
                    choice.id,
                    choice.label,
                    decision_name(choice.decision)
                )
            })
            .collect::<Vec<_>>()
            .join("\n");
        let text = format!(
            prompts::template!(APPROVAL_REQUEST),
            seat.role,
            seat.turn,
            seat.provider,
            crate::lean::prompt_context::untrusted("CLI dialog", &approval.summary),
            request = request,
            choices = choices
        );
        self.store
            .add_message(&seat.conversation, crate::lean::ORCHESTRATOR_EVENT, &text)?;
        self.wake(&seat.conversation);
        Ok(())
    }

    /// The orchestrator's decision on an approval put to it.
    pub(in crate::lean) fn decide_approval_tool(
        &self,
        conversation: &str,
        args: &Value,
    ) -> Result<Value> {
        let request = crate::lean::turn_result::required_text(args, "request")?;
        let choice = crate::lean::turn_result::required_text(args, "choice")?;
        let (state, _, decider) = self.store.approval_state(&request)?;
        if choice == "escalate_to_user" {
            let explanation = crate::lean::turn_result::required_text(args, "explanation")?;
            if decider != "user" && state == "open" {
                self.store.escalate_approval(conversation, &request)?;
                self.notice(
                    conversation,
                    &format!(
                        "An agent's approval request {request} needs your decision: {}",
                        crate::lean::tasks::bound(&explanation, 600)
                    ),
                );
            }
            return Ok(json!({"request":request,"state":"awaiting_user"}));
        }
        self.store
            .answer_approval(conversation, &request, &choice, "orchestrator")?;
        Ok(json!({"request":request,"state":"answered","choice":choice}))
    }

    /// The user's decision on an approval, from the terminal UI.
    pub fn answer_approval(&self, conversation: &str, request: &str, choice: &str) -> Result<()> {
        self.store
            .answer_approval(conversation, request, choice, "user")
    }

    pub fn approval_mode(&self, conversation: &str) -> Result<String> {
        self.store.approval_mode(conversation)
    }

    pub fn set_approval_mode(&self, conversation: &str, mode: &str) -> Result<()> {
        self.store.set_approval_mode(conversation, mode)
    }
}

/// The handler a session calls for each dialog of this turn.
pub(in crate::lean) fn approver(
    core: &Core,
    conversation: &str,
    role: &str,
    turn: &str,
    spec: &crate::lean::agent::Spec,
) -> Arc<approvals::Approver> {
    let weak = core.weak.get().expect("core weak reference").clone();
    let mut directories = vec![spec.cwd.clone()];
    directories.extend(spec.add_dirs.iter().cloned());
    let seat = ApprovalSeat {
        conversation: conversation.to_owned(),
        role: role.to_owned(),
        turn: turn.to_owned(),
        provider: crate::lean::agent::name(spec.provider).to_owned(),
        directories,
    };
    Arc::new(move |approval, cancel, shown| {
        let core = weak
            .upgrade()
            .ok_or_else(|| Error::Invalid("daemon stopped".into()))?;
        core.settle_approval(&seat, approval, cancel, shown)
    })
}

#[cfg(test)]
#[path = "approvals/tests.rs"]
mod tests;
