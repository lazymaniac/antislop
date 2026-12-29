//! Long lists go out in pages.

use super::{review_id, view};
use crate::lean::daemon::dispatch::*;

/// Skipped files or findings in one reply.
const PAGE: usize = 500;

/// The page size a request asks for, and never an empty or unbounded one.
pub(super) fn page_size(limit: Option<usize>) -> usize {
    limit.unwrap_or(PAGE).clamp(1, PAGE)
}

pub(in crate::lean::daemon::dispatch) fn skipped(
    context: &Context<'_>,
    conversation: &str,
    after: &str,
    limit: Option<usize>,
) -> Result<Value> {
    let review = review_id(context, conversation)?;
    let size = page_size(limit);
    let store = &context.core.store;
    let mut files = store.code_review_skipped(&review, after, size + 1)?;
    let more = files.len() > size;
    files.truncate(size);
    Ok(json!({"skipped": view::skipped(&files), "more": more}))
}

pub(in crate::lean::daemon::dispatch) fn page(
    context: &Context<'_>,
    conversation: &str,
    after: (u64, u32),
    limit: Option<usize>,
) -> Result<Value> {
    let review = review_id(context, conversation)?;
    let size = page_size(limit);
    let store = &context.core.store;
    let mut rows = store.code_review_findings(&review, after, size + 1)?;
    let more = rows.len() > size;
    rows.truncate(size);
    let rows: Vec<Value> = rows.iter().map(view::row).collect();
    Ok(json!({"findings": rows, "more": more}))
}
