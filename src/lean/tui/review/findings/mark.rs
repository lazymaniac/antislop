//! What Space and `a` mark. Groups and `a` cover only the findings listed at
//! that moment that may be marked.

use super::{Finding, Findings};
use crate::lean::tui::review::Act;

fn refusal(finding: &Finding) -> String {
    if finding.in_fix() {
        let number = finding.number;
        format!("F{number} is in a fix; it can be marked again if the fix fails or leaves it.")
    } else {
        "A place outside the scope cannot be marked.".into()
    }
}

impl Findings {
    /// The finding or the group under the cursor.
    pub fn mark_cursor(&mut self) -> Result<Act, String> {
        if let Some(group) = self.current_group() {
            let members = group.members.clone();
            return self.mark(members, "Nothing in this group can be marked.");
        }
        let Some(finding) = self.current() else {
            return Ok(Act::None);
        };
        if !finding.markable() {
            return Err(refusal(finding));
        }
        let id = finding.id.clone();
        Ok(self.toggle(id))
    }

    /// Marks or unmarks one finding that may be marked; any other is left.
    pub(in crate::lean::tui::review) fn toggle(&mut self, id: String) -> Act {
        let row = self.listing.position(&id).map(|at| &self.listing.rows[at]);
        let Some(finding) = row.filter(|finding| finding.markable()) else {
            return Act::None;
        };
        let marked = !self.marks.shown(finding);
        self.send(vec![id], marked)
    }

    /// Everything listed, folded or not.
    pub fn mark_shown(&mut self) -> Result<Act, String> {
        let groups = self.index.groups.iter();
        let shown = groups.flat_map(|group| group.members.iter().copied());
        let shown = shown.collect();
        self.mark(shown, "Nothing shown can be marked.")
    }

    /// Every listed finding that `wanted` takes, whatever the filter shows.
    pub(in crate::lean::tui::review) fn mark_where(
        &mut self,
        wanted: impl Fn(&Finding) -> bool,
    ) -> Result<Act, String> {
        let rows = self.listing.rows.iter().enumerate();
        let wanted = rows.filter(|(_, row)| wanted(row)).map(|(at, _)| at);
        self.mark(wanted.collect(), "Nothing like this can be marked.")
    }

    /// Marks all of `rows`, or unmarks them when all are marked.
    fn mark(&mut self, rows: Vec<usize>, none: &str) -> Result<Act, String> {
        let rows = rows.iter().map(|&row| &self.listing.rows[row]);
        let markable: Vec<&Finding> = rows.filter(|row| row.markable()).collect();
        if markable.is_empty() {
            return Err(none.into());
        }
        let marked = !markable.iter().all(|row| self.marks.shown(row));
        let changed = markable
            .iter()
            .filter(|row| self.marks.shown(row) != marked);
        let ids = changed.map(|row| row.id.clone()).collect();
        Ok(self.send(ids, marked))
    }

    fn send(&mut self, ids: Vec<String>, marked: bool) -> Act {
        let request = self.marks.send(&ids, marked);
        self.rebuild();
        Act::Mark {
            request,
            ids,
            marked,
        }
    }

    /// The daemon took the marks, or refused them and they are undone.
    pub fn mark_answered(&mut self, request: u64, taken: bool) {
        let Some(sent) = self.marks.take(request) else {
            return;
        };
        if taken {
            self.listing.set_marked(&sent.ids, sent.marked);
        }
        self.rebuild();
    }
}
