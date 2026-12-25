use super::{Display, contains_bytes};
use crate::common::{cleanup_failure, retain_resources};
use portable_pty::{
    Child, CommandBuilder, ExitStatus, MasterPty, NativePtySystem, PtySize, PtySystem,
};
use std::io::{self, Read, Write};
use std::os::fd::AsRawFd;
use std::os::unix::fs::OpenOptionsExt;
use std::path::PathBuf;
use std::time::{Duration, Instant};

const DEADLINE: Duration = Duration::from_secs(120);
const QUERY: &[u8] = b"\x1b[?u";
const DA_QUERY: &[u8] = b"\x1b[c";

#[derive(Clone, Copy, Debug)]
pub enum Keyboard {
    Enhanced,
    Degraded,
}

impl Keyboard {
    fn response(self) -> &'static [u8] {
        match self {
            Self::Enhanced => b"\x1b[?1u\x1b[?1;2c",
            Self::Degraded => b"\x1b[?1;2c",
        }
    }
}

type TermiosRestored = Box<dyn Fn(&dyn MasterPty) -> bool>;

/// One controlling terminal and one frontend. All input is written to this
/// master. The passive display cannot send unsolicited answers to the child.
pub struct Foreground {
    child: Box<dyn Child + Send + Sync>,
    pty: portable_pty::PtyPair,
    reader: Box<dyn Read + Send>,
    writer: Box<dyn Write + Send>,
    pub display: Display,
    keyboard: Keyboard,
    response_sent: bool,
    input: Vec<u8>,
    read_sizes: Vec<usize>,
    log: PathBuf,
    restored: TermiosRestored,
    reaped: bool,
}

impl Foreground {
    pub fn spawn(
        command: CommandBuilder,
        cols: u16,
        rows: u16,
        keyboard: Keyboard,
        log: PathBuf,
    ) -> Self {
        let pty = NativePtySystem::default()
            .openpty(size(cols, rows))
            .unwrap();
        let baseline = pty
            .master
            .get_termios()
            .expect("master termios before spawn");
        let reader = pty.master.try_clone_reader().unwrap();
        let writer = pty.master.take_writer().unwrap();
        let child = pty.slave.spawn_command(command).unwrap();
        // Keep the slave alive for the post-exit termios probe. After the
        // frontend is reaped there is no more output, so drain by readiness.
        let restored = Box::new(move |master: &dyn MasterPty| {
            master
                .get_termios()
                .is_some_and(|termios| termios == baseline)
        });
        Self {
            child,
            pty,
            reader,
            writer,
            display: Display::new(cols, rows),
            keyboard,
            response_sent: false,
            input: Vec::new(),
            read_sizes: Vec::new(),
            log,
            restored,
            reaped: false,
        }
    }

    pub fn wait_for(&mut self, label: &str, mut seen: impl FnMut(&Display) -> bool) {
        let deadline = Instant::now() + DEADLINE;
        loop {
            self.receive(50);
            if seen(&self.display) {
                return;
            }
            if let Some(status) = self.child.try_wait().unwrap() {
                self.reaped = true;
                panic!(
                    "frontend exited while waiting for {label}: {status}; {}",
                    self.diagnostics()
                );
            }
            assert!(
                Instant::now() < deadline,
                "waiting for {label}; {}",
                self.diagnostics()
            );
        }
    }

    pub fn wait_text(&mut self, text: &str) -> (u16, u16) {
        self.wait_for(text, |display| display.find(text).is_some());
        self.display.find(text).unwrap()
    }

    /// Advance frames and PTY reads without sending input, so negative
    /// assertions can wait for real rendering to happen.
    /// Waits for `text` below the header, which repeats the session's subject.
    pub fn wait_body_text(&mut self, text: &str) -> (u16, u16) {
        const HEADER_ROWS: usize = 3;
        self.wait_for(text, |display| {
            display.find_from(HEADER_ROWS, text).is_some()
        });
        self.display.find_from(HEADER_ROWS, text).unwrap()
    }

    /// Bytes sent to the frontend that it has not read yet.
    pub fn unread_input(&self) -> usize {
        let tty = self.pty.master.tty_name().expect("frontend terminal");
        let slave = std::fs::OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NOCTTY | libc::O_NONBLOCK)
            .open(tty)
            .expect("open frontend terminal");
        let mut unread: libc::c_int = 0;
        // SAFETY: the descriptor is open and FIONREAD writes one int.
        let status = unsafe { libc::ioctl(slave.as_raw_fd(), libc::FIONREAD, &mut unread) };
        assert_eq!(status, 0, "{}", io::Error::last_os_error());
        usize::try_from(unread).unwrap()
    }

    fn wait_input_read(&mut self) {
        let deadline = Instant::now() + DEADLINE;
        while self.child.try_wait().unwrap().is_none() && self.unread_input() > 0 {
            self.receive(20);
            assert!(
                Instant::now() < deadline,
                "frontend never read its input; {}",
                self.diagnostics()
            );
        }
    }

    /// Waits until the frontend has read everything sent to it and its frame
    /// then stops changing for a quiet window. The window stays shorter than
    /// the frontend's one-second clock tick, so a settled frame is observed
    /// between ticks.
    pub fn settle(&mut self) {
        let quiet = Duration::from_millis(400);
        self.wait_input_read();
        let mut last_change = Instant::now();
        let mut last_text = String::new();
        self.wait_for("frame settles", |display| {
            let now = Instant::now();
            let text = display.text();
            if text != last_text {
                last_text = text;
                last_change = now;
            }
            now.duration_since(last_change) >= quiet
        });
    }

    pub fn pump_for(&mut self, total: Duration) {
        let deadline = Instant::now() + total;
        while Instant::now() < deadline {
            self.receive(20);
        }
    }

    pub fn key(&mut self, bytes: &[u8]) {
        self.input.extend_from_slice(bytes);
        self.writer.write_all(bytes).unwrap();
        self.writer.flush().unwrap();
    }

    pub fn paste(&mut self, text: &str) {
        assert!(!text.contains("\x1b[201~"), "paste includes its terminator");
        self.key(format!("\x1b[200~{text}\x1b[201~").as_bytes());
    }

    /// SGR mouse coordinates on the wire are one-based.
    pub fn mouse(&mut self, button: u8, x: u16, y: u16, pressed: bool) {
        let suffix = if pressed { 'M' } else { 'm' };
        self.key(format!("\x1b[<{button};{};{}{suffix}", x + 1, y + 1).as_bytes());
    }

    pub fn click(&mut self, x: u16, y: u16) {
        self.mouse(0, x, y, true);
        self.mouse(0, x, y, false);
    }

    pub fn resize(&mut self, cols: u16, rows: u16) {
        while self.receive(0) {}
        let size = size(cols, rows);
        self.pty.master.resize(size).unwrap();
        assert_eq!(self.pty.master.get_size().unwrap(), size);
        self.display.resize(cols, rows);
    }

    pub fn assert_active(&mut self) {
        self.wait_for(
            "first frame ends by hiding the cursor, or showing it in a text field",
            |display| {
                contains_bytes(&display.raw, b"\x1b[?25l")
                    || contains_bytes(&display.raw, b"\x1b[?25h")
            },
        );
        assert!(
            self.response_sent,
            "frontend did not request keyboard negotiation"
        );
        assert!(
            !(self.restored)(self.pty.master.as_ref()),
            "terminal never entered raw mode"
        );
        let active = self
            .pty
            .master
            .get_termios()
            .expect("master termios while active");
        assert_eq!(
            active.local_flags.bits() & (libc::ICANON | libc::ECHO | libc::ISIG),
            0,
            "terminal did not enter raw mode: {active:?}",
        );
        for mode in [1049, 2004, 1000, 1002, 1003, 1006, 1015] {
            self.assert_output(format!("\x1b[?{mode}h").as_bytes());
        }
        self.assert_output(b"\x1b[>1u");
    }

    pub fn assert_restored(&mut self) {
        let start = self.display.raw.len();
        let deadline = Instant::now() + DEADLINE;
        let status = loop {
            self.receive(50);
            if let Some(status) = self.child.try_wait().unwrap() {
                self.reaped = true;
                break status;
            }
            assert!(
                Instant::now() < deadline,
                "frontend did not exit; {}",
                self.diagnostics()
            );
        };
        while self.receive(0) {}
        assert!(
            status.success(),
            "frontend exit {status}; {}",
            self.diagnostics()
        );
        assert!(
            (self.restored)(self.pty.master.as_ref()),
            "frontend did not restore baseline termios; {}",
            self.diagnostics()
        );
        for mode in [1049, 2004, 1000, 1002, 1003, 1006, 1015] {
            self.assert_output_since(start, format!("\x1b[?{mode}l").as_bytes());
        }
        self.assert_output_since(start, b"\x1b[<1u");
        // Ratatui emits an extra Show only if the last active frame hid
        // the cursor. In either case the last wire state must be visible.
        let last_cursor_mode = self
            .display
            .raw
            .windows(6)
            .rfind(|bytes| bytes == b"\x1b[?25h" || bytes == b"\x1b[?25l");
        assert_eq!(
            last_cursor_mode,
            Some(b"\x1b[?25h".as_slice()),
            "{}",
            self.diagnostics()
        );
        assert!(self.display.cursor().2);
        eprintln!(
            "{:?} keyboard query {:?}, response {:?}; frontend reaped and termios restored",
            self.keyboard,
            [QUERY, DA_QUERY].concat(),
            self.keyboard.response()
        );
    }

    pub fn assert_output(&self, bytes: &[u8]) {
        self.assert_output_since(0, bytes);
    }

    fn assert_output_since(&self, start: usize, bytes: &[u8]) {
        assert!(
            contains_bytes(&self.display.raw[start..], bytes),
            "missing output {bytes:?}; {}",
            self.diagnostics()
        );
    }

    fn receive(&mut self, ms: i32) -> bool {
        let mut buffer = [0; 4096];
        let count = self.read_pty(ms, &mut buffer).expect("foreground PTY read");
        if count == 0 {
            return false;
        }
        self.read_sizes.push(count);
        self.display.feed(&buffer[..count]);
        if !self.response_sent
            && contains_bytes(&self.display.raw, QUERY)
            && contains_bytes(&self.display.raw, DA_QUERY)
        {
            self.key(self.keyboard.response());
            self.response_sent = true;
        }
        true
    }

    fn read_pty(&mut self, ms: i32, buffer: &mut [u8]) -> io::Result<usize> {
        let mut fd = libc::pollfd {
            fd: self.pty.master.as_raw_fd().unwrap(),
            events: libc::POLLIN,
            revents: 0,
        };
        loop {
            // SAFETY: fd is an initialized pollfd and the master remains alive.
            let ready = unsafe { libc::poll(&mut fd, 1, ms) };
            if ready == 0 {
                return Ok(0);
            }
            if ready > 0 {
                return self.reader.read(buffer);
            }
            let error = io::Error::last_os_error();
            if error.kind() != io::ErrorKind::Interrupted {
                return Err(error);
            }
        }
    }

    /// Abort a live frontend and confirm its wait status, preserving queued output.
    pub fn abort_and_reap(&mut self) -> io::Result<ExitStatus> {
        let status = match self.child.try_wait()? {
            Some(status) => status,
            None => {
                self.child.kill()?;
                self.wait_for_abort()?
            }
        };
        self.reaped = true;
        self.drain_capture()?;
        Ok(status)
    }

    fn wait_for_abort(&mut self) -> io::Result<ExitStatus> {
        // Darwin can keep the killed child in exit while its terminal output
        // is queued. Drain without decoding or sending another probe reply.
        let deadline = Instant::now() + DEADLINE;
        loop {
            if let Some(status) = self.child.try_wait()? {
                return Ok(status);
            }
            if Instant::now() >= deadline {
                return Err(io::Error::new(
                    io::ErrorKind::TimedOut,
                    "frontend did not reap",
                ));
            }
            self.capture_raw(50)?;
        }
    }

    fn drain_capture(&mut self) -> io::Result<()> {
        while self.capture_raw(0)? {}
        Ok(())
    }

    fn capture_raw(&mut self, ms: i32) -> io::Result<bool> {
        let mut buffer = [0; 4096];
        let count = self.read_pty(ms, &mut buffer)?;
        if count == 0 {
            return Ok(false);
        }
        self.read_sizes.push(count);
        self.display.raw.extend_from_slice(&buffer[..count]);
        Ok(true)
    }

    fn diagnostics(&self) -> String {
        format!(
            "platform={} keyboard={:?} capture={:?} input={:?} read sizes tail={:?}\n{}",
            std::env::consts::OS,
            self.keyboard,
            self.log,
            self.input,
            &self.read_sizes[self.read_sizes.len().saturating_sub(24)..],
            self.display.text(),
        )
    }
}

impl Drop for Foreground {
    fn drop(&mut self) {
        let mut errors = Vec::new();
        let cleanup = if self.reaped {
            self.drain_capture()
        } else {
            self.abort_and_reap().map(|_| ())
        };
        if let Err(error) = cleanup {
            errors.push(format!("stop or drain foreground: {error}"));
        }
        let reads = format!("{:?}", self.read_sizes);
        for (path, bytes) in [
            (self.log.clone(), self.display.raw.as_slice()),
            (self.log.with_extension("input.log"), self.input.as_slice()),
            (self.log.with_extension("reads.log"), reads.as_bytes()),
        ] {
            if let Err(error) = std::fs::write(&path, bytes) {
                errors.push(format!("write foreground capture {path:?}: {error}"));
            }
        }
        if !errors.is_empty() {
            let message = format!("foreground cleanup {:?}: {}", self.log, errors.join("\n"));
            if !self.reaped {
                retain_resources(self.log.parent().unwrap(), &message);
            }
            cleanup_failure(message);
        }
    }
}

fn size(cols: u16, rows: u16) -> PtySize {
    PtySize {
        cols,
        rows,
        pixel_width: 0,
        pixel_height: 0,
    }
}
