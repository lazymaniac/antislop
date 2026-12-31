use super::WriterIntegration;
use crate::lean::*;

mod flow;
mod landing;

impl WriterIntegration<'_> {
    /// Land an approved writer's change on the project branch.
    pub(in crate::lean::core) fn land(self) -> Result<()> {
        let operation = self.core.operation(self.conversation)?;
        operation.bind_task(&self.task.id);
        let source = self.core.locks.source(self.conversation);
        let lock = mail::lock_cancellable(&source, self.cancel)
            .ok_or_else(|| Error::Invalid("integration cancelled".into()))?;
        require(
            !operation.cancel.load(Ordering::SeqCst) && !self.cancel.load(Ordering::SeqCst),
            "integration cancelled",
        )?;
        if self.core.defer_agent_work(self.conversation, self.task)? {
            return Ok(());
        }
        self.run(lock)
    }
}

#[cfg(test)]
mod tests;
