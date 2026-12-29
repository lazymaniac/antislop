//! What the measurement needs to know about a language: how it writes
//! comments and text, and the shape of its functions. An unknown language is
//! guessed from the file itself, so every language is measured.

use super::languages::PLAIN;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Shape {
    /// A word such as `fn`, `def` or `sub` introduces a function.
    Words,
    /// `name(...) {`, with or without an introducing word.
    Calls,
    /// `(define (name ...) ...)`.
    Forms,
    /// `name args = ...` or `name(args) -> ...`.
    Clauses,
    Unknown,
}

#[derive(Clone, Copy, Debug)]
pub(super) struct Syntax {
    pub shape: Shape,
    /// Bodies stand in `{ }`; otherwise deeper indentation is the body.
    pub braces: bool,
    pub line_comments: &'static [&'static str],
    pub block_comments: &'static [(&'static str, &'static str)],
    pub nested_comments: bool,
    pub double_quotes: bool,
    pub single_quotes: bool,
    pub triple_quotes: bool,
    pub backticks: bool,
    pub escapes: bool,
    pub raw_text: bool,
    pub long_brackets: bool,
    pub heredocs: bool,
    pub patterns: bool,
    /// Text of a page may stand in the code, as in JSX.
    pub markup: bool,
}

/// Reads the comment marker of an unknown language off its own lines.
pub(super) fn guess(text: &str) -> Syntax {
    let count = |marker: &str| {
        text.lines()
            .filter(|line| line.trim_start().starts_with(marker))
            .count()
    };
    let candidates: [&'static [&'static str]; 6] =
        [&["//"], &["#"], &["--"], &[";"], &["%"], &["!"]];
    let marker = candidates
        .into_iter()
        .max_by_key(|marker| count(marker[0]))
        .filter(|marker| count(marker[0]) > 0)
        .unwrap_or(&[]);
    Syntax {
        shape: Shape::Unknown,
        braces: text.lines().any(|line| line.trim_end().ends_with('{')),
        line_comments: marker,
        block_comments: if marker == ["//"] || count("/*") > 0 {
            &[("/*", "*/")]
        } else {
            &[]
        },
        ..PLAIN
    }
}
