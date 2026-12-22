use ratatui::layout::Rect;

/// The header lines a picker wants to draw before its items.
///
/// `recommendation_rows` is the desired number of recommendation lines
/// (zero, one for the team, or two including the reason). The layout may
/// trim optional lines when the frame cannot hold them together with a
/// drawable item row; the effective counts are reported on the layout.
#[derive(Clone, Copy, Default)]
pub(super) struct HeaderSpec {
    pub(super) status: bool,
    pub(super) recommendation_rows: usize,
    pub(super) query: bool,
}

#[derive(Clone, Copy)]
pub(super) struct PickerLayout {
    pub(super) box_area: Rect,
    pub(super) width: u16,
    pub(super) inner: usize,
    pub(super) visible_rows: usize,
    pub(super) start: usize,
    pub(super) header_rows: usize,
    /// Whether the optional status line is actually drawn.
    pub(super) show_status: bool,
    /// Recommendation lines actually drawn (0, 1 or 2).
    pub(super) recommendation_rows: usize,
    /// Whether the query line is actually drawn.
    pub(super) show_query: bool,
    /// Whether the title row is actually drawn.
    pub(super) show_title: bool,
    /// Whether the footer hint is actually drawn.
    pub(super) show_footer: bool,
    /// Horizontal padding on each side of the text. Relaxed to zero on
    /// frames too narrow for a padded text column.
    pub(super) horizontal_padding: u16,
}

impl PickerLayout {
    #[cfg(test)]
    pub(super) fn new(
        area: Rect,
        item_count: usize,
        selected: usize,
        header_rows: usize,
    ) -> Option<Self> {
        Self::build(area, item_count, selected, Budget::generic(header_rows))
    }

    pub(super) fn new_with_headers(
        area: Rect,
        item_count: usize,
        selected: usize,
        spec: HeaderSpec,
    ) -> Option<Self> {
        Self::build(area, item_count, selected, Budget::from_spec(spec))
    }

    fn build(area: Rect, item_count: usize, selected: usize, mut budget: Budget) -> Option<Self> {
        if area.width == 0 || area.height == 0 {
            return None;
        }
        let width = super::super::list_area(area)
            .width
            .saturating_add(2)
            .min(area.width);
        let available_height = if area.height >= 10 {
            area.height - 4
        } else {
            area.height
        };
        // Reserve one row for an actual item (or the empty-state row) and
        // drop optional overhead, lowest priority first, until that row
        // fits. Slack and the footer go first, then the recommendation
        // reason, the recommendation itself, the status, the title, and
        // only then the query.
        while budget.overhead() + 1 > usize::from(available_height) {
            if budget.slack {
                budget.slack = false;
            } else if budget.footer {
                budget.footer = false;
            } else if budget.recommendation_rows > 0 {
                budget.recommendation_rows -= 1;
            } else if budget.status {
                budget.status = false;
            } else if budget.title {
                budget.title = false;
            } else if budget.query {
                budget.query = false;
            } else if budget.generic_headers > 0 {
                budget.generic_headers -= 1;
            } else {
                break;
            }
        }
        let capacity = usize::from(available_height).saturating_sub(budget.overhead());
        let visible_rows = capacity.min(item_count.max(1)).max(1);
        // The box shrinks to the rows actually drawn; a degenerate frame
        // still reports a logical row capacity (`visible_rows` >= 1) even
        // when no usable cells remain for every overhead row.
        let height =
            u16::try_from((budget.overhead() + visible_rows).min(usize::from(available_height)))
                .unwrap_or(available_height);
        let horizontal_padding = if width >= 3 { 1 } else { 0 };
        let box_area = Rect::new(
            area.x + (area.width - width) / 2,
            area.y + (area.height - height) / 2,
            width,
            height,
        );
        let clamped_selected = if item_count == 0 {
            0
        } else {
            selected.min(item_count - 1)
        };
        let start = clamped_selected
            .saturating_sub(visible_rows.saturating_sub(1))
            .min(item_count.saturating_sub(visible_rows));
        Some(Self {
            box_area,
            width,
            inner: usize::from(width.saturating_sub(2 * horizontal_padding)),
            visible_rows,
            start,
            header_rows: budget.header_rows(),
            show_status: budget.status,
            recommendation_rows: budget.recommendation_rows,
            show_query: budget.query,
            show_title: budget.title,
            show_footer: budget.footer,
            horizontal_padding,
        })
    }
}

impl PickerLayout {
    /// The cells that draw item rows for a list of `item_count` entries:
    /// below the title and headers, clipped to the box. `None` when no item
    /// cell is visible.
    pub(super) fn item_rows(&self, item_count: usize) -> Option<Rect> {
        let area = self.box_area;
        let top = usize::from(area.y) + usize::from(self.show_title) + self.header_rows;
        let height = item_count
            .saturating_sub(self.start)
            .min(self.visible_rows)
            .min(usize::from(area.bottom()).saturating_sub(top));
        let width = area.width.saturating_sub(2 * self.horizontal_padding);
        if height == 0 || width == 0 {
            return None;
        }
        Some(Rect::new(
            area.x + self.horizontal_padding,
            u16::try_from(top).ok()?,
            width,
            u16::try_from(height).ok()?,
        ))
    }
}

struct Budget {
    status: bool,
    recommendation_rows: usize,
    query: bool,
    generic_headers: usize,
    title: bool,
    footer: bool,
    slack: bool,
}

impl Budget {
    #[cfg(test)]
    fn generic(header_rows: usize) -> Self {
        Self {
            status: false,
            recommendation_rows: 0,
            query: false,
            generic_headers: header_rows,
            title: true,
            footer: true,
            slack: true,
        }
    }

    fn from_spec(spec: HeaderSpec) -> Self {
        Self {
            status: spec.status,
            recommendation_rows: spec.recommendation_rows.min(2),
            query: spec.query,
            generic_headers: 0,
            title: true,
            footer: true,
            slack: true,
        }
    }

    fn header_rows(&self) -> usize {
        usize::from(self.status)
            + self.recommendation_rows
            + usize::from(self.query)
            + self.generic_headers
    }

    fn overhead(&self) -> usize {
        self.header_rows()
            + usize::from(self.title)
            + usize::from(self.footer)
            + usize::from(self.slack)
    }
}
