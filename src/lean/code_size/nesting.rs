//! How deep decisions and loops nest, read from the indentation.

use super::mask::Line;

const ALWAYS: &[&str] = &[
    "if", "unless", "elif", "elsif", "elseif", "for", "foreach", "while", "until", "switch",
    "repeat", "cond",
];
/// Words that also name ordinary things; they count only when they open a block.
const OPENING: &[&str] = &["match", "case", "loop", "try", "select", "when", "do"];

pub(super) fn depth(block: &[Line]) -> usize {
    let placed: Vec<&Line> = block.iter().filter(|line| line.placed()).collect();
    let mut open: Vec<usize> = Vec::new();
    let mut deepest = 0;
    for (index, line) in placed.iter().enumerate().skip(1) {
        while open.last().is_some_and(|indent| *indent >= line.indent) {
            open.pop();
        }
        let next_deeper = placed
            .get(index + 1)
            .is_some_and(|next| next.indent > line.indent);
        if next_deeper && decides(&line.text) {
            open.push(line.indent);
            deepest = deepest.max(open.len());
        }
    }
    deepest
}

fn decides(text: &str) -> bool {
    let end = text.trim_end();
    let opens = end.ends_with(['{', ':']) || end.ends_with(" with") || end.ends_with(" of");
    let opens = opens && !end.ends_with("=> {") && !end.ends_with("-> {");
    let mut before = ' ';
    text.split_inclusive(|c: char| !(c.is_alphanumeric() || c == '_'))
        .any(|part| {
            let word = part.trim_end_matches(|c: char| !(c.is_alphanumeric() || c == '_'));
            let free = !matches!(before, '.' | '$' | '@' | '-' | '?' | ':');
            before = part.chars().last().unwrap_or(' ');
            let label = word == "case" && end.ends_with(':');
            let lower = word.to_ascii_lowercase();
            free && (ALWAYS.contains(&lower.as_str())
                || (opens && !label && OPENING.contains(&lower.as_str())))
        })
}
