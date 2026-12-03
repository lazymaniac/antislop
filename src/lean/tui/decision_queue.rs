//! Every decision that waits for the user, merged into one arrival-ordered
//! queue, plus the submit state pinned to each item.
//!
//! The queue is a pure function of the conversation's event stream: the
//! frontend rebuilds its view from sequence 0 whenever the user switches
//! conversation or reconnects, so an item is placed by the sequence of the
//! event that queued it. No arrival log, cursor or age is kept per item — an
//! escalated approval is re-stamped to the escalation event, and an elapsed
//! time would then disagree with the position that re-stamping produced.
//!
//! The head also owns the chat surface's keys for as long as it waits, which is
//! what keeps one key reaching exactly one consumer: see
//! [`super::App::route_head_keys`] for the split and [`super::App::head_keys`]
//! for the rule the dock names in its key hint.

use super::{Focus, NavigationFocus, interview, view};
use crate::lean::daemon::{SessionActionKind, SessionActionResult};
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use serde_json::Value;

/// Which decision a queue slot or a submit state refers to.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(in crate::lean::tui) enum QueueId {
    /// CLI approval dialog, by its daemon request id.
    Approval(String),
    /// Interview or scope question, by the sequence of the event that raised it.
    Question(u64),
    /// A session completion, by its arrival sequence.
    Completion(u64),
}

/// How far sending an approval answer has gotten.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(in crate::lean::tui) enum Submit {
    /// Nothing has been sent for this decision yet.
    Idle,
    Sending {
        operation_id: String,
        answer: String,
    },
    /// The daemon accepted the answer; the decision stays queued until it
    /// resolves, so no second answer is sent.
    Accepted {
        operation_id: String,
        answer: String,
    },
    /// The daemon may have accepted the answer before the reply was lost.
    AwaitingResolution {
        operation_id: String,
        answer: String,
        error: String,
    },
    Failed {
        operation_id: String,
        answer: String,
        error: String,
    },
}

impl Submit {
    /// Id of this submit's operation; `None` while nothing was sent.
    #[cfg(test)]
    pub(in crate::lean::tui) fn operation(&self) -> Option<&str> {
        match self {
            Self::Idle => None,
            Self::Sending { operation_id, .. }
            | Self::Accepted { operation_id, .. }
            | Self::AwaitingResolution { operation_id, .. }
            | Self::Failed { operation_id, .. } => Some(operation_id),
        }
    }

    /// Whether an answer has been sent and may still resolve the decision.
    pub(in crate::lean::tui) fn pending(&self) -> bool {
        matches!(
            self,
            Self::Sending { .. } | Self::Accepted { .. } | Self::AwaitingResolution { .. }
        )
    }

    /// Raw daemon or transport error for the last answer.
    pub(in crate::lean::tui) fn error(&self) -> Option<&str> {
        match self {
            Self::Failed { error, .. } | Self::AwaitingResolution { error, .. } => Some(error),
            _ => None,
        }
    }
}

/// A completion action's local state, retained while history is replayed.
pub(super) struct SessionActionSubmission {
    pub(super) action: SessionActionKind,
    pub(super) operation_id: String,
    /// Reapply the attempt only after projecting the history it was made on.
    pub(super) after: u64,
    pub(super) result: Option<SessionActionResult>,
    /// The request may have been accepted even though its reply was lost.
    pub(super) delivery_uncertain: bool,
    /// Same-action messages projected on this card while the reply is pending.
    pub(super) observed_requests: Vec<view::SessionActionSettlement>,
}

pub(super) struct SessionActionReceipt {
    completion: u64,
    operation_id: String,
}

/// One decision waiting for the user, with the arrival key that orders it.
#[derive(Debug, PartialEq)]
pub(in crate::lean::tui) struct Decision<'a> {
    pub id: QueueId,
    /// Sequence of the event that queued this decision.
    pub seq: u64,
    /// Projected state a renderer shows and an answer acts on.
    pub subject: Subject<'a>,
}

/// Projected state behind one queued decision.
#[derive(Debug, PartialEq)]
pub(in crate::lean::tui) enum Subject<'a> {
    Approval(&'a view::PendingApproval),
    /// Answer form of a live interview or scope question.
    Question(&'a interview::Form),
    /// The session's active `TranscriptCard::Completion`.
    Completion(&'a view::TranscriptCard),
}

impl Decision<'_> {
    /// How many options a confirm can choose: an interview question counts its
    /// free-text answer as one, because the dock offers it as a row.
    pub(in crate::lean::tui) fn option_count(&self) -> usize {
        match self.subject {
            Subject::Approval(approval) => approval.options.len(),
            Subject::Question(form) => form.question.options.len() + 1,
            Subject::Completion(view::TranscriptCard::Completion { actions, .. }) => actions.len(),
            Subject::Completion(_) => 0,
        }
    }
}

/// Where the answer to one queue head goes, and what it says: the head read off
/// the queue as owned data, because the queue borrows the view that answering
/// changes.
enum Confirmation {
    /// Answer this CLI approval dialog with this option id.
    Approval { request: String, choice: String },
    /// Answer this interview or scope question with this text.
    Question { answer: String },
    /// Choose this action of the session's active completion.
    Completion { index: usize },
    /// Raise the option that asks the user to write the answer, and open the
    /// surface that collects it, because no option of a question carries text
    /// the user has not typed yet.
    OpenAnswer { event: u64, option: usize },
}

/// How far the queue head reaches into the chat surface's keys, read from the
/// state that decides it so that the dock's hint and the keyboard apply one
/// rule rather than two that can drift apart.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::lean::tui) struct HeadKeys {
    /// Whether a plain Enter confirms the head instead of sending chat.
    pub(in crate::lean::tui) confirm: bool,
    /// Whether the keys that name or move a highlighted option — the arrows,
    /// the tabs, the digits and the page keys — belong to the head.
    pub(in crate::lean::tui) selection: bool,
}

impl HeadKeys {
    /// The claim of a surface no decision holds: nothing, so every key keeps
    /// the meaning the chat surface gives it.
    pub(in crate::lean::tui) const NONE: Self = Self {
        confirm: false,
        selection: false,
    };
}

/// The queue head as far as one keystroke needs it: which decision waits,
/// how many options it offers, which one the dock highlights now, and what
/// that lets it claim of the chat keys. `None` while nothing waits at the
/// head, or while another surface holds the keys. Reading the queue once for
/// the whole key is what keeps the rule a key is tested against from
/// disagreeing with the option that key names.
struct HeadSnapshot {
    id: QueueId,
    options: usize,
    raised: usize,
    keys: HeadKeys,
    /// The event that queued this head's own painted body, when the dock paints
    /// one under it. Only a question's does, and only while its answer surface
    /// or scope summary is on screen; `None` for every other head, including a
    /// question that waits behind one, whose rows the dock never shows.
    body: Option<u64>,
}

impl HeadSnapshot {
    /// The option a confirm posts for this head, or `None` while it offers
    /// nothing to confirm at all.
    fn confirmable(&self) -> Option<usize> {
        (self.options > 0).then_some(self.raised)
    }

    /// The option an arrow or tab step names from the one highlighted now, or
    /// `None` where the list has no further option to move to. At either end
    /// of the list the head cannot answer the key, so the key keeps the
    /// meaning the chat surface gives it — a head already at its first option
    /// never swallows the history recall an Up performs, and one already at
    /// its last never swallows the restore a Down performs.
    fn stepped(&self, backwards: bool) -> Option<usize> {
        let option = if backwards {
            self.raised.saturating_sub(1)
        } else {
            self.raised + 1
        };
        (option < self.options && option != self.raised).then_some(option)
    }

    /// The option a `1`-`9` digit names, or `None` where it counts past the
    /// options this head offers and so is the chat text it has always been.
    fn named(&self, digit: char) -> Option<usize> {
        let option = usize::from(digit as u8 - b'1');
        (option < self.options).then_some(option)
    }
}

impl super::App {
    /// Every decision the user must answer, ordered by the event sequence that
    /// queued it. An approval joins when the user owns it (escalation moves it
    /// from the orchestrator to the user at that moment), a question joins
    /// while its answer form is still open, and the session completion joins
    /// until its work continues.
    pub(in crate::lean::tui) fn decision_queue(&self) -> Vec<Decision<'_>> {
        let mut queue = self
            .view
            .approvals
            .iter()
            .filter(|approval| approval.awaits_user())
            .map(|approval| Decision {
                id: QueueId::Approval(approval.request.clone()),
                seq: approval.seq,
                subject: Subject::Approval(approval),
            })
            .collect::<Vec<_>>();
        if let Some(form) = self.live_question() {
            queue.push(Decision {
                id: QueueId::Question(form.event),
                seq: form.event,
                subject: Subject::Question(form),
            });
        }
        if let Some(card @ view::TranscriptCard::Completion { seq, .. }) =
            self.view.active_completion()
        {
            queue.push(Decision {
                id: QueueId::Completion(*seq),
                seq: *seq,
                subject: Subject::Completion(card),
            });
        }
        // Sorting is stable, so items that share a sequence — possible only
        // when an event omitted it — keep the order the view holds them in.
        queue.sort_by_key(|decision| decision.seq);
        queue
    }

    /// How many decisions wait for an answer, which is what the header counts:
    /// every decision the dock can put in front of the user, plus a dialog the
    /// daemon asked the orchestrator to decide. The user cannot answer such a
    /// dialog yet, so it is not queued — and when the daemon escalates it, the
    /// queue takes it over and the header counts it from there, which is what
    /// keeps the two from counting one dialog twice.
    pub(in crate::lean::tui) fn decisions_waiting(&self) -> usize {
        self.decision_queue().len() + self.decisions_left_with_orchestrator()
    }

    /// Dialogs that wait on the orchestrator rather than on the user. The queue
    /// leaves them out — see [`view::PendingApproval::awaits_user`], the rule
    /// this inverts — so no dock row, `1 of N` label or stage card counts them;
    /// only the header says one is pending, because the user is still waiting
    /// on an answer someone else holds.
    fn decisions_left_with_orchestrator(&self) -> usize {
        self.view
            .approvals
            .iter()
            .filter(|approval| !approval.awaits_user())
            .count()
    }

    /// The question this conversation still owes an answer: the view shows it,
    /// and its form belongs to this event and has not been sent.
    pub(in crate::lean::tui) fn live_question(&self) -> Option<&interview::Form> {
        let (event, _) = self.view.interview_question.as_ref()?;
        self.interview_forms
            .get(&self.conversation)
            .filter(|form| form.event == *event && !form.sent)
    }

    /// How far this conversation has gotten sending an answer for `id`. An
    /// item no one has answered yet is [`Submit::Idle`].
    pub(in crate::lean::tui) fn submission(&self, id: &QueueId) -> Submit {
        self.decision_submissions
            .get(&(self.conversation.clone(), id.clone()))
            .cloned()
            .unwrap_or(Submit::Idle)
    }

    pub(super) fn retire_decision(&mut self, conversation: &str, id: QueueId) {
        let key = (conversation.to_owned(), id);
        self.decision_submissions.remove(&key);
        self.raised_options.remove(&key);
    }

    /// The option the dock highlights for `decision`: the one the user raised
    /// with an earlier click, or the decision's own default — the interview
    /// form's cursor, the completion card's choice, and for a CLI approval the
    /// first option. Always an index into [`Decision::option_count`].
    pub(in crate::lean::tui) fn head_option(&self, decision: &Decision<'_>) -> usize {
        let default = match decision.subject {
            Subject::Question(form) => form.selected,
            Subject::Completion(view::TranscriptCard::Completion { selected, .. }) => *selected,
            // An approval, and a completion card that is not the active one,
            // start on their first option.
            _ => 0,
        };
        let raised = self
            .raised_options
            .get(&(self.conversation.clone(), decision.id.clone()))
            .copied()
            .unwrap_or(default);
        // A re-published dialog or a rebuilt card can offer fewer options than
        // the one raised, so the highlight falls back instead of pointing past
        // the rows the dock paints.
        raised.min(decision.option_count().saturating_sub(1))
    }

    /// Record that the user raised `option` of the queued decision `id` as the
    /// one to confirm. Only a click on the raised option posts, so the raise has
    /// to show wherever that decision carries its own cursor: the interview
    /// form and the session completion card.
    pub(in crate::lean::tui) fn raise_head_option(&mut self, id: &QueueId, option: usize) {
        self.raised_options
            .insert((self.conversation.clone(), id.clone()), option);
        match id {
            QueueId::Question(event) => {
                if let Some(form) = self.interview_forms.get_mut(&self.conversation)
                    && form.event == *event
                {
                    form.selected = option;
                }
            }
            QueueId::Completion(_) => self.view.raise_completion_action(option),
            QueueId::Approval(_) => {}
        }
    }

    /// Send the answer that confirms `option` of the queue head. The dock calls
    /// this for the row the user clicked and the keyboard step for the option it
    /// already highlights, so a click and a key post the same answer. A question's
    /// own-answer option opens the answer surface instead of sending: until the
    /// user types there is no answer to confirm. An approval keeps its own
    /// guard, because the dock repaints its confirm row until the daemon
    /// resolves the dialog.
    pub(in crate::lean::tui) fn confirm_head_option(&mut self, option: usize) {
        let Some(confirmation) = self.head_confirmation(option) else {
            return;
        };
        self.apply_confirmation(confirmation);
    }

    /// Confirm the displayed option. The send guard prevents a second attempt
    /// while an answer is pending. After refusal the selected option is sent,
    /// whether the user keeps the same choice or deliberately changes it.
    fn head_confirmation(&self, option: usize) -> Option<Confirmation> {
        let head = self.decision_queue().into_iter().next()?;
        match (&head.id, head.subject) {
            // The dialog answers with one of its own option ids. The daemon
            // rejects free text here, which is why a reply the user typed never
            // reaches this arm.
            (QueueId::Approval(request), Subject::Approval(approval)) => {
                let choice = approval.options.get(option).map(|(id, ..)| id.clone())?;
                Some(Confirmation::Approval {
                    request: (*request).clone(),
                    choice,
                })
            }
            // A question answers with an option label, or opens the surface that
            // collects a typed reply when its own-answer row is the one raised:
            // there is nothing to send until the user writes one.
            (QueueId::Question(event), Subject::Question(form)) => {
                if option == form.question.options.len() {
                    return Some(Confirmation::OpenAnswer {
                        event: *event,
                        option,
                    });
                }
                let answer = form.question.options.get(option)?.label.clone();
                Some(Confirmation::Question { answer })
            }
            // A session action names itself, and the completion that offered it
            // still has to be offering it.
            (QueueId::Completion(_), Subject::Completion(card)) => {
                let view::TranscriptCard::Completion { actions, .. } = card else {
                    // The queue offers a completion card as a decision and
                    // nothing else, so any other card was withdrawn between the
                    // queue being built and this answer.
                    return None;
                };
                (option < actions.len()).then_some(Confirmation::Completion { index: option })
            }
            // A queue slot always names its own kind of decision, so an answer
            // meant for another kind has no head here to answer.
            _ => None,
        }
    }

    /// Post one decision's answer. The decision still has to be waiting: the
    /// daemon may have settled it, or the completion may have withdrawn itself,
    /// between the highlight and the confirm.
    fn apply_confirmation(&mut self, confirmation: Confirmation) {
        match confirmation {
            Confirmation::Approval { request, choice } => {
                self.send_approval_decision(request, &choice);
            }
            Confirmation::Question { answer } => self.send_interview_answer(answer),
            Confirmation::Completion { index } => {
                if !self.select_session_action(index) {
                    self.notice = Some("That completion no longer waits for a choice.".into());
                }
            }
            Confirmation::OpenAnswer { event, option } => {
                if let Some(form) = self
                    .interview_forms
                    .get_mut(&self.conversation)
                    .filter(|form| form.event == event)
                {
                    form.selected = option;
                    form.visible = true;
                }
            }
        }
    }

    /// The chat surface the queue head may hold, and nothing else: the graph,
    /// the workbench panes and the attached CLI, the agent composer, the plan
    /// review and an open comment editor each keep their own Enter and their own
    /// digits, and an expanded graph card keeps the dock's rows. The focus test
    /// is what protects the workbench tab digits: leaving the composer for the
    /// workbench content leaves `background_focus` on chat, so a focus-blind
    /// rule would take a digit that belongs to a tab.
    fn chat_surface_holds_keys(&self) -> bool {
        self.navigation.background_focus == Focus::Chat
            && matches!(
                self.navigation.focus,
                NavigationFocus::Chat | NavigationFocus::Composer
            )
            && self.editor.is_none()
            && self.plan_view.is_none()
            && !self.details.as_ref().is_some_and(|details| details.editing)
            && self.graph_expanded.is_none()
    }

    /// What the decision at the head of the queue claims of the chat surface's
    /// keys, for a caller that already knows a decision waits — a frame reads
    /// that off the head it built, a keystroke off the snapshot it read.
    ///
    /// `confirm` is a plain Enter; `selection` is the keys that name or move a
    /// highlighted option. The two differ in exactly one state: something is
    /// written to send and the terminal tells Ctrl+Enter from Enter. There the
    /// draft keeps its own send, so the head takes only the Enter the send no
    /// longer needs, and the keys that edit a draft — history recall, the focus
    /// cycle, the transcript scroll — stay with the composer. Anywhere else the
    /// head either holds everything or nothing at all.
    pub(in crate::lean::tui) fn head_keys(&self) -> HeadKeys {
        let held = self.chat_surface_holds_keys();
        let drafted = !self.input.is_empty();
        HeadKeys {
            confirm: held && (!drafted || self.enhanced_keyboard),
            selection: held && !drafted,
        }
    }

    /// Give one chat key to the queue head, or delegate it. `Some` is the head
    /// consuming the key, so no second surface sees it.
    ///
    /// Enter confirms the option the dock highlights. Ctrl+Enter, its partner
    /// for sending chat, goes to chat. Alt+Enter is delegated so that it keeps
    /// inserting a newline and can never gain a confirm or a scroll meaning.
    /// Up/Down and Tab/BackTab move the highlight and a digit names one,
    /// PgUp/PgDn page the body the dock paints under this head — all only while
    /// nothing is written to send, so a draft keeps today's history recall,
    /// focus cycle and transcript scroll. A head the dock shows as its rows
    /// alone has no such body, so those keys stay the transcript's. Esc is
    /// never claimed: it keeps the draft-stash and navigation effects it has
    /// today, so it can neither answer a head nor take one out of the queue.
    pub(in crate::lean::tui) fn route_head_keys(&mut self, key: KeyEvent) -> Option<bool> {
        let control = key.modifiers.contains(KeyModifiers::CONTROL);
        let alt = key.modifiers.contains(KeyModifiers::ALT);
        // One read of the queue for the whole key: the head, the option it
        // highlights and what it claims of these keys all come from that one
        // state, so a key is never claimed by a rule that disagrees with the
        // option it names.
        let head = self.keystroke_head()?;
        if key.code == KeyCode::Enter && !alt && head.keys.confirm {
            if control {
                self.submit();
            } else if let Some(option) = head.confirmable() {
                // The keyboard confirms what the dock highlights; there is no
                // row to name a slot for.
                self.confirm_head_option(option);
            }
            return Some(true);
        }
        if !head.keys.selection {
            return None;
        }
        match key.code {
            KeyCode::Up | KeyCode::Down | KeyCode::Tab | KeyCode::BackTab => {
                let option = head.stepped(matches!(key.code, KeyCode::Up | KeyCode::BackTab))?;
                self.raise_head_option(&head.id, option);
                Some(true)
            }
            KeyCode::Char(digit @ '1'..='9') if !control && !alt => {
                let option = head.named(digit)?;
                self.raise_head_option(&head.id, option);
                Some(true)
            }
            KeyCode::PageUp | KeyCode::PageDown => {
                self.scroll_head_body(head.body?, key.code == KeyCode::PageDown);
                Some(true)
            }
            _ => None,
        }
    }

    /// The queue head, what it offers and what it claims, read once for one
    /// keystroke. `None` while nothing waits at the head or another surface
    /// holds the keys, which is every chat key the head leaves alone. A
    /// snapshot of the queue rather than a borrow of it, because raising an
    /// option changes the view the queue reads.
    fn keystroke_head(&self) -> Option<HeadSnapshot> {
        let queue = self.decision_queue();
        let head = queue.first()?;
        let keys = self.head_keys();
        if keys == HeadKeys::NONE {
            return None;
        }
        // The body these keys page is the one the dock paints under this head,
        // which is the head's own rows or nothing: a question queued behind a
        // dialog has its answer surface in the view but no body on screen, and
        // paging it would take a page key away from the transcript while
        // nothing on screen moved.
        let body = match head.subject {
            Subject::Question(form) if self.question_body_is_shown(form) => Some(form.event),
            _ => None,
        };
        Some(HeadSnapshot {
            id: head.id.clone(),
            options: head.option_count(),
            raised: self.head_option(head),
            keys,
            body,
        })
    }

    /// Whether the dock paints a question's own body under the head line: its
    /// answer surface is open, or a scope summary reproduces a paragraph there.
    /// One rule, read by the frame that reserves the rows for it and by the
    /// keys that page it, so a page key can never name a body the dock is not
    /// painting.
    pub(in crate::lean::tui) fn question_body_is_shown(&self, form: &interview::Form) -> bool {
        form.visible || self.view.scope_confirmation_summary.is_some()
    }

    /// Page the body the dock paints under the queue head, named by the event
    /// that queued it. Only a question head has one; every other head leaves
    /// PgUp and PgDn as the transcript scroll `chat_key` gives them.
    fn scroll_head_body(&mut self, event: u64, down: bool) {
        if let Some(form) = self
            .interview_forms
            .get_mut(&self.conversation)
            .filter(|form| form.event == event)
        {
            form.scroll_question_rows(down);
        }
    }

    /// Send the confirmed choice if this approval has no pending answer.
    pub(super) fn send_approval_decision(&mut self, request: String, choice: &str) {
        let id = QueueId::Approval(request.clone());
        if self.submission(&id).pending() {
            return;
        }
        if self.history_replay_pending() {
            self.notice =
                Some("Wait for session history to catch up before answering an approval.".into());
            return;
        }
        let conversation = self.conversation.clone();
        let operation_id = crate::id();
        let answer = choice.to_owned();
        self.decision_submissions.insert(
            (conversation.clone(), id),
            Submit::Sending {
                operation_id: operation_id.clone(),
                answer,
            },
        );
        let client = self.client.clone();
        let updates = self.updates.clone();
        let choice = choice.to_owned();
        std::thread::spawn(move || {
            let (result, delivery_uncertain) = client.submit_approval_answer(
                conversation.clone(),
                request.clone(),
                operation_id.clone(),
                choice,
            );
            let _ = updates.send(crate::lean::tui::Update::ApprovalResult {
                conversation,
                request,
                operation_id,
                result,
                delivery_uncertain,
            });
        });
    }

    /// Settle the submit a confirm of this queue's head started. Only the
    /// conversation and operation that sent it settle anything: a reply for an
    /// older attempt, or for another conversation's decision, arrives on the
    /// same shared channel and belongs to that submit.
    pub(super) fn apply_approval_result(&mut self, update: crate::lean::tui::Update) {
        let crate::lean::tui::Update::ApprovalResult {
            conversation,
            request,
            operation_id,
            result,
            delivery_uncertain,
        } = update
        else {
            unreachable!()
        };
        let key = (conversation, QueueId::Approval(request));
        let Some(Submit::Sending {
            operation_id: pending,
            answer,
        }) = self.decision_submissions.get(&key)
        else {
            return;
        };
        if *pending != operation_id {
            return;
        }
        let answer = answer.clone();
        let settled = match result {
            Ok(()) => Submit::Accepted {
                operation_id,
                answer,
            },
            Err(error) if delivery_uncertain => Submit::AwaitingResolution {
                operation_id,
                answer,
                error,
            },
            Err(error) => Submit::Failed {
                operation_id,
                answer,
                error,
            },
        };
        self.decision_submissions.insert(key, settled);
    }

    /// Whether a `1`-`9` digit still names an action of the session completion
    /// rather than an option of whatever decision heads the queue. Either no
    /// decision waits, which is the chat surface with nothing queued, or the
    /// completion itself heads it. A completion queued behind another decision
    /// keeps its digits as the chat text they have always been, because only
    /// the head answers a digit and a digit that raised an action the user
    /// never confirmed is a request the daemon has to undo.
    pub(in crate::lean::tui) fn completion_heads_the_queue(&self) -> bool {
        self.decision_queue()
            .first()
            .is_none_or(|head| matches!(head.id, QueueId::Completion(_)))
    }

    /// Apply a reply to the completion and attempt that dispatched it. The
    /// card may be absent from the view while its conversation is replaying.
    pub(super) fn apply_session_action_result(&mut self, update: super::Update) {
        let super::Update::SessionAction {
            conversation,
            completion,
            operation_id,
            action,
            result,
            delivery_uncertain,
        } = update
        else {
            unreachable!()
        };
        let Some(submission) = self
            .session_action_submissions
            .get_mut(&conversation)
            .and_then(|completions| completions.get_mut(&completion))
            .and_then(|items| {
                items.iter_mut().find(|item| {
                    item.action == action
                        && item.operation_id == operation_id
                        && item.result.is_none()
                })
            })
        else {
            return;
        };
        submission.result = Some(result.clone());
        submission.delivery_uncertain = delivery_uncertain;
        let after = submission.after;
        let observed = match result {
            SessionActionResult::Queued { message } => submission
                .observed_requests
                .iter()
                .find(|request| request.message == message),
            // Same-text history can be from another client. A lost reply
            // supplies no message ID and does not resolve that ambiguity.
            _ if delivery_uncertain => None,
            _ => submission.observed_requests.last(),
        }
        .copied();
        if !delivery_uncertain {
            submission.observed_requests.clear();
        }
        if let SessionActionResult::Queued { message } = result
            && message > 0
        {
            self.session_action_acknowledgements
                .entry(conversation.clone())
                .or_default()
                .insert(
                    message,
                    SessionActionReceipt {
                        completion,
                        operation_id,
                    },
                );
        }
        if let Some(settlement) = observed {
            self.retire_session_action(&conversation, settlement);
        }
        if conversation == self.conversation {
            if observed.is_none() && after <= self.view.after {
                self.view
                    .set_local_session_action_result(completion, action, result, after);
            }
            self.resolve_deferred_action_messages();
        }
    }

    pub(super) fn action_message_origin(&self, event: &Value) -> view::ActionMessageOrigin {
        use view::ActionMessageOrigin;
        if event["kind"] != "message" {
            return ActionMessageOrigin::Latest;
        }
        let Some((action, message)) = view::session_action_message(&event["payload"]) else {
            return ActionMessageOrigin::Latest;
        };
        let latest = self.view.completion_seq(&view::CompletionTarget::Latest);
        let at = event["seq"].as_u64().unwrap_or(self.view.after);
        self.session_action_message_origin(action, message, at, latest)
    }

    fn session_action_message_origin(
        &self,
        action: SessionActionKind,
        message: u64,
        at: u64,
        latest: Option<u64>,
    ) -> view::ActionMessageOrigin {
        use view::ActionMessageOrigin;

        if let Some(receipt) = self
            .session_action_acknowledgements
            .get(&self.conversation)
            .and_then(|receipts| receipts.get(&message))
        {
            return ActionMessageOrigin::Completion(receipt.completion);
        }
        // A same-text message might come from an earlier submission or
        // another client. Poll boundaries and refusals supply no message ID.
        let earlier_attempt_could_match = self
            .session_action_submissions
            .get(&self.conversation)
            .into_iter()
            .flatten()
            .filter(|&(&completion, _)| Some(completion) != latest)
            .flat_map(|(_, submissions)| submissions)
            .any(|item| {
                item.action == action
                    && item.after < at
                    && (item.result.is_none() || item.delivery_uncertain)
            });
        if earlier_attempt_could_match {
            ActionMessageOrigin::Unconfirmed
        } else {
            ActionMessageOrigin::Latest
        }
    }

    fn resolve_deferred_action_messages(&mut self) {
        use view::ActionMessageOrigin;

        let mut deferred: Vec<_> = self.view.deferred_action_messages().collect();
        let conversation = self.conversation.clone();
        deferred.sort_unstable_by_key(|(message, _, _, _)| *message);
        for (message, action, at, latest) in deferred {
            let completion = match self.session_action_message_origin(action, message, at, latest) {
                ActionMessageOrigin::Completion(completion) => Some(completion),
                ActionMessageOrigin::Latest => latest,
                ActionMessageOrigin::Unconfirmed => None,
            };
            if let Some(completion) = completion
                && let Some(settlement) = self
                    .view
                    .resolve_action_message(completion, action, message)
            {
                self.retire_session_action(&conversation, settlement);
            }
        }
    }

    /// Restore local results once replay reaches the history seen at dispatch.
    pub(super) fn restore_session_action_status(&mut self) {
        let Some(completions) = self.session_action_submissions.get(&self.conversation) else {
            return;
        };
        for (completion, submissions) in completions {
            for item in submissions {
                if item.after <= self.view.after {
                    self.view.set_local_session_action_result(
                        *completion,
                        item.action,
                        item.result
                            .clone()
                            .unwrap_or(SessionActionResult::Queued { message: 0 }),
                        item.after,
                    );
                }
            }
        }
    }

    /// Retire the acknowledged attempt when its persisted request arrives.
    /// While a reply is pending, remember same-card observations so an exact
    /// acknowledgement can distinguish independent requests with the same text.
    pub(super) fn retire_session_action(
        &mut self,
        conversation: &str,
        settlement: view::SessionActionSettlement,
    ) {
        use std::collections::hash_map::Entry;

        let view::SessionActionSettlement {
            completion,
            action,
            requested_at,
            message,
        } = settlement;
        let receipt = self
            .session_action_acknowledgements
            .get(conversation)
            .and_then(|receipts| receipts.get(&message));
        let Some(completions) = self.session_action_submissions.get_mut(conversation) else {
            return;
        };
        if let Entry::Occupied(mut entry) = completions.entry(completion) {
            entry.get_mut().retain_mut(|item| {
                let matches_request = receipt.map_or_else(
                    || {
                        item.after < requested_at
                            && !matches!(
                                &item.result,
                                Some(SessionActionResult::Queued { message: acknowledged })
                                    if *acknowledged != message
                            )
                    },
                    |receipt| item.operation_id == receipt.operation_id,
                );
                if item.action != action || !matches_request {
                    return true;
                }
                if receipt.is_none() && (item.result.is_none() || item.delivery_uncertain) {
                    if !item
                        .observed_requests
                        .iter()
                        .any(|request| request.message == message)
                    {
                        item.observed_requests.push(settlement);
                    }
                    return true;
                }
                false
            });
            if entry.get().is_empty() {
                entry.remove();
            }
        }
        if completions.is_empty() {
            self.session_action_submissions.remove(conversation);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lean::tui::{App, InputBuffer, Theme, Update, UpdateReceiver, tests::terminal_text};
    use ratatui::{Terminal, backend::TestBackend};
    use serde_json::{Value, json};
    use std::{
        path::Path,
        sync::atomic::Ordering,
        time::{Duration, Instant},
    };

    /// One plain key press, as the frontend's own route receives it.
    fn key(code: KeyCode) -> KeyEvent {
        KeyEvent::new(code, KeyModifiers::NONE)
    }

    /// The chat surface with one CLI approval waiting as the head of the
    /// decision queue: the two options a dialog offers, nothing written to
    /// send, and the focus whose keys the head may hold.
    fn chat_app_with_a_queued_approval() -> App {
        let mut app = App::test_app();
        app.set_focus(Focus::Chat);
        app.view.apply(&approval_requested(
            3,
            "capture",
            "user",
            "Run the capture check",
        ));
        app
    }

    /// Which option of the queued decision `id` the frontend has raised as the
    /// one a confirm posts, which is the option the dock highlights: the same
    /// record the dock reads, since a head nobody moved keeps the answer it
    /// arrived with.
    fn raised(app: &App, id: &QueueId) -> usize {
        app.raised_options
            .get(&(app.conversation.clone(), id.clone()))
            .copied()
            .unwrap_or(0)
    }

    fn event(seq: u64, kind: &str, payload: Value) -> Value {
        json!({"seq": seq, "kind": kind, "payload": payload})
    }

    fn approval_requested(seq: u64, request: &str, decider: &str, summary: &str) -> Value {
        event(
            seq,
            "approval_requested",
            json!({
                "request": request,
                "role": "worker:t1",
                "provider": "codex",
                "summary": summary,
                "decider": decider,
                "options": [
                    {"id": "allow", "label": "Allow", "decision": "allow_once"},
                    {"id": "deny", "label": "Deny", "decision": "deny"}
                ]
            }),
        )
    }

    fn question_requested(seq: u64) -> Value {
        event(
            seq,
            "interview_question",
            json!({
                "id": "scope",
                "context": "Confirm the work scope.",
                "question": "Which scope should the team take?",
                "options": [{"label": "Queue only"}, {"label": "Queue and render"}]
            }),
        )
    }

    fn session_completed(seq: u64) -> Value {
        event(
            seq,
            "session_completed",
            json!({"branch": "antislop/session/queue", "summary": "Queue ordering landed"}),
        )
    }

    fn apply_page(app: &mut App, events: Vec<Value>) {
        apply_history_page(app, events, false);
    }

    fn apply_history_page(app: &mut App, events: Vec<Value>, history_pending: bool) {
        if history_pending {
            let page_end = events
                .last()
                .and_then(|event| event["seq"].as_u64())
                .unwrap_or(app.view.after);
            app.history_bounds
                .entry(app.conversation.clone())
                .or_default()
                .fetch_max(page_end.saturating_add(1), Ordering::SeqCst);
        }
        app.apply_update(Update::Events {
            conversation: app.conversation.clone(),
            generation: app.generation,
            events,
            idle: false,
            observer: false,
        });
    }

    fn switched(app: &mut App, conversation: &str) {
        app.open(conversation.into());
        app.set_focus(Focus::Chat);
    }

    fn replay_app() -> (App, UpdateReceiver) {
        use crate::lean::daemon::Client;

        let (mut app, updates) = App::test_app_with_client(Client::at(Path::new("/dev/null")));
        app.conversation = "session-a".into();
        app.set_focus(Focus::Chat);
        (app, updates)
    }

    fn dispatch_reply(updates: &UpdateReceiver, timeout: Duration) -> Option<Update> {
        let deadline = Instant::now() + timeout;
        loop {
            let update = updates
                .recv_timeout(deadline.saturating_duration_since(Instant::now()))
                .ok()?;
            if matches!(
                update,
                Update::ApprovalResult { .. } | Update::SessionAction { .. }
            ) {
                return Some(update);
            }
        }
    }

    fn dispatched(updates: &UpdateReceiver) -> Update {
        dispatch_reply(updates, Duration::from_secs(3)).expect("confirmation did not dispatch")
    }

    fn assert_no_dispatch(updates: &UpdateReceiver) {
        assert!(
            dispatch_reply(updates, Duration::from_millis(150)).is_none(),
            "a guarded confirmation dispatched an RPC"
        );
    }

    fn frame_text(app: &mut App) -> String {
        let mut terminal = Terminal::new(TestBackend::new(120, 35)).unwrap();
        terminal.draw(|frame| app.draw(frame)).unwrap();
        terminal_text(&terminal)
    }

    fn transcript_text(app: &mut App) -> String {
        let mut terminal = Terminal::new(TestBackend::new(120, 80)).unwrap();
        terminal
            .draw(|frame| app.draw_transcript(frame, frame.area(), &Theme::new(true, false)))
            .unwrap();
        terminal_text(&terminal)
    }

    fn completion_result(
        app: &App,
        seq: u64,
        action: SessionActionKind,
    ) -> Option<SessionActionResult> {
        let Some(view::TranscriptCard::Completion { actions, .. }) = app
            .view
            .completion_for(&view::CompletionTarget::Sequence(seq))
        else {
            panic!("completion {seq} was not projected");
        };
        result_for(actions, action)
    }

    fn pr_success() -> Value {
        event(
            6,
            "session_action_result",
            json!({
                "action": "create_pr",
                "result": {"status": "succeeded", "summary": "PR #12 opened"}
            }),
        )
    }

    fn create_pr_message(event_seq: u64, message_seq: u64) -> Value {
        event(
            event_seq,
            "message",
            json!({
                "seq": message_seq,
                "author": "user",
                "text": "Continue this completed session by creating a pull request for its preserved branch."
            }),
        )
    }

    fn action_turn(seq: u64, kind: &str, turn: &str, messages: &[u64]) -> Value {
        let mut value = event(
            seq,
            kind,
            json!({"role": "orchestrator", "action_messages": messages}),
        );
        value["turn_id"] = json!(turn);
        value
    }

    #[test]
    fn approval_submission_survives_switch_during_replay() {
        let (mut app, updates) = replay_app();
        let approval = approval_requested(501, "cli", "user", "Allow?");
        let head = QueueId::Approval("cli".into());
        apply_page(&mut app, vec![approval.clone()]);
        assert!(app.key(key(KeyCode::Enter)));
        let Update::ApprovalResult {
            conversation,
            request,
            operation_id,
            ..
        } = dispatched(&updates)
        else {
            panic!("expected an approval attempt");
        };
        assert_eq!(conversation, "session-a");
        assert_eq!(request, "cli");
        assert_eq!(
            app.submission(&head).operation(),
            Some(operation_id.as_str())
        );

        switched(&mut app, "session-b");
        switched(&mut app, "session-a");
        app.apply_update(Update::Notice("unrelated transport update".into()));
        apply_history_page(
            &mut app,
            vec![event(1, "notice", json!({"text": "Partial history"}))],
            true,
        );
        assert!(app.decision_queue().is_empty());
        apply_page(&mut app, vec![approval.clone()]);
        assert!(app.key(key(KeyCode::Enter)));
        assert_eq!(
            app.submission(&head).operation(),
            Some(operation_id.as_str())
        );
        assert_no_dispatch(&updates);

        switched(&mut app, "session-b");
        apply_page(&mut app, vec![approval.clone()]);
        app.apply_update(Update::ApprovalResult {
            conversation,
            request,
            operation_id: operation_id.clone(),
            result: Ok(()),
            delivery_uncertain: false,
        });
        assert_eq!(app.submission(&head), Submit::Idle);
        switched(&mut app, "session-a");
        apply_page(&mut app, vec![approval]);
        assert_eq!(
            app.submission(&head),
            Submit::Accepted {
                operation_id,
                answer: "allow".into(),
            }
        );
        assert!(app.key(key(KeyCode::Enter)));
        assert_no_dispatch(&updates);
    }

    #[test]
    fn lost_approval_acknowledgement_keeps_replayed_answer_pending() {
        use crate::lean::daemon::{Client, socket};
        use std::{io::BufReader, os::unix::net::UnixListener};

        let state = tempfile::tempdir().unwrap();
        let listener = UnixListener::bind(socket(state.path())).unwrap();
        let daemon = std::thread::spawn(move || {
            let (stream, _) = listener.accept().unwrap();
            // Read the answer without acknowledging it, as when a daemon
            // disconnects after committing the answer.
            crate::transport::read::<Value>(&mut BufReader::new(stream))
                .unwrap()
                .unwrap()
        });
        let (mut app, updates) = App::test_app_with_client(Client::at(state.path()));
        app.conversation = "session-a".into();
        app.set_focus(Focus::Chat);
        let approval = approval_requested(4, "cli", "user", "Allow?");
        let head = QueueId::Approval("cli".into());
        apply_page(&mut app, vec![approval.clone()]);
        assert!(app.key(key(KeyCode::Enter)));

        let reply = dispatched(&updates);
        let Update::ApprovalResult {
            operation_id,
            result: Err(error),
            delivery_uncertain: true,
            ..
        } = &reply
        else {
            panic!("the lost reply did not preserve delivery uncertainty");
        };
        let request = daemon.join().unwrap();
        assert_eq!(request["request"]["op"], "answer_approval");
        assert_eq!(request["request"]["operation_id"], operation_id.as_str());
        assert_eq!(request["request"]["choice"], "allow");

        switched(&mut app, "session-b");
        switched(&mut app, "session-a");
        apply_page(&mut app, vec![approval]);
        let pending = Submit::AwaitingResolution {
            operation_id: operation_id.clone(),
            answer: "allow".into(),
            error: error.clone(),
        };
        app.apply_update(reply);
        assert_eq!(app.submission(&head), pending);
        assert!(frame_text(&mut app).contains("the daemon disconnected"));
        for code in [KeyCode::Enter, KeyCode::Char('2'), KeyCode::Enter] {
            assert!(app.key(key(code)));
        }
        assert_eq!(app.submission(&head), pending);
        assert_no_dispatch(&updates);

        apply_page(
            &mut app,
            vec![event(5, "approval_resolved", json!({"request": "cli"}))],
        );
        assert_eq!(app.submission(&head), Submit::Idle);
        assert!(app.decision_queue().is_empty());
    }

    #[test]
    fn approval_refusal_during_partial_replay_allows_same_choice_retry() {
        let (mut app, updates) = replay_app();
        let approval = approval_requested(501, "cli", "user", "Allow?");
        let head = QueueId::Approval("cli".into());
        apply_page(&mut app, vec![approval.clone()]);
        assert!(app.key(key(KeyCode::Char('2'))));
        app.input = InputBuffer::with_text("draft for the first session");
        assert!(app.key(key(KeyCode::Enter)));
        let Update::ApprovalResult {
            conversation,
            request,
            operation_id,
            ..
        } = dispatched(&updates)
        else {
            panic!("expected an approval attempt");
        };

        switched(&mut app, "session-b");
        assert!(app.input.is_empty());
        app.input = InputBuffer::with_text("separate draft for the second session");
        switched(&mut app, "session-a");
        assert_eq!(app.input.text, "draft for the first session");
        apply_history_page(
            &mut app,
            vec![event(1, "notice", json!({"text": "Partial history"}))],
            true,
        );
        assert!(app.decision_queue().is_empty());
        let refusal = "daemon refused: the approval choice could not be applied";
        app.apply_update(Update::ApprovalResult {
            conversation: conversation.clone(),
            request: request.clone(),
            operation_id: operation_id.clone(),
            result: Err(refusal.into()),
            delivery_uncertain: false,
        });
        apply_page(&mut app, vec![approval]);
        assert!(frame_text(&mut app).contains(refusal));
        assert!(app.key(key(KeyCode::Enter)));
        let retry = app.submission(&head);
        let Submit::Sending {
            operation_id: retry_id,
            answer,
        } = &retry
        else {
            panic!("the failed approval could not be retried");
        };
        assert_eq!(answer, "deny");
        assert_ne!(retry_id, &operation_id);
        let retry_reply = dispatched(&updates);
        assert!(
            matches!(&retry_reply, Update::ApprovalResult { operation_id, .. } if operation_id == retry_id)
        );
        assert!(app.key(key(KeyCode::Enter)));
        assert_eq!(app.submission(&head), retry);
        assert_no_dispatch(&updates);

        apply_page(
            &mut app,
            vec![event(502, "approval_resolved", json!({"request": request}))],
        );
        assert_eq!(app.submission(&head), Submit::Idle);
        assert!(app.decision_queue().is_empty());
        assert!(
            !app.raised_options
                .contains_key(&(conversation, head.clone()))
        );
        app.apply_update(retry_reply);
        assert_eq!(app.submission(&head), Submit::Idle);
        switched(&mut app, "session-b");
        assert_eq!(app.input.text, "separate draft for the second session");
    }

    #[test]
    fn resolved_approval_cannot_be_resubmitted_from_incomplete_replay() {
        let (mut app, updates) = replay_app();
        let approval = approval_requested(4, "cli", "user", "Allow?");
        let resolved = event(7, "approval_resolved", json!({"request": "cli"}));
        let head = QueueId::Approval("cli".into());
        apply_page(&mut app, vec![approval.clone()]);
        assert!(app.key(key(KeyCode::Enter)));
        let Update::ApprovalResult {
            conversation,
            request,
            operation_id,
            ..
        } = dispatched(&updates)
        else {
            panic!("expected an approval attempt");
        };
        app.apply_update(Update::ApprovalResult {
            conversation,
            request,
            operation_id,
            result: Ok(()),
            delivery_uncertain: false,
        });
        apply_page(&mut app, vec![resolved.clone()]);
        assert_eq!(app.submission(&head), Submit::Idle);

        switched(&mut app, "session-b");
        switched(&mut app, "session-a");
        apply_history_page(&mut app, vec![approval], true);
        assert_eq!(app.decision_queue()[0].id, head);
        assert!(app.key(key(KeyCode::Enter)));
        assert_eq!(app.submission(&head), Submit::Idle);
        assert_no_dispatch(&updates);
        apply_page(&mut app, vec![resolved]);
        assert!(app.decision_queue().is_empty());
    }

    #[test]
    fn completion_submission_survives_switch_during_paged_replay() {
        let (mut app, updates) = replay_app();
        let action = SessionActionKind::ContinueWork;
        apply_page(&mut app, vec![session_completed(501)]);
        assert!(app.key(key(KeyCode::Enter)));
        let reply = dispatched(&updates);
        let Update::SessionAction {
            completion: 501,
            action: SessionActionKind::ContinueWork,
            operation_id,
            result: SessionActionResult::Failed { details },
            delivery_uncertain: false,
            ..
        } = &reply
        else {
            panic!("expected a Continue work transport failure");
        };
        let details = details.clone();
        let operation_id = operation_id.clone();
        switched(&mut app, "session-b");
        switched(&mut app, "session-a");
        apply_page(
            &mut app,
            vec![event(1, "notice", json!({"text": "Partial history"}))],
        );
        assert!(app.decision_queue().is_empty());
        apply_page(&mut app, vec![session_completed(501)]);
        assert!(app.key(key(KeyCode::Enter)));
        assert_eq!(
            completion_result(&app, 501, action),
            Some(SessionActionResult::Queued { message: 0 })
        );
        assert_no_dispatch(&updates);

        app.apply_update(reply);
        assert!(frame_text(&mut app).contains(&details));
        assert_eq!(
            completion_result(&app, 501, action),
            Some(SessionActionResult::Failed {
                details: details.clone()
            })
        );
        assert!(app.key(key(KeyCode::Enter)));
        let retry = dispatched(&updates);
        assert!(
            matches!(&retry, Update::SessionAction { operation_id: retry_id, completion: 501,
            action: SessionActionKind::ContinueWork, .. } if retry_id != &operation_id)
        );

        app.apply_update(Update::SessionAction {
            conversation: app.conversation.clone(),
            completion: 501,
            operation_id,
            action,
            result: SessionActionResult::Failed { details },
            delivery_uncertain: false,
        });
        assert!(app.key(key(KeyCode::Enter)));
        assert_eq!(
            completion_result(&app, 501, action),
            Some(SessionActionResult::Queued { message: 0 })
        );
        assert_no_dispatch(&updates);
    }

    #[test]
    fn lost_continue_reply_stays_guarded_and_history_can_withdraw_the_card() {
        let (mut app, updates) = replay_app();
        let action = SessionActionKind::ContinueWork;
        let completion = session_completed(4);
        apply_page(&mut app, vec![completion.clone()]);
        assert!(app.key(key(KeyCode::Enter)));
        let Update::SessionAction {
            conversation,
            operation_id,
            ..
        } = dispatched(&updates)
        else {
            panic!("expected a Continue work attempt");
        };
        switched(&mut app, "session-b");
        switched(&mut app, "session-a");
        app.apply_update(Update::SessionAction {
            conversation: conversation.clone(),
            completion: 4,
            operation_id,
            action,
            result: SessionActionResult::Failed {
                details: "the daemon disconnected".into(),
            },
            delivery_uncertain: true,
        });
        apply_history_page(&mut app, vec![completion], true);
        apply_page(&mut app, vec![]);
        assert!(frame_text(&mut app).contains("the daemon disconnected"));
        assert!(app.key(key(KeyCode::Enter)));
        assert_no_dispatch(&updates);

        apply_page(
            &mut app,
            vec![event(
                5,
                "message",
                json!({"seq": 1, "author": "user", "text": action.request_text()}),
            )],
        );
        assert!(app.decision_queue().is_empty());
        // History proves this card was continued, but the message has no
        // receipt that ties it to this particular operation.
        assert!(app.session_action_submissions[&conversation][&4][0].delivery_uncertain);
        assert_eq!(
            completion_result(&app, 4, action),
            Some(SessionActionResult::Queued { message: 1 })
        );
    }

    #[test]
    fn same_text_continue_requests_keep_the_newer_completion_actionable() {
        let action = SessionActionKind::ContinueWork;
        let older = session_completed(4);
        let newer = session_completed(8);
        let request = |at, seq| {
            event(
                at,
                "message",
                json!({"seq": seq, "author": "user", "text": action.request_text()}),
            )
        };
        let first = request(5, 1);
        let second = request(9, 2);

        for (lost_reply, reply_before_second) in [(false, false), (true, false), (true, true)] {
            let (mut app, updates) = replay_app();
            apply_page(&mut app, vec![older.clone()]);
            assert!(app.key(key(KeyCode::Enter)));
            let mut reply = dispatched(&updates);
            let Update::SessionAction {
                completion: 4,
                result,
                delivery_uncertain,
                ..
            } = &mut reply
            else {
                panic!("expected confirmation on completion 4");
            };
            *delivery_uncertain = lost_reply;
            *result = if lost_reply {
                SessionActionResult::Failed {
                    details: "daemon disconnected before acknowledging".into(),
                }
            } else {
                SessionActionResult::Queued { message: 2 }
            };

            let mut reply = Some(reply);
            apply_page(&mut app, vec![first.clone()]);
            if reply_before_second {
                app.apply_update(reply.take().unwrap());
            }
            apply_page(&mut app, vec![newer.clone()]);
            apply_page(&mut app, vec![second.clone()]);
            if let Some(reply) = reply {
                app.apply_update(reply);
            }

            let assert_outcomes = |app: &App| {
                let expected_message = if lost_reply {
                    let attempt = &app.session_action_submissions[&app.conversation][&4][0];
                    assert!(attempt.delivery_uncertain);
                    assert!(
                        attempt
                            .observed_requests
                            .iter()
                            .any(|item| item.message == 1)
                    );
                    1
                } else {
                    assert!(app.session_action_submissions.is_empty());
                    2
                };
                assert_eq!(
                    completion_result(app, 4, action),
                    Some(SessionActionResult::Queued {
                        message: expected_message
                    })
                );
                assert_eq!(completion_result(app, 8, action), None);
                assert_eq!(app.decision_queue()[0].id, QueueId::Completion(8));
            };
            assert_outcomes(&app);
            switched(&mut app, "session-b");
            switched(&mut app, "session-a");
            apply_history_page(&mut app, vec![older.clone(), first.clone()], true);
            apply_history_page(&mut app, vec![newer.clone()], true);
            apply_page(&mut app, vec![second.clone()]);
            assert_outcomes(&app);
            assert_no_dispatch(&updates);
            assert!(app.key(key(KeyCode::Enter)));
            assert!(matches!(
                dispatched(&updates),
                Update::SessionAction {
                    completion: 8,
                    action: SessionActionKind::ContinueWork,
                    ..
                }
            ));
            assert!(app.key(key(KeyCode::Enter)));
            assert_no_dispatch(&updates);
        }
    }

    #[test]
    fn newer_continue_refusal_survives_ambiguous_history_across_pages() {
        let action = SessionActionKind::ContinueWork;
        let older = session_completed(4);
        let newer = session_completed(8);
        let request = |at, seq| {
            event(
                at,
                "message",
                json!({"seq": seq, "author": "user", "text": action.request_text()}),
            )
        };
        let first = request(9, 1);
        let second = request(10, 2);
        let lost = SessionActionResult::Failed {
            details: "older acknowledgement lost".into(),
        };
        let refused = SessionActionResult::Failed {
            details: "newer action refused".into(),
        };
        for split in [true, false] {
            let (mut app, updates) = replay_app();
            for (seq, card, reply, uncertain) in
                [(4, &older, &lost, true), (8, &newer, &refused, false)]
            {
                apply_page(&mut app, vec![card.clone()]);
                assert!(app.key(key(KeyCode::Enter)));
                let mut update = dispatched(&updates);
                let Update::SessionAction {
                    completion,
                    result,
                    delivery_uncertain,
                    ..
                } = &mut update
                else {
                    panic!("expected a Continue work attempt");
                };
                assert_eq!(*completion, seq);
                *result = reply.clone();
                *delivery_uncertain = uncertain;
                app.apply_update(update);
            }

            let assert_outcomes = |app: &App| {
                assert_eq!(completion_result(app, 8, action), Some(refused.clone()));
                assert_eq!(completion_result(app, 4, action), Some(lost.clone()));
                assert_eq!(app.decision_queue()[0].id, QueueId::Completion(8));
                assert!(
                    app.session_action_submissions[&app.conversation][&4][0].delivery_uncertain
                );
                assert!(
                    app.session_action_acknowledgements
                        .get(&app.conversation)
                        .is_none_or(|receipts| receipts.is_empty())
                );
            };
            if split {
                apply_page(&mut app, vec![first.clone()]);
                apply_page(&mut app, vec![second.clone()]);
            } else {
                apply_page(&mut app, vec![first.clone(), second.clone()]);
            }
            assert_outcomes(&app);
            switched(&mut app, "session-b");
            switched(&mut app, "session-a");
            apply_page(&mut app, vec![older.clone(), newer.clone()]);
            apply_page(&mut app, vec![first.clone(), second.clone()]);
            assert_outcomes(&app);
            assert!(frame_text(&mut app).contains("newer action refused"));

            assert!(app.key(key(KeyCode::Enter)));
            assert!(matches!(
                dispatched(&updates),
                Update::SessionAction {
                    completion: 8,
                    action: SessionActionKind::ContinueWork,
                    ..
                }
            ));
            assert!(app.key(key(KeyCode::Enter)));
            assert_no_dispatch(&updates);
        }
    }

    #[test]
    fn replay_cannot_confirm_a_superseded_completion() {
        let (mut app, updates) = replay_app();
        let action = SessionActionKind::CreatePr;
        let older = session_completed(4);
        let resumed = event(5, "message", json!({"author": "user", "text": "Continue"}));
        let newer = session_completed(7);
        apply_page(
            &mut app,
            vec![older.clone(), resumed.clone(), newer.clone()],
        );
        assert!(app.key(key(KeyCode::Char('2'))));
        assert!(app.key(key(KeyCode::Enter)));
        let reply = dispatched(&updates);
        assert!(matches!(reply, Update::SessionAction { completion: 7, .. }));

        for _ in 0..2 {
            switched(&mut app, "session-b");
            switched(&mut app, "session-a");
            apply_page(&mut app, vec![older.clone()]);
            assert!(app.key(key(KeyCode::Char('2'))));
            assert!(app.key(key(KeyCode::Enter)));
            assert_eq!(completion_result(&app, 4, action), None);
            assert_no_dispatch(&updates);
        }

        apply_page(&mut app, vec![resumed, newer]);
        assert!(app.key(key(KeyCode::Enter)));
        assert_no_dispatch(&updates);
        assert_eq!(
            completion_result(&app, 7, action),
            Some(SessionActionResult::Queued { message: 0 })
        );
        app.apply_update(reply);
        assert!(app.key(key(KeyCode::Enter)));
        assert!(matches!(
            dispatched(&updates),
            Update::SessionAction {
                completion: 7,
                action: SessionActionKind::CreatePr,
                ..
            }
        ));
    }

    #[test]
    fn persisted_completion_success_wins_over_transport_failure_in_view_and_replay() {
        let action = SessionActionKind::CreatePr;
        let success = Some(SessionActionResult::Succeeded {
            summary: "PR #12 opened".into(),
        });
        let message = create_pr_message(5, 1);
        let flat_result = event(
            6,
            "session_action_result",
            json!({
                "status": "succeeded", "summary": "PR #12 opened"
            }),
        );
        for (failure_first, persisted_result) in [(false, pr_success()), (true, flat_result)] {
            let (mut app, updates) = replay_app();
            apply_page(&mut app, vec![session_completed(4)]);
            assert!(app.key(key(KeyCode::Char('2'))));
            assert!(app.key(key(KeyCode::Enter)));
            let reply = dispatched(&updates);
            assert!(matches!(
                reply,
                Update::SessionAction {
                    completion: 4,
                    action: SessionActionKind::CreatePr,
                    result: SessionActionResult::Failed { .. },
                    ..
                }
            ));
            if failure_first {
                app.apply_update(reply);
                assert!(matches!(
                    completion_result(&app, 4, action),
                    Some(SessionActionResult::Failed { .. })
                ));
                switched(&mut app, "session-b");
                switched(&mut app, "session-a");
                apply_page(&mut app, vec![session_completed(4)]);
                assert!(matches!(
                    completion_result(&app, 4, action),
                    Some(SessionActionResult::Failed { .. })
                ));
                apply_page(&mut app, vec![message.clone(), persisted_result.clone()]);
            } else {
                apply_page(&mut app, vec![message.clone(), persisted_result.clone()]);
                assert_eq!(completion_result(&app, 4, action), success);
                app.apply_update(reply);
            }
            assert_eq!(completion_result(&app, 4, action), success);
            assert!(app.session_action_submissions.is_empty());
            switched(&mut app, "session-b");
            switched(&mut app, "session-a");
            apply_page(
                &mut app,
                vec![
                    session_completed(4),
                    message.clone(),
                    persisted_result.clone(),
                ],
            );
            assert_eq!(completion_result(&app, 4, action), success);
            assert_eq!(
                completion_result(&app, 4, SessionActionKind::ContinueWork),
                None
            );
            assert_no_dispatch(&updates);
        }
    }

    #[test]
    fn persisted_success_follows_the_newer_action_after_its_transport_failure() {
        let (mut app, updates) = replay_app();
        let action = SessionActionKind::CreatePr;
        let older = session_completed(4);
        let older_message = create_pr_message(5, 1);
        let newer = session_completed(7);
        let newer_message = create_pr_message(8, 2);
        let older_started = action_turn(6, "turn_started", "older-pr", &[1]);
        let mut older_interrupted = event(9, "turn_finished", json!({"status": "interrupted"}));
        older_interrupted["turn_id"] = json!("older-pr");
        let latest = session_completed(10);
        let success = event(
            11,
            "session_action_result",
            json!({"status": "succeeded", "summary": "PR #12 opened"}),
        );
        apply_page(&mut app, vec![older.clone()]);
        assert!(app.key(key(KeyCode::Char('2'))));
        assert!(app.key(key(KeyCode::Enter)));
        let Update::SessionAction {
            conversation,
            operation_id,
            completion: 4,
            ..
        } = dispatched(&updates)
        else {
            panic!("expected confirmation on completion 4");
        };
        let queued = Some(SessionActionResult::Queued { message: 1 });
        app.apply_update(Update::SessionAction {
            conversation,
            completion: 4,
            operation_id,
            action,
            result: queued.clone().unwrap(),
            delivery_uncertain: false,
        });

        apply_page(
            &mut app,
            vec![older_message.clone(), older_started.clone(), newer.clone()],
        );
        assert!(app.key(key(KeyCode::Char('2'))));
        assert!(app.key(key(KeyCode::Enter)));
        let mut reply = dispatched(&updates);
        let Update::SessionAction {
            completion: 7,
            result: SessionActionResult::Failed { .. },
            delivery_uncertain,
            ..
        } = &mut reply
        else {
            panic!("expected the newer Create PR attempt");
        };
        *delivery_uncertain = true;
        app.apply_update(reply);
        assert!(matches!(
            completion_result(&app, 7, action),
            Some(SessionActionResult::Failed { .. })
        ));

        apply_page(&mut app, vec![newer_message.clone()]);
        assert_eq!(
            completion_result(&app, 7, action),
            Some(SessionActionResult::Queued { message: 2 })
        );
        assert!(app.session_action_submissions[&app.conversation][&7][0].delivery_uncertain);

        apply_page(
            &mut app,
            vec![older_interrupted.clone(), latest.clone(), success.clone()],
        );
        let expected = Some(SessionActionResult::Succeeded {
            summary: "PR #12 opened".into(),
        });
        assert_eq!(completion_result(&app, 4, action), queued);
        assert_eq!(completion_result(&app, 7, action), expected);
        assert_eq!(completion_result(&app, 10, action), None);

        switched(&mut app, "session-b");
        switched(&mut app, "session-a");
        apply_page(
            &mut app,
            vec![older, older_message, older_started, newer, newer_message],
        );
        apply_page(&mut app, vec![older_interrupted, latest, success]);
        assert_eq!(completion_result(&app, 4, action), queued);
        assert_eq!(completion_result(&app, 7, action), expected);
        assert_eq!(completion_result(&app, 10, action), None);
        assert_no_dispatch(&updates);
    }

    #[test]
    fn sole_pr_request_settles_after_legacy_start_or_interrupted_restart() {
        let action = SessionActionKind::CreatePr;
        for (interrupted, explicit_inputs) in [(false, false), (true, false), (true, true)] {
            let (mut app, updates) = replay_app();
            let completion = session_completed(4);
            apply_page(&mut app, vec![completion.clone()]);
            assert!(app.key(key(KeyCode::Char('2'))));
            assert!(app.key(key(KeyCode::Enter)));
            let mut reply = dispatched(&updates);
            let Update::SessionAction {
                completion: 4,
                result,
                ..
            } = &mut reply
            else {
                panic!("expected confirmation on completion 4");
            };
            let queued = SessionActionResult::Queued { message: 2 };
            *result = queued.clone();
            app.apply_update(reply);

            let with_turn = |seq, kind, turn, payload| {
                let mut value = event(seq, kind, payload);
                value["turn_id"] = json!(turn);
                value
            };
            let legacy_turn =
                |seq, kind, turn| with_turn(seq, kind, turn, json!({"role": "orchestrator"}));
            let mut history = vec![
                create_pr_message(5, 2),
                if explicit_inputs {
                    action_turn(6, "turn_queued", "first", &[2])
                } else {
                    legacy_turn(6, "turn_queued", "first")
                },
                legacy_turn(7, "turn_started", "first"),
            ];
            if interrupted {
                history.push(with_turn(
                    8,
                    "turn_finished",
                    "first",
                    json!({"role": "orchestrator", "status": "interrupted"}),
                ));
                history.push(if explicit_inputs {
                    action_turn(9, "turn_queued", "resumed", &[2])
                } else {
                    legacy_turn(9, "turn_queued", "resumed")
                });
                history.push(legacy_turn(10, "turn_started", "resumed"));
            }
            let expected = SessionActionResult::Succeeded {
                summary: "PR #27 opened from the completion".into(),
            };
            let mut success = event(11, "session_action_result", json!(expected));
            if explicit_inputs {
                success["turn_id"] = json!("resumed");
            }
            for replay in [false, true] {
                if replay {
                    switched(&mut app, "session-b");
                    switched(&mut app, "session-a");
                    apply_page(&mut app, vec![completion.clone()]);
                }
                apply_page(&mut app, history.clone());
                assert_eq!(completion_result(&app, 4, action), Some(queued.clone()));
                apply_page(&mut app, vec![success.clone()]);
                assert_eq!(completion_result(&app, 4, action), Some(expected.clone()));
                assert!(app.view.session_action_outcome().is_none());
            }
            assert_no_dispatch(&updates);
        }
    }

    #[test]
    fn late_persisted_pr_success_after_provider_exit_preserves_the_newer_request() {
        let action = SessionActionKind::CreatePr;
        let scenarios = [
            (false, false, false, false),
            (false, false, false, true),
            (false, false, true, false),
            (false, false, true, true),
            (false, true, false, false),
            (true, true, false, true),
        ];
        for (older_status, (tagged, accepted, chat, started)) in ["cancelled", "failed"]
            .into_iter()
            .flat_map(|status| scenarios.map(|scenario| (status, scenario)))
        {
            let (mut app, updates) = replay_app();
            let older = session_completed(4);
            let newer = session_completed(11);
            let turn_event = |seq, kind, turn, status| {
                let mut value = event(seq, kind, json!({"role": "orchestrator", "status": status}));
                value["turn_id"] = json!(turn);
                value
            };
            let older_work = vec![
                create_pr_message(5, 1),
                action_turn(6, "turn_started", "older-pr", &[1]),
                turn_event(7, "turn_finished", "older-pr", older_status),
                event(
                    8,
                    "message",
                    json!({"seq": 2, "author": "user", "text": "Continue work."}),
                ),
                turn_event(9, "turn_started", "continued-work", "running"),
                turn_event(10, "turn_finished", "continued-work", "done"),
                newer,
            ];
            let newer_request = create_pr_message(12, 3);
            let unrelated_chat = event(
                12,
                "message",
                json!({"seq": 3, "author": "user", "text": "Which checks ran?"}),
            );
            let mut older_success = event(
                14,
                "session_action_result",
                json!({"status": "succeeded", "summary": "PR #4 opened"}),
            );
            let newer_started = action_turn(
                13,
                "turn_started",
                "newer-pr",
                if accepted { &[3] } else { &[] },
            );
            if tagged {
                older_success["turn_id"] = json!("older-pr");
            }
            let mut newer_success = event(
                15,
                "session_action_result",
                json!({"status": "succeeded", "summary": "PR #11 opened"}),
            );
            newer_success["turn_id"] = json!("newer-pr");

            apply_page(&mut app, vec![older.clone()]);
            let confirm = |app: &mut App, completion| {
                assert!(app.key(key(KeyCode::Char('2'))));
                assert!(app.key(key(KeyCode::Enter)));
                let reply = dispatched(&updates);
                assert!(matches!(reply, Update::SessionAction {
                    completion: seq, action: SessionActionKind::CreatePr, ..
                } if seq == completion));
                reply
            };
            let mut older_reply = confirm(&mut app, 4);
            let Update::SessionAction { result, .. } = &mut older_reply else {
                unreachable!("confirmation returned a session action reply");
            };
            *result = SessionActionResult::Queued { message: 1 };
            apply_page(&mut app, older_work.clone());
            app.apply_update(older_reply);
            let mut reply = Some(confirm(&mut app, 11));
            let refusal = SessionActionResult::Failed {
                details: "fixture daemon refused the newer request".into(),
            };
            let Some(Update::SessionAction { result, .. }) = &mut reply else {
                unreachable!("confirmation returned a session action reply");
            };
            *result = refusal.clone();

            for replay in [false, true] {
                if replay {
                    switched(&mut app, "session-b");
                    switched(&mut app, "session-a");
                    apply_page(&mut app, vec![older.clone()]);
                    apply_page(&mut app, older_work.clone());
                }
                if accepted {
                    apply_page(&mut app, vec![newer_request.clone()]);
                }
                if chat {
                    apply_page(&mut app, vec![unrelated_chat.clone()]);
                }
                if started {
                    apply_page(&mut app, vec![newer_started.clone()]);
                }
                apply_page(&mut app, vec![older_success.clone()]);
                let ambiguous = !tagged && started;
                let older_result = if ambiguous {
                    SessionActionResult::Queued { message: 1 }
                } else {
                    SessionActionResult::Succeeded {
                        summary: "PR #4 opened".into(),
                    }
                };
                assert_eq!(
                    completion_result(&app, 4, action),
                    Some(older_result),
                    "older={older_status}, tagged={tagged}, accepted={accepted}, chat={chat}, started={started}, replay={replay}"
                );
                assert!(transcript_text(&mut app).contains("PR #4 opened"));
                if ambiguous {
                    assert_eq!(
                        app.view.session_action_outcome(),
                        Some((
                            "Create PR",
                            "succeeded: PR #4 opened",
                            crate::lean::tui::Tone::Done
                        ))
                    );
                    assert!(frame_text(&mut app).contains("PR #4 opened"));
                }
                let expected = match (accepted, replay) {
                    (true, _) => SessionActionResult::Queued { message: 3 },
                    (false, false) => SessionActionResult::Queued { message: 0 },
                    (false, true) => refusal.clone(),
                };
                assert_eq!(
                    completion_result(&app, 11, action),
                    Some(expected),
                    "older={older_status}, tagged={tagged}, accepted={accepted}, chat={chat}, replay={replay}"
                );
                if !accepted {
                    if let Some(reply) = reply.take() {
                        if !chat {
                            assert!(app.key(key(KeyCode::Enter)));
                            assert_no_dispatch(&updates);
                        }
                        app.apply_update(reply);
                    }
                    assert_eq!(completion_result(&app, 11, action), Some(refusal.clone()));
                    if ambiguous {
                        assert!(frame_text(&mut app).contains("PR #4 opened"));
                    }
                    assert!(
                        transcript_text(&mut app)
                            .contains("fixture daemon refused the newer request")
                    );
                }
                if tagged {
                    apply_page(&mut app, vec![newer_success.clone()]);
                    assert_eq!(
                        completion_result(&app, 11, action),
                        Some(SessionActionResult::Succeeded {
                            summary: "PR #11 opened".into(),
                        })
                    );
                }
            }
            if !accepted && !chat {
                confirm(&mut app, 11);
                assert!(app.key(key(KeyCode::Enter)));
            }
            assert_no_dispatch(&updates);
        }
    }

    #[test]
    fn chat_pr_result_does_not_settle_an_unrelated_local_submission() {
        let (mut app, updates) = replay_app();
        let action = SessionActionKind::CreatePr;
        let completion = session_completed(4);
        apply_page(&mut app, vec![completion.clone()]);
        assert!(app.key(key(KeyCode::Char('2'))));
        assert!(app.key(key(KeyCode::Enter)));
        let mut reply = dispatched(&updates);
        let refusal = SessionActionResult::Failed {
            details: "fixture daemon refused the card request".into(),
        };
        let Update::SessionAction { result, .. } = &mut reply else {
            panic!("expected confirmation on completion 4");
        };
        *result = refusal.clone();

        let mut started = event(6, "turn_started", json!({"role": "orchestrator"}));
        started["turn_id"] = json!("chat-pr");
        let history = vec![
            event(
                5,
                "message",
                json!({"seq": 1, "author": "user", "text": "Please open a PR."}),
            ),
            started,
            event(
                7,
                "session_action_result",
                json!({"status": "succeeded", "summary": "PR #23 opened"}),
            ),
        ];
        apply_page(&mut app, history.clone());
        assert_eq!(
            completion_result(&app, 4, action),
            Some(SessionActionResult::Queued { message: 0 })
        );
        app.apply_update(reply);
        for replay in [false, true] {
            if replay {
                switched(&mut app, "session-b");
                switched(&mut app, "session-a");
                apply_page(&mut app, vec![completion.clone()]);
                apply_page(&mut app, history.clone());
            }
            assert_eq!(completion_result(&app, 4, action), Some(refusal.clone()));
            let frame = transcript_text(&mut app);
            assert!(frame.contains("fixture daemon refused the card request"));
            assert!(frame.contains("PR #23 opened"));
        }
        assert_no_dispatch(&updates);
    }

    #[test]
    fn pr_result_follows_snapshotted_turn_inputs_live_and_during_replay() {
        let action = SessionActionKind::CreatePr;
        let completion = session_completed(4);
        let chat_request = event(
            5,
            "message",
            json!({"seq": 1, "author": "user", "text": "Please open a PR."}),
        );
        let queued = SessionActionResult::Queued { message: 2 };
        for (request_before_queue, recorded_inputs, tagged) in [
            (true, true, true),
            (true, true, false),
            (true, false, false),
            (false, true, false),
        ] {
            let (request_seq, queue_seq) = if request_before_queue { (6, 7) } else { (7, 6) };
            let card_request = create_pr_message(request_seq, 2);
            let mut chat_queue = action_turn(queue_seq, "turn_queued", "chat-pr", &[]);
            if !recorded_inputs {
                chat_queue["payload"]
                    .as_object_mut()
                    .unwrap()
                    .remove("action_messages");
            }
            let (mut app, updates) = replay_app();
            apply_page(&mut app, vec![completion.clone()]);
            // Confirm before the poller delivers the concurrent chat request.
            assert!(app.key(key(KeyCode::Char('2'))));
            assert!(app.key(key(KeyCode::Enter)));
            let mut reply = dispatched(&updates);
            let Update::SessionAction {
                completion: 4,
                result,
                ..
            } = &mut reply
            else {
                panic!("expected confirmation on completion 4");
            };
            *result = queued.clone();
            app.apply_update(reply);
            let mut chat_result = event(
                9,
                "session_action_result",
                json!({"status": "succeeded", "summary": "PR #27 opened from chat"}),
            );
            if tagged {
                chat_result["turn_id"] = json!("chat-pr");
            }
            let chat_finished = vec![
                json!({"seq": 8, "kind": "turn_started", "turn_id": "chat-pr", "payload": {"role": "orchestrator"}}),
                chat_result,
                json!({"seq": 10, "kind": "turn_finished", "turn_id": "chat-pr", "payload": {"status": "done"}}),
            ];
            let card_success = SessionActionResult::Succeeded {
                summary: "PR #28 opened from the completion".into(),
            };
            let mut card_queue = action_turn(11, "turn_queued", "card-pr", &[2]);
            let mut card_result = event(13, "session_action_result", json!(card_success));
            if recorded_inputs {
                card_result["turn_id"] = json!("card-pr");
            } else {
                card_queue["payload"]
                    .as_object_mut()
                    .unwrap()
                    .remove("action_messages");
            }
            let card_finished = vec![
                card_queue,
                json!({"seq": 12, "kind": "turn_started", "turn_id": "card-pr", "payload": {"role": "orchestrator"}}),
                card_result,
            ];
            for replay in [false, true] {
                if replay {
                    switched(&mut app, "session-b");
                    switched(&mut app, "session-a");
                    apply_page(&mut app, vec![completion.clone()]);
                }
                let mut history = vec![
                    chat_request.clone(),
                    chat_queue.clone(),
                    card_request.clone(),
                ];
                history.sort_by_key(|event| event["seq"].as_u64().unwrap());
                apply_page(&mut app, history);
                apply_page(&mut app, chat_finished.clone());
                assert_eq!(
                    completion_result(&app, 4, action),
                    Some(queued.clone()),
                    "request_before_queue={request_before_queue}, recorded_inputs={recorded_inputs}, tagged={tagged}, replay={replay}"
                );
                assert!(transcript_text(&mut app).contains("PR #27 opened from chat"));
                assert_eq!(
                    app.view.session_action_outcome(),
                    Some((
                        "Create PR",
                        "succeeded: PR #27 opened from chat",
                        crate::lean::tui::Tone::Done
                    ))
                );
                apply_page(&mut app, card_finished.clone());
                let expected = if recorded_inputs {
                    card_success.clone()
                } else {
                    // The preceding turn's result does not identify which
                    // inputs it received. The chat input remains possible.
                    assert_eq!(
                        app.view.session_action_outcome(),
                        Some((
                            "Create PR",
                            "succeeded: PR #28 opened from the completion",
                            crate::lean::tui::Tone::Done
                        ))
                    );
                    queued.clone()
                };
                assert_eq!(completion_result(&app, 4, action), Some(expected));
            }
            assert_no_dispatch(&updates);
        }
    }

    #[test]
    fn chat_arriving_before_an_earlier_turn_queues_can_still_produce_a_pr() {
        let (mut app, updates) = replay_app();
        let completion = session_completed(4);
        apply_page(&mut app, vec![completion.clone()]);
        assert!(app.key(key(KeyCode::Char('2'))));
        assert!(app.key(key(KeyCode::Enter)));
        let mut reply = dispatched(&updates);
        let Update::SessionAction {
            completion: 4,
            action: SessionActionKind::CreatePr,
            result,
            ..
        } = &mut reply
        else {
            panic!("expected Create PR on completion 4");
        };
        let queued = SessionActionResult::Queued { message: 4 };
        *result = queued.clone();
        app.apply_update(reply);

        let chat = |seq, message, text| {
            event(
                seq,
                "message",
                json!({"seq": message, "author": "user", "text": text}),
            )
        };
        let turn = |seq, kind, id, status| {
            json!({"seq": seq, "kind": kind, "turn_id": id,
                "payload": {"role": "orchestrator", "status": status}})
        };
        let history = vec![
            chat(5, 1, "Please summarize the completed work."),
            // This chat arrives after the earlier turn chose its input and
            // before that turn's queue event is appended.
            chat(6, 2, "Please open a PR for the completed branch."),
            turn(7, "turn_queued", "summary", "running"),
            turn(8, "turn_started", "summary", "running"),
            turn(9, "turn_finished", "summary", "done"),
            event(
                10,
                "message",
                json!({"seq": 3, "author": "orchestrator", "text": "The work is complete."}),
            ),
            // The chat turn can choose its input before this card request is
            // appended, even though its queue event comes later.
            create_pr_message(11, 4),
            turn(12, "turn_queued", "chat-pr", "running"),
            turn(13, "turn_started", "chat-pr", "running"),
        ];
        let success = event(
            14,
            "session_action_result",
            json!({"status": "succeeded", "summary": "PR #27 opened from chat"}),
        );
        for replay in [false, true] {
            if replay {
                switched(&mut app, "session-b");
                switched(&mut app, "session-a");
                apply_page(&mut app, vec![completion.clone()]);
            }
            apply_page(&mut app, history.clone());
            assert_eq!(
                completion_result(&app, 4, SessionActionKind::CreatePr),
                Some(queued.clone())
            );
            apply_page(&mut app, vec![success.clone()]);
            assert_eq!(
                completion_result(&app, 4, SessionActionKind::CreatePr),
                Some(queued.clone())
            );
            assert_eq!(
                app.view.session_action_outcome(),
                Some((
                    "Create PR",
                    "succeeded: PR #27 opened from chat",
                    crate::lean::tui::Tone::Done
                ))
            );
            assert!(frame_text(&mut app).contains("PR #27 opened from chat"));
        }
        assert_no_dispatch(&updates);
    }

    #[test]
    fn comment_pr_result_keeps_later_completion_request_queued() {
        let action = SessionActionKind::CreatePr;
        let completion = session_completed(4);
        let queued = SessionActionResult::Queued { message: 2 };
        let comment = "Please open a PR for the completed branch.";
        let comment_input = event(
            5,
            "message",
            json!({"seq": 1, "author": "user", "text": format!("[user comment #1 on plan] {comment}")}),
        );
        let comment_event = event(
            6,
            "comment",
            json!({"id": 1, "target": "plan:example", "label": "plan", "text": comment, "status": "open", "message": 1}),
        );
        let card_request = create_pr_message(7, 2);
        let success = event(
            10,
            "session_action_result",
            json!({"status": "succeeded", "summary": "PR #27 opened from the plan comment"}),
        );

        for with_turn in [true, false] {
            let (mut app, updates) = replay_app();
            apply_page(&mut app, vec![completion.clone()]);
            assert!(app.key(key(KeyCode::Char('2'))));
            assert!(app.key(key(KeyCode::Enter)));
            let mut reply = dispatched(&updates);
            let Update::SessionAction {
                completion: 4,
                action: SessionActionKind::CreatePr,
                result,
                ..
            } = &mut reply
            else {
                panic!("expected Create PR on completion 4");
            };
            *result = queued.clone();
            app.apply_update(reply);

            // The comment marks the orchestration boundary before the card
            // request. Legacy results may have neither turn nor input IDs.
            let mut history = vec![
                comment_input.clone(),
                comment_event.clone(),
                card_request.clone(),
            ];
            if with_turn {
                for (seq, kind) in [(8, "turn_queued"), (9, "turn_started")] {
                    let mut turn = event(seq, kind, json!({"role": "orchestrator"}));
                    turn["turn_id"] = json!("comment-pr");
                    history.push(turn);
                }
            }
            for replay in [false, true] {
                if replay {
                    switched(&mut app, "session-b");
                    switched(&mut app, "session-a");
                    apply_page(&mut app, vec![completion.clone()]);
                }
                apply_page(&mut app, history.clone());
                assert_eq!(completion_result(&app, 4, action), Some(queued.clone()));
                apply_page(&mut app, vec![success.clone()]);
                assert_eq!(
                    completion_result(&app, 4, action),
                    Some(queued.clone()),
                    "with_turn={with_turn}, replay={replay}"
                );
                assert_eq!(
                    app.view.session_action_outcome(),
                    Some((
                        "Create PR",
                        "succeeded: PR #27 opened from the plan comment",
                        crate::lean::tui::Tone::Done
                    ))
                );
                assert!(frame_text(&mut app).contains("PR #27 opened from the plan comment"));
                assert!(app.key(key(KeyCode::Enter)));
            }
            assert_no_dispatch(&updates);
        }
    }

    #[test]
    fn card_pr_result_settles_after_a_previously_answered_and_resolved_comment() {
        let action = SessionActionKind::CreatePr;
        let completion = session_completed(4);
        let comment = |seq, id, status| {
            event(
                seq,
                "comment",
                json!({"id": id, "target": "plan:example", "text": "Which checks ran?",
                    "status": status, "message": 1}),
            )
        };
        let turn = |seq, kind, id, fields: Value| {
            let mut payload = fields;
            payload["role"] = json!("orchestrator");
            let mut entry = event(seq, kind, payload);
            entry["turn_id"] = json!(id);
            entry
        };
        let success = SessionActionResult::Succeeded {
            summary: "PR #27 opened from the completion".into(),
        };
        let queued = SessionActionResult::Queued { message: 3 };
        let scenarios = [
            ("done", Some(7), json!({"comments": []}), false, true, true),
            (
                "interrupted",
                Some(7),
                json!({"comments": []}),
                false,
                true,
                false,
            ),
            (
                "done",
                Some(11),
                json!({"comments": []}),
                false,
                true,
                false,
            ),
            ("done", Some(11), json!({}), false, true, true),
            (
                "done",
                Some(11),
                json!({"comments": [1]}),
                false,
                true,
                true,
            ),
            (
                "done",
                Some(11),
                json!({"comments": [1, 2]}),
                true,
                true,
                true,
            ),
            (
                "done",
                Some(11),
                json!({"comments": [1]}),
                true,
                true,
                false,
            ),
            ("done", Some(11), json!({}), false, false, true),
            ("done", None, json!({}), false, true, false),
            ("done", Some(14), json!({}), false, true, false),
            ("interrupted", Some(11), json!({}), false, true, false),
        ];
        // A successful turn with no open comments cannot disambiguate two
        // separate submitted messages, even after both comments are closed.
        let ambiguous = ("done", Some(7), json!({"comments": []}), false, true, false);
        for ((comment_status, closed_at, membership, batch, card_turn, settles), separate) in
            scenarios
                .into_iter()
                .map(|scenario| (scenario, false))
                .chain([(ambiguous, true)])
        {
            let (mut app, updates) = replay_app();
            let mut prior = vec![
                event(
                    5,
                    "message",
                    json!({"seq": 1, "author": "user", "text": "[user comment #1 on plan] Which checks ran?"}),
                ),
                comment(6, 1, "open"),
            ];
            if batch {
                prior.push(comment(7, 2, "open"));
            }
            let queued_at = if separate {
                prior.push(event(
                    8,
                    "message",
                    json!({"seq": 2, "author": "user", "text": "[user comment #2 on plan] Please summarize the work."}),
                ));
                let mut second_comment = comment(9, 2, "resolved");
                second_comment["payload"]["message"] = json!(2);
                prior.push(second_comment);
                10
            } else {
                8
            };
            prior.extend([
                turn(queued_at, "turn_queued", "comment", json!({})),
                turn(queued_at + 1, "turn_started", "comment", membership.clone()),
                turn(
                    queued_at + 2,
                    "turn_finished",
                    "comment",
                    json!({"status": comment_status}),
                ),
            ]);
            let mut result_page = vec![create_pr_message(13, 3)];
            if let Some(seq) = closed_at {
                if seq < 13 {
                    prior.push(comment(seq, 1, "resolved"));
                    if batch {
                        prior.push(comment(seq + 1, 2, "resolved"));
                    }
                } else {
                    result_page.push(comment(seq, 1, "resolved"));
                }
            }
            prior.sort_by_key(|event| event["seq"].as_u64());
            if card_turn {
                result_page.extend([
                    turn(15, "turn_queued", "card-pr", json!({})),
                    turn(16, "turn_started", "card-pr", json!({})),
                ]);
            }
            result_page.push(event(17, "session_action_result", json!(success)));

            apply_page(&mut app, vec![completion.clone()]);
            apply_page(&mut app, prior.clone());
            assert!(app.key(key(KeyCode::Char('2'))));
            assert!(app.key(key(KeyCode::Enter)));
            let mut reply = dispatched(&updates);
            let Update::SessionAction {
                completion: 4,
                action: SessionActionKind::CreatePr,
                result,
                ..
            } = &mut reply
            else {
                panic!("expected Create PR on completion 4");
            };
            *result = queued.clone();
            app.apply_update(reply);

            for replay in [false, true] {
                if replay {
                    switched(&mut app, "session-b");
                    switched(&mut app, "session-a");
                    apply_page(&mut app, vec![completion.clone()]);
                    apply_page(&mut app, prior.clone());
                }
                apply_page(&mut app, result_page.clone());
                let expected = if settles { &success } else { &queued };
                assert_eq!(
                    completion_result(&app, 4, action).as_ref(),
                    Some(expected),
                    "status={comment_status}, closed_at={closed_at:?}, membership={membership}, batch={batch}, separate={separate}, card_turn={card_turn}, replay={replay}"
                );
                assert_eq!(app.view.session_action_outcome().is_none(), settles);
            }
            assert_no_dispatch(&updates);
        }
    }

    #[test]
    fn older_action_failure_stays_on_its_row_after_replaying_pr_success() {
        let (mut app, updates) = replay_app();
        let completion = session_completed(4);
        let request = create_pr_message(5, 1);
        let persisted = pr_success();
        apply_page(&mut app, vec![completion.clone()]);
        assert!(app.key(key(KeyCode::Char('3'))));
        assert!(app.key(key(KeyCode::Enter)));
        let mut reply = dispatched(&updates);
        let Update::SessionAction {
            completion: 4,
            action: SessionActionKind::MergeWithMain,
            result,
            ..
        } = &mut reply
        else {
            panic!("expected a merge attempt");
        };
        let merge_refusal = SessionActionResult::Failed {
            details: "merge request failed before acceptance".into(),
        };
        *result = merge_refusal.clone();
        app.apply_update(reply);

        assert!(app.key(key(KeyCode::Char('2'))));
        assert!(app.key(key(KeyCode::Enter)));
        let late_reply = dispatched(&updates);
        assert!(matches!(
            late_reply,
            Update::SessionAction {
                completion: 4,
                action: SessionActionKind::CreatePr,
                result: SessionActionResult::Failed { .. },
                ..
            }
        ));
        apply_page(&mut app, vec![request.clone(), persisted.clone()]);
        app.apply_update(late_reply);
        let check_card = |app: &App| {
            let Some(view::TranscriptCard::Completion {
                actions,
                latest_result,
                ..
            }) = app
                .view
                .completion_for(&view::CompletionTarget::Sequence(4))
            else {
                panic!("missing completion 4");
            };
            assert_eq!(latest_result.as_deref(), Some("PR #12 opened"));
            assert_eq!(
                result_for(actions, SessionActionKind::CreatePr),
                Some(SessionActionResult::Succeeded {
                    summary: "PR #12 opened".into()
                })
            );
            assert_eq!(
                result_for(actions, SessionActionKind::MergeWithMain),
                Some(merge_refusal.clone())
            );
        };
        check_card(&app);

        switched(&mut app, "session-b");
        switched(&mut app, "session-a");
        apply_page(&mut app, vec![completion, request, persisted]);
        check_card(&app);
        assert_no_dispatch(&updates);
    }

    #[test]
    fn persisted_pr_success_uses_the_current_completion_after_an_abandoned_request() {
        let action = SessionActionKind::CreatePr;
        for (finish, requested_in_chat) in [
            (Some("interrupted"), false),
            (None, true),
            (Some("interrupted"), true),
            (Some("cancelled"), true),
        ] {
            let (mut app, updates) = replay_app();
            let older = session_completed(4);
            let newer = session_completed(8);
            apply_page(&mut app, vec![older.clone()]);
            assert!(app.key(key(KeyCode::Char('2'))));
            assert!(app.key(key(KeyCode::Enter)));
            let Update::SessionAction {
                conversation,
                operation_id,
                completion: 4,
                ..
            } = dispatched(&updates)
            else {
                panic!("expected confirmation on completion 4");
            };
            let queued = SessionActionResult::Queued { message: 1 };
            app.apply_update(Update::SessionAction {
                conversation,
                completion: 4,
                operation_id,
                action,
                result: queued.clone(),
                delivery_uncertain: false,
            });
            let mut first_page = vec![create_pr_message(5, 1)];
            if let Some(status) = finish {
                first_page.push(action_turn(6, "turn_started", "create-pr", &[1]));
                let mut finished = event(7, "turn_finished", json!({"status": status}));
                finished["turn_id"] = json!("create-pr");
                first_page.push(finished);
            }
            first_page.push(newer);
            let mut second_page = Vec::new();
            if requested_in_chat {
                second_page.push(event(
                    9,
                    "message",
                    json!({
                        "seq": 2, "author": "user", "text": "Open a PR for the completed branch."
                    }),
                ));
                if finish.is_some() {
                    second_page.push(action_turn(10, "turn_started", "chat-pr", &[]));
                }
            }
            let mut success = event(
                11,
                "session_action_result",
                json!({
                    "status": "succeeded", "summary": "PR #23 opened"
                }),
            );
            if finish == Some("cancelled") {
                success["turn_id"] = json!("chat-pr");
            }
            second_page.push(success);
            let expected = Some(SessionActionResult::Succeeded {
                summary: "PR #23 opened".into(),
            });
            for replay in [false, true] {
                if replay {
                    switched(&mut app, "session-b");
                    switched(&mut app, "session-a");
                    apply_page(&mut app, vec![older.clone()]);
                }
                apply_page(&mut app, first_page.clone());
                apply_page(&mut app, second_page.clone());
                assert_eq!(
                    completion_result(&app, 4, action),
                    Some(queued.clone()),
                    "older card changed (finish={finish:?}, chat={requested_in_chat}, replay={replay})"
                );
                assert_eq!(
                    completion_result(&app, 8, action),
                    expected,
                    "newer card missed its PR result (finish={finish:?}, chat={requested_in_chat}, replay={replay})"
                );
            }
            assert_no_dispatch(&updates);
        }
    }

    #[test]
    fn delayed_reply_for_older_completion_preserves_newer_cards_queued_action() {
        for persisted_older_result in [false, true] {
            let (mut app, updates) = replay_app();
            let action = SessionActionKind::CreatePr;
            apply_page(&mut app, vec![session_completed(4)]);
            assert!(app.key(key(KeyCode::Char('2'))));
            assert!(app.key(key(KeyCode::Enter)));
            let older = dispatched(&updates);
            assert!(matches!(
                older,
                Update::SessionAction {
                    completion: 4,
                    action: SessionActionKind::CreatePr,
                    ..
                }
            ));
            let mut history = Vec::new();
            if persisted_older_result {
                history.push(create_pr_message(5, 1));
                history.push(pr_success());
            }
            history.push(session_completed(7));
            apply_page(&mut app, history);
            assert!(app.key(key(KeyCode::Char('2'))));
            assert!(app.key(key(KeyCode::Enter)));
            let newer = dispatched(&updates);
            assert!(matches!(
                newer,
                Update::SessionAction {
                    completion: 7,
                    action: SessionActionKind::CreatePr,
                    ..
                }
            ));
            app.apply_update(older);
            assert_eq!(
                completion_result(&app, 7, action),
                Some(SessionActionResult::Queued { message: 0 })
            );
            let older_result = completion_result(&app, 4, action);
            if persisted_older_result {
                assert_eq!(
                    older_result,
                    Some(SessionActionResult::Succeeded {
                        summary: "PR #12 opened".into()
                    })
                );
            } else {
                assert!(matches!(
                    older_result,
                    Some(SessionActionResult::Failed { .. })
                ));
            }
            assert!(app.key(key(KeyCode::Enter)));
            assert_no_dispatch(&updates);
            app.apply_update(newer);
            assert!(matches!(
                completion_result(&app, 7, action),
                Some(SessionActionResult::Failed { .. })
            ));
        }
    }

    #[test]
    fn older_acceptance_and_outcome_preserve_the_newer_submission() {
        let action = SessionActionKind::CreatePr;
        for (acknowledgement_first, followed_up) in
            [(true, false), (false, false), (true, true), (false, true)]
        {
            let (mut app, updates) = replay_app();
            let older = session_completed(4);
            let newer = session_completed(7);
            let mut action_history = vec![create_pr_message(8, 2)];
            if followed_up {
                action_history.push(event(
                    9,
                    "message",
                    json!({"seq": 3, "author": "user", "text": "Which checks passed?"}),
                ));
            }
            action_history.push(action_turn(10, "turn_started", "create-pr", &[2]));
            action_history.push(event(
                11,
                "session_action_result",
                json!({
                    "status": "succeeded", "summary": "PR #4 opened"
                }),
            ));
            let confirm = |app: &mut App, completion| {
                assert!(app.key(key(KeyCode::Char('2'))));
                assert!(app.key(key(KeyCode::Enter)));
                let Update::SessionAction {
                    completion: dispatched_completion,
                    operation_id,
                    ..
                } = dispatched(&updates)
                else {
                    panic!("expected a Create PR dispatch");
                };
                assert_eq!(dispatched_completion, completion);
                operation_id
            };
            apply_page(&mut app, vec![older.clone()]);
            let older_operation = confirm(&mut app, 4);
            let acknowledgement = Update::SessionAction {
                conversation: app.conversation.clone(),
                completion: 4,
                operation_id: older_operation,
                action,
                result: SessionActionResult::Queued { message: 2 },
                delivery_uncertain: false,
            };
            let mut late_acknowledgement = Some(acknowledgement);
            if acknowledgement_first {
                app.apply_update(late_acknowledgement.take().unwrap());
            }
            apply_page(&mut app, vec![newer.clone()]);
            let newer_operation = confirm(&mut app, 7);
            apply_page(&mut app, action_history.clone());
            if !acknowledgement_first {
                assert!(frame_text(&mut app).contains("succeeded: PR #4 opened"));
                if !followed_up {
                    switched(&mut app, "session-b");
                    switched(&mut app, "session-a");
                    apply_page(&mut app, vec![older.clone(), newer.clone()]);
                    apply_page(&mut app, action_history.clone());
                    assert!(frame_text(&mut app).contains("succeeded: PR #4 opened"));
                }
                assert_eq!(
                    completion_result(&app, 4, action),
                    Some(SessionActionResult::Queued { message: 0 })
                );
            }
            if let Some(acknowledgement) = late_acknowledgement {
                app.apply_update(acknowledgement);
            }
            let older_success = Some(SessionActionResult::Succeeded {
                summary: "PR #4 opened".into(),
            });
            assert_eq!(
                completion_result(&app, 4, action),
                older_success,
                "live result after acknowledgement (acknowledgement_first={acknowledgement_first}, followed_up={followed_up})"
            );
            assert_eq!(
                completion_result(&app, 7, action),
                Some(SessionActionResult::Queued { message: 0 })
            );
            assert!(app.key(key(KeyCode::Enter)));
            assert_no_dispatch(&updates);

            let refusal = SessionActionResult::Failed {
                details: "fixture daemon refused the newer request".into(),
            };
            app.apply_update(Update::SessionAction {
                conversation: app.conversation.clone(),
                completion: 7,
                operation_id: newer_operation,
                action,
                result: refusal.clone(),
                delivery_uncertain: false,
            });
            assert_eq!(completion_result(&app, 4, action), older_success);
            assert_eq!(completion_result(&app, 7, action), Some(refusal.clone()));

            switched(&mut app, "session-b");
            switched(&mut app, "session-a");
            apply_page(&mut app, vec![older, newer]);
            apply_page(&mut app, action_history);
            assert_eq!(completion_result(&app, 4, action), older_success);
            assert_eq!(completion_result(&app, 7, action), Some(refusal));
            if followed_up {
                assert!(app.view.active_completion().is_none());
            } else {
                assert!(frame_text(&mut app).contains("fixture daemon refused the newer request"));
                confirm(&mut app, 7);
            }
            assert!(app.key(key(KeyCode::Enter)));
            assert_no_dispatch(&updates);
        }
    }

    #[test]
    fn foreign_request_before_ack_does_not_reassign_local_pr() {
        let action = SessionActionKind::CreatePr;
        let older = session_completed(4);
        let newer = session_completed(8);
        let foreign = vec![
            create_pr_message(5, 1),
            action_turn(6, "turn_started", "foreign", &[1]),
            json!({"seq": 7, "kind": "turn_finished", "turn_id": "foreign", "payload": {"status": "done"}}),
        ];
        let local = vec![
            create_pr_message(9, 2),
            action_turn(10, "turn_started", "local", &[2]),
            event(
                11,
                "session_action_result",
                json!({"status": "succeeded", "summary": "PR #42 opened"}),
            ),
        ];
        for (lost_reply, reply_before_outcome, replay_before_reply) in [
            (false, true, false),
            (false, false, false),
            (true, true, false),
            (true, false, false),
            (true, false, true),
        ] {
            let (mut app, updates) = replay_app();
            apply_page(&mut app, vec![older.clone()]);
            assert!(app.key(key(KeyCode::Char('2'))));
            assert!(app.key(key(KeyCode::Enter)));
            let mut reply = dispatched(&updates);
            let Update::SessionAction {
                completion: 4,
                result,
                delivery_uncertain,
                ..
            } = &mut reply
            else {
                panic!("expected confirmation on completion 4");
            };
            *delivery_uncertain = lost_reply;
            *result = if lost_reply {
                SessionActionResult::Failed {
                    details: "daemon disconnected before acknowledging".into(),
                }
            } else {
                SessionActionResult::Queued { message: 2 }
            };
            apply_page(&mut app, foreign.clone());
            assert_eq!(
                completion_result(&app, 4, action),
                Some(SessionActionResult::Queued { message: 1 })
            );
            apply_page(&mut app, vec![newer.clone()]);
            if reply_before_outcome {
                app.apply_update(reply);
                apply_page(&mut app, local.clone());
            } else {
                apply_page(&mut app, local.clone());
                assert_eq!(completion_result(&app, 8, action), None);
                if replay_before_reply {
                    switched(&mut app, "session-b");
                }
                app.apply_update(reply);
                if replay_before_reply {
                    switched(&mut app, "session-a");
                    apply_page(&mut app, vec![older.clone()]);
                    apply_history_page(&mut app, foreign.clone(), true);
                    apply_page(&mut app, vec![newer.clone()]);
                    apply_page(&mut app, local.clone());
                }
            }
            let assert_outcomes = |app: &mut App| {
                let expected = if lost_reply {
                    assert!(
                        app.session_action_submissions[&app.conversation][&4][0].delivery_uncertain
                    );
                    assert!(frame_text(app).contains("succeeded: PR #42 opened"));
                    SessionActionResult::Queued { message: 1 }
                } else {
                    assert!(app.session_action_submissions.is_empty());
                    SessionActionResult::Succeeded {
                        summary: "PR #42 opened".into(),
                    }
                };
                assert_eq!(completion_result(app, 4, action), Some(expected));
                assert_eq!(completion_result(app, 8, action), None);
            };
            assert_outcomes(&mut app);
            switched(&mut app, "session-b");
            switched(&mut app, "session-a");
            apply_page(&mut app, vec![older.clone()]);
            apply_page(&mut app, foreign.clone());
            apply_page(&mut app, vec![newer.clone()]);
            apply_page(&mut app, local.clone());
            assert_outcomes(&mut app);
            assert_no_dispatch(&updates);
        }
    }

    #[test]
    fn two_acknowledged_pr_requests_in_one_turn_leave_the_result_at_session_level() {
        let action = SessionActionKind::CreatePr;
        for (tagged, older_first) in [(false, true), (true, false)] {
            let (mut app, updates) = replay_app();
            let older = session_completed(4);
            let newer = session_completed(7);
            let requests = [create_pr_message(8, 1), create_pr_message(9, 2)];
            let started = action_turn(10, "turn_started", "shared-turn", &[1, 2]);
            let details = "gh pr create failed: the preserved branch diverged";
            let payload = if tagged {
                json!({"status": "failed", "details": details})
            } else {
                json!({"status": "succeeded", "summary": "PR #12 opened"})
            };
            let mut result = event(11, "session_action_result", payload);
            if tagged {
                result["turn_id"] = json!("shared-turn");
            }
            let expected_text = if tagged { details } else { "PR #12 opened" };

            let older_message = if older_first { 1 } else { 2 };
            let newer_message = if older_first { 2 } else { 1 };
            let acknowledge = |app: &mut App, completion, message| {
                assert!(app.key(key(KeyCode::Char('2'))));
                assert!(app.key(key(KeyCode::Enter)));
                let mut reply = dispatched(&updates);
                let Update::SessionAction {
                    completion: target,
                    result,
                    ..
                } = &mut reply
                else {
                    panic!("expected a Create PR dispatch");
                };
                assert_eq!(*target, completion);
                *result = SessionActionResult::Queued { message };
                app.apply_update(reply);
            };

            apply_page(&mut app, vec![older.clone()]);
            acknowledge(&mut app, 4, older_message);
            apply_page(&mut app, vec![newer.clone()]);
            acknowledge(&mut app, 7, newer_message);
            for replay in [false, true] {
                if replay {
                    switched(&mut app, "session-b");
                    switched(&mut app, "session-a");
                    apply_page(&mut app, vec![older.clone(), newer.clone()]);
                }
                apply_page(&mut app, requests.to_vec());
                apply_page(&mut app, vec![started.clone(), result.clone()]);
                for (completion, message) in [(4, older_message), (7, newer_message)] {
                    assert_eq!(
                        completion_result(&app, completion, action),
                        Some(SessionActionResult::Queued { message }),
                        "completion={completion}, tagged={tagged}, replay={replay}"
                    );
                }
                let (title, outcome, _) = app.view.session_action_outcome().unwrap();
                assert_eq!(title, "Create PR");
                assert!(outcome.contains(expected_text));
                assert!(transcript_text(&mut app).contains(expected_text));
                assert!(app.key(key(KeyCode::Enter)));
                assert_no_dispatch(&updates);
            }
        }
    }

    #[test]
    fn newer_refusal_keeps_unattributed_pr_success_at_session_level() {
        let action = SessionActionKind::CreatePr;
        let older = session_completed(4);
        let newer = session_completed(7);
        let accepted = create_pr_message(8, 2);
        let mut started = event(9, "turn_started", json!({"role": "orchestrator"}));
        started["turn_id"] = json!("pr-request");
        let success = event(
            10,
            "session_action_result",
            json!({"status": "succeeded", "summary": "PR #4 opened"}),
        );
        let refusal = SessionActionResult::Failed {
            details: "fixture daemon refused the newer request".into(),
        };
        let lost_reply = SessionActionResult::Failed {
            details: "daemon disconnected before acknowledging".into(),
        };
        let competing_request = create_pr_message(11, 3);
        for (reply_while_away, ambiguous) in [(false, false), (true, false), (true, true)] {
            let (mut app, updates) = replay_app();
            let mut replies = Vec::new();
            for (seq, card) in [(4, &older), (7, &newer)] {
                apply_page(&mut app, vec![card.clone()]);
                assert!(app.key(key(KeyCode::Char('2'))));
                assert!(app.key(key(KeyCode::Enter)));
                let Update::SessionAction {
                    conversation,
                    completion,
                    operation_id,
                    ..
                } = dispatched(&updates)
                else {
                    panic!("expected a Create PR dispatch");
                };
                assert_eq!(completion, seq);
                replies.push(Update::SessionAction {
                    conversation,
                    completion,
                    operation_id,
                    action,
                    result: if seq == 4 {
                        lost_reply.clone()
                    } else {
                        refusal.clone()
                    },
                    delivery_uncertain: seq == 4,
                });
            }
            let newer_reply = replies.pop().unwrap();
            app.apply_update(replies.pop().unwrap());
            apply_page(
                &mut app,
                vec![accepted.clone(), started.clone(), success.clone()],
            );
            assert_eq!(completion_result(&app, 4, action), Some(lost_reply.clone()));
            assert_eq!(
                completion_result(&app, 7, action),
                Some(SessionActionResult::Queued { message: 0 })
            );
            assert_eq!(
                app.view.session_action_outcome(),
                Some((
                    "Create PR",
                    "succeeded: PR #4 opened",
                    crate::lean::tui::Tone::Done
                ))
            );
            assert!(frame_text(&mut app).contains("succeeded: PR #4 opened"));
            assert!(app.key(key(KeyCode::Enter)));
            assert_no_dispatch(&updates);

            if reply_while_away {
                switched(&mut app, "session-b");
            }
            app.apply_update(newer_reply);
            if !reply_while_away {
                assert_eq!(completion_result(&app, 4, action), Some(lost_reply.clone()));
                assert_eq!(completion_result(&app, 7, action), Some(refusal.clone()));
                switched(&mut app, "session-b");
            }
            switched(&mut app, "session-a");
            apply_history_page(
                &mut app,
                vec![
                    older.clone(),
                    newer.clone(),
                    accepted.clone(),
                    started.clone(),
                    success.clone(),
                ],
                ambiguous,
            );
            if ambiguous {
                apply_page(&mut app, vec![competing_request.clone()]);
            }
            assert_eq!(completion_result(&app, 4, action), Some(lost_reply.clone()));
            assert_eq!(completion_result(&app, 7, action), Some(refusal.clone()));
            let frame = frame_text(&mut app);
            assert!(frame.contains("succeeded: PR #4 opened"));
            assert!(frame.contains("fixture daemon refused the newer request"));
            assert_no_dispatch(&updates);
        }
    }

    fn projected(events: [Value; 4]) -> App {
        let mut app = App::test_app();
        for event in &events {
            app.view.apply(event);
        }
        app.sync_interview();
        app
    }

    fn slots(queue: &[Decision<'_>]) -> Vec<(u64, QueueId)> {
        queue
            .iter()
            .map(|decision| (decision.seq, decision.id.clone()))
            .collect()
    }

    #[test]
    fn queue_orders_every_kind_by_arrival_seq() {
        // Events arrive out of sequence order so the order cannot come from
        // the order the view happened to store its items in.
        let app = projected([
            approval_requested(9, "late", "user", "Allow the later command?"),
            approval_requested(3, "early", "user", "Allow the earlier command?"),
            session_completed(7),
            question_requested(5),
        ]);
        assert_eq!(
            slots(&app.decision_queue()),
            vec![
                (3, QueueId::Approval("early".into())),
                (5, QueueId::Question(5)),
                (7, QueueId::Completion(7)),
                (9, QueueId::Approval("late".into())),
            ]
        );
    }

    #[test]
    fn all_three_kinds_share_one_queue() {
        let app = projected([
            approval_requested(3, "cli", "user", "Allow the command?"),
            question_requested(5),
            session_completed(7),
            session_completed(11),
        ]);
        let queue = app.decision_queue();
        assert_eq!(
            queue
                .iter()
                .map(|decision| match decision.subject {
                    Subject::Approval(_) => "approval",
                    Subject::Question(_) => "question",
                    Subject::Completion(_) => "completion",
                })
                .collect::<Vec<_>>(),
            ["approval", "question", "completion"]
        );
    }

    #[test]
    fn replay_rebuilds_the_same_head() {
        let events = [
            approval_requested(3, "early", "user", "Allow the earlier command?"),
            question_requested(5),
            session_completed(7),
            approval_requested(9, "late", "user", "Allow the later command?"),
        ];
        let mut live = App::test_app();
        let mut reconnected = App::test_app();
        for event in &events {
            live.view.apply(event);
            reconnected.view.apply(event);
        }
        live.sync_interview();
        reconnected.sync_interview();
        let before = live.decision_queue();
        let after = reconnected.decision_queue();
        assert_eq!(slots(&before), slots(&after));
        assert_eq!(before, after, "the queue is a function of the event stream");
    }

    #[test]
    fn re_publish_keeps_arrival_position() {
        let app = projected([
            approval_requested(4, "again", "user", "Run the capture check"),
            approval_requested(8, "other", "user", "Run the release check"),
            approval_requested(12, "again", "user", "Run the capture check again"),
            session_completed(14),
        ]);
        let queue = app.decision_queue();
        assert_eq!(
            slots(&queue),
            vec![
                (4, QueueId::Approval("again".into())),
                (8, QueueId::Approval("other".into())),
                (14, QueueId::Completion(14)),
            ]
        );
        let Subject::Approval(again) = queue[0].subject else {
            panic!("the re-published dialog keeps the head slot");
        };
        assert_eq!(again.summary, "Run the capture check again");
    }

    #[test]
    fn escalation_moves_an_item_into_the_queue() {
        let app = projected([
            approval_requested(2, "cli", "orchestrator", "Allow the command?"),
            question_requested(5),
            session_completed(7),
            event(11, "approval_escalated", json!({"request": "cli"})),
        ]);
        let queue = app.decision_queue();
        assert_eq!(
            slots(&queue),
            vec![
                (5, QueueId::Question(5)),
                (7, QueueId::Completion(7)),
                (11, QueueId::Approval("cli".into())),
            ]
        );
    }

    #[test]
    fn an_orchestrator_owned_approval_stays_out_until_it_escalates() {
        let mut app = App::test_app();
        app.view
            .apply(&approval_requested(2, "cli", "orchestrator", "Allow?"));
        assert!(app.decision_queue().is_empty());
    }

    #[test]
    fn a_failed_answer_retries_the_pinned_choice() {
        let mut app = App::test_app();
        let conversation = app.conversation.clone();
        app.view
            .apply(&approval_requested(3, "cli", "user", "Allow?"));
        let key = (conversation.clone(), QueueId::Approval("cli".into()));
        assert_eq!(
            app.decision_submissions
                .get(&key)
                .cloned()
                .unwrap_or(Submit::Idle),
            Submit::Idle
        );
        app.send_approval_decision("cli".into(), "deny");
        let Submit::Sending {
            operation_id,
            answer,
        } = &app.decision_submissions[&key]
        else {
            panic!("sending records the operation and the choice it sent");
        };
        assert_eq!(answer, "deny");
        let operation_id = operation_id.clone();
        app.apply_approval_result(Update::ApprovalResult {
            conversation: conversation.clone(),
            request: "cli".into(),
            operation_id: "older-operation".into(),
            result: Err("a late reply for another submit".into()),
            delivery_uncertain: false,
        });
        assert!(
            matches!(app.decision_submissions[&key], Submit::Sending { .. }),
            "only the matching operation settles the decision"
        );
        // Every conversation shares one update channel, so a failure of another
        // conversation's dialog arrives here too. It names the same request id,
        // which is only unique within a conversation.
        app.apply_approval_result(Update::ApprovalResult {
            conversation: "another-conversation".into(),
            request: "cli".into(),
            operation_id: operation_id.clone(),
            result: Err("another conversation's dialog failed".into()),
            delivery_uncertain: false,
        });
        assert!(
            matches!(app.decision_submissions[&key], Submit::Sending { .. }),
            "another conversation's answer settled this one's decision"
        );
        assert!(
            !app.decision_submissions.contains_key(&(
                "another-conversation".into(),
                QueueId::Approval("cli".into())
            )),
            "an answer nobody sent here created submit state"
        );
        app.apply_approval_result(Update::ApprovalResult {
            conversation,
            request: "cli".into(),
            operation_id,
            result: Err("raw daemon error".into()),
            delivery_uncertain: false,
        });
        let Submit::Failed { answer, error, .. } = &app.decision_submissions[&key] else {
            panic!("the raw failure stays visible with the decision");
        };
        assert_eq!(answer, "deny");
        assert_eq!(error, "raw daemon error");
    }

    #[test]
    fn a_result_reaches_the_completion_whose_action_retired_it() {
        let mut app = App::test_app();
        app.view.apply(&session_completed(4));
        // The user confirmed the completion's second option, Create PR, which
        // is the confirm the dock's raised row makes.
        assert!(
            app.select_session_action(1),
            "the dock's confirm chose the completion's second option"
        );
        // The daemon's own route posts the action as a user message, and a card
        // the user has written to is no longer offered for a choice.
        app.view.apply(&create_pr_message(5, 1));
        assert!(
            app.decision_queue().is_empty(),
            "the completion left the queue the moment its action was sent"
        );
        // Then the daemon reports what the action did.
        app.view.apply(&event(
            6,
            "session_action_result",
            json!({"action": "create_pr",
                   "result": {"status": "succeeded", "summary": "PR #12 opened"}}),
        ));
        let reported = app
            .view
            .cards
            .iter()
            .find_map(|card| match card {
                view::TranscriptCard::Completion {
                    seq,
                    actions,
                    latest_result,
                    ..
                } if *seq == 4 => Some((
                    result_for(actions, SessionActionKind::CreatePr),
                    latest_result.clone(),
                )),
                _ => None,
            })
            .expect("the completion the action was taken on is in the transcript");
        let (created, latest_result) = reported;
        assert_eq!(
            created,
            Some(SessionActionResult::Succeeded {
                summary: "PR #12 opened".into()
            }),
            "the result reaches the card that asked for it rather than being \
             dropped because its queue entry is gone"
        );
        assert_eq!(
            latest_result.as_deref(),
            Some("PR #12 opened"),
            "the card reads the daemon's own summary"
        );
    }

    #[test]
    fn a_result_does_not_move_onto_a_completion_that_never_asked() {
        let mut app = App::test_app();
        app.view.apply(&session_completed(4));
        assert!(
            app.select_session_action(1),
            "Create PR was confirmed on the first completion"
        );
        app.view.apply(&create_pr_message(5, 1));
        // The session completed again while that action was still running, so a
        // newer card is queued now and never had an action sent from it.
        app.view.apply(&session_completed(9));
        app.view.apply(&event(
            10,
            "session_action_result",
            json!({"action": "create_pr",
                   "result": {"status": "succeeded", "summary": "PR #12 opened"}}),
        ));
        let result = |seq| {
            app.view.cards.iter().find_map(|card| match card {
                view::TranscriptCard::Completion {
                    seq: at, actions, ..
                } if *at == seq => result_for(actions, SessionActionKind::CreatePr),
                _ => None,
            })
        };
        assert_eq!(
            result(9),
            None,
            "the newer completion is not credited with an action it never took"
        );
        assert_eq!(
            result(4),
            Some(SessionActionResult::Succeeded {
                summary: "PR #12 opened".into()
            }),
            "the answer reaches the card that is still waiting on it"
        );
    }

    /// The degraded rule: a terminal that never answered the enhanced-keyboard
    /// query reports Ctrl+Enter as Ctrl+M, so a plain Enter keeps the draft it
    /// was given — the send has no chord of its own to go to. An empty composer
    /// leaves that Enter to the head, and the flag is the only difference
    /// between this and the enhanced rule.
    #[test]
    fn degraded_enter_sends_text_and_empty_enter_answers_the_head() {
        let head = QueueId::Approval("capture".into());
        let mut app = chat_app_with_a_queued_approval();
        app.enhanced_keyboard = false;
        app.input = InputBuffer::with_text("a draft with no chord of its own");
        assert!(app.key(key(KeyCode::Enter)));
        assert_eq!(
            app.pending_send.as_deref(),
            Some("a draft with no chord of its own"),
            "a degraded terminal lost the only send it has"
        );
        assert_eq!(
            app.submission(&head),
            Submit::Idle,
            "a degraded Enter answered the head while a draft waited"
        );
        // Nothing written leaves the key to the head, as the dock's own row
        // promises, and the send already in flight stays the one request chat
        // made.
        app.input.clear();
        assert!(app.key(key(KeyCode::Enter)));
        assert_eq!(
            app.pending_send.as_deref(),
            Some("a draft with no chord of its own"),
            "the head's Enter made a second chat request"
        );
        assert!(
            matches!(app.submission(&head), Submit::Sending { .. }),
            "an empty Enter answered nothing"
        );

        // The flag is the only thing that changed: an enhanced terminal hands
        // the same draft to Ctrl+Enter and gives the key to the head.
        let mut enhanced = chat_app_with_a_queued_approval();
        enhanced.input = InputBuffer::with_text("a draft with no chord of its own");
        assert!(enhanced.key(key(KeyCode::Enter)));
        assert!(
            enhanced.pending_send.is_none(),
            "the head's Enter let the draft send anyway"
        );
        assert!(matches!(enhanced.submission(&head), Submit::Sending { .. }));
        assert_eq!(
            enhanced.input.text, "a draft with no chord of its own",
            "the head's Enter took the draft it was not given"
        );
    }

    /// Ctrl+Enter is the chat send while a decision waits, on either keyboard
    /// rule, at either chat focus. It never answers the head and never opens
    /// the rigor picker, which Ctrl+M still does.
    #[test]
    fn ctrl_enter_sends_chat_while_a_decision_is_queued() {
        let head = QueueId::Approval("capture".into());
        for enhanced in [true, false] {
            let mut app = chat_app_with_a_queued_approval();
            app.enhanced_keyboard = enhanced;
            app.navigation.focus = NavigationFocus::Composer;
            app.input = InputBuffer::with_text("the draft, never the answer");
            assert!(app.key(KeyEvent::new(KeyCode::Enter, KeyModifiers::CONTROL)));
            assert_eq!(
                app.pending_send.as_deref(),
                Some("the draft, never the answer"),
                "Ctrl+Enter did not send while the terminal reported {enhanced}"
            );
            assert_eq!(
                app.submission(&head),
                Submit::Idle,
                "Ctrl+Enter answered the head at {enhanced}"
            );
            assert!(
                app.picker.is_none(),
                "Ctrl+Enter opened a picker at {enhanced}"
            );
        }
    }

    /// The keys that move the queue head's highlight never reach into the
    /// composer. While nothing is written they move the highlight and nothing
    /// else; once a draft is written the head keeps only the Enter it cannot
    /// take from a send, so every other key keeps the chat meaning that made
    /// it — Up and Down recall history, Tab cycles the surface, the page keys
    /// scroll the transcript and a digit is text. An arrow at either end of the
    /// options has no highlight left to move, so it stays the chat surface's
    /// even with nothing written. Alt+Enter confirms nothing on
    /// either surface, and Esc neither answers a head nor takes one out of the
    /// queue: it keeps the draft stash it makes today, and the stash it brings
    /// back.
    #[test]
    fn highlight_movement_leaves_the_draft_and_history_untouched() {
        let head = QueueId::Approval("capture".into());
        let mut app = chat_app_with_a_queued_approval();
        assert_eq!(raised(&app, &head), 0);
        for (key, expected) in [
            (key(KeyCode::Tab), 1),
            (key(KeyCode::BackTab), 0),
            (key(KeyCode::Down), 1),
            (key(KeyCode::Up), 0),
            (key(KeyCode::Char('2')), 1),
            (key(KeyCode::Char('1')), 0),
        ] {
            app.history = vec!["an earlier message".into()];
            let code = key.code;
            assert!(app.key(key), "the head would not take {code:?}");
            assert_eq!(
                raised(&app, &head),
                expected,
                "{code:?} did not move the highlight"
            );
            assert!(app.input.text.is_empty(), "{code:?} wrote into the draft");
            assert!(
                app.history_index.is_none(),
                "{code:?} recalled chat history"
            );
            assert!(app.pending_send.is_none(), "{code:?} sent an empty draft");
        }

        // A digit past the options the head offers is the chat text it always
        // was, and a highlight already at the top of a draft stays put.
        assert!(app.key(key(KeyCode::Char('7'))));
        assert_eq!(
            app.input.text, "7",
            "a digit the head cannot name was stolen from the draft"
        );
        assert_eq!(raised(&app, &head), 0);

        // At either end of its options the head has no further highlight to
        // move, so the arrow keeps the chat meaning it has always had: at the
        // first option an Up still recalls the earlier message, and at the
        // last a Down still belongs to the chat surface.
        let mut first = chat_app_with_a_queued_approval();
        first.history = vec!["an earlier message".into()];
        assert_eq!(raised(&first, &head), 0);
        assert!(
            first.key(key(KeyCode::Up)),
            "the head swallowed the Up its first option cannot answer"
        );
        assert_eq!(
            raised(&first, &head),
            0,
            "an Up at the first option moved the highlight"
        );
        assert_eq!(
            first.input.text, "an earlier message",
            "the head's first option cost the chat surface its history recall"
        );
        assert!(
            first.history_index.is_some(),
            "the recall the head left alone did not record itself"
        );

        let mut last = chat_app_with_a_queued_approval();
        assert!(last.key(key(KeyCode::Tab)), "the head would not take Tab");
        assert_eq!(raised(&last, &head), 1);
        assert!(
            last.key(key(KeyCode::Down)),
            "the head swallowed the Down its last option cannot answer"
        );
        assert_eq!(
            raised(&last, &head),
            1,
            "a Down at the last option moved the highlight"
        );
        assert!(
            last.input.text.is_empty(),
            "a delegated Down wrote into the draft"
        );
        assert!(
            last.pending_send.is_none(),
            "a delegated Down sent an empty draft"
        );

        // Alt+Enter is delegated, so it keeps inserting a newline and can never
        // gain a confirm or a scroll meaning.
        assert!(app.key(KeyEvent::new(KeyCode::Enter, KeyModifiers::ALT)));
        assert_eq!(
            app.input.text, "7\n",
            "Alt+Enter confirmed the head instead of breaking the line"
        );

        // Esc never answers a head nor takes one out of the queue: it keeps
        // the draft stash it performs today.
        assert!(app.key(key(KeyCode::Esc)));
        assert_eq!(
            app.history_draft, "7\n",
            "Esc stopped stashing the draft it stashes today"
        );
        assert!(app.input.is_empty(), "Esc left the draft on screen");
        assert_eq!(app.submission(&head), Submit::Idle, "Esc answered the head");
        assert_eq!(
            app.decision_queue().len(),
            1,
            "Esc took the decision out of the queue"
        );

        // With a draft written the head claims only that Enter, so every key it
        // leaves alone keeps the meaning that edits a draft: Up and Down are
        // history recall, and neither the highlight nor the queue moved.
        let mut drafted = chat_app_with_a_queued_approval();
        drafted.history = vec!["an earlier message".into()];
        drafted.input = InputBuffer::with_text("a draft waiting for its send");
        assert!(drafted.key(key(KeyCode::Up)), "the draft lost Up");
        assert_eq!(
            drafted.input.text, "an earlier message",
            "Up did not recall the history a drafted composer recalls today"
        );
        assert_eq!(
            drafted.history_draft, "a draft waiting for its send",
            "the recalled message discarded the draft it was recalled over"
        );
        assert_eq!(
            raised(&drafted, &head),
            0,
            "the head moved the highlight a draft was editing"
        );
        assert_eq!(
            drafted.submission(&head),
            Submit::Idle,
            "a drafted Up answered the head"
        );
        assert!(
            drafted.pending_send.is_none(),
            "a drafted Up sent the draft it was given"
        );
        assert!(drafted.key(key(KeyCode::Down)), "the draft lost Down");
        assert_eq!(
            drafted.input.text, "a draft waiting for its send",
            "Down did not return to the draft history recall had stashed"
        );
        assert!(
            drafted.history_index.is_none(),
            "Down left the history recall open"
        );

        // The page keys stay the transcript scroll they are today, and a digit
        // is text the user typed rather than an option the head named.
        assert!(drafted.key(key(KeyCode::PageUp)), "the draft lost PgUp");
        assert_eq!(
            drafted.scroll, 10,
            "the head paged its own body instead of leaving the transcript scroll"
        );
        assert!(drafted.key(key(KeyCode::Char('2'))));
        assert_eq!(
            drafted.input.text, "a draft waiting for its send2",
            "a digit was taken from a draft instead of typed into it"
        );
        assert_eq!(raised(&drafted, &head), 0);

        // Alt+Enter is delegated on this surface too, so a draft keeps its
        // newline where the head holds its Enter.
        let written = drafted.input.text.clone();
        assert!(drafted.key(KeyEvent::new(KeyCode::Enter, KeyModifiers::ALT)));
        assert_eq!(
            drafted.input.text,
            format!("{written}\n"),
            "Alt+Enter confirmed the head instead of breaking the line a draft was written in"
        );
        assert_eq!(
            drafted.submission(&head),
            Submit::Idle,
            "Alt+Enter answered the head a draft was editing"
        );

        // Esc answers nothing either: with a recall open it brings back exactly
        // the draft that recall stashed, and leaves the queue and its head be.
        let mut restored = chat_app_with_a_queued_approval();
        restored.history = vec!["an earlier message".into()];
        restored.input = InputBuffer::with_text("a draft waiting for its send");
        assert!(restored.key(key(KeyCode::Up)));
        let stashed = restored.history_draft.clone();
        assert_eq!(
            restored
                .decision_queue()
                .first()
                .map(|decision| decision.id.clone()),
            Some(head.clone()),
            "history recall changed which decision heads the queue"
        );
        assert!(restored.key(key(KeyCode::Esc)), "the draft lost Esc");
        assert_eq!(
            restored.input.text, stashed,
            "Esc did not restore the draft it restores today"
        );
        assert!(
            restored.history_index.is_none(),
            "Esc left the history recall open"
        );
        assert_eq!(
            restored.decision_queue().len(),
            1,
            "Esc took the decision out of the queue"
        );
        assert_eq!(
            restored.decision_queue()[0].id,
            head,
            "Esc changed which decision heads the queue"
        );
        assert_eq!(
            restored.submission(&head),
            Submit::Idle,
            "Esc answered the head"
        );

        // At the chat surface a draft's Tab is still the cycle to the graph;
        // at the composer it is a key the composer ignores. Either way the
        // head never answers it, and raises nothing.
        let mut cycled = chat_app_with_a_queued_approval();
        cycled.input = InputBuffer::with_text("a draft waiting for its send");
        assert!(cycled.key(key(KeyCode::Tab)), "the draft lost Tab");
        assert_eq!(
            cycled.navigation.background_focus,
            Focus::Graph,
            "the head took the focus cycle a draft's Tab performs"
        );
        assert_eq!(raised(&cycled, &head), 0);

        let mut composer = chat_app_with_a_queued_approval();
        composer.navigation.focus = NavigationFocus::Composer;
        composer.input = InputBuffer::with_text("a draft waiting for its send");
        assert!(composer.key(key(KeyCode::Tab)), "the composer lost Tab");
        assert_eq!(
            composer.input.text, "a draft waiting for its send",
            "the head took a Tab the composer was editing"
        );
        assert_eq!(raised(&composer, &head), 0);
        assert_eq!(
            composer.navigation.background_focus,
            Focus::Chat,
            "a composer Tab left the chat surface it began on"
        );
    }

    /// One CLI dialog offering a single option answers a digit and a confirm,
    /// and nothing else: its highlight is already at both ends of a list of one,
    /// so Up and Down reach the chat surface rather than moving the highlight
    /// they cannot move. This is the same rule the queue applies at the ends of
    /// a longer list, applied where the clamp has nowhere to go.
    #[test]
    fn a_head_with_one_option_answers_no_arrow_it_cannot_move() {
        let head = QueueId::Approval("confirm".into());
        let mut app = App::test_app();
        app.set_focus(Focus::Chat);
        app.view.apply(&event(
            3,
            "approval_requested",
            json!({
                "request": "confirm",
                "role": "worker:t1",
                "provider": "codex",
                "summary": "Continue the session on its session branch?",
                "decider": "user",
                "options": [
                    {"id": "continue", "label": "Continue work", "decision": "allow_once"}
                ]
            }),
        ));
        assert_eq!(
            app.decision_queue().len(),
            1,
            "the one-option dialog is not the queue head"
        );
        app.history = vec!["an earlier message".into()];

        assert!(
            app.key(key(KeyCode::Up)),
            "the head swallowed the Up its only option cannot answer"
        );
        assert_eq!(raised(&app, &head), 0, "an Up moved a lone option");
        assert_eq!(
            app.input.text, "an earlier message",
            "the head cost the chat surface its history recall"
        );
        assert!(
            app.history_index.is_some(),
            "the recall the head left alone did not record itself"
        );
        assert_eq!(
            app.submission(&head),
            Submit::Idle,
            "an arrow answered the head"
        );

        assert!(
            app.key(key(KeyCode::Down)),
            "the head swallowed the Down its only option cannot answer"
        );
        assert_eq!(raised(&app, &head), 0, "a Down moved a lone option");
        assert!(
            app.input.text.is_empty(),
            "the Down left the recalled message in the draft it restores from"
        );
        assert!(
            app.history_index.is_none(),
            "the Down left the history recall open"
        );

        // The keys that do name its option still answer it: the digit raises
        // the lone option, and Enter posts exactly that answer.
        assert!(app.key(key(KeyCode::Char('1'))), "the head lost '1'");
        assert!(app.key(key(KeyCode::Enter)), "the head lost Enter");
        assert!(
            matches!(app.submission(&head), Submit::Sending { .. }),
            "a one-option head answered nothing: {:?}",
            app.submission(&head)
        );
    }

    fn result_for(
        actions: &[crate::lean::tui::view::CompletionActionState],
        kind: SessionActionKind,
    ) -> Option<SessionActionResult> {
        actions
            .iter()
            .find(|action| action.kind == kind)
            .and_then(|action| action.result.clone())
    }
}
