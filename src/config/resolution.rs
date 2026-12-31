//! Which command starts a profile's CLI.

use super::{Profile, ProviderConfig};
use crate::{Error, Result};
use std::path::PathBuf;

/// The program and its arguments: the profile's own command, or else the one of
/// its provider.
pub(crate) fn resolve_command(
    provider: &ProviderConfig,
    profile: &Profile,
) -> Result<(PathBuf, Vec<String>)> {
    let command = profile.command.as_ref().unwrap_or(&provider.command);
    let empty = || Error::Invalid("the command must name at least a program".into());
    command.split().ok_or_else(empty)
}
