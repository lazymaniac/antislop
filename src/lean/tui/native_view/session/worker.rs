use super::*;
use crate::lean::tui::ConversationKey;

const DISCONNECTED: &str = "native terminal disconnected; retry attachment";
const UNKNOWN_HANDLE: &str = "unknown or detached terminal handle";
const SEQUENCE_GAP: &str = "terminal input sequence has a gap";
const SESSION_ENDED: &str = "native session ended";
const DAEMON_DISCONNECTED: &str = "daemon disconnected";

pub(super) struct WorkerStart {
    pub client: Client,
    pub conversation: String,
    pub role: String,
    pub dimensions: (u16, u16),
    pub updates: UpdateSender,
    pub output: Arc<std::sync::Mutex<Snapshot>>,
    pub stopped: Arc<AtomicBool>,
    pub received: mpsc::Receiver<Command>,
}

pub(super) struct Worker {
    client: Client,
    conversation: String,
    role: String,
    dimensions: (u16, u16),
    updates: UpdateSender,
    output: Arc<std::sync::Mutex<Snapshot>>,
    stopped: Arc<AtomicBool>,
    received: mpsc::Receiver<Command>,
    screen: Option<Screen>,
    sequence: u64,
    retry: bool,
    blocked: Option<String>,
    next_open_at: Option<std::time::Instant>,
    attempts: u32,
    ended: bool,
    /// True after an attachment was lost. A waiting restore error then means
    /// that there is no session to restore, rather than the initial startup
    /// wait for the first session identifier.
    recovering: bool,
}

impl Worker {
    pub(super) fn new(start: WorkerStart) -> Self {
        Self {
            client: start.client,
            conversation: start.conversation,
            role: start.role,
            dimensions: start.dimensions,
            updates: start.updates,
            output: start.output,
            stopped: start.stopped,
            received: start.received,
            screen: None,
            sequence: 0,
            retry: false,
            blocked: None,
            next_open_at: None,
            attempts: 0,
            ended: false,
            recovering: false,
        }
    }

    pub(super) fn run(mut self) {
        loop {
            self.open_if_needed();
            let closing = self.stopped.load(Ordering::SeqCst);
            match self.receive(closing) {
                Ok(Command::Retry) => {
                    self.retry_session();
                    continue;
                }
                Ok(command) => self.apply_command(command),
                Err(mpsc::RecvTimeoutError::Disconnected) => break,
                Err(mpsc::RecvTimeoutError::Timeout) => {}
            }
            self.read_screen();
            self.publish_screen();
        }
        self.detach();
    }

    fn receive(&self, closing: bool) -> std::result::Result<Command, mpsc::RecvTimeoutError> {
        if closing {
            self.received.try_recv().map_err(|error| match error {
                mpsc::TryRecvError::Empty | mpsc::TryRecvError::Disconnected => {
                    mpsc::RecvTimeoutError::Disconnected
                }
            })
        } else {
            self.received.recv_timeout(Duration::from_millis(80))
        }
    }

    fn open_if_needed(&mut self) {
        if self.screen.is_some()
            || self.ended
            || self.stopped.load(Ordering::SeqCst)
            || self
                .next_open_at
                .is_some_and(|at| std::time::Instant::now() < at)
        {
            return;
        }
        let request = Request::Terminal(crate::lean::daemon::TerminalRequest::TerminalOpen {
            conversation: self.conversation.clone(),
            role: self.role.clone(),
            columns: self.dimensions.0,
            rows: self.dimensions.1,
            retry: self.retry,
        });
        match self.client.call(&request) {
            Ok(value) => match serde_json::from_value::<Screen>(value) {
                Ok(screen) => self.accept_opened(screen),
                Err(error) => self.open_failed(crate::Error::Json(error)),
            },
            Err(error) => self.open_failed(error),
        }
    }

    fn accept_opened(&mut self, screen: Screen) {
        if is_disconnected_screen(&screen) {
            // terminal_open can legitimately return the same live child whose
            // reader is gone. That is not a recovered attachment: abandon the
            // handle and retain the pacing instead of publishing or using it.
            self.detach_handle(screen.handle);
            self.clear_output();
            self.sequence = 0;
            self.blocked = None;
            self.retry = true;
            self.recovering = true;
            self.schedule_reopen();
            return;
        }
        self.screen = Some(screen);
        self.attempts = 0;
        self.next_open_at = None;
        self.recovering = false;
        self.blocked = None;
        self.clear_output_error();
    }

    fn open_failed(&mut self, error: crate::Error) {
        let message = error.to_string();
        if is_authoritative_open_error(&message)
            || (self.recovering && is_waiting_open_error(&message))
        {
            // The session is genuinely gone or cannot be restored. Leave an
            // empty, error-free view; App::sync_native_views can attach a new
            // identity later without this worker starting a retry storm.
            self.ended = true;
            self.recovering = false;
            self.sequence = 0;
            self.blocked = None;
            self.next_open_at = None;
            // A lost attachment without a session to restore has ended, even
            // when the daemon only knows that no identifier was reported.
            self.clear_output_as(if is_waiting_open_error(&message) {
                SESSION_ENDED.into()
            } else {
                message
            });
            return;
        }
        if is_transient_open_error(&error) || is_waiting_open_error(&message) {
            self.clear_output_as(message);
            self.schedule_reopen();
            return;
        }
        // Preserve errors which are not attachment recovery conditions. As
        // before, an explicit retry (or a new view identity) is required.
        self.ended = true;
        self.set_error(message);
    }

    fn schedule_reopen(&mut self) {
        self.attempts = self.attempts.saturating_add(1);
        let shift = self.attempts.saturating_sub(1).min(4);
        let delay = Duration::from_millis(200u64 << shift);
        self.next_open_at = Some(std::time::Instant::now() + delay);
    }

    fn retry_session(&mut self) {
        if let Some(old) = self.screen.take() {
            self.detach_handle(old.handle);
        }
        self.clear_output();
        self.sequence = 0;
        self.blocked = None;
        self.retry = true;
        self.ended = false;
        self.recovering = false;
        self.attempts = 0;
        self.next_open_at = None;
    }

    fn apply_command(&mut self, command: Command) {
        if let Command::Resize(columns, rows) = command {
            self.dimensions = (columns, rows);
            if self.screen.is_some() {
                self.send_command(Command::Resize(columns, rows));
            }
            return;
        }
        if self.reject_blocked(&command) {
            return;
        }
        match self.screen.as_ref() {
            Some(screen) => self.send_command_to_screen(command, screen.clone()),
            None => self.reject_not_ready(command),
        }
    }

    fn reject_blocked(&self, command: &Command) -> bool {
        let (Command::Input(input), Some(error)) = (command, &self.blocked) else {
            return false;
        };
        self.reject_input(input.clone(), error.clone());
        true
    }

    fn reject_not_ready(&self, command: Command) {
        if let Command::Input(input) = command {
            if self.recovering && matches!(input, Input::Scroll { .. } | Input::Mouse { .. }) {
                return;
            }
            self.reject_input(input, "native terminal is not ready".into());
        }
    }

    fn send_command(&mut self, command: Command) {
        let Some(screen) = self.screen.as_ref() else {
            return;
        };
        self.send_command_to_screen(command, screen.clone());
    }

    fn send_command_to_screen(&mut self, command: Command, screen: Screen) {
        let rejected_input = match &command {
            Command::Input(input) => Some(input.clone()),
            _ => None,
        };
        let request = self.request(command, &screen);
        let is_input = rejected_input.is_some();
        let result = if is_input {
            super::call_input(&self.client, &request)
        } else {
            self.client.call(&request)
        };
        match result {
            Ok(_) => {
                if is_input {
                    self.sequence += 1;
                }
                self.blocked = None;
                self.clear_output_error();
            }
            Err(error) if is_recovery_error(&error) => {
                if let Some(input) = &rejected_input
                    && matches!(input, Input::Key { .. } | Input::Paste { .. })
                {
                    // call_input has already retried this exact handle and
                    // sequence. Report the unconfirmed text once, but never
                    // send it to the replacement handle.
                    self.reject_input(input.clone(), error.to_string());
                }
                self.handle_dead();
            }
            Err(error) => {
                let message = error.to_string();
                if let Some(input) = rejected_input {
                    self.blocked = Some(message.clone());
                    self.reject_input(input, message.clone());
                }
                self.set_error(message);
            }
        }
    }

    fn request(&self, command: Command, screen: &Screen) -> Request {
        match command {
            Command::Input(input) => {
                Request::Terminal(crate::lean::daemon::TerminalRequest::TerminalInput {
                    conversation: self.conversation.clone(),
                    role: self.role.clone(),
                    handle: screen.handle.clone(),
                    sequence: self.sequence + 1,
                    input,
                })
            }
            Command::Resize(columns, rows) => {
                Request::Terminal(crate::lean::daemon::TerminalRequest::TerminalResize {
                    conversation: self.conversation.clone(),
                    role: self.role.clone(),
                    handle: screen.handle.clone(),
                    columns,
                    rows,
                })
            }
            Command::Retry => unreachable!(),
        }
    }

    fn read_screen(&mut self) {
        let Some(screen) = &self.screen else {
            return;
        };
        let request = Request::Terminal(crate::lean::daemon::TerminalRequest::TerminalRead {
            conversation: self.conversation.clone(),
            role: self.role.clone(),
            handle: screen.handle.clone(),
            after: screen.revision,
        });
        match self.client.call(&request) {
            Ok(value) if !value.is_null() => match serde_json::from_value::<Screen>(value) {
                Ok(next) if is_disconnected_screen(&next) => self.handle_dead(),
                Ok(next) => self.screen = Some(next),
                Err(error) => {
                    let error = crate::Error::Json(error);
                    if is_recovery_error(&error) {
                        self.handle_dead();
                    } else {
                        self.set_error(error.to_string());
                    }
                }
            },
            Err(error) if is_recovery_error(&error) => self.handle_dead(),
            Err(error) => self.set_error(error.to_string()),
            _ => {}
        }
    }

    fn publish_screen(&self) {
        let mut output = self.output.lock().expect("native view");
        output.screen = self.screen.clone();
    }

    fn detach(&self) {
        if let Some(screen) = &self.screen {
            self.detach_handle(screen.handle.clone());
        }
    }

    fn detach_handle(&self, handle: String) {
        let _ = self.client.call(&Request::Terminal(
            crate::lean::daemon::TerminalRequest::TerminalDetach {
                conversation: self.conversation.clone(),
                role: self.role.clone(),
                handle,
            },
        ));
    }

    fn handle_dead(&mut self) {
        if let Some(old) = self.screen.take() {
            self.detach_handle(old.handle);
        }
        self.clear_output();
        self.sequence = 0;
        self.blocked = None;
        self.retry = true;
        self.ended = false;
        self.recovering = true;
        self.schedule_reopen();
    }

    fn clear_output(&self) {
        *self.output.lock().expect("native view") = Snapshot::default();
    }

    /// Clears the view but keeps why nothing is shown.
    fn clear_output_as(&self, reason: String) {
        *self.output.lock().expect("native view") = Snapshot {
            absent: Some(absence(&reason)),
            ..Snapshot::default()
        };
    }

    fn clear_output_error(&self) {
        self.output.lock().expect("native view").error = None;
    }

    fn set_error(&self, error: String) {
        self.output.lock().expect("native view").error = Some(error);
    }

    fn reject_input(&self, input: Input, error: String) {
        let _ = self.updates.send(Update::NativeInputRejected {
            conversation: ConversationKey::new(self.client.state_dir(), &self.conversation),
            role: self.role.clone(),
            input,
            error,
        });
    }
}

/// Why a terminal is empty, in the user's words. A reason nobody foresaw is
/// shown as the daemon gave it, without the screen that may follow it.
fn absence(message: &str) -> String {
    let ended = [
        SESSION_ENDED,
        "[process_exit]",
        "[cancelled]",
        "was stopped",
    ];
    if ended.iter().any(|marker| message.contains(marker)) {
        return super::super::ENDED.into();
    }
    if message.contains("has not reported this session's identifier") {
        return super::super::UNREPORTED.into();
    }
    message.lines().next().unwrap_or_default().to_owned()
}

#[test]
fn an_empty_terminal_keeps_a_reason_the_user_can_read() {
    assert_eq!(absence("native session ended"), "this session has ended");
    // It may still start or may have failed, so the text claims neither.
    assert_eq!(
        absence("the provider has not reported this session's identifier yet"),
        "the agent has not reported a session yet"
    );
    assert_eq!(
        absence("[process_exit] claude exited (1): secret\nscreen"),
        "this session has ended"
    );
    assert_eq!(
        absence("the execution profile changed; start a new turn\nmore"),
        "the execution profile changed; start a new turn"
    );
}

fn is_disconnected_screen(screen: &Screen) -> bool {
    screen
        .error
        .as_deref()
        .is_some_and(|error| error.contains(DISCONNECTED))
}

fn is_recovery_error(error: &crate::Error) -> bool {
    match error {
        crate::Error::Io(_) | crate::Error::Json(_) => true,
        crate::Error::Invalid(message) => [
            UNKNOWN_HANDLE,
            SEQUENCE_GAP,
            SESSION_ENDED,
            DISCONNECTED,
            DAEMON_DISCONNECTED,
            "terminal input not accepted:",
        ]
        .iter()
        .any(|marker| message.contains(marker)),
        crate::Error::Sql(_) | crate::Error::Cancelled => false,
    }
}

fn is_waiting_open_error(message: &str) -> bool {
    message.contains("native session has not started")
        || message.contains("has not reported this session's identifier")
}

fn is_transient_open_error(error: &crate::Error) -> bool {
    match error {
        crate::Error::Io(_) | crate::Error::Json(_) => true,
        crate::Error::Invalid(message) => {
            is_waiting_open_error(message)
                || [
                    DAEMON_DISCONNECTED,
                    "worktree cleanup is in progress; retry native restore",
                    "too many attached terminal views",
                    "single-agent execution",
                    "terminal has no screen",
                ]
                .iter()
                .any(|marker| message.contains(marker))
        }
        crate::Error::Sql(_) | crate::Error::Cancelled => false,
    }
}

fn is_authoritative_open_error(message: &str) -> bool {
    if is_waiting_open_error(message) {
        return false;
    }
    [
        SESSION_ENDED,
        "no session was recorded for that round",
        "recorded no working directory to resume in",
        "profile no longer exists",
        "provider is not configured",
        "provider changed",
        "execution profile changed",
        "start a fresh task turn before attaching",
        "start a new turn before attaching",
        "Pi session already has context",
        "native session launch cancelled",
        "invalid round in the session name",
        "[process_exit]",
        "[cancelled]",
        "the agent session was stopped",
    ]
    .iter()
    .any(|marker| message.contains(marker))
}
