//! What a review looks for: everything that makes code good, or only what makes
//! it unsafe.

use super::{Check, Source};
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Topic {
    #[default]
    Everything,
    /// Weaknesses in the code, and dependencies that are behind or unsafe.
    Security,
}

impl Topic {
    /// The topic of a stored review, told from its checks.
    pub fn of(inventory: &[Check]) -> Self {
        match inventory
            .iter()
            .any(|check| check.source == Source::Security)
        {
            true => Self::Security,
            false => Self::Everything,
        }
    }

    /// What a request leaves out, so that a daemon from before reads it.
    pub fn is_everything(&self) -> bool {
        *self == Self::Everything
    }

    pub fn other(self) -> Self {
        match self {
            Self::Everything => Self::Security,
            Self::Security => Self::Everything,
        }
    }
}
