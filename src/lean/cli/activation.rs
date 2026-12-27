use super::*;
use crate::lean::daemon::ControlRequest;

pub fn activate(args: &[String]) -> Result<()> {
    let mut binary = None;
    let mut task = None;
    let mut status = false;
    let mut cancel = false;
    let mut request_id = None;
    let mut rest = Vec::new();
    let mut args = args.iter();
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--binary" => binary = Some(PathBuf::from(option_value(arg, &mut args)?)),
            "--task" => task = Some(option_value(arg, &mut args)?),
            "--status" => status = true,
            "--cancel" => cancel = true,
            "--request-id" => request_id = Some(option_value(arg, &mut args)?),
            _ => rest.push(arg.clone()),
        }
    }
    crate::require(
        !status || (binary.is_none() && task.is_none()),
        "--status cannot request an activation",
    )?;
    let parsed = ParsedArgs::parse(&rest)?;
    crate::require(
        parsed.words.is_empty() && !parsed.new,
        "unexpected activation arguments",
    )?;
    let project = std::env::current_dir()?;
    let state = match parsed.state {
        Some(state) => Some(project.join(state)),
        None => crate::lean::paths::find_project_state(&project)?,
    };
    if status {
        let request_id = request_id.as_deref();
        let recorded = match &state {
            Some(state) => crate::lean::daemon::activation::status(state, request_id)?,
            None if request_id.is_some() => {
                return Err(crate::Error::Invalid(
                    "unknown activation request ID".into(),
                ));
            }
            None => serde_json::json!({"state": "none"}),
        };
        println!("{}", serde_json::to_string_pretty(&recorded)?);
        return Ok(());
    }
    let state = state.ok_or_else(|| {
        crate::Error::Invalid("daemon is not running: this project has no runtime state".into())
    })?;
    let client = Client::at(&state);
    if cancel {
        let request_id = request_id
            .ok_or_else(|| crate::Error::Invalid("--cancel requires --request-id ID".into()))?;
        println!(
            "{}",
            client.call(&Request::Control(ControlRequest::CancelRuntimeActivation {
                request_id
            }))?
        );
        return Ok(());
    }
    let identity = client.call(&Request::Control(ControlRequest::Identity))?;
    crate::require(
        identity["capabilities"].as_array().is_some_and(|items| {
            items
                .iter()
                .any(|item| item == "runtime_activation_async_v1")
        }),
        "running daemon lacks safe asynchronous activation; rebuild and restart it before requesting activation",
    )?;
    if let Some(config) = parsed.config {
        crate::require(
            identity["config"]
                == project
                    .join(config)
                    .canonicalize()?
                    .to_string_lossy()
                    .as_ref(),
            "activation configuration differs from the running daemon",
        )?;
    }
    let request_id = request_id.unwrap_or_else(crate::id);
    let request = {
        let binary = binary.ok_or_else(|| {
            crate::Error::Invalid("activate requires --binary FILE or --status".into())
        })?;
        ControlRequest::ActivateRuntime {
            request_id: Some(request_id.clone()),
            executable: binary.canonicalize()?.to_string_lossy().into_owned(),
            path: std::env::var("PATH").ok(),
            conversation: parsed.conversation,
            task,
        }
    };
    // Never start, replace or stop a daemon merely to query/request its handoff.
    let result = client.call(&Request::Control(request)).map_err(|error| crate::Error::Invalid(format!(
        "activation request {request_id}: {error}; check: antislop activate --status --request-id {request_id} --state {}",state.display())))?;
    eprintln!("Registered activation request {request_id}");
    println!("{}", serde_json::to_string_pretty(&result)?);
    Ok(())
}
