use super::*;
use crate::lean::agent;

pub(super) fn route(context: &Context<'_>, request: ControlRequest) -> Result<Value> {
    use ControlRequest::*;
    let core = context.core;
    let project = context.project;
    match request {
        Identity => identity(context),
        GetConfig => config::get_config(context),
        SetConfig {
            toml,
            expected_revision,
        } => config::set_config(context, toml, expected_revision),
        Shutdown => {
            require(
                !core.busy(),
                "the daemon is executing work; use antislop stop --force to cancel it",
            )?;
            core.cancel_operations();
            activation::cancel_all(core)?;
            std::fs::write(core.state.join("stopped"), [])?;
            core.native.shutdown()?;
            Ok(Value::Null)
        }
        ForceShutdown => {
            stop_all(core)?;
            Ok(Value::Null)
        }
        Conversations => Ok(json!(core.conversations()?)),
        Attention => Ok(json!(core.attention()?)),
        Start => Ok(json!(core.start(project)?)),
        StartIn { project: target } => {
            let path = Path::new(&target).canonicalize()?;
            require(
                core.store
                    .repository_id(&project.to_string_lossy())?
                    .as_deref()
                    == Some(crate::lean::paths::project_identity(&path)?.as_str()),
                "project belongs to another repository; open its own runtime state",
            )?;
            Ok(json!(core.start(&path)?))
        }
        ActivateRuntime {
            request_id,
            executable,
            path,
            conversation,
            task,
        } => activation::request(
            core,
            project,
            context.config,
            Path::new(&executable),
            path.as_deref(),
            conversation.as_deref(),
            task.as_deref(),
            request_id.as_deref(),
        ),
        RuntimeActivationStatus => activation::status(&core.state, None),
        RuntimeActivationOperation { request_id } => {
            activation::status(&core.state, Some(&request_id))
        }
        CancelRuntimeActivation { request_id } => activation::cancel_operation(core, &request_id),
        ClassifyRuntimeFailure {
            conversation,
            message,
            reason,
        } => {
            context.check_conversation(&conversation)?;
            core.store
                .classify_preflight_failure(&conversation, message, &reason)
        }
        RuntimeNotice { conversation, text } => {
            context.check_conversation(&conversation)?;
            require(
                !text.trim().is_empty() && text.len() <= 8192,
                "runtime notice must contain 1–8192 bytes",
            )?;
            let message = core
                .store
                .add_message(&conversation, crate::lean::RUNTIME, &text)?;
            core.wake(&conversation);
            Ok(json!({"recorded":true,"message":message.seq}))
        }
    }
}

fn identity(context: &Context<'_>) -> Result<Value> {
    let core = context.core;
    let project = context.project;
    let config = context.config;
    let _guard = core.config.updating();
    Ok(json!({
        "build": build(),
        "capabilities": super::super::version_info()["capabilities"],
        "busy": core.busy(),
        "pid": std::process::id(),
        "project": project,
        "project_identity": core.store.repository_id(&project.to_string_lossy())?,
        "config": config,
        "config_modified": core.config.modified(),
        "launch_path": std::env::var("PATH").ok(),
        "leftovers": core.worktrees.leftovers.get(),
        "launch_error": crate::lean::doctor::preflight(&core.config_snapshot()).err().map(|e|e.to_string()),
    }))
}

fn stop_all(core: &Core) -> Result<()> {
    let lifecycle = core
        .locks
        .session_lifecycle
        .lock()
        .expect("session lifecycle mutex");
    std::fs::write(core.state.join("stopped"), [])?;
    let processes = core.store.recorded_processes();
    let turns = core.store.interrupt_running_turns();
    let tasks = core.store.interrupt_unfinished_tasks();
    let revisions = core.store.interrupt_revision_jobs();
    drop(lifecycle);
    let recorded = processes.as_deref().unwrap_or_default();
    let (_, cancelled) = agent::reap_all(recorded, || cancel_running(core));
    let native = core.native.shutdown();
    cancelled?;
    native?;
    processes?;
    turns?;
    tasks?;
    revisions?;
    Ok(())
}

fn cancel_running(core: &Core) -> Result<()> {
    let deadline = Instant::now() + Duration::from_secs(5);
    core.cancel_operations();
    let activations = super::super::activation::cancel_all(core);
    loop {
        for conversation in core.conversations()? {
            core.cancel_for_shutdown(&conversation.id);
        }
        if !core.busy() || Instant::now() >= deadline {
            break;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    activations
}

#[cfg(test)]
mod tests;
