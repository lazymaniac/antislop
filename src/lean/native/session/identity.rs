use super::*;
use crate::config::ProviderKind;
use serde_json::Value;
use std::process::{Child, Command, Stdio};

const LIST_LIMIT: Duration = Duration::from_secs(5);

pub(super) enum Listed {
    One(String),
    Several,
    NoAnswer,
}

impl Listed {
    pub(super) fn found(self) -> Option<String> {
        match self {
            Self::One(id) => Some(id),
            Self::Several | Self::NoAnswer => None,
        }
    }
}

#[derive(Clone, Copy, Default)]
pub(super) enum Lookups {
    #[default]
    Due,
    Asked(Instant),
    Ambiguous,
}

impl Session {
    /// Persists the identifier as soon as the CLI shows it, so an
    /// interrupted turn keeps it. OpenCode is asked only after a tool call
    /// proves that its own session exists.
    pub(super) fn bind_identity(
        &self,
        registry: &Registry,
        turn: &str,
        cancel: &AtomicBool,
        lookups: &Cell<Lookups>,
    ) -> Result<()> {
        if self.identity().is_some() {
            return Ok(());
        }
        if self.gateway.session().is_none() {
            if !self.lookup_due(registry, lookups.get()) {
                return Ok(());
            }
            lookups.set(Lookups::Asked(Instant::now()));
        }
        if let Listed::Several = self.learn_identity(registry, cancel) {
            lookups.set(Lookups::Ambiguous);
        }
        if let Some(identity) = self.identity()
            && let Some(core) = self.core.upgrade()
        {
            core.store.set_session(turn, &identity)?;
        }
        Ok(())
    }

    fn lookup_due(&self, registry: &Registry, lookups: Lookups) -> bool {
        let interval = *registry.lookup_interval.get().unwrap_or(&LOOKUP_INTERVAL);
        let due = match lookups {
            Lookups::Due => true,
            Lookups::Asked(at) => at.elapsed() >= interval,
            Lookups::Ambiguous => false,
        };
        due && self.spec.provider == ProviderKind::Opencode && self.gateway.used_tools()
    }

    /// Records the CLI's session identifier once it has shown one. Nothing
    /// is held while the others' identifiers are read.
    pub(super) fn learn_identity(&self, registry: &Registry, cancel: &AtomicBool) -> Listed {
        if let Some(id) = self.identity() {
            return Listed::One(id);
        }
        let listed = match self.gateway.session() {
            Some(id) => Listed::One(id),
            None if self.spec.provider == ProviderKind::Opencode => {
                self.opencode_session(&registry.claimed(), cancel)
            }
            None => Listed::NoAnswer,
        };
        if let Listed::One(id) = &listed {
            self.remember_identity(Some(id.clone()));
        }
        listed
    }

    /// Keeps the first identity learned: a later one never replaces it.
    pub(super) fn remember_identity(&self, found: Option<String>) {
        if let Some(id) = found
            && let Ok(mut identity) = self.identity.lock()
        {
            identity.get_or_insert(id);
        }
    }

    /// OpenCode does not announce its session. The one created in this
    /// directory since the process started, and not owned by another live
    /// session, is ours; with several candidates none is guessed.
    pub(super) fn opencode_session(&self, claimed: &[String], cancel: &AtomicBool) -> Listed {
        self.list_sessions(cancel)
            .and_then(|output| self.matching_session(&output, claimed))
            .unwrap_or(Listed::NoAnswer)
    }

    fn list_sessions(&self, cancel: &AtomicBool) -> Option<Vec<u8>> {
        use std::io::{Read, Seek};
        let directory = self.spec.cwd.join(".antislop/sessions");
        std::fs::create_dir_all(&directory).ok()?;
        let mut capture = tempfile::tempfile_in(directory).ok()?;
        let child = Command::new(&self.spec.binary)
            .args(&self.spec.args)
            .args(["session", "list", "--format", "json", "-n", "40"])
            .current_dir(&self.spec.cwd)
            .stdin(Stdio::null())
            .stdout(capture.try_clone().ok()?)
            .stderr(Stdio::null())
            .spawn()
            .ok()?;
        self.await_listing(child, cancel)?;
        capture.rewind().ok()?;
        let mut output = Vec::new();
        capture.take(256 * 1024).read_to_end(&mut output).ok()?;
        Some(output)
    }

    fn await_listing(&self, mut child: Child, cancel: &AtomicBool) -> Option<()> {
        let deadline = Instant::now() + LIST_LIMIT;
        loop {
            match child.try_wait() {
                Ok(Some(status)) => return status.success().then_some(()),
                Ok(None)
                    if Instant::now() < deadline
                        && !self.stop.load(Ordering::SeqCst)
                        && !cancel.load(Ordering::SeqCst) =>
                {
                    std::thread::sleep(Duration::from_millis(25));
                }
                _ => {
                    let _ = child.kill();
                    let _ = child.wait();
                    return None;
                }
            }
        }
    }

    fn matching_session(&self, output: &[u8], claimed: &[String]) -> Option<Listed> {
        let sessions: Value = serde_json::from_slice(output).ok()?;
        let cwd = self.spec.cwd.canonicalize().ok()?;
        let mut candidates = sessions.as_array()?.iter().filter_map(|session| {
            let id = session["id"].as_str()?;
            let recent = session["created"].as_i64()? >= self.started_ms - 1_000;
            let here = Path::new(session["directory"].as_str()?).canonicalize();
            (recent && here.ok()? == cwd && !claimed.iter().any(|known| known == id)).then_some(id)
        });
        let first = candidates.next()?;
        Some(match candidates.next() {
            Some(_) => Listed::Several,
            None => Listed::One(first.to_owned()),
        })
    }
}
