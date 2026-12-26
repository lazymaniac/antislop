//! Turns the previewed findings into a session of their own that plans their fix.

use super::job::announce_progress;
use crate::lean::code_review::{FixPreview, FixScope, Freshness, PREVIEW_AGAIN};
use crate::lean::code_review::{confirmed_fix, fix_token};
use crate::lean::store::{FindingDetail, NewFix};
use crate::lean::tasks::Team;
use crate::lean::*;

impl Core {
    /// Starts the fix of the findings the user was shown under `token` in a new
    /// session, whose planner drafts a normal plan, and returns that session.
    pub fn fix_findings(
        self: &Arc<Self>,
        conversation: &str,
        token: &str,
        team: Team,
    ) -> Result<String> {
        let refusal = format!("a fix changes code; `{}` rigor does not", team.name());
        require(team.allows_fix(), &refusal)?;
        let _operation = self.operation(conversation)?;
        let review = self.stored_code_review(conversation)?;
        let project = self.store.conversation(conversation)?.project;
        let (preview, main) = self.previewed_fix(&review.id, Path::new(&project), token)?;
        let (scope, taken) = self.scope_of_fix(&review.id, &preview)?;
        let findings: Vec<&str> = taken.iter().map(String::as_str).collect();
        let session = self.create_fix_session(&NewFix {
            review: &review.id,
            project: &project,
            team,
            findings: &findings,
            scope: &scope,
            base: &main,
        })?;
        // The fix has started, so a failure to say so must not refuse it.
        if let Err(error) = announce_progress(self, &review.id) {
            self.notice(conversation, &format!("code review: {error}"));
        }
        self.wake(&session);
        Ok(session)
    }

    /// The preview of `token` and the commit of `main`, while the marks and
    /// `main` are as it shows them.
    fn previewed_fix(
        &self,
        review: &str,
        project: &Path,
        token: &str,
    ) -> Result<(Arc<FixPreview>, String)> {
        let marked = self.store.fix_candidates(review)?;
        require(!marked.is_empty(), "no finding is marked")?;
        let preview = self.previews.fix_for(review, token)?;
        let main = Self::validate_session_project(project)?;
        require(fix_token(&marked, &main) == token, PREVIEW_AGAIN)?;
        require(
            preview.fixes > 0,
            "no marked finding can be fixed: none of them is on `main`",
        )?;
        Ok((preview, main))
    }

    /// The scope of the fix and the ids of the findings it takes.
    fn scope_of_fix(&self, review: &str, preview: &FixPreview) -> Result<(FixScope, Vec<String>)> {
        let detail = |id: &str, at: Freshness| -> Result<(FindingDetail, Freshness)> {
            Ok((self.store.code_review_finding(review, id)?, at))
        };
        let findings = preview.findings.iter();
        let details = findings.map(|found| detail(&found.id, found.freshness));
        let details = details.collect::<Result<Vec<_>>>()?;
        let taken = preview.findings.iter();
        let taken = taken.filter(|found| found.freshness.fixable());
        let taken = taken.map(|found| found.id.clone()).collect();
        Ok((confirmed_fix(&details), taken))
    }

    fn create_fix_session(&self, fix: &NewFix<'_>) -> Result<String> {
        let _lifecycle = self
            .locks
            .session_lifecycle
            .lock()
            .expect("session lifecycle mutex");
        self.require_accepting()?;
        self.store.begin_fix_session(fix)
    }
}
