//! How deep decisions and loops nest, read from the indentation.

use super::mask::Line;

const ALWAYS: &[&str] = &[
    "if", "unless", "elif", "elsif", "elseif", "for", "foreach", "while", "until", "switch",
    "repeat", "cond",
];
/// Words that also name ordinary things; they count only when they open a block.
const OPENING: &[&str] = &["match", "case", "loop", "try", "select", "when", "do"];
/// Words that go on with the decision before them.
const BRANCHES: &[&str] = &["else", "catch", "except", "rescue", "finally", "ensure"];

pub(super) fn depth(block: &[Line]) -> usize {
    let placed: Vec<&Line> = block.iter().filter(|line| line.placed()).collect();
    let mut open: Vec<usize> = Vec::new();
    let mut deepest = 0;
    // The decision that ended last, for a branch that goes on with it.
    let mut ended = None;
    for (index, line) in placed.iter().enumerate().skip(1) {
        let before = close(&mut open, line).or(ended.take());
        if line.text.trim() == "}" {
            ended = before;
            continue;
        }
        let branches = before == Some(line.indent) && branches(&line.text);
        let next = placed.get(index + 1);
        let nests = next.is_some_and(|next| {
            starts_decision(line, next) || (branches && opens_block(line, next))
        });
        if nests {
            open.push(line.indent);
            deepest = deepest.max(open.len());
        }
    }
    deepest
}

/// Ends the decisions that `line` does not stand in and returns the outermost
/// of them. A line that starts with `{` or `)` still belongs to a header.
fn close(open: &mut Vec<usize>, line: &Line) -> Option<usize> {
    let header = line.text.starts_with(['{', ')']);
    let mut ended = None;
    while open
        .last()
        .is_some_and(|indent| *indent > line.indent || (*indent == line.indent && !header))
    {
        ended = open.pop();
    }
    ended
}

/// Whether `line` holds a decision whose block begins with `next`.
pub(super) fn starts_decision(line: &Line, next: &Line) -> bool {
    opens_block(line, next) && decides(&line.text, opens_below(line, next))
}

fn opens_block(line: &Line, next: &Line) -> bool {
    next.indent > line.indent || opens_below(line, next)
}

/// Whether the block of `line` opens with a brace on a line of its own.
fn opens_below(line: &Line, next: &Line) -> bool {
    next.indent == line.indent && next.text.starts_with('{') && !line.text.trim_end().ends_with(';')
}

fn branches(text: &str) -> bool {
    let rest = text.trim_start_matches(['}', ' ']);
    let word = rest.split(|c: char| !c.is_alphanumeric()).next();
    word.is_some_and(|word| BRANCHES.contains(&word))
}

/// Whether `text` holds a decision; `brace` says that its block opens below.
fn decides(text: &str, brace: bool) -> bool {
    let end = text.trim_end();
    let opens = end.ends_with(['{', ':']) || end.ends_with(" with") || end.ends_with(" of");
    let opens = brace || opens && !end.ends_with("=> {") && !end.ends_with("-> {");
    keywords(text).any(|(word, _)| {
        let label = word == "case" && end.ends_with(':');
        ALWAYS.contains(&word.as_str()) || (opens && !label && OPENING.contains(&word.as_str()))
    })
}

/// The words of `text` in lower case, each with what follows it. A member, a
/// variable or a part of a path is left out, since it is no keyword.
pub(super) fn keywords(text: &str) -> impl Iterator<Item = (String, &str)> {
    let ends = |c: char| !(c.is_alphanumeric() || c == '_');
    let mut before = ' ';
    let mut at = 0;
    text.split_inclusive(ends).filter_map(move |part| {
        let word = part.trim_end_matches(ends);
        let rest = &text[at + word.len()..];
        let free = !matches!(before, '.' | '$' | '@' | '-' | '?' | ':');
        before = part.chars().last().unwrap_or(' ');
        at += part.len();
        (free && !word.is_empty()).then(|| (word.to_ascii_lowercase(), rest))
    })
}
