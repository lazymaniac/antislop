//! History retrieval runs on the existing task-fetch thread, never while drawing.
use super::*;
mod history;
mod session;
pub(super) use history::task_snapshot;
#[cfg(test)]
pub(in crate::lean::tui) use session::tests::{document_text, serve_runs};
pub(super) use session::{load_prompts, result_document, run_snapshot};

pub(super) struct Snapshot {
    pub task: Value,
    pub documents: std::collections::HashMap<String, document::Document>,
}

/// Text too large to include in a turn or round response.
enum ContentSource<'a> {
    Event(u64),
    Round {
        task: &'a str,
        round: u64,
        field: &'static str,
    },
}

impl ContentSource<'_> {
    fn stream(
        &self,
        client: &Client,
        conversation: &str,
        mut sink: impl FnMut(&str) -> Result<()>,
    ) -> Result<()> {
        use crate::lean::daemon::{HistoryRequest, SessionRequest};
        let mut offset = 0;
        loop {
            let (request, stalled) = match *self {
                Self::Event(event) => (
                    Request::Session(SessionRequest::SessionContent {
                        conversation: conversation.into(),
                        event,
                        field: "text".into(),
                        offset,
                    }),
                    "session content cursor did not advance",
                ),
                Self::Round { task, round, field } => (
                    Request::History(HistoryRequest::HistoryContent {
                        conversation: conversation.into(),
                        owner: crate::lean::store::ContentOwner::Round {
                            task: task.into(),
                            round: round as u32,
                            field: field.into(),
                        },
                        offset,
                    }),
                    "history content cursor did not advance",
                ),
            };
            let chunk = client.call(&request)?;
            sink(chunk["text"].as_str().unwrap_or_default())?;
            if chunk["done"] == true {
                return Ok(());
            }
            let next = chunk["next_offset"].as_u64().unwrap_or(0);
            crate::require(next > offset, stalled)?;
            offset = next;
        }
    }

    fn text(self, client: &Client, conversation: &str) -> Result<String> {
        let mut text = String::new();
        self.stream(client, conversation, |chunk| {
            text.push_str(chunk);
            Ok(())
        })?;
        Ok(text)
    }

    fn report(
        self,
        client: &Client,
        conversation: &str,
        sink: &mut dyn FnMut(&str) -> Result<()>,
    ) -> Result<()> {
        let mut formatter = result_text::ReportStream::default();
        self.stream(client, conversation, |chunk| formatter.push(chunk, sink))?;
        match self {
            Self::Event(_) => formatter.finish_with(result_text::agent_result, sink),
            Self::Round { .. } => formatter.finish(sink),
        }
    }
}
