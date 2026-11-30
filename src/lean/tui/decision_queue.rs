//! Every decision that waits for the user, merged into one arrival-ordered
//! queue, plus the submit state pinned to each item.
//!
//! The queue is a pure function of the conversation's event stream: the
//! frontend rebuilds its view from sequence 0 whenever the user switches
//! conversation or reconnects, so an item is placed by the sequence of the
//! event that queued it. No arrival log, cursor or age is kept per item — an
//! escalated approval is re-stamped to the escalation event, and an elapsed
//! time would then disagree with the position that re-stamping produced.

use super::{interview, view};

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
            .filter(|approval| !approval.orchestrator)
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

    /// How many decisions wait on the user right now. Out of a frame, where no
    /// dock head exists to carry the count, this is how to ask; inside one the
    /// head's own count is used, so the queue is built once a frame and the
    /// header can never disagree with the dock about what is queued.
    pub(in crate::lean::tui) fn decisions_waiting(&self) -> usize {
        self.decision_queue().len()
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
    /// this only for the option it already highlights, so the click that first
    /// raised an option never gets here. A question's own-answer option opens
    /// the answer surface instead of sending: until the user types there is no
    /// answer to confirm. An approval keeps its own guard, because the dock
    /// repaints its confirm row until the daemon resolves the dialog.
    pub(in crate::lean::tui) fn confirm_head_option(&mut self, option: usize) {
        let Some(head) = self.decision_queue().into_iter().next() else {
            return;
        };
        match head.subject {
            Subject::Question(form) => {
                let (event, own) = (form.event, option == form.question.options.len());
                if own {
                    if let Some(form) = self
                        .interview_forms
                        .get_mut(&self.conversation)
                        .filter(|form| form.event == event)
                    {
                        form.selected = option;
                        form.visible = true;
                    }
                    return;
                }
                let Some(Answer::Reply(answer)) = head.subject.option_answer(option) else {
                    return;
                };
                self.send_interview_answer(answer);
            }
            Subject::Approval(approval) => {
                let (request, choice) = (
                    approval.request.clone(),
                    approval.options.get(option).map(|(id, ..)| id.clone()),
                );
                let Some(choice) = choice else { return };
                self.send_approval_decision(request, &choice);
            }
            Subject::Completion(_) => {
                if !self.select_session_action(option) {
                    self.notice = Some("That completion no longer waits for a choice.".into());
                }
            }
        }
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
    use crate::lean::tui::{App, Update, View};
    use serde_json::{Value, json};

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
