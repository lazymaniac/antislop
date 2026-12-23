use super::*;
use std::collections::HashMap;

pub(super) struct Poller {
    pub(super) client: Client,
    pub(super) updates: UpdateSender,
    pub(super) conversation: ConversationKey,
    pub(super) generation: u64,
    pub(super) stop: Arc<AtomicBool>,
    pub(super) history_bound: Arc<AtomicU64>,
}

#[derive(Default)]
struct HistoryCursor {
    after: u64,
    wait_ms: u64,
    queue: HashMap<String, usize>,
    doing: HashMap<String, crate::lean::native::Doing>,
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
                conversation: self.conversation.conversation.clone(),
                after: cursor.after,
                wait_ms: cursor.wait_ms,
            },
        ));
        let queue: Option<HashMap<String, usize>> = result.as_ref().ok().map(|reply| {
            serde_json::from_value(reply["execution_queue"].clone()).unwrap_or_default()
        });
        let doing: Option<HashMap<_, _>> = result
            .as_ref()
            .ok()
            .map(|reply| serde_json::from_value(reply["doing"].clone()).unwrap_or_default());
        let previous_after = cursor.after;
        let update = self.make_update(result, cursor);
        if !self.publish(update) {
            return false;
        }
        // Events may bring the task a role belongs to: resolve it again.
        if let Some(roles) = doing.filter(|roles| {
            *roles != cursor.doing || (!roles.is_empty() && cursor.after != previous_after)
        }) {
            cursor.doing = roles.clone();
            if !self.publish(Update::Doing {
                conversation: self.conversation.clone(),
                generation: self.generation,
                roles,
            }) {
                return false;
            }
        }
        if let Some(positions) = queue.filter(|positions| {
            *positions != cursor.queue || (!positions.is_empty() && cursor.after != previous_after)
        }) {
            cursor.queue = positions.clone();
            return self.publish(Update::ExecutionQueue {
                conversation: self.conversation.clone(),
                generation: self.generation,
                positions,
            });
        }
        true
    }

    fn publish(&self, update: Update) -> bool {
        !self.stop.load(Ordering::SeqCst) && self.updates.send(update).is_ok()
    }

    fn make_update(&self, result: Result<Value>, cursor: &mut HistoryCursor) -> Update {
        match result {
            Ok(reply) => self.event_update(reply, cursor),
            Err(error) => {
                std::thread::sleep(Duration::from_secs(1));
                Update::Notice(format!("daemon is not responding: {error}"))
            }
        }
    }

    fn event_update(&self, reply: Value, cursor: &mut HistoryCursor) -> Update {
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
        // Record the bound before the page can reach the UI. A reply received
        // after a switch still tells us how far that conversation must replay.
        let previous_bound = self.history_bound.fetch_max(latest_seq, Ordering::SeqCst);
        let history_pending = has_more || cursor.after < previous_bound.max(latest_seq);
        cursor.wait_ms = if events.is_empty() && !history_pending {
            1_000
        } else {
            0
        };
        Update::Events {
            conversation: self.conversation.clone(),
            generation: self.generation,
            events,
            idle: reply["idle"] == true,
            observer: reply["observer"] == true,
        }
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
        let conversation_key = app.active_conversation_key();
        let poller = |app: &mut App| Poller {
            client: app.client.clone(),
            updates: app.updates.clone(),
            conversation: app.active_conversation_key(),
            generation: app.generation,
            stop: app.stop_poller.clone(),
            history_bound: app
                .history_bounds
                .entry(app.active_conversation_key())
                .or_default()
                .clone(),
        };
        let completion = |seq| json!({"seq": seq, "kind": "session_completed", "payload": {"summary": "Finished"}});
        let apply = |app: &mut App, replay: &Poller, reply, cursor: &mut HistoryCursor| {
            app.apply_update(replay.event_update(reply, cursor));
        };
        let confirm = |app: &mut App| {
            for code in [event::KeyCode::Char('2'), event::KeyCode::Enter] {
                assert!(app.key(event::KeyEvent::new(code, event::KeyModifiers::NONE)));
            }
        };
        let mut cursor = HistoryCursor::default();
        app.set_focus(Focus::Chat);
        let initial = poller(&mut app);
        apply(
            &mut app,
            &initial,
            json!({"events": [completion(4)], "has_more": false, "latest_seq": 4}),
            &mut cursor,
        );
        confirm(&mut app);
        let operation_id = app.session_action_submissions[&conversation_key][&4][0]
            .operation_id
            .clone();
        let refusal = SessionActionResult::Failed {
            details: "fixture daemon refused".into(),
        };
        app.apply_update(Update::SessionAction {
            conversation: conversation_key.clone(),
            completion: 4,
            operation_id: operation_id.clone(),
            action: SessionActionKind::CreatePr,
            result: refusal.clone(),
            delivery_uncertain: false,
        });

        app.open("other".into());
        let mut old_cursor = HistoryCursor::default();
        let late_update = initial.event_update(
            json!({"events": [], "has_more": true, "latest_seq": 5}),
            &mut old_cursor,
        );
        assert!(initial.stop.load(Ordering::SeqCst));
        let (sender, receiver) = crate::lean::tui::update_channel(2);
        let initial = Poller {
            updates: sender,
            ..initial
        };
        assert!(!initial.publish(late_update));
        assert!(
            receiver.try_recv().is_err(),
            "old poller published a stale page"
        );
        assert!(!app.history_replay_pending());
        app.open(conversation.clone());
        app.set_focus(Focus::Chat);
        app.apply_update(Update::Events {
            conversation: conversation_key.clone(),
            generation: initial.generation,
            events: vec![completion(99)],
            idle: true,
            observer: false,
        });
        assert_eq!(app.view.after, 0, "old generation projected a stale page");
        let mut replay = poller(&mut app);
        cursor = HistoryCursor::default();
        apply(
            &mut app,
            &replay,
            json!({"events": [completion(4)], "has_more": false}),
            &mut cursor,
        );
        confirm(&mut app);
        assert_eq!(
            app.session_action_submissions[&conversation_key][&4][0].operation_id, operation_id,
            "reopening the conversation forgot the old poller's advertisement"
        );
        let unapplied_page = replay.event_update(
            json!({"events": [], "has_more": false, "latest_seq": 6}),
            &mut cursor,
        );
        assert_eq!(
            app.history_bounds[&conversation_key].load(Ordering::SeqCst),
            6
        );
        confirm(&mut app);
        assert_eq!(
            app.session_action_submissions[&conversation_key][&4][0].operation_id, operation_id,
            "history advertised by the poller must guard confirmation before the page is applied"
        );
        app.apply_update(unapplied_page);
        apply(
            &mut app,
            &replay,
            json!({"events": [], "has_more": true}),
            &mut cursor,
        );
        confirm(&mut app);
        let saved = &app.session_action_submissions[&conversation_key][&4][0];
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
                app.session_action_submissions[&conversation_key][&4][0].operation_id,
                operation_id
            );
            assert_eq!(cursor.wait_ms, 0);
        }

        // A new poller also must not reopen the card if the first replay
        // reply does not repeat the earlier advertisement.
        app.open("other".into());
        app.open(conversation.clone());
        app.set_focus(Focus::Chat);
        replay = poller(&mut app);
        cursor = HistoryCursor::default();
        apply(
            &mut app,
            &replay,
            json!({"events": [completion(4)], "has_more": false}),
            &mut cursor,
        );
        confirm(&mut app);
        assert_eq!(
            app.session_action_submissions[&conversation_key][&4][0].operation_id, operation_id,
            "reopening the conversation forgot the advertised history"
        );

        apply(
            &mut app,
            &replay,
            json!({"events": [completion(7)], "has_more": false, "latest_seq": 7}),
            &mut cursor,
        );
        confirm(&mut app);
        assert!(!app.session_action_submissions[&conversation_key].contains_key(&7));

        apply(
            &mut app,
            &replay,
            json!({"events": [{"seq": 9, "kind": "notice", "payload": {"text": "Caught up"}}]}),
            &mut cursor,
        );
        confirm(&mut app);
        assert_eq!(
            app.session_action_submissions[&conversation_key][&4][0].operation_id,
            operation_id
        );
        assert_eq!(
            app.session_action_submissions[&conversation_key][&7][0].action,
            SessionActionKind::CreatePr
        );
    }
}
