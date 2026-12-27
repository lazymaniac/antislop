//! Whether the user is here. Somebody who comes back is told what they
//! missed, and the terminal calls whoever is away when something waits.

use super::super::attention::{AttentionKey, AttentionRecord};
use super::super::history::{self, Seen};
use super::super::*;
use crate::lean::AttentionKind;
use std::collections::HashMap;

/// Whoever touched neither a key nor the mouse for so long was away.
const AWAY_MS: i64 = 15 * 60_000;
/// So long the report stays once they are back and it is on screen.
const STAYS_MS: i64 = 30_000;
/// A report nobody could see in this time is old news.
const EXPIRES_MS: i64 = 10 * 60_000;
/// How often the place in a session is written down at most.
const SAVE_MS: i64 = 30_000;
/// So long something waits before anybody is called: most of it is settled
/// without the user.
const SETTLES_MS: i64 = 20_000;
/// Without a key for so long nobody looks at the screen in front.
const IDLE_MS: i64 = 2 * 60_000;

/// What the user missed in one session.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Report {
    session: ConversationKey,
    /// Where they left it.
    since: Seen,
    back_at: Option<i64>,
    shown_at: Option<i64>,
}

impl Report {
    fn is_over(&self, now: i64) -> bool {
        self.back_at.is_some_and(|back| match self.shown_at {
            Some(shown) => now - shown.max(back) >= STAYS_MS,
            None => now - back >= EXPIRES_MS,
        })
    }
}

struct Waiting {
    since: i64,
    /// The user was here meanwhile, or was called already.
    known: bool,
}

pub(in crate::lean::tui) struct Presence {
    last_input: i64,
    /// Whether the terminal said that another window is in front.
    behind: bool,
    /// Where the user was last in each session.
    seen: HashMap<ConversationKey, Seen>,
    saved_at: i64,
    report: Option<Report>,
    /// The report before, to be told once more.
    told: Option<Report>,
    /// Where the report was drawn, for the pointer.
    pub(in crate::lean::tui) area: Rect,
    notifications: bool,
    waiting: HashMap<AttentionKey, Waiting>,
}

impl Default for Presence {
    fn default() -> Self {
        Self {
            last_input: crate::lean::store::now_ms(),
            behind: false,
            seen: HashMap::new(),
            saved_at: 0,
            report: None,
            told: None,
            area: Rect::default(),
            notifications: true,
            waiting: HashMap::new(),
        }
    }
}

/// What the terminal says about `due`, which waits for the user.
fn call(due: &[&AttentionRecord]) -> Option<String> {
    let [record] = due else {
        return (!due.is_empty()).then(|| format!("antislop: {} things wait for you", due.len()));
    };
    let what = match record.item.kind {
        AttentionKind::Approval => "asks for your approval",
        AttentionKind::UserDecision
        | AttentionKind::InterviewQuestion
        | AttentionKind::ScopeConfirmation
        | AttentionKind::AgentQuestion => "has a question for you",
        AttentionKind::SessionCompletion => "is done",
        AttentionKind::TaskStop | AttentionKind::SessionStop => "stopped and needs you",
    };
    let project = workspace::name_of(&record.owner);
    let about = view::clean_line(&record.item.title);
    let call = format!("antislop: {project} {what}: {about}");
    Some(view::truncate(&call, 160))
}

impl App {
    /// The user pressed a key or used the mouse.
    pub(in crate::lean::tui) fn user_acts(&mut self, now: i64) {
        // What they missed counts from where they were, not from this key on.
        self.settle_report(now);
        if let Some(report) = &mut self.presence.report {
            report.back_at.get_or_insert(now);
        }
        self.presence.last_input = now;
        self.presence.behind = false;
        for waiting in self.presence.waiting.values_mut() {
            waiting.known |= now - waiting.since >= SETTLES_MS;
        }
        if self.view.after == 0 || self.history_replay_pending() {
            return;
        }
        let seen = Seen {
            seq: self.view.after,
            at_ms: now,
        };
        self.presence
            .seen
            .insert(self.active_conversation_key(), seen);
        if now - self.presence.saved_at >= SAVE_MS {
            self.presence.saved_at = now;
            self.save_place();
        }
    }

    /// Whoever brings the window to the front looks at it.
    pub(in crate::lean::tui) fn window_in_front(&mut self, in_front: bool, now: i64) {
        self.presence.behind = !in_front;
        if in_front {
            self.presence.last_input = now;
        }
    }

    /// Writes down where the user is in the open session. It only decides
    /// what they are told later, so an error is not worth a word.
    pub(in crate::lean::tui) fn save_place(&self) {
        let seen = self.presence.seen.get(&self.active_conversation_key());
        if let (Some(path), Some(seen)) = (&self.history_path, seen) {
            let _ = history::save_seen(path, &self.conversation, *seen);
        }
    }

    /// Reads where the user left the sessions of the daemon at `state`.
    pub(in crate::lean::tui) fn load_places(&mut self, state: &std::path::Path) {
        let Some(path) = &self.history_path else {
            return;
        };
        for (conversation, seen) in history::load_seen(path).unwrap_or_default() {
            let session = ConversationKey::new(state, conversation);
            self.presence.seen.entry(session).or_insert(seen);
        }
    }

    pub(in crate::lean::tui) fn forget_place(&mut self, session: &ConversationKey) {
        self.presence.seen.remove(session);
        if let Some(path) = &self.history_path {
            let _ = history::forget_seen(path, &session.conversation);
        }
    }

    /// Begins the report of an absence, or ends one that was read.
    fn settle_report(&mut self, now: i64) {
        let session = self.active_conversation_key();
        let old = |report: &mut Report| report.session != session || report.is_over(now);
        if let Some(report) = self.presence.report.take_if(old) {
            self.presence.told = Some(report);
        }
        if self.presence.report.is_some() || self.view.after == 0 || self.history_replay_pending() {
            return;
        }
        let Some(since) = self.presence.seen.get(&session).copied() else {
            return;
        };
        if now - since.at_ms >= AWAY_MS && !self.view.news_since(since.seq).is_empty() {
            self.presence.report = Some(Report {
                session,
                since,
                back_at: None,
                shown_at: None,
            });
        }
    }

    /// The report to be drawn now: since which event, and how long the user
    /// was away.
    pub(in crate::lean::tui) fn absence(&mut self, now: i64) -> Option<(u64, u64)> {
        self.settle_report(now);
        let report = self.presence.report.as_mut()?;
        report.shown_at.get_or_insert(now);
        let away = report.back_at.unwrap_or(now) - report.since.at_ms;
        Some((report.since.seq, away.max(0) as u64))
    }

    /// Tells the last report once more.
    pub(in crate::lean::tui) fn repeat_report(&mut self) {
        let session = self.active_conversation_key();
        let last = self.presence.report.take().or(self.presence.told.take());
        let Some(last) = last.filter(|report| report.session == session) else {
            self.notice = Some("Nothing happened here while you were away.".into());
            return;
        };
        let now = crate::lean::store::now_ms();
        self.presence.report = Some(Report {
            back_at: last.back_at.or(Some(now)),
            shown_at: Some(now),
            ..last
        });
    }

    pub(in crate::lean::tui) fn close_report(&mut self) {
        self.presence.told = self.presence.report.take().or(self.presence.told.take());
        self.presence.area = Rect::default();
    }

    pub(in crate::lean::tui) fn notifications(&self) -> bool {
        self.presence.notifications
    }

    pub(in crate::lean::tui) fn set_notifications(&mut self, on: bool) {
        self.presence.notifications = on;
    }

    /// What to call the user for, once, if they are not here.
    pub(in crate::lean::tui) fn call_user(&mut self, now: i64) -> Option<String> {
        if self.attention.count() == 0 {
            self.presence.waiting.clear();
            return None;
        }
        let records = self.attention.records();
        let presence = &mut self.presence;
        presence
            .waiting
            .retain(|key, _| records.iter().any(|record| record.key == *key));
        let here = !presence.behind && now - presence.last_input < IDLE_MS;
        let mut due = Vec::new();
        for record in records.iter().filter(|record| !record.stale) {
            let waiting = presence
                .waiting
                .entry(record.key.clone())
                .or_insert(Waiting {
                    since: now,
                    known: false,
                });
            if !here && !waiting.known && now - waiting.since >= SETTLES_MS {
                waiting.known = true;
                due.push(record);
            }
        }
        call(&due).filter(|_| presence.notifications)
    }
}

#[cfg(test)]
#[path = "presence/tests.rs"]
mod tests;
