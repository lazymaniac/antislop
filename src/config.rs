//! Explicit routing and workspace policy for the lean runtime.

mod catalog;
mod diagnostics;
mod discovery;
mod model;
mod resolution;
pub(crate) mod review_risks;
#[cfg(test)]
mod risk_tests;
#[cfg(test)]
mod tests;
#[cfg(test)]
pub(crate) use tests::discovery_script;
pub mod validation;
pub use model::*;
pub use validation::ValidationIssue;

use crate::{Error, Result, require};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

#[cfg(test)]
pub(crate) use catalog::catalog_models;
pub(crate) use discovery::{DISCOVERY_TIMEOUT, DiscoveryControl, DiscoveryRun};
pub use discovery::{ListingSource, ModelListing};
pub(crate) use resolution::resolve_command;
pub(crate) use review_risks::{
    effective as effective_review_risks, shipped as shipped_review_risks,
};

/// The shipped template used by `init` and by the test fixtures.
pub(crate) const EXAMPLE_TOML: &str = include_str!("../examples/antislop.toml");
/// The template with a table for every kind of work.
#[cfg(test)]
pub(crate) const EVERY_ROUTE_TOML: &str = include_str!("../tests/fixtures/every-route.toml");

/// Only configuration format accepted by this build.
pub const SCHEMA_VERSION: u32 = 6;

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
    pub fn load(path: &Path) -> Result<Self> {
        let of_file = |error: Error| {
            Error::Invalid(format!("configuration file {}: {error}", path.display()))
        };
        let source = std::fs::read_to_string(path).map_err(|error| {
            let kind = error.kind();
            std::io::Error::new(kind, of_file(error.into()).to_string())
        })?;
        Self::from_toml(&source).map_err(of_file)
    }

    pub fn from_toml(source: &str) -> Result<Self> {
        let config: Self =
            toml::from_str(source).map_err(|error| diagnostics::toml_error(source, error))?;
        config.validate()?;
        Ok(config)
    }

    /// Return every independent semantic issue with its canonical TOML path.
    pub fn validation_issues(&self) -> Vec<ValidationIssue> {
        validation::issues(self)
    }

    /// Refuses a configuration with the first of its issues.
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
        self.validate()?;
        let name = self.profile_name(work_kind, role)?;
        self.resolve_named(name, work_kind, role)
    }

    pub fn resolve_chain(&self, kind: WorkKind, role: RoleKind) -> Result<ProfileChain> {
        let mut chain = ProfileChain::from(self.resolve(kind, role)?);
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

    fn profile_name(&self, work_kind: WorkKind, role: RoleKind) -> Result<&str> {
        let name = self.selected_profile(work_kind, role)?;
        require(
            !(work_kind == WorkKind::Orchestration && role == RoleKind::Executor),
            "orchestration execution uses the explicit Orchestrator role",
        )?;
        Ok(name)
    }

    fn selected_profile(&self, work_kind: WorkKind, role: RoleKind) -> Result<&str> {
        match role {
            RoleKind::Orchestrator => self.orchestrator_profile(work_kind),
            RoleKind::Executor | RoleKind::Reviewer | RoleKind::Planner => {
                self.routed_profile(work_kind, role)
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

    fn routed_profile(&self, work_kind: WorkKind, role: RoleKind) -> Result<&str> {
        require(
            role != RoleKind::Planner || work_kind == WorkKind::Planning,
            "planner role requires planning work",
        )?;
        Ok(if role == RoleKind::Reviewer {
            self.reviewer_profile(work_kind)
        } else {
            self.executor_profile(work_kind)
        })
    }

    /// The profile that does this kind of work: its exception, or else the
    /// orchestrator's.
    pub(crate) fn executor_profile(&self, kind: WorkKind) -> &str {
        let own = self.routing.get(&kind);
        own.and_then(|route| route.executor.as_deref())
            .unwrap_or(&self.orchestrator.profile)
    }

    /// The profile that reviews this kind of work: its exception, or else the
    /// one that reviews plans.
    pub(crate) fn reviewer_profile(&self, kind: WorkKind) -> &str {
        [kind, WorkKind::Orchestration]
            .iter()
            .find_map(|kind| self.routing.get(kind)?.reviewer.as_deref())
            .unwrap_or(&self.orchestrator.profile)
    }
}
