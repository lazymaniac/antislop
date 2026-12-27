//! What a gate is told besides its part: the project commands that already
//! ran, so that it does not run them again.

use super::job::Job;
use crate::lean::code_review::Source;
use crate::lean::code_review::brief::CommandResult;
use crate::lean::*;

/// The results as they are now: the commands run before the gates, in this
/// job or in an earlier one.
pub(super) fn commands_run(job: &Job) -> Result<Vec<CommandResult>> {
    let core = &job.slot.core;
    let review = core.stored_code_review(&job.slot.conversation)?;
    let commands = review.inventory.iter();
    let commands = commands.filter(|check| check.source == Source::Command);
    let ran = commands.filter_map(|check| {
        let mut results = review.results.iter();
        let result = results.find(|result| result.check == check.id)?;
        Some(CommandResult {
            command: check.text.clone(),
            result: result.clone(),
        })
    });
    Ok(ran.collect())
}
