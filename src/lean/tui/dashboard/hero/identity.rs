use super::super::*;

impl Details {
    pub(super) fn hero_key(&self) -> String {
        self.session_keys()
            .get(self.active_panel)
            .cloned()
            .unwrap_or_else(|| self.key.clone())
    }

    pub(super) fn identity_line(&self, view: &View, theme: &Theme, key: &str) -> Line<'static> {
        if let Some(round) = self.selected_round {
            let title = self
                .task
                .as_ref()
                .and_then(|task| task["title"].as_str())
                .unwrap_or("Selected round details are unavailable");
            let status = self
                .task
                .as_ref()
                .and_then(|task| task["status"].as_str())
                .unwrap_or_default();
            return Line::from(vec![
                Span::styled(
                    format!(" Round {round} {} ", theme.glyphs().dot),
                    theme.dim(),
                ),
                Span::styled(theme.clean(title), theme.title()),
                Span::styled(
                    format!(
                        " {} {}",
                        theme.glyphs().dot,
                        theme.clean(status_label(status))
                    ),
                    theme.status(status),
                ),
            ]);
        }
        let Some(row) = self.row(view) else {
            return Line::from(vec![
                Span::raw(" "),
                Span::styled(agent_name(key), theme.title()),
            ]);
        };
        let mut head = self.identity_status(theme, row);
        head.extend(self.identity_title(theme, key, row));
        Line::from(head)
    }

    fn identity_status(
        &self,
        theme: &Theme,
        row: &super::super::super::view::TaskRow,
    ) -> Vec<Span<'static>> {
        let state = taskinfo::state_label(row).to_uppercase();
        let round = taskinfo::round_shown(row.round).map_or_default(|round| format!(" {round}"));
        vec![
            Span::raw(" "),
            Span::styled(
                format!("{} {state}{round}", theme.status_glyph(&row.status)),
                theme.status(&row.status).add_modifier(Modifier::BOLD),
            ),
            Span::styled(format!(" {} ", theme.glyphs().vertical), theme.faint()),
        ]
    }

    fn identity_title(
        &self,
        theme: &Theme,
        key: &str,
        row: &super::super::super::view::TaskRow,
    ) -> Vec<Span<'static>> {
        vec![
            identity_id(theme, key, row),
            identity_summary(theme, row),
            identity_kind(theme, row),
        ]
    }
}

fn identity_id(
    theme: &Theme,
    key: &str,
    row: &super::super::super::view::TaskRow,
) -> Span<'static> {
    Span::styled(
        theme.clean(&row.id) + " ",
        theme.role_accent(key, &row.kind),
    )
}

fn identity_summary(theme: &Theme, row: &super::super::super::view::TaskRow) -> Span<'static> {
    let summary = theme
        .clean(row.summary.as_deref().unwrap_or(&row.title))
        .replace(['\n', '\r', '\t'], " ");
    Span::styled(summary, theme.title())
}

fn identity_kind(theme: &Theme, row: &super::super::super::view::TaskRow) -> Span<'static> {
    let access = if row.change_kind.has_delivery() {
        "delivers files"
    } else {
        "report"
    };
    Span::styled(
        format!(
            "  {} {} {access}",
            theme.clean(&row.kind),
            theme.glyphs().dot
        ),
        theme.dim(),
    )
}
