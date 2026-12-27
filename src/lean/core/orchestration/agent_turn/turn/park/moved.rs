//! What a moved working directory means for a parked turn.

use super::*;

impl ParkedRun<'_> {
    /// `text`, preceded by where the working directory is now if it moved.
    pub(super) fn after_move(&self, text: &str) -> Result<String> {
        let current = &self.state.cwd;
        let turn = &self.state.turn.id;
        Ok(match self.core.store.cwd_moved_from(turn, current)? {
            Some(former) => format!(
                prompts::template!(MOVED_DIRECTORY_TEXT),
                former = former.display(),
                current = current.display(),
                text = text
            ),
            None => text.to_owned(),
        })
    }

    /// The error that ends a parked turn whose CLI refuses its session after
    /// the working directory moved: the turn may take no other session, so
    /// every further start would be refused too. The refused session is
    /// retired, so that a retry starts a new one.
    pub(in super::super) fn refused_after_move(
        &self,
        prepared: &PreparedAgent,
        error: &Error,
    ) -> Result<Option<Error>> {
        let refused = self.events.park_claim.borrow().is_some()
            && prepared.native.failed_before_start()
            && run::is_rejected_session(error, prepared.spec.resume.as_deref());
        if !refused {
            return Ok(None);
        }
        let (turn, current) = (&self.state.turn.id, &self.state.cwd);
        let Some(former) = self.core.store.cwd_moved_from(turn, current)? else {
            return Ok(None);
        };
        let said = agent::persisted_error(&error.to_string());
        self.core.store.retire_session(turn, &said)?;
        Ok(Some(refusal(&former, current, &said)))
    }
}

/// The error of a moved turn whose session was refused. It fits what is kept
/// of a turn's error: the CLI's text loses its start, as the refusal ends it.
fn refusal(former: &Path, current: &Path, said: &str) -> Error {
    let lead = format!(
        "the parked turn cannot resume: its working directory {} is now {}, and the agent CLI \
         refused to continue its session from there. The work in the directory is kept, and \
         retrying starts a new session. The CLI said: ",
        former.display(),
        current.display()
    );
    // Sixteen characters are enough for the mark `clip_tail` adds.
    let room = agent::OUTPUT.saturating_sub(lead.chars().count() + 16);
    Error::Invalid(format!("{lead}{}", agent::clip_tail(said, room)))
}
