//! The long texts of one save of a review. They go into one content file that
//! is written and synced before the save takes a lock: a synced write for each
//! of thousands of findings would hold up every other request.

use super::*;
use crate::lean::content::{Bundle, Reference, Slice, TextReference};

/// The file that holds the texts of a save; none when it has no long text.
#[derive(Clone, Copy)]
pub(super) struct Written<'a>(Option<&'a Reference>);

impl Written<'_> {
    /// The column value that names `slice` of the file.
    pub fn column(self, slice: Option<Slice>) -> Result<Option<String>> {
        let found = self.0.zip(slice);
        let named = found.map(|(file, slice)| TextReference::slice_of(file, slice));
        Ok(named.as_ref().map(serde_json::to_string).transpose()?)
    }
}

impl Store {
    /// Writes `texts` and then runs `save` under the locks, which commits when
    /// that returns true. The file is removed again when no row names it.
    pub(super) fn save_with_texts(
        &self,
        texts: &Bundle,
        save: impl FnOnce(&Transaction<'_>, Written<'_>) -> Result<bool>,
    ) -> Result<()> {
        // The lease of the file keeps cleanup away until the rows commit.
        let published = texts.text().map(|text| self.publish_durable_text(text));
        let published = published.transpose()?;
        let _content_write = self.content_write.lock().expect("content write mutex");
        let mut db = self.db();
        let written = Written(published.as_ref().map(|published| &published.reference));
        let saved = commit_if(&mut db, |tx| save(tx, written));
        match (published, saved) {
            (Some(published), Ok(false)) => self.discard(published, &mut db),
            (Some(published), Err(error)) => self.discard_after_error(published, &mut db, error),
            (_, saved) => saved.map(drop),
        }
    }
}

fn commit_if(
    db: &mut Connection,
    save: impl FnOnce(&Transaction<'_>) -> Result<bool>,
) -> Result<bool> {
    let tx = db.transaction()?;
    let keep = save(&tx)?;
    if keep {
        tx.commit()?;
    }
    Ok(keep)
}
