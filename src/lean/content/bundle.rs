//! Several long texts in one content file, so that saving many of them costs
//! one synced write. Each is kept as JSON, which holds no NUL.

use super::{Content, Reference};
use crate::{Error, Result, require};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use std::io::{Read, Seek, SeekFrom};

/// Where a long text is: a slice of a bundle, or a whole content file.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct TextReference {
    #[serde(flatten)]
    file: Reference,
    #[serde(flatten)]
    slice: Option<Slice>,
}

impl TextReference {
    pub(in crate::lean) fn slice_of(file: &Reference, slice: Slice) -> Self {
        Self {
            file: file.clone(),
            slice: Some(slice),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Slice {
    from: u64,
    length: u64,
}

/// The texts collected for one content file.
#[derive(Default)]
pub(in crate::lean) struct Bundle(String);

impl Bundle {
    pub fn add(&mut self, value: &impl Serialize) -> Result<Slice> {
        let from = self.0.len() as u64;
        self.0.push_str(&serde_json::to_string(value)?);
        let length = self.0.len() as u64 - from;
        Ok(Slice { from, length })
    }

    /// The content of the file; `None` when there is nothing to write.
    pub fn text(&self) -> Option<&str> {
        Some(self.0.as_str()).filter(|text| !text.is_empty())
    }
}

impl Content {
    /// A value kept as JSON.
    pub(in crate::lean) fn read_value<T: DeserializeOwned>(
        &self,
        reference: &TextReference,
    ) -> Result<T> {
        let json = match reference.slice {
            Some(slice) => self.read_slice(&reference.file, slice)?,
            None => self.read(&reference.file)?,
        };
        Ok(serde_json::from_str(&json)?)
    }

    /// A plain text: a JSON string in a bundle, but as it is in its own file.
    pub(in crate::lean) fn read_plain(&self, reference: &TextReference) -> Result<String> {
        match reference.slice {
            Some(_) => self.read_value(reference),
            None => self.read(&reference.file),
        }
    }

    fn read_slice(&self, file: &Reference, slice: Slice) -> Result<String> {
        let end = slice.from.checked_add(slice.length);
        require(
            end.is_some_and(|end| end <= file.bytes),
            "content slice is out of range",
        )?;
        let mut opened = self.open(file)?;
        opened.seek(SeekFrom::Start(slice.from))?;
        let mut bytes = vec![0; slice.length as usize];
        opened.read_exact(&mut bytes)?;
        String::from_utf8(bytes).map_err(|_| Error::Invalid("content slice is not UTF-8".into()))
    }
}
