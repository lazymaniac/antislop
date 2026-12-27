//! Checkout and branch names written by earlier versions, which carry their
//! owner. They are parsed once, to adopt them into the name registry.
use crate::lean::core::worktree::paths::{
    checkout_directories, conversation_repositories, task_path_component,
};
use crate::lean::store::runtime_names::{self, CheckoutIdentity, NameRequest, Namespace};
use crate::lean::*;
use rusqlite::{OptionalExtension, Transaction};
use serde_json::Value;
use std::collections::BTreeSet;
use std::str::FromStr;

struct LegacyCheckout<'a> {
    task: &'a str,
    identity: String,
    /// `None` for a writer checkout.
    view_kind: Option<&'static str>,
}

fn parse_digits<T: FromStr>(text: &str) -> Option<T> {
    if text.is_empty()
        || !text.bytes().all(|byte| byte.is_ascii_digit())
        || (text.len() > 1 && text.starts_with('0'))
    {
        return None;
    }
    text.parse().ok()
}

fn parse_view<'a>(
    task: &'a str,
    kind: &'static str,
    generation: &str,
    round: &str,
) -> Option<LegacyCheckout<'a>> {
    let task = task_path_component(task).ok()?;
    let (generation, round) = (parse_digits(generation)?, parse_digits(round)?);
    Some(LegacyCheckout {
        task,
        identity: CheckoutIdentity::view(task, kind, generation, round),
        view_kind: Some(kind),
    })
}

fn parse(name: &str) -> Option<LegacyCheckout<'_>> {
    if let Some((task, rest)) = name.rsplit_once("-review-g") {
        let (generation, round) = rest.split_once('-')?;
        return parse_view(task, "review", generation, round);
    }
    if let Some((task, generation)) = name.rsplit_once("-observation-g") {
        return parse_view(task, "observation", generation, "0");
    }
    let (task, generation) = name.rsplit_once("-g")?;
    if task.starts_with("resume-") {
        return None;
    }
    let task = task_path_component(task).ok()?;
    Some(LegacyCheckout {
        task,
        identity: CheckoutIdentity::writer(task, parse_digits(generation)?),
        view_kind: None,
    })
}

/// Adopt existing legacy view and per-generation writer checkouts (and branches
/// left without a directory) before any cleanup uses the registry. Only names
/// whose task exists in this database are adopted.
pub(in crate::lean) fn adopt_existing_checkouts(store: &Store, state: &Path) -> Result<()> {
    let mut candidates = checkout_directories(state)?;
    for project in conversation_repositories(store)? {
        let branches = git::branches(&project, "antislop/").unwrap_or_default();
        candidates.extend(branch_checkout_names(&branches).map(str::to_owned));
    }
    adopt_checkouts(store, candidates)
}

pub(in crate::lean) fn branch_checkout_names<'a>(
    branches: impl IntoIterator<Item = &'a String>,
) -> impl Iterator<Item = &'a str> {
    branches
        .into_iter()
        .filter_map(|branch| branch.strip_prefix("antislop/"))
}

pub(in crate::lean) fn adopt_checkouts(store: &Store, candidates: BTreeSet<String>) -> Result<()> {
    let checkouts: Vec<_> = candidates
        .iter()
        .filter_map(|name| Some((name, parse(name)?)))
        .collect();
    if checkouts.is_empty() {
        return Ok(());
    }
    let mut db = store.db();
    let tx = db.transaction()?;
    for (name, checkout) in &checkouts {
        if runtime_names::owner(&tx, Namespace::Checkout, name)?.is_none() {
            adopt(&tx, name, checkout)?;
        }
    }
    tx.commit()?;
    Ok(())
}

fn adopt(tx: &Transaction<'_>, name: &str, checkout: &LegacyCheckout<'_>) -> Result<()> {
    let spec: Option<String> = tx
        .query_row(
            "SELECT spec FROM tasks WHERE id=?1",
            [checkout.task],
            |row| row.get(0),
        )
        .optional()?;
    let Some(spec) = spec else {
        return Ok(());
    };
    let spec: Value = serde_json::from_str(&spec).unwrap_or_default();
    let label = checkout
        .view_kind
        .or_else(|| spec["checkout_name"].as_str());
    let request = NameRequest::new(Namespace::Checkout, &checkout.identity, label);
    runtime_names::adopt(tx, &request, name).map(drop)
}
