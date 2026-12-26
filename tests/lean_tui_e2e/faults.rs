//! Scoped daemon reply fault injection for the real frontend.
//!
//! Each case owns a fixture with a real daemon and launches real `antislop
//! chat` frontends on controlling PTYs. Between the daemon and the
//! frontends sits a test-owned Unix socket relay installed with the
//! rename-swap from `tests/bootstrap_replay.py`: after the fixture daemon is
//! ready, `core.sock` is renamed to an upstream path and the relay binds the
//! original derived path (`daemon::socket` is pure path derivation, so the
//! frontends need no changes). Every connection runs an accept-loop that
//! preserves multiple framed request/reply exchanges per reusable
//! connection, forwards request and response bytes verbatim, and gates
//! one-shot faults matched on the parsed envelope (`op` plus the named
//! client identity). The daemon's endpoint-restore only fires while its
//! socket path is missing, so the relay's listener stays the endpoint while
//! installed; the inode is asserted before every fault anyway.
//!
//! Original case: `UI-ED-006` (send failure, lost ACK retry idempotency and
//! late reply draft safety), variants `dropped-reply` and `delayed-reply`.
//! New gaps from the `UI-ED` unused sequence: `UI-ED-008` (scoped refusal
//! matching against named lease identities with transparent unrelated
//! traffic) and `UI-ED-009` (multi-frame reusable-connection correlation and
//! teardown without stray connections, daemon locks or child processes).
//! The real daemon restart of `UI-MO-004` stays on a separate direct
//! fixture and is deliberately not exercised here.
//!
//! No wire or protocol change is required: the request envelope already
//! carries the named client identity and the daemon already refuses
//! out-of-lease changes, so the relay only observes, forwards, holds, drops
//! and injects refusals in the daemon's `Response { error }` shape.

use crate::support::helpers::leave_autofocused_composer;
use crate::support::{Fixture, Foreground, Keyboard, cases};
use serde_json::{Value, json};
use std::io::{BufRead, BufReader, Write};
use std::os::unix::fs::MetadataExt;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

const DROPPED_TEXT: &str = "relay drop probe text";
const HELD_TEXT: &str = "relay hold probe text";
const LEASE_TEXT: &str = "relay lease claim probe";
const REFUSED_TEXT: &str = "relay scoped refusal probe";
const REFUSAL: &str = "fixture scoped refusal";
/// The identity of the test's own raw multi-frame connection client, kept
/// out of frontend identity discovery.
const RAW_CLIENT: &str = "fault-relay-raw";
pub(crate) const SEND_KEY: &[u8] = b"\x1b[13;5u";
const DEADLINE: Duration = Duration::from_secs(120);

cases! {
    ui_ed_006_dropped_reply => ("UI-ED-006", "dropped-reply", dropped_reply);
    ui_ed_006_delayed_reply => ("UI-ED-006", "delayed-reply", delayed_reply);
    ui_ed_008_scoped_refusal => ("UI-ED-008", "scoped-refusal", scoped_refusal);
    ui_ed_009_multi_frame_teardown => ("UI-ED-009", "multi-frame-teardown", multi_frame_teardown);
}

/// One observed exchange stage. `Request` arrives from a frontend,
/// `Upstream` after the real daemon produced its full reply (the durable
/// commit for a mutation is complete at that point), `Held`/`Released`
/// bracket a delayed reply, `Dropped` closes a connection without a reply,
/// and `Refused` answers a request from the relay without forwarding it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Phase {
    Request,
    Upstream,
    Held,
    Released,
    Dropped,
    Refused,
}

#[derive(Debug, Clone)]
pub(crate) struct Observation {
    pub(crate) phase: Phase,
    pub(crate) op: String,
    pub(crate) client: Option<String>,
    /// The raw request envelope, chunk frames already reassembled.
    pub(crate) request: Option<Value>,
    /// The raw response frames, chunk frames already reassembled.
    response: Option<Value>,
}

impl Observation {
    pub(crate) fn new(
        phase: Phase,
        op: &str,
        client: Option<&str>,
        request: Option<&[u8]>,
        response: Option<&[u8]>,
    ) -> Self {
        Self {
            phase,
            op: op.to_owned(),
            client: client.map(str::to_owned),
            request: request.and_then(|bytes| serde_json::from_slice(bytes).ok()),
            response: response.and_then(|bytes| serde_json::from_slice(bytes).ok()),
        }
    }

    fn response_contains(&self, text: &str) -> bool {
        self.response
            .as_ref()
            .is_some_and(|response| response.to_string().contains(text))
    }
}

/// The fault selector matches the parsed envelope: the wire operation plus
/// the named client identity (and nothing else, by design).
#[derive(Debug, Clone)]
pub(crate) struct Selector {
    pub(crate) op: Option<String>,
    pub(crate) client: Option<String>,
}

pub(crate) fn send_from(client: &str) -> Selector {
    Selector {
        op: Some("send".into()),
        client: Some(client.into()),
    }
}

impl Selector {
    fn matches(&self, op: &str, client: Option<&str>) -> bool {
        self.op.as_deref().is_none_or(|expected| expected == op)
            && self
                .client
                .as_deref()
                .is_none_or(|expected| Some(expected) == client)
    }
}

/// One-shot armed faults. Each is consumed only by the first matching
/// request, so unrelated operations and clients never exhaust a fault.
#[derive(Default)]
struct Controls {
    hold: Option<Selector>,
    drop: Option<Selector>,
    refuse: Option<(Selector, String)>,
}

impl Controls {
    fn take_hold(&mut self, op: &str, client: Option<&str>) -> bool {
        self.hold
            .as_ref()
            .is_some_and(|selector| selector.matches(op, client))
            .then(|| self.hold = None)
            .is_some()
    }

    fn take_drop(&mut self, op: &str, client: Option<&str>) -> bool {
        self.drop
            .as_ref()
            .is_some_and(|selector| selector.matches(op, client))
            .then(|| self.drop = None)
            .is_some()
    }

    fn take_refusal(&mut self, op: &str, client: Option<&str>) -> Option<String> {
        let (selector, message) = self.refuse.as_ref()?.clone();
        selector.matches(op, client).then(|| {
            self.refuse = None;
            message
        })
    }
}

/// A test-owned Unix socket relay in front of the fixture daemon. It
/// preserves framing and bytes per connection, forwards multiple framed
/// exchanges per reusable connection, and reports every request and upstream
/// result on an observation channel the test polls.
pub(crate) struct Relay {
    pub(crate) socket: PathBuf,
    upstream: PathBuf,
    daemon_inode: u64,
    relay_inode: u64,
    controls: Arc<Mutex<Controls>>,
    released: Arc<AtomicBool>,
    stop: Arc<AtomicBool>,
    observations: Arc<Mutex<Vec<Observation>>>,
    accept: Option<thread::JoinHandle<()>>,
    restored: bool,
}

impl Relay {
    /// Rename the daemon's socket aside and bind the relay at the original
    /// derived path. The daemon's endpoint-restore only rebinds while its
    /// path is missing, so the relay stays the endpoint while installed.
    pub(crate) fn install(state: &Path) -> Self {
        let socket = antislop::lean::daemon::socket(state);
        let daemon_inode = std::fs::metadata(&socket).expect("daemon socket").ino();
        let upstream = state.join("core.sock.upstream");
        std::fs::rename(&socket, &upstream).expect("rename daemon socket aside");
        let listener = UnixListener::bind(&socket).expect("bind relay endpoint");
        let relay_inode = std::fs::metadata(&socket).expect("relay socket").ino();
        listener.set_nonblocking(true).expect("nonblocking relay");
        let controls = Arc::new(Mutex::new(Controls::default()));
        let released = Arc::new(AtomicBool::new(false));
        let stop = Arc::new(AtomicBool::new(false));
        let observations: Arc<Mutex<Vec<Observation>>> = Arc::new(Mutex::new(Vec::new()));
        let accept = {
            let (upstream, controls, released, stop, observations) = (
                upstream.clone(),
                Arc::clone(&controls),
                Arc::clone(&released),
                Arc::clone(&stop),
                Arc::clone(&observations),
            );
            thread::spawn(move || {
                while !stop.load(Ordering::SeqCst) {
                    match listener.accept() {
                        Ok((downstream, _)) => {
                            // An accepted socket inherits the listener's
                            // nonblocking flag on macOS; the per-connection
                            // loop is blocking by design.
                            downstream
                                .set_nonblocking(false)
                                .expect("blocking connection");
                            let (upstream, controls, released, observations) = (
                                upstream.clone(),
                                Arc::clone(&controls),
                                Arc::clone(&released),
                                Arc::clone(&observations),
                            );
                            thread::spawn(move || {
                                serve(downstream, &upstream, &controls, &released, &observations)
                            });
                        }
                        Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                            thread::sleep(Duration::from_millis(2));
                        }
                        Err(_) => break,
                    }
                }
            })
        };
        Self {
            socket,
            upstream,
            daemon_inode,
            relay_inode,
            controls,
            released,
            stop,
            observations,
            accept: Some(accept),
            restored: false,
        }
    }

    /// Stop listening, unbind the relay and rename the daemon's socket back
    /// so the original endpoint owns the path again. The fixture stop then
    /// proves the socket, the state lock and all owned children are gone.
    pub(crate) fn stop(&mut self) {
        if self.restored {
            return;
        }
        self.restored = true;
        self.stop.store(true, Ordering::SeqCst);
        // Let any held reply proceed so no worker outlives the relay.
        self.release();
        if let Some(accept) = self.accept.take() {
            let _ = accept.join();
        }
        let metadata = std::fs::symlink_metadata(&self.socket).ok();
        if let Some(metadata) = metadata {
            assert_eq!(
                metadata.ino(),
                self.relay_inode,
                "the relay endpoint was replaced while installed"
            );
            std::fs::remove_file(&self.socket).expect("unbind relay endpoint");
        }
        std::fs::rename(&self.upstream, &self.socket).expect("restore daemon endpoint");
        assert_eq!(
            std::fs::metadata(&self.socket)
                .expect("restored socket")
                .ino(),
            self.daemon_inode,
            "the daemon's original socket must own the path after teardown"
        );
    }

    /// Assert the relay still owns the endpoint inode. The daemon restores
    /// its endpoint only while the path is missing; this guards the fault
    /// window against any replacement before a fault is armed.
    fn assert_endpoint(&self) {
        assert_eq!(
            std::fs::symlink_metadata(&self.socket)
                .expect("relay endpoint")
                .ino(),
            self.relay_inode,
            "the relay must own the endpoint before a fault is armed"
        );
    }

    pub(crate) fn hold_next(&self, selector: Selector) {
        self.assert_endpoint();
        self.controls.lock().unwrap().hold = Some(selector);
    }

    pub(crate) fn drop_next(&self, selector: Selector) {
        self.assert_endpoint();
        self.controls.lock().unwrap().drop = Some(selector);
    }

    pub(crate) fn refuse_next(&self, selector: Selector, message: &str) {
        self.assert_endpoint();
        self.controls.lock().unwrap().refuse = Some((selector, message.to_owned()));
    }

    pub(crate) fn release(&self) {
        self.released.store(true, Ordering::SeqCst);
    }

    pub(crate) fn snapshot(&self) -> Vec<Observation> {
        self.observations.lock().unwrap().clone()
    }

    /// The observation index a later wait must start after, so a wait never
    /// matches an observation that predates the action being proven.
    pub(crate) fn mark(&self) -> usize {
        self.observations.lock().unwrap().len()
    }

    pub(crate) fn wait_from(
        &self,
        from: usize,
        label: &str,
        predicate: impl Fn(&Observation) -> bool,
    ) -> Observation {
        let deadline = Instant::now() + DEADLINE;
        loop {
            let snapshot = self.snapshot();
            if let Some(found) = snapshot[from.min(snapshot.len())..]
                .iter()
                .rev()
                .find(|observation| predicate(observation))
                .cloned()
            {
                return found;
            }
            assert!(
                Instant::now() < deadline,
                "timed out waiting for {label}; observations: {snapshot:#?}"
            );
            thread::sleep(Duration::from_millis(5));
        }
    }

    /// Frontend identities in first-seen order, excluding the test's own
    /// raw connection client and the unnamed control client.
    fn named_clients(&self) -> Vec<String> {
        let mut clients = Vec::new();
        for observation in self.snapshot() {
            if let Some(client) = observation.client.filter(|client| client != RAW_CLIENT)
                && !clients.contains(&client)
            {
                clients.push(client);
            }
        }
        clients
    }

    pub(crate) fn wait_clients(&self, count: usize) -> Vec<String> {
        let deadline = Instant::now() + DEADLINE;
        loop {
            let clients = self.named_clients();
            if clients.len() >= count {
                return clients;
            }
            assert!(
                Instant::now() < deadline,
                "only {clients:?} named clients observed, waiting for {count}"
            );
            thread::sleep(Duration::from_millis(5));
        }
    }
}

impl Drop for Relay {
    fn drop(&mut self) {
        self.restored = true;
        self.stop.store(true, Ordering::SeqCst);
        self.release();
        if let Some(accept) = self.accept.take() {
            let _ = accept.join();
        }
        // Panic paths keep whatever endpoint state exists; the quiet restore
        // only runs when nothing else already owns the path.
        if std::fs::symlink_metadata(&self.socket)
            .is_ok_and(|metadata| metadata.ino() == self.relay_inode)
        {
            let _ = std::fs::remove_file(&self.socket);
            let _ = std::fs::rename(&self.upstream, &self.socket);
        }
    }
}

/// One connection's accept loop: sequential framed exchanges until the
/// frontend closes, each request forwarded byte-preserving to a fresh
/// upstream connection whose complete reply is read first (the durable
/// commit for a mutation), then gated.
fn serve(
    downstream: UnixStream,
    upstream: &Path,
    controls: &Mutex<Controls>,
    released: &AtomicBool,
    observations: &Mutex<Vec<Observation>>,
) {
    let Ok(mut writer) = downstream.try_clone() else {
        return;
    };
    let mut reader = BufReader::new(downstream);
    while let Ok(Some(bytes)) = read_message(&mut reader) {
        let envelope: Value = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
        let op = envelope["request"]["op"].as_str().unwrap_or_default();
        let client = envelope["client"].as_str();
        record(
            observations,
            Observation::new(Phase::Request, op, client, Some(&bytes), None),
        );
        if let Some(message) = controls.lock().unwrap().take_refusal(op, client) {
            let refusal = json!({"data": Value::Null, "error": message});
            record(
                observations,
                Observation::new(
                    Phase::Refused,
                    op,
                    client,
                    None,
                    Some(&serde_json::to_vec(&refusal).unwrap()),
                ),
            );
            if write_message(&mut writer, &refusal).is_err() {
                break;
            }
            continue;
        }
        let response = forward(&bytes, upstream);
        match &response {
            Ok(bytes) => record(
                observations,
                Observation::new(Phase::Upstream, op, client, None, Some(bytes)),
            ),
            Err(_) => {
                // An unusable upstream connection ends this connection.
                break;
            }
        }
        let Ok(response) = response else {
            break;
        };
        if controls.lock().unwrap().take_hold(op, client) {
            record(
                observations,
                Observation::new(Phase::Held, op, client, None, None),
            );
            while !released.load(Ordering::SeqCst) {
                thread::sleep(Duration::from_millis(5));
            }
            released.store(false, Ordering::SeqCst);
            record(
                observations,
                Observation::new(Phase::Released, op, client, None, None),
            );
        }
        if controls.lock().unwrap().take_drop(op, client) {
            record(
                observations,
                Observation::new(Phase::Dropped, op, client, None, None),
            );
            break; // close the connection without ever answering
        }
        if writer
            .write_all(&response)
            .and_then(|()| writer.flush())
            .is_err()
        {
            break;
        }
    }
}

fn forward(request: &[u8], upstream: &Path) -> std::io::Result<Vec<u8>> {
    let mut upstream = UnixStream::connect(upstream)?;
    upstream.write_all(request)?;
    upstream.flush()?;
    read_message(&mut BufReader::new(upstream))?
        .ok_or_else(|| std::io::Error::other("upstream closed without a reply"))
}

fn record(observations: &Mutex<Vec<Observation>>, observation: Observation) {
    observations.lock().unwrap().push(observation);
}

fn write_message(writer: &mut UnixStream, value: &Value) -> std::io::Result<()> {
    let mut frame = serde_json::to_vec(value)?;
    frame.push(b'\n');
    writer.write_all(&frame)?;
    writer.flush()
}

/// Read one complete transport message, byte-preserving and chunk-aware,
/// the same framing contract as `transport::read`.
fn read_message(reader: &mut impl BufRead) -> std::io::Result<Option<Vec<u8>>> {
    let mut message = Vec::new();
    loop {
        let mut frame = Vec::new();
        if reader.read_until(b'\n', &mut frame)? == 0 {
            break;
        }
        let done = serde_json::from_slice::<Value>(&frame)
            .ok()
            .is_none_or(|value| {
                value
                    .get("antislop_chunk")
                    .is_none_or(|chunk| chunk["done"] == true)
            });
        message.extend_from_slice(&frame);
        if done {
            break;
        }
    }
    Ok((!message.is_empty()).then_some(message))
}

/// Launch one real frontend and wait for it to attach visibly.
pub(crate) fn attach(fixture: &mut Fixture) -> Foreground {
    let mut tui = fixture.foreground(140, 40, Keyboard::Enhanced);
    leave_autofocused_composer(&mut tui);
    tui
}

pub(crate) fn focus_composer(tui: &mut Foreground) {
    let (x, y) = tui.wait_text("i type");
    tui.click(x, y);
}

pub(crate) fn send_from_composer(tui: &mut Foreground, text: &str) {
    tui.paste(text);
    tui.wait_text(text);
    tui.key(SEND_KEY);
}

pub(crate) fn is_request<'a>(op: &'a str, client: &'a str) -> impl Fn(&Observation) -> bool + 'a {
    move |observation: &Observation| {
        observation.phase == Phase::Request
            && observation.op == op
            && observation.client.as_deref() == Some(client)
    }
}

pub(crate) fn is_upstream<'a>(op: &'a str, client: &'a str) -> impl Fn(&Observation) -> bool + 'a {
    move |observation: &Observation| {
        observation.phase == Phase::Upstream
            && observation.op == op
            && observation.client.as_deref() == Some(client)
            && observation
                .response
                .as_ref()
                .is_some_and(|response| response["error"].is_null())
    }
}

fn send_operations(relay: &Relay, client: &str) -> Vec<Option<String>> {
    relay
        .snapshot()
        .iter()
        .filter(|observation| observation.phase == Phase::Request && observation.op == "send")
        .filter(|observation| observation.client.as_deref() == Some(client))
        .map(|observation| {
            observation.request.as_ref().and_then(|request| {
                request["request"]["operation_id"]
                    .as_str()
                    .map(str::to_owned)
            })
        })
        .collect()
}

/// Issue framed exchanges on one connection and return the correlated
/// replies in order, the raw counterpart of a reusable session connection.
fn raw_exchange(socket: &Path, protocol: u64, requests: &[Value]) -> Vec<Value> {
    let mut stream = UnixStream::connect(socket).unwrap();
    let mut reader = BufReader::new(stream.try_clone().unwrap());
    let mut replies = Vec::new();
    for request in requests {
        let envelope = json!({"protocol": protocol, "request": request, "client": RAW_CLIENT});
        stream
            .write_all(serde_json::to_vec(&envelope).unwrap().as_slice())
            .unwrap();
        stream.write_all(b"\n").unwrap();
        stream.flush().unwrap();
        let mut line = Vec::new();
        assert_ne!(
            reader.read_until(b'\n', &mut line).unwrap(),
            0,
            "the daemon closed before the correlated reply for {request}"
        );
        replies.push(serde_json::from_slice::<Value>(&line).unwrap());
    }
    replies
}

fn protocol_version() -> u64 {
    antislop::lean::daemon::version_info()["protocol"]
        .as_u64()
        .expect("protocol version")
}

/// UI-ED-006 `dropped-reply`: the relay drops one send reply after the real
/// daemon committed it. The frontend surfaces the raw error and preserves
/// the draft; the idempotent retry reuses the correlation id and never
/// duplicates the message. A later multi-frame exchange on one connection
/// keeps replying in order.
fn dropped_reply() {
    let mut fixture = Fixture::new(|_, _| {});
    let mut relay = Relay::install(&fixture.state);
    let mut tui = attach(&mut fixture);
    let client = relay.wait_clients(1).remove(0);
    eprintln!("dropped-reply: frontend named client {client}");

    focus_composer(&mut tui);
    relay.drop_next(send_from(&client));
    let mark = relay.mark();
    send_from_composer(&mut tui, DROPPED_TEXT);

    let dropped = relay.wait_from(mark, "the dropped send reply", |observation| {
        observation.phase == Phase::Dropped && observation.op == "send"
    });
    assert_eq!(dropped.client.as_deref(), Some(client.as_str()));
    assert_eq!(
        fixture.sent_count(DROPPED_TEXT),
        1,
        "the daemon must commit the message before the relay drops its reply"
    );
    tui.wait_text("(draft restored)");
    assert_eq!(
        fixture.sent_count(DROPPED_TEXT),
        1,
        "the lost reply must not roll back the committed message"
    );

    // Retry with the restored draft: same correlation, same committed text.
    let retry_mark = relay.mark();
    tui.key(SEND_KEY);
    let retried = relay.wait_from(
        retry_mark,
        "the retried send request",
        is_request("send", &client),
    );
    let operation = retried
        .request
        .as_ref()
        .and_then(|request| {
            request["request"]["operation_id"]
                .as_str()
                .map(str::to_owned)
        })
        .expect("the retry carries an operation id");
    let operations = send_operations(&relay, &client);
    assert_eq!(
        operations,
        vec![Some(operation.clone()), Some(operation.clone())],
        "exactly the dropped send and its retry, sharing one correlation id"
    );
    relay.wait_from(
        retry_mark,
        "the retried send acknowledgement",
        is_upstream("send", &client),
    );
    assert_eq!(
        fixture.sent_count(DROPPED_TEXT),
        1,
        "the idempotent retry must not duplicate the committed message"
    );

    // Correlation survives on subsequent exchanges: several framed
    // requests on one connection answer in order.
    let protocol = protocol_version();
    let replies = raw_exchange(
        &relay.socket,
        protocol,
        &[json!({"op": "identity"}), json!({"op": "conversations"})],
    );
    assert!(replies[0]["error"].is_null(), "identity reply: {replies:?}");
    assert!(
        replies[1]["error"].is_null(),
        "conversations reply: {replies:?}"
    );
    let conversations: Vec<String> = replies[1]["data"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|entry| entry["id"].as_str().map(str::to_owned))
        .collect();
    assert!(
        conversations.contains(&fixture.conversation),
        "the ordered second reply must correlate: {conversations:?}"
    );

    drop(tui);
    relay.stop();
    fixture.stop();
    eprintln!("dropped-reply: draft restored, retry correlated by {operation}, no duplicate");
}

/// UI-ED-006 `delayed-reply`: two real frontends attach as two named
/// clients. The relay holds one frontend's send reply after the daemon
/// committed it; the other frontend's unrelated events polling flows through
/// during the hold and renders the committed message. Releasing the reply
/// lets the first frontend complete the send without an error.
fn delayed_reply() {
    let mut fixture = Fixture::new(|_, _| {});
    let mut relay = Relay::install(&fixture.state);
    let mut first = attach(&mut fixture);
    let first_client = relay.wait_clients(1).remove(0);
    let mut second = attach(&mut fixture);
    let clients = relay.wait_clients(2);
    let second_client = clients.last().cloned().unwrap();
    assert_ne!(
        first_client, second_client,
        "each frontend must present its own named identity"
    );
    eprintln!("delayed-reply: named clients {first_client:?} and {second_client:?}");

    focus_composer(&mut first);
    relay.hold_next(send_from(&first_client));
    let mark = relay.mark();
    send_from_composer(&mut first, HELD_TEXT);

    relay.wait_from(
        mark,
        "the held send reply after upstream commit",
        |observation| observation.phase == Phase::Held && observation.op == "send",
    );
    assert_eq!(
        fixture.sent_count(HELD_TEXT),
        1,
        "the send must be committed upstream while its reply is held"
    );
    let held_at = relay
        .snapshot()
        .iter()
        .position(|observation| observation.phase == Phase::Held)
        .expect("held observation");

    // Unrelated polling from the second named client flows through during
    // the hold and visibly renders the committed message.
    second.wait_text(HELD_TEXT);
    relay.wait_from(
        held_at + 1,
        "the second client's events poll delivering the committed message during the hold",
        |observation| {
            observation.phase == Phase::Upstream
                && observation.op == "events"
                && observation.client.as_deref() == Some(second_client.as_str())
                && observation.response_contains(HELD_TEXT)
        },
    );

    relay.release();
    let release_mark = relay.mark();
    relay.wait_from(release_mark, "the released send reply", |observation| {
        observation.phase == Phase::Released
    });

    // The released acknowledgement completes the send without an error: the
    // frontend leaves the chat surface for the acknowledged session view and
    // never restores a draft.
    first.wait_text("SESSION TASKS");
    assert_eq!(
        relay.snapshot()[release_mark..]
            .iter()
            .filter(|observation| observation.phase == Phase::Dropped)
            .count(),
        0,
        "the released reply must be delivered, not dropped"
    );

    drop(second);
    drop(first);
    relay.stop();
    fixture.stop();
    eprintln!(
        "delayed-reply: held reply released after the second client observed the committed event"
    );
}

/// UI-ED-008 `scoped-refusal`: a refusal armed for one named client's `send`
/// is answered by the relay in the daemon's `Response { error }` shape and
/// never reaches the daemon. The same operation from the other named client
/// passes through transparently while the refusal is armed, the refused
/// client's unrelated polling flows on, and the one-shot refusal lets the
/// matching client's next exchange reach the real daemon.
fn scoped_refusal() {
    let mut fixture = Fixture::new(|_, _| {});
    let mut relay = Relay::install(&fixture.state);
    let mut first = attach(&mut fixture);
    let first_client = relay.wait_clients(1).remove(0);
    let mut second = attach(&mut fixture);
    let second_client = relay.wait_clients(2).remove(1);
    assert_ne!(first_client, second_client);
    eprintln!("scoped-refusal: named clients {first_client:?} and {second_client:?}");

    // Arm a refusal for the second client's send only.
    relay.refuse_next(send_from(&second_client), REFUSAL);
    let mark = relay.mark();

    // Transparent while armed: the same operation from the other named
    // client reaches the real daemon and is acknowledged.
    focus_composer(&mut first);
    send_from_composer(&mut first, LEASE_TEXT);
    relay.wait_from(
        mark,
        "the lease-claiming send",
        is_request("send", &first_client),
    );
    relay.wait_from(
        mark,
        "the lease-claiming acknowledgement",
        is_upstream("send", &first_client),
    );
    assert_eq!(fixture.sent_count(LEASE_TEXT), 1);

    // The refusal answers the matching client and never crosses upstream.
    focus_composer(&mut second);
    send_from_composer(&mut second, REFUSED_TEXT);
    let refused = relay.wait_from(mark, "the scoped refusal", |observation| {
        observation.phase == Phase::Refused && observation.op == "send"
    });
    assert_eq!(refused.client.as_deref(), Some(second_client.as_str()));
    assert!(refused.response_contains(REFUSAL));
    second.wait_text(REFUSAL);
    assert_eq!(
        fixture.sent_count(REFUSED_TEXT),
        0,
        "a scoped refusal must never reach the daemon"
    );
    assert!(
        relay.snapshot()[mark..]
            .iter()
            .all(|observation| !(observation.phase == Phase::Upstream
                && observation.op == "send"
                && observation.client.as_deref() == Some(second_client.as_str()))),
        "the refused send must never be forwarded upstream: {:#?}",
        relay.snapshot()
    );

    // Unrelated traffic stays transparent for the refusal's own client: its
    // events polling keeps flowing while the refusal is armed.
    relay.wait_from(mark, "the refusal target's events polling", |observation| {
        observation.phase == Phase::Request
            && observation.op == "events"
            && observation.client.as_deref() == Some(second_client.as_str())
    });

    // One-shot consumed: the refused client's retry reaches the real daemon,
    // which answers its own lease refusal for the watching frontend.
    let retry_mark = relay.mark();
    second.key(SEND_KEY);
    relay.wait_from(
        retry_mark,
        "the post-refusal send reaching the daemon",
        is_request("send", &second_client),
    );
    let forwarded = relay.wait_from(
        retry_mark,
        "the real daemon's answer to the retry",
        |observation| {
            observation.phase == Phase::Upstream
                && observation.op == "send"
                && observation.client.as_deref() == Some(second_client.as_str())
        },
    );
    assert!(
        forwarded
            .response
            .as_ref()
            .and_then(|response| response["error"].as_str())
            .is_some_and(|error| error.contains("another frontend controls")),
        "the retry must receive the daemon's real lease refusal: {forwarded:?}"
    );
    second.wait_text("another frontend controls");
    assert_eq!(fixture.sent_count(REFUSED_TEXT), 0);

    drop(second);
    drop(first);
    relay.stop();
    fixture.stop();
    eprintln!("scoped-refusal: injected refusal stayed on the matching named client");
}

/// UI-ED-009 `multi-frame-teardown`: one raw connection carries several
/// framed exchanges with ordered correlated replies, then teardown restores
/// the daemon's original endpoint inode, leaves the unbound relay observing
/// nothing, and the fixture stop proves no stray socket, daemon lock or
/// child process remains.
fn multi_frame_teardown() {
    let mut fixture = Fixture::new(|_, _| {});
    let mut relay = Relay::install(&fixture.state);
    let tui = attach(&mut fixture);
    relay.wait_clients(1);

    let protocol = protocol_version();
    let requests = [
        json!({"op": "identity"}),
        json!({"op": "conversations"}),
        json!({"op": "identity"}),
    ];
    let replies = raw_exchange(&relay.socket, protocol, &requests);
    for reply in &replies {
        assert!(reply["error"].is_null(), "raw reply: {reply}");
    }
    let conversations: Vec<String> = replies[1]["data"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|entry| entry["id"].as_str().map(str::to_owned))
        .collect();
    assert!(
        conversations.contains(&fixture.conversation),
        "the second exchange on the connection must correlate: {conversations:?}"
    );
    let raw_requests = |relay: &Relay| {
        let observations = relay.snapshot();
        let raw = observations.iter().filter(|observation| {
            observation.phase == Phase::Request && observation.client.as_deref() == Some(RAW_CLIENT)
        });
        raw.count()
    };
    assert_eq!(
        raw_requests(&relay),
        requests.len(),
        "every frame on the reusable connection must be observed and forwarded"
    );

    drop(tui);
    relay.stop();

    // After teardown a fresh connection reaches the real daemon again and
    // the unbound relay does not see it. Requests the closed frontend had
    // already sent through the relay may still finish.
    let replies = raw_exchange(&relay.socket, protocol, &[json!({"op": "identity"})]);
    assert!(
        replies[0]["error"].is_null(),
        "post-teardown identity: {replies:?}"
    );
    assert_eq!(
        raw_requests(&relay),
        requests.len(),
        "the unbound relay must not observe a new connection"
    );
    fixture.stop();
    eprintln!(
        "multi-frame-teardown: {} correlated frames on one connection; clean teardown",
        requests.len()
    );
}
