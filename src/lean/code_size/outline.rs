//! What a source file declares, for callers that look a name up.

use super::{files, mask, metrics};

pub(in crate::lean) struct Outline {
    /// Indentation and text of each line, without comments and text literals.
    pub lines: Vec<(usize, String)>,
    /// Name and first line number of every function.
    pub functions: Vec<(String, usize)>,
}

/// `None` when the file is not source code.
pub(in crate::lean) fn outline(path: &str, text: &str) -> Option<Outline> {
    let syntax = files::syntax_of(path, text)?;
    let source = mask::mask(text, &syntax);
    let functions = metrics::measure(&source, &syntax).functions;
    let lines = source.lines.into_iter();
    Some(Outline {
        lines: lines.map(|line| (line.indent, line.text)).collect(),
        functions: functions
            .into_iter()
            .map(|function| (function.name, function.line))
            .collect(),
    })
}
