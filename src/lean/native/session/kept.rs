//! Reading the whole scrollback takes milliseconds and an idle CLI is polled
//! all the time, so what was read is kept until the terminal changes.

use super::*;

/// A value read from the terminal, with the stamp of what it was read from.
#[derive(Default)]
pub(in crate::lean::native) struct Kept<T>(Option<(u64, T)>);

impl<T: Clone> Kept<T> {
    /// The held value while the terminal is as it was, else a newly read one.
    pub(super) fn at(&mut self, screen: &Arc<Mutex<State>>, read: impl FnOnce() -> T) -> T {
        // Taken before the read, so that output arriving in between is read
        // again by the next poll.
        let stamp = terminal::Session::rows_stamp(screen);
        self.0.take_if(|(held, _)| *held != stamp);
        self.0.get_or_insert_with(|| (stamp, read())).1.clone()
    }
}

impl Session {
    /// Every row the terminal holds, scrollback included. They are kept only
    /// with a fallback.
    pub(super) fn scrollback_rows(&self) -> String {
        let read = || terminal::scrollback_rows_text(&self.screen);
        if !self.detects_blocks() {
            return read();
        }
        match self.kept_rows.lock() {
            Ok(mut kept) => kept.at(&self.screen, read),
            Err(_) => read(),
        }
    }

    /// [`Self::scrollback_rows`] without the blank ones.
    pub(super) fn scrollback_buffer(&self) -> String {
        terminal::without_blank_rows(&self.scrollback_rows())
    }
}
