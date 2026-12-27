//! Several long texts in one content file, so that saving many of them costs
//! one synced write. Each is kept as JSON, which holds no NUL.

use super::{Content, Reference};
use crate::{Result, invalid};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use std::fmt::Display;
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

    /// `problem` with the file and the slice it is about.
    fn about(&self, problem: impl Display) -> String {
        match self.slice {
            Some(Slice { from, length }) => self
                .file
                .about(format!("slice of {length} bytes at {from}: {problem}")),
            None => self.file.about(problem),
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
            Some(slice) => self.read_slice(reference, slice)?,
            None => self.read(&reference.file)?,
        };
        serde_json::from_str(&json).map_err(|error| invalid(reference.about(error)))
    }

    /// A plain text: a JSON string in a bundle, but as it is in its own file.
    pub(in crate::lean) fn read_plain(&self, reference: &TextReference) -> Result<String> {
        match reference.slice {
            Some(_) => self.read_value(reference),
            None => self.read(&reference.file),
        }
    }

    fn read_slice(&self, reference: &TextReference, slice: Slice) -> Result<String> {
        let failed = |problem: &dyn Display| invalid(reference.about(problem));
        let end = slice.from.checked_add(slice.length);
        end.filter(|end| *end <= reference.file.bytes)
            .ok_or_else(|| failed(&"out of range"))?;
        let mut file = self.open(&reference.file)?;
        let mut bytes = vec![0; slice.length as usize];
        file.seek(SeekFrom::Start(slice.from))
            .and_then(|_| file.read_exact(&mut bytes))
            .map_err(|error| failed(&error))?;
        String::from_utf8(bytes).map_err(|_| failed(&"not UTF-8"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn a_damaged_text_is_named_by_its_file_and_slice() {
        let directory = tempfile::tempdir().unwrap();
        let content = Content::new(&directory.path().join("core.db"));
        let file = content.write("\"ż\" {").unwrap();
        let read = |from, length| {
            let text = TextReference::slice_of(&file, Slice { from, length });
            let read: Result<String> = content.read_value(&text);
            read.map_err(|error| error.to_string())
        };
        assert_eq!(read(0, 4).unwrap(), "ż");
        let ends = "EOF while parsing a string at line 1 column 3";
        for (from, length, problem) in [
            (4, 3, "out of range"),
            (u64::MAX, 1, "out of range"),
            (2, 2, "not UTF-8"),
            (0, 3, ends),
        ] {
            let slice = format!("slice of {length} bytes at {from}: {problem}");
            assert_eq!(read(from, length).unwrap_err(), file.about(slice));
        }
        let stored = content.path(&file).unwrap();
        fs::write(&stored, "{").unwrap();
        let changed = file.about("it holds 1 bytes instead of 6");
        assert_eq!(read(0, 4).unwrap_err(), changed);
        fs::remove_file(stored).unwrap();
        let gone = file.about("No such file or directory (os error 2)");
        assert_eq!(read(0, 4).unwrap_err(), gone);
    }

    #[test]
    fn a_text_whose_read_fails_is_named() {
        let directory = tempfile::tempdir().unwrap();
        let content = Content::new(&directory.path().join("core.db"));
        let mut file = content.write("text").unwrap();
        let stored = content.path(&file).unwrap();
        // A directory opens and has a size, but cannot be read.
        fs::remove_file(&stored).unwrap();
        fs::create_dir_all(stored.join("entry")).unwrap();
        file.bytes = fs::metadata(stored).unwrap().len();
        let slice = Slice { from: 0, length: 1 };
        let slice = TextReference::slice_of(&file, slice);
        let problem = "Is a directory (os error 21)";

        let whole = content.read(&file).unwrap_err().to_string();
        let part = content.read_value::<String>(&slice).unwrap_err();
        assert_eq!(whole, file.about(problem));
        assert_eq!(part.to_string(), slice.about(problem));
    }
}
