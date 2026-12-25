use super::*;
mod builder;
mod constructors;
mod edges;
mod units;

impl Graph {
    /// The rows to have in view with `node` where `rows` fit: the first one
    /// and how many. In the office people talk above their room, and the
    /// uppermost floor comes with the roof.
    pub(in crate::lean::tui) fn shown_around(&self, node: &Node, rows: u16) -> (u16, u16) {
        /// Two lines and the edge of the bubble around them.
        const SPEECH: u16 = 3;
        // One more row below for the frame around the room in focus.
        let below = node.y + node.height + 1;
        let uppermost = node.y == self.building.roof;
        [uppermost.then_some(0), Some(node.y.saturating_sub(SPEECH))]
            .into_iter()
            .flatten()
            .filter(|_| self.office)
            .map(|top| (top, below - top))
            .find(|&(_, height)| height <= rows)
            .unwrap_or((node.y, node.height))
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
