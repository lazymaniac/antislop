use super::*;
use std::sync::{RwLock, TryLockError};

#[derive(Clone)]
struct Runtime {
    core: Arc<Core>,
    project: PathBuf,
    config: PathBuf,
    socket: PathBuf,
    leases: Arc<super::lease::Leases>,
    shutdown_replies: Arc<RwLock<()>>,
}

pub fn serve(project: &Path, config_path: &Path, state: &Path) -> Result<()> {
    let (runtime, listener) = start(project, config_path, state)?;
    super::activation::confirm(&runtime.core, &runtime.project, &runtime.config)?;
    spawn_idle_cleanup(&runtime, state);
    accept_connections(listener, runtime);
    Ok(())
}

fn start(project: &Path, config_path: &Path, state: &Path) -> Result<(Runtime, UnixListener)> {
    super::super::Store::check_runtime_repository(
        &state.join("core.db"),
        &super::super::paths::project_identity(project)?,
    )?;
    let config = super::super::paths::create_settings(config_path)?;
    let project = project.canonicalize()?;
    let core = open_core(state, &config)?;
    core.store.record_project_identity(
        &project.to_string_lossy(),
        &super::super::paths::project_identity(&project)?,
    )?;
    let (socket, listener) = bind_socket(state)?;
    core.mark_serving()?;
    eprintln!("antislop core ready at {}", socket.display());
    Ok((
        Runtime {
            core,
            project,
            config,
            socket,
            leases: Arc::default(),
            shutdown_replies: Arc::default(),
        },
        listener,
    ))
}

fn open_core(state: &Path, config: &Path) -> Result<Arc<Core>> {
    let loaded = modified(config);
    let settings = Settings::load(config, Some(state))?;
    // Work the previous daemon left in flight waits for the user, who may
    // change the settings before continuing it.
    let core = Core::open_served(state, settings.config()?, crate::lean::core::Startup::Hold)?;
    core.config.set_modified(loaded);
    Ok(core)
}

fn bind_socket(state: &Path) -> Result<(PathBuf, UnixListener)> {
    let socket = super::socket(state);
    if let Some(parent) = socket.parent() {
        private_directory(parent)?;
    }
    let _ = std::fs::remove_file(&socket);
    let listener = UnixListener::bind(&socket)?;
    Ok((socket, listener))
}

fn spawn_idle_cleanup(runtime: &Runtime, state: &Path) {
    let core = runtime.core.clone();
    let database = state.join("core.db");
    let stopped = state.join("stopped");
    let socket = runtime.socket.clone();
    let shutdown_replies = runtime.shutdown_replies.clone();
    let rebind = runtime.clone();
    std::thread::spawn(move || {
        loop {
            std::thread::sleep(Duration::from_secs(2));
            // A request may have written `stopped` but still owe its reply.
            let _idle = match shutdown_replies.try_write() {
                Ok(idle) => idle,
                Err(TryLockError::WouldBlock) => continue,
                Err(TryLockError::Poisoned(error)) => error.into_inner(),
            };
            if let Err(error) = super::activation::apply_when_idle(&core) {
                eprintln!("runtime activation failed: {error}");
            }
            follow_shared_settings(&core, &rebind.config);
            // A removed endpoint (for example a cleaned /tmp) is not a stop
            // request: while the state remains, serve it again so frontends
            // can reach this daemon instead of failing on its state lock.
            if database.exists() && !stopped.exists() && !socket.exists() {
                rebind_socket(&rebind, &socket);
            }
            let stopping = stopped.exists() || !database.exists();
            if stopping {
                core.cancel_operations();
                let _ = super::activation::cancel_all(&core);
            }
            if stopping && !core.busy() {
                let _ = core.native.shutdown();
                std::process::exit(0);
            }
        }
    });
}

/// Takes over what the daemon of another project changed in the shared settings.
fn follow_shared_settings(core: &Core, shared: &Path) {
    let _alone = core.config.updating();
    let changed = modified(shared);
    if changed == core.config.modified() {
        return;
    }
    core.config.set_modified(changed);
    let settings = Settings::load(shared, Some(&core.state));
    match settings.and_then(|settings| settings.config()) {
        Ok(config) => core.replace_config(config),
        Err(error) => eprintln!("kept the earlier settings: {error}"),
    }
}

fn rebind_socket(runtime: &Runtime, socket: &Path) {
    let bound = socket
        .parent()
        .map_or(Ok(()), private_directory)
        .and_then(|()| UnixListener::bind(socket).map_err(Into::into));
    match bound {
        Ok(listener) => {
            eprintln!("antislop core endpoint restored at {}", socket.display());
            let runtime = runtime.clone();
            std::thread::spawn(move || accept_connections(listener, runtime));
        }
        Err(error) => eprintln!(
            "antislop core endpoint {} is missing and could not be restored: {error}",
            socket.display()
        ),
    }
}

fn accept_connections(listener: UnixListener, runtime: Runtime) {
    for stream in listener.incoming().flatten() {
        let runtime = runtime.clone();
        std::thread::spawn(move || {
            if serve_connection(stream, &runtime, crate::transport::write) {
                let _ = std::fs::remove_file(&runtime.socket);
                std::process::exit(0);
            }
        });
    }
}

fn serve_connection(
    stream: UnixStream,
    runtime: &Runtime,
    mut respond: impl FnMut(&mut UnixStream, &Response) -> Result<()>,
) -> bool {
    let _ = stream.set_read_timeout(Some(Duration::from_secs(30)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(5)));
    let mut reader = BufReader::new(stream);
    loop {
        let (request, client) = match read_request(&mut reader) {
            Ok(Some(request)) => request,
            Ok(None) => return false,
            Err(error) => {
                let response = error_response(error);
                let _ = respond(reader.get_mut(), &response.response);
                return false;
            }
        };
        let _reply = matches!(
            request,
            Request::Control(
                super::ControlRequest::Shutdown | super::ControlRequest::ForceShutdown
            )
        )
        .then(|| {
            runtime
                .shutdown_replies
                .read()
                .unwrap_or_else(|error| error.into_inner())
        });
        let response = handle(runtime, request, client.as_deref());
        let shutdown = response.shutdown;
        let successful_shutdown =
            shutdown && response.response.error.is_none() && !runtime.core.busy();
        if respond(reader.get_mut(), &response.response).is_err() {
            return false;
        }
        if successful_shutdown {
            return true;
        }
    }
}

struct ConnectionResponse {
    response: Response,
    shutdown: bool,
}

fn read_request(reader: &mut BufReader<UnixStream>) -> Result<Option<(Request, Option<String>)>> {
    let envelope = crate::transport::read::<RequestEnvelope>(reader)?;
    envelope
        .map(|wire| {
            require(
                wire.protocol == PROTOCOL_VERSION,
                "incompatible daemon protocol; restart client and daemon together",
            )?;
            Ok((wire.request, wire.client))
        })
        .transpose()
}

fn handle(runtime: &Runtime, request: Request, client: Option<&str>) -> ConnectionResponse {
    let shutdown = matches!(
        request,
        Request::Control(crate::lean::daemon::ControlRequest::Shutdown)
            | Request::Control(crate::lean::daemon::ControlRequest::ForceShutdown)
    );
    let frontend = client.map(|client| (client, runtime.leases.as_ref()));
    let response = match super::handle(
        &runtime.core,
        &runtime.project,
        &runtime.config,
        request,
        frontend,
    ) {
        Ok(data) => Response {
            data: Some(data),
            error: None,
        },
        Err(error) => Response {
            data: None,
            error: Some(error.to_string()),
        },
    };
    ConnectionResponse { response, shutdown }
}

fn error_response(error: Error) -> ConnectionResponse {
    ConnectionResponse {
        response: Response {
            data: None,
            error: Some(error.to_string()),
        },
        shutdown: false,
    }
}

#[cfg(test)]
#[path = "lifecycle/completion_actions.rs"]
mod completion_action_tests;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lean::daemon::{Client, Request, SessionRequest};

    pub(super) fn runtime() -> (tempfile::TempDir, Runtime, UnixListener) {
        let temp = tempfile::tempdir().unwrap();
        let project = temp.path().join("project");
        std::fs::create_dir(&project).unwrap();
        crate::test_resources::git_output(&project, &["init", "--quiet", "--initial-branch=main"]);
        crate::test_resources::git_output(
            &project,
            &[
                "-c",
                "user.name=Test",
                "-c",
                "user.email=test@example.invalid",
                "commit",
                "--quiet",
                "--allow-empty",
                "-m",
                "initialize",
            ],
        );
        let project = project.canonicalize().unwrap();
        let state = temp.path().join("state");
        std::fs::create_dir(&state).unwrap();
        std::fs::set_permissions(&state, std::os::unix::fs::PermissionsExt::from_mode(0o700))
            .unwrap();
        let config = temp.path().join("settings.toml");
        let (runtime, listener) = start(&project, &config, &state).unwrap();
        (temp, runtime, listener)
    }

    #[test]
    fn a_change_of_the_shared_settings_reaches_the_daemons_of_other_projects() {
        use crate::config::{Change, Scope};
        let (_temp, runtime, _listener) = runtime();
        let (core, shared) = (&runtime.core, &runtime.config);
        let commits = || core.config_snapshot().policy.local_commits;
        let change = |on: bool| {
            let change = Change::set(&["policy", "local_commits"], on);
            Settings::change(shared, None, Scope::Shared, &[change]).unwrap();
        };
        change(false);
        assert!(commits(), "the daemon has not looked yet");
        follow_shared_settings(core, shared);
        assert!(!commits());

        std::fs::write(shared, "[policy").unwrap();
        follow_shared_settings(core, shared);
        assert!(!commits(), "a broken file changes nothing");
        std::fs::write(shared, "").unwrap();
        follow_shared_settings(core, shared);
        assert!(commits());
    }

    #[test]
    fn protocol_version_is_checked_after_decoding_the_envelope() {
        for (protocol, expected) in [
            (6, None),
            (
                5,
                Some("incompatible daemon protocol; restart client and daemon together"),
            ),
            (
                7,
                Some("incompatible daemon protocol; restart client and daemon together"),
            ),
        ] {
            let (mut client, server) = UnixStream::pair().unwrap();
            crate::transport::write(
                &mut client,
                &json!({
                    "protocol": protocol, "request": {"op":"identity"}
                }),
            )
            .unwrap();
            let result = read_request(&mut BufReader::new(server));
            if let Some(error) = expected {
                assert_eq!(result.unwrap_err().to_string(), error);
            } else {
                assert_eq!(
                    result.unwrap(),
                    Some((
                        Request::Control(super::super::ControlRequest::Identity),
                        None
                    ))
                );
            }
        }
    }

    #[test]
    fn daemon_serves_sequential_session_requests_on_one_connection() {
        let (temp, runtime, listener) = runtime();
        let project = runtime.project.clone();
        let state = temp.path().join("state");
        let conversation = runtime.core.store.test_conversation(&project).id;
        let server = std::thread::spawn(move || {
            let (stream, _) = listener.accept().unwrap();
            serve_connection(stream, &runtime, crate::transport::write)
        });
        let mut connection = Client::at(&state).open_reusable_connection().unwrap();
        for _ in 0..2 {
            let documents = connection
                .call(&Request::Session(SessionRequest::ResultDocuments {
                    conversation: conversation.clone(),
                }))
                .unwrap();
            assert_eq!(documents, serde_json::json!([]));
        }
        drop(connection);
        assert!(!server.join().unwrap());
    }

    #[test]
    fn idle_cleanup_waits_until_the_shutdown_reply_is_written() {
        let (temp, runtime, _listener) = runtime();
        let (mut client, stream) = UnixStream::pair().unwrap();
        let (ready, awaiting_reply) = std::sync::mpsc::channel();
        let (release, resume) = std::sync::mpsc::channel();
        let server_runtime = runtime.clone();
        let server = std::thread::spawn(move || {
            serve_connection(stream, &server_runtime, |stream, response| {
                ready.send(()).unwrap();
                resume.recv_timeout(Duration::from_secs(120)).unwrap();
                crate::transport::write(stream, response)
            })
        });
        crate::transport::write(
            &mut client,
            &json!({"protocol":PROTOCOL_VERSION,"request":{"op":"shutdown"},"client":null}),
        )
        .unwrap();
        awaiting_reply
            .recv_timeout(Duration::from_secs(120))
            .unwrap();
        assert!(temp.path().join("state/stopped").exists());
        assert!(!runtime.core.busy());
        assert!(
            matches!(
                runtime.shutdown_replies.try_write(),
                Err(TryLockError::WouldBlock)
            ),
            "cleanup cannot exit between dispatching shutdown and writing its reply"
        );
        release.send(()).unwrap();
        let response: Response = crate::transport::read(&mut BufReader::new(client))
            .unwrap()
            .unwrap();
        assert!(response.error.is_none(), "{response:?}");
        assert!(server.join().unwrap());
        assert!(runtime.shutdown_replies.try_write().is_ok());
    }
}
