//! Finds the file that declares a name. Functions come from the parser of the
//! size measurement; other names from the words that declare them.

use crate::lean::code_review::place_text;
use crate::lean::code_size::outline;
use crate::{Error, Result, require};
use std::collections::BTreeMap;

/// They declare variables, which are listed only outside of functions.
const VARIABLES: &[&str] = &["let", "var", "val"];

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

    /// The name may stand behind the path of its file, as in `src/a.rs:name`.
    pub(super) fn read(&mut self, path: &str, text: &str) {
        let Some(outline) = outline(path, text) else {
            return;
        };
        let here = self.name.strip_prefix(path);
        let name = here
            .and_then(|rest| rest.strip_prefix(':'))
            .unwrap_or(self.name);
        for (function, line) in outline.functions {
            if function == name || last_part(&function) == name {
                self.functions.push((path.to_owned(), line));
            }
        }
        for (at, (indent, code)) in outline.lines.iter().enumerate() {
            let closing = *indent == 0 && closes(code, name) && !self.found_in(path);
            if closing || declares(*indent, code, name, path) {
                self.others.push((path.to_owned(), at + 1));
            }
        }
    }

    /// A tag such as `struct Name {` already counts for its `} Name;`.
    fn found_in(&self, path: &str) -> bool {
        self.others.last().is_some_and(|(found, _)| found == path)
    }

    /// The file of the declaration; a function counts before other names.
    pub(super) fn file(self) -> Result<String> {
        let mut found = if self.functions.is_empty() {
            self.others
        } else {
            self.functions
        };
        let first = found.first().map(|(path, _)| path);
        if found.iter().any(|(path, _)| Some(path) != first) {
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

/// The names of one file and their lines.
pub(super) struct Declared {
    functions: Vec<(String, usize)>,
    others: Vec<(String, usize)>,
}

/// `None` when the file is not source code.
pub(super) fn declared(path: &str, text: &str) -> Option<Declared> {
    let outline = outline(path, text)?;
    let mut others = Vec::new();
    for (at, (indent, code)) in outline.lines.iter().enumerate() {
        let names = candidates(*indent, code).into_iter();
        let names = names.filter(|name| declares(*indent, code, name, path));
        let closing = closed_names(code).filter(|_| *indent == 0);
        let names = names.chain(closing.into_iter().flatten());
        others.extend(names.map(|name| (name.to_owned(), at + 1)));
    }
    Some(Declared {
        functions: outline.functions,
        others,
    })
}

/// The words that may be a name declared on this line.
fn candidates(indent: usize, code: &str) -> Vec<&str> {
    let words = words(code);
    let introduces = |word: &str| match indent {
        0 => DECLARES.contains(&word) || QUALIFIERS.contains(&word) || VARIABLES.contains(&word),
        _ => DECLARES.contains(&word) && !VARIABLES.contains(&word),
    };
    let named = words.windows(2).filter(|pair| introduces(pair[0]));
    let mut names: Vec<&str> = named.map(|pair| pair[1]).collect();
    names.extend(
        words
            .first()
            .filter(|word| indent == 0 && code.starts_with(**word)),
    );
    names.retain(|name| !name.starts_with(|first: char| first.is_numeric()));
    names.dedup();
    names
}

/// The files that declare each name.
#[derive(Default)]
pub(super) struct Names<'a> {
    functions: Places<'a>,
    /// Functions by the last part of their name, which finds them too.
    methods: Places<'a>,
    others: Places<'a>,
}

/// The first line of each name in each file.
type Places<'a> = BTreeMap<String, BTreeMap<&'a str, usize>>;

impl<'a> Names<'a> {
    pub(super) fn add(&mut self, path: &'a str, declared: Declared) {
        let note = |places: &mut Places<'a>, name: &str, line: usize| {
            let files = places.entry(name.to_owned()).or_default();
            files.entry(path).or_insert(line);
        };
        for (name, line) in declared.functions {
            note(&mut self.methods, last_part(&name), line);
            note(&mut self.functions, &name, line);
        }
        for (name, line) in declared.others {
            note(&mut self.others, &name, line);
        }
    }

    /// What to search for and where it is, the names that need no path first. A
    /// function counts before another name that it shares, as in
    /// [`Search::file`].
    pub(super) fn entries(self) -> Vec<(String, String)> {
        let Self {
            functions,
            methods,
            mut others,
        } = self;
        others.retain(|name, _| !methods.contains_key(name));
        let mut entries = Vec::new();
        for (name, files) in functions.iter().chain(&others) {
            let found = methods.get(name).map_or(files.len(), BTreeMap::len);
            for (path, line) in files {
                let entry = match found {
                    1 => (name.clone(), place_text(path, Some(*line))),
                    _ => (format!("{path}:{name}"), format!("line {line}")),
                };
                entries.push((found > 1, entry));
            }
        }
        entries.sort();
        entries.into_iter().map(|(_, entry)| entry).collect()
    }
}

/// `Type::name` and `Type.name` are found by `name` too.
fn last_part(function: &str) -> &str {
    let last = function.rsplit([':', '.']).next();
    last.unwrap_or(function)
}

fn words(code: &str) -> Vec<&str> {
    code.split(|c: char| !(c.is_alphanumeric() || c == '_' || c == '$'))
        .filter(|word| !word.is_empty() && *word != "mut")
        .collect()
}

/// Go has no type qualifiers, so there `const` and `static` always declare.
fn declares(indent: usize, code: &str, name: &str, path: &str) -> bool {
    let go = path.ends_with(".go");
    let words = words(code);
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

fn closes(code: &str, name: &str) -> bool {
    closed_names(code).is_some_and(|mut names| names.any(|declared| declared == name))
}

/// The names that close a `typedef struct {..} Name, *Pointer;`.
fn closed_names(code: &str) -> Option<impl Iterator<Item = &str>> {
    let rest = code.trim_end().strip_prefix('}')?;
    let names = rest.strip_suffix(';')?.split(',');
    let pointer_or_space = |c: char| c == '*' || c.is_whitespace();
    let names = names.map(move |name| name.trim_matches(pointer_or_space));
    Some(names.filter(|name| !name.is_empty()))
}

/// `NAME = …`, `NAME := …` or `NAME: type = …`.
fn assigns(code: &str, name: &str) -> bool {
    let Some(rest) = code.strip_prefix(name).map(str::trim_start) else {
        return false;
    };
    (typed(rest) && rest.contains('=')) || valued(rest)
}
