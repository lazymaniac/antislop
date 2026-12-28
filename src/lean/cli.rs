//! The commands of `antislop`. The largest is `antislop chat`: talk to the
//! orchestrator. In a terminal without a message
//! it opens the TUI; otherwise it prints events line by line. Either way the
//! project's daemon does the work, so it goes on after the frontend exits.
//! Lines typed while agents work are accepted at once and answered in the
//! orchestrator's next turn. Reviewed plans wait for explicit user acceptance;
//! `/resume` runs again what the last plan left unfinished, `/cancel` stops running
//! work.

use super::daemon::{Client, Request};
use super::paths::ProjectState;
use crate::Result;
use std::path::{Path, PathBuf};

mod activation;
mod bootstrap;
pub use bootstrap::bootstrap;
mod chat;
mod presentation;
mod setup;
pub use activation::activate;
pub use presentation::{describe, review_lines, summary_card};
pub use setup::setup;

/// Select the configuration without creating files or directories.
/// An explicit path or an existing project file never falls back on error.
pub fn resolve_config(project: &Path, explicit: Option<&Path>) -> Result<PathBuf> {
    if let Some(path) = explicit {
        return checked_config(&project.join(path));
    }
    let local = project.join("antislop.toml");
    match std::fs::symlink_metadata(&local) {
        Ok(_) => return checked_config(&local),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => return Err(error.into()),
    }
    let global = super::paths::config_dir()?.join("antislop.toml");
    match std::fs::symlink_metadata(&global) {
        Ok(_) => checked_config(&global),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            Err(crate::Error::Invalid(format!(
                "no configuration at {} or {} (use --config FILE to select another file)",
                local.display(),
                global.display()
            )))
        }
        Err(error) => Err(error.into()),
    }
}

fn checked_config(path: &Path) -> Result<PathBuf> {
    path.canonicalize().map_err(|error| {
        crate::Error::Invalid(format!("configuration {}: {error}", path.display()))
    })
}

pub struct Options {
    pub project: PathBuf,
    pub config: PathBuf,
    /// The directory given with `--state`; none selects the project's own.
    pub state: Option<PathBuf>,
    pub conversation: Option<String>,
    pub new: bool,
    pub message: Option<String>,
}

impl Options {
    pub fn parse(args: &[String]) -> Result<Self> {
        let project = std::env::current_dir()?.canonicalize()?;
        let parsed = ParsedArgs::parse(args)?;
        let state = parsed.state.map(|state| project.join(state));
        let config = resolve_config(&project, parsed.config.as_deref())?;
        Ok(Self {
            project,
            config,
            state,
            conversation: parsed.conversation,
            new: parsed.new,
            message: (!parsed.words.is_empty()).then(|| parsed.words.join(" ")),
        })
    }

    /// Creates the explicitly selected or the project's private state directory.
    pub fn prepare(&self) -> Result<ProjectState> {
        let mut state = match &self.state {
            Some(path) => {
                super::daemon::private_directory(path)?;
                ProjectState {
                    path: path.clone(),
                    notice: None,
                }
            }
            None => super::paths::open_project_state(&self.project)?,
        };
        state.path = state.path.canonicalize()?;
        Ok(state)
    }

    /// The conversation to show: the one asked for, else the latest for this
    /// project unless `--new`, else a new one.
    pub fn conversation(&self, client: &Client) -> Result<String> {
        if let Some(id) = &self.conversation {
            return Ok(id.clone());
        }
        if !self.new
            && let Some(id) = self.latest(client)?
        {
            return Ok(id);
        }
        Ok(client.call(&Request::Control(
            crate::lean::daemon::ControlRequest::StartIn {
                project: self.project.to_string_lossy().into_owned(),
            },
        ))?["id"]
            .as_str()
            .unwrap_or_default()
            .to_owned())
    }

    /// This project's latest conversation.
    pub fn latest(&self, client: &Client) -> Result<Option<String>> {
        let project = self.project.to_string_lossy();
        Ok(client
            .call(&Request::Control(
                crate::lean::daemon::ControlRequest::Conversations,
            ))?
            .as_array()
            .into_iter()
            .flatten()
            .filter(|conversation| conversation["project"] == project.as_ref())
            .max_by_key(|conversation| conversation["created_ms"].as_i64())
            .and_then(|conversation| conversation["id"].as_str().map(str::to_owned)))
    }
}

#[derive(Default)]
struct ParsedArgs {
    config: Option<PathBuf>,
    state: Option<PathBuf>,
    conversation: Option<String>,
    new: bool,
    words: Vec<String>,
}

impl ParsedArgs {
    fn parse(args: &[String]) -> Result<Self> {
        let mut parsed = Self::default();
        let mut args = args.iter();
        while let Some(arg) = args.next() {
            parsed.apply(arg, &mut args)?;
        }
        Ok(parsed)
    }

    fn apply(&mut self, arg: &str, args: &mut std::slice::Iter<'_, String>) -> Result<()> {
        match arg {
            "--config" => self.config = Some(PathBuf::from(option_value(arg, args)?)),
            "--state" => self.state = Some(PathBuf::from(option_value(arg, args)?)),
            "--conversation" => self.conversation = Some(option_value(arg, args)?),
            "--new" => self.new = true,
            flag if flag.starts_with("--") => {
                return Err(crate::Error::Invalid(format!("unknown option {flag}")));
            }
            word => self.words.push(word.to_owned()),
        }
        Ok(())
    }
}

fn option_value(flag: &str, args: &mut std::slice::Iter<'_, String>) -> Result<String> {
    args.next()
        .cloned()
        .ok_or_else(|| crate::Error::Invalid(format!("{flag} requires a value")))
}

/// `antislop doctor`: whether the configuration loads and every profile's
/// CLI can be launched.
pub fn doctor(args: &[String]) -> Result<()> {
    let options = Options::parse(args)?;
    let state = match options.state {
        Some(state) => Some(state),
        None => super::paths::find_project_state(&options.project)?,
    };
    let healthy = super::doctor::report(
        &options.project,
        &options.config,
        state.as_deref(),
        &mut std::io::stdout(),
    )?;
    crate::require(healthy, "some profiles cannot be launched")
}

/// `antislop init [--force]`: a first `antislop.toml` for this project.
pub fn init(args: &[String]) -> Result<()> {
    let force = match args {
        [] => false,
        [flag] if flag == "--force" => true,
        _ => {
            return Err(crate::Error::Invalid(
                "usage: antislop init [--force]".into(),
            ));
        }
    };
    super::doctor::init(&std::env::current_dir()?, force, &mut std::io::stdout())?;
    Ok(())
}

/// `antislop stop`: stops the existing daemon without starting one or loading
/// the configuration.
pub fn stop(args: &[String]) -> Result<()> {
    let mut state = None;
    let mut force = false;
    let mut args = args.iter();
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--state" => {
                state = Some(PathBuf::from(args.next().ok_or_else(|| {
                    crate::Error::Invalid("--state requires a value".into())
                })?));
            }
            "--force" => force = true,
            _ => return Err(crate::Error::Invalid(format!("unknown stop option {arg}"))),
        }
    }
    let state = match state {
        Some(state) => Some(state),
        None => super::paths::find_project_state(&std::env::current_dir()?)?,
    };
    let stopped = match state {
        Some(state) => Client::stop(&state, force)?,
        None => false,
    };
    if stopped {
        println!("daemon stopped");
    } else {
        println!("daemon is not running");
    }
    Ok(())
}

pub fn chat(args: &[String]) -> Result<()> {
    chat::run(args)
}

#[cfg(test)]
#[path = "cli/tests.rs"]
mod tests;
