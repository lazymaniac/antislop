//! Explicit routing and workspace policy for the lean runtime.

mod catalog;
mod checks;
mod discovery;
mod model;
mod resolution;
pub(crate) mod review_risks;
#[cfg(test)]
mod risk_tests;
mod settings;
#[cfg(test)]
mod tests;
mod validation;
pub use checks::*;
pub use model::*;
pub use settings::{Change, SETTINGS_FILE, Scope, Settings};
pub(crate) use validation::check_agent_name;

use crate::lean::tasks::{TaskContract, kind_of_agent, work_kind_name};
use crate::{Error, Result, require};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

#[cfg(test)]
pub(crate) use catalog::catalog_models;
pub(crate) use discovery::{DISCOVERY_TIMEOUT, DiscoveryRun};
pub use discovery::{ListingSource, ModelListing};
pub(crate) use resolution::resolve_command;
#[cfg(test)]
pub(crate) use review_risks::shipped as shipped_review_risks;

/// Settings for tests: one profile, `agent`, does all the work.
#[cfg(test)]
pub(crate) const EXAMPLE_TOML: &str = include_str!("../tests/fixtures/one-profile.toml");
/// The same with a table for every kind of work.
#[cfg(test)]
pub(crate) const EVERY_ROUTE_TOML: &str = include_str!("../tests/fixtures/every-route.toml");

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ResolvedProfile {
    pub profile: String,
    pub provider: ProviderKind,
    pub binary: PathBuf,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub args: Vec<String>,
    pub model: Option<String>,
    pub effort: Effort,
    /// None explicitly means the configured CLI has no native effort control.
    pub native_effort: Option<String>,
    pub work_kind: WorkKind,
    pub role: RoleKind,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProfileChain {
    pub primary: ResolvedProfile,
    pub fallbacks: Vec<ResolvedProfile>,
    /// Whether the configuration names a fallback. `fallbacks` can run empty
    /// while a turn moves along the chain.
    pub has_fallback: bool,
}

/// Who needs a profile.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum ProfileUser {
    /// Also stands for all work without a route of its own.
    Orchestrator,
    /// An agent, as in [`Config::routing`], or its reviewer.
    Agent(String, RoleKind),
    /// A profile that falls back to it.
    Profile(String),
}

impl From<ResolvedProfile> for ProfileChain {
    fn from(primary: ResolvedProfile) -> Self {
        Self {
            primary,
            fallbacks: Vec::new(),
            has_fallback: false,
        }
    }
}

impl Config {
    /// What holds before the user sets anything.
    pub(crate) fn shipped() -> &'static Self {
        static SHIPPED: LazyLock<Config> = LazyLock::new(|| {
            let shipped = Settings::default().config();
            shipped.expect("the shipped settings are valid")
        });
        &SHIPPED
    }

    /// What the shared settings at `path` mean for a project without exceptions.
    pub fn load(path: &Path) -> Result<Self> {
        Settings::load(path, None)?.config()
    }

    /// As `load`, from the text of the file.
    pub fn from_toml(source: &str) -> Result<Self> {
        let invalid = |error: toml::de::Error| Error::Invalid(error.to_string());
        let shared = source.parse().map_err(invalid)?;
        let settings = Settings {
            shared,
            ..Settings::default()
        };
        settings.config()
    }

    /// Refuses settings that nothing could run with.
    pub fn validate(&self) -> Result<()> {
        validation::validate(self)
    }

    fn profile(&self, name: &str) -> Result<&Profile> {
        self.profiles.get(name).ok_or_else(|| {
            Error::Invalid("routing refers to a missing profile; no default is selected".into())
        })
    }

    /// Resolve exact role/work assignments. A reviewer always requires its own
    /// session even when executor and reviewer deliberately use the same CLI.
    pub fn resolve(&self, work_kind: WorkKind, role: RoleKind) -> Result<ResolvedProfile> {
        self.resolve_agent(work_kind_name(work_kind), role)
    }

    fn resolve_agent(&self, agent: &str, role: RoleKind) -> Result<ResolvedProfile> {
        self.validate()?;
        let kind = kind_of_agent(agent);
        let name = self.profile_name(agent, kind, role)?;
        self.resolve_named(name, kind, role)
    }

    pub fn resolve_chain(&self, kind: WorkKind, role: RoleKind) -> Result<ProfileChain> {
        self.agent_chain(work_kind_name(kind), role)
    }

    /// The profiles for the agent that a task is for.
    pub fn task_chain(&self, task: &TaskContract, role: RoleKind) -> Result<ProfileChain> {
        self.agent_chain(task.agent(), role)
    }

    /// The profiles of an agent, as in `routing`, or of its reviewer.
    pub(crate) fn agent_chain(&self, agent: &str, role: RoleKind) -> Result<ProfileChain> {
        let kind = kind_of_agent(agent);
        let mut chain = ProfileChain::from(self.resolve_agent(agent, role)?);
        let mut seen = BTreeSet::new();
        let mut pending = vec![chain.primary.profile.as_str()];
        while let Some(name) = pending.pop() {
            if !seen.insert(name) {
                continue;
            }
            if name != chain.primary.profile {
                chain.fallbacks.push(self.resolve_named(name, kind, role)?);
                chain.has_fallback = true;
            }
            pending.extend(
                self.profile(name)?
                    .fallback
                    .iter()
                    .rev()
                    .map(String::as_str),
            );
        }
        Ok(chain)
    }

    fn resolve_named(
        &self,
        name: &str,
        work_kind: WorkKind,
        role: RoleKind,
    ) -> Result<ResolvedProfile> {
        let profile = self.profile(name)?;
        let provider = self
            .providers
            .get(&profile.provider)
            .ok_or_else(|| Error::Invalid("unconfigured provider".into()))?;
        let (binary, args) = resolve_command(provider, profile)?;
        Ok(ResolvedProfile {
            profile: name.into(),
            provider: profile.provider,
            binary,
            args,
            model: profile.model.clone(),
            effort: profile.effort,
            native_effort: profile
                .provider
                .native_effort(profile.effort)
                .map(str::to_owned),
            work_kind,
            role,
        })
    }

    fn profile_name(&self, agent: &str, work_kind: WorkKind, role: RoleKind) -> Result<&str> {
        let name = self.selected_profile(agent, work_kind, role)?;
        require(
            !(work_kind == WorkKind::Orchestration && role == RoleKind::Executor),
            "orchestration execution uses the explicit Orchestrator role",
        )?;
        Ok(name)
    }

    fn selected_profile(&self, agent: &str, work_kind: WorkKind, role: RoleKind) -> Result<&str> {
        match role {
            RoleKind::Orchestrator => self.orchestrator_profile(work_kind),
            RoleKind::Reviewer => Ok(self.reviewer_profile(agent)),
            RoleKind::Executor => Ok(self.executor_profile(agent)),
            RoleKind::Planner => {
                require(
                    work_kind == WorkKind::Planning,
                    "planner role requires planning work",
                )?;
                Ok(self.executor_profile(agent))
            }
        }
    }

    fn orchestrator_profile(&self, work_kind: WorkKind) -> Result<&str> {
        require(
            work_kind == WorkKind::Orchestration,
            "orchestrator role requires orchestration work",
        )?;
        Ok(&self.orchestrator.profile)
    }

    /// The profile that an agent works with: its own, or else the
    /// orchestrator's.
    pub(crate) fn executor_profile(&self, agent: &str) -> &str {
        let own = self.routing.get(agent);
        own.and_then(|route| route.executor.as_deref())
            .unwrap_or(&self.orchestrator.profile)
    }

    /// The profile that reviews what an agent did: its own reviewer's, or else
    /// the one that reviews plans.
    pub(crate) fn reviewer_profile(&self, agent: &str) -> &str {
        [agent, work_kind_name(WorkKind::Orchestration)]
            .iter()
            .find_map(|agent| self.routing.get(*agent)?.reviewer.as_deref())
            .unwrap_or(&self.orchestrator.profile)
    }

    /// Who works or reviews with the profile `name`, or falls back to it.
    pub(crate) fn users_of(&self, name: &str) -> Vec<ProfileUser> {
        let uses = |used: &Option<String>| used.as_deref() == Some(name);
        let orchestrator = (self.orchestrator.profile == name).then_some(ProfileUser::Orchestrator);
        let known = |agent: &String| {
            self.agents.contains_key(agent) || kind_of_agent(agent) != WorkKind::Custom
        };
        let routes = self.routing.iter().filter(|(agent, _)| known(agent));
        let routes = routes.flat_map(|(agent, route)| {
            let executor = uses(&route.executor).then_some(RoleKind::Executor);
            let reviewer = uses(&route.reviewer).then_some(RoleKind::Reviewer);
            let roles = executor.into_iter().chain(reviewer);
            roles.map(|role| ProfileUser::Agent(agent.clone(), role))
        });
        let fallbacks = self.profiles.iter();
        let fallbacks =
            fallbacks.filter(|(_, profile)| profile.fallback.iter().any(|to| to == name));
        orchestrator
            .into_iter()
            .chain(routes)
            .chain(fallbacks.map(|(user, _)| ProfileUser::Profile(user.clone())))
            .collect()
    }
}
