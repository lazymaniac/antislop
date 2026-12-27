use super::matcher::matches_whole_shape;
use super::shapes::CLAUDE_SERVER_429;
use super::{
    BlockCause, MOST_ROWS_OF_A_MESSAGE, ProviderBlock, collapsed_within_limit, message_rows,
};
use crate::config::ProviderKind;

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
    rows.first().filter(|row| row.starts_with('∷'))?;
    let parts: Vec<String> = message_rows(ProviderKind::Claude, rows)
        .take(MOST_ROWS_OF_A_MESSAGE + 1)
        .collect();
    if parts.len() > MOST_ROWS_OF_A_MESSAGE {
        return None;
    }
    let message = parts.join(" ");
    let matched = collapsed_within_limit(&message)?;
    matches_whole_shape(CLAUDE_SERVER_429, &matched).then(|| {
        let block = ProviderBlock::new(BlockCause::Unavailable, &message);
        (block, parts.len())
    })
}
