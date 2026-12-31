//! What the Workbench shows beside each other.

use super::*;

impl App {
    /// Whether `[` and `]` are for the files of the changes on screen.
    pub(in crate::lean::tui) fn shows_changed_files(&self) -> bool {
        self.diff.as_ref().is_some_and(DiffView::has_files) && !self.historical_diff_selected()
    }

    /// Whether `b` is for the list of these files, not for the one of tasks
    /// and agents.
    pub(in crate::lean::tui) fn files_are_the_side_panel(&self) -> bool {
        self.shows_changed_files() && self.navigation.focus != NavigationFocus::WorkbenchList
    }

    /// Shows or hides the list of tasks and agents.
    pub(super) fn toggle_sidebar(&mut self) {
        let compact = self.terminal_area.width < 120;
        self.navigation.update_presentation(|presentation| {
            if compact {
                presentation.list_requested = !presentation.list_requested;
            } else {
                presentation.list_visible = !presentation.list_visible;
            }
        });
        if compact {
            let requested = self.navigation.presentation().list_requested;
            self.navigation.focus = if requested {
                NavigationFocus::WorkbenchList
            } else {
                NavigationFocus::WorkbenchContent
            };
            let focus = self.navigation.focus;
            self.navigation
                .update_presentation(|presentation| presentation.focus = focus);
        }
    }

    pub(in crate::lean::tui) fn toggle_split_view(&mut self) {
        self.navigation.update_presentation(|presentation| {
            presentation.split = !presentation.split;
            presentation.zoomed = false;
            if !presentation.split {
                presentation.native_input = false;
                presentation.focus = NavigationFocus::WorkbenchContent;
            }
        });
        if self.navigation.presentation().split {
            self.fetch_workbench_sessions();
        } else {
            self.navigation.focus = NavigationFocus::WorkbenchContent;
            if let Some(details) = &mut self.details {
                details.native_focus = false;
            }
        }
    }

    pub(in crate::lean::tui) fn toggle_zoom(&mut self) {
        let zoomed = !self.navigation.presentation().zoomed;
        self.navigation.zoom(zoomed);
    }

    pub(super) fn workbench_change_round(&mut self, next: bool) -> bool {
        let Some(details) = &mut self.details else {
            return false;
        };
        self.result_fetch.cancel_document_fetch();
        details.change_round(&self.view, if next { 1 } else { -1 });
        let (round, rounds) = (details.selected_round, details.available_rounds.len());
        self.navigation.update_presentation(|presentation| {
            presentation.native_input = false;
            presentation.round = round;
        });
        self.fetch_task();
        self.schedule_output_document_fetch();
        if rounds < 2 {
            self.notice = Some("✗ there is no other round to show".into());
        }
        true
    }
}
