//! Explicit routing and workspace policy for the lean runtime.

mod catalog;
mod diagnostics;
mod discovery;
mod model;
mod resolution;
pub(crate) mod review_risks;
pub use model::*;

/// Only configuration format accepted by this build.
pub const SCHEMA_VERSION: u32 = 6;
#[cfg(test)]
#[path = "config/risk_tests.rs"]
mod risk_tests;
#[cfg(test)]
#[path = "config/tests.rs"]
mod tests;
pub mod validation;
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
        Self::from_toml(&std::fs::read_to_string(path)?).map_err(|error| {
            Error::Invalid(format!("configuration file {}: {error}", path.display()))
        })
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

    /// Detailed validation result for frontends that need to associate issues
    /// with fields or sections.  The list is empty for a valid configuration.
    pub fn validate_with_issues(&self) -> std::result::Result<(), Vec<ValidationIssue>> {
        let issues = self.validation_issues();
        if issues.is_empty() {
            Ok(())
        } else {
            Err(issues)
        }
    }

    /// Compatibility wrapper retained for runtime and existing callers.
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
        let route = match self.routing.get(&work_kind) {
            Some(route) => route,
            // Advisory kinds (e.g. ui_design) may have no routing table: an
            // on-demand consult falls back to the research or analysis route's
            // profiles so no config churn is required. See ADVISORY_PLANNING_KINDS.
            None if crate::lean::tasks::ADVISORY_PLANNING_KINDS.contains(&work_kind) => self
                .routing
                .get(&WorkKind::Research)
                .or_else(|| self.routing.get(&WorkKind::Analysis))
                .ok_or_else(|| {
                    Error::Invalid(
                        "no explicit route for requested work; provider fallback is forbidden"
                            .into(),
                    )
                })?,
            None => {
                return Err(Error::Invalid(
                    "no explicit route for requested work; provider fallback is forbidden".into(),
                ));
            }
        };
        Ok(if role == RoleKind::Reviewer {
            &route.reviewer
        } else {
            &route.executor
        })
    }
}
