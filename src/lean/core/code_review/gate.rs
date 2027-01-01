//! What every agent is told besides its part: the project commands that already
//! ran, so that none of them runs again.

use super::job::Job;
use crate::lean::code_review::Source;
use crate::lean::code_review::brief::CommandResult;
use crate::lean::*;

/// The results of the commands, which run before all agents start, in this job
/// or in an earlier one.
pub(super) fn commands_run(job: &Job) -> Result<Vec<CommandResult>> {
    let core = &job.slot.core;
    let review = core.stored_code_review(&job.slot.conversation)?;
    let tree = git::tree_identity(&job.repository, &job.review.snapshot)?;
    let commands = review.inventory.iter();
    let commands = commands.filter(|check| check.source == Source::Command);
    let mut ran = Vec::new();
    for check in commands {
        let mut results = review.results.iter();
        let Some(result) = results.find(|result| result.check == check.id) else {
            continue;
        };
        let mut result = result.clone();
        // The note of a command that failed names its log already.
        if result.note.is_empty()
            && let Some(recorded) = core.recorded_check(&tree, &check.text)?
        {
            result.note = format!(
                prompts::template!(COMMAND_LOG),
                log = recorded.log.display()
            );
        }
        ran.push(CommandResult {
            command: check.text.clone(),
            result,
        });
    }
    Ok(ran)
}
