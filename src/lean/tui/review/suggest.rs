//! The menu below a text field of the form: what the daemon offers for the
//! field, narrowed by what is typed there.

use crate::lean::code_review::{Offered, Suggestion, Suggestions};

/// Rows that Page Up and Page Down move by.
const PAGE: usize = 8;
/// Letters scattered over an entry find it only from this many on.
const SCATTERED: usize = 3;

/// How far a list of the daemon is.
#[derive(Debug, Clone, Default, PartialEq)]
pub enum Listed {
    #[default]
    Unread,
    Reading,
    Ready(Suggestions),
    /// Why it cannot be read. Typing by hand still works.
    Failed(String),
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Suggest {
    lists: [Listed; 4],
    /// Shown below the focused field.
    pub open: bool,
    /// The entries that match what is typed, the best first.
    matches: Vec<usize>,
    pub cursor: usize,
}

impl Suggest {
    pub fn listed(&self, offered: Offered) -> &Listed {
        &self.lists[offered as usize]
    }

    fn entries(&self, offered: Offered) -> &[Suggestion] {
        match self.listed(offered) {
            Listed::Ready(found) => &found.entries,
            _ => &[],
        }
    }

    /// Whether this list has to be asked for; it then counts as asked.
    pub fn ask(&mut self, offered: Offered) -> bool {
        let list = &mut self.lists[offered as usize];
        let unread = *list == Listed::Unread;
        if unread {
            *list = Listed::Reading;
        }
        unread
    }

    pub fn answer(&mut self, offered: Offered, result: Result<Suggestions, String>) {
        self.lists[offered as usize] = match result {
            Ok(found) => Listed::Ready(found),
            Err(reason) => Listed::Failed(reason),
        };
    }

    /// Reads one list again, for a request that was not sent.
    pub fn forget(&mut self, offered: Offered) {
        self.lists[offered as usize] = Listed::Unread;
    }

    /// Reads every list again: the project may have changed since.
    pub fn forget_all(&mut self) {
        self.lists = Default::default();
        self.matches.clear();
        self.cursor = 0;
    }

    /// Asks again for what could not be read.
    pub fn retry(&mut self) {
        for list in &mut self.lists {
            if matches!(list, Listed::Failed(_)) {
                *list = Listed::Unread;
            }
        }
    }

    /// Keeps the entries that hold every typed word.
    pub fn narrow(&mut self, offered: Offered, typed: &str) {
        let typed = typed.to_lowercase();
        let words: Vec<&str> = typed.split_whitespace().collect();
        let entries = self.entries(offered).iter().enumerate();
        let ranked = entries.filter_map(|(at, entry)| Some((rank(entry, &words)?, at)));
        let mut ranked: Vec<(u8, usize)> = ranked.collect();
        ranked.sort_unstable();
        self.matches = ranked.into_iter().map(|(_, at)| at).collect();
        self.cursor = 0;
    }

    pub fn len(&self) -> usize {
        self.matches.len()
    }

    /// The shown entry at `row`.
    pub fn entry(&self, offered: Offered, row: usize) -> Option<&Suggestion> {
        self.entries(offered).get(*self.matches.get(row)?)
    }

    /// Whether the best match is what the field already holds.
    pub fn is_exact(&self, offered: Offered, typed: &str) -> bool {
        let best = self.entry(offered, 0);
        best.is_some_and(|best| without_slash(&best.value) == without_slash(typed))
    }

    /// False at the end of the menu.
    pub fn step(&mut self, down: bool) -> bool {
        let next = match down {
            true => self.cursor + 1,
            false => self.cursor.wrapping_sub(1),
        };
        let within = next < self.len();
        if within {
            self.cursor = next;
        }
        within
    }

    pub fn page(&mut self, down: bool) {
        self.cursor = match down {
            true => (self.cursor + PAGE).min(self.len().saturating_sub(1)),
            false => self.cursor.saturating_sub(PAGE),
        };
    }
}

fn without_slash(path: &str) -> &str {
    path.strip_suffix('/').unwrap_or(path)
}

/// How well an entry matches all words, 0 the best; `None` when one is absent.
fn rank(entry: &Suggestion, words: &[&str]) -> Option<u8> {
    let value = entry.value.to_lowercase();
    let note = entry.note.to_lowercase();
    let mut ranks = words.iter().map(|word| rank_word(&value, &note, word));
    ranks.try_fold(0, |worst, rank| Some(worst.max(rank?)))
}

fn rank_word(value: &str, note: &str, word: &str) -> Option<u8> {
    let whole = without_slash(value);
    let parts = || whole.split(['/', ':', '.', '_', '-']);
    let last = whole.rsplit(['/', ':']).next();
    if whole == without_slash(word) {
        Some(0)
    } else if last == Some(word) {
        Some(1)
    } else if value.starts_with(word) {
        Some(2)
    } else if parts().any(|part| part.starts_with(word)) || last?.starts_with(word) {
        Some(3)
    } else if value.contains(word) {
        Some(4)
    } else if note.contains(word) {
        Some(5)
    } else {
        let scattered = word.chars().count() >= SCATTERED && holds_scattered(value, word);
        scattered.then_some(6)
    }
}

/// Whether the letters of `word` stand in `value` in this order.
fn holds_scattered(value: &str, word: &str) -> bool {
    let mut rest = value.chars();
    word.chars().all(|wanted| rest.any(|found| found == wanted))
}
