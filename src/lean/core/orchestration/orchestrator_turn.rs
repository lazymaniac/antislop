use super::unanswered::PendingOrchestration;
use crate::lean::*;
mod context;
mod prompt;

impl Core {
    pub(in crate::lean) fn orchestrator_turn_request(
        self: &Arc<Self>,
        conversation: &str,
        request: PendingOrchestration,
        cancel: &AtomicBool,
    ) -> Result<()> {
        let context = context::prepare_request(self, conversation, request)?;
        let Some(answer) = context::ask(self, &context, cancel)? else {
            return Ok(());
        };
        context::finish(self, &context, &answer, cancel)
    }

    pub(in crate::lean) fn apply_orchestrator_receipt(
        self: &Arc<Self>,
        conversation: &str,
        upto: u64,
        answer: &str,
        cancel: &AtomicBool,
    ) -> Result<()> {
        let context = context::prepare(self, conversation, upto)?;
        context::finish(self, &context, answer, cancel)
    }
}
