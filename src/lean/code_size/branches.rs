//! How often the code of a function branches.

use super::mask::Line;
use super::nesting::{keywords, starts_decision};
use super::syntax::Syntax;

/// Words that decide wherever they stand, also inside an expression.
const DECISIONS: &[&str] = &[
    "if", "unless", "elif", "elsif", "elseif", "for", "foreach", "while",
];
/// Lines that only go on with a decision counted before.
const GOES_ON: &[&str] = &["} while", "end "];

/// Counts each condition, loop, `? :`, `try` and selection such as `switch`.
/// `else` and the cases of a selection add nothing, because a list of equal
/// cases stays easy to read however long it is.
pub(super) fn count(block: &[Line], syntax: &Syntax) -> usize {
    let placed: Vec<&Line> = block.iter().filter(|line| line.placed()).collect();
    let body = placed.iter().enumerate().skip(1);
    body.map(|(index, line)| in_line(line, placed.get(index + 1).copied(), syntax))
        .sum()
}

fn in_line(line: &Line, next: Option<&Line>, syntax: &Syntax) -> usize {
    let text = line.text.trim_end();
    let lower = text.to_ascii_lowercase();
    let case_with_block = text.starts_with("case ") && text.ends_with('{');
    if case_with_block || GOES_ON.iter().any(|start| lower.starts_with(start)) {
        return 0;
    }
    // Text of a page is no code, but `if (` is.
    let decides = |rest: &str| !syntax.markup || rest.trim_start().starts_with('(');
    let words = keywords(text)
        .filter(|(word, rest)| DECISIONS.contains(&word.as_str()) && decides(rest))
        .count();
    let choices = text.split_whitespace().filter(|part| *part == "?").count();
    let starts = next.is_some_and(|next| starts_decision(line, next));
    words.max(usize::from(starts)) + choices
}
