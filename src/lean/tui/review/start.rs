//! What a checked scope, a refused start and a started review make of the screen.

use super::{Act, Coverage, Failure, FixTab, Held, Preview, Read, ReviewScreen, ScopeCheck, Tab};
use crate::lean::code_review::CHECK_SCOPE_AGAIN;

const CHECK_HERE: &str = "This new session checks the scope itself; press Enter again to start.";

impl ReviewScreen {
    pub(super) fn checked(&mut self, result: Result<Preview, String>) {
        self.show_result(match result {
            Ok(preview) => ScopeCheck::Checked(Box::new(preview)),
            Err(reason) => ScopeCheck::Refused(Failure::refused(reason)),
        });
    }

    /// The result is below the form; drawing stops at the last row.
    fn show_result(&mut self, result: ScopeCheck) {
        self.check = result;
        self.scroll = usize::MAX;
        self.follow_focus = false;
    }

    pub(super) fn start_refused(&mut self, failure: Failure) -> Act {
        if failure.reason == CHECK_SCOPE_AGAIN {
            return self.begin_check();
        }
        let uncertain = failure.uncertain;
        self.show_result(ScopeCheck::Refused(failure));
        if uncertain { Act::Read } else { Act::None }
    }

    /// The new review replaces whatever the screen showed. One that cannot be
    /// read back leaves the reason instead.
    pub fn started(&mut self, review: Read) {
        // A read may have shown the new review before this reply: what the user
        // chose on it since then stays.
        if self.on_scope_step() {
            self.tab = Tab::Findings;
            self.coverage = Coverage::default();
            self.fix = FixTab::default();
            self.scroll = 0;
        }
        self.held = Held::Unread;
        match review {
            Err(reason) => {
                let unread = format!("The review started but cannot be read: {reason}");
                self.held = Held::StartedUnread(unread);
            }
            read => self.read(read),
        }
        self.answered = self.reads;
        self.unshown = None;
        self.check = ScopeCheck::Unchecked;
        self.renewing = false;
    }

    /// Hides the screen of a session whose review starts in another one and
    /// returns the screen for that one: the same scope, and when Enter was last
    /// pressed, so that a held one still does not start.
    pub fn leave_behind(&mut self) -> ReviewScreen {
        self.visible = false;
        self.check = ScopeCheck::Unchecked;
        self.form.suggest.forget_all();
        ReviewScreen {
            form: self.form.clone(),
            last_enter: self.last_enter,
            ..Default::default()
        }
    }

    /// Takes over a start that may not run in this session, made for it.
    pub fn take_over(&mut self, failure: Failure, review: Read) -> Act {
        self.read(review);
        let uncertain = failure.uncertain;
        let act = self.start_refused(failure);
        if !uncertain {
            self.hint = Some(CHECK_HERE.into());
        }
        act
    }
}
