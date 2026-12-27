//! The review screen in the app: opening it, handing it input and replies, and
//! asking the daemon what it needs.

use super::super::input_owner::Mode;
use super::super::keymap;
use super::super::review::{Act, Reply, ReviewScreen, Started, daemon};
use super::super::*;
use crossterm::event::{KeyEvent, MouseEvent};
use std::path::Path;
use std::time::Instant;

impl App {
    /// Opens the session's review screen as it was left.
    pub(in crate::lean::tui) fn open_code_review(&mut self) {
        if let Some(editor) = self.editor.take() {
            self.save_comment_editor(editor);
        }
        // Both take keys before the review screen does.
        self.plan_history = None;
        if let Some(editor) = self.config_editor.as_mut() {
            editor.visible = false;
        }
        self.review.get_or_insert_default().visible = true;
        self.read_code_review();
    }

    /// What accepting the first-open offer opens.
    pub(in crate::lean::tui) fn accept_offered_scope(&mut self) {
        self.open_code_review();
        let screen = self.review.get_or_insert_default();
        let act = screen.check_entire_project(Instant::now());
        self.perform_review(act);
    }

    pub(in crate::lean::tui) fn review_visible(&self) -> bool {
        ReviewScreen::on_display(self.review.as_ref())
    }

    pub(in crate::lean::tui) fn review_key(&mut self, key: KeyEvent) -> bool {
        if let Some(command) = self.command_over_review(key) {
            return self.run_global(command);
        }
        if let Some(review) = self.review.as_mut() {
            let act = review.key(key, Instant::now(), self.view.paused);
            self.perform_review(act);
        }
        true
    }

    /// The global key the review screen passes on; it is text while a field of
    /// the screen is focused.
    pub(in crate::lean::tui) fn command_over_review(&self, key: KeyEvent) -> Option<Command> {
        let command = keymap::global(key)?.command;
        let passed = matches!(
            command,
            Command::Palette | Command::Help | Command::SwitchConversation | Command::Copy
        );
        (passed && self.mode() == Mode::Navigation).then_some(command)
    }

    pub(in crate::lean::tui) fn review_paste(&mut self, text: &str) -> bool {
        if let Some(review) = self.review.as_mut() {
            review.paste(text);
        }
        true
    }

    /// The pointer on the review screen; nothing below it is reached.
    pub(in crate::lean::tui) fn review_mouse(&mut self, mouse: MouseEvent) {
        let Some(review) = self.review.as_mut() else {
            return;
        };
        let mut act = Act::None;
        match mouse.kind {
            MouseEventKind::ScrollUp => review.scroll_by(false),
            MouseEventKind::ScrollDown => review.scroll_by(true),
            MouseEventKind::Down(MouseButton::Left) => {
                if let Some(hit) = review.hit(mouse.column, mouse.row) {
                    act = review.click(hit);
                }
            }
            _ => {}
        }
        self.perform_review(act);
    }

    fn perform_review(&mut self, act: Act) {
        match act {
            Act::None => {}
            Act::Read => self.read_code_review(),
            Act::Check { request, scope } => self.ask_review(move |client, conversation| {
                let result = daemon::check(client, conversation, scope);
                Reply::Checked { request, result }
            }),
            Act::Start { scope, commit } => self.ask_review(move |client, conversation| {
                Reply::Started(daemon::start(client, conversation, scope, commit))
            }),
        }
    }

    /// Runs a request off the draw loop and sends its reply to this session.
    fn ask_review(&self, ask: impl FnOnce(&Client, &str) -> Reply + Send + 'static) {
        let client = self.client.clone();
        let conversation = self.active_conversation_key();
        let updates = self.updates.clone();
        std::thread::spawn(move || {
            let reply = ask(&client, &conversation.conversation);
            let _ = updates.send(Update::Review {
                conversation,
                reply,
            });
        });
    }

    fn read_code_review(&mut self) {
        let Some(review) = self.review.as_mut() else {
            return;
        };
        let request = review.next_read();
        self.ask_review(move |client, conversation| {
            let result = daemon::read(client, conversation);
            Reply::Read { request, result }
        });
    }

    /// Reads the review again when the daemon says that it changed.
    pub(in crate::lean::tui) fn follow_code_review(&mut self, events: &[Value]) {
        let changed = |event: &Value| event["kind"] == "code_review_progress";
        if events.iter().any(changed) {
            self.read_code_review();
        }
    }

    pub(in crate::lean::tui) fn apply_review(&mut self, origin: ConversationKey, reply: Reply) {
        if let Reply::Started(Ok(started)) = reply {
            return self.review_started(origin, started);
        }
        let Some(review) = self.review_of(&origin) else {
            return;
        };
        let act = review.apply(reply);
        if origin == self.active_conversation_key() {
            self.perform_review(act);
        } else if let Some(review) = self.review_of(&origin) {
            review.abandon_check();
        }
    }

    fn review_of(&mut self, conversation: &ConversationKey) -> Option<&mut ReviewScreen> {
        if *conversation == self.active_conversation_key() {
            self.review.as_mut()
        } else {
            let state = self.conversation_states.get_mut(conversation)?;
            state.review.as_mut()
        }
    }

    /// A review that started in another session takes the user there, unless
    /// they have left the screen since.
    fn review_started(&mut self, origin: ConversationKey, started: Started) {
        let Some(project) = started.moved_to.clone() else {
            return self.show_started_here(origin, started);
        };
        let waiting = origin == self.active_conversation_key() && self.review_visible();
        let left = self.review_of(&origin).map(ReviewScreen::leave_behind);
        self.drop_covered_review(&origin);
        let new = ConversationKey::new(&origin.daemon, &started.conversation);
        self.add_to_project_list(&project, new);
        if waiting {
            self.show_started_review(&project, started, left.unwrap_or_default());
        } else {
            self.notice = Some(left_notice(&started).into());
        }
    }

    fn show_started_here(&mut self, origin: ConversationKey, started: Started) {
        let unread = started.unread();
        if let Some(screen) = self.review_of(&origin) {
            screen.started(started.review);
        }
        // Another session may belong to another daemon, so its screen keeps
        // the reason instead of reading again.
        if unread && origin == self.active_conversation_key() {
            self.read_code_review();
        }
    }

    fn show_started_review(&mut self, project: &Path, started: Started, next: ReviewScreen) {
        let failed = started.unsettled().cloned();
        let unread = started.unread();
        self.open_created(project, started.conversation);
        let screen = self.review.insert(next);
        screen.visible = true;
        let act = match failed {
            Some(failure) => screen.take_over(failure, started.review),
            None => {
                screen.started(started.review);
                screen.hint = Some("Started in a new session.".into());
                if unread { Act::Read } else { Act::None }
            }
        };
        self.perform_review(act);
    }
}

/// What became of a review started for a screen the user has left.
fn left_notice(started: &Started) -> &'static str {
    match started.unsettled() {
        Some(failure) if failure.uncertain => {
            "✗ reply lost; a code review may run in a new session"
        }
        Some(_) => "✗ no code review started; check the scope in the new session",
        None => "✓ the code review started in a new session",
    }
}
