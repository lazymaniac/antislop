//! What the user chose for the screen, kept for the next start.
//! It belongs to the user, not to a project, and lives beside the list of
//! projects; `antislop.toml` is not touched.

use crate::Result;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Preferences {
    /// The graph is drawn as an office building.
    pub office_view: bool,
    /// The terminal tells when something waits for a user who is not there.
    pub notifications: bool,
    /// Whether pictures use the finest pixels; unset, the terminal decides.
    pub fine_pixels: Option<bool>,
}

impl Default for Preferences {
    fn default() -> Self {
        Self {
            office_view: false,
            notifications: true,
            fine_pixels: None,
        }
    }
}

/// The file that keeps them.
#[derive(Debug, Clone)]
pub struct Kept {
    file: PathBuf,
}

impl Kept {
    /// In the shared user configuration directory.
    pub fn from_env() -> Result<Self> {
        Ok(Self::at(&super::paths::config_dir()?))
    }

    pub fn at(dir: &Path) -> Self {
        Self {
            file: dir.join("preferences.json"),
        }
    }

    /// The last choice, or the usual look where there is none to be read.
    pub fn read(&self) -> Preferences {
        super::paths::read_user_file(&self.file).unwrap_or_default()
    }

    /// A choice that cannot be kept still holds until the end, so the error
    /// is only worth a word.
    pub fn write(&self, preferences: Preferences) -> Result<()> {
        super::paths::write_user_file(&self.file, &preferences)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_choice_outlives_the_start_and_a_damaged_file_is_the_usual_look() {
        let config = tempfile::tempdir().unwrap();
        let kept = Kept::at(&config.path().join("antislop"));
        assert_eq!(kept.read(), Preferences::default());
        let office = Preferences {
            office_view: true,
            ..Preferences::default()
        };
        kept.write(office).unwrap();
        assert_eq!(Kept::at(&config.path().join("antislop")).read(), office);
        for text in ["garbage", "{}", r#"{"office_view": "yes"}"#] {
            std::fs::write(&kept.file, text).unwrap();
            assert_eq!(kept.read(), Preferences::default(), "{text}");
        }
        // A choice of a later version is no reason to forget this one.
        std::fs::write(&kept.file, r#"{"office_view": true, "later": 1}"#).unwrap();
        assert_eq!(kept.read(), office);
    }
}
