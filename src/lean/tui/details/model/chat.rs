use super::*;
use ratatui::style::Style;

#[derive(Debug, Clone, PartialEq)]
pub(super) struct Entry {
    pub(super) lines: Range<usize>,
    pub(super) document: Option<document::Document>,
    pub(super) document_query: String,
    pub(super) fill: Style,
    pub(super) comment: Option<u64>,
    pub(super) selected_attachment: bool,
}

pub(in crate::lean::tui) struct ChatPage {
    pub(in crate::lean::tui) lines: Vec<Line<'static>>,
    pub(in crate::lean::tui) comments: Vec<(Range<usize>, u64)>,
    pub(in crate::lean::tui) scroll: usize,
    pub(in crate::lean::tui) total: usize,
}

enum Body {
    Inline,
    Document(usize),
    Status(String),
    Hidden,
}

impl Body {
    fn len(&self, inline: usize) -> usize {
        match self {
            Self::Inline => inline,
            Self::Document(rows) => inline + rows,
            Self::Status(_) => inline + 1,
            Self::Hidden => 0,
        }
    }
}

impl LayoutCache {
    pub(in crate::lean::tui) fn chat_page(
        &self,
        height: usize,
        scroll: usize,
        follow: bool,
        reveal_attachment: bool,
        theme: &Theme,
    ) -> ChatPage {
        let doc_width = self.width.saturating_sub(3);
        let mut total = 0;
        let mut attachment = None;
        let entries = self
            .chat_entries
            .iter()
            .map(|entry| {
                let body = match &entry.document {
                    None => Body::Inline,
                    Some(doc) => {
                        match doc.viewport_filtered(doc_width, 0, 0, false, &entry.document_query) {
                            Ok(Some(page))
                                if page.total == 0 && !entry.document_query.is_empty() =>
                            {
                                Body::Hidden
                            }
                            Ok(Some(page)) => Body::Document(page.total),
                            Ok(None) => Body::Status("Preparing history view…".into()),
                            Err(error) => Body::Status(error.to_string()),
                        }
                    }
                };
                let start = total;
                let rows = body.len(entry.lines.len());
                if reveal_attachment && entry.selected_attachment && rows > 0 {
                    attachment = Some(start);
                }
                total += rows;
                (entry, body, start..total)
            })
            .collect::<Vec<_>>();
        let bottom = total.saturating_sub(height);
        let scroll = attachment
            .unwrap_or(if follow { bottom } else { scroll })
            .min(bottom);
        let viewport = scroll..scroll.saturating_add(height);
        let mut page = ChatPage {
            lines: Vec::with_capacity(height.min(total)),
            comments: Vec::new(),
            scroll,
            total,
        };
        for (entry, body, rows) in entries {
            let visible = rows.start.max(viewport.start)..rows.end.min(viewport.end);
            if visible.is_empty() {
                continue;
            }
            if let Some(comment) = entry.comment {
                let end = visible.end.min(rows.end - 1);
                if end > visible.start {
                    page.comments
                        .push((visible.start - scroll..end - scroll, comment));
                }
            }
            let start = visible.start - rows.start;
            let end = visible.end - rows.start;
            let inline = &self.lines[entry.lines.clone()];
            match body {
                Body::Inline => page.lines.extend_from_slice(&inline[start..end]),
                Body::Hidden => {}
                Body::Document(_) | Body::Status(_) => {
                    page.lines.extend(document_rows(
                        entry,
                        body,
                        inline,
                        start..end,
                        doc_width,
                        theme,
                    ));
                }
            }
        }
        page
    }
}

fn document_rows(
    entry: &Entry,
    body: Body,
    inline: &[Line<'static>],
    visible: Range<usize>,
    width: usize,
    theme: &Theme,
) -> Vec<Line<'static>> {
    let rows = match &body {
        Body::Document(rows) => *rows,
        Body::Status(_) => 1,
        _ => unreachable!("only document cards have a separate body"),
    };
    let mut lines = Vec::with_capacity(visible.len());
    if visible.contains(&0) {
        lines.push(inline[0].clone());
    }
    let start = visible.start.saturating_sub(1);
    let end = visible.end.saturating_sub(1).min(rows);
    if start < end {
        match body {
            Body::Document(_) => {
                let result = entry.document.as_ref().unwrap().viewport_filtered(
                    width,
                    end - start,
                    start,
                    false,
                    &entry.document_query,
                );
                match result {
                    Ok(Some(page)) => lines.extend(
                        page.lines
                            .into_iter()
                            .map(|(_, text)| document_line(text, entry.fill, theme)),
                    ),
                    Ok(None) => lines.push(document_line(
                        "Preparing history view…".into(),
                        entry.fill,
                        theme,
                    )),
                    Err(error) => lines.push(document_line(error.to_string(), entry.fill, theme)),
                }
            }
            Body::Status(text) => lines.push(document_line(text, entry.fill, theme)),
            _ => unreachable!("only document cards have a separate body"),
        }
        lines.resize_with(visible.end.min(rows + 1) - visible.start, Line::default);
    }
    if visible.contains(&(rows + 1)) {
        lines.push(inline[1].clone());
    }
    lines
}

fn document_line(text: String, fill: Style, theme: &Theme) -> Line<'static> {
    Line::from(vec![
        Span::styled(theme.glyphs().bar, fill.patch(theme.accent())),
        Span::raw(" "),
        Span::raw(text),
    ])
    .style(fill)
}
