use super::*;
use std::borrow::Cow;

impl Graph {
    /// The card of `key`; a reviewer sharing its worker's card finds that.
    pub fn node(&self, key: &str) -> Option<&Node> {
        let key = self
            .work
            .for_stage(key)
            .map_or(key, |unit| unit.card.as_str());
        self.nodes.iter().find(|node| node.key == key).or_else(|| {
            let (id, reviewer) = crate::lean::task_role(key)?;
            self.nodes
                .iter()
                .find(|node| reviewer && node.key.strip_prefix("worker:") == Some(id))
        })
    }

    /// The frame of `group`, `task:{id}`.
    pub(super) fn frame(&self, group: &str) -> Option<&Frame> {
        self.frames.iter().find(|frame| frame.key == group)
    }

    pub(in crate::lean::tui::graph) fn nodes_by_key(&self) -> HashMap<&str, &Node> {
        self.nodes
            .iter()
            .map(|node| (node.key.as_str(), node))
            .collect()
    }

    pub(in crate::lean::tui::graph) fn routed_edges(
        &self,
        include: impl Fn(&Edge) -> bool,
    ) -> impl Iterator<Item = RoutedEdge<'_>> {
        let nodes = self.nodes_by_key();
        self.edges
            .iter()
            .filter(move |edge| include(edge))
            .filter_map(move |edge| Some((edge, self.edge_path(edge, &nodes)?)))
    }

    /// Where an edge runs, if both its ends are shown: its own path when
    /// the layout laid one, else a route between its two cards.
    pub(in crate::lean::tui::graph) fn edge_path<'a>(
        &self,
        edge: &'a Edge,
        nodes: &HashMap<&str, &Node>,
    ) -> Option<Cow<'a, [(u16, u16)]>> {
        let shown = |key: &str| {
            nodes
                .get(key)
                .map(|node| node.visible)
                .unwrap_or_else(|| self.frame(key).is_some_and(|frame| frame.visible))
        };
        if !shown(&edge.from) || !shown(&edge.to) {
            return None;
        }
        if let Some(path) = &edge.path {
            return Some(Cow::Borrowed(path));
        }
        let from = nodes.get(edge.from.as_str())?;
        let to = nodes.get(edge.to.as_str())?;
        let path = Self::route(from, to);
        if nodes
            .values()
            .filter(|node| node.visible)
            .any(|node| Self::route_intersects_card(&path, node))
        {
            // Long review/report links can span task rows. Leave each row
            // below its tallest card, then use the empty left margin.
            let row_bottom = |row| {
                nodes
                    .values()
                    .filter(|node| node.visible && node.y == row)
                    .map(|node| node.y + node.height)
                    .max()
                    .unwrap_or(row)
            };
            let left = nodes
                .values()
                .filter(|node| node.visible)
                .map(|node| node.x)
                .min()
                .unwrap_or(MARGIN)
                .saturating_sub(1);
            let fx = from.x + from.width / 2;
            let tx = to.x + to.width / 2;
            // The route starts in the card's last row, which the card covers,
            // so it turns down out of the card even when the row bottom is
            // right under it.
            let start = row_bottom(from.y);
            let end = row_bottom(to.y);
            return Some(Cow::Owned(vec![
                (fx, from.y + from.height),
                (fx, start),
                (left, start),
                (left, end),
                (tx, end),
                (tx, to.y + to.height),
            ]));
        }
        Some(Cow::Owned(path))
    }

    /// The node an arrow key reaches from `key`; `dx` and `dy` are -1, 0 or 1.
    /// Up and down go to the nearest row and there to the card closest to
    /// this one; left and right stay in the row while it has another card.
    /// Only navigates between visible nodes.
    pub fn neighbour(&self, key: &str, dx: i32, dy: i32) -> Option<String> {
        let from = self.node(key)?;
        let columns = |node: &Node| (i32::from(node.x), i32::from(node.right()));
        let rows = |node: &Node| (i32::from(node.y), i32::from(node.y + node.height));
        // Free space between two spans; negative where they overlap.
        let gap = |a: (i32, i32), b: (i32, i32)| (b.0 - a.1).max(a.0 - b.1);
        let middle = |span: (i32, i32)| span.0 + span.1;
        let ahead = |node: &Node| if dx != 0 { columns(node) } else { rows(node) };
        let beside = |node: &Node| if dx != 0 { rows(node) } else { columns(node) };
        let direction = dx + dy;
        let candidates: Vec<&Node> = self
            .nodes
            .iter()
            .filter(|node| node.visible && node.key != from.key)
            .filter(|node| (middle(ahead(node)) - middle(ahead(from))) * direction > 0)
            .filter(|node| dx != 0 || gap(rows(from), rows(node)) >= 0)
            .collect();
        let nearest = |nodes: &mut dyn Iterator<Item = &Node>| {
            nodes
                .min_by_key(|node| {
                    (
                        gap(beside(from), beside(node)).max(0),
                        gap(ahead(from), ahead(node)).max(0),
                        (middle(beside(node)) - middle(beside(from))).abs(),
                    )
                })
                .map(|node| node.key.clone())
        };
        if dx != 0 {
            return nearest(&mut candidates.into_iter());
        }
        let first = candidates
            .iter()
            .map(|node| gap(rows(from), rows(node)))
            .min()?;
        let row = candidates
            .iter()
            .find(|node| gap(rows(from), rows(node)) == first)
            .map(|node| rows(node))?;
        nearest(
            &mut candidates
                .into_iter()
                .filter(|node| gap(row, rows(node)) < 0),
        )
    }

    /// The orthogonal path of an edge, through the gaps between boxes only.
    pub fn route(from: &Node, to: &Node) -> Vec<(u16, u16)> {
        Self::route_same_column(from, to)
            .or_else(|| Self::route_same_row(from, to))
            .unwrap_or_else(|| Self::route_between_rows(from, to))
    }

    fn route_same_column(from: &Node, to: &Node) -> Option<Vec<(u16, u16)>> {
        if from.x != to.x {
            return None;
        }
        // Task cards stand closer together than the session's own.
        let half = if is_admin(&from.key) { GAP_X } else { CARD_GAP } / 2;
        let adjacent = if from.y < to.y {
            from.y.saturating_add(from.height).saturating_add(GAP_Y) == to.y
        } else {
            to.y.saturating_add(to.height).saturating_add(GAP_Y) == from.y
        };
        let x = to.x + to.width / 2;
        if adjacent && from.y > to.y {
            return Some(vec![(x, from.y - 1), (x, to.y.saturating_add(to.height))]);
        }
        if adjacent && from.y < to.y {
            return Some(vec![
                (x, from.y.saturating_add(from.height)),
                (x, to.y.saturating_sub(1)),
            ]);
        }
        let lane = from.right() + half;
        Some(vec![
            (from.right(), from.mid_y()),
            (lane, from.mid_y()),
            (lane, to.mid_y()),
            (to.right(), to.mid_y()),
        ])
    }

    fn route_same_row(from: &Node, to: &Node) -> Option<Vec<(u16, u16)>> {
        if from.y != to.y {
            return None;
        }
        let beside = |left: &Node, right: &Node| {
            [GAP_X, CARD_GAP, office::SHAFT].contains(&right.x.saturating_sub(left.right()))
        };
        if beside(from, to) {
            return Some(vec![(from.right(), from.mid_y()), (to.x - 1, to.mid_y())]);
        }
        if beside(to, from) {
            return Some(vec![(from.x - 1, from.mid_y()), (to.right(), to.mid_y())]);
        }
        None
    }

    fn route_between_rows(from: &Node, to: &Node) -> Vec<(u16, u16)> {
        let half = GAP_X / 2;
        let out = from.right() + half;
        let into = to.x.saturating_sub(half);
        let mut path = vec![(from.right(), from.mid_y()), (out, from.mid_y())];
        if out != into {
            let lane = if to.y == 0 {
                to.height
            } else if to.y > from.y {
                to.y.saturating_sub(1)
            } else {
                to.y.saturating_add(to.height)
            };
            path.push((out, lane));
            path.push((into, lane));
        }
        path.push((into, to.mid_y()));
        path.push((to.x.saturating_sub(1), to.mid_y()));
        path
    }

    /// Returns actual routes for visible edges of the given relations.
    pub fn edge_routes(&self, relations: Relations) -> Vec<EdgeRoute<'_>> {
        self.routed_edges(|edge| relations.shows(edge, None))
            .map(|(edge, path)| (edge.from.as_str(), edge.to.as_str(), path.into_owned()))
            .collect()
    }

    /// Checks whether any segment of a route penetrates the interior or border of a node card.
    pub fn route_intersects_card(path: &[(u16, u16)], node: &Node) -> bool {
        if node.height == 0 {
            return false;
        }
        for pair in path.windows(2) {
            let (p1, p2) = (pair[0], pair[1]);
            let x_min = p1.0.min(p2.0);
            let x_max = p1.0.max(p2.0);
            let y_min = p1.1.min(p2.1);
            let y_max = p1.1.max(p2.1);
            if x_max >= node.x
                && x_min < node.x.saturating_add(node.width)
                && y_max >= node.y
                && y_min < node.y.saturating_add(node.height)
            {
                return true;
            }
        }
        false
    }
}
