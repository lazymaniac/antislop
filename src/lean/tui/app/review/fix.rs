//! What the Fix tab asks of the app: its requests, the session of a fix and
//! which sessions wait for the user.

use super::super::super::review::{Act, FixReply, Reply, daemon};
use super::super::super::*;
use crate::lean::AttentionKind;
use std::collections::BTreeSet;

impl App {
    pub(super) fn send_fix_request(&mut self, act: Act) {
        match act {
            Act::PreviewFix { request } => self.ask_review(move |client, conversation| {
                let result = daemon::preview_fix(client, conversation);
                Reply::Fix(FixReply::Checked { request, result })
            }),
            Act::Fix { token, agents } => self.ask_review(move |client, conversation| {
                let result = daemon::start_fix(client, conversation, token, agents);
                Reply::Fix(FixReply::Started(result))
            }),
            Act::Rounds(rounds) => self.ask_review(move |client, conversation| {
                let result = daemon::set_rounds(client, conversation, rounds);
                Reply::Fix(FixReply::Rounds(result))
            }),
            _ => {}
        }
    }

    /// Hides the review screen and shows the session of a fix, with the plan if
    /// that waits for the user. The session is the one of the review, or for a
    /// fix of an earlier version one of the same project.
    pub(super) fn open_fix_session(&mut self, session: String) {
        if let Some(screen) = self.review.as_mut() {
            screen.visible = false;
        }
        if session == self.active_conversation_key().conversation {
            if self.view.plan_proposed() {
                self.run_workflow(Command::Plan);
            }
            return;
        }
        match self.conversation_owner(&self.active_conversation_key()) {
            Some(project) => self.open_created(&project, session),
            None => self.open(session),
        }
    }

    /// Tells the screen which fix sessions wait for the user.
    pub(in crate::lean::tui) fn note_waiting_fixes(&mut self) {
        let waiting = self.sessions_waiting();
        let session = self.active_conversation_key().conversation;
        if let Some(screen) = self.review.as_mut() {
            screen.fix.waiting = waiting;
            screen.fix.session = session;
        }
    }

    /// The sessions of the active daemon that wait for the user, with a
    /// proposed plan or an open prompt.
    fn sessions_waiting(&self) -> BTreeSet<String> {
        let daemon = self.active_conversation_key().daemon;
        let listed = self.projects.iter();
        let listed = listed.filter(|project| project.daemon_key() == daemon);
        let listed = listed.flat_map(|project| &project.conversations);
        let proposed = listed.filter(|session| {
            matches!(session["status"].as_str(), Some("proposed" | "needs_user"))
        });
        let mut waiting: BTreeSet<String> = proposed
            .filter_map(|session| session["id"].as_str().map(str::to_owned))
            .collect();
        let asked = self.attention_queue().records().into_iter();
        let asked = asked.filter(|record| {
            record.key.conversation.daemon == daemon
                && record.item.kind != AttentionKind::SessionCompletion
        });
        waiting.extend(asked.map(|record| record.key.conversation.conversation));
        // The list calls this session working while its review runs.
        if self.view.plan_proposed() {
            waiting.insert(self.active_conversation_key().conversation);
        }
        waiting
    }
}
