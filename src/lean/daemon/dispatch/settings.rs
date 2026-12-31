//! The settings, which a frontend reads as a whole and changes one by one.

use super::*;
use crate::config::{Change, Scope, Settings};

pub(super) fn get(context: &Context<'_>) -> Result<Value> {
    let settings = Settings::load(context.config, Some(&context.core.state))?;
    Ok(serde_json::to_value(settings)?)
}

/// Answers with the settings after the change.
pub(super) fn change(context: &Context<'_>, scope: Scope, changes: &[Change]) -> Result<Value> {
    let core = context.core;
    let _alone = core.config.updating();
    let settings = Settings::change(context.config, Some(&core.state), scope, changes)?;
    core.replace_config(settings.config()?);
    core.config.set_modified(modified(context.config));
    Ok(serde_json::to_value(settings)?)
}

#[cfg(test)]
mod tests;
