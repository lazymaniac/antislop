//! What a review of a whole project would cover, for the offer to make one.

use super::size::holds_source;
use super::{Scope, resolve};
use crate::Result;
use serde::Serialize;
use std::path::Path;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub struct ProjectSize {
    pub files: usize,
    pub lines: usize,
}

/// `None` when the project holds no source code.
pub fn tally_whole_project(project: &Path) -> Result<Option<ProjectSize>> {
    let resolved = resolve(project, &Scope::Project)?;
    let size = ProjectSize {
        files: resolved.files.len(),
        lines: resolved.lines,
    };
    Ok(holds_source(project, &resolved)?.then_some(size))
}
