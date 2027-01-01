//! The confirm agent of a recheck: a fresh turn with the finding as its
//! candidate, on the result of the fix, with the profile that judged it.

use super::super::job::{independent_turn, silent_turn_reason};
use super::{CHECKOUT, Fix, Recheck};
use crate::lean::code_review::brief::{Brief, Target, confirm_prompt};
use crate::lean::code_review::{AgentWork, Step};
use crate::lean::code_review::{CONFIRM_ROLE, Check, FIXES_DESK, PartFile, Work, finding_label};
use crate::lean::store::ReviewFinding;
use crate::lean::turn_result::{Tested, TurnResult};
use crate::lean::*;
use std::slice;

impl Recheck<'_> {
    /// Whether the problem still holds.
    pub(super) fn confirm(&self, fix: &Fix, finding: &ReviewFinding) -> Result<bool> {
        let core = &self.slot.core;
        let role = format!("{CONFIRM_ROLE}{FIXES_DESK}");
        let directory = self.directory(&fix.commit)?;
        let dir = directory.to_string_lossy().into_owned();
        let files = self.files(&fix.commit, finding)?;
        let checks = self.checks(finding);
        let brief = Brief {
            dir: &dir,
            target: Target::Existing,
            files: &files,
            checks: &checks,
            sizes: None,
            // Whether the problem is gone does not depend on how small it is.
            trifles: true,
            commands: None,
        };
        let label = finding_label(finding.number);
        let candidate = core.store.candidate(&self.review.id, &finding.id, label)?;
        let conversation = &self.slot.conversation;
        let reviewer = self.reviewer(finding.part)?;
        let shown = AgentWork {
            findings: 1,
            ..AgentWork::new(Step::Recheck, &files, &checks)
        };
        self.slot
            .take_up(&role, Work::Finding(finding.number), &shown)?;
        let answer = self.slot.run_role_turn(
            &role,
            |_| {
                independent_turn(
                    core,
                    conversation,
                    role.clone(),
                    directory.clone(),
                    reviewer.clone(),
                )
            },
            |_, inputs| {
                let prompt = confirm_prompt(&brief, slice::from_ref(&candidate), &[], inputs);
                Ok(format!("{prompt}\n\n{}", prompts::RECHECK_AGENT_NOTE))
            },
            || Ok(false),
        )?;
        match answer {
            Some(answer) => held(&answer),
            None => Err(self.failure(&role)?),
        }
    }

    /// The project's directory in the checkout of the recheck.
    fn directory(&self, commit: &str) -> Result<PathBuf> {
        let checkout = {
            let _one = self.slot.checkouts.lock().expect("review checkout mutex");
            git::cancelled_by(&self.slot.cancel, || self.pin().checkout(CHECKOUT, commit))?
        };
        Ok(checkout.join(git::project_prefix(&self.project)?))
    }

    /// The whole file of the finding, if `commit` still holds it.
    fn files(&self, commit: &str, finding: &ReviewFinding) -> Result<Vec<PartFile>> {
        let lines = git::tree_line_counts(&self.project, commit)?;
        let whole = |path: &String| {
            Some(PartFile {
                path: path.clone(),
                first_line: 1,
                last_line: *lines.get(path)?,
            })
        };
        Ok(finding.path.iter().filter_map(whole).collect())
    }

    fn checks(&self, finding: &ReviewFinding) -> Vec<Check> {
        let inventory = self.review.inventory.iter();
        let named = inventory.filter(|check| check.id == finding.check);
        named.cloned().collect()
    }

    /// Who judged the part of a finding.
    fn reviewer(&self, part: u32) -> Result<ResolvedProfile> {
        let mut parts = self.review.parts.iter();
        let part = parts.find(|found| found.position == part);
        let missing = || Error::Invalid("the part of this finding names no reviewer".into());
        part.and_then(|part| part.reviewer.clone())
            .ok_or_else(missing)
    }

    /// Why the agent of `role` gave no result.
    fn failure(&self, role: &str) -> Result<Error> {
        let store = &self.slot.core.store;
        let turn = store.last_turn(&self.slot.conversation, role)?;
        let error = turn.and_then(|turn| turn.error);
        Ok(Error::Invalid(silent_turn_reason(error)))
    }
}

/// The decision of the confirm agent on its one candidate.
fn held(answer: &str) -> Result<bool> {
    let undecided = || Error::Invalid("the agent ended its turn without a decision".into());
    let TurnResult::Confirmation { decisions } = TurnResult::decode(answer) else {
        return Err(undecided());
    };
    let decision = decisions.first().ok_or_else(undecided)?;
    match decision.verdict {
        Tested::Holds => Ok(true),
        Tested::Rejected => Ok(false),
        Tested::NotChecked => Err(Error::Invalid(decision.reason.clone())),
    }
}
