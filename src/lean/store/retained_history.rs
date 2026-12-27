use super::*;
use crate::lean::ANSWER_AUTHORS;
use crate::lean::content::Content;
use crate::lean::tasks::bound;

pub(in crate::lean) const RETAINED_HISTORY_BYTES: usize = 64 * 1024;
const MESSAGE_BYTES: usize = 2000;
const NOTE_BYTES: usize = 128;
const SEPARATOR: &str = "\n\n";

/// An answer is recorded after its message, so `?2` does not bound it.
const EARLIER: &str = "FROM messages WHERE conversation_id=?1
    AND (seq<=?2 OR author IN (?3,?4,?5,?6))
    AND seq NOT IN (SELECT message FROM message_classifications)";

type Stored = (u64, String, String);

#[derive(Debug, Default)]
pub(in crate::lean) struct RetainedHistory {
    pub messages: Vec<Message>,
    pub left_out: usize,
}

impl RetainedHistory {
    pub(in crate::lean) fn render(&self) -> String {
        let note = (self.left_out > 0)
            .then(|| format!("Older messages left out of this history: {}", self.left_out));
        let entries = self.messages.iter().map(|message| {
            let text = bound(&message.text, MESSAGE_BYTES);
            format!("{}{text}", heading(message.seq, &message.author))
        });
        note.into_iter()
            .chain(entries)
            .collect::<Vec<_>>()
            .join(SEPARATOR)
    }
}

impl Store {
    /// The messages up to `upto`, the last answered one, and every answer.
    pub(in crate::lean) fn retained_history(
        &self,
        conversation: &str,
        upto: u64,
    ) -> Result<RetainedHistory> {
        let (newest, total) = self.newest_fitting(conversation, upto)?;
        let left_out = total - newest.len();
        let messages = newest.into_iter().rev().map(|(seq, author, text)| {
            let text = self.content.decode(&text)?;
            Ok(Message { seq, author, text })
        });
        Ok(RetainedHistory {
            messages: messages.collect::<Result<_>>()?,
            left_out,
        })
    }

    fn newest_fitting(&self, conversation: &str, upto: u64) -> Result<(Vec<Stored>, usize)> {
        let db = self.db();
        let [a, b, c, d] = ANSWER_AUTHORS;
        let bounds = params![conversation, upto as i64, a, b, c, d];
        let count = format!("SELECT COUNT(*) {EARLIER}");
        let total: i64 = db.query_row(&count, bounds, |row| row.get(0))?;
        let newest = format!("SELECT seq,author,text {EARLIER} ORDER BY seq DESC");
        let mut statement = db.prepare(&newest)?;
        let mut rows = statement.query(bounds)?;
        let mut used = 0;
        let mut fitting = Vec::new();
        while let Some(row) = rows.next()? {
            let seq = row.get::<_, i64>(0)? as u64;
            let message: Stored = (seq, row.get(1)?, row.get(2)?);
            let size = rendered_at_most(&message);
            if used + size > RETAINED_HISTORY_BYTES + SEPARATOR.len() {
                break;
            }
            used += size;
            fitting.push(message);
        }
        let total = total as usize;
        if fitting.len() < total {
            make_room_for_note(&mut fitting, used);
        }
        Ok((fitting, total))
    }
}

fn make_room_for_note(newest_first: &mut Vec<Stored>, mut used: usize) {
    while used > RETAINED_HISTORY_BYTES - NOTE_BYTES {
        let Some(oldest) = newest_first.pop() else {
            break;
        };
        used -= rendered_at_most(&oldest);
    }
}

fn heading(seq: u64, author: &str) -> String {
    format!("[#{seq} {author}]\n")
}

fn rendered_at_most((seq, author, text): &Stored) -> usize {
    let bytes = Content::reference(text).map_or(text.len(), |reference| reference.bytes as usize);
    heading(*seq, author).len() + bytes.min(MESSAGE_BYTES) + SEPARATOR.len()
}
