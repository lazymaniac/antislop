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
//! Arriving prompts focus the dock. An unfocused head can still claim the
//! chat shortcuts. The review offer is the exception: see [`offer`]. See
//! [`super::App::route_head_keys`] for the split and [`super::App::head_keys`]
//! for the rule the dock names in its key hint.

use super::{ConversationKey, Focus, NavigationFocus, Screen, WorkbenchTab, interview, view};
use crossterm::event::{KeyCode, KeyEvent, KeyEventKind, KeyModifiers};

mod offer;
pub(super) mod session_actions;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(super) enum PromptFocus {
    #[default]
    Idle,
    Focused,
    Dismissed,
    /// The user focused the review offer.
    Offer,
}

/// Which decision a queue slot or a submit state refers to.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(in crate::lean::tui) enum QueueId {
    /// CLI approval dialog, by its daemon request id.
    Approval(String),
    /// Interview or scope question, by the sequence of the event that raised it.
    Question(u64),
    /// A session completion, by its arrival sequence.
    Completion(u64),
    /// The offer to review the whole project; a session holds one at most.
    Offer,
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
    Offer(&'a view::ReviewOffer),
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
            Subject::Offer(_) => 2,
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
    /// Accept or decline the review offer.
    Offer { accept: bool },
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
    /// The latest unresolved prompt directed to the user. Replayed copies
    /// retain their sequence, so unrelated events do not reacquire focus.
    pub(super) fn newest_prompt_arrival(&self) -> Option<u64> {
        let active = self.active_conversation_key();
        let question = self.view.interview_question.as_ref().and_then(|(seq, _)| {
            let sent = self
                .interview_forms
                .get(&active)
                .is_some_and(|form| form.event == *seq && form.sent);
            (!sent).then_some(*seq)
        });
        let completion = self
            .view
            .active_completion()
            .and_then(view::TranscriptCard::completion_awaiting_choice);
        self.view
            .approvals
            .iter()
            .filter(|approval| approval.awaits_user())
            .map(|approval| approval.seq)
            .chain(question)
            .chain(completion)
            .max()
    }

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
        queue.extend(self.live_question().map(|form| Decision {
            id: QueueId::Question(form.event),
            seq: form.event,
            subject: Subject::Question(form),
        }));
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
        // The offer comes after every prompt, however late that one arrived.
        queue.extend(self.queued_offer());
        queue
    }

    /// The queued decisions that wait for the user, which the offer does not.
    pub(in crate::lean::tui) fn prompts_waiting(&self) -> usize {
        let queue = self.decision_queue();
        queue
            .iter()
            .filter(|head| head.id != QueueId::Offer)
            .count()
    }

    /// The currently selected decision, its 1-based position in the arrival-ordered
    /// queue, and the total number of queued decisions. Defaults to the oldest
    /// outstanding decision (position 1) unless an explicit selection is still live.
    pub(in crate::lean::tui) fn selected_decision_slot(
        &self,
    ) -> Option<(Decision<'_>, usize, usize)> {
        let mut queue = self.decision_queue();
        if queue.is_empty() {
            return None;
        }
        // The offer is counted only while it is the head.
        let behind = self.view.review_offer.is_some() && queue.len() > 1;
        let total = queue.len() - usize::from(behind);
        let active = self.active_conversation_key();
        let index = self
            .selected_decisions
            .get(&active)
            .and_then(|wanted| queue.iter().position(|decision| decision.id == *wanted))
            .unwrap_or(0);
        Some((queue.swap_remove(index), index + 1, total))
    }

    /// The decision currently shown in the dock and addressed by dock actions.
    pub(in crate::lean::tui) fn selected_decision(&self) -> Option<Decision<'_>> {
        self.selected_decision_slot()
            .map(|(decision, _, _)| decision)
    }

    /// Explicitly select `id` for the active conversation if it is currently queued.
    pub(in crate::lean::tui) fn select_decision(&mut self, id: QueueId) -> bool {
        if !self
            .decision_queue()
            .iter()
            .any(|decision| decision.id == id)
        {
            return false;
        }
        let active = self.active_conversation_key();
        self.selected_decisions.insert(active, id);
        true
    }

    /// Whether the active conversation has an explicit selected decision that is
    /// still live in the queue.
    pub(in crate::lean::tui) fn explicit_selected_decision_live(&self) -> bool {
        let active = self.active_conversation_key();
        let Some(selected) = self.selected_decisions.get(&active) else {
            return false;
        };
        self.decision_queue()
            .iter()
            .any(|decision| decision.id == *selected)
    }

    /// How many decisions wait for an answer, which is what the header counts:
    /// every decision the dock can put in front of the user, plus a dialog the
    /// daemon asked the orchestrator to decide. The user cannot answer such a
    /// dialog yet, so it is not queued — and when the daemon escalates it, the
    /// queue takes it over and the header counts it from there, which is what
    /// keeps the two from counting one dialog twice.
    pub(in crate::lean::tui) fn decisions_waiting(&self) -> usize {
        self.prompts_waiting() + self.decisions_left_with_orchestrator()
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
            .get(&self.active_conversation_key())
            .filter(|form| form.event == *event && !form.sent)
    }

    /// How far this conversation has gotten sending an answer for `id`. An
    /// item no one has answered yet is [`Submit::Idle`].
    pub(in crate::lean::tui) fn submission(&self, id: &QueueId) -> Submit {
        self.decision_submissions
            .get(&(self.active_conversation_key(), id.clone()))
            .cloned()
            .unwrap_or(Submit::Idle)
    }

    pub(super) fn retire_decision(&mut self, conversation: &ConversationKey, id: QueueId) {
        if self.selected_decisions.get(conversation) == Some(&id) {
            self.selected_decisions.remove(conversation);
        }
        let key = (conversation.clone(), id);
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
            .get(&(self.active_conversation_key(), decision.id.clone()))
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
        let active = self.active_conversation_key();
        self.raised_options
            .insert((active.clone(), id.clone()), option);
        match id {
            QueueId::Question(event) => {
                if let Some(form) = self.interview_forms.get_mut(&active)
                    && form.event == *event
                {
                    form.selected = option;
                }
            }
            QueueId::Completion(_) => self.view.raise_completion_action(option),
            QueueId::Approval(_) | QueueId::Offer => {}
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

    pub(in crate::lean::tui) fn click_head_option(&mut self, option: usize) {
        if let Some(head) = self.selected_decision()
            && let Some(retry) = self.completion_retry(&head.id, option)
            && !retry.retry_armed
        {
            // Clicking the highlighted action is already an explicit confirmation.
            let action = retry.action;
            let id = head.id;
            self.arm_completion_retry(&id, action);
        }
        self.confirm_head_option(option);
    }

    /// Confirm the displayed option. The send guard prevents a second attempt
    /// while an answer is pending. After refusal the selected option is sent,
    /// whether the user keeps the same choice or deliberately changes it.
    fn head_confirmation(&self, option: usize) -> Option<Confirmation> {
        let head = self.selected_decision()?;
        match head.subject {
            Subject::Approval(approval) => {
                let choice = approval.options.get(option).map(|(id, ..)| id.clone())?;
                Some(Confirmation::Approval {
                    request: approval.request.clone(),
                    choice,
                })
            }
            Subject::Question(form) => {
                if option == form.question.options.len() {
                    return Some(Confirmation::OpenAnswer {
                        event: form.event,
                        option,
                    });
                }
                let answer = form.answer_message(&form.question.options.get(option)?.label);
                Some(Confirmation::Question { answer })
            }
            Subject::Completion(view::TranscriptCard::Completion { actions, .. }) => {
                (option < actions.len()).then_some(Confirmation::Completion { index: option })
            }
            Subject::Completion(_) => None,
            Subject::Offer(_) => Some(Confirmation::Offer {
                accept: option == 0,
            }),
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
                let active = self.active_conversation_key();
                if let Some(form) = self
                    .interview_forms
                    .get_mut(&active)
                    .filter(|form| form.event == event)
                {
                    form.selected = option;
                    form.summon();
                }
            }
            Confirmation::Offer { accept } => self.send_offer_answer(accept),
        }
    }

    /// The composer the queue head may hold, and nothing else: the graph,
    /// the workbench panes and the attached CLI, the agent composer, the plan
    /// review and an open comment editor each keep their own Enter and their own
    /// digits, and an expanded graph card keeps the dock's rows. The focus test
    /// is what protects the workbench tab digits: leaving the composer for the
    /// workbench content leaves `background_focus` on chat, so a focus-blind
    /// rule would take a digit that belongs to a tab.
    fn chat_surface_holds_keys(&self) -> bool {
        self.navigation.background_focus == Focus::Chat
            && self.navigation.focus == NavigationFocus::Composer
            && self.editor.is_none()
            && self.plan_view.is_none()
            && !self.review_visible()
            && !self.details.as_ref().is_some_and(|details| details.editing)
            && self.graph_expanded.is_none()
    }

    pub(in crate::lean::tui) fn workbench_completion_holds_retry_keys(&self) -> bool {
        self.navigation.screen == Screen::Workbench
            && self.navigation.focus == NavigationFocus::WorkbenchContent
            && self.navigation.presentation().tab == WorkbenchTab::Summary
            && self.details.as_ref().is_some_and(|details| {
                details.key == "conversation" && !details.editing && !details.searching
            })
    }

    /// What the decision at the head of the queue claims of the chat surface's
    /// keys, for a caller that already knows a decision waits — a frame reads
    /// that off the head it built, a keystroke off the snapshot it read.
    ///
    /// `confirm` claims plain Enter; `selection` claims the option keys. A
    /// composer that holds text or an attached image keeps both, on every
    /// terminal, so Enter sends what was written and the decision stays
    /// waiting. An uncertain completion claims Enter under the same draft
    /// rule and offers no options. The review offer claims nothing until the
    /// user focuses it.
    pub(in crate::lean::tui) fn head_keys(&self, delivery_uncertain: bool) -> HeadKeys {
        use super::input_owner::{InputKind, InputOwner};
        let owner = self.input_owner(InputKind::Key);
        if owner == InputOwner::Decision {
            return HeadKeys {
                confirm: true,
                selection: !delivery_uncertain,
            };
        }
        if self.offer_is_head() {
            return HeadKeys::NONE;
        }
        let held = self.prompt_focus != PromptFocus::Dismissed
            && owner != InputOwner::DetailsInput
            && self.chat_surface_holds_keys();
        let drafted = !self.input.is_empty() || self.has_pending_images();
        HeadKeys {
            confirm: held && !drafted,
            selection: held && !drafted && !delivery_uncertain,
        }
    }

    /// Alt+R arms a retry and Enter confirms it on either completion surface.
    /// The first key can keep repeating through a refusal without a new RPC.
    pub(in crate::lean::tui) fn route_completion_retry(
        &mut self,
        id: &QueueId,
        option: usize,
        key: KeyEvent,
    ) -> bool {
        if !matches!(
            (key.code, key.modifiers),
            (KeyCode::Char('r'), KeyModifiers::ALT) | (KeyCode::Enter, KeyModifiers::NONE)
        ) {
            return false;
        }
        let Some(retry) = self.completion_retry(id, option) else {
            return false;
        };
        if key.kind != KeyEventKind::Press {
            return true;
        }
        if key.code == KeyCode::Char('r') {
            let action = retry.action;
            self.arm_completion_retry(id, action);
        } else if retry.retry_armed {
            self.select_session_action(option);
        }
        true
    }

    /// Give one chat key to the queue head, or delegate it. `Some` is the head
    /// consuming the key, so no second surface sees it.
    ///
    /// Enter confirms the highlighted option while the composer holds neither
    /// text nor an image; otherwise the head leaves it to chat. Retrying a
    /// failed completion first requires Alt+R. Ctrl+Enter goes to chat.
    /// Alt+Enter is delegated so that it keeps inserting a newline and can
    /// never gain a confirm or a scroll meaning.
    /// Up/Down and Tab/BackTab move the highlight and, outside the composer, a
    /// digit names one;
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
        if head.keys.confirm
            && let Some(option) = head.confirmable()
            && self.route_completion_retry(&head.id, option, key)
        {
            return Some(true);
        }
        use super::input_owner::{InputKind, InputOwner};
        let owner = self.input_owner(InputKind::Key);
        let docked = owner == InputOwner::Decision;
        if key.code == KeyCode::Enter && !alt && head.keys.confirm {
            if control {
                if !docked {
                    self.submit();
                }
            } else if key.kind == KeyEventKind::Press
                && let Some(option) = head.confirmable()
            {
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
            KeyCode::Char(digit @ '1'..='9') if docked && !control && !alt => {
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
        let head = self.selected_decision()?;
        let delivery_uncertain = self
            .completion_delivery_failures(&head.id)
            .any(|(attempt, _)| attempt.delivery_uncertain);
        let keys = self.head_keys(delivery_uncertain);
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
        let raised = self.head_option(&head);
        Some(HeadSnapshot {
            options: if delivery_uncertain {
                0
            } else {
                head.option_count()
            },
            raised,
            id: head.id,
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
        form.visible || self.interview_visible() || self.view.scope_confirmation_summary.is_some()
    }

    /// Page the body the dock paints under the queue head, named by the event
    /// that queued it. Only a question head has one; every other head leaves
    /// PgUp and PgDn as the transcript scroll `chat_key` gives them.
    fn scroll_head_body(&mut self, event: u64, down: bool) {
        let active = self.active_conversation_key();
        if let Some(form) = self
            .interview_forms
            .get_mut(&active)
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
        let Some(approval) = self
            .view
            .approvals
            .iter()
            .find(|approval| approval.request == request && approval.awaits_user())
        else {
            self.notice = Some("That approval is no longer waiting for your decision.".into());
            return;
        };
        if !approval.options.iter().any(|(opt_id, ..)| opt_id == choice) {
            self.notice = Some("That approval option is no longer available.".into());
            return;
        }
        let conversation = self.active_conversation_key();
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
                conversation.conversation.clone(),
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
        self.settle_submission(key, &operation_id, result, delivery_uncertain);
    }

    /// Records what the reply to `operation` made of the submit at `key`. A
    /// reply to another attempt changes nothing.
    fn settle_submission(
        &mut self,
        key: (ConversationKey, QueueId),
        operation: &str,
        result: Result<(), String>,
        delivery_uncertain: bool,
    ) {
        let Some(Submit::Sending {
            operation_id,
            answer,
        }) = self.decision_submissions.get(&key).cloned()
        else {
            return;
        };
        if operation_id != operation {
            return;
        }
        let settled = settled(operation_id, answer, result, delivery_uncertain);
        self.decision_submissions.insert(key, settled);
    }
}

/// What the reply makes of the attempt that was sent.
fn settled(
    operation_id: String,
    answer: String,
    result: Result<(), String>,
    delivery_uncertain: bool,
) -> Submit {
    match result {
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
    }
}

#[cfg(test)]
pub(in crate::lean::tui) mod tests;
