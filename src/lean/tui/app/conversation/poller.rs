use super::*;

pub(super) struct Poller {
    pub(super) client: Client,
    pub(super) updates: UpdateSender,
    pub(super) conversation: String,
    pub(super) generation: u64,
    pub(super) stop: Arc<AtomicBool>,
}

impl Poller {
    pub(super) fn spawn(self) {
        std::thread::spawn(move || self.run());
    }

    fn run(self) {
        let mut after = 0;
        let mut wait_ms = 0;
        while !self.stop.load(Ordering::SeqCst) {
            if !self.poll_once(&mut after, &mut wait_ms) {
                break;
            }
        }
    }

    fn poll_once(&self, after: &mut u64, wait_ms: &mut u64) -> bool {
        let result = self.client.call(&Request::History(
            crate::lean::daemon::HistoryRequest::Events {
                conversation: self.conversation.clone(),
                after: *after,
                wait_ms: *wait_ms,
            },
        ));
        let update = self.make_update(result, after, wait_ms);
        !self.stop.load(Ordering::SeqCst) && self.updates.send(update).is_ok()
    }

    fn make_update(&self, result: Result<Value>, after: &mut u64, wait_ms: &mut u64) -> Update {
        match result {
            Ok(reply) => self.event_update(reply, after, wait_ms),
            Err(error) => {
                std::thread::sleep(Duration::from_secs(1));
                Update::Notice(format!("daemon is not responding: {error}"))
            }
        }
    }

    fn event_update(&self, reply: Value, after: &mut u64, wait_ms: &mut u64) -> Update {
        let events = reply["events"].as_array().cloned().unwrap_or_default();
        if let Some(last) = events.last() {
            *after = last["seq"].as_u64().unwrap_or(*after);
        }
        let history_pending = reply["has_more"] == true
            || reply["latest_seq"].as_u64().is_some_and(|seq| seq > *after);
        *wait_ms = if events.is_empty() && !history_pending {
            10_000
        } else {
            0
        };
        Update::Events {
            conversation: self.conversation.clone(),
            generation: self.generation,
            events,
            history_pending,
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
        let poller = |app: &App| Poller {
            client: app.client.clone(),
            updates: app.updates.clone(),
            conversation: app.conversation.clone(),
            generation: app.generation,
            stop: app.stop_poller.clone(),
        };
        let completion = |seq| json!({"seq": seq, "kind": "session_completed", "payload": {"summary": "Finished"}});
        let confirm = |app: &mut App| {
            for code in [event::KeyCode::Char('2'), event::KeyCode::Enter] {
                assert!(app.key(event::KeyEvent::new(code, event::KeyModifiers::NONE)));
            }
        };
        let (mut after, mut wait_ms) = (0, 0);
        app.set_focus(Focus::Chat);
        app.apply_update(poller(&app).event_update(
            json!({"events": [completion(4)], "has_more": false, "latest_seq": 4}),
            &mut after,
            &mut wait_ms,
        ));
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
        app.open(conversation.clone());
        app.set_focus(Focus::Chat);
        let replay = poller(&app);
        after = 0;
        app.apply_update(replay.event_update(
            json!({"events": [completion(4)], "has_more": true, "latest_seq": 7}),
            &mut after,
            &mut wait_ms,
        ));
        confirm(&mut app);
        let saved = &app.session_action_submissions[&conversation][&4][0];
        assert_eq!(
            saved.operation_id, operation_id,
            "historical card dispatched a retry"
        );
        assert_eq!(saved.result, Some(refusal));

        // The reply can be empty if new history was written after the page read.
        app.apply_update(replay.event_update(
            json!({"events": [], "has_more": false, "latest_seq": 7}),
            &mut after,
            &mut wait_ms,
        ));
        confirm(&mut app);
        assert_eq!(
            app.session_action_submissions[&conversation][&4][0].operation_id,
            operation_id
        );
        assert_eq!(wait_ms, 0);

        app.apply_update(replay.event_update(
            json!({"events": [completion(7)], "has_more": false, "latest_seq": 7}),
            &mut after,
            &mut wait_ms,
        ));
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
