//! What checking one finding again on the result of its fix says.

use super::super::command::{self, Ran, Reported, line_still_reported};
use super::super::freshness::sizes;
use super::{Fix, Recheck, kept};
use crate::lean::code_review::{Origin, Outcome, SizeReview};
use crate::lean::code_review::{closest_size_line, place_text, plan_names_finding};
use crate::lean::store::{FindingDetail, ReviewFinding};
use crate::lean::tasks::TaskContract;
use crate::lean::*;
use std::collections::HashMap;

/// What the findings of a recheck share, so that their files are measured once
/// and each command runs once. A failure is shared as well.
#[derive(Default)]
pub(super) struct Shared<'a> {
    /// The findings of the recheck, which one measurement covers.
    ids: &'a [String],
    sizes: Option<std::result::Result<SizeReview, String>>,
    runs: HashMap<&'a str, std::result::Result<Ran<'a>, String>>,
}

impl<'a> Shared<'a> {
    pub(super) fn of(ids: &'a [String]) -> Self {
        Self {
            ids,
            ..Self::default()
        }
    }
}

/// Whether the check still finds the problem.
enum Found {
    Nothing,
    Problem,
    /// The problem, at this `path:line`.
    ProblemAt(String),
}

impl Recheck<'_> {
    pub(super) fn outcome<'a>(
        &'a self,
        fix: &Fix,
        shared: &mut Shared<'a>,
        id: &str,
    ) -> Result<(Outcome, String)> {
        let store = &self.slot.core.store;
        let detail = store.code_review_finding(&self.review.id, id)?;
        if let Some(reason) = self.left_out(fix, &detail.finding)? {
            return Ok((Outcome::Left, reason.into()));
        }
        let found = match detail.finding.origin {
            Origin::Measured => self.measured(fix, shared, &detail.finding)?,
            Origin::Command => self.command(fix, shared, &detail)?,
            Origin::Judged => self.judged(fix, &detail.finding)?,
        };
        Ok(noted(&fix.branch, found))
    }

    /// Why the fix never had the finding to work on.
    fn left_out(&self, fix: &Fix, finding: &ReviewFinding) -> Result<Option<&'static str>> {
        if let Some(path) = &finding.path
            && !self.has_file(&fix.base, path)?
        {
            return Ok(Some(prompts::RECHECK_GONE));
        }
        let specs = self.slot.core.store.plan_specs(&self.end.plan)?;
        let tasks = specs.into_iter().map(serde_json::from_value);
        let tasks = tasks.collect::<std::result::Result<Vec<TaskContract>, _>>()?;
        let planned = plan_names_finding(&tasks, finding.number);
        Ok((!planned).then_some(prompts::RECHECK_UNPLANNED))
    }

    fn has_file(&self, commit: &str, path: &str) -> Result<bool> {
        Ok(git::tree_regular_paths(&self.project, commit)?.contains(path))
    }

    /// Measures the file again; a size finding always names one.
    fn measured(
        &self,
        fix: &Fix,
        shared: &mut Shared<'_>,
        finding: &ReviewFinding,
    ) -> Result<Found> {
        let path = finding.path.as_deref().unwrap_or_default();
        if !self.has_file(&fix.commit, path)? {
            return Ok(Found::Nothing);
        }
        let sized = shared.sizes.get_or_insert_with(|| {
            let sized = self.measure(&fix.commit, shared.ids);
            sized.map_err(|error| error.to_string())
        });
        let sized = kept(sized)?;
        let mut unread = sized.unmeasured.iter();
        let unread = unread.find(|file| finding.function.is_some() && file.path == path);
        if let Some(file) = unread {
            let reason = format!("{path} could not be measured: {}", file.reason);
            return Err(Error::Invalid(reason));
        }
        let line = closest_size_line(&sized.findings, finding);
        Ok(at(path, line))
    }

    /// Measures the files of the size findings among `ids`.
    fn measure(&self, commit: &str, ids: &[String]) -> Result<SizeReview> {
        let store = &self.slot.core.store;
        let read = |id: &String| store.code_review_finding(&self.review.id, id);
        let findings = ids.iter().map(|id| Ok(read(id)?.finding));
        let findings = findings.collect::<Result<Vec<_>>>()?;
        sizes(&self.project, commit, &findings, &self.review.limits)
    }

    /// Runs the command again. It still finds the problem of a place when its
    /// output has the same message for that path.
    fn command<'a>(
        &'a self,
        fix: &Fix,
        shared: &mut Shared<'a>,
        detail: &FindingDetail,
    ) -> Result<Found> {
        let finding = &detail.finding;
        let mut inventory = self.review.inventory.iter();
        let check = inventory.find(|check| check.id == finding.check);
        let missing = || Error::Invalid("the review no longer names this command".into());
        let command = &check.ok_or_else(missing)?.text;
        let ran = shared.runs.entry(command).or_insert_with(|| {
            let ran = command::ran(self.slot, &self.project, &fix.commit, command);
            ran.map_err(|error| error.to_string())
        });
        let ran = kept(ran)?;
        if ran.check.passed() {
            return Ok(Found::Nothing);
        }
        let Some(path) = finding.path.as_deref() else {
            return Ok(Found::Problem);
        };
        let reported = Reported {
            path,
            text: &detail.text,
        };
        let line = line_still_reported(self.slot, &self.project, &fix.commit, &reported, ran)?;
        Ok(at(path, line))
    }

    fn judged(&self, fix: &Fix, finding: &ReviewFinding) -> Result<Found> {
        let holds = self.confirm(fix, finding)?;
        Ok(if holds {
            Found::Problem
        } else {
            Found::Nothing
        })
    }
}

fn at(path: &str, line: Option<usize>) -> Found {
    line.map_or(Found::Nothing, |line| {
        Found::ProblemAt(place_text(path, Some(line)))
    })
}

fn noted(branch: &str, found: Found) -> (Outcome, String) {
    match found {
        Found::Nothing => (
            Outcome::Fixed,
            format!(prompts::template!(RECHECK_FIXED), branch = branch),
        ),
        Found::Problem => (
            Outcome::Failing,
            format!(prompts::template!(RECHECK_FAILING), branch = branch),
        ),
        Found::ProblemAt(place) => (
            Outcome::Failing,
            format!(
                prompts::template!(RECHECK_FAILING_AT),
                place = place,
                branch = branch
            ),
        ),
    }
}
