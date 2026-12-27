//! The reviewed files as the daemon counts them, and the checks of the
//! unfolded ones. One read is out at a time.

use super::super::reply::{FileCheck, FileRow};
use super::Act;
use crate::lean::code_review::CheckStatus;
use std::collections::BTreeMap;

/// What a read is for; what was read for another is read again.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Asked {
    /// The review's revision, which every change of it raises.
    pub revision: u64,
    pub states: Vec<CheckStatus>,
    pub text: String,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Files {
    /// In the order of their paths.
    pub rows: Vec<FileRow>,
    listed: Option<Asked>,
    checks: BTreeMap<String, (Asked, Vec<FileCheck>)>,
    /// The request that is out, with the file it asks about.
    pending: Option<(Option<String>, Asked)>,
    /// Why the last read failed; it is not repeated unless asked for.
    pub failed: Option<String>,
}

impl Files {
    /// Whether the list was read, or could not be.
    pub fn answered(&self) -> bool {
        self.listed.is_some()
    }

    pub fn checks_of(&self, path: &str) -> &[FileCheck] {
        let checks = self.checks.get(path);
        checks.map_or(&[], |(_, checks)| checks)
    }

    /// The next read the view needs: the list, then each unfolded file.
    pub fn ask<'a>(&mut self, wanted: Asked, unfolded: impl Iterator<Item = &'a str>) -> Act {
        if self.pending.is_some() {
            return Act::None;
        }
        if self.listed.as_ref() != Some(&wanted) {
            self.send(None, &wanted);
            return Act::Files(wanted);
        }
        let mut unfolded = unfolded;
        let stale = unfolded.find(|path| {
            let read = self.checks.get(*path);
            read.is_none_or(|(asked, _)| *asked != wanted)
        });
        let Some(path) = stale.map(str::to_owned) else {
            return Act::None;
        };
        self.send(Some(path.clone()), &wanted);
        Act::FileChecks {
            path,
            asked: wanted,
        }
    }

    fn send(&mut self, path: Option<String>, wanted: &Asked) {
        // The reason a file could not be read stays until all are read again.
        if path.is_none() {
            self.failed = None;
        }
        self.pending = Some((path, wanted.clone()));
    }

    pub fn listed(&mut self, result: Result<Vec<FileRow>, String>) {
        let Some(asked) = self.take_pending(None) else {
            return;
        };
        match result {
            Ok(rows) => self.rows = rows,
            Err(reason) => self.failed = Some(reason),
        }
        self.listed = Some(asked);
    }

    pub fn checked(&mut self, path: String, result: Result<Vec<FileCheck>, String>) {
        let Some(asked) = self.take_pending(Some(&path)) else {
            return;
        };
        let checks = result.unwrap_or_else(|reason| {
            self.failed = Some(reason);
            self.checks_of(&path).to_vec()
        });
        self.checks.insert(path, (asked, checks));
    }

    /// What the request that is out was for, if it asked about `path`.
    fn take_pending(&mut self, path: Option<&str>) -> Option<Asked> {
        let out = self.pending.as_ref()?;
        if out.0.as_deref() != path {
            return None;
        }
        self.pending.take().map(|(_, asked)| asked)
    }

    /// Reads everything again after a failure; false without one.
    pub fn retry(&mut self) -> bool {
        let failed = self.failed.take().is_some();
        if failed {
            self.listed = None;
            self.checks.clear();
        }
        failed
    }

    /// The request that is out will not be answered here.
    pub fn abandon(&mut self) {
        self.pending = None;
    }
}
