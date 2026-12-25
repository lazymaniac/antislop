use super::matcher::matches_whole_shape;
use super::shapes::CLAUDE_SERVER_429;
use super::{BlockCause, ProviderBlock, collapsed_within_limit, continuation};
use crate::config::ProviderKind;
use std::iter;

const MOST_ROWS: usize = 6;

pub(in crate::lean::native) fn rejected_request(
    provider: ProviderKind,
    rows: &str,
) -> Option<(ProviderBlock, usize)> {
    if provider != ProviderKind::Claude {
        return None;
    }
    let rows: Vec<&str> = rows.lines().collect();
    (0..rows.len()).rev().find_map(|start| {
        let (block, length) = message_at(&rows[start..])?;
        Some((block, start + length - 1))
    })
}

fn message_at(rows: &[&str]) -> Option<(ProviderBlock, usize)> {
    let first = *rows.first().filter(|row| row.starts_with('∷'))?;
    let wrapped: Vec<String> = rows[1..]
        .iter()
        .take(MOST_ROWS)
        .map_while(|row| continuation(ProviderKind::Claude, first, row, row.trim().to_owned()))
        .collect();
    let length = wrapped.len() + 1;
    if length > MOST_ROWS {
        return None;
    }
    let message = iter::once(first.to_owned())
        .chain(wrapped)
        .collect::<Vec<_>>()
        .join(" ");
    let matched = collapsed_within_limit(&message)?;
    matches_whole_shape(CLAUDE_SERVER_429, &matched).then(|| {
        (
            ProviderBlock::new(BlockCause::Unavailable, &message),
            length,
        )
    })
}
