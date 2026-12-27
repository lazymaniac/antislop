//! The recheck track of the job that holds a review's slot: one thread, which
//! takes one fix session after another, so it adds at most one agent, until no
//! finding waits and no parts run.

use super::super::job::announce_progress;
use super::super::slot::{Slot, WAIT};
use super::Recheck;
use crate::lean::store::{FixEnd, Rechecked};
use crate::lean::*;
use std::collections::HashSet;
use std::thread;

struct Rechecks<'a> {
    slot: &'a Slot,
    /// Findings whose recheck could not be saved; this job takes them no more.
    unsaved: HashSet<String>,
}

/// The findings of one fix session that wait to be checked.
pub(super) struct Batch {
    session: String,
    end: FixEnd,
    findings: Vec<String>,
}

enum Next {
    Check(Batch),
    Paused,
    Nothing,
}

impl Slot {
    /// Starts the track that checks findings again and then ends the job,
    /// unless it runs already.
    pub(in crate::lean::core::code_review) fn track_rechecks(self: &Arc<Self>) {
        if self.tracked.swap(true, Ordering::SeqCst) {
            return;
        }
        let slot = self.clone();
        thread::spawn(move || slot.report(Rechecks::of(&slot).end_job()));
    }
}

impl<'a> Rechecks<'a> {
    fn of(slot: &'a Slot) -> Self {
        Self {
            slot,
            unsaved: HashSet::new(),
        }
    }

    /// Checks what waits until the slot can be given up. A stopped job takes
    /// no further recheck.
    fn end_job(mut self) -> Result<()> {
        loop {
            self.run()?;
            if self.slot.was_stopped() || self.slot.free_unless(|| self.waits())? {
                return Ok(());
            }
        }
    }

    /// Checks what waits, and returns once nothing does and no parts run, or on
    /// a stop.
    fn run(&mut self) -> Result<()> {
        loop {
            if self.slot.was_stopped() {
                return self.stop();
            }
            match self.next()? {
                Next::Check(batch) => self.check(batch),
                Next::Nothing if !self.slot.runs_parts() => return Ok(()),
                Next::Nothing | Next::Paused => thread::sleep(WAIT),
            }
        }
    }

    fn waits(&self) -> Result<bool> {
        let next = self
            .slot
            .core
            .next_batch(&self.slot.review, &self.unsaved)?;
        Ok(self.slot.runs_parts() || next.is_some())
    }

    fn next(&self) -> Result<Next> {
        let core = &self.slot.core;
        Ok(match core.next_batch(&self.slot.review, &self.unsaved)? {
            None => Next::Nothing,
            Some(_) if core.store.paused(&self.slot.conversation)? => Next::Paused,
            Some(batch) => Next::Check(batch),
        })
    }

    fn check(&mut self, batch: Batch) {
        match Recheck::new(self.slot, batch.session, batch.end) {
            Ok(recheck) => self.unsaved.extend(recheck.run(&batch.findings)),
            Err(error) => {
                self.slot.report(Err(error));
                self.unsaved.extend(batch.findings);
            }
        }
    }

    /// A stop by the user ends the rechecks as well; a shutdown leaves them
    /// waiting.
    fn stop(&self) -> Result<()> {
        let core = &self.slot.core;
        let waiting = core.store.waiting_rechecks(&self.slot.review)?;
        if waiting.is_empty() || core.shutting_down() {
            return Ok(());
        }
        for (session, id) in waiting {
            let stopped = Rechecked::Unanswered(prompts::RECHECK_STOPPED);
            core.store.conclude_recheck(&session, &id, stopped)?;
        }
        announce_progress(core, &self.slot.review)
    }
}

impl Core {
    /// The first fix session with findings of `review` that can be checked now.
    pub(super) fn next_batch(
        &self,
        review: &str,
        passed_over: &HashSet<String>,
    ) -> Result<Option<Batch>> {
        let mut waiting = self.store.waiting_rechecks(review)?;
        waiting.retain(|(_, id)| !passed_over.contains(id));
        for (session, _) in &waiting {
            let Some(end) = self.fix_end(session)? else {
                continue;
            };
            let own = waiting.iter().filter(|(other, _)| other == session);
            return Ok(Some(Batch {
                session: session.clone(),
                end,
                findings: own.map(|(_, id)| id.clone()).collect(),
            }));
        }
        Ok(None)
    }
}
