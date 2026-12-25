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
        let context = RefCell::new(context::prepare(self, conversation, upto)?);
        let Some(answer) = context::ask(self, &context, cancel)? else {
            return Ok(());
        };
        context::finish(self, &context.into_inner(), &answer, cancel)
    }
}
