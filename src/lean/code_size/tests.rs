mod branches;
mod changes;
mod headers;
mod languages;
mod masking;
mod nesting;

use super::metrics::{Function, Metrics};
use super::{files, mask, metrics};

fn measured(path: &str, text: &str) -> Metrics {
    let syntax = files::syntax_of(path, text).expect("source code");
    let source = mask::mask(text, &syntax);
    assert!(source.complete, "{path} was misread");
    metrics::measure(&source, &syntax)
}

/// Name, code lines, nesting and parameters of every function.
fn functions(path: &str, text: &str) -> Vec<(String, usize, usize, usize)> {
    let read = |f: Function| (f.name, f.lines, f.nesting, f.parameters);
    measured(path, text)
        .functions
        .into_iter()
        .map(read)
        .collect()
}

fn named(
    name: &str,
    lines: usize,
    nesting: usize,
    parameters: usize,
) -> (String, usize, usize, usize) {
    (name.to_owned(), lines, nesting, parameters)
}
