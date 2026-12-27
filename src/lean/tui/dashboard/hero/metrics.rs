use super::super::*;

impl Details {
    pub(in crate::lean::tui) fn summary_metrics(
        &self,
        view: &View,
        theme: &Theme,
        width: usize,
    ) -> Line<'static> {
        let mut chips = self.provider_chip(view, theme, &self.hero_key());
        chips.extend(self.check_chips(theme));
        chips.extend(self.busy_chip(view, theme));
        let mut fitting = Vec::new();
        let mut remaining = width;
        // Keep the duration and checks visible first when the pane gets narrower.
        for chip in chips.into_iter().rev() {
            let separator = if fitting.is_empty() { 1 } else { 3 };
            let cost = chip.iter().map(Span::width).sum::<usize>() + separator;
            if cost <= remaining {
                remaining -= cost;
                fitting.push(chip);
            }
        }
        fitting.reverse();
        if fitting.is_empty() {
            Line::default()
        } else {
            join_chips(theme, fitting)
        }
    }

    pub(super) fn provider_chip(
        &self,
        view: &View,
        theme: &Theme,
        key: &str,
    ) -> Vec<Vec<Span<'static>>> {
        let Some(agent) = view
            .agents
            .get(key)
            .filter(|agent| !agent.provider.is_empty())
        else {
            return Vec::new();
        };
        vec![vec![Span::styled(
            theme.clean(&format!(
                "{} · {} · {}",
                agent.profiled_provider(),
                agent.model.as_deref().unwrap_or("default model"),
                agent.effort.as_deref().unwrap_or("default effort")
            )),
            theme.dim(),
        )]]
    }

    pub(super) fn check_chips(&self, theme: &Theme) -> Vec<Vec<Span<'static>>> {
        let Some(task) = &self.task else {
            return Vec::new();
        };
        let mut chips = Vec::new();
        if self.task_id().is_some()
            && let Some(round) = task["round"].as_u64().filter(|round| *round > 0)
        {
            chips.push(chip(theme, "round", round.to_string(), theme.text()));
        }
        let rows = check_rows(task);
        if rows.is_empty() {
            return chips;
        }
        let mut summary = self.check_summary(theme, &rows);
        if let Some(from) = task["_verdict_round"].as_u64() {
            summary.push(Span::styled(format!(" (round {from})"), theme.dim()));
        }
        chips.push(summary);
        chips
    }

    fn check_summary(
        &self,
        theme: &Theme,
        rows: &[crate::lean::tui::details::CheckRow],
    ) -> Vec<Span<'static>> {
        let reviewed = rows.iter().any(|row| row.state == "settled");
        let accepted = rows
            .iter()
            .filter(|row| matches!(row.status.as_deref(), Some("ok" | "n/a")))
            .count();
        let fill = if !reviewed {
            theme.text()
        } else if accepted == rows.len() {
            theme.ok()
        } else {
            theme.caution()
        };
        let mut spans = vec![Span::styled("check ", theme.dim())];
        spans.extend(gauge(theme, accepted, rows.len(), 8, fill));
        spans.push(Span::styled(format!(" {accepted}/{}", rows.len()), fill));
        spans
    }

    pub(super) fn activity_chips(&self, view: &View, theme: &Theme) -> Vec<Vec<Span<'static>>> {
        let mut chips = self.obligation_chip(view, theme);
        chips.extend(self.comment_chips(view, theme));
        chips.extend(self.usage_chips(view, theme));
        chips
    }

    fn obligation_chip(&self, view: &View, theme: &Theme) -> Vec<Vec<Span<'static>>> {
        if self
            .task
            .as_ref()
            .is_some_and(|task| !check_rows(task).is_empty())
        {
            return Vec::new();
        }
        self.row(view)
            .and_then(taskinfo::settled_total)
            .map(|(ok, total)| {
                vec![chip(
                    theme,
                    "obligations",
                    format!("{ok}/{total}"),
                    theme.text(),
                )]
            })
            .unwrap_or_default()
    }

    fn comment_chips(&self, view: &View, theme: &Theme) -> Vec<Vec<Span<'static>>> {
        let open = self
            .comments(view)
            .iter()
            .filter(|comment| comment.status == "open")
            .count();
        if open == 0 {
            Vec::new()
        } else {
            vec![chip(
                theme,
                "comments",
                format!("{open} open"),
                theme.warning(),
            )]
        }
    }

    fn usage_chips(&self, view: &View, theme: &Theme) -> Vec<Vec<Span<'static>>> {
        let agents: Vec<_> = self
            .role_keys()
            .iter()
            .filter_map(|key| view.agents.get(key))
            .collect();
        let mut chips = self.token_chip(theme, &agents);
        chips.extend(self.busy_chip(view, theme));
        if let Some(row) = self.row(view).filter(|row| row.integration.is_some()) {
            chips.push(chip(
                theme,
                "landing",
                taskinfo::integration_label(row),
                theme.text(),
            ));
        }
        chips
    }

    fn busy_chip(&self, view: &View, theme: &Theme) -> Option<Vec<Span<'static>>> {
        let busy: u64 = self
            .role_keys()
            .iter()
            .filter_map(|key| view.agents.get(key))
            .map(|agent| agent.busy_ms)
            .sum();
        (busy > 0).then(|| chip(theme, "busy", duration(busy), theme.text()))
    }

    fn token_chip(
        &self,
        theme: &Theme,
        agents: &[&super::super::super::view::Agent],
    ) -> Vec<Vec<Span<'static>>> {
        let Some(usage) = super::super::super::view::Usage::total(agents.iter().copied()).short()
        else {
            return Vec::new();
        };
        vec![chip(theme, "tokens", usage, theme.text())]
    }
}
