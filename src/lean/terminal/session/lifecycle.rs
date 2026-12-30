use super::super::*;
use crate::lean::process_tree;
impl Session {
    pub(super) fn snapshot(
        &mut self,
        handle: &str,
        after: Option<u64>,
        provider: crate::config::ProviderKind,
    ) -> Result<Option<Screen>> {
        require(
            self.handles.contains_key(handle),
            "unknown or detached terminal handle",
        )?;
        self.apply_pending_resize(provider)?;
        let handle_state = self
            .handles
            .get_mut(handle)
            .ok_or_else(|| invalid("unknown or detached terminal handle"))?;
        handle_state.seen = std::time::Instant::now();
        let state = self.state.lock().map_err(invalid)?;
        if after == Some(state.revision) {
            return Ok(None);
        }
        let history = state
            .term
            .screen()
            .scrollback_rows()
            .saturating_sub(state.term.get_size().rows);
        handle_state.scroll = handle_state.scroll.min(history);
        Ok(Some(render_screen(handle, &state, handle_state.scroll)))
    }

    pub(super) fn input(&mut self, handle: &str, sequence: u64, input: Input) -> Result<()> {
        let last = self
            .handles
            .get_mut(handle)
            .ok_or_else(|| invalid("unknown or detached terminal handle"))?;
        if sequence <= last.sequence {
            // A deduplicated retry is still activity from this view: keep
            // its handle alive the same way an accepted input does.
            last.seen = std::time::Instant::now();
            return Ok(());
        }
        require(
            sequence == last.sequence.saturating_add(1),
            "terminal input sequence has a gap",
        )?;
        last.seen = std::time::Instant::now();
        let mut state = self.state.lock().map_err(invalid)?;
        require(
            state.error.is_none(),
            state.error.as_deref().unwrap_or("terminal failed"),
        )?;
        if let Input::Scroll { lines } = input {
            let history = state
                .term
                .screen()
                .scrollback_rows()
                .saturating_sub(state.term.get_size().rows);
            let wanted = (last.scroll as i64 + i64::from(lines)).clamp(0, history as i64);
            last.sequence = sequence;
            if wanted as usize != last.scroll {
                last.scroll = wanted as usize;
                // The viewer re-reads on any revision change.
                state.revision += 1;
            }
            return Ok(());
        }
        if last.scroll != 0 {
            // Typing returns the viewer to the live screen.
            last.scroll = 0;
            state.revision += 1;
        }
        apply_input(&mut state, input)?;
        last.sequence = sequence;
        Ok(())
    }
}

fn render_screen(handle: &str, state: &State, scroll: usize) -> Screen {
    let dimensions = state.term.get_size();
    let cursor = state.term.cursor_pos();
    Screen {
        handle: handle.into(),
        revision: state.revision,
        columns: dimensions.cols as u16,
        rows: dimensions.rows as u16,
        cursor: if scroll == 0 && format!("{:?}", cursor.visibility) == "Visible" {
            Some((cursor.x as u16, cursor.y.max(0) as u16))
        } else {
            None
        },
        cells: render_cells(state, dimensions.rows, dimensions.cols, scroll),
        error: state.error.clone(),
    }
}

fn render_cells(state: &State, rows: usize, columns: usize, scroll: usize) -> Vec<Cell> {
    let top = state
        .term
        .screen()
        .scrollback_or_visible_row(0)
        .saturating_sub(scroll);
    let lines = state.term.screen().lines_in_phys_range(top..top + rows);
    let palette = state.term.palette();
    let mut cells = Vec::with_capacity(rows * columns);
    for (y, line) in lines.iter().enumerate() {
        for cell in line
            .visible_cells()
            .take_while(|cell| cell.cell_index() < columns)
        {
            cells.push(render_cell(cell, y, &palette));
        }
    }
    cells
}

fn render_cell(
    cell: wezterm_term::CellRef<'_>,
    y: usize,
    palette: &wezterm_term::color::ColorPalette,
) -> Cell {
    let attributes = cell.attrs();
    Cell {
        x: cell.cell_index() as u16,
        y: y as u16,
        text: cell.str().into(),
        width: cell.width() as u16,
        foreground: resolve_color(palette, attributes.foreground(), true),
        background: resolve_color(palette, attributes.background(), false),
        modifiers: cell_modifiers(attributes),
    }
}

fn resolve_color(
    palette: &wezterm_term::color::ColorPalette,
    attribute: wezterm_term::color::ColorAttribute,
    foreground: bool,
) -> Option<[u8; 3]> {
    use wezterm_term::color::ColorAttribute::Default;
    if attribute == Default {
        return None;
    }
    let (r, g, b, _) = if foreground {
        palette.resolve_fg(attribute)
    } else {
        palette.resolve_bg(attribute)
    }
    .to_srgb_u8();
    Some([r, g, b])
}

fn cell_modifiers(attributes: &wezterm_term::CellAttributes) -> u16 {
    let mut flags = 0;
    if attributes.intensity() == wezterm_term::Intensity::Bold {
        flags |= 1;
    }
    if attributes.intensity() == wezterm_term::Intensity::Half {
        flags |= 2;
    }
    if attributes.italic() {
        flags |= 4;
    }
    if attributes.underline() != wezterm_term::Underline::None {
        flags |= 8;
    }
    if attributes.reverse() {
        flags |= 16;
    }
    flags
}

fn apply_input(state: &mut State, input: Input) -> Result<()> {
    match input {
        Input::Paste { text } => apply_paste(state, &text),
        Input::Key { event } => apply_key(state, event),
        Input::Mouse { event } => apply_mouse(state, event),
        Input::Scroll { .. } => Ok(()),
    }
}

fn apply_paste(state: &mut State, text: &str) -> Result<()> {
    require(text.len() <= 1024 * 1024, "terminal paste exceeds 1 MiB")?;
    state.term.send_paste(text).map_err(invalid)
}

fn apply_key(state: &mut State, event: KeyEvent) -> Result<()> {
    let key = terminal_key(event.code)?;
    let mut mods = modifiers(event.modifiers);
    if event.code == KeyCode::BackTab {
        mods |= wezterm_term::KeyModifiers::SHIFT;
    }
    if event.kind == crossterm::event::KeyEventKind::Release {
        state.term.key_up(key, mods).map_err(invalid)
    } else {
        state.term.key_down(key, mods).map_err(invalid)
    }
}

fn terminal_key(code: KeyCode) -> Result<wezterm_term::KeyCode> {
    use wezterm_term::KeyCode as K;
    Ok(match code {
        KeyCode::Char(ch) => K::Char(ch),
        KeyCode::Enter => K::Enter,
        KeyCode::Esc => K::Escape,
        KeyCode::Backspace => K::Backspace,
        KeyCode::Tab | KeyCode::BackTab => K::Tab,
        KeyCode::Up => K::UpArrow,
        KeyCode::Down => K::DownArrow,
        KeyCode::Left => K::LeftArrow,
        KeyCode::Right => K::RightArrow,
        KeyCode::Home => K::Home,
        KeyCode::End => K::End,
        KeyCode::PageUp => K::PageUp,
        KeyCode::PageDown => K::PageDown,
        KeyCode::Delete => K::Delete,
        KeyCode::Insert => K::Insert,
        KeyCode::F(n) => K::Function(n),
        _ => return Err(invalid("unsupported terminal key")),
    })
}

fn apply_mouse(state: &mut State, event: MouseEvent) -> Result<()> {
    let (kind, button) = mouse_event(event.kind);
    state
        .term
        .mouse_event(wezterm_term::MouseEvent {
            kind,
            button,
            x: event.column.into(),
            y: event.row.into(),
            x_pixel_offset: 0,
            y_pixel_offset: 0,
            modifiers: modifiers(event.modifiers),
        })
        .map_err(invalid)
}

fn mouse_event(kind: MouseEventKind) -> (wezterm_term::MouseEventKind, wezterm_term::MouseButton) {
    use wezterm_term::{MouseButton as B, MouseEventKind as K};
    match kind {
        MouseEventKind::Down(b) => (K::Press, mouse_button(b)),
        MouseEventKind::Up(b) => (K::Release, mouse_button(b)),
        MouseEventKind::Drag(b) => (K::Move, mouse_button(b)),
        MouseEventKind::Moved => (K::Move, B::None),
        MouseEventKind::ScrollUp => (K::Press, B::WheelUp(1)),
        MouseEventKind::ScrollDown => (K::Press, B::WheelDown(1)),
        MouseEventKind::ScrollLeft => (K::Press, B::WheelLeft(1)),
        MouseEventKind::ScrollRight => (K::Press, B::WheelRight(1)),
    }
}

fn modifiers(mods: KeyModifiers) -> wezterm_term::KeyModifiers {
    let mut result = wezterm_term::KeyModifiers::empty();
    if mods.contains(KeyModifiers::CONTROL) {
        result |= wezterm_term::KeyModifiers::CTRL;
    }
    if mods.contains(KeyModifiers::ALT) {
        result |= wezterm_term::KeyModifiers::ALT;
    }
    if mods.contains(KeyModifiers::SHIFT) {
        result |= wezterm_term::KeyModifiers::SHIFT;
    }
    result
}
fn mouse_button(button: MouseButton) -> wezterm_term::MouseButton {
    match button {
        MouseButton::Left => wezterm_term::MouseButton::Left,
        MouseButton::Right => wezterm_term::MouseButton::Right,
        MouseButton::Middle => wezterm_term::MouseButton::Middle,
    }
}

impl Session {
    pub(in crate::lean) fn terminate(&mut self) -> Result<()> {
        if self.marker.is_empty() {
            return Ok(());
        }
        let alive = self.child.try_wait().ok().flatten().is_none();
        // Before the CLI dies and its commands lose their parent link.
        let pid = self.child.process_id().filter(|_| alive);
        process_tree::kill_descendants(pid.map(|pid| pid as i32), &self.marker);
        if alive {
            if let Some(pid) = self.child.process_id() {
                // A PTY child normally leads its own session/process group.
                // Never signal a group unless it belongs to this child.
                unsafe {
                    if libc::getpgid(pid as i32) == pid as i32 {
                        libc::kill(-(pid as i32), libc::SIGKILL);
                    }
                }
            }
            let _ = self.child.kill();
        }
        self.child.wait()?;
        self.marker.clear();
        self.temporary.take();
        if let Some((core, pid)) = self.registration.take()
            && let Some(core) = core.upgrade()
        {
            let _ = core
                .store
                .db()
                .execute("DELETE FROM native_processes WHERE pid=?1", [pid]);
        }
        Ok(())
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        let _ = self.terminate();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};

    #[test]
    fn a_slow_reader_gets_more_time_once_nobody_holds_the_terminal() {
        let (_directory, _core, mut session) = idle_session();
        assert!(!session.hung_up());
        assert!(session.exit().is_none());
        session.child.kill().unwrap();
        session.child.wait().unwrap();
        let (_, limit) = session.exit().unwrap();
        assert!(limit > Instant::now() + Duration::from_secs(30));
    }

    /// A CLI that stays alive and silent, so a snapshot's revision stays put.
    fn idle_session() -> (tempfile::TempDir, Arc<Core>, Session) {
        let directory = tempfile::tempdir().unwrap();
        let core = Core::open_example(&directory.path().join("state"));
        let mut command = CommandBuilder::new("python3");
        command.args(["-c", "import time; time.sleep(60)"]);
        let session = Session::spawn(command, core.weak.get().unwrap(), "python3", 80, 24).unwrap();
        (directory, core, session)
    }

    fn aged_seen() -> Instant {
        Instant::now()
            .checked_sub(Duration::from_secs(31))
            .expect("simulated stale handle")
    }

    fn insert_handle(session: &mut Session, handle: &str, seen: Instant) {
        session.handles.insert(
            handle.into(),
            Handle {
                scroll: 0,
                sequence: 0,
                seen,
            },
        );
    }

    fn age_handle(session: &mut Session, handle: &str) {
        session.handles.get_mut(handle).unwrap().seen = aged_seen();
    }

    #[test]
    fn unchanged_poll_refreshes_an_aged_handle_and_keeps_it_attached() {
        let (_directory, _core, mut session) = idle_session();
        let handle = "unchanged-poll";
        insert_handle(&mut session, handle, aged_seen());
        let first = session
            .snapshot(handle, None, crate::config::ProviderKind::Claude)
            .unwrap()
            .expect("initial snapshot");
        age_handle(&mut session, handle);
        assert!(
            session
                .snapshot(
                    handle,
                    Some(first.revision),
                    crate::config::ProviderKind::Claude
                )
                .unwrap()
                .is_none(),
            "an unchanged revision is not re-sent"
        );
        assert!(
            session.attached(),
            "the unchanged poll refreshed seen past the TTL boundary"
        );
        assert!(
            session
                .snapshot(
                    handle,
                    Some(first.revision),
                    crate::config::ProviderKind::Claude
                )
                .unwrap()
                .is_none()
        );
    }

    #[test]
    fn stale_handle_expires_and_cannot_accept_input() {
        let (_directory, _core, mut session) = idle_session();
        let handle = "stale";
        insert_handle(&mut session, handle, aged_seen());
        assert!(
            !session.attached(),
            "an unpolled handle past its TTL expires"
        );
        assert!(
            session
                .snapshot(handle, None, crate::config::ProviderKind::Claude)
                .unwrap_err()
                .to_string()
                .contains("unknown or detached terminal handle")
        );
        assert!(
            session
                .input(handle, 1, Input::Scroll { lines: 0 })
                .unwrap_err()
                .to_string()
                .contains("unknown or detached terminal handle")
        );
    }

    #[test]
    fn detached_handle_cannot_accept_input() {
        let (_directory, _core, mut session) = idle_session();
        let handle = "detached";
        insert_handle(&mut session, handle, Instant::now());
        session.handles.remove(handle);
        assert!(!session.attached());
        assert!(
            session
                .input(handle, 1, Input::Scroll { lines: 0 })
                .unwrap_err()
                .to_string()
                .contains("unknown or detached terminal handle")
        );
        assert!(
            session
                .snapshot(handle, None, crate::config::ProviderKind::Claude)
                .is_err()
        );
    }

    #[test]
    fn deduplicated_input_refreshes_seen_but_a_gap_does_not() {
        let (_directory, _core, mut session) = idle_session();
        let handle = "dedup";
        insert_handle(&mut session, handle, aged_seen());
        // A retry of the already-accepted sequence is activity, not a new
        // command: it must keep the handle alive without re-applying it.
        session
            .input(handle, 0, Input::Scroll { lines: 0 })
            .unwrap();
        assert!(session.attached(), "deduplicated input refreshed seen");
        session
            .input(handle, 1, Input::Scroll { lines: 0 })
            .unwrap();
        age_handle(&mut session, handle);
        session
            .input(handle, 1, Input::Scroll { lines: 0 })
            .unwrap();
        assert!(session.attached(), "a repeated sequence refreshed seen");
        // A sequence gap is rejected and does not keep the handle alive.
        age_handle(&mut session, handle);
        assert!(
            session
                .input(handle, 3, Input::Scroll { lines: 0 })
                .unwrap_err()
                .to_string()
                .contains("terminal input sequence has a gap")
        );
        assert!(
            !session.attached(),
            "a rejected gap left the aged handle stale"
        );
    }

    #[test]
    fn accepted_input_refreshes_an_aged_handle() {
        let (_directory, _core, mut session) = idle_session();
        let handle = "accepted-input";
        insert_handle(&mut session, handle, aged_seen());
        session
            .input(handle, 1, Input::Scroll { lines: 0 })
            .unwrap();
        assert!(session.attached());
    }

    #[test]
    fn pty_write_failure_is_published_as_a_recoverable_disconnect() {
        let (_directory, _core, mut session) = idle_session();
        let handle = "write-failure";
        insert_handle(&mut session, handle, Instant::now());
        let provider = crate::config::ProviderKind::Claude;
        let first = session.snapshot(handle, None, provider).unwrap().unwrap();
        super::super::spawn::fail_writer_for_test(&session.state);
        let deadline = Instant::now() + Duration::from_secs(120);
        // The poll passes the last revision seen: the failure itself must
        // change it, without any further CLI output.
        let failed = loop {
            if let Some(screen) = session
                .snapshot(handle, Some(first.revision), provider)
                .unwrap()
            {
                break screen;
            }
            assert!(Instant::now() < deadline, "write failure never published");
            std::thread::sleep(Duration::from_millis(10));
        };
        let expected = "native terminal disconnected; retry attachment: injected write failure";
        assert_eq!(failed.error.as_deref(), Some(expected));
        let error = session
            .input(handle, 1, Input::Paste { text: "x".into() })
            .unwrap_err()
            .to_string();
        assert!(error.contains(expected), "{error}");
    }

    #[test]
    fn emulator_failure_stays_a_raw_visible_error() {
        let (_directory, _core, mut session) = idle_session();
        let handle = "emulator-failure";
        insert_handle(&mut session, handle, Instant::now());
        let provider = crate::config::ProviderKind::Claude;
        let first = session.snapshot(handle, None, provider).unwrap().unwrap();
        let output = format!("a{}", "\u{301}".repeat(3000)).into_bytes();
        super::super::spawn::read_output_for_test(&session.state, output);
        // No recovery marker: the CLI is alive and a reattach reuses this
        // session, so the view has to show the cause instead of retrying.
        let expected = "native terminal grapheme exceeds the 4 KiB cell limit";
        let failed = session
            .snapshot(handle, Some(first.revision), provider)
            .unwrap()
            .expect("the failure changes the revision");
        assert_eq!(failed.error.as_deref(), Some(expected));
        super::super::spawn::disconnect_for_test(&session.state);
        let later = session.snapshot(handle, None, provider).unwrap().unwrap();
        assert_eq!(later.error.as_deref(), Some(expected));
    }

    #[test]
    fn key_input_reaches_the_cli_pty_as_encoded_bytes() {
        let directory = tempfile::tempdir().unwrap();
        let received = directory.path().join("received");
        let ready = directory.path().join("ready");
        let script = format!(
            "import os,sys,tty\ntty.setraw(0)\nopen({ready:?},'w').close()\ndata=os.read(0,1)\nopen({received:?},'wb').write(data)\n",
            ready = ready.to_string_lossy(),
            received = received.to_string_lossy(),
        );
        let core = Core::open_example(&directory.path().join("state"));
        let mut command = CommandBuilder::new("python3");
        command.args(["-c", &script]);
        let mut session =
            Session::spawn(command, core.weak.get().unwrap(), "python3", 80, 24).unwrap();
        let handle = "key-routing-test";
        session.handles.insert(
            handle.into(),
            Handle {
                scroll: 0,
                sequence: 0,
                seen: std::time::Instant::now(),
            },
        );
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(120);
        while !ready.exists() {
            assert!(
                std::time::Instant::now() < deadline,
                "CLI did not enter raw mode"
            );
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        session
            .input(
                handle,
                1,
                Input::Key {
                    event: KeyEvent::new(KeyCode::Char('t'), KeyModifiers::NONE),
                },
            )
            .unwrap();
        // The CLI creates the file before it writes the byte into it.
        while std::fs::metadata(&received).map_or(true, |file| file.len() == 0) {
            assert!(
                std::time::Instant::now() < deadline,
                "CLI received no PTY bytes"
            );
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        assert_eq!(std::fs::read(received).unwrap(), b"t");
    }
}
