//! Functions written as a list `(define …)` or as clauses `name args = …`.

use super::extent::{self, Body};
use super::header::{Header, excluded, is_name};
use super::mask::Line;
use super::parameters;

/// `(define (name args) …)`, `(defun name (args) …)` or any `(word name ((arg …)) …)`.
pub(super) fn form(lines: &[Line], start: usize) -> Option<Header> {
    let line = &lines[start];
    let inner = line.text.strip_prefix('(').filter(|_| line.indent == 0)?;
    let end = extent::form_end(lines, start)?;
    let (head, rest) = inner.split_once(char::is_whitespace)?;
    let defines = head.contains("def");
    let rest = rest.trim_start();
    let signature = rest.strip_prefix('(').filter(|_| defines);
    let source = signature.unwrap_or(rest);
    let length = source.find(|c: char| c.is_whitespace() || "()[]".contains(c));
    let name = &source[..length.unwrap_or(source.len())];
    let after = &source[name.len()..];
    let arguments = if signature.is_some() {
        let list = format!("({after}");
        parameters::items(&list).len()
    } else {
        form_arguments(after, defines)?
    };
    (!name.is_empty()).then(|| Header {
        name: name.to_owned(),
        parameters: arguments,
        end,
    })
}

fn form_arguments(after: &str, defines: bool) -> Option<usize> {
    let Some(at) = after.find(['(', '[']) else {
        return defines.then_some(0);
    };
    let items = parameters::items(&after[at..]);
    let typed = items.iter().all(|item| item.starts_with(['(', '[']));
    (defines || typed).then_some(items.len())
}

/// `name args = …`, `let name args = …` or `name(args) -> …`.
pub(super) fn clause(lines: &[Line], start: usize) -> Option<Header> {
    let line = &lines[start];
    let words = ["let rec ", "let ", "and "];
    let bound = words.iter().find_map(|word| line.text.strip_prefix(word));
    let text = bound.unwrap_or(&line.text);
    let name = clause_name(text).filter(|_| line.indent == 0 || bound.is_some())?;
    let signature = extent::signature(lines, start, false);
    let from = line.text.len() - text.len() + name.len();
    let after = signature.text.get(from..)?;
    let parameters = if after.starts_with('(') && !after[1..].contains(") =") {
        parameters::count(after)
    } else {
        let head = after.split([':', '=', '|']).next()?;
        parameters::items(&format!("({head})")).len()
    };
    let works = parameters > 0 || after.contains(" do");
    let end = clause_end(lines, start, name, &signature.body)?;
    works.then(|| Header {
        name: name.to_owned(),
        parameters,
        end,
    })
}

fn clause_name(text: &str) -> Option<&str> {
    const DECLARATIONS: &[&str] = &[
        "module",
        "import",
        "data",
        "newtype",
        "instance",
        "deriving",
        "infixl",
        "infixr",
        "infix",
        "open",
        "exception",
        "val",
        "external",
        "where",
        "foreign",
        "let",
        "and",
        "port",
    ];
    let length = text.find(|c: char| !(is_name(c) || c == '\''));
    let name = &text[..length.unwrap_or(text.len())];
    let valid = name.starts_with(|c: char| c.is_lowercase() || c == '_')
        && !DECLARATIONS.contains(&name)
        && !excluded(name);
    valid.then_some(name)
}

/// Further clauses of the same name belong to the same function.
fn clause_end(lines: &[Line], start: usize, name: &str, body: &Body) -> Option<usize> {
    let mut end = extent::end(lines, start, body)?;
    loop {
        let next = lines
            .iter()
            .enumerate()
            .skip(end + 1)
            .find(|(_, line)| line.placed());
        let Some((index, line)) = next else { break };
        if line.indent != lines[start].indent || clause_name(&line.text) != Some(name) {
            break;
        }
        let signature = extent::signature(lines, index, false);
        end = extent::end(lines, index, &signature.body)?;
    }
    Some(end)
}
