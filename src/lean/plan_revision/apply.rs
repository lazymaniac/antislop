use super::*;

impl Store {
    pub(in crate::lean) fn plan_revision(&self, plan: &str) -> Result<i64> {
        self.db()
            .query_row(
                "SELECT revision FROM plan_heads WHERE plan_id=?1",
                [plan],
                |row| row.get(0),
            )
            .optional()?
            .ok_or_else(|| Error::Invalid("plan has no revision head; it was replaced".into()))
    }

    #[cfg(test)]
    pub(in crate::lean) fn apply_plan_revision(
        &self,
        conversation: &str,
        revision: &PlanRevision,
        baseline: &[Task],
        specs: &[TaskContract],
        affected: &std::collections::BTreeSet<String>,
        lease: &RevisionLease<'_>,
    ) -> Result<()> {
        let apply = RevisionApply {
            conversation,
            revision,
            baseline,
            specs,
            affected,
            is_accepted: true,
        };
        self.apply_revision(&apply, DirectRevision::Reviewed(lease))
    }

    pub(in crate::lean) fn apply_revision(
        &self,
        apply: &RevisionApply<'_>,
        change: DirectRevision<'_>,
    ) -> Result<()> {
        let conversation = apply.conversation;
        self.transaction(|tx| match change {
            DirectRevision::Reviewed(lease) => {
                apply.review_lease(tx, Some(lease))?;
                review_dispositions::persist_dispositions(
                    tx,
                    conversation,
                    apply.revision,
                    lease.request,
                )?;
                apply.save_graph(tx)?;
                apply.finish(tx, lease)?;
                self.resolve_revision_comments(tx, conversation, lease.request)
            }
            // The chosen rigor and the graph it generates share a single commit.
            DirectRevision::Rigor(team, reason) => {
                apply.check_rigor_target(tx)?;
                apply.review_lease(tx, None)?;
                apply.save_graph(tx)?;
                Self::save_team_tx(tx, conversation, team, reason, TeamOrigin::User)
            }
        })
    }
}

impl RevisionApply<'_> {
    fn check_rigor_target(&self, tx: &rusqlite::Transaction<'_>) -> Result<()> {
        let Self {
            revision,
            conversation,
            is_accepted,
            ..
        } = *self;
        let accepted: bool = tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM plan_activations WHERE plan_id=?1 AND conversation_id=?2)",
            params![revision.plan, conversation],
            |row| row.get(0),
        )?;
        crate::require(
            accepted == is_accepted,
            "plan acceptance changed during rigor update; retry the selection",
        )?;
        let current: bool = tx.query_row(
            "SELECT (SELECT plan_id FROM tasks WHERE conversation_id=?1 ORDER BY created_ms DESC,rowid DESC LIMIT 1)=?2
             AND (?3 OR NOT EXISTS(SELECT 1 FROM tasks WHERE plan_id=?2 AND status NOT IN ('proposed','superseded')))",
            params![conversation, revision.plan, is_accepted], |row| row.get(0),
        )?;
        crate::require(
            current,
            "plan changed during rigor update; retry the selection",
        )
    }
}

#[path = "apply/tasks.rs"]
mod tasks;
