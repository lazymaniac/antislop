//! The review screen in the app: opening it, handing it input and replies, and
//! asking the daemon what it needs.

use super::super::input_owner::Mode;
use super::super::keymap;
use super::super::review::{Act, Held, Reply, ReviewScreen, Started, daemon};
use super::super::*;
use crate::lean::code_review::Choices;
use crossterm::event::{KeyEvent, MouseEvent};
use ratatui::layout::Position;
use std::path::Path;
use std::thread;
use std::time::Instant;

mod agent;
mod fix;
mod requested;

const IN_NEW_SESSION: &str = "Started in a new session.";
const STARTED_ELSEWHERE: &str = "✓ the code review started in a new session";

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
        let screen = self.review.get_or_insert_default();
        screen.visible = true;
        screen.form.suggest.forget_all();
        screen.reopen_fix();
        self.read_code_review();
    }

    /// Whether `key` asks for the screen: where its letter is a command, also
    /// over a plan or a question.
    pub(in crate::lean::tui) fn opens_code_review(&self, key: &KeyEvent) -> bool {
        keymap::names(Command::CodeReview, key)
            && self.mode() == Mode::Navigation
            && self.attention_reachable()
    }

    /// What was answered while another session was shown asked no further, so
    /// a held review is read again.
    pub(in crate::lean::tui) fn refresh_code_review(&mut self) {
        let holds = |review: &ReviewScreen| matches!(review.held, Held::Review(_));
        if self.review.as_ref().is_some_and(holds) {
            self.read_code_review();
        }
    }

    /// What accepting the first-open offer opens.
    pub(in crate::lean::tui) fn accept_offered_scope(&mut self) {
        self.open_code_review();
        let screen = self.review.get_or_insert_default();
        let act = screen.check_entire_project(Instant::now());
        self.perform_review(act);
    }

    /// The review screen for `/security-review`, which `/review` made needless.
    pub(in crate::lean::tui) fn open_security_review(&mut self) {
        self.open_code_review();
        let paused = self.view.paused;
        let screen = self.review.get_or_insert_default();
        let act = screen.look_for_security(Instant::now(), paused);
        self.perform_review(act);
    }

    pub(in crate::lean::tui) fn review_visible(&self) -> bool {
        ReviewScreen::on_display(self.review.as_ref())
    }

    pub(in crate::lean::tui) fn review_key(&mut self, key: KeyEvent) -> bool {
        match self.command_over_review(key) {
            Some(Command::Copy) => self.copy_on_review(),
            Some(command) => return self.run_global(command),
            None if keymap::copy_chord(key) => self.copy_on_review(),
            None => {
                let paused = self.view.paused;
                if let Some(review) = self.review_for_input() {
                    let act = review.key(key, Instant::now(), paused);
                    self.perform_review(act);
                    self.follow_review();
                }
            }
        }
        true
    }

    /// The screen about to take input, told who controls the session now.
    fn review_for_input(&mut self) -> Option<&mut ReviewScreen> {
        let review = self.review.as_mut()?;
        review.observer = self.observer;
        Some(review)
    }

    /// The text selected with the pointer, else the finding under the cursor.
    fn copy_on_review(&mut self) {
        let selected = self.text_selection.text();
        let review = self.review.as_ref().filter(|review| review.on_findings());
        let text = selected.or_else(|| review.and_then(|review| review.findings.copy_text()));
        if text.is_none() {
            self.notice = Some("✗ nothing is selected to copy".into());
        }
        self.pending_clipboard = text;
    }

    /// Asks for the texts of the finding the screen shows. A frame may show one
    /// that no input asked for, as after a resize.
    pub(in crate::lean::tui) fn follow_review(&mut self) {
        if let Some(review) = self.review.as_mut().filter(|review| review.visible) {
            let act = review.follow();
            self.perform_review(act);
        }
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
            self.follow_review();
        }
        true
    }

    /// The pointer on the review screen; nothing below it is reached.
    pub(in crate::lean::tui) fn review_mouse(&mut self, mouse: MouseEvent, highlight_only: bool) {
        self.text_selection.mouse(mouse);
        let at = Position::new(mouse.column, mouse.row);
        if mouse.kind == MouseEventKind::Down(MouseButton::Left) {
            let mut hints = self.chrome_keys.iter();
            if let Some(&(_, code, modifiers)) = hints.find(|(area, ..)| area.contains(at)) {
                self.press_hint(code, modifiers, highlight_only);
                return;
            }
        }
        let Some(review) = self.review_for_input() else {
            return;
        };
        let mut act = Act::None;
        match mouse.kind {
            MouseEventKind::ScrollUp => review.scroll_by(false),
            MouseEventKind::ScrollDown => review.scroll_by(true),
            MouseEventKind::Down(MouseButton::Left) => act = review.press(at),
            MouseEventKind::Up(MouseButton::Left) => act = review.release(at),
            _ => {}
        }
        self.perform_review(act);
        self.follow_review();
    }

    fn perform_review(&mut self, act: Act) {
        match act {
            Act::None => {}
            Act::Read => self.read_code_review(),
            Act::Check { .. } | Act::Start { .. } => self.send_form(act),
            Act::Choose(choices) => self.send_choices(choices),
            Act::Suggest(_) | Act::Load { .. } | Act::Open { .. } => self.read_review_part(act),
            Act::Skipped | Act::Files(_) | Act::FileChecks { .. } => self.read_review_part(act),
            Act::Mark {
                request,
                ids,
                marked,
            } => self.send_marks(request, ids, marked),
            Act::Stop => self.ask_review(stop),
            Act::Continue => self.ask_review(resume),
            Act::PreviewFix { .. } | Act::Fix { .. } => self.send_fix_request(act),
            Act::ChooseFixAgents => self.open_fix_agents(),
            Act::OpenFix(session) => self.open_fix_session(session),
        }
    }

    /// Checks the scope on the form, or starts a review of it.
    fn send_form(&mut self, act: Act) {
        match act {
            Act::Check {
                request,
                scope,
                topic,
            } => self.ask_review(move |client, conversation| {
                let result = daemon::check(client, conversation, scope, topic);
                Reply::Checked { request, result }
            }),
            Act::Start {
                scope,
                commit,
                choices,
            } => {
                let wanted = daemon::Start {
                    scope,
                    commit,
                    choices,
                };
                self.ask_review(move |client, conversation| {
                    Reply::Started(daemon::start(client, conversation, wanted))
                });
            }
            _ => {}
        }
    }

    /// Reads what the review's reply does not carry.
    fn read_review_part(&mut self, act: Act) {
        match act {
            Act::Suggest(offered) => self.ask_review(move |client, conversation| {
                let result = daemon::suggest(client, conversation, offered);
                Reply::Suggested { offered, result }
            }),
            Act::Load { after } => self.ask_review(move |client, conversation| {
                Reply::Findings(daemon::findings(client, conversation, after))
            }),
            Act::Open { id } => self.ask_review(move |client, conversation| {
                let result = daemon::finding(client, conversation, &id);
                Reply::Finding { id, result }
            }),
            Act::Skipped => self.ask_review(skipped),
            Act::Files(asked) => self.ask_review(move |client, conversation| {
                Reply::Files(daemon::files(client, conversation, &asked))
            }),
            Act::FileChecks { path, asked } => self.ask_review(move |client, conversation| {
                let result = daemon::file_checks(client, conversation, path.clone(), &asked);
                Reply::FileChecks { path, result }
            }),
            _ => {}
        }
    }

    /// Marks leave one after another, so that the last wish is the one that
    /// holds and its reply is the last one.
    fn send_marks(&mut self, request: u64, ids: Vec<String>, marked: bool) {
        let send = self.review_request(move |client, conversation| {
            let result = daemon::mark(client, conversation, ids, marked);
            Reply::Marked { request, result }
        });
        self.mark_sender.run(send);
    }

    /// Like marks, so that the last choice is the one that holds.
    fn send_choices(&mut self, choices: Choices) {
        let send = self.review_request(move |client, conversation| {
            Reply::Chosen(daemon::choose(client, conversation, choices))
        });
        self.mark_sender.run(send);
    }

    /// Runs a request off the draw loop and sends its reply to this session.
    fn ask_review(&self, ask: impl FnOnce(&Client, &str) -> Reply + Send + 'static) {
        thread::spawn(self.review_request(ask));
    }

    /// A request of this session, ready to run on another thread.
    fn review_request(
        &self,
        ask: impl FnOnce(&Client, &str) -> Reply + Send + 'static,
    ) -> impl FnOnce() + Send + 'static {
        let client = self.client.clone();
        let conversation = self.active_conversation_key();
        let updates = self.updates.clone();
        move || {
            let reply = ask(&client, &conversation.conversation);
            let _ = updates.send(Update::Review {
                conversation,
                reply,
            });
        }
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
            self.follow_review();
        } else if let Some(review) = self.review_of(&origin) {
            review.abandon(&act);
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
        if let Some(screen) = self.review_of(&origin) {
            screen.started(started.review);
        }
        // Another session may belong to another daemon, so its screen keeps
        // the reason instead of reading again.
        if origin == self.active_conversation_key() {
            self.read_code_review();
        }
    }

    fn show_started_review(&mut self, project: &Path, started: Started, next: ReviewScreen) {
        let failed = started.unsettled().cloned();
        self.open_created(project, started.conversation);
        let screen = self.review.insert(next);
        screen.visible = true;
        let act = match failed {
            Some(failure) => screen.take_over(failure, started.review),
            None => {
                screen.started(started.review);
                screen.hint = Some(IN_NEW_SESSION.into());
                Act::Read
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
        None => STARTED_ELSEWHERE,
    }
}

fn skipped(client: &Client, conversation: &str) -> Reply {
    Reply::Skipped(daemon::skipped(client, conversation))
}

fn stop(client: &Client, conversation: &str) -> Reply {
    Reply::Controlled(daemon::stop(client, conversation))
}

fn resume(client: &Client, conversation: &str) -> Reply {
    Reply::Controlled(daemon::resume(client, conversation))
}
