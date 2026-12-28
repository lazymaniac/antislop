//! What an agent of the review takes up, noted before each of its turns: its
//! result tool is bound to it, and every open window shows it.

use super::slot::Slot;
use crate::lean::code_review::{AgentWork, Work};
use crate::lean::*;

impl Slot {
    pub(super) fn take_up(&self, role: &str, work: Work, shown: &AgentWork) -> Result<()> {
        let store = &self.core.store;
        store.take_up_review_work(&self.review, role, work)?;
        let mut payload = serde_json::to_value(shown)?;
        payload["role"] = role.into();
        store.append_event(&self.conversation, None, None, "code_review_work", &payload)?;
        Ok(())
    }
}
