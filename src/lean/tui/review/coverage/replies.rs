//! How the replies the coverage tab waits for change the screen.

use super::{Skipped, View};
use crate::lean::tui::review::{Act, FileCheck, FileRow, Held, ReviewScreen, SkippedFile};

impl ReviewScreen {
    pub(in crate::lean::tui::review) fn skipped(
        &mut self,
        result: Result<Vec<SkippedFile>, String>,
    ) {
        self.coverage.skipped = match result {
            Ok(files) => Skipped::Listed(files),
            Err(reason) => Skipped::Failed(reason),
        };
        self.rebuild_coverage();
    }

    pub(in crate::lean::tui::review) fn files_listed(
        &mut self,
        result: Result<Vec<FileRow>, String>,
    ) {
        self.coverage.files.listed(result);
        self.rebuild_coverage();
    }

    pub(in crate::lean::tui::review) fn file_checked(
        &mut self,
        path: String,
        result: Result<Vec<FileCheck>, String>,
    ) {
        self.coverage.files.checked(path, result);
        self.rebuild_coverage();
    }

    /// A stop or a continue that was accepted changes what a read finds.
    pub(in crate::lean::tui::review) fn controlled(&mut self, result: Result<(), String>) -> Act {
        self.controlling = false;
        match result {
            Ok(()) => Act::Read,
            Err(reason) => {
                self.hint = Some(reason);
                Act::None
            }
        }
    }

    pub(in crate::lean::tui::review) fn rebuild_coverage(&mut self) {
        if let Held::Review(review) = &self.held {
            self.coverage.rebuild(View {
                review,
                titles: &self.findings.checks,
                findings: &self.findings.listing.rows,
            });
        }
    }
}
