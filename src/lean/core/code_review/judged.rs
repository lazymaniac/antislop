//! A judged or gate part: a check agent looks for problems, and a confirm
//! agent with the same profile tests what it found, in a session of its own.
//! Both sit at one desk and work on the reviewed commit. The check agents of
//! all desks read in one checkout that nobody changes. A confirm agent may have
//! to change something to prove a finding, so it has a checkout of its own, and
//! the agents of the gates, who never work at the same time, share one. What
//! they report is saved by their result tool, so only what is missing runs
//! again.

use super::desks::Desk;
use super::gate::commands_run;
use super::job::{Job, independent_turn};
use crate::lean::agent_tools::turn_inputs::TurnInputs;
use crate::lean::code_review::brief::{Brief, CommandResult, SIZE_CHECK, Target};
use crate::lean::code_review::brief::{check_prompt, confirm_prompt, gate_check_prompt};
use crate::lean::code_review::{AgentWork, Step, Work};
use crate::lean::code_review::{CHECK_ROLE, CONFIRM_ROLE, Check, PartFile};
use crate::lean::code_size::Report;
use crate::lean::prompt_context::SessionContext;
use crate::lean::store::{PartDone, PartKind, ReviewPart};
use crate::lean::*;

/// What both agents of a part are given.
struct Judged<'a> {
    job: &'a Job,
    part: &'a ReviewPart,
    desk: &'a Desk,
    checks: Vec<Check>,
    /// The files to judge: those of the part, for a gate without any the whole
    /// scope.
    files: Vec<PartFile>,
    /// The measured sizes, for a part that judges them.
    sizes: Option<&'a Report>,
    /// Whether findings of low severity are wanted now.
    trifles: bool,
    /// What the project's own commands gave, so that no agent runs them.
    commands: Vec<CommandResult>,
}

/// One turn at the desk of a part.
struct Turn {
    role: String,
    /// `Role` goes on in the conversation of the agent's last turn.
    policy: SessionPolicy,
    shown: AgentWork,
}

pub(super) fn run(job: &Job, part: &ReviewPart, desk: &Desk) -> Result<PartDone> {
    let judged = Judged::of(job, part, desk)?;
    judged.check()?;
    judged.require_run()?;
    judged.confirm()?;
    // The tools saved results and findings; the job marks the part done.
    Ok(PartDone::default())
}

impl<'a> Judged<'a> {
    fn of(job: &'a Job, part: &'a ReviewPart, desk: &'a Desk) -> Result<Self> {
        let inventory = job.review.inventory.iter();
        let checks = inventory.filter(|check| part.checks.contains(&check.id));
        Ok(Self {
            job,
            part,
            desk,
            checks: checks.cloned().collect(),
            files: match part.kind {
                PartKind::Gate if part.files.is_empty() => {
                    job.review.files_in_full().cloned().collect()
                }
                _ => part.files.clone(),
            },
            sizes: sizes(job, part)?,
            commands: commands_run(job)?,
            trifles: job
                .slot
                .core
                .store
                .code_review_choices(&job.review.id)?
                .trifles,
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
                let turn = self.new_turn(CHECK_ROLE, Step::Check);
                self.turn(turn, |brief, _, inputs| gate_check_prompt(brief, inputs))?
            }
            _ => self.read_and_check()?,
        };
        require(reported()?, &failure)
    }

    /// The reviewer goes on in one conversation from list to list of checks as
    /// long as the files stay, so that it reads them once.
    fn read_and_check(&self) -> Result<String> {
        let mut turn = self.new_turn(CHECK_ROLE, Step::Check);
        if self.desk.has_read(&self.part.files) {
            turn.policy = SessionPolicy::Role;
        }
        let failure = self.turn(turn, |brief, context, _| {
            check_prompt(brief, !context.fresh())
        })?;
        self.desk.note_read(&self.part.files);
        Ok(failure)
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
        let known = store.judged_elsewhere(&self.job.review.id, self.part.position)?;
        let mut turn = self.new_turn(CONFIRM_ROLE, Step::Confirm);
        turn.shown.findings = candidates.len();
        let failure = self.turn(turn, |brief, _, inputs| {
            confirm_prompt(brief, &candidates, &known, inputs)
        })?;
        require(undecided()?.is_empty(), &failure)
    }

    /// A turn of the agent of this desk whose role starts with `prefix`, in a
    /// conversation of its own.
    fn new_turn(&self, prefix: &str, step: Step) -> Turn {
        let (list, lists) = self.job.list_of(self.part);
        Turn {
            role: format!("{prefix}{}", self.desk.name),
            policy: SessionPolicy::Independent,
            shown: AgentWork {
                list,
                lists,
                ..AgentWork::new(step, &self.part.files, &self.checks)
            },
        }
    }

    /// Runs one turn, which also ends the CLI of its agent. Returns why it gave
    /// no result, for a caller that finds none.
    fn turn(
        &self,
        turn: Turn,
        mut prompt: impl FnMut(&Brief<'_>, SessionContext, &mut TurnInputs) -> String,
    ) -> Result<String> {
        let role = turn.role;
        let directory = self.directory(turn.shown.step)?;
        let dir = directory.to_string_lossy().into_owned();
        let brief = self.brief(&dir);
        let missing = || Error::Invalid("this part names no reviewer".into());
        let reviewer = self.part.reviewer.clone().ok_or_else(missing)?;
        let position = self.part.position;
        let slot = &self.job.slot;
        slot.take_up(&role, Work::Part(position), &turn.shown)?;
        let step = turn.shown.step;
        let review_id = &self.job.review.id;
        slot.run_role_turn(
            &role,
            |fresh| TurnSetup {
                session_policy: if fresh {
                    SessionPolicy::Independent
                } else {
                    turn.policy.clone()
                },
                ..independent_turn(
                    &slot.core,
                    &slot.conversation,
                    role.clone(),
                    directory.clone(),
                    reviewer.clone(),
                )
            },
            |context, inputs| Ok(prompt(&brief, context, inputs)),
            || match step {
                Step::Check => slot.core.store.judged_reported(review_id, position),
                Step::Confirm => slot
                    .core
                    .store
                    .judged_candidates(review_id, position)
                    .map(|candidates| candidates.is_empty()),
                Step::Recheck => Ok(false),
            },
        )?;
        self.job.record_turn(position, &role)
    }

    /// The project's directory in the checkout for a turn of this `step`.
    fn directory(&self, step: Step) -> Result<PathBuf> {
        let job = self.job;
        let checkout = match (self.part.kind, step) {
            (PartKind::Gate, _) => job.snapshot_checkout("gates")?,
            (_, Step::Check) => job.reading_checkout()?,
            _ => job.snapshot_checkout(&format!("checker-{}", self.desk.name))?,
        };
        job.at_project_prefix(&checkout)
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
            trifles: self.trifles,
            commands: Some(&self.commands),
        }
    }
}

fn sizes<'a>(job: &'a Job, part: &ReviewPart) -> Result<Option<&'a Report>> {
    if !part.checks.iter().any(|check| check == SIZE_CHECK) {
        return Ok(None);
    }
    job.sizes()
}
