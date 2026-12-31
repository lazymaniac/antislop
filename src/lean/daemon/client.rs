use super::*;
use crate::lean::daemon::{ControlRequest, HistoryRequest, SessionRequest};
mod launch;
mod patience;
use launch::{spawn_daemon, wait_for_daemon};
use patience::{Limits, Patience};

/// A frontend's handle on the project's daemon.
#[derive(Clone)]
pub struct Client {
    socket: PathBuf,
    state: PathBuf,
    /// Something the user should know about the daemon they reached.
    pub notice: Option<String>,
    /// Project, configuration and state, to start the daemon again if it
    /// dies under a frontend that is following events.
    origin: Option<(PathBuf, PathBuf, PathBuf, PathBuf)>,
    /// This frontend's identity, shared by its clones; a named frontend
    /// steers a conversation alone while it follows events.
    identity: Option<String>,
    launch_path: Option<std::ffi::OsString>,
}

impl Client {
    /// A handle on a daemon already serving `state`.
    pub fn at(state: &Path) -> Self {
        Self {
            socket: socket(state),
            state: state.to_owned(),
            notice: None,
            origin: None,
            identity: None,
            launch_path: None,
        }
    }

    /// This handle, named as one frontend: the first named frontend to
    /// change a conversation steers it, the others watch.
    pub fn named(mut self) -> Self {
        self.identity = Some(crate::id());
        self
    }

    /// Adds something the user should be told once connected.
    pub(in crate::lean) fn add_notice(&mut self, notice: Option<String>) {
        if let Some(notice) = notice {
            self.notice = Some(match self.notice.take() {
                Some(earlier) => format!("{earlier}\n{notice}"),
                None => notice,
            });
        }
    }

    /// The state directory this daemon serves, including custom `--state` paths.
    pub fn state_dir(&self) -> &Path {
        &self.state
    }

    /// The frontend binary selected for launches and reconnects.
    pub(in crate::lean) fn frontend_binary(&self) -> Result<PathBuf> {
        match &self.origin {
            Some((_, _, _, executable)) => Ok(executable.clone()),
            None => Ok(std::env::current_exe()?),
        }
    }

    /// Stops the daemon and waits for it to release its state lock.
    /// With force, running agents are cancelled before the daemon exits.
    /// A daemon that is still starting is stopped once it answers.
    /// Returns false if none is running; never creates state or starts a daemon.
    pub fn stop(state: &Path, force: bool) -> Result<bool> {
        let Some((state, client)) = stop_client(state)? else {
            return Ok(false);
        };
        send_stop(&client, &state, force, DAEMON_START)
    }

    /// Connects to the project's daemon, starting it (or replacing an idle one
    /// from another build or configuration) as needed. For the same project
    /// and configuration path, a busy daemon keeps the build and configuration
    /// its work started with; the frontend reconnects and explains the delay.
    pub fn connect(project: &Path, config: &Path, state: &Path, executable: &Path) -> Result<Self> {
        let limits = Limits::new(ENDPOINT_RESTORE);
        let (mut client, config, executable) = prepare_client(project, config, state, executable)?;
        if reuse_existing(&mut client, project, &config, state, &executable)? {
            return Ok(client);
        }
        if state_locked(state)? {
            // A live daemon whose endpoint vanished restores it within seconds;
            // a new daemon could only fail on the lock it holds.
            wait_for_endpoint(&client, state, limits)?;
            if reuse_existing(&mut client, project, &config, state, &executable)? {
                return Ok(client);
            }
        }
        clear_stopped(state)?;
        let mut child = spawn_daemon(
            project,
            &config,
            state,
            executable,
            client.launch_path.as_deref(),
        )?;
        let limits = Limits {
            quiet: DAEMON_START,
            ..limits
        };
        wait_for_daemon(&client, &mut child, state, limits)?;
        Ok(client)
    }

    /// One request. Following events survives a daemon that died: the
    /// daemon is started again (and picks up the work) and the request,
    /// which changes nothing, is repeated once.
    pub fn call(&self, request: &Request) -> Result<Value> {
        let result = self.call_once(request);
        match (result, &self.origin) {
            (Err(failure), Some((project, config, state, executable)))
                // State the user deleted stays deleted.
                if matches!(request, Request::History(crate::lean::daemon::HistoryRequest::Events { .. }) | Request::History(crate::lean::daemon::HistoryRequest::EventsPaged { .. }))
                    && lost(&failure.error)
                    && state.join("core.db").exists()
                    && !state.join("stopped").exists() =>
            {
                Self::connect(project, config, state, executable)?;
                self.call_once(request).map_err(|failure| failure.error)
            }
            (result, _) => result.map_err(|failure| failure.error),
        }
    }

    /// The second return value indicates a missing or invalid acknowledgement
    /// after the request may have reached the daemon.
    pub(in crate::lean) fn submit_session_action(
        &self,
        conversation: String,
        action: SessionActionKind,
    ) -> (SessionActionResult, bool) {
        let reply = self
            .call_once(&Request::Session(SessionRequest::SessionAction {
                conversation,
                action,
            }))
            .and_then(|value| {
                serde_json::from_value(value)
                    .map_err(|error| RequestFailure::uncertain(error.into()))
            });
        match reply {
            Ok(result) => (result, false),
            Err(failure) => (
                SessionActionResult::Failed {
                    details: failure.error.to_string(),
                },
                failure.delivery_uncertain,
            ),
        }
    }

    /// One request that acts. The flag says that its reply was lost, so the
    /// daemon may have acted on it.
    pub(in crate::lean) fn call_reporting_loss(
        &self,
        request: &Request,
    ) -> std::result::Result<Value, (String, bool)> {
        let reply = self.call_once(request);
        reply.map_err(|failure| (failure.error.to_string(), failure.delivery_uncertain))
    }

    /// Keep delivery certainty when the approval reply is lost.
    pub(in crate::lean) fn submit_approval_answer(
        &self,
        conversation: String,
        request: String,
        operation_id: String,
        choice: String,
    ) -> (std::result::Result<(), String>, bool) {
        let request = Request::Conversation(ConversationRequest::AnswerApproval {
            conversation,
            request,
            operation_id: Some(operation_id),
            choice,
        });
        match self.call_reporting_loss(&request) {
            Ok(_) => (Ok(()), false),
            Err((reason, lost)) => (Err(reason), lost),
        }
    }

    /// Opens one authenticated connection for a sequence of bounded session
    /// reads. Every request still carries this client's identity and is
    /// authorized by the daemon independently.
    pub(crate) fn open_reusable_connection(&self) -> Result<SessionConnection> {
        let stream = self.dial().map_err(|failure| failure.error)?;
        stream.set_read_timeout(Some(Duration::from_secs(10)))?;
        stream.set_write_timeout(Some(Duration::from_secs(5)))?;
        Ok(SessionConnection {
            reader: BufReader::new(stream),
            identity: self.identity.clone(),
        })
    }

    fn dial(&self) -> std::result::Result<UnixStream, RequestFailure> {
        UnixStream::connect(&self.socket).map_err(|error| {
            let gone = !self.state.join("core.db").exists()
                && (self.origin.is_some() || !self.state.exists());
            if gone {
                RequestFailure {
                    error: moved(&self.state),
                    delivery_uncertain: false,
                }
            } else {
                error.into()
            }
        })
    }

    fn call_once(&self, request: &Request) -> std::result::Result<Value, RequestFailure> {
        let mut stream = self.dial()?;
        stream.set_read_timeout(reply_timeout(request))?;
        stream.set_write_timeout(Some(Duration::from_secs(5)))?;
        crate::transport::write(
            &mut stream,
            &json!({"protocol":PROTOCOL_VERSION,"request":request,"client":self.identity}),
        )
        .map_err(RequestFailure::uncertain)?;
        let response: Response = crate::transport::read(&mut BufReader::new(stream))
            .map_err(RequestFailure::uncertain)?
            .ok_or_else(|| RequestFailure::uncertain(Error::Invalid(DISCONNECTED.into())))?;
        match response.error {
            Some(error) => Err(RequestFailure {
                error: Error::Invalid(error),
                delivery_uncertain: false,
            }),
            None => Ok(response.data.unwrap_or_default()),
        }
    }
}

/// How long to wait for the reply; `None` as long as the request takes.
fn reply_timeout(request: &Request) -> Option<Duration> {
    match request {
        // Accepting/resuming can prepare and revalidate retained Git inputs,
        // and a first start, resolving or listing review scopes or previewing a
        // fix reads the whole project. A local read timeout cannot cancel any of these:
        // it only loses the result and invites a repeat while the first still
        // runs. Deleting a session removes its checkouts, which can be large.
        Request::Conversation(
            ConversationRequest::Resume { .. }
            | ConversationRequest::ResolveReviewScope { .. }
            | ConversationRequest::SuggestReviewScopes { .. }
            | ConversationRequest::PreviewFix { .. },
        )
        | Request::Session(SessionRequest::DeleteSession { .. })
        | Request::Control(ControlRequest::Start | ControlRequest::StartIn { .. }) => None,
        Request::History(HistoryRequest::Events { wait_ms, .. })
        | Request::History(HistoryRequest::EventsPaged { wait_ms, .. }) => {
            Some(Duration::from_millis(*wait_ms).min(LONGEST_WAIT) + Duration::from_secs(10))
        }
        _ => Some(Duration::from_secs(10)),
    }
}

struct RequestFailure {
    error: Error,
    delivery_uncertain: bool,
}

impl RequestFailure {
    fn uncertain(error: Error) -> Self {
        Self {
            error,
            delivery_uncertain: true,
        }
    }
}

impl From<std::io::Error> for RequestFailure {
    fn from(error: std::io::Error) -> Self {
        Self {
            error: error.into(),
            delivery_uncertain: false,
        }
    }
}

pub(crate) struct SessionConnection {
    reader: BufReader<UnixStream>,
    identity: Option<String>,
}

impl SessionConnection {
    pub(crate) fn call(&mut self, request: &Request) -> Result<Value> {
        require(
            matches!(request, Request::Session(_)),
            "session connection only accepts session requests",
        )?;
        crate::transport::write(
            self.reader.get_mut(),
            &json!({"protocol":PROTOCOL_VERSION,"request":request,"client":self.identity}),
        )?;
        let response: Response = crate::transport::read(&mut self.reader)?
            .ok_or_else(|| Error::Invalid(DISCONNECTED.into()))?;
        match response.error {
            Some(error) => Err(Error::Invalid(error)),
            None => Ok(response.data.unwrap_or_default()),
        }
    }
}

/// Whether a request failed because the daemon was gone, not because it
/// refused the request.
fn stop_client(state: &Path) -> Result<Option<(PathBuf, Client)>> {
    if !state.try_exists()? {
        return Ok(None);
    }
    private_directory(state)?;
    let state = state.canonicalize()?;
    let client = Client::at(&state);
    if let Some(parent) = client.socket.parent() {
        if !parent.try_exists()? {
            return Ok(None);
        }
        private_directory(parent)?;
    }
    Ok(Some((state, client)))
}

fn send_stop(client: &Client, state: &Path, force: bool, patience: Duration) -> Result<bool> {
    let request = if force {
        Request::Control(crate::lean::daemon::ControlRequest::ForceShutdown)
    } else {
        Request::Control(crate::lean::daemon::ControlRequest::Shutdown)
    };
    let mut reply = client.call(&request);
    // A daemon locks its state before it opens its endpoint, so a missing
    // endpoint alone does not mean that none is running.
    if endpoint_missing(&reply) && state_locked(state)? {
        wait_for_endpoint(client, state, Limits::new(patience))?;
        reply = client.call(&request);
    }
    if endpoint_missing(&reply) {
        return Ok(false);
    }
    reply?;
    wait_unlocked(state)?;
    Ok(true)
}

fn endpoint_missing(reply: &Result<Value>) -> bool {
    matches!(reply, Err(Error::Io(error)) if daemon_missing(error))
}

fn daemon_missing(error: &std::io::Error) -> bool {
    matches!(
        error.kind(),
        std::io::ErrorKind::NotFound | std::io::ErrorKind::ConnectionRefused
    )
}

fn prepare_client(
    project: &Path,
    config: &Path,
    state: &Path,
    executable: &Path,
) -> Result<(Client, PathBuf, PathBuf)> {
    let executable = executable.canonicalize()?;
    if !state.is_dir() {
        return Err(moved(state));
    }
    super::super::Store::check_runtime_repository(
        &state.join("core.db"),
        &super::super::paths::project_identity(project)?,
    )?;
    let config = config.canonicalize()?;
    Config::load(&config)?;
    let mut client = Client::at(state);
    client.origin = Some((
        project.into(),
        config.clone(),
        state.into(),
        executable.clone(),
    ));
    if let Some(parent) = client.socket.parent() {
        if parent == state {
            check_private_directory(parent)?;
        } else {
            private_directory(parent)?;
        }
    }
    Ok((client, config, executable))
}

fn reuse_existing(
    client: &mut Client,
    project: &Path,
    config: &Path,
    state: &Path,
    executable: &Path,
) -> Result<bool> {
    let Ok(identity) = client.call(&Request::Control(ControlRequest::Identity)) else {
        return Ok(false);
    };
    let same_build = identity["build"].as_str() == Some(build_identity(executable)?.as_str());
    if same_daemon_context(&identity, project, config, same_build)
        && identity["launch_error"].is_null()
    {
        client.notice = identity["leftovers"].as_str().map(str::to_owned);
        return Ok(true);
    }
    if reuse_busy_daemon(client, &identity, project, config, same_build) {
        return Ok(true);
    }
    require(
        identity["busy"] != true,
        &format!(
            "the daemon (pid {}) runs another project or configuration path and is executing work; reopen after it finishes or use a different --state directory",
            identity["pid"]
        ),
    )?;
    client.launch_path = Some(super::activation::replacement_path(
        project,
        config,
        state,
        executable,
        identity["launch_path"].as_str(),
    )?);
    client.call(&Request::Control(ControlRequest::Shutdown))?;
    wait_unlocked(state)?;
    Ok(false)
}

fn same_origin(identity: &Value, project: &Path, config: &Path) -> bool {
    super::super::paths::project_identity(project)
        .ok()
        .is_some_and(|key| identity["project_identity"].as_str() == Some(key.as_str()))
        && identity["config"].as_str() == config.to_str()
}

fn same_daemon_context(identity: &Value, project: &Path, config: &Path, same_build: bool) -> bool {
    let same_context = same_origin(identity, project, config);
    let config_current = identity["config_modified"].as_u64() == Some(modified(config));
    same_context && same_build && config_current
}

fn reuse_busy_daemon(
    client: &mut Client,
    identity: &Value,
    project: &Path,
    config: &Path,
    same_build: bool,
) -> bool {
    let same_context = same_origin(identity, project, config);
    if !same_context || identity["busy"] != true {
        return false;
    }
    client.notice = Some(busy_notice(identity, same_build));
    true
}

fn busy_notice(identity: &Value, same_build: bool) -> String {
    if same_build {
        "antislop.toml changed: running work keeps its configuration, \
         the new one applies once it finishes and you reopen"
            .into()
    } else {
        format!(
            "connected to the running daemon (pid {}): running work keeps its build and configuration; \
             the current build and configuration apply once it finishes and you reopen",
            identity["pid"]
        )
    }
}

fn clear_stopped(state: &Path) -> Result<()> {
    match std::fs::remove_file(state.join("stopped")) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(error.into()),
    }
}

fn lost(error: &Error) -> bool {
    match error {
        Error::Io(_) => true,
        Error::Invalid(message) => message == DISCONNECTED,
        _ => false,
    }
}

const DISCONNECTED: &str = "the daemon disconnected";

/// Whether a process holds `state`'s lock; probing never creates state.
fn state_locked(state: &Path) -> Result<bool> {
    let lock = match std::fs::OpenOptions::new()
        .write(true)
        .open(state.join("core.lock"))
    {
        Ok(lock) => lock,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(false),
        Err(error) => return Err(error.into()),
    };
    let descriptor = std::os::fd::AsRawFd::as_raw_fd(&lock);
    // SAFETY: flock on a descriptor owned by this frame.
    if unsafe { libc::flock(descriptor, libc::LOCK_EX | libc::LOCK_NB) } != 0 {
        return Ok(true);
    }
    // Release explicitly: a concurrently forked child may share this description.
    // SAFETY: release only the probe lock acquired above.
    if unsafe { libc::flock(descriptor, libc::LOCK_UN) } != 0 {
        return Err(std::io::Error::last_os_error().into());
    }
    Ok(false)
}

/// Waits for the lock holder to answer again, or for it to exit.
fn wait_for_endpoint(client: &Client, state: &Path, limits: Limits) -> Result<()> {
    let mut patience = Patience::new(state, limits);
    loop {
        if client
            .call_once(&Request::Control(ControlRequest::Identity))
            .is_ok()
            || !state_locked(state)?
        {
            return Ok(());
        }
        if !patience.keeps_waiting()? {
            return Err(unanswered(client, state));
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

fn unanswered(client: &Client, state: &Path) -> Error {
    let stop = super::state_lock_owner(state).map_or_else(
        || "stop it (find it with `pgrep -fl 'antislop __core'`)".to_owned(),
        |pid| format!("stop it with `kill {pid}`"),
    );
    Error::Invalid(format!(
        "a daemon holds {} but does not answer at {}, probably an older build that \
         cannot restore a removed socket; {stop} and reopen, its interrupted work \
         is held for you",
        state.display(),
        client.socket.display(),
    ))
}

/// A daemon checks its endpoint every two seconds.
const ENDPOINT_RESTORE: Duration = Duration::from_secs(5);

/// A starting daemon that is still alive may only be slow on a busy machine.
const DAEMON_START: Duration = Duration::from_secs(60);

/// Waits until the daemon that held `state` has exited.
fn wait_unlocked(state: &Path) -> Result<()> {
    let lock = std::fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(false)
        .open(state.join("core.lock"))?;
    wait_unlocked_file(&lock)
}

fn wait_unlocked_file(lock: &std::fs::File) -> Result<()> {
    let deadline = Instant::now() + Duration::from_secs(5);
    // SAFETY: flock on a descriptor kept alive by the caller.
    while unsafe {
        libc::flock(
            std::os::fd::AsRawFd::as_raw_fd(lock),
            libc::LOCK_EX | libc::LOCK_NB,
        )
    } != 0
    {
        require(Instant::now() < deadline, "the old daemon did not stop")?;
        std::thread::sleep(Duration::from_millis(20));
    }
    // Closing our descriptor alone can leave this temporary lock held by a
    // concurrently forked child sharing its open file description until exec.
    // SAFETY: release only the probe lock successfully acquired above.
    if unsafe { libc::flock(std::os::fd::AsRawFd::as_raw_fd(lock), libc::LOCK_UN) } != 0 {
        return Err(std::io::Error::last_os_error().into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lean::code_review::{Offered, Scope, Topic};
    use crate::lean::daemon::SessionRequest;
    use serde_json::json;
    use std::os::unix::net::UnixListener;

    #[test]
    fn completion_action_transport_distinguishes_refusal_from_unacknowledged_delivery() {
        let state = tempfile::tempdir().unwrap();
        let socket = super::super::socket(state.path());
        let client = Client::at(state.path());
        let submit =
            || client.submit_session_action("session".into(), SessionActionKind::ContinueWork);
        let connect_error = UnixStream::connect(&socket).unwrap_err().to_string();
        assert_eq!(
            submit(),
            (
                SessionActionResult::Failed {
                    details: connect_error
                },
                false
            )
        );

        let listener = UnixListener::bind(&socket).unwrap();
        let listener = &listener;
        let refusal = "session actions require a completed session";
        for (response, details, uncertain) in [
            (
                Some(json!({"data": {"status": "failed", "details": refusal}})),
                refusal,
                false,
            ),
            (Some(json!({"error": refusal})), refusal, false),
            (None, DISCONNECTED, true),
        ] {
            std::thread::scope(|scope| {
                let server = scope.spawn(move || {
                    let (mut stream, _) = listener.accept().unwrap();
                    let request: Value =
                        crate::transport::read(&mut BufReader::new(&stream)).unwrap().unwrap();
                    assert_eq!(
                        request["request"],
                        json!({"op":"session_action","conversation":"session","action":"continue_work"})
                    );
                    if let Some(response) = response {
                        crate::transport::write(&mut stream, &response).unwrap();
                    }
                });
                assert_eq!(
                    submit(),
                    (
                        SessionActionResult::Failed {
                            details: details.into()
                        },
                        uncertain
                    )
                );
                server.join().unwrap();
            });
        }
    }

    pub(super) fn lock_state(state: &Path) -> std::fs::File {
        use std::os::fd::AsRawFd;
        let lock = std::fs::File::create(state.join("core.lock")).unwrap();
        // SAFETY: flock on a descriptor owned by this fixture.
        assert_eq!(unsafe { libc::flock(lock.as_raw_fd(), libc::LOCK_EX) }, 0);
        lock
    }

    #[test]
    fn stop_waits_for_a_daemon_that_has_not_opened_its_endpoint_yet() {
        let directory = tempfile::tempdir().unwrap();
        let state = directory.path();
        let lock = lock_state(state);
        let client = Client::at(state);
        let endpoint = client.socket.clone();
        let daemon = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(300));
            let listener = UnixListener::bind(&endpoint).unwrap();
            let mut requests = Vec::new();
            while requests.last().is_none_or(|last| last != "force_shutdown") {
                let (mut stream, _) = listener.accept().unwrap();
                let request: Value = crate::transport::read(&mut BufReader::new(&stream))
                    .unwrap()
                    .unwrap();
                requests.push(request["request"]["op"].as_str().unwrap().to_owned());
                crate::transport::write(&mut stream, &json!({"data": {}})).unwrap();
            }
            drop(lock);
        });
        assert!(send_stop(&client, state, true, DAEMON_START).unwrap());
        daemon.join().unwrap();
        assert!(!state_locked(state).unwrap());
    }

    #[test]
    fn stop_names_a_lock_holder_that_never_answers() {
        let directory = tempfile::tempdir().unwrap();
        let state = directory.path();
        let _lock = lock_state(state);
        std::fs::write(state.join("core.lock"), "4242\n").unwrap();
        let error = send_stop(&Client::at(state), state, true, Duration::from_millis(100))
            .unwrap_err()
            .to_string();
        assert!(error.contains("kill 4242"), "{error}");
    }

    #[test]
    fn stop_confirmation_releases_its_probe_with_a_shared_descriptor() {
        use std::os::fd::AsRawFd;
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("core.lock");
        let probe = std::fs::File::create(&path).unwrap();
        let inherited = probe.try_clone().unwrap();
        wait_unlocked_file(&probe).unwrap();
        drop(probe);
        let next = std::fs::OpenOptions::new().write(true).open(path).unwrap();
        // SAFETY: both descriptors belong to this fixture. The clone models
        // another process retaining the same open file description after fork.
        let acquired = unsafe { libc::flock(next.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) };
        drop(inherited);
        assert_eq!(acquired, 0, "confirmation left its temporary lock held");
    }

    #[test]
    fn reconnect_reports_the_launch_failure_instead_of_the_lost_socket() {
        use std::os::unix::fs::PermissionsExt;

        for expected in [libc::ENOENT, libc::EACCES] {
            let directory = tempfile::tempdir().unwrap();
            let state = directory.path();
            std::fs::set_permissions(state, std::fs::Permissions::from_mode(0o700)).unwrap();
            std::fs::write(state.join("core.db"), []).unwrap();
            let config = state.join("antislop.toml");
            std::fs::write(&config, crate::config::EXAMPLE_TOML).unwrap();
            let executable = state.join("successor");
            if expected == libc::EACCES {
                std::fs::write(&executable, "invalid executable").unwrap();
                std::fs::set_permissions(&executable, std::fs::Permissions::from_mode(0o600))
                    .unwrap();
            }
            let listener = UnixListener::bind(super::super::socket(state)).unwrap();
            let server = std::thread::spawn(move || {
                let (stream, _) = listener.accept().unwrap();
                let _: Value = crate::transport::read(&mut BufReader::new(stream))
                    .unwrap()
                    .unwrap();
                // Closing without a response reproduces Events lost during exec.
            });
            let mut client = Client::at(state);
            client.origin = Some((state.into(), config, state.into(), executable));
            let error = client
                .call(&Request::History(
                    crate::lean::daemon::HistoryRequest::Events {
                        conversation: "retained".into(),
                        after: 0,
                        wait_ms: 0,
                    },
                ))
                .unwrap_err();
            server.join().unwrap();
            assert!(
                matches!(error, Error::Io(ref e) if e.raw_os_error() == Some(expected)),
                "{error}"
            );
        }
    }

    #[test]
    fn slow_plan_acceptance_waits_for_the_definitive_reply() {
        let state = tempfile::tempdir().unwrap();
        let listener = UnixListener::bind(super::super::socket(state.path())).unwrap();
        let server = std::thread::spawn(move || {
            let (stream, _) = listener.accept().unwrap();
            let mut reader = BufReader::new(stream);
            let request: Value = crate::transport::read(&mut reader).unwrap().unwrap();
            assert_eq!(request["request"]["op"], "resume");
            assert_eq!(request["request"]["operation_id"], "accept-once");
            // Preparing retained Git inputs can outlast the ordinary RPC timeout.
            std::thread::sleep(Duration::from_secs(11));
            crate::transport::write(
                reader.get_mut(),
                &Response {
                    data: Some(json!(20)),
                    error: None,
                },
            )
        });
        let result = Client::at(state.path()).call(&Request::Conversation(
            crate::lean::daemon::ConversationRequest::Resume {
                conversation: "conversation".into(),
                operation_id: Some("accept-once".into()),
                plan: "reviewed-plan".into(),
                revision_token: Some("reviewed-revision".into()),
            },
        ));
        let delivered = server.join().unwrap();
        assert!(
            result.is_ok(),
            "acceptance lost its definitive reply: {result:?}"
        );
        assert_eq!(result.unwrap(), json!(20));
        delivered.unwrap();
    }

    #[test]
    fn requests_that_read_the_whole_project_wait_for_their_reply() {
        let conversation = || "conversation".to_owned();
        let scope = ConversationRequest::ResolveReviewScope {
            conversation: conversation(),
            scope: Scope::Project,
            topic: Topic::Quality,
        };
        let fix = ConversationRequest::PreviewFix {
            conversation: conversation(),
        };
        let names = ConversationRequest::SuggestReviewScopes {
            conversation: conversation(),
            offered: Offered::Symbols,
        };
        for request in [scope, fix, names] {
            let request = Request::Conversation(request);
            assert_eq!(reply_timeout(&request), None, "{request:?}");
        }
    }

    #[test]
    fn plan_acceptance_reports_rejection_or_disconnect_without_retrying() {
        for rejection in [Some("plan start cancelled"), None] {
            let state = tempfile::tempdir().unwrap();
            let listener = UnixListener::bind(super::super::socket(state.path())).unwrap();
            let server = std::thread::spawn(move || {
                let (stream, _) = listener.accept().unwrap();
                let mut reader = BufReader::new(stream);
                let request: Value = crate::transport::read(&mut reader).unwrap().unwrap();
                assert_eq!(request["request"]["op"], "resume");
                if let Some(error) = rejection {
                    crate::transport::write(
                        reader.get_mut(),
                        &Response {
                            data: None,
                            error: Some(error.into()),
                        },
                    )
                    .unwrap();
                }
            });
            let result = Client::at(state.path()).call(&Request::Conversation(
                crate::lean::daemon::ConversationRequest::Resume {
                    conversation: "conversation".into(),
                    operation_id: None,
                    plan: "reviewed-plan".into(),
                    revision_token: None,
                },
            ));
            server.join().unwrap();
            assert_eq!(
                result.unwrap_err().to_string(),
                rejection.unwrap_or(DISCONNECTED)
            );
        }
    }

    #[test]
    fn reusable_connection_authenticates_multiple_document_chunk_requests() {
        let state = tempfile::tempdir().unwrap();
        let listener = UnixListener::bind(super::super::socket(state.path())).unwrap();
        let server = std::thread::spawn(move || {
            let (stream, _) = listener.accept().unwrap();
            let mut reader = BufReader::new(stream);
            let mut requests = 0;
            while let Some(request) = crate::transport::read::<Value>(&mut reader).unwrap() {
                assert_eq!(request["client"], "fetch-test");
                assert_eq!(request["request"]["op"], "result_document_content");
                let offset = request["request"]["offset"].as_u64().unwrap();
                requests += 1;
                crate::transport::write(
                    reader.get_mut(),
                    &Response {
                        data: Some(json!({
                            "text": format!("chunk-{offset}"),
                            "next_offset": offset + 1,
                            "done": requests == 3,
                        })),
                        error: None,
                    },
                )
                .unwrap();
            }
            requests
        });

        let mut client = Client::at(state.path());
        client.identity = Some("fetch-test".into());
        let mut connection = client.open_reusable_connection().unwrap();
        for offset in 0..3 {
            let reply = connection
                .call(&Request::Session(SessionRequest::ResultDocumentContent {
                    conversation: "conversation".into(),
                    id: "document".into(),
                    offset,
                }))
                .unwrap();
            assert_eq!(reply["text"], format!("chunk-{offset}"));
        }
        drop(connection);
        assert_eq!(server.join().unwrap(), 3);
    }
}
