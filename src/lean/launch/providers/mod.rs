use super::super::agent::Spec;
use super::super::mcp::{Gateway, SERVER};
use super::Launch;
use crate::config::ProviderKind;
use crate::{Error, Result};
use portable_pty::CommandBuilder;
use serde_json::{Value, json};
mod agy;
mod claude;
mod codex;
#[path = "../common.rs"]
mod common;
pub(crate) mod gemini;
mod opencode;
pub(crate) mod pi;
use common::runtime_args;

const TOKEN_ENV: &str = "ANTISLOP_MCP_TOKEN";
const PARENT_SESSION_ENV: [&str; 7] = [
    "CLAUDECODE",
    "CLAUDE_CODE_CHILD_SESSION",
    "CLAUDE_CODE_SESSION_ID",
    "CLAUDE_CODE_BRIDGE_SESSION_ID",
    "CLAUDE_CODE_MESSAGING_SOCKET",
    "CLAUDE_CODE_MESSAGING_TOKEN",
    "CLAUDE_CODE_SESSION_ATTENDED",
];

/// Whether the one-time setup of `provider`'s CLI is in place. A launch without
/// it fails with this error before anything is spawned.
pub(crate) fn setup_ready(provider: ProviderKind) -> Result<()> {
    match provider {
        ProviderKind::Agy => agy::agy_ready(),
        ProviderKind::Gemini => gemini::gemini_ready(),
        _ => Ok(()),
    }
}

pub(crate) fn command(spec: &Spec, gateway: &Gateway) -> Result<Launch> {
    let mut command = CommandBuilder::new(&spec.binary);
    command.cwd(&spec.cwd);
    command.env("TERM", "xterm-256color");
    runtime_args(&mut command, spec);

    let mut session = spec.resume.clone();
    let mut pi = None;
    match spec.provider {
        ProviderKind::Claude => session = claude::claude(&mut command, spec, gateway),
        ProviderKind::Codex => codex::codex(&mut command, spec, gateway),
        ProviderKind::Opencode => opencode::opencode(&mut command, spec, gateway)?,
        ProviderKind::Agy => agy::agy(&mut command, spec, gateway)?,
        ProviderKind::Gemini => gemini::gemini(&mut command, spec, gateway)?,
        ProviderKind::Pi => {
            let (id, state) = pi::prepare(&mut command, spec, gateway)?;
            session = Some(id);
            pi = Some(state);
        }
    }
    Ok(Launch {
        command,
        session,
        pi,
    })
}

fn append_directories(command: &mut CommandBuilder, spec: &Spec) {
    for dir in &spec.add_dirs {
        command.arg("--add-dir");
        command.arg(dir);
    }
}

fn append_provider_options(command: &mut CommandBuilder, spec: &Spec) {
    append_directories(command, spec);
    if let Some(model) = &spec.model {
        command.args(["--model", model]);
    }
    if let Some(effort) = &spec.effort {
        command.args(["--effort", effort]);
    }
}
