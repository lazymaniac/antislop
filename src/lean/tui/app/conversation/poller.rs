use super::*;

pub(super) struct Poller {
    pub(super) client: Client,
    pub(super) updates: UpdateSender,
    pub(super) conversation: String,
    pub(super) generation: u64,
    pub(super) stop: Arc<AtomicBool>,
}

#[derive(Default)]
struct HistoryCursor {
    after: u64,
    latest_seq: u64,
    wait_ms: u64,
}

impl Poller {
    pub(super) fn spawn(self) {
        std::thread::spawn(move || self.run());
    }

    fn run(self) {
        let mut cursor = HistoryCursor::default();
        while !self.stop.load(Ordering::SeqCst) {
            if !self.poll_once(&mut cursor) {
                break;
            }
        }
    }

    fn poll_once(&self, cursor: &mut HistoryCursor) -> bool {
        let result = self.client.call(&Request::History(
            crate::lean::daemon::HistoryRequest::Events {
                conversation: self.conversation.clone(),
                after: cursor.after,
                wait_ms: cursor.wait_ms,
            },
        ));
        self.publish(self.make_updates(result, cursor))
    }

    fn publish(&self, updates: Vec<Update>) -> bool {
        updates.into_iter().all(|update| {
            // A reply from the old poller can still establish how far
            // this conversation must replay when the user returns.
            (matches!(update, Update::HistoryBound { .. }) || !self.stop.load(Ordering::SeqCst))
                && self.updates.send(update).is_ok()
        })
    }

    fn make_updates(&self, result: Result<Value>, cursor: &mut HistoryCursor) -> Vec<Update> {
        match result {
            Ok(reply) => self.event_updates(reply, cursor),
            Err(error) => {
                std::thread::sleep(Duration::from_secs(1));
                vec![Update::Notice(format!("daemon is not responding: {error}"))]
            }
        }
    }

    fn event_updates(&self, reply: Value, cursor: &mut HistoryCursor) -> Vec<Update> {
        let events = reply["events"].as_array().cloned().unwrap_or_default();
        if let Some(last) = events.last() {
            cursor.after = last["seq"].as_u64().unwrap_or(cursor.after);
        }
        let has_more = reply["has_more"] == true;
        let latest_seq = reply["latest_seq"].as_u64().unwrap_or(cursor.after);
        // A page advertising more events establishes a lower bound even
        // without an exact latest sequence. An empty reply cannot erase it.
        let latest_seq = if has_more {
            latest_seq.max(cursor.after.saturating_add(1))
        } else {
            latest_seq
        };
        let bound_advanced = latest_seq > cursor.latest_seq;
        cursor.latest_seq = cursor.latest_seq.max(latest_seq);
        let history_pending = has_more || cursor.after < cursor.latest_seq;
        cursor.wait_ms = if events.is_empty() && !history_pending {
            10_000
        } else {
            0
        };
        let mut updates = Vec::with_capacity(2);
        if bound_advanced {
            updates.push(Update::HistoryBound {
                conversation: self.conversation.clone(),
                through: cursor.latest_seq,
            });
        }
        updates.push(Update::Events {
            conversation: self.conversation.clone(),
            generation: self.generation,
            events,
            history_pending,
            idle: reply["idle"] == true,
            observer: reply["observer"] == true,
        });
        updates
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lean::daemon::{SessionActionKind, SessionActionResult};
    use serde_json::json;

    #[test]
    fn replay_waits_for_unseen_completion_before_allowing_a_retry() {
        let mut app = App::test_app();
        let conversation = app.conversation.clone();
        let poller = |app: &App| Poller {
            client: app.client.clone(),
            updates: app.updates.clone(),
            conversation: app.conversation.clone(),
            generation: app.generation,
            stop: app.stop_poller.clone(),
        };
        let completion = |seq| json!({"seq": seq, "kind": "session_completed", "payload": {"summary": "Finished"}});
        let apply = |app: &mut App, replay: &Poller, reply, cursor: &mut HistoryCursor| {
            for update in replay.event_updates(reply, cursor) {
                app.apply_update(update);
            }
        };
        let confirm = |app: &mut App| {
            for code in [event::KeyCode::Char('2'), event::KeyCode::Enter] {
                assert!(app.key(event::KeyEvent::new(code, event::KeyModifiers::NONE)));
            }
        };
        let mut cursor = HistoryCursor::default();
        app.set_focus(Focus::Chat);
        let initial = poller(&app);
        apply(
            &mut app,
            &initial,
            json!({"events": [completion(4)], "has_more": false, "latest_seq": 4}),
            &mut cursor,
        );
        confirm(&mut app);
        let operation_id = app.session_action_submissions[&conversation][&4][0]
            .operation_id
            .clone();
        let refusal = SessionActionResult::Failed {
            details: "fixture daemon refused".into(),
        };
        app.apply_update(Update::SessionAction {
            conversation: conversation.clone(),
            completion: 4,
            operation_id: operation_id.clone(),
            action: SessionActionKind::CreatePr,
            result: refusal.clone(),
            delivery_uncertain: false,
        });

        app.open("other".into());
        let mut old_cursor = HistoryCursor::default();
        let late_updates = initial.event_updates(
            json!({"events": [], "has_more": true, "latest_seq": 5}),
            &mut old_cursor,
        );
        assert!(initial.stop.load(Ordering::SeqCst));
        let (sender, receiver) = crate::lean::tui::update_channel(2);
        let initial = Poller {
            updates: sender,
            ..initial
        };
        assert!(!initial.publish(late_updates));
        app.apply_update(
            receiver
                .try_recv()
                .expect("old poller lost the history bound"),
        );
        assert!(
            receiver.try_recv().is_err(),
            "old poller published a stale page"
        );
        assert_eq!(app.view.history_pending_through, 0);
        app.open(conversation.clone());
        app.set_focus(Focus::Chat);
        app.apply_update(Update::Events {
            conversation: conversation.clone(),
            generation: initial.generation,
            events: vec![completion(99)],
            history_pending: false,
            idle: true,
            observer: false,
        });
        assert_eq!(app.view.after, 0, "old generation projected a stale page");
        let mut replay = poller(&app);
        cursor = HistoryCursor::default();
        apply(
            &mut app,
            &replay,
            json!({"events": [completion(4)], "has_more": false}),
            &mut cursor,
        );
        confirm(&mut app);
        assert_eq!(
            app.session_action_submissions[&conversation][&4][0].operation_id, operation_id,
            "reopening the conversation forgot the old poller's advertisement"
        );
        app.apply_update(Update::HistoryBound {
            conversation: conversation.clone(),
            through: 6,
        });
        assert_eq!(app.view.history_pending_through, 6);
        apply(
            &mut app,
            &replay,
            json!({"events": [], "has_more": true}),
            &mut cursor,
        );
        confirm(&mut app);
        let saved = &app.session_action_submissions[&conversation][&4][0];
        assert_eq!(
            saved.operation_id, operation_id,
            "historical card dispatched a retry"
        );
        assert_eq!(saved.result, Some(refusal));

        // Empty replies cannot clear the lower bound advertised by has_more
        // or the exact sequence once it is known.
        for reply in [
            json!({"events": [], "has_more": false}),
            json!({"events": [], "has_more": false, "latest_seq": 9}),
            json!({"events": []}),
        ] {
            apply(&mut app, &replay, reply, &mut cursor);
            confirm(&mut app);
            assert_eq!(
                app.session_action_submissions[&conversation][&4][0].operation_id,
                operation_id
            );
            assert_eq!(cursor.wait_ms, 0);
        }

        // A new poller also must not reopen the card if the first replay
        // reply does not repeat the earlier advertisement.
        app.open("other".into());
        app.open(conversation.clone());
        app.set_focus(Focus::Chat);
        replay = poller(&app);
        cursor = HistoryCursor::default();
        apply(
            &mut app,
            &replay,
            json!({"events": [completion(4)], "has_more": false}),
            &mut cursor,
        );
        confirm(&mut app);
        assert_eq!(
            app.session_action_submissions[&conversation][&4][0].operation_id, operation_id,
            "reopening the conversation forgot the advertised history"
        );

        apply(
            &mut app,
            &replay,
            json!({"events": [completion(7)], "has_more": false, "latest_seq": 7}),
            &mut cursor,
        );
        confirm(&mut app);
        assert!(!app.session_action_submissions[&conversation].contains_key(&7));

        apply(
            &mut app,
            &replay,
            json!({"events": [{"seq": 9, "kind": "notice", "payload": {"text": "Caught up"}}]}),
            &mut cursor,
        );
        confirm(&mut app);
        assert_eq!(
            app.session_action_submissions[&conversation][&4][0].operation_id,
            operation_id
        );
        assert_eq!(
            app.session_action_submissions[&conversation][&7][0].action,
            SessionActionKind::CreatePr
        );
    }
}
