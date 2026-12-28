use super::super::*;
use super::temporary::{self, Temporary};
use crate::lean::{process_tree, store};

struct PtyChild {
    master: Box<dyn MasterPty + Send>,
    child: Box<dyn portable_pty::Child + Send + Sync>,
    registration: Option<(std::sync::Weak<Core>, u32)>,
    marker: String,
    temporary: Temporary,
}

impl Session {
    /// Starts `command` in a new terminal that the daemon owns for as long
    /// as the session lives; views only attach to it.
    pub(crate) fn spawn(
        command: CommandBuilder,
        core: &std::sync::Weak<Core>,
        provider: &str,
        columns: u16,
        rows: u16,
    ) -> Result<Self> {
        let dimensions = size(columns, rows)?;
        let pty = spawn_child(command, core, provider, columns, rows)?;
        let state = new_state(&*pty.master, dimensions)?;
        Ok(Self {
            master: pty.master,
            child: pty.child,
            state,
            handles: HashMap::new(),
            pending_resize: None,
            registration: pty.registration,
            marker: pty.marker,
            temporary: Some(pty.temporary),
            exit_seen: None,
        })
    }
}

fn spawn_child(
    mut command: CommandBuilder,
    core: &std::sync::Weak<Core>,
    provider: &str,
    columns: u16,
    rows: u16,
) -> Result<PtyChild> {
    let state = core
        .upgrade()
        .map(|core| core.state.clone())
        .ok_or_else(|| invalid("daemon stopped"))?;
    let marker = process_tree::marker(&state);
    command.env(process_tree::MARKER, &marker);
    let temporary = Temporary::create(&state)?;
    command.env(temporary::VARIABLE, temporary.path());
    let pair = NativePtySystem::default()
        .openpty(pty_size(columns, rows))
        .map_err(invalid)?;
    let mut child = pair.slave.spawn_command(command).map_err(invalid)?;
    let registration = register_child(&mut child, core, provider)?;
    drop(pair.slave);
    Ok(PtyChild {
        master: pair.master,
        child,
        registration,
        marker,
        temporary,
    })
}

fn register_child(
    child: &mut Box<dyn portable_pty::Child + Send + Sync>,
    core: &std::sync::Weak<Core>,
    provider: &str,
) -> Result<Option<(std::sync::Weak<Core>, u32)>> {
    let Some(pid) = child.process_id() else {
        return Ok(None);
    };
    let Some(core) = core.upgrade() else {
        let _ = child.kill();
        return Err(invalid("daemon stopped"));
    };
    if let Err(error) = core.store.db().execute(
        "INSERT OR REPLACE INTO native_processes(pid,started_ms,provider) VALUES(?1,?2,?3)",
        rusqlite::params![pid, store::now_ms(), provider],
    ) {
        let _ = child.kill();
        let _ = child.wait();
        return Err(error.into());
    }
    Ok(Some((Arc::downgrade(&core), pid)))
}

fn new_state(master: &dyn MasterPty, dimensions: TerminalSize) -> Result<Arc<Mutex<State>>> {
    let writer = master.take_writer().map_err(invalid)?;
    let reader = master.try_clone_reader().map_err(invalid)?;
    let (tx, rx) = std::sync::mpsc::sync_channel::<Vec<u8>>(64);
    let state = Arc::new(Mutex::new(State {
        term: Terminal::new(
            dimensions,
            Arc::new(Config),
            "antislop",
            env!("CARGO_PKG_VERSION"),
            Box::new(Writer(tx)),
        ),
        revision: 1,
        error: None,
        output: std::time::Instant::now(),
        drained: false,
    }));
    start_writer(writer, rx, Arc::downgrade(&state));
    start_reader_thread(reader, Arc::downgrade(&state));
    Ok(state)
}

fn start_writer(
    mut writer: Box<dyn Write + Send>,
    rx: std::sync::mpsc::Receiver<Vec<u8>>,
    state: std::sync::Weak<Mutex<State>>,
) {
    std::thread::spawn(move || {
        while let Ok(bytes) = rx.recv() {
            if let Err(error) = writer.write_all(&bytes) {
                mark_disconnected(&state, Some(error.to_string()));
                break;
            }
        }
    });
}

fn start_reader_thread(reader: Box<dyn Read + Send>, state: std::sync::Weak<Mutex<State>>) {
    std::thread::spawn(move || read_terminal(reader, state));
}

fn read_terminal(mut reader: Box<dyn Read + Send>, state: std::sync::Weak<Mutex<State>>) {
    let mut buffer = [0; 8192];
    let mut filter = Filter::default();
    let mut graphemes = GraphemeStream::default();
    while let Some(count) = read_chunk(reader.as_mut(), &mut buffer) {
        let Some(shared) = state.upgrade() else {
            break;
        };
        if let Err(error) = update_terminal(&shared, &mut graphemes, &mut filter, &buffer[..count])
        {
            // The CLI is still alive and a reattach would reuse this session,
            // so this stays a visible error without the recovery marker.
            record_error(&state, error);
            mark_drained(&state);
            return;
        }
    }
    mark_disconnected(&state, None);
    mark_drained(&state);
}

/// Records that no more output will reach the screen.
fn mark_drained(state: &std::sync::Weak<Mutex<State>>) {
    if let Some(state) = state.upgrade() {
        state.lock().expect("terminal").drained = true;
    }
}

fn read_chunk(reader: &mut dyn Read, buffer: &mut [u8]) -> Option<usize> {
    match reader.read(buffer) {
        Ok(0) | Err(_) => None,
        Ok(count) => Some(count),
    }
}

fn update_terminal(
    state: &Arc<Mutex<State>>,
    graphemes: &mut GraphemeStream,
    filter: &mut Filter,
    bytes: &[u8],
) -> std::result::Result<(), String> {
    let mut state = state.lock().expect("terminal");
    graphemes
        .feed(&mut state.term, &filter.feed(bytes))
        .map_err(|error| error.to_string())?;
    state.revision = state.revision.wrapping_add(1);
    state.output = std::time::Instant::now();
    Ok(())
}

/// Records that the PTY was lost, with the marker views recover from.
fn mark_disconnected(state: &std::sync::Weak<Mutex<State>>, cause: Option<String>) {
    let marker = "native terminal disconnected; retry attachment";
    let error = match cause {
        Some(cause) => format!("{marker}: {cause}"),
        None => marker.into(),
    };
    record_error(state, error);
}

/// Stops the terminal with an error. The first one wins, and the revision bump
/// shows it to viewers that poll an otherwise unchanged screen.
fn record_error(state: &std::sync::Weak<Mutex<State>>, error: String) {
    if let Some(state) = state.upgrade() {
        let mut state = state.lock().expect("terminal");
        state.error.get_or_insert(error);
        state.revision = state.revision.wrapping_add(1);
    }
}

/// Runs the real reader loop over output supplied by the test.
#[cfg(test)]
pub(super) fn read_output_for_test(state: &Arc<Mutex<State>>, output: Vec<u8>) {
    read_terminal(
        Box::new(std::io::Cursor::new(output)),
        Arc::downgrade(state),
    );
}

/// Lets the last output of an exited CLI reach the screen only after `delay`,
/// as when the reader thread gets no processor time.
#[cfg(test)]
pub(crate) fn print_late_for_test(
    state: &Arc<Mutex<State>>,
    output: &'static str,
    delay: std::time::Duration,
) {
    let state = state.clone();
    while !state.lock().expect("terminal").drained {
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    state.lock().expect("terminal").drained = false;
    std::thread::spawn(move || {
        std::thread::sleep(delay);
        read_output_for_test(&state, output.into());
    });
}

#[cfg(test)]
pub(crate) fn disconnect_for_test(state: &Arc<Mutex<State>>) {
    mark_disconnected(&Arc::downgrade(state), None);
}

/// Runs the real writer thread against a PTY that rejects the write.
#[cfg(test)]
pub(super) fn fail_writer_for_test(state: &Arc<Mutex<State>>) {
    struct Broken;
    impl Write for Broken {
        fn write(&mut self, _: &[u8]) -> std::io::Result<usize> {
            Err(std::io::Error::other("injected write failure"))
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }
    let (tx, rx) = std::sync::mpsc::sync_channel(1);
    start_writer(Box::new(Broken), rx, Arc::downgrade(state));
    tx.send(vec![b'x']).expect("writer thread");
}
