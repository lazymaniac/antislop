//! Where a block of code ends: at its closing brace, or where the
//! indentation returns to that of its header.

use super::mask::Line;

pub(super) enum Body {
    Braces { line: usize, column: usize },
    Indented { from: usize },
    Missing,
}

pub(super) struct Signature {
    pub text: String,
    pub body: Body,
}

const HEADER_CONTINUES: &[&str] = &[
    "{", "where", "throws", ")", "->", ":", "requires", "noexcept", "const", "override", "returns",
];
const BLOCK_CONTINUES: &[&str] = &[
    "begin",
    "is",
    "as",
    "var",
    "const",
    "declare",
    "rescue",
    "ensure",
    "else",
    "exception",
];
const CLOSERS: &[&str] = &["end", "}", ")", "]", "done", "fi", "esac"];

fn starts_with_word(text: &str, words: &[&str]) -> bool {
    let lower = text.to_ascii_lowercase();
    words.iter().any(|word| {
        lower.strip_prefix(word).is_some_and(|rest| {
            !word.ends_with(|c: char| c.is_alphanumeric())
                || !rest.starts_with(|c: char| c.is_alphanumeric() || c == '_')
        })
    })
}

fn next_placed(lines: &[Line], after: usize) -> Option<(usize, &Line)> {
    lines
        .iter()
        .enumerate()
        .skip(after + 1)
        .find(|(_, line)| line.placed())
}

/// Reads a header up to its body. `braces` says whether the language opens
/// bodies with `{`; otherwise deeper indentation is the body.
pub(super) fn signature(lines: &[Line], start: usize, braces: bool) -> Signature {
    let mut text = String::new();
    let mut depth = 0i32;
    for (index, line) in lines.iter().enumerate().skip(start) {
        if let Some(body) = scan(line, index, &mut depth, &mut text) {
            return Signature { text, body };
        }
        text.push(' ');
        if depth <= 0 && line.placed() && !header_continues(lines, start, index, braces) {
            let body = Body::Indented { from: index };
            return Signature { text, body };
        }
    }
    let body = Body::Missing;
    Signature { text, body }
}

fn scan(line: &Line, index: usize, depth: &mut i32, text: &mut String) -> Option<Body> {
    for (column, c) in line.text.char_indices() {
        match c {
            '{' if *depth <= 0 && !empty_type(&line.text[column..]) => {
                return Some(Body::Braces {
                    line: index,
                    column,
                });
            }
            ';' if *depth <= 0 => return Some(Body::Missing),
            '(' | '[' | '{' => *depth += 1,
            ')' | ']' | '}' => *depth -= 1,
            _ => {}
        }
        text.push(c);
    }
    None
}

/// The `{}` of a type such as `interface{}`, followed by the real body.
fn empty_type(rest: &str) -> bool {
    rest.strip_prefix("{}")
        .is_some_and(|rest| rest.contains('{'))
}

fn header_continues(lines: &[Line], start: usize, index: usize, braces: bool) -> bool {
    braces
        && next_placed(lines, index).is_some_and(|(_, next)| {
            next.indent > lines[start].indent || starts_with_word(&next.text, HEADER_CONTINUES)
        })
}

pub(super) fn end(lines: &[Line], start: usize, body: &Body) -> Option<usize> {
    let from = match body {
        Body::Missing => return None,
        Body::Indented { from } => *from,
        Body::Braces { line, column } => matching_brace(lines, *line, *column).unwrap_or(*line),
    };
    // A `{}` on the header line of an indented body is only a value.
    let value = from == start
        && next_placed(lines, from).is_some_and(|(_, next)| next.indent > lines[start].indent);
    let closed = matches!(body, Body::Braces { .. }) && !value;
    Some(indented_end(lines, start, from, closed))
}

fn matching_brace(lines: &[Line], line: usize, column: usize) -> Option<usize> {
    let mut depth = 0i32;
    for (index, current) in lines.iter().enumerate().skip(line) {
        let from = if index == line { column } else { 0 };
        for c in current.text[from..].chars() {
            depth += i32::from(c == '{') - i32::from(c == '}');
            if depth == 0 && c == '}' {
                return Some(index);
            }
        }
    }
    None
}

fn indented_end(lines: &[Line], start: usize, from: usize, closed: bool) -> usize {
    let header = lines[start].indent;
    let mut end = from;
    while let Some((index, next)) = next_placed(lines, end) {
        let deeper = next.indent > header;
        let level = next.indent == header && !closed;
        if deeper || (level && starts_with_word(&next.text, BLOCK_CONTINUES)) {
            end = index;
        } else if level && starts_with_word(&next.text, CLOSERS) {
            return index;
        } else {
            break;
        }
    }
    end
}

/// The line where a bracketed form such as `(define …)` closes.
pub(super) fn form_end(lines: &[Line], start: usize) -> Option<usize> {
    let mut depth = 0i32;
    for (index, line) in lines.iter().enumerate().skip(start) {
        for c in line.text.chars() {
            depth += i32::from("([{".contains(c)) - i32::from(")]}".contains(c));
        }
        if depth <= 0 {
            return Some(index);
        }
    }
    None
}
