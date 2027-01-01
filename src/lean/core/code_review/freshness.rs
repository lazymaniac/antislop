//! Reads what a preview of a fix compares: the reviewed commit, the one the fix
//! starts from and the working tree as it is now.

use crate::lean::code_review::{File, FixCheck, FixStart, Origin};
use crate::lean::code_review::{Resolved, ScopeFile, SizeReview};
use crate::lean::code_review::{Version, Versions, fix_preview, unread};
use crate::lean::code_review::{measure_sizes, size_review};
use crate::lean::code_size::Limits;
use crate::lean::core::session_branch::PlanStart;
use crate::lean::store::{CodeReview, ReviewFinding};
use crate::lean::tasks::status;
use crate::lean::*;
use std::collections::{HashMap, HashSet};

const FIX_NEEDS_GIT: &str = "fixing needs Git: this review is of a project with no Git repository. \
     After `git init` antislop may keep the project's state elsewhere, so review it again";

impl Core {
    /// What a fix of the marked findings would take. It changes neither marks
    /// nor files of the project; the answer is kept for the fix request.
    pub fn preview_fix(&self, conversation: &str) -> Result<FixCheck> {
        let review = self.stored_code_review(conversation)?;
        let project = self.code_review_project(conversation)?;
        if self.snapshot_repository(conversation, &review.snapshot)? != project {
            return Ok(FixCheck::Blocked(FIX_NEEDS_GIT.into()));
        }
        // A fix starts where every plan of the session does.
        let start = match self.next_plan_start(conversation, &project) {
            Ok(start) => start,
            Err(error) => return Ok(FixCheck::Blocked(error.to_string())),
        };
        let marked = self.store.fix_candidates(&review.id)?;
        let work = git::review_snapshot(&project)?;
        let paths = marked.iter().filter_map(|finding| finding.path.clone());
        // The snapshot does not hold such a file as it is, so it cannot be judged.
        if let Some(errors) = unread(&work.unreadable, paths.collect()) {
            let reason = format!("marked files cannot be read:{errors}");
            return Ok(FixCheck::Blocked(reason));
        }
        let versions = versions(&project, &review, &marked, &start, &work.commit)?;
        let start = FixStart {
            branch: &start.branch,
            commit: &start.commit,
            replaces_plan: is_unfinished(&self.store.latest_plan(conversation)?),
        };
        let preview = Arc::new(fix_preview(&marked, &review.inventory, &versions, &start));
        self.previews.keep_fix(&review.id, preview.clone());
        Ok(FixCheck::Shown(preview))
    }
}

/// Whether a plan has work left that nobody cancelled.
pub(super) fn is_unfinished(plan: &[Task]) -> bool {
    let done = [status::APPROVED, status::CANCELLED, status::SKIPPED];
    plan.iter()
        .any(|task| !done.contains(&task.status.as_str()))
}

fn versions(
    project: &Path,
    review: &CodeReview,
    marked: &[ReviewFinding],
    start: &PlanStart,
    work: &str,
) -> Result<Versions> {
    let reviewed = Version {
        files: files(project, &review.snapshot, marked)?,
        ..Version::default()
    };
    let at = |commit: &str| version(project, review, marked, &reviewed, commit);
    let fork = git::common_base(project, &start.commit, &start.main)?;
    let fork = (fork != start.commit).then(|| at(&fork)).transpose()?;
    let (start, work) = (at(&start.commit)?, at(work)?);
    Ok(Versions {
        reviewed,
        fork,
        start,
        work,
    })
}

/// Measuring reads the whole project, so it is left out when each file with a
/// size finding is as it was reviewed.
fn version(
    project: &Path,
    review: &CodeReview,
    marked: &[ReviewFinding],
    reviewed: &Version,
    commit: &str,
) -> Result<Version> {
    let files = files(project, commit, marked)?;
    let changed = marked.iter().filter(|finding| {
        let path = finding.path.as_deref().unwrap_or_default();
        reviewed.blob(path) != files.get(path).map(|file| file.blob.as_str())
    });
    let changed: Vec<ReviewFinding> = changed.cloned().collect();
    let sizes = sizes(project, commit, &changed, &review.limits)?.findings;
    Ok(Version { files, sizes })
}

/// The files of the findings that `commit` holds.
fn files(project: &Path, commit: &str, marked: &[ReviewFinding]) -> Result<HashMap<String, File>> {
    let paths = marked.iter().filter_map(|finding| finding.path.as_deref());
    let paths: HashSet<&str> = paths.collect();
    let mut entries = git::tree_files(project, commit)?;
    entries.retain(|entry| entry.is_file() && paths.contains(entry.path.as_str()));
    let ids: Vec<&str> = entries.iter().map(|entry| entry.id.as_str()).collect();
    let texts = git::blob_texts(project, &ids)?;
    let files = entries.into_iter().zip(texts);
    let file = |(entry, text): (git::TreeFile, Option<String>)| {
        let blob = entry.id;
        (entry.path, File { blob, text })
    };
    Ok(files.map(file).collect())
}

/// Measures the files of the marked size findings as `commit` holds them,
/// against nothing, so that every place over a limit is reported.
pub(super) fn sizes(
    project: &Path,
    commit: &str,
    marked: &[ReviewFinding],
    limits: &Limits,
) -> Result<SizeReview> {
    let sized = marked
        .iter()
        .filter(|finding| finding.origin == Origin::Measured);
    let paths = sized.filter_map(|finding| finding.path.as_deref());
    let files: Vec<ScopeFile> = paths.map(|path| ScopeFile::new(path, 0, "")).collect();
    if files.is_empty() {
        return Ok(SizeReview::default());
    }
    let resolved = Resolved {
        commit: commit.to_owned(),
        base: None,
        files,
        skipped: Vec::new(),
        lines: 0,
    };
    let measured = measure_sizes(project, &resolved, limits)?;
    size_review(project, &resolved, measured.as_ref())
}
