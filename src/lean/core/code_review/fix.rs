//! Lets the session of a review plan the fix of the previewed findings.

use super::job::announce_progress;
use crate::lean::code_review::{AGENT_ANSWERING, FIX_OPEN};
use crate::lean::code_review::{FixPreview, FixScope, Freshness, PREVIEW_AGAIN, PreviewedFinding};
use crate::lean::code_review::{confirmed_fix, fix_token};
use crate::lean::core::session_branch::PlanStart;
use crate::lean::store::{CodeReview, FindingDetail, NewFix};
use crate::lean::tasks::AgentSet;
use crate::lean::*;

impl Core {
    /// Starts the fix of the findings the user was shown under `token` in the
    /// session of the review, whose planner drafts a normal plan. The review may
    /// still run. Returns that session.
    pub fn fix_findings(
        self: &Arc<Self>,
        conversation: &str,
        token: &str,
        agents: AgentSet,
    ) -> Result<String> {
        let _operation = self.operation(conversation)?;
        let review = self.stored_code_review(conversation)?;
        let project = PathBuf::from(self.store.conversation(conversation)?.project);
        let start = self.next_plan_start(conversation, &project)?;
        let preview = self.previewed_fix(&review.id, &start, token)?;
        let findings: Vec<&PreviewedFinding> = preview.findings.iter().collect();
        self.start_fix(&review, &start, &findings, agents)?;
        Ok(conversation.to_owned())
    }

    /// Starts the fix of those of `findings` that it can take.
    pub(super) fn start_fix(
        self: &Arc<Self>,
        review: &CodeReview,
        start: &PlanStart,
        findings: &[&PreviewedFinding],
        agents: AgentSet,
    ) -> Result<()> {
        let conversation = review.conversation.as_str();
        let (scope, taken) = self.scope_of_fix(&review.id, findings, &start.branch)?;
        let fix = NewFix {
            review: &review.id,
            conversation,
            agents,
            findings: &taken,
            scope: &scope,
            base: &start.commit,
        };
        let project = PathBuf::from(self.store.conversation(conversation)?.project);
        self.begin_fix(&fix, &project, start)?;
        // The fix has started, so a failure to say so must not refuse it.
        if let Err(error) = announce_progress(self, &review.id) {
            self.show_review_failure(conversation, &error);
        }
        self.wake(conversation);
        Ok(())
    }

    /// The preview of `token`, while the marks and the start of the fix are as
    /// it shows them.
    fn previewed_fix(
        &self,
        review: &str,
        start: &PlanStart,
        token: &str,
    ) -> Result<Arc<FixPreview>> {
        let marked = self.store.fix_candidates(review)?;
        require(!marked.is_empty(), "no finding is marked")?;
        let preview = self.previews.fix_for(review, token)?;
        require(fix_token(&marked, &start.commit) == token, PREVIEW_AGAIN)?;
        require(
            preview.fixes > 0,
            &format!(
                "no marked finding can be fixed: none of them is on `{}`",
                start.branch
            ),
        )?;
        Ok(preview)
    }

    /// The scope of the fix and the ids of the findings it takes.
    fn scope_of_fix<'a>(
        &self,
        review: &str,
        findings: &[&'a PreviewedFinding],
        start: &str,
    ) -> Result<(FixScope, Vec<&'a str>)> {
        let detail = |found: &&PreviewedFinding| -> Result<(FindingDetail, Freshness)> {
            let detail = self.store.code_review_finding(review, &found.id)?;
            Ok((detail, found.freshness))
        };
        let details = findings.iter().map(detail).collect::<Result<Vec<_>>>()?;
        let taken = findings.iter().filter(|found| found.freshness.fixable());
        let taken = taken.map(|found| found.id.as_str()).collect();
        Ok((confirmed_fix(&details, start), taken))
    }

    fn begin_fix(&self, fix: &NewFix<'_>, project: &Path, start: &PlanStart) -> Result<()> {
        let conversation = fix.conversation;
        {
            // A plan that starts publishes itself under this lock.
            let _integration = self.locks.integration();
            let plans = self.activity.lock_plans();
            self.require_free_for_fix(conversation, &plans)?;
            drop(plans);
            self.catch_up_with_main(conversation, project, start)?;
        }
        let before = self.store.latest_plan(conversation)?;
        {
            let plans = self.activity.lock_plans();
            let _lifecycle = self.locks.lifecycle();
            self.require_accepting()?;
            self.require_free_for_fix(conversation, &plans)?;
            self.store.begin_fix(fix)?;
        }
        self.withdraw_proposal(conversation, &before);
        Ok(())
    }

    /// The code review itself may go on next to the fix; nothing else may.
    pub(super) fn require_free_for_fix(
        &self,
        conversation: &str,
        plans: &HashMap<String, Arc<AtomicBool>>,
    ) -> Result<()> {
        require(!self.store.fix_open(conversation)?, FIX_OPEN)?;
        self.require_no_other_work(conversation, plans)?;
        require(
            !self.activity.agent_answering(conversation) && !self.revisions.running(conversation),
            AGENT_ANSWERING,
        )
    }

    /// The fix has begun, so a proposal the user did not accept can no longer
    /// be accepted.
    fn withdraw_proposal(&self, conversation: &str, tasks: &[Task]) {
        let Some(task) = tasks.first() else {
            return;
        };
        let reason = prompts::REPLACED_BY_FIX;
        let withdrawn = self.withdraw_proposed_plan(conversation, &task.plan_id, reason);
        if let Err(error) = withdrawn {
            self.show_review_failure(conversation, &error);
        }
    }
}
