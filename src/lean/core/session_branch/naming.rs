use super::is_legacy_session_branch;
use crate::hash;
use crate::lean::names::fit_branch;
use crate::lean::*;

pub(super) fn sanitize_branch_slug(text: &str) -> String {
    let mut slug = String::new();
    let mut last_dash = false;
    for ch in text.chars() {
        if slug.len() >= 48 {
            break;
        }
        if ch.is_ascii_alphanumeric() {
            slug.push(ch.to_ascii_lowercase());
            last_dash = false;
        } else if !slug.is_empty() && !last_dash {
            slug.push('-');
            last_dash = true;
        }
    }
    slug.trim_matches('-').to_owned()
}

pub(super) fn unique_branch_name(
    project: &Path,
    base_name: &str,
    conversation: &str,
) -> Result<String> {
    let base = fit_branch(base_name, "");
    if !git::branch_exists(project, &base)? {
        return Ok(base);
    }
    for index in 2..=99 {
        let candidate = fit_branch(base_name, &format!("-{index}"));
        if !git::branch_exists(project, &candidate)? {
            return Ok(candidate);
        }
    }
    let short_id = &hash(conversation.as_bytes())[..8];
    let candidate = fit_branch(base_name, &format!("-{short_id}"));
    require(
        !git::branch_exists(project, &candidate)?,
        &format!("session branch {candidate} already exists"),
    )?;
    Ok(candidate)
}

pub(super) fn is_expected_worktree_branch(
    actual: &str,
    conversation: &str,
    renamed: Option<&str>,
    requested: Option<&str>,
) -> bool {
    if renamed == Some(actual) || is_legacy_session_branch(actual, conversation) {
        return true;
    }
    let Some(requested) = requested else {
        return false;
    };
    let suffixed = |suffix: &str| {
        !suffix.is_empty()
            && suffix
                .bytes()
                .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit())
    };
    actual == requested
        || actual == fit_branch(requested, "")
        || actual
            .strip_prefix(&format!("{requested}-"))
            .is_some_and(suffixed)
        || actual.rsplit_once('-').is_some_and(|(_, suffix)| {
            suffixed(suffix) && actual == fit_branch(requested, &format!("-{suffix}"))
        })
}
