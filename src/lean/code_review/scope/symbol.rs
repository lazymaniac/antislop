//! Finds the file that declares a name. Functions come from the parser of the
//! size measurement; other names from the words that declare them.

use crate::lean::code_review::place_text;
use crate::lean::code_size::outline;
use crate::{Error, Result, require};

/// Words that stand directly before the name they declare.
const DECLARES: &[&str] = &[
    "struct",
    "enum",
    "trait",
    "type",
    "class",
    "interface",
    "record",
    "object",
    "protocol",
    "union",
    "mod",
    "module",
    "namespace",
    "var",
    "val",
    "define",
    "macro_rules",
    "typedef",
    "actor",
    "message",
    "service",
];

/// These declare a name too, but also qualify a type, as in `&'static Name`,
/// `*const Name` and `const Name &`.
const QUALIFIERS: &[&str] = &["const", "static"];

pub(super) struct Search<'a> {
    name: &'a str,
    functions: Vec<(String, usize)>,
    others: Vec<(String, usize)>,
}

impl<'a> Search<'a> {
    pub(super) fn new(name: &'a str) -> Result<Self> {
        require(!name.trim().is_empty(), "no name is given")?;
        Ok(Self {
            name,
            functions: Vec::new(),
            others: Vec::new(),
        })
    }

    pub(super) fn read(&mut self, path: &str, text: &str) {
        let Some(outline) = outline(path, text) else {
            return;
        };
        for (function, line) in outline.functions {
            let last = function.rsplit([':', '.']).next();
            if function == self.name || last == Some(self.name) {
                self.functions.push((path.to_owned(), line));
            }
        }
        for (at, (indent, code)) in outline.lines.iter().enumerate() {
            let closing = *indent == 0 && closes(code, self.name) && !self.found_in(path);
            if closing || declares(*indent, code, self.name, path) {
                self.others.push((path.to_owned(), at + 1));
            }
        }
    }

    /// A tag such as `struct Name {` already counts for its `} Name;`.
    fn found_in(&self, path: &str) -> bool {
        self.others.last().is_some_and(|(found, _)| found == path)
    }

    /// The file of the one declaration; a function counts before other names.
    pub(super) fn file(self) -> Result<String> {
        let mut found = if self.functions.is_empty() {
            self.others
        } else {
            self.functions
        };
        if found.len() > 1 {
            let matches: String = found
                .iter()
                .map(|(path, line)| format!("\n  {}", place_text(path, Some(line))))
                .collect();
            return Err(Error::Invalid(format!(
                "several declarations match; choose a path:{matches}"
            )));
        }
        let only = found.pop().map(|(path, _)| path);
        only.ok_or_else(|| Error::Invalid("no function or declaration has this name".into()))
    }
}

/// Go has no type qualifiers, so there `const` and `static` always declare.
fn declares(indent: usize, code: &str, name: &str, path: &str) -> bool {
    let go = path.ends_with(".go");
    let words: Vec<&str> = code
        .split(|c: char| !(c.is_alphanumeric() || c == '_' || c == '$'))
        .filter(|word| !word.is_empty() && *word != "mut")
        .collect();
    if matches!(words.first(), Some(&("import" | "use" | "from"))) {
        return false;
    }
    let introduced = words.windows(2).any(|pair| {
        let local = indent == 0 && pair[0] == "let";
        let keyword = local || DECLARES.contains(&pair[0]);
        let qualifier = QUALIFIERS.contains(&pair[0]);
        pair[1] == name && (keyword || qualifier && (go || defines(code, name, path)))
    });
    introduced || (indent == 0 && assigns(code, name))
}

/// Whether `const` or `static` defines `name` here rather than qualifying it
/// as a type: `name: ..` or `name = ..`, not after a lifetime. `*const name`
/// is a raw pointer type in Rust and Zig and a constant pointer elsewhere.
fn defines(code: &str, name: &str, path: &str) -> bool {
    let raw_pointers = path.ends_with(".rs") || path.ends_with(".zig");
    let qualifies = |rest: &str| rest.ends_with('\'') || raw_pointers && rest.ends_with('*');
    code.match_indices(name).any(|(at, _)| {
        let before = code[..at].trim_end();
        let before = before.strip_suffix("mut").map_or(before, str::trim_end);
        let mut qualified = QUALIFIERS
            .iter()
            .filter_map(|word| before.strip_suffix(word));
        let after = code[at + name.len()..].trim_start();
        qualified.any(|rest| !qualifies(rest)) && (typed(after) || valued(after))
    })
}

fn typed(rest: &str) -> bool {
    rest.starts_with(':') && !rest.starts_with("::")
}

fn valued(rest: &str) -> bool {
    rest.starts_with('=') && !rest.starts_with("==")
}

/// The names that close a `typedef struct {..} Name, *Pointer;`.
fn closes(code: &str, name: &str) -> bool {
    let rest = code.trim_end().strip_prefix('}');
    let Some(names) = rest.and_then(|rest| rest.strip_suffix(';')) else {
        return false;
    };
    let pointer_or_space = |c: char| c == '*' || c.is_whitespace();
    names
        .split(',')
        .any(|declared| declared.trim_matches(pointer_or_space) == name)
}

/// `NAME = …`, `NAME := …` or `NAME: type = …`.
fn assigns(code: &str, name: &str) -> bool {
    let Some(rest) = code.strip_prefix(name).map(str::trim_start) else {
        return false;
    };
    (typed(rest) && rest.contains('=')) || valued(rest)
}
