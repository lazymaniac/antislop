use super::*;
use crate::{invalid, require};
use std::path::{Path, PathBuf};

/// Deterministic launch failures use the existing non-retry startup path.
pub(crate) const CONFIGURATION_ERROR: &str = "[pi_configuration]";

/// What Pi reports about the submitted turn.
pub(crate) struct PiTurn {
    pub(crate) idle: bool,
    /// The provider error Pi will not get past on its own.
    pub(crate) final_error: Option<String>,
}

/// Per-process status, separate from Pi's durable JSONL session. Never contains credentials.
pub(crate) struct PiLaunchState {
    status: PathBuf,
    expected: Value,
    pending: std::sync::Mutex<Option<String>>,
    submitted: std::sync::Mutex<Option<(String, u64)>>,
}

pub(crate) fn validate_args(args: &[String]) -> Result<()> {
    const RESERVED: &[&str] = &[
        "--session",
        "--session-id",
        "--session-dir",
        "--continue",
        "-c",
        "--resume",
        "-r",
        "--fork",
        "--no-session",
        "--mode",
        "--print",
        "-p",
        "--no-mcp",
        "--thinking",
        "--",
    ];
    for arg in args {
        let name = if arg.starts_with("--") {
            arg.split('=').next().unwrap_or(arg)
        } else {
            arg
        };
        require(
            !RESERVED.contains(&name),
            &format!(
                "Pi argument token {name} is reserved by antislop; remove it from command/args and use profile model/effort fields for those settings"
            ),
        )?;
    }
    Ok(())
}

pub(super) fn prepare(
    command: &mut CommandBuilder,
    spec: &Spec,
    gateway: &Gateway,
) -> Result<(String, PiLaunchState)> {
    validate_args(&spec.args)?;
    let argument_model = argument_model(&spec.args)?;
    if let (Some(argument), Some(profile)) = (argument_model, spec.model.as_deref()) {
        require(
            argument == profile,
            "Pi command model conflicts with profile model",
        )?;
    }
    let model = argument_model.or(spec.model.as_deref());
    if let Some(effort) = &spec.effort {
        require(
            ["low", "medium", "high", "xhigh"].contains(&effort.as_str()),
            "Pi effort must be low, medium, high or xhigh",
        )?;
    }
    let runtime = spec.runtime.join("pi");
    crate::lean::daemon::private_directory(&runtime)?;
    let runtime = runtime.canonicalize()?;
    let launch_id = uuid::Uuid::new_v4().simple().to_string();
    let directory = runtime.join(&launch_id);
    crate::lean::daemon::private_directory(&directory)?;
    let adapter = directory.join("antislop.ts");
    // Unique private launch directory prevents replacement of a live module.
    std::fs::write(&adapter, include_str!("pi.ts"))?;
    let sessions = runtime.join("sessions");
    crate::lean::daemon::private_directory(&sessions)?;
    let session = session_path(&sessions, &launch_id, spec.resume.as_deref())?;
    let expected = json!({
        "launch_id": launch_id,
        // Keep model-facing MCP tool names stable across Pi session resumes.
        "alias": "antislop",
        "session_file": session,
        "cwd": spec.cwd.canonicalize()?.to_str().ok_or_else(|| invalid("Pi cwd is not UTF-8"))?,
        "model": model,
        "wrapper_model": unsloth_model(spec, model),
        "effort": spec.effort,
    });
    let status = directory.join("status.json");
    command.args(&spec.args);
    command.arg("--extension");
    command.arg(adapter);
    command.arg("--session-dir");
    command.arg(sessions);
    command.args(["--session", &session]);
    if let Some(model) = model.filter(|_| argument_model.is_none()) {
        command.args(["--model", model]);
    }
    if let Some(effort) = &spec.effort {
        command.args(["--thinking", effort]);
    }
    command.env("ANTISLOP_MCP_URL", gateway.url());
    command.env(TOKEN_ENV, gateway.token());
    // Internal v1 protocol: required JSON expectations and absolute output path;
    // absent/empty values are errors, never a request to discover another session.
    command.env("ANTISLOP_PI_EXPECTED", expected.to_string());
    command.env("ANTISLOP_PI_STATUS_PATH", &status);
    Ok((
        session,
        PiLaunchState {
            status,
            expected,
            pending: std::sync::Mutex::new(None),
            submitted: std::sync::Mutex::new(None),
        },
    ))
}

/// Select and validate the durable session independently of process arguments.
fn session_path(sessions: &Path, launch_id: &str, resume: Option<&str>) -> Result<String> {
    let session = match resume {
        Some(path) => {
            check_resume(path)?;
            PathBuf::from(path)
        }
        None => sessions.join(format!("{launch_id}.jsonl")),
    };
    Ok(session
        .to_str()
        .ok_or_else(|| invalid("Pi session path is not UTF-8"))?
        .to_owned())
}

pub(crate) fn check_resume(path: &str) -> Result<()> {
    let path = Path::new(path);
    require(
        path.is_absolute(),
        "Pi resume requires an absolute JSONL session path",
    )?;
    validate_resume(path)
}

/// `unsloth start pi` splits a hub repo:variant before resolving the backend
/// entry and launches Pi with provider=unsloth, id=entry.id. The Pi API cannot
/// independently attest the GGUF variant; retain the requested artifact too.
fn unsloth_model(spec: &Spec, model: Option<&str>) -> Option<Value> {
    if spec.binary.file_name()? != "unsloth"
        || !spec.args.starts_with(&["start".into(), "pi".into()])
    {
        return None;
    }
    let artifact = model?;
    let (repo, variant) = artifact.rsplit_once(':')?;
    let parts: Vec<_> = repo.split('/').collect();
    if parts.len() != 2
        || parts
            .iter()
            .any(|part| part.is_empty() || part.starts_with('.'))
        || !repo.ends_with("-GGUF")
        || variant.is_empty()
        || variant.contains('/')
    {
        return None;
    }
    Some(json!({"provider":"unsloth", "id":repo, "artifact":artifact,
        "quantization_observable":false}))
}

// Resolve only the model token; wrapper positional arguments keep their meaning.
fn argument_model(args: &[String]) -> Result<Option<&str>> {
    let mut found = None;
    let mut tokens = args.iter();
    while let Some(token) = tokens.next() {
        let value = if token == "--model" {
            Some(
                tokens
                    .next()
                    .ok_or_else(|| invalid("Pi --model requires a value"))?
                    .as_str(),
            )
        } else {
            token.strip_prefix("--model=")
        };
        if let Some(value) = value {
            require(
                !value.is_empty() && !value.starts_with('-'),
                "Pi --model requires a value",
            )?;
            require(
                found.is_none(),
                "Pi command contains multiple --model declarations",
            )?;
            found = Some(value);
        }
    }
    Ok(found)
}

/// Pi tolerates broken JSONL by opening an empty session. Refuse that silent
/// context loss before launching; stream entries rather than copying history.
fn validate_resume(path: &std::path::Path) -> Result<()> {
    use std::io::BufRead;
    let file = std::fs::File::open(path)
        .map_err(|error| invalid(format!("Pi resume session: {error}")))?;
    let mut entries = 0usize;
    for line in std::io::BufReader::new(file).lines() {
        let line = line?;
        if line.trim().is_empty() {
            continue;
        }
        let entry: Value = serde_json::from_str(&line)
            .map_err(|error| invalid(format!("Pi resume JSONL entry {}: {error}", entries + 1)))?;
        if entries == 0 {
            require(
                entry["type"] == "session"
                    && entry["version"] == 3
                    && entry["id"].as_str().is_some_and(|id| !id.is_empty()),
                "Pi resume requires a version 3 session header with id",
            )?;
        } else {
            require(
                entry["type"].as_str().is_some_and(|kind| !kind.is_empty())
                    && entry["id"].as_str().is_some_and(|id| !id.is_empty()),
                "Pi resume entry requires type and id",
            )?;
        }
        entries += 1;
    }
    require(entries > 1, "Pi resume session has no durable history")
}

impl PiLaunchState {
    pub(crate) fn submitted_activity(&self) -> Result<Vec<(&'static str, Value)>> {
        let Some(status) = self.status()? else {
            return Ok(Vec::new());
        };
        let submitted = self.submitted.lock().map_err(invalid)?;
        let Some((_, generation)) = submitted.as_ref() else {
            return Ok(Vec::new());
        };
        let mut activity: Vec<_> = ["error", "retrying", "recovered", "progress"]
            .into_iter()
            .filter_map(|kind| {
                let event = &status["activity"][kind];
                (event["sequence"].as_u64().is_some()
                    && event["generation"]
                        .as_u64()
                        .is_some_and(|value| value > *generation)
                    && event["failure_generation"]
                        .as_u64()
                        .is_none_or(|value| value > *generation))
                .then(|| (kind, event.clone()))
            })
            .collect();
        activity.sort_unstable_by_key(|(_, event)| event["sequence"].as_u64());
        Ok(activity)
    }

    /// None until Pi has observed an agent start after this prompt was submitted.
    pub(crate) fn submitted_turn(&self) -> Result<Option<PiTurn>> {
        let Some(status) = self.status()? else {
            return Ok(None);
        };
        let Some(generation) = self
            .submitted
            .lock()
            .map_err(invalid)?
            .as_ref()
            .map(|s| s.1)
        else {
            return Ok(None);
        };
        if status["generation"]
            .as_u64()
            .is_none_or(|current| current <= generation)
        {
            return Ok(None);
        }
        Ok(Some(PiTurn {
            idle: status["idle"]
                .as_bool()
                .ok_or_else(|| invalid("Pi status lacks an idle state"))?,
            final_error: final_error(&status["activity"], generation, self.acknowledged(&status)?),
        }))
    }

    /// Whether the adapter has observed a later agent generation for this
    /// exact submitted prompt.  This is positive provider evidence, unlike a
    /// missing MCP call or terminal silence.
    pub(crate) fn submission_acknowledged(&self) -> Result<bool> {
        let Some(status) = self.status()? else {
            return Ok(false);
        };
        let submitted = self.submitted.lock().map_err(invalid)?;
        let Some((_, generation)) = submitted.as_ref() else {
            return Ok(false);
        };
        Ok(status["generation"]
            .as_u64()
            .is_some_and(|current| current > *generation))
    }

    pub(crate) fn track_submission(&self, turn: &str) -> Result<()> {
        let status = self
            .status()?
            .ok_or_else(|| invalid("Pi extension is not ready"))?;
        let generation = status["generation"]
            .as_u64()
            .ok_or_else(|| invalid("Pi status lacks an agent generation"))?;
        *self.submitted.lock().map_err(invalid)? = Some((turn.to_owned(), generation));
        Ok(())
    }

    /// Private control v1: each request carries launch identity, turn and a
    /// unique nonce. A subsequent prompt waits for that exact idle acknowledgement.
    pub(crate) fn request_idle(&self, turn: &str, abort: bool) -> Result<()> {
        let nonce = uuid::Uuid::new_v4().to_string();
        let path = self.status.with_file_name("control.json");
        let temporary = path.with_extension("tmp");
        let submitted = self.submitted.lock().map_err(invalid)?;
        let (submitted_turn, generation) = submitted
            .as_ref()
            .ok_or_else(|| invalid("Pi control has no submitted turn"))?;
        require(
            submitted_turn == turn,
            "Pi control belongs to a different submitted turn",
        )?;
        let control = json!({"version":1,"launch_id":self.expected["launch_id"], "after_generation":generation,
            "turn":turn,"nonce":nonce,"abort":abort});
        std::fs::write(&temporary, control.to_string())?;
        std::fs::rename(temporary, path)?;
        *self.pending.lock().map_err(invalid)? = Some(nonce);
        Ok(())
    }

    pub(crate) fn idle_confirmed(&self) -> Result<bool> {
        match self.status()? {
            Some(status) => self.acknowledged(&status),
            None => Ok(false),
        }
    }

    /// Whether `status` is idle and answers the last control request.
    fn acknowledged(&self, status: &Value) -> Result<bool> {
        let pending = self.pending.lock().map_err(invalid)?;
        Ok(status["idle"] == true
            && pending
                .as_deref()
                .is_none_or(|nonce| status["ack"].as_str() == Some(nonce)))
    }

    pub(crate) fn alias(&self) -> &str {
        self.expected["alias"].as_str().expect("generated alias")
    }

    /// Pi's built-in MCP extension reports failed connections as operational UI
    /// lines. Only this launch's alias can fail this session.
    pub(crate) fn check_transport(&self, screen: &str) -> Result<()> {
        let prefix = format!("{}: ", self.alias());
        for line in screen.lines().map(str::trim) {
            if let Some(reason) = line.strip_prefix(&prefix)
                && (reason.starts_with("failed:") || reason.starts_with("needs sign-in"))
            {
                return Err(invalid(format!("Pi MCP transport: {reason}")));
            }
            if line.starts_with("MCP failed to load:") {
                return Err(invalid(format!("Pi MCP transport: {line}")));
            }
        }
        Ok(())
    }

    /// A provider-confirmed startup boundary from the adapter's own validated
    /// status.  Generation zero and idle are important: a later agent turn's
    /// readiness must not be mistaken for completion of startup history.
    pub(crate) fn startup_boundary(&self) -> Result<Option<String>> {
        let Some(status) = self.status()? else {
            return Ok(None);
        };
        if status["generation"].as_u64() == Some(0) && status["idle"] == true {
            Ok(Some(format!(
                "state=ready generation=0 idle=true session={}",
                status["actual"]["session_id"].as_str().unwrap_or("unbound")
            )))
        } else {
            Ok(None)
        }
    }

    /// False means the extension has not published its first status yet.
    pub(crate) fn poll(&self) -> Result<bool> {
        self.status().map(|status| status.is_some())
    }

    fn status(&self) -> Result<Option<Value>> {
        self.read_status()
            .map_err(|error| invalid(format!("{CONFIGURATION_ERROR} {error}")))
    }

    fn read_status(&self) -> Result<Option<Value>> {
        let bytes = match std::fs::read(&self.status) {
            Ok(bytes) => bytes,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(invalid(format!("Pi extension status: {error}"))),
        };
        let status: Value = serde_json::from_slice(&bytes)
            .map_err(|error| invalid(format!("Pi extension status JSON: {error}")))?;
        require(
            status["version"] == 1,
            "Pi extension status version mismatch",
        )?;
        for key in [
            "launch_id",
            "alias",
            "session_file",
            "cwd",
            "model",
            "effort",
            "wrapper_model",
        ] {
            require(
                status.get(key) == self.expected.get(key),
                &format!("Pi extension status {key} mismatch"),
            )?;
        }
        match status["state"].as_str() {
            Some("ready") => {
                for key in ["session_file", "cwd"] {
                    require(
                        status["actual"][key] == self.expected[key],
                        &format!("Pi actual {key} mismatch"),
                    )?;
                }
                Ok(Some(status))
            }
            Some("error") => Err(invalid(format!(
                "Pi extension: {}",
                status["error"].as_str().unwrap_or("missing error reason")
            ))),
            _ => Err(invalid("Pi extension status has an invalid state")),
        }
    }
}

/// The provider error of this turn that Pi gave up on: the run settled
/// without an abort and nothing followed the error. A Pi without
/// `agent_settled` never publishes `settled`; there a confirmed idle Pi whose
/// last activity is the error has given up.
fn final_error(activity: &Value, submitted: u64, idle: bool) -> Option<String> {
    let error = &activity["error"];
    let failed = error["sequence"].as_u64()?;
    let of_this_turn = error["generation"]
        .as_u64()
        .is_some_and(|generation| generation > submitted);
    let followed = ["retrying", "recovered", "progress"]
        .iter()
        .any(|kind| activity[kind]["sequence"].as_u64() > Some(failed));
    let settled = &activity["settled"];
    let gave_up = match settled["sequence"].as_u64() {
        Some(at) => at > failed && settled["aborted"] != true,
        None => idle,
    };
    (of_this_turn && !followed && gave_up)
        .then(|| error["error"].as_str().map(str::to_owned))
        .flatten()
}

#[cfg(test)]
mod tests;
