use crate::lean::core::orchestration::RecoveredReply;
use crate::lean::*;
use std::cell::RefCell;
mod context;
mod prompt;

impl Core {
    pub(in crate::lean) fn orchestrator_turn(
        self: &Arc<Self>,
        conversation: &str,
        upto: u64,
        cancel: &AtomicBool,
    ) -> Result<()> {
        let context = RefCell::new(context::prepare(self, conversation, upto, None)?);
        let Some(answer) = context::ask(self, &context, cancel)? else {
            return Ok(());
        };
        context::finish(self, &context.into_inner(), &answer, cancel)?;
        self.store
            .finish_role_continuations(conversation, ORCHESTRATOR)
    }

    pub(in crate::lean) fn recovered_orchestrator_turn<'a>(
        self: &Arc<Self>,
        conversation: &'a str,
        upto: u64,
        turn: &'a str,
    ) -> Result<RecoveredReply<'a>> {
        let context = context::prepare(self, conversation, upto, Some(turn))?;
        let core = self.clone();
        Ok(Box::new(move |answer, cancel| {
            context::finish(&core, &context, answer, cancel)
        }))
    }
}
