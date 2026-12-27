//! A judged or gate part: a check agent looks for problems, and a confirm
//! agent with the same profile tests what it found, in a session of its own.
//! Both work on the reviewed commit, in the checkout of their lane or in the
//! one of the gates. What they report is saved by their result tool, so only
//! what is missing runs again.

use super::gate::commands_run;
use super::job::Job;
use crate::lean::agent_tools::turn_inputs::TurnInputs;
use crate::lean::code_review::brief::{Brief, SIZE_CHECK, Target};
use crate::lean::code_review::brief::{check_prompt, confirm_prompt, gate_check_prompt};
use crate::lean::code_review::{CHECK_ROLE, CONFIRM_ROLE, Check, PartFile};
use crate::lean::code_size::Report;
use crate::lean::store::{PartChange, PartDone, PartKind, PartState, ReviewPart};
use crate::lean::*;

/// What both agents of a part are given.
struct Judged<'a> {
    job: &'a Job,
    part: &'a ReviewPart,
    checks: Vec<Check>,
    /// The files to judge: those of the part, for a gate the whole scope.
    files: Vec<PartFile>,
    /// The measured sizes, for a part that judges them.
    sizes: Option<&'a Report>,
}

pub(super) fn run(job: &Job, part: &ReviewPart) -> Result<PartDone> {
    let judged = Judged::of(job, part)?;
    judged.check()?;
    judged.require_run()?;
    judged.confirm()?;
    // The tools saved results and findings; the job marks the part done.
    Ok(PartDone::default())
}

impl<'a> Judged<'a> {
    fn of(job: &'a Job, part: &'a ReviewPart) -> Result<Self> {
        let inventory = job.review.inventory.iter();
        let checks = inventory.filter(|check| part.checks.contains(&check.id));
        Ok(Self {
            job,
            part,
            checks: checks.cloned().collect(),
            files: match part.kind {
                PartKind::Gate => job.review.files_in_full().cloned().collect(),
                _ => part.files.clone(),
            },
            sizes: sizes(job, part)?,
        })
    }

    fn check(&self) -> Result<()> {
        let store = &self.job.slot.core.store;
        let reported = || store.judged_reported(&self.job.review.id, self.part.position);
        if reported()? {
            return Ok(());
        }
        let failure = match self.part.kind {
            PartKind::Gate => {
                let commands = commands_run(self.job)?;
                let prompt = |brief: &Brief<'_>, inputs: &mut TurnInputs| {
                    gate_check_prompt(brief, &commands, inputs)
                };
                self.turn(CHECK_ROLE, prompt)?
            }
            _ => self.turn(CHECK_ROLE, |brief, _| check_prompt(brief))?,
        };
        require(reported()?, &failure)
    }

    /// A gate that says it could not run its tools leaves its part to be
    /// continued, with that as the reason.
    fn require_run(&self) -> Result<()> {
        let store = &self.job.slot.core.store;
        let unrun = store.judged_not_run(&self.job.review.id, self.part.position)?;
        unrun.map_or(Ok(()), |reason| Err(Error::Invalid(reason)))
    }

    fn confirm(&self) -> Result<()> {
        let store = &self.job.slot.core.store;
        let undecided = || store.judged_candidates(&self.job.review.id, self.part.position);
        let candidates = undecided()?;
        if candidates.is_empty() {
            return Ok(());
        }
        let prompt =
            |brief: &Brief<'_>, inputs: &mut TurnInputs| confirm_prompt(brief, &candidates, inputs);
        let failure = self.turn(CONFIRM_ROLE, prompt)?;
        require(undecided()?.is_empty(), &failure)
    }

    /// Runs one agent, whose turn also ends its CLI. Returns why it gave no
    /// result, for a caller that finds none.
    fn turn(
        &self,
        prefix: &str,
        mut prompt: impl FnMut(&Brief<'_>, &mut TurnInputs) -> String,
    ) -> Result<String> {
        require(!self.job.slot.was_stopped(), "the review was stopped")?;
        let core = &self.job.slot.core;
        let role = format!("{prefix}{}", self.part.position);
        let directory = self.directory()?;
        let dir = directory.to_string_lossy().into_owned();
        let brief = self.brief(&dir);
        let setup = self.setup(&role, directory.clone())?;
        let ran = core.turn(setup, &self.job.slot.cancel, |_, inputs| {
            prompt(&brief, inputs)
        });
        ran?;
        self.record_turn(&role)
    }

    /// The project's directory in the checkout of the gates or of this lane.
    fn directory(&self) -> Result<PathBuf> {
        let checkout = match self.part.kind {
            PartKind::Gate => self.job.gates_checkout()?,
            _ => self.job.snapshot_checkout(&self.job.lane(self.part))?,
        };
        let prefix = git::ok(&self.job.repository, &["rev-parse", "--show-prefix"])?;
        Ok(checkout.join(prefix))
    }

    fn brief<'b>(&'b self, dir: &'b str) -> Brief<'b> {
        let review = &self.job.review;
        let target = match &review.base {
            Some(base) => Target::Change {
                base,
                result: Some(&review.snapshot),
            },
            None => Target::Existing,
        };
        Brief {
            dir,
            target,
            files: &self.files,
            checks: &self.checks,
            sizes: self.sizes,
        }
    }

    fn setup<'b>(&'b self, role: &str, cwd: PathBuf) -> Result<TurnSetup<'b>> {
        let missing = || Error::Invalid("this part names no reviewer".into());
        let reviewer = self.part.reviewer.clone().ok_or_else(missing)?;
        Ok(TurnSetup {
            session_policy: SessionPolicy::Independent,
            conversation: &self.job.slot.conversation,
            plan_id: None,
            role: role.to_owned(),
            profile: Ok(reviewer),
            cwd,
            add_dirs: Vec::new(),
            upto_message: 0,
            review_generation: None,
        })
    }

    /// Notes on the part which turn worked on it last and returns its error.
    fn record_turn(&self, role: &str) -> Result<String> {
        let store = &self.job.slot.core.store;
        let turn = store.last_turn(&self.job.slot.conversation, role)?;
        let Some(turn) = turn else {
            return Ok(silent_turn_reason(None));
        };
        let change = PartChange {
            state: PartState::Running,
            turn: Some(turn.id),
            reason: None,
        };
        store.set_code_review_part(&self.job.review.id, self.part.position, &change)?;
        Ok(silent_turn_reason(turn.error))
    }
}

/// Why an agent whose turn recorded `error` gave no result.
pub(super) fn silent_turn_reason(error: Option<String>) -> String {
    error.unwrap_or_else(|| "the agent ended its turn without a result".into())
}

fn sizes<'a>(job: &'a Job, part: &ReviewPart) -> Result<Option<&'a Report>> {
    if !part.checks.iter().any(|check| check == SIZE_CHECK) {
        return Ok(None);
    }
    job.sizes()
}
