//! Recognizes the first line of a function in any of the known shapes.

use super::extent::{self, Body};
use super::mask::Line;
use super::parameters;

pub(super) struct Header {
    pub name: String,
    pub parameters: usize,
    pub end: usize,
}

const INTRODUCERS: &[&str] = &[
    "fn",
    "func",
    "fun",
    "function",
    "def",
    "defp",
    "defmacro",
    "sub",
    "proc",
    "procedure",
    "subroutine",
    "macro",
    "constructor",
    "destructor",
];
const NOT_FUNCTIONS: &[&str] = &[
    "if",
    "else",
    "elif",
    "for",
    "foreach",
    "while",
    "until",
    "switch",
    "catch",
    "match",
    "when",
    "with",
    "using",
    "lock",
    "synchronized",
    "return",
    "do",
    "try",
    "loop",
    "guard",
    "new",
    "class",
    "record",
    "interface",
    "enum",
    "object",
    "namespace",
    "type",
    "typedef",
    "var",
    "case",
    "select",
    "end",
    "throw",
    "await",
    "yield",
    "go",
    "defer",
    "assert",
    "sizeof",
];

pub(super) fn is_name(c: char) -> bool {
    c.is_alphanumeric() || "_$?!".contains(c)
}

fn is_path(c: char) -> bool {
    is_name(c) || ".:~-".contains(c)
}

fn words(text: &str) -> impl Iterator<Item = &str> {
    text.split(|c: char| !is_name(c))
        .filter(|word| !word.is_empty())
}

pub(super) fn excluded(text: &str) -> bool {
    words(text).any(|word| NOT_FUNCTIONS.contains(&word.to_ascii_lowercase().as_str()))
}

/// Byte offsets around the first whole `word` that introduces a function.
fn introducer(line: &str) -> Option<(usize, usize)> {
    let mut at = 0;
    for part in line.split_inclusive(|c: char| !is_name(c)) {
        let word = part.trim_end_matches(|c: char| !is_name(c));
        if INTRODUCERS.contains(&word.to_ascii_lowercase().as_str()) {
            return Some((at, at + word.len()));
        }
        at += part.len();
    }
    None
}

pub(super) fn introduced(lines: &[Line], start: usize, braces: bool) -> Option<Header> {
    let line = &lines[start].text;
    let (at, after) = introducer(line)?;
    let before = line.get(annotations_end(line)..at)?.trim_end();
    if let Some(name) = assigned_name(before) {
        let whole = line[at..].starts_with("function");
        let body = extent::signature(lines, start, braces).body;
        let opens = whole || matches!(body, Body::Braces { .. });
        return opens.then(|| build(lines, start, braces, (name, after)))?;
    }
    let plain = before.replace("(crate)", "").replace("(super)", "");
    if plain.contains(['=', '.', ',', '(', ':', '$', '-']) || excluded(&plain) {
        return None;
    }
    let (name, end) = name_after(line, after)?;
    build(lines, start, braces, (name, end))
}

fn name_after(line: &str, from: usize) -> Option<(String, usize)> {
    let rest = line[from..].trim_start_matches([' ', '\t', '*']);
    let receiver = rest.starts_with('(');
    let rest = if receiver {
        &rest[parameters::group_end(rest)?..]
    } else {
        rest
    };
    let rest = rest.trim_start_matches([' ', '`']);
    let length = rest.find(|c: char| !is_path(c)).unwrap_or(rest.len());
    let name = rest[..length].trim_end_matches([':', '-']);
    let called = rest[length..].starts_with(['(', '[', '<']);
    let valid = name.chars().any(is_name) && name != "interface" && (called || !receiver);
    valid.then(|| (name.to_owned(), line.len() - rest.len() + name.len()))
}

/// Skips `@Name(…)` and `#[…]` standing before a header on its line.
fn annotations_end(line: &str) -> usize {
    let mut at = 0;
    while line[at..].starts_with(['@', '#']) {
        let rest = &line[at..];
        let name = rest[1..]
            .find(|c: char| !is_path(c))
            .map_or(rest.len(), |end| end + 1);
        let group = rest[name..].starts_with(['(', '[']);
        let group = group
            .then(|| parameters::group_end(&rest[name..]))
            .flatten();
        let after = &rest[name + group.unwrap_or(0)..];
        at = line.len() - after.trim_start().len();
    }
    at
}

/// The name in `name = function`, `name: function` or `name <- function`.
fn assigned_name(before: &str) -> Option<String> {
    let before = before.strip_suffix("async").unwrap_or(before).trim_end();
    let target = before
        .strip_suffix("<-")
        .or_else(|| before.strip_suffix('='))
        .or_else(|| before.strip_suffix(':'))?;
    let target = target.split(": ").next()?.trim_end();
    let start = target.rfind(|c: char| !is_path(c)).map_or(0, |at| at + 1);
    let name = target.get(start..)?.to_owned();
    name.chars().any(is_name).then_some(name)
}

fn build(
    lines: &[Line],
    start: usize,
    braces: bool,
    (name, after): (String, usize),
) -> Option<Header> {
    let signature = extent::signature(lines, start, braces);
    let end = extent::end(lines, start, &signature.body)?;
    Some(Header {
        name,
        parameters: parameters::count(signature.text.get(after..).unwrap_or_default()),
        end,
    })
}

/// `name = (args) => …` and `name = arg => …`.
pub(super) fn arrow(lines: &[Line], start: usize) -> Option<Header> {
    let line = &lines[start].text;
    let at = line.find(['=', ':'])?;
    let rest = line[at + 1..].trim_start();
    let rest = rest.strip_prefix("async").unwrap_or(rest).trim_start();
    let name = assigned_name(&line[..=at])?;
    let signature = extent::signature(lines, start, true);
    let tail = signature.text.get(line.len() - rest.len()..)?;
    let argument = if tail.starts_with('(') {
        parameters::group_end(tail)?
    } else {
        tail.find(|c: char| !is_name(c))?
    };
    let head = tail[argument..].split("=>").next()?;
    let arrow = tail[argument..].contains("=>") && !head.contains(['(', '=', ',']);
    (argument > 0 && arrow).then_some(())?;
    Some(Header {
        name,
        parameters: parameters::count(tail).max(usize::from(!tail.starts_with('('))),
        end: extent::end(lines, start, &signature.body)?,
    })
}

/// `type name(args) modifiers {`.
///
/// Inside another function (`local`) this is mostly a macro that takes a
/// block, unless its argument list is empty.
pub(super) fn called(lines: &[Line], start: usize, local: bool) -> Option<Header> {
    let line = &lines[start].text;
    let annotated = line.starts_with('@');
    let skipped = if annotated { annotations_end(line) } else { 0 };
    let open = skipped + line[skipped..].find('(')?;
    let before = line[skipped..open].trim_end();
    let at = before
        .rfind(|c: char| !is_path(c) && c != '#')
        .map_or(0, |at| at + 1);
    let name = before.get(at..)?;
    let lead = &before[..at];
    if !name.starts_with(|c: char| is_name(c) || "~#".contains(c))
        || (local && !line[open..].starts_with("()"))
        || lead.contains(['=', '(', ')', '.', '@', '#', '"', '+', '|', '!', '?', '}'])
        || excluded(before)
    {
        return None;
    }
    let signature = extent::signature(lines, start, true);
    let group = signature.text.get(open..)?;
    if !matches!(signature.body, Body::Braces { .. }) || !opens_body(group)? {
        return None;
    }
    Some(Header {
        name: name.to_owned(),
        parameters: parameters::count(group),
        end: extent::end(lines, start, &signature.body)?,
    })
}

/// Whether what follows the arguments may stand between a header and its body.
fn opens_body(group: &str) -> Option<bool> {
    let after = group.get(parameters::group_end(group)?..)?.trim();
    Some(!after.contains('=') && !after.starts_with(['.', ',', ')', '?', '&', '|']))
}
