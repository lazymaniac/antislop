//! A judged part: a check agent looks for problems, and a confirm agent with
//! the same profile tests what it found, in a session of its own. Both read
//! the reviewed commit in the checkout of their lane. What they report is
//! saved by their result tool, so only what is missing runs again.

use super::job::Job;
use crate::lean::agent_tools::turn_inputs::TurnInputs;
use crate::lean::code_review::brief::{Brief, SIZE_CHECK, Target, check_prompt, confirm_prompt};
use crate::lean::code_review::{CHECK_ROLE, CONFIRM_ROLE, Check};
use crate::lean::code_size::Report;
use crate::lean::store::{PartChange, PartDone, PartState, ReviewPart};
use crate::lean::*;

/// What both agents of a part are given.
struct Judged<'a> {
    job: &'a Job,
    part: &'a ReviewPart,
    checks: Vec<Check>,
    /// The measured sizes, for a part that judges them.
    sizes: Option<&'a Report>,
}

pub(super) fn run(job: &Job, part: &ReviewPart) -> Result<PartDone> {
    let judged = Judged::of(job, part)?;
    judged.check()?;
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
            sizes: sizes(job, part)?,
        })
    }

    fn check(&self) -> Result<()> {
        let store = &self.job.slot.core.store;
        let reported = || store.judged_reported(&self.job.review.id, self.part.position);
        if reported()? {
            return Ok(());
        }
        let failure = self.turn(CHECK_ROLE, |brief, _| check_prompt(brief))?;
        require(reported()?, &failure)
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
        require(!self.job.stopped(), "the review was stopped")?;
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

    /// The project's directory in the checkout of this lane, as git made it.
    fn directory(&self) -> Result<PathBuf> {
        let checkout = self.job.snapshot_checkout(&self.job.lane(self.part))?;
        let prefix = git::ok(&self.job.project, &["rev-parse", "--show-prefix"])?;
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
            files: &self.part.files,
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
        let silent = || "the agent ended its turn without a result".to_owned();
        let Some(turn) = turn else {
            return Ok(silent());
        };
        let change = PartChange {
            state: PartState::Running,
            turn: Some(turn.id),
            reason: None,
        };
        store.set_code_review_part(&self.job.review.id, self.part.position, &change)?;
        Ok(turn.error.unwrap_or_else(silent))
    }
}

fn sizes<'a>(job: &'a Job, part: &ReviewPart) -> Result<Option<&'a Report>> {
    if !part.checks.iter().any(|check| check == SIZE_CHECK) {
        return Ok(None);
    }
    job.sizes()
}
