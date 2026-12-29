//! Measures one file: its code lines and each of its functions.

use super::mask::{Line, Source};
use super::syntax::{Shape, Syntax};
use super::{branches, extent, header, listed, nesting};
use std::hash::{DefaultHasher, Hash, Hasher};

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Function {
    pub name: String,
    /// The header this function stands under; tells same-named ones apart.
    pub parent: String,
    pub line: usize,
    pub lines: usize,
    pub nesting: usize,
    pub parameters: usize,
    pub branches: usize,
    pub test: bool,
    /// Each line below the header, to know the function again elsewhere.
    pub body: Vec<u64>,
}

#[derive(Debug, Default)]
pub(super) struct Metrics {
    /// Code lines outside inline test modules.
    pub lines: usize,
    pub functions: Vec<Function>,
}

pub(super) fn measure(source: &Source, syntax: &Syntax) -> Metrics {
    let lines = &source.lines;
    let tests = test_ranges(lines, syntax.braces);
    let code = |index: &usize| lines[*index].code && !covered(&tests, *index);
    Metrics {
        lines: (0..lines.len()).filter(code).count(),
        functions: find_functions(lines, syntax, &tests),
    }
}

fn find_functions(lines: &[Line], syntax: &Syntax, tests: &[(usize, usize)]) -> Vec<Function> {
    let shape = shape(lines, syntax.shape, syntax.braces);
    let parents = parents(lines);
    let mut starts = Vec::new();
    let mut functions = Vec::new();
    let mut next = 0;
    for start in (0..lines.len()).filter(|index| lines[*index].placed()) {
        let parent = parents[start];
        let local = parent.is_some_and(|parent| starts.contains(&parent));
        let inside_clause = shape == Shape::Clauses && start < next;
        let found = recognize(lines, start, (shape, syntax.braces, local));
        let Some(found) = found.filter(|_| !inside_clause) else {
            continue;
        };
        next = found.end + 1;
        starts.push(start);
        functions.push(Function {
            parent: parent.map_or(String::new(), |index| header_text(&lines[index])),
            test: covered(tests, start) || annotated_test(lines, start),
            ..function(lines, start, found, syntax)
        });
    }
    functions
}

fn function(lines: &[Line], start: usize, header: header::Header, syntax: &Syntax) -> Function {
    let block = &lines[start..=header.end];
    let body = block.iter().skip(1).filter(|line| line.code);
    Function {
        name: header.name,
        parent: String::new(),
        line: start + 1,
        lines: block.iter().filter(|line| line.code).count(),
        nesting: nesting::depth(block),
        parameters: header.parameters,
        branches: branches::count(block, syntax),
        test: false,
        body: body.map(line_hash).collect(),
    }
}

fn line_hash(line: &Line) -> u64 {
    let mut hasher = DefaultHasher::new();
    line.text.trim().hash(&mut hasher);
    hasher.finish()
}

fn recognize(
    lines: &[Line],
    start: usize,
    (shape, braces, local): (Shape, bool, bool),
) -> Option<header::Header> {
    match shape {
        Shape::Forms => listed::form(lines, start),
        Shape::Clauses => listed::clause(lines, start),
        Shape::Words => header::introduced(lines, start, braces),
        Shape::Calls | Shape::Unknown => header::introduced(lines, start, braces)
            .or_else(|| header::arrow(lines, start))
            .or_else(|| header::called(lines, start, local)),
    }
}

/// Settles the shape of an unknown language from the file itself.
fn shape(lines: &[Line], shape: Shape, braces: bool) -> Shape {
    if shape != Shape::Unknown {
        return shape;
    }
    let top = || {
        lines
            .iter()
            .filter(|line| line.placed() && line.indent == 0)
    };
    let forms = top().filter(|line| line.text.starts_with('(')).count();
    if forms * 2 > top().count() {
        return Shape::Forms;
    }
    let introduced = |index| header::introduced(lines, index, braces).is_some();
    if (0..lines.len()).any(|index| lines[index].placed() && introduced(index)) {
        Shape::Words
    } else {
        Shape::Calls
    }
}

fn parents(lines: &[Line]) -> Vec<Option<usize>> {
    let mut open: Vec<usize> = Vec::new();
    let mut parents = vec![None; lines.len()];
    for (index, line) in lines.iter().enumerate().filter(|(_, line)| line.placed()) {
        let continues = ["{", ")", "where"]
            .iter()
            .any(|start| line.text.starts_with(start));
        if continues {
            continue;
        }
        while open
            .last()
            .is_some_and(|last| lines[*last].indent >= line.indent)
        {
            open.pop();
        }
        parents[index] = open.last().copied();
        open.push(index);
    }
    parents
}

fn header_text(line: &Line) -> String {
    line.text.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn covered(ranges: &[(usize, usize)], line: usize) -> bool {
    ranges
        .iter()
        .any(|(start, end)| (*start..=*end).contains(&line))
}

fn is_annotation(line: &Line) -> bool {
    line.text.starts_with(['@', '[']) || line.text.starts_with("#[")
}

fn marks_test(text: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    !lower.contains("not(test")
        && lower
            .split(|c: char| !c.is_alphanumeric() && c != '_')
            .any(|word| {
                matches!(
                    word,
                    "test" | "rstest" | "fact" | "theory" | "parameterizedtest"
                )
            })
}

fn annotated_test(lines: &[Line], start: usize) -> bool {
    lines[..start]
        .iter()
        .rev()
        .filter(|line| line.placed())
        .take_while(|line| is_annotation(line))
        .any(|line| marks_test(&line.text))
}

/// Items compiled only for tests, such as `#[cfg(test)] mod tests { … }`.
fn test_ranges(lines: &[Line], braces: bool) -> Vec<(usize, usize)> {
    let marked = |line: &Line| line.text.starts_with("#[cfg(") && marks_test(&line.text);
    (0..lines.len())
        .filter(|index| marked(&lines[*index]))
        .filter_map(|index| {
            let item = (index + 1..lines.len())
                .find(|next| lines[*next].placed() && !is_annotation(&lines[*next]))?;
            let signature = extent::signature(lines, item, braces);
            Some((index, extent::end(lines, item, &signature.body)?))
        })
        .collect()
}
