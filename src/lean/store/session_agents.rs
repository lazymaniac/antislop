//! The optional agents of the goal a session works on: the orchestrator
//! suggests them with the requirements, and the user has the last word.

use super::*;
use crate::lean::tasks::{AgentSet, SuggestedAgent};
use rusqlite::Transaction;

/// Precedes the names of the chosen agents in the answer that confirms a scope.
pub(in crate::lean) const AGENTS_ANSWER: &str = "Agents: ";

impl Store {
    /// The agents that work on the goal: those the user chose, else those the
    /// orchestrator suggested, else the usual ones.
    pub(in crate::lean) fn agents(&self, conversation: &str) -> Result<AgentSet> {
        let stored: Option<(String, Option<String>)> = self
            .db()
            .query_row(
                "SELECT suggested,chosen FROM session_agents WHERE conversation_id=?1",
                [conversation],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()?;
        let Some((suggested, chosen)) = stored else {
            return Ok(AgentSet::default());
        };
        if let Some(chosen) = chosen {
            return Ok(serde_json::from_str(&chosen)?);
        }
        Ok(suggested_set(&serde_json::from_str::<Vec<_>>(&suggested)?))
    }

    pub(in crate::lean) fn choose_agents(
        &self,
        conversation: &str,
        agents: AgentSet,
    ) -> Result<()> {
        self.transaction(|tx| choose_agents(tx, conversation, agents))
    }
}

/// What `suggested` stands for; without a suggestion, the usual agents.
pub(in crate::lean) fn suggested_set(suggested: &[SuggestedAgent]) -> AgentSet {
    if suggested.is_empty() {
        return AgentSet::default();
    }
    suggested.iter().map(|suggested| suggested.agent).collect()
}

pub(super) fn choose_agents(
    tx: &Transaction<'_>,
    conversation: &str,
    agents: AgentSet,
) -> Result<()> {
    let changed = tx.execute(
        "INSERT INTO session_agents(conversation_id,chosen) VALUES(?1,?2)
         ON CONFLICT(conversation_id) DO UPDATE SET chosen=excluded.chosen
         WHERE chosen IS NOT excluded.chosen",
        params![conversation, serde_json::to_string(&agents)?],
    )?;
    if changed == 0 {
        return Ok(());
    }
    let payload = serde_json::json!({ "agents": agents });
    tx.execute(
        "INSERT INTO events(conversation_id,kind,payload,created_ms) VALUES(?1,'agents_chosen',?2,?3)",
        params![conversation, payload.to_string(), now_ms()],
    )?;
    Ok(())
}

/// A choice the user made already stays.
pub(super) fn suggest_agents(
    tx: &Transaction<'_>,
    conversation: &str,
    suggested: &[SuggestedAgent],
) -> Result<()> {
    tx.execute(
        "INSERT INTO session_agents(conversation_id,suggested) VALUES(?1,?2)
         ON CONFLICT(conversation_id) DO UPDATE SET suggested=excluded.suggested",
        params![conversation, serde_json::to_string(suggested)?],
    )?;
    Ok(())
}

pub(super) fn suggested_agents(
    tx: &Transaction<'_>,
    conversation: &str,
) -> Result<Vec<SuggestedAgent>> {
    let suggested: Option<String> = tx
        .query_row(
            "SELECT suggested FROM session_agents WHERE conversation_id=?1",
            [conversation],
            |row| row.get(0),
        )
        .optional()?;
    suggested.map_or(Ok(Vec::new()), |suggested| {
        Ok(serde_json::from_str(&suggested)?)
    })
}

/// The next goal gets agents of its own.
pub(super) fn forget_agents(tx: &Transaction<'_>, conversation: &str) -> Result<()> {
    tx.execute(
        "DELETE FROM session_agents WHERE conversation_id=?1",
        [conversation],
    )?;
    Ok(())
}

/// The agents that an answer to the scope names, if it names any.
pub(super) fn answered_agents(answer: &str) -> Result<Option<AgentSet>> {
    let named = answer
        .lines()
        .find_map(|line| line.strip_prefix(AGENTS_ANSWER));
    named.map(str::parse).transpose()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lean::tasks::OptionalAgent::{Analysis, FinalAudit, StaticChecks, Testing};

    fn suggestion(agent: crate::lean::tasks::OptionalAgent) -> SuggestedAgent {
        SuggestedAgent {
            agent,
            reason: "Small fix".into(),
        }
    }

    #[test]
    fn the_choice_of_the_user_outweighs_every_suggestion() {
        let directory = tempfile::tempdir().unwrap();
        let store = Store::open(&directory.path().join("core.db")).unwrap();
        let conversation = store.create_conversation("project").unwrap().id;
        let suggest = |suggested: &[SuggestedAgent]| {
            store
                .transaction(|tx| suggest_agents(tx, &conversation, suggested))
                .unwrap();
            store.agents(&conversation).unwrap()
        };
        assert_eq!(store.agents(&conversation).unwrap(), AgentSet::default());
        assert_eq!(suggest(&[]), AgentSet::default());
        let suggested = suggest(&[suggestion(StaticChecks), suggestion(Testing)]);
        assert_eq!(suggested, [StaticChecks, Testing].into_iter().collect());

        store.choose_agents(&conversation, AgentSet::NONE).unwrap();
        assert_eq!(suggest(&[suggestion(Analysis)]), AgentSet::NONE);

        let only = AgentSet::NONE.with(FinalAudit);
        store.choose_agents(&conversation, only).unwrap();
        store.choose_agents(&conversation, only).unwrap();
        let events = store.events_since(&conversation, 0, 100).unwrap();
        let mut chosen = events.iter().filter(|event| event.kind == "agents_chosen");
        assert_eq!(
            chosen.next().unwrap().payload["agents"],
            serde_json::json!([])
        );
        assert_eq!(
            chosen.next().unwrap().payload["agents"],
            serde_json::json!(["final_audit"])
        );
        assert!(chosen.next().is_none(), "an unchanged choice is no event");
    }
}
