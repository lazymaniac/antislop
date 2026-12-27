use super::super::nodes::{DrawDetails, draw_node_with_critical_path};
use super::*;

impl Graph {
    fn arrow(path: &[(u16, u16)]) -> char {
        let [.., (ax, ay), (bx, by)] = path else {
            return '▶';
        };
        match (bx.cmp(ax), by.cmp(ay)) {
            (std::cmp::Ordering::Less, _) => '◀',
            (std::cmp::Ordering::Greater, _) => '▶',
            (_, std::cmp::Ordering::Less) => '▲',
            (_, std::cmp::Ordering::Greater) => '▼',
            _ => '▶',
        }
    }

    /// The arrow pointing into `to` from an end beside it: a route that
    /// runs along under a card and stops below it enters it upwards.
    fn entry_arrow(to: &Node, (x, y): (u16, u16)) -> Option<char> {
        let across = (to.x..to.right()).contains(&x);
        let along = (to.y..to.y + to.height).contains(&y);
        if across && y == to.y + to.height {
            Some('▲')
        } else if across && y + 1 == to.y {
            Some('▼')
        } else if along && x == to.right() {
            Some('◀')
        } else if along && x + 1 == to.x {
            Some('▶')
        } else {
            None
        }
    }

    pub fn render(&self, view: &View, canvas: &mut Canvas, relations: Relations, selected: &str) {
        self.render_with(
            view,
            canvas,
            relations,
            selected,
            &Theme::new(true, false),
            0,
        );
    }

    pub fn render_with<'a>(
        &self,
        view: &View,
        canvas: &mut Canvas,
        relations: Relations,
        focus: impl Into<InFocus<'a>>,
        theme: &Theme,
        tick: u64,
    ) {
        let focus = focus.into();
        let nodes: HashMap<&str, &Node> = self
            .nodes
            .iter()
            .map(|node| (node.key.as_str(), node))
            .collect();
        let selected = self.work.card_key(focus.card);
        let critical_path: std::collections::HashSet<String> =
            view.critical_path_chain().into_iter().collect();
        self.render_frames(view, canvas, &selected, &critical_path, theme);
        // A graph laid out for the office still needs a theme that can draw it.
        let focus = InFocus {
            card: &selected,
            page: focus.page,
        };
        let room = (self.office && theme.office_cards())
            .then(|| super::super::office::Room::new(self, view, theme, tick, focus));
        if room.is_none() {
            self.render_edges(canvas, relations, &selected, &nodes, theme);
        }
        self.render_nodes(
            view,
            canvas,
            &selected,
            &critical_path,
            (theme, tick),
            room.is_some(),
        );
        if let Some(room) = room {
            room.draw(canvas, relations);
        }
        self.render_expanded_frame_overlay(view, canvas, &nodes, theme);
    }

    /// Restore the group heading and incoming arrows after an expanded card
    /// paints over their rows.
    fn render_expanded_frame_overlay(
        &self,
        view: &View,
        canvas: &mut Canvas,
        nodes: &HashMap<&str, &Node>,
        theme: &Theme,
    ) {
        let Some(node) = self
            .expanded
            .as_deref()
            .and_then(|key| nodes.get(key).copied())
            .filter(|node| node.visible)
        else {
            return;
        };
        let Some(group) = node.group.as_deref() else {
            return;
        };
        let Some(frame) = self.frame(group).filter(|frame| {
            (frame.x, frame.y, frame.width, frame.height)
                == (node.x, node.y, node.width, node.height)
        }) else {
            return;
        };
        if let Some(task) = view.tasks.iter().find(|task| task.id == frame.task) {
            Self::draw_frame_title(canvas, frame, task, true, false, theme);
        }
        for (x, y, style) in self.expanded_entry_arrows(theme) {
            canvas.put(x, y, if theme.ascii { 'v' } else { '▼' }, style);
        }
    }

    /// Incoming routes that reach the expanded task from the row above it.
    /// The same coordinates and styles are painted once more after the
    /// expanded title panel so its text cannot hide the entry glyphs.
    pub(in crate::lean::tui) fn expanded_entry_arrows(
        &self,
        theme: &Theme,
    ) -> Vec<(u16, u16, Style)> {
        let Some(node) = self
            .expanded
            .as_deref()
            .and_then(|key| self.node(key))
            .filter(|node| node.visible)
        else {
            return Vec::new();
        };
        let Some(group) = node.group.as_deref() else {
            return Vec::new();
        };
        if !self.frame(group).is_some_and(|frame| {
            (frame.x, frame.y, frame.width, frame.height)
                == (node.x, node.y, node.width, node.height)
        }) {
            return Vec::new();
        }
        let nodes: HashMap<&str, &Node> = self
            .nodes
            .iter()
            .map(|node| (node.key.as_str(), node))
            .collect();
        self.edges
            .iter()
            .filter(|edge| edge.to == group)
            .filter_map(|edge| {
                let path = self.edge_path(edge, &nodes)?;
                let &(x, y) = path.last()?;
                (y.saturating_add(1) == node.y).then_some((
                    x,
                    node.y,
                    theme.style(edge.kind.style()),
                ))
            })
            .collect()
    }

    fn render_edges(
        &self,
        canvas: &mut Canvas,
        relations: Relations,
        selected: &str,
        nodes: &HashMap<&str, &Node>,
        theme: &Theme,
    ) {
        let shown = |edge: &&Edge| relations.shows(edge, Some(selected));
        for edge in self.edges.iter().filter(shown) {
            if let Some(path) = self.edge_path(edge, nodes) {
                self.render_edge(canvas, edge, &path, theme);
            }
        }
    }

    /// Task groups use a title and the layout's existing spacing, without a box.
    fn render_frames(
        &self,
        view: &View,
        canvas: &mut Canvas,
        selected: &str,
        critical_path: &std::collections::HashSet<String>,
        theme: &Theme,
    ) {
        if self.expanded.is_none() || !self.frames.iter().any(|frame| frame.visible) {
            return;
        }
        let group = self
            .nodes
            .iter()
            .find(|node| node.key == selected)
            .and_then(|node| node.group.as_deref());
        for frame in self.frames.iter().filter(|frame| frame.visible) {
            Self::draw_frame(view, canvas, frame, group, critical_path, theme);
        }
    }

    fn draw_frame(
        view: &View,
        canvas: &mut Canvas,
        frame: &Frame,
        group: Option<&str>,
        critical_path: &std::collections::HashSet<String>,
        theme: &Theme,
    ) {
        let selected = group == Some(frame.key.as_str());
        let Some(task) = view.tasks.iter().find(|task| task.id == frame.task) else {
            return;
        };
        Self::draw_frame_title(
            canvas,
            frame,
            task,
            selected,
            critical_path.contains(&frame.task),
            theme,
        );
    }

    fn draw_frame_title(
        canvas: &mut Canvas,
        frame: &Frame,
        task: &TaskRow,
        selected: bool,
        critical_path: bool,
        theme: &Theme,
    ) {
        let (mark, _) = health::mark(&task.status);
        let title = format!(" {mark} {} ", clean(&task.title));
        let tone = if selected {
            theme.accent()
        } else if critical_path {
            theme.warning()
        } else if task.status == "failed" {
            theme.error()
        } else {
            theme.dim()
        };
        let style = theme.status(&task.status).patch(tone).patch(if selected {
            Style::default().add_modifier(Modifier::BOLD)
        } else {
            Style::default()
        });
        canvas.text(
            frame.x + 2,
            frame.y,
            &truncate(&title, usize::from(frame.width.saturating_sub(4))),
            style,
        );
    }

    fn render_edge(&self, canvas: &mut Canvas, edge: &Edge, path: &[(u16, u16)], theme: &Theme) {
        let mut path = path.to_vec();
        path.dedup();
        let style = theme.style(edge.kind.style());
        canvas.path(&path, style);
        if let Some(&(x, y)) = path.last() {
            let arrow = self
                .node(&edge.to)
                .and_then(|to| Self::entry_arrow(to, (x, y)))
                .unwrap_or_else(|| Self::arrow(&path));
            canvas.put(
                x,
                y,
                if theme.ascii {
                    crate::lean::tui::theme::ascii_character(arrow)
                } else {
                    arrow
                },
                style,
            );
        }
        // A worker and its reviewer answer each other: their arrow points
        // both ways.
        if edge.from.starts_with("worker:")
            && edge.to.starts_with("reviewer:")
            && let [(x, y), (next_x, _), ..] = path.as_slice()
            && next_x > x
        {
            canvas.put(*x, *y, if theme.ascii { '<' } else { '◀' }, style);
        }
        self.render_edge_label(canvas, edge, &path, theme);
    }

    fn render_edge_label(
        &self,
        canvas: &mut Canvas,
        edge: &Edge,
        path: &[(u16, u16)],
        theme: &Theme,
    ) {
        if let (Some(label), Some((x, y))) = (&edge.label, self.label_cell(edge, path)) {
            canvas.text(x, y, label, theme.style(edge.kind.style()));
        }
    }

    /// Where the label of an edge begins, if it has one.
    pub(in crate::lean::tui::graph) fn label_cell(
        &self,
        edge: &Edge,
        path: &[(u16, u16)],
    ) -> Option<(u16, u16)> {
        let (Some(label), [(x, y), (next_x, next_y), ..]) = (&edge.label, path) else {
            return None;
        };
        let lx = if next_x == x {
            x + 1
        } else if next_x < x {
            x.saturating_sub(unicode_width::UnicodeWidthStr::width(label.as_str()) as u16)
        } else {
            x + 1
        };
        let ly = if next_x == x { *y } else { y.saturating_sub(1) };
        let width = unicode_width::UnicodeWidthStr::width(label.as_str()) as u16;
        // A label goes where no card covers it and over no other edge, such
        // as the arrow between two cards of a task: beside its start, on the
        // other side of the line, else beside the first free cell further on.
        let covered = |lx: u16, ly: u16| {
            self.nodes.iter().any(|node| {
                node.visible
                    && (node.y..node.y + node.height).contains(&ly)
                    && lx < node.x + node.width
                    && node.x < lx + width
            }) || self.edges.iter().any(|other| {
                other != edge
                    && other.path.as_ref().is_some_and(|path| {
                        path.windows(2).any(|pair| {
                            let (x0, x1) = (pair[0].0.min(pair[1].0), pair[0].0.max(pair[1].0));
                            let (y0, y1) = (pair[0].1.min(pair[1].1), pair[0].1.max(pair[1].1));
                            (y0..=y1).contains(&ly) && lx <= x1 && x0 < lx + width
                        })
                    })
            })
        };
        let other_side = if next_x == x {
            (lx, *next_y)
        } else {
            (lx, y + 1)
        };
        let further = path.windows(2).flat_map(|pair| {
            let ((x0, y0), (x1, y1)) = (pair[0], pair[1]);
            let xs = x0.min(x1)..=x0.max(x1);
            xs.flat_map(move |x| (y0.min(y1)..=y0.max(y1)).map(move |y| (x + 1, y)))
        });
        let mut places = [(lx, ly), other_side].into_iter().chain(further);
        Some(
            places
                .find(|&(lx, ly)| !covered(lx, ly))
                .unwrap_or(other_side),
        )
    }

    fn render_nodes(
        &self,
        view: &View,
        canvas: &mut Canvas,
        selected: &str,
        critical_path: &std::collections::HashSet<String>,
        (theme, tick): (&Theme, u64),
        in_office: bool,
    ) {
        // The expanded card goes last so nothing shows through it.
        let expanded = self.expanded.as_deref();
        let ordered = self
            .nodes
            .iter()
            .filter(|n| n.visible && Some(n.key.as_str()) != expanded)
            .chain(
                self.nodes
                    .iter()
                    .filter(|n| n.visible && Some(n.key.as_str()) == expanded),
            );
        for node in ordered {
            if expanded != Some(node.key.as_str())
                && let Some(unit) = self.work.for_stage(&node.key)
            {
                let selected = node.key == selected;
                // The office draws its rooms itself, all at once.
                if !in_office {
                    super::super::grouped::draw(view, canvas, node, unit, selected, theme);
                }
                continue;
            }
            draw_node_with_critical_path(
                view,
                canvas,
                node,
                node.key == selected,
                DrawDetails {
                    expanded_tab: (self.expanded.as_deref() == Some(node.key.as_str()))
                        .then_some(self.expanded_tab),
                    critical_path,
                },
                theme,
                tick,
            );
        }
    }
}
