use super::*;
mod builder;
mod constructors;
mod edges;
mod units;

impl Graph {
    /// Cards to keep in place while rooms of the office open and close, with
    /// the rows they stand on: the one in focus and the uppermost one, as far
    /// as they are within `rows`.
    pub(in crate::lean::tui) fn landmarks(
        &self,
        focus: &str,
        rows: std::ops::Range<u16>,
    ) -> Vec<(String, u16)> {
        let within =
            |node: &&Node| node.visible && node.y < rows.end && node.y + node.height > rows.start;
        let shown = self.nodes.iter().filter(|_| self.office).filter(within);
        let focus = shown.clone().find(|node| node.key == focus);
        let landmarks = focus.into_iter().chain(shown.min_by_key(|node| node.y));
        landmarks.map(|node| (node.key.clone(), node.y)).collect()
    }

    /// The rows to have in view with `node` where `rows` fit: the first one
    /// and how many. In the office people talk above their room, some of them
    /// at length, and the uppermost floor comes with the roof.
    pub(in crate::lean::tui) fn shown_around(
        &self,
        view: &View,
        node: &Node,
        rows: u16,
    ) -> (u16, u16) {
        // One more row below for the frame around the room in focus.
        let below = node.y + node.height + 1;
        let unit = self.work.for_stage(&node.key);
        let Some(unit) = unit.filter(|_| self.office && node.height < rows) else {
            return (node.y, node.height);
        };
        if node.y == self.building.roof && below <= rows {
            return (0, below);
        }
        // Whoever says little now may soon need a second line. The edge of
        // the bubble takes a row as well.
        let speech = office::speech_rows(view, unit, node.width).max(2) + 1;
        let top = node.y - speech.min(node.y).min(rows - node.height - 1);
        (top, below - top)
    }

    pub fn new_with_viewport(
        view: &View,
        scope: &Scope,
        collapsed: &std::collections::HashSet<String>,
        grouping: GroupingMode,
        viewport: Option<(u16, u16)>,
    ) -> Self {
        Self::new_with_expanded(view, scope, collapsed, grouping, viewport, None, 0)
    }

    pub fn new_with_expanded(
        view: &View,
        scope: &Scope,
        collapsed: &std::collections::HashSet<String>,
        grouping: GroupingMode,
        viewport: Option<(u16, u16)>,
        expanded: Option<String>,
        expanded_tab: usize,
    ) -> Self {
        Self::new_animated(
            view,
            scope,
            collapsed,
            grouping,
            viewport,
            (expanded, expanded_tab),
            super::FULL_STEP,
        )
    }

    pub fn new_animated(
        view: &View,
        scope: &Scope,
        collapsed: &std::collections::HashSet<String>,
        grouping: GroupingMode,
        viewport: Option<(u16, u16)>,
        (expanded, expanded_tab): (Option<String>, usize),
        step: u8,
    ) -> Self {
        let mut graph = builder::Builder::new(
            view,
            scope,
            collapsed,
            grouping,
            viewport,
            expanded.clone(),
            step,
        )
        .build();
        graph.expanded = expanded.map(|key| graph.work.card_key(&key));
        graph.expanded_tab = expanded_tab;
        graph
    }
}
