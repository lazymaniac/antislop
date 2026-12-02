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
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

/// Which decision a queue slot or a submit state refers to.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(in crate::lean::tui) enum QueueId {
    /// CLI approval dialog, by its daemon request id.
    Approval(String),
    /// Interview or scope question, by the sequence of the event that raised it.
    Question(u64),
    /// The conversation's session completion; only one is ever active.
    Completion,
}

/// The answer a submit sends, pinned so a retry repeats that same decision.
/// The daemon accepts a repeated approval answer only while the choice and the
/// answerer match the first attempt, and rejects free text for an approval.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(in crate::lean::tui) enum Answer {
    /// Approval option id.
    Choice(String),
    /// Free-text reply to an interview or scope question.
    Reply(String),
    /// Session completion action.
    Action(crate::lean::daemon::SessionActionKind),
}

/// How far sending one queued decision's [`Answer`] has gotten.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(in crate::lean::tui) enum Submit {
    /// Nothing has been sent for this decision yet.
    Idle,
    Sending {
        operation_id: String,
        answer: Answer,
    },
    /// The daemon accepted the answer; the decision stays queued until it
    /// resolves, so no second answer is sent.
    Accepted {
        operation_id: String,
        answer: Answer,
    },
    Failed {
        operation_id: String,
        answer: Answer,
        error: String,
    },
}

impl Submit {
    /// Id of this submit's operation; `None` while nothing was sent.
    pub(in crate::lean::tui) fn operation(&self) -> Option<&str> {
        match self {
            Self::Idle => None,
            Self::Sending { operation_id, .. }
            | Self::Accepted { operation_id, .. }
            | Self::Failed { operation_id, .. } => Some(operation_id),
        }
    }

    /// Whether an answer is in flight or accepted and waiting to resolve, so
    /// another submit would be a second answer to the same decision.
    pub(in crate::lean::tui) fn pending(&self) -> bool {
        matches!(self, Self::Sending { .. } | Self::Accepted { .. })
    }

    /// Raw failure a retry has to resolve.
    pub(in crate::lean::tui) fn error(&self) -> Option<&str> {
        match self {
            Self::Failed { error, .. } => Some(error),
            _ => None,
        }
    }

    /// The answer a retry must resubmit; `None` while nothing was sent.
    pub(in crate::lean::tui) fn answer(&self) -> Option<&Answer> {
        match self {
            Self::Idle => None,
            Self::Sending { answer, .. }
            | Self::Accepted { answer, .. }
            | Self::Failed { answer, .. } => Some(answer),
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

impl Subject<'_> {
    /// The answer that confirms this decision's `option`, or `None` when the
    /// item has no such option. A question is answered by its option label; a
    /// typed reply travels as [`Answer::Reply`] too, supplied by the caller.
    pub(in crate::lean::tui) fn option_answer(&self, option: usize) -> Option<Answer> {
        match self {
            Self::Approval(approval) => approval
                .options
                .get(option)
                .map(|(id, ..)| Answer::Choice(id.clone())),
            Self::Question(form) => form
                .question
                .options
                .get(option)
                .map(|choice| Answer::Reply(choice.label.clone())),
            Self::Completion(view::TranscriptCard::Completion { actions, .. }) => actions
                .get(option)
                .map(|action| Answer::Action(action.kind)),
            Self::Completion(_) => None,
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
                id: QueueId::Completion,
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

    /// How a count from [`super::App::decisions_waiting`] is worded, so the two places
    /// that state the wait - the paragraph the identity row draws, which is what
    /// a frame paints, and the header line `App::header_line` builds - phrase it
    /// identically instead of keeping two copies of the wording that can drift.
    pub(in crate::lean::tui) fn decisions_waiting_text(waiting: usize) -> String {
        format!("{waiting} decision(s) waiting")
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

    /// Drop submit state whose decision left the active conversation's queue:
    /// an approval that resolved, a question that was answered, or a completion
    /// whose work continued. Another conversation's state stays, so a failure
    /// is still there when the user switches back.
    pub(in crate::lean::tui) fn prune_decision_submissions(&mut self) {
        let queued = self
            .decision_queue()
            .into_iter()
            .map(|decision| decision.id)
            .collect::<Vec<_>>();
        let conversation = &self.conversation;
        self.decision_submissions
            .retain(|(owner, id), _| owner != conversation || queued.contains(id));
        self.raised_options
            .retain(|(owner, id), _| owner != conversation || queued.contains(id));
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
            QueueId::Completion => self.view.raise_completion_action(option),
            QueueId::Approval(_) => {}
        }
    }

    /// Record what this conversation was told about an action on its session
    /// completion: that the user chose it, and what came back. The daemon
    /// records its own results as events; a request that failed before it
    /// landed is known only here, so without this record the failure vanishes
    /// when the view is rebuilt after a conversation switch.
    ///
    /// The completion a record is about: `completion` when the caller knows
    /// it, as the confirm that just chose on a card does; otherwise the record
    /// already kept for this conversation, which is the choice still waiting on
    /// an answer; and failing that the completion awaiting this action, which
    /// for the confirm that first made the choice is the card the dock showed.
    /// Returns that sequence, so the caller can record the same answer on the
    /// same card, or `None` when nothing names one: a result about a
    /// conversation this view is not showing with no earlier record to key it
    /// to.
    pub(in crate::lean::tui) fn record_session_action(
        &mut self,
        conversation: &str,
        completion: Option<u64>,
        action: crate::lean::daemon::SessionActionKind,
        result: &crate::lean::daemon::SessionActionResult,
    ) -> Option<u64> {
        let completion = completion
            .or_else(|| {
                self.session_action_status
                    .get(conversation)
                    .map(|(completion, _)| *completion)
            })
            .or_else(|| {
                (conversation == self.conversation).then(|| {
                    self.view
                        .completion_seq(&view::CompletionTarget::Awaiting(action))
                })?
            });
        let completion = completion?;
        match self.session_action_status.get_mut(conversation) {
            Some((seen, results)) if *seen == completion => {
                match results.iter_mut().find(|(kind, _)| *kind == action) {
                    Some(seen) => seen.1 = result.clone(),
                    None => results.push((action, result.clone())),
                }
            }
            _ => {
                self.session_action_status.insert(
                    conversation.to_owned(),
                    (completion, vec![(action, result.clone())]),
                );
            }
        }
        Some(completion)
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

    /// What answering `option` of the queue head amounts to: where the answer
    /// goes and what it says, or `None` while no head waits or offers that
    /// option. Where a send is in flight or has failed the head answers with
    /// the option that send pinned, which is the option the dock still
    /// highlights unless a later step moved it: the daemon repeats an approval
    /// answer only while the choice and the answerer match the first attempt,
    /// so re-deriving the answer from a highlight the user has since moved
    /// would post a second, different answer. Read off the queue before any
    /// effect, because the queue borrows the view that answering changes.
    fn head_confirmation(&self, option: usize) -> Option<Confirmation> {
        let head = self.decision_queue().into_iter().next()?;
        let option = self.pinned_option(&head).unwrap_or(option);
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
            (QueueId::Completion, Subject::Completion(card)) => {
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

    /// The option whose answer this head has already been sent: the pinned
    /// answer, compared against the answers the head offers. `None` while
    /// nothing is pinned, or while the pinned answer names an option the head no
    /// longer offers — a re-published dialog or a rebuilt card — where the
    /// option in front of the user answers instead.
    fn pinned_option(&self, head: &Decision<'_>) -> Option<usize> {
        let submission = self.submission(&head.id);
        let pinned = submission.answer()?;
        (0..head.option_count())
            .find(|option| head.subject.option_answer(*option).as_ref() == Some(pinned))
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
                self.highlight_head_option(&head, option);
                Some(true)
            }
            KeyCode::Char(digit @ '1'..='9') if !control && !alt => {
                let option = head.named(digit)?;
                self.highlight_head_option(&head, option);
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

    /// Raise `option` of the snapshot head as the one a confirm posts, where
    /// `option` is already one this head offers because the caller named it
    /// from the head's own snapshot. Moving the highlight starts a new
    /// decision: the answer a failed submit pinned belonged to the option it
    /// was made on, and the daemon reads a different choice as a second answer
    /// to the same dialog, so the pin goes with the option it was pinned to.
    fn highlight_head_option(&mut self, head: &HeadSnapshot, option: usize) {
        self.raise_head_option(&head.id, option);
        if option != head.raised && matches!(self.submission(&head.id), Submit::Failed { .. }) {
            self.decision_submissions
                .remove(&(self.conversation.clone(), head.id.clone()));
        }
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

    /// Send this conversation's answer to `request`. `choice` is the option id
    /// the caller resolved through [`Subject::option_answer`], so the first
    /// answer and the retry after a failure post the same bytes.
    ///
    /// One answer is owed per decision: while a send is in flight, or once the
    /// daemon has taken it, the answer it pinned is still the answer to this
    /// request, so confirming again posts nothing. A failed send is not pending,
    /// so the retry the user can see at the head resubmits that same choice.
    pub(super) fn send_approval_decision(&mut self, request: String, choice: &str) {
        let id = QueueId::Approval(request.clone());
        if self.submission(&id).pending() {
            return;
        }
        let conversation = self.conversation.clone();
        let operation_id = crate::id();
        // Pin the answer to this operation: the daemon repeats an approval
        // answer only while the choice and answerer match the first attempt, so
        // a retry must resubmit this choice rather than the highlighted one.
        let answer = Answer::Choice(choice.to_owned());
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
            let result = client
                .call(&crate::lean::daemon::Request::Conversation(
                    crate::lean::daemon::ConversationRequest::AnswerApproval {
                        conversation: conversation.clone(),
                        operation_id: Some(operation_id.clone()),
                        request: request.clone(),
                        choice: choice.clone(),
                    },
                ))
                .map(|_| ())
                .map_err(|error| error.to_string());
            let _ = updates.send(crate::lean::tui::Update::ApprovalResult {
                conversation,
                request,
                operation_id,
                result,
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
        } = update
        else {
            unreachable!()
        };
        let key = (conversation, QueueId::Approval(request));
        let Some(status) = self.decision_submissions.get(&key) else {
            return;
        };
        if status.operation() != Some(&operation_id) {
            return;
        }
        let Some(answer) = status.answer().cloned() else {
            return;
        };
        let settled = match result {
            Ok(()) => Submit::Accepted {
                operation_id,
                answer,
            },
            // The daemon's own words stay attached to the decision, which is
            // still queued: the head carries them until an answer lands.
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
            .is_none_or(|head| matches!(head.id, QueueId::Completion))
    }

    /// Re-apply what this conversation was told about its session completion
    /// after its view was rebuilt from the event stream. Each result goes back
    /// onto the completion it was recorded for, and the record goes away once
    /// no card of that completion is left to record on: a rebuilt transcript
    /// carries no queued marker of the frontend's, so the recorded sequence is
    /// the only thing that ties a result to its card.
    pub(in crate::lean::tui) fn restore_session_action_status(&mut self, conversation: &str) {
        let recorded = self.session_action_status.get(conversation).cloned();
        let Some((completion, results)) = recorded else {
            return;
        };
        for (action, result) in results {
            if !self.view.set_session_action_result(
                view::CompletionTarget::Sequence(completion),
                action,
                result,
            ) {
                self.session_action_status.remove(conversation);
                return;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lean::daemon::{SessionActionKind, SessionActionResult};
    use crate::lean::tui::{App, InputBuffer, Update, View};
    use serde_json::{Value, json};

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
                (7, QueueId::Completion),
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
                (14, QueueId::Completion),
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
                (7, QueueId::Completion),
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
    fn submit_state_drops_when_its_decision_leaves_the_queue() {
        let mut app = App::test_app();
        let conversation = app.conversation.clone();
        for event in [
            approval_requested(3, "cli", "user", "Allow?"),
            question_requested(5),
            session_completed(7),
        ] {
            app.view.apply(&event);
        }
        app.sync_interview();
        for (id, answer) in [
            (
                QueueId::Approval("cli".into()),
                Answer::Choice("deny".into()),
            ),
            (QueueId::Question(5), Answer::Reply("Queue only".into())),
            (
                QueueId::Completion,
                Answer::Action(SessionActionKind::CreatePr),
            ),
        ] {
            app.decision_submissions.insert(
                (conversation.clone(), id),
                Submit::Sending {
                    operation_id: "op".into(),
                    answer,
                },
            );
        }
        // The daemon has settled the frontend's submission; the projection
        // records that on the form, which takes the question out of the queue.
        app.interview_forms
            .get_mut(&conversation)
            .expect("question form")
            .sent = true;
        app.view
            .apply(&event(9, "approval_resolved", json!({"request": "cli"})));
        app.prune_decision_submissions();
        assert_eq!(
            app.decision_submissions
                .keys()
                .filter(|(owner, _)| *owner == conversation)
                .map(|(_, id)| id.clone())
                .collect::<Vec<_>>(),
            [QueueId::Completion],
            "a resolved approval and an answered question lose their state"
        );
        // Continuing the session withdraws the completion card.
        app.apply_update(Update::Events {
            conversation: conversation.clone(),
            generation: app.generation,
            events: vec![event(
                11,
                "session_action_result",
                json!({"action": "continue_work", "result": {"status": "succeeded", "summary": "kept going"}}),
            )],
            idle: false,
            observer: false,
        });
        assert!(
            app.decision_submissions
                .keys()
                .all(|(owner, _)| *owner != conversation),
            "a withdrawn completion loses its state too"
        );
    }

    #[test]
    fn submit_state_of_another_conversation_survives_a_switch() {
        let mut app = App::test_app();
        app.decision_submissions.insert(
            ("other-session".into(), QueueId::Approval("cli".into())),
            Submit::Failed {
                operation_id: "op".into(),
                answer: Answer::Choice("deny".into()),
                error: "socket closed".into(),
            },
        );
        app.prune_decision_submissions();
        assert!(
            app.decision_submissions
                .contains_key(&("other-session".into(), QueueId::Approval("cli".into())))
        );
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
        assert_eq!(*answer, Answer::Choice("deny".into()));
        let operation_id = operation_id.clone();
        app.apply_approval_result(Update::ApprovalResult {
            conversation: conversation.clone(),
            request: "cli".into(),
            operation_id: "older-operation".into(),
            result: Err("a late reply for another submit".into()),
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
        });
        let Submit::Failed { answer, error, .. } = &app.decision_submissions[&key] else {
            panic!("the raw failure stays visible with the decision");
        };
        assert_eq!(*answer, Answer::Choice("deny".into()));
        assert_eq!(error, "raw daemon error");
    }

    #[test]
    fn a_session_action_failure_survives_switching_conversations() {
        let mut app = App::test_app();
        let shown = app.conversation.clone();
        app.view.apply(&session_completed(4));
        // The user chose Create PR while this conversation was on screen. The
        // daemon learns of the choice only from the request the frontend sends,
        // so the frontend keeps the fact that it was made.
        assert_eq!(
            app.record_session_action(
                &shown,
                None,
                SessionActionKind::CreatePr,
                &SessionActionResult::Queued { message: 0 },
            ),
            Some(4),
            "the choice is keyed to the completion the dock was showing"
        );
        // The user switches to another session, which drops this view and
        // rebuilds it from that session's events, and the raw failure arrives.
        app.conversation = "another-session".into();
        app.view = View::default();
        let failed = SessionActionResult::Failed {
            details: "gh: authentication failed".into(),
        };
        app.apply_update(Update::SessionAction {
            conversation: shown.clone(),
            action: SessionActionKind::CreatePr,
            result: failed.clone(),
        });
        assert!(
            app.decision_queue().is_empty(),
            "the conversation now shown has no decision of the other one"
        );
        // Switching back rebuilds the view from the event stream.
        app.conversation = shown.clone();
        app.view = View::default();
        app.apply_update(Update::Events {
            conversation: shown.clone(),
            generation: app.generation,
            events: vec![session_completed(4)],
            idle: false,
            observer: false,
        });
        let actions = match app
            .decision_queue()
            .iter()
            .find(|decision| decision.id == QueueId::Completion)
            .expect("the completion is queued again")
            .subject
        {
            Subject::Completion(view::TranscriptCard::Completion { actions, .. }) => actions,
            _ => panic!("the queued completion carries its actions"),
        };
        assert_eq!(
            result_for(actions, SessionActionKind::CreatePr),
            Some(failed),
            "a failure that arrived while another conversation was shown is\
             still there after switching back"
        );
    }

    #[test]
    fn an_action_result_does_not_follow_to_a_later_completion() {
        let mut app = App::test_app();
        let shown = app.conversation.clone();
        app.view.apply(&session_completed(4));
        assert_eq!(
            app.record_session_action(
                &shown,
                None,
                SessionActionKind::CreatePr,
                &SessionActionResult::Failed {
                    details: "gh: authentication failed".into(),
                },
            ),
            Some(4),
            "the failure is keyed to the completion the choice was made on"
        );
        // The session completed again, so the recorded result belongs to work
        // the user has already moved past.
        app.view = View::default();
        app.view.apply(&session_completed(9));
        app.restore_session_action_status(&shown);
        let actions = match app
            .decision_queue()
            .iter()
            .find(|decision| decision.id == QueueId::Completion)
            .expect("the new completion is queued")
            .subject
        {
            Subject::Completion(view::TranscriptCard::Completion { actions, .. }) => actions,
            _ => panic!("the queued completion carries its actions"),
        };
        assert_eq!(
            result_for(actions, SessionActionKind::CreatePr),
            None,
            "an older failure is not shown as the result of a new action"
        );
        assert!(
            !app.session_action_status.contains_key(&shown),
            "a record for a completion the user moved past is dropped"
        );
    }

    #[test]
    fn a_result_reaches_the_completion_whose_action_retired_it() {
        let mut app = App::test_app();
        let shown = app.conversation.clone();
        app.view.apply(&session_completed(4));
        // The user confirmed the completion's second option, Create PR, which
        // is the confirm the dock's raised row makes.
        assert!(
            app.select_session_action(1),
            "the dock's confirm chose the completion's second option"
        );
        // The daemon's own route posts the action as a user message, and a card
        // the user has written to is no longer offered for a choice.
        app.view.apply(&event(
            5,
            "message",
            json!({"author": "user", "text": "Create a pull request for this session"}),
        ));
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
        assert_eq!(
            app.record_session_action(
                &shown,
                None,
                SessionActionKind::CreatePr,
                &SessionActionResult::Succeeded {
                    summary: "PR #12 opened".into()
                },
            ),
            Some(4),
            "the record of the choice stays keyed to the completion it was made on"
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
        app.view.apply(&event(
            5,
            "message",
            json!({"author": "user", "text": "Create a pull request for this session"}),
        ));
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

    /// A confirm posts the answer the daemon was already given, rather than one
    /// built from wherever the highlight has moved to: the daemon repeats an
    /// approval answer only while the choice and the answerer match the first
    /// attempt, so a retry that re-read the highlight would be read as a second
    /// answer to the same dialog.
    #[test]
    fn a_retry_answers_with_the_choice_the_daemon_was_first_given() {
        let mut app = App::test_app();
        let conversation = app.conversation.clone();
        app.set_focus(Focus::Chat);
        app.view
            .apply(&approval_requested(3, "cli", "user", "Allow?"));
        let cli = QueueId::Approval("cli".into());
        // Deny is the option raised, and the answer naming it failed. The tab
        // key the dock's hint names is what raises it.
        assert!(
            app.key(key(KeyCode::Tab)),
            "the head would not take the key that raises its second option"
        );
        assert_eq!(
            app.raised_options
                .get(&(conversation.clone(), cli.clone()))
                .copied(),
            Some(1),
            "the key raised something other than the second option"
        );
        app.confirm_head_option(1);
        let (first, operation) = match app.submission(&cli) {
            Submit::Sending {
                answer,
                operation_id,
            } => (answer, operation_id),
            other => panic!("a raised option posted nothing: {other:?}"),
        };
        assert_eq!(first, Answer::Choice("deny".into()));
        app.apply_approval_result(Update::ApprovalResult {
            conversation: conversation.clone(),
            request: "cli".into(),
            operation_id: operation.clone(),
            result: Err("socket closed".into()),
        });
        assert_eq!(
            app.submission(&cli).error(),
            Some("socket closed"),
            "the raw failure is what the dock has to show"
        );
        // The decision stays at the head while it waits unanswered, which is
        // what gives the dock a head to carry those words on.
        assert_eq!(
            app.decision_queue()
                .first()
                .map(|decision| decision.id.clone()),
            Some(cli.clone()),
            "a failed answer took the decision out of the queue it still waits in"
        );

        // Retrying a decision whose answer is still in flight asks for the same
        // bytes, even from a confirm naming the other option.
        app.confirm_head_option(0);
        let resent = match app.submission(&cli) {
            Submit::Sending { answer, .. } => answer,
            other => panic!("the retry posted nothing: {other:?}"),
        };
        assert_eq!(resent, first, "the retry posted an answer of its own");

        // Once the answer landed the dialog stops repeating it, so the same
        // confirm posts nothing rather than a second answer.
        let settled = match app.submission(&cli) {
            Submit::Sending { operation_id, .. } => operation_id,
            _ => unreachable!("the retry recorded its own operation"),
        };
        app.apply_approval_result(Update::ApprovalResult {
            conversation: conversation.clone(),
            request: "cli".into(),
            operation_id: settled,
            result: Ok(()),
        });
        let settled_state = app.submission(&cli);
        assert!(
            matches!(settled_state, Submit::Accepted { .. }),
            "the daemon's reply did not settle the dialog: {settled_state:?}"
        );
        app.confirm_head_option(0);
        assert_eq!(
            app.submission(&cli),
            settled_state,
            "a settled dialog was answered twice"
        );

        // A settled dialog asks for nothing further: the same confirm repeats
        // the answer the daemon already took rather than inventing a second one.
        app.confirm_head_option(1);
        assert_eq!(
            app.submission(&cli),
            settled_state,
            "a settled dialog was answered a second time"
        );

        // A decision queued on its own, with nothing settled about it,
        // answers the option in front of the user rather than repeating an
        // answer another dialog was given.
        let mut fresh = App::test_app();
        fresh.set_focus(Focus::Chat);
        fresh.view.apply(&approval_requested(
            6,
            "another",
            "user",
            "Allow the second command?",
        ));
        assert!(
            fresh.key(key(KeyCode::Down)),
            "the second option was not raised"
        );
        assert_eq!(
            fresh
                .raised_options
                .get(&(
                    fresh.conversation.clone(),
                    QueueId::Approval("another".into())
                ))
                .copied(),
            Some(1),
            "the key raised something other than the second option"
        );
        fresh.confirm_head_option(1);
        match fresh.submission(&QueueId::Approval("another".into())) {
            Submit::Sending {
                answer: Answer::Choice(choice),
                ..
            } => assert_eq!(
                choice, "deny",
                "a fresh dialog answered with another decision's choice"
            ),
            other => panic!("a fresh decision answered nothing: {other:?}"),
        }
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
