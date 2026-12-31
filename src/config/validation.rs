//! What settings have to meet before anything runs with them.

use super::{CommandLine, Config, EVERY_CHANGE, OwnAgent, Profile, ProviderKind, WorkKind};
use crate::lean::agent;
use crate::lean::tasks::kind_of_agent;
use crate::{Error, Result, require};

/// Fails with the first problem, in words for the user.
pub(super) fn validate(config: &Config) -> Result<()> {
    for (provider, settings) in &config.providers {
        let name = agent::name(*provider);
        validate_command(&settings.command).map_err(of(format!("command of {name}")))?;
    }
    for (name, profile) in &config.profiles {
        validate_profile(config, name, profile).map_err(of(format!("profile {name}")))?;
    }
    for (name, agent) in &config.agents {
        validate_agent(name, agent).map_err(of(format!("agent {name}")))?;
    }
    validate_routing(config)?;
    super::review_risks::validate(config)?;
    for command in config.commands.values() {
        validate_text(&command.run).map_err(of("project command".into()))?;
    }
    match config.code_size.problem() {
        Some((limit, problem)) => Err(Error::Invalid(format!("{limit} {problem}"))),
        None => Ok(()),
    }
}

/// Says what an error is about.
fn of(subject: String) -> impl Fn(Error) -> Error {
    move |error| Error::Invalid(format!("{subject}: {error}"))
}

fn validate_command(command: &CommandLine) -> Result<()> {
    require(!command.0.is_empty(), "it must name at least a program")?;
    command.0.iter().try_for_each(|part| validate_text(part))
}

fn validate_text(text: &str) -> Result<()> {
    let written = !text.trim().is_empty() && !text.chars().any(char::is_control);
    require(
        written,
        "a text must not be empty or hold control characters",
    )
}

fn validate_profile(config: &Config, name: &str, profile: &Profile) -> Result<()> {
    require(
        is_identifier(name),
        "a name has only letters, digits, underscores and hyphens",
    )?;
    let provider = agent::name(profile.provider);
    require(
        config.providers.contains_key(&profile.provider),
        &format!("no command is set for {provider}"),
    )?;
    if let Some(command) = &profile.command {
        validate_command(command).map_err(of("command".into()))?;
    }
    if let Some(model) = &profile.model {
        validate_text(model).map_err(of("model".into()))?;
    }
    for (index, fallback) in profile.fallback.iter().enumerate() {
        require(
            config.profiles.contains_key(fallback),
            &format!("its fallback {fallback} does not exist"),
        )?;
        require(
            !profile.fallback[..index].contains(fallback),
            &format!("it names the fallback {fallback} twice"),
        )?;
    }
    validate_fallback_path(config, &mut vec![name])
}

/// Refuses a chain of fallbacks that comes back to where it started. `path`
/// holds the profiles from the first one to the one at hand.
fn validate_fallback_path<'a>(config: &'a Config, path: &mut Vec<&'a str>) -> Result<()> {
    let current = config.profiles.get(path[path.len() - 1]);
    for next in current.iter().flat_map(|profile| &profile.fallback) {
        let returns = path[0] == next;
        path.push(next);
        require(
            !returns,
            &format!("its fallbacks come back to it: {}", path.join(" → ")),
        )?;
        // Another cycle on the way is reported with the profile it starts at.
        if !path[..path.len() - 1].contains(&next.as_str()) {
            validate_fallback_path(config, path)?;
        }
        path.pop();
    }
    Ok(())
}

fn is_identifier(name: &str) -> bool {
    let allowed = |byte: u8| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_');
    !name.is_empty() && name.bytes().all(allowed)
}

fn validate_agent(name: &str, agent: &OwnAgent) -> Result<()> {
    check_agent_name(name)?;
    validate_text(&agent.task).map_err(of("what it does".into()))
}

/// Whether the user can call an agent `name`. It also stands in lists of
/// agents, which commas divide.
pub(crate) fn check_agent_name(name: &str) -> Result<()> {
    let allowed = |letter: char| letter.is_alphanumeric() || " -_".contains(letter);
    require(
        name.chars().any(char::is_alphanumeric) && name.chars().all(allowed) && name.trim() == name,
        "a name has only letters, digits, spaces, underscores and hyphens",
    )?;
    require(
        kind_of_agent(name) == WorkKind::Custom && name != EVERY_CHANGE && name != "none",
        "antislop uses this name itself",
    )
}

fn validate_routing(config: &Config) -> Result<()> {
    let known = |user: &str, name: &str| {
        let problem = format!("{user} uses the profile {name}, which does not exist");
        require(config.profiles.contains_key(name), &problem)
    };
    known("the orchestrator", &config.orchestrator.profile)?;
    for (agent, route) in &config.routing {
        for name in [&route.executor, &route.reviewer].into_iter().flatten() {
            known(agent, name)?;
        }
    }
    Ok(())
}

impl Config {
    /// What works but is worth a word.
    pub fn warnings(&self) -> Vec<String> {
        let profiles = self.profiles.iter();
        profiles
            .flat_map(|(name, profile)| self.profile_warnings(name, profile))
            .collect()
    }

    /// A fallback on the same CLI often stops together with its profile.
    pub(crate) fn profile_warnings(&self, name: &str, profile: &Profile) -> Vec<String> {
        let provider = agent::name(profile.provider);
        let same = |fallback: &&String| {
            let other = self.profiles.get(*fallback);
            other.is_some_and(|other| other.provider == profile.provider)
        };
        let shared = profile.fallback.iter().filter(same).map(|fallback| {
            format!("profile {name}: its fallback {fallback} also runs on {provider}, so it may share the same quota or login")
        });
        let ignored = profile.provider == ProviderKind::Gemini && !self.users_of(name).is_empty();
        let effort = format!("profile {name}: Gemini has no setting for the effort");
        shared.chain(ignored.then_some(effort)).collect()
    }
}
