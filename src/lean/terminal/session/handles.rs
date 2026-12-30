use super::super::*;
use crate::config::ProviderKind;
use native::approvals;
#[cfg(test)]
use std::cell::Cell;

impl Core {
    /// Attaches a view to the role's terminal. A role without a running CLI
    /// (idle and released, or from an earlier round) is started again with
    /// `resume`; that is the only way to look at its past session.
    pub fn terminal_open(
        &self,
        conversation: &str,
        role: &str,
        columns: u16,
        rows: u16,
        retry: bool,
    ) -> Result<Screen> {
        size(columns, rows)?;
        let native = match self.native.get(conversation, role)? {
            Some(native) if !retry || native.check_alive().is_ok() => native,
            _ => self.native.restore(self, conversation, role)?,
        };
        // Every attachment attempt keeps a live session inside the registry's
        // idle window, including one whose reader has already disconnected.
        native.touch();
        native.check_alive()?;
        let mut terminal = native.terminal.lock().map_err(invalid)?;
        terminal.attach(columns, rows, native.spec.provider)
    }
    pub fn terminal_read(
        &self,
        conversation: &str,
        role: &str,
        handle: &str,
        after: u64,
    ) -> Result<Option<Screen>> {
        let native = self
            .native
            .get(conversation, role)?
            .ok_or_else(|| invalid("native session ended"))?;
        native.touch();
        let mut terminal = native.terminal.lock().map_err(invalid)?;
        terminal.snapshot(handle, Some(after), native.spec.provider)
    }
    pub fn terminal_input(
        &self,
        conversation: &str,
        role: &str,
        handle: &str,
        sequence: u64,
        input: Input,
    ) -> Result<()> {
        let native = self
            .native
            .get(conversation, role)?
            .ok_or_else(|| invalid("native session ended"))?;
        native.touch();
        let mut terminal = native.terminal.lock().map_err(invalid)?;
        terminal.input(handle, sequence, input)
    }
    pub fn terminal_resize(
        &self,
        conversation: &str,
        role: &str,
        handle: &str,
        columns: u16,
        rows: u16,
    ) -> Result<()> {
        size(columns, rows)?;
        let native = self
            .native
            .get(conversation, role)?
            .ok_or_else(|| invalid("native session ended"))?;
        let mut terminal = native.terminal.lock().map_err(invalid)?;
        require(
            terminal.handles.contains_key(handle),
            "unknown or detached terminal handle",
        )?;
        terminal.resize(columns, rows, native.spec.provider)
    }
    pub fn terminal_detach(&self, conversation: &str, role: &str, handle: &str) -> Result<()> {
        if let Some(native) = self.native.get(conversation, role)? {
            native
                .terminal
                .lock()
                .map_err(invalid)?
                .handles
                .remove(handle);
            native.touch();
        }
        Ok(())
    }
}

#[cfg(test)]
thread_local! {
    static SCROLLBACK_READS: Cell<usize> = const { Cell::new(0) };
}

impl Session {
    /// A mark of what the terminal holds: it moves with every output and
    /// resize.
    pub(crate) fn rows_stamp(state: &Arc<Mutex<State>>) -> u64 {
        state.lock().map_or(0, |state| state.revision)
    }

    /// How often this thread has read a whole scrollback.
    #[cfg(test)]
    pub(crate) fn scrollback_read_count() -> usize {
        SCROLLBACK_READS.get()
    }

    /// Adds a view handle and fits the terminal to the view.
    fn attach(&mut self, columns: u16, rows: u16, provider: ProviderKind) -> Result<Screen> {
        self.resize(columns, rows, provider)?;
        self.handles
            .retain(|_, handle| handle.seen.elapsed() < std::time::Duration::from_secs(30));
        require(
            self.handles.len() < 8,
            "too many attached terminal views; detach an existing view",
        )?;
        let handle = crate::id();
        self.handles.insert(
            handle.clone(),
            Handle {
                scroll: 0,
                sequence: 0,
                seen: std::time::Instant::now(),
            },
        );
        self.snapshot(&handle, None, provider)?
            .ok_or_else(|| invalid("terminal has no screen"))
    }

    fn resize(&mut self, columns: u16, rows: u16, provider: ProviderKind) -> Result<()> {
        self.pending_resize = Some((columns, rows));
        self.apply_pending_resize(provider)
    }

    pub(super) fn apply_pending_resize(&mut self, provider: ProviderKind) -> Result<()> {
        let Some((columns, rows)) = self.pending_resize else {
            return Ok(());
        };
        let dimensions = size(columns, rows)?;
        let mut state = self.state.lock().map_err(invalid)?;
        if state.term.get_size() != dimensions {
            // Showing the approval dock makes the PTY viewport smaller. Resizing
            // the live CLI now could reflow or erase the dialog, making the
            // runtime withdraw the question and the viewport grow again.
            // Keep the dialog intact until it is answered; the next read will
            // apply the latest requested dimensions once it has disappeared.
            if approvals::detect(provider, &screen_text(&state, native::APPROVAL_LINES)).is_some() {
                return Ok(());
            }
            self.master
                .resize(pty_size(columns, rows))
                .map_err(invalid)?;
            state.term.resize(dimensions);
            state.revision = state.revision.wrapping_add(1);
        }
        self.pending_resize = None;
        Ok(())
    }

    /// Whether any view is attached (views that stopped polling expire).
    pub(crate) fn attached(&mut self) -> bool {
        self.handles
            .retain(|_, handle| handle.seen.elapsed() < std::time::Duration::from_secs(30));
        !self.handles.is_empty()
    }

    /// Types `text` into the CLI as the user would: one bracketed paste, then
    /// Enter. A pause lets the CLI take the paste in before it is submitted.
    pub(crate) fn submit(state: &Arc<Mutex<State>>, text: &str) -> Result<()> {
        use wezterm_term::{KeyCode as K, KeyModifiers as M};
        {
            let mut state = state.lock().map_err(invalid)?;
            require(
                state.error.is_none(),
                state.error.as_deref().unwrap_or("terminal failed"),
            )?;
            state.term.send_paste(text).map_err(invalid)?;
        }
        std::thread::sleep(std::time::Duration::from_millis(400));
        let mut state = state.lock().map_err(invalid)?;
        state.term.key_down(K::Enter, M::NONE).map_err(invalid)?;
        state.term.key_up(K::Enter, M::NONE).map_err(invalid)?;
        Ok(())
    }

    /// Asks the CLI to stop what it is doing (Escape, twice for CLIs that
    /// want a confirming press).
    pub(crate) fn interrupt(state: &Arc<Mutex<State>>) -> Result<()> {
        use wezterm_term::{KeyCode as K, KeyModifiers as M};
        for _ in 0..2 {
            {
                let mut state = state.lock().map_err(invalid)?;
                state.term.key_down(K::Escape, M::NONE).map_err(invalid)?;
                state.term.key_up(K::Escape, M::NONE).map_err(invalid)?;
            }
            std::thread::sleep(std::time::Duration::from_millis(250));
        }
        Ok(())
    }

    /// Presses keys one after another, as a person at the keyboard would.
    #[cfg(test)]
    pub(crate) fn press(state: &Arc<Mutex<State>>, keys: &[approvals::Key]) -> Result<()> {
        use approvals::Key;
        use wezterm_term::{KeyCode as K, KeyModifiers as M};
        for key in keys {
            let code = match key {
                Key::Char(c) => K::Char(*c),
                Key::Enter => K::Enter,
                Key::Escape => K::Escape,
                Key::Up => K::UpArrow,
                Key::Down => K::DownArrow,
                Key::Right => K::RightArrow,
            };
            {
                let mut state = state.lock().map_err(invalid)?;
                require(
                    state.error.is_none(),
                    state.error.as_deref().unwrap_or("terminal failed"),
                )?;
                state.term.key_down(code, M::NONE).map_err(invalid)?;
                state.term.key_up(code, M::NONE).map_err(invalid)?;
            }
            std::thread::sleep(std::time::Duration::from_millis(80));
        }
        Ok(())
    }

    /// Sends one key only while the parsed screen still identifies the dialog
    /// that received the decision. Parser updates use this same mutex. PTY
    /// bytes not yet read, and CLI changes after input is written, are outside
    /// this guarantee.
    pub(crate) fn press_for_approval(
        state: &Arc<Mutex<State>>,
        provider: crate::config::ProviderKind,
        fingerprint: &str,
        key: approvals::Key,
    ) -> Result<bool> {
        use approvals::Key;
        use wezterm_term::{KeyCode as K, KeyModifiers as M};
        with_matching_fingerprint(
            state,
            fingerprint,
            |state| {
                let screen = screen_text(state, native::APPROVAL_LINES);
                approvals::detect(provider, &screen).map(|approval| approval.fingerprint)
            },
            |state| {
                require(
                    state.error.is_none(),
                    state.error.as_deref().unwrap_or("terminal failed"),
                )?;
                let code = match key {
                    Key::Char(c) => K::Char(c),
                    Key::Enter => K::Enter,
                    Key::Escape => K::Escape,
                    Key::Up => K::UpArrow,
                    Key::Down => K::DownArrow,
                    Key::Right => K::RightArrow,
                };
                state.term.key_down(code, M::NONE).map_err(invalid)?;
                state.term.key_up(code, M::NONE).map_err(invalid)?;
                Ok(())
            },
        )
    }

    pub(crate) fn shared(&self) -> Arc<Mutex<State>> {
        self.state.clone()
    }

    pub(crate) fn pid(&self) -> Option<u32> {
        self.child.process_id()
    }

    /// The CLI's exit status once it ended.
    pub(crate) fn exited(&mut self) -> Option<String> {
        self.exit().map(|(status, _)| status)
    }

    /// The CLI's exit status and until when its last output may still come.
    pub(crate) fn exit(&mut self) -> Option<(String, std::time::Instant)> {
        let status = self.child.try_wait().ok().flatten()?;
        let seen = *self.exit_seen.get_or_insert_with(std::time::Instant::now);
        let limit = if self.hung_up() {
            READER_LIMIT
        } else {
            LEFT_BEHIND_LIMIT
        };
        Some((status.to_string(), seen + limit))
    }

    /// Whether no process holds the terminal any more, so its output ends.
    pub(super) fn hung_up(&self) -> bool {
        let Some(fd) = self.master.as_raw_fd() else {
            return false;
        };
        // macOS reports the hang-up only to those who ask for input.
        let mut terminal = libc::pollfd {
            fd,
            events: libc::POLLIN,
            revents: 0,
        };
        // SAFETY: polls the one descriptor that `master` keeps open.
        let changed = unsafe { libc::poll(&mut terminal, 1, 0) };
        changed == 1 && terminal.revents & libc::POLLHUP != 0
    }
}

/// How long the reader may take for the last output of an exited CLI. It needs
/// only a moment, unless a busy machine gives it no processor time.
const READER_LIMIT: std::time::Duration = std::time::Duration::from_secs(60);

/// The same while a process the CLI left behind holds the terminal: the output
/// may then never end.
const LEFT_BEHIND_LIMIT: std::time::Duration = std::time::Duration::from_secs(5);

/// Waits at most until `limit` for everything an exited CLI printed to be on the
/// screen: the exit can be seen before the reader has taken in the last words.
pub(crate) fn drain(state: &Arc<Mutex<State>>, limit: std::time::Instant) {
    while std::time::Instant::now() < limit && state.lock().is_ok_and(|state| !state.drained) {
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
}

/// Time since the CLI last printed.
pub(crate) fn quiet_for(state: &Arc<Mutex<State>>) -> std::time::Duration {
    state
        .lock()
        .map_or(std::time::Duration::ZERO, |state| state.output.elapsed())
}

/// The last non-empty screen lines as plain text, for explaining why a turn
/// did not end (an approval question, a login prompt, a crash).
pub(crate) fn tail(state: &Arc<Mutex<State>>, count: usize) -> String {
    let Ok(state) = state.lock() else {
        return String::new();
    };
    screen_text(&state, count)
}

/// Every non-empty line the terminal still holds, scrollback included.
pub(crate) fn buffer(state: &Arc<Mutex<State>>) -> String {
    without_blank_rows(&scrollback_rows_text(state))
}

pub(crate) fn scrollback_rows_text(state: &Arc<Mutex<State>>) -> String {
    #[cfg(test)]
    SCROLLBACK_READS.set(SCROLLBACK_READS.get() + 1);
    let Ok(state) = state.lock() else {
        return String::new();
    };
    let screen = state.term.screen();
    screen
        .lines_in_phys_range(0..screen.scrollback_rows())
        .iter()
        .map(line_text)
        .collect::<Vec<_>>()
        .join("\n")
}

pub(crate) fn displayed_with_blank_lines(state: &Arc<Mutex<State>>) -> String {
    let Ok(state) = state.lock() else {
        return String::new();
    };
    screen_lines(&state).join("\n")
}

pub(crate) fn without_blank_rows(rows: &str) -> String {
    rows.lines()
        .filter(|line| !line.is_empty())
        .collect::<Vec<_>>()
        .join("\n")
}

fn line_text(line: &wezterm_term::Line) -> String {
    line.visible_cells()
        .map(|cell| cell.str().to_owned())
        .collect::<String>()
        .trim_end()
        .to_owned()
}

fn screen_lines(state: &State) -> Vec<String> {
    let dimensions = state.term.get_size();
    let top = state.term.screen().scrollback_or_visible_row(0);
    state
        .term
        .screen()
        .lines_in_phys_range(top..top + dimensions.rows)
        .iter()
        .map(line_text)
        .collect()
}

fn screen_text(state: &State, count: usize) -> String {
    let mut lines = screen_lines(state);
    lines.retain(|line| !line.is_empty());
    let keep = lines.len().saturating_sub(count);
    lines.drain(..keep);
    lines.join("\n")
}

fn with_matching_fingerprint<T>(
    state: &Mutex<T>,
    expected: &str,
    fingerprint: impl FnOnce(&T) -> Option<String>,
    send: impl FnOnce(&mut T) -> Result<()>,
) -> Result<bool> {
    let mut state = state.lock().map_err(invalid)?;
    if fingerprint(&state).as_deref() != Some(expected) {
        return Ok(false);
    }
    send(&mut state)?;
    Ok(true)
}

#[cfg(test)]
mod approval_input_tests {
    use super::with_matching_fingerprint;
    use std::sync::Mutex;

    #[test]
    fn replacement_dialog_does_not_receive_old_decision() {
        let observed = Mutex::new("dialog-a".to_owned());
        let decided_fingerprint = observed.lock().unwrap().clone();
        // A redraw replaces A after the approver has decided, before input.
        *observed.lock().unwrap() = "dialog-b".to_owned();
        let sent = Mutex::new(Vec::new());
        let pressed = with_matching_fingerprint(
            &observed,
            &decided_fingerprint,
            |current| Some(current.clone()),
            |_| {
                sent.lock().unwrap().push("allow");
                Ok(())
            },
        )
        .unwrap();
        assert!(!pressed);
        assert!(sent.into_inner().unwrap().is_empty());
    }

    #[test]
    fn unchanged_dialog_receives_decision() {
        let observed = Mutex::new("dialog-a".to_owned());
        let sent = Mutex::new(Vec::new());
        let pressed = with_matching_fingerprint(
            &observed,
            "dialog-a",
            |current| Some(current.clone()),
            |_| {
                sent.lock().unwrap().push("allow");
                Ok(())
            },
        )
        .unwrap();
        assert!(pressed);
        assert_eq!(sent.into_inner().unwrap(), ["allow"]);
    }
}
