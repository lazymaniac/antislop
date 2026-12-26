//! What matters right now, in one row above the office, and what of it is out
//! of sight, beside the markers that say there is more.

use super::*;
use crate::lean::tui::work_units::WorkUnitId;
use graph::Attention;
use unicode_width::UnicodeWidthStr;

/// How many units ask for what, the most urgent first.
type Tally = Vec<(Attention, usize)>;

const GAP: usize = 2;

/// Counts the units whose card is at one of `rows`. Who rests counts only as
/// a task, and the orchestrator, busy whenever anybody is, only when it calls.
fn tally(view: &View, graph: &Graph, rows: impl Fn(u16) -> bool) -> Tally {
    let mut counts: Tally = Attention::ALL.into_iter().map(|kind| (kind, 0)).collect();
    for unit in &graph.work.units {
        let node = graph.node(&unit.card).filter(|node| node.visible);
        let attention = graph::attention(view, unit);
        let counted = attention.calls()
            || unit.task.is_some()
            || attention.at_work() && unit.id != WorkUnitId::Orchestration;
        if counted && node.is_some_and(|node| rows(node.mid_y())) {
            let count = counts.iter_mut().find(|(kind, _)| *kind == attention);
            count.into_iter().for_each(|(_, count)| *count += 1);
        }
    }
    counts.retain(|(_, count)| *count > 0);
    counts
}

/// The parts that fit `width`, without the least important of the others.
fn fitting(mut tally: Tally, all: usize, width: usize, theme: &Theme) -> Vec<(Attention, String)> {
    let expendable = |kind: Attention| match kind {
        Attention::Waiting => 9,
        kind => kind as u8,
    };
    loop {
        let parts: Vec<_> = tally
            .iter()
            .map(|&(kind, count)| {
                let words = kind.count(count, all, theme);
                (
                    kind,
                    if kind.calls() {
                        format!(" {words} ")
                    } else {
                        words
                    },
                )
            })
            .collect();
        let needed: usize = parts.iter().map(|(_, words)| words.width() + GAP).sum();
        if needed <= width + GAP {
            return parts;
        }
        let least = tally.iter().map(|(kind, _)| expendable(*kind)).max();
        tally.retain(|(kind, _)| Some(expendable(*kind)) != least);
    }
}

impl App {
    /// Draws the parts from `(x, y)` on and lets a click on one go there.
    fn draw_tally(
        &mut self,
        frame: &mut Frame,
        (mut x, y): (u16, u16),
        parts: Vec<(Attention, String)>,
    ) {
        for (kind, words) in parts {
            let area = Rect::new(x, y, words.width() as u16, 1);
            x = area.right() + GAP as u16;
            let words = Span::styled(words, graph::sign_style(kind));
            frame.render_widget(Paragraph::new(words), area);
            self.brand_actions
                .push((area, Command::FocusNext(Some(kind))));
        }
    }

    /// The row above the office. Returns how many of the user's decisions it
    /// tells of.
    pub(super) fn draw_graph_summary(
        &mut self,
        frame: &mut Frame,
        row: Rect,
        graph: &Graph,
        theme: &Theme,
    ) -> usize {
        // The other half is for the marker of what is above.
        let width = usize::from(row.width / 2).saturating_sub(2);
        let all = graph.work.units.iter().filter(|unit| unit.task.is_some());
        let parts = fitting(
            tally(&self.view, graph, |_| true),
            all.count(),
            width,
            theme,
        );
        let calls = parts.iter().any(|(kind, _)| *kind == Attention::NeedsUser);
        self.draw_tally(frame, (row.x, row.y), parts);
        let units = graph.work.units.iter().filter(|_| calls);
        units.map(|unit| unit.decisions(&self.view)).sum()
    }

    /// Beside the marker at `(x, y)`: who needs the user or works out there.
    pub(super) fn draw_out_of_sight(
        &mut self,
        frame: &mut Frame,
        (x, y): (u16, u16),
        width: u16,
        rows: impl Fn(u16) -> bool,
        graph: &Graph,
        theme: &Theme,
    ) {
        let mut tally = tally(&self.view, graph, rows);
        tally.retain(|(kind, _)| !kind.is_quiet());
        let parts = fitting(tally, 0, usize::from(width.saturating_sub(2)), theme);
        self.draw_tally(frame, (x + 2, y), parts);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_summary_drops_who_rests_before_who_matters() {
        let theme = Theme::new(true, false);
        let kinds = |width| -> Vec<Attention> {
            let tally = Attention::ALL.into_iter().map(|kind| (kind, 1)).collect();
            let parts = fitting(tally, 9, width, &theme);
            let used: usize = parts.iter().map(|(_, words)| words.width() + GAP).sum();
            assert!(used <= width + GAP, "{parts:?}");
            parts.into_iter().map(|(kind, _)| kind).collect()
        };
        assert_eq!(kinds(200), Attention::ALL);
        for (width, left) in [(90, 6), (60, 4), (45, 3), (20, 1), (4, 0)] {
            // Those left are the most urgent, still in their order.
            let mut expected = Attention::ALL.to_vec();
            expected.retain(|kind| *kind != Attention::Waiting);
            expected.truncate(left);
            assert_eq!(kinds(width), expected, "{width}");
        }
    }
}
