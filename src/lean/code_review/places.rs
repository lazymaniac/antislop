//! Finds the places a command's output names: `path:line`,
//! `path:line:column`, `path(line)` and `path(line,column)`. No tool has a
//! parser of its own; a text is a path only if the checkout holds such a file.

use std::collections::HashSet;
use std::fmt::Display;

#[cfg(test)]
mod tests;

/// Where a command ran and which files were there.
pub struct Checkout<'a> {
    /// Each spelling of the directory the command ran in.
    pub roots: &'a [String],
    /// The project below that directory, ending in `/`; empty when they are
    /// the same.
    pub prefix: &'a str,
    /// The files of the project, relative to it.
    pub files: &'a HashSet<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Place {
    /// Relative to the project.
    pub path: String,
    pub line: usize,
    /// Index of the output line that names it.
    pub output_line: usize,
}

/// `path:line`, or the path alone while no line is known.
pub fn place_text(path: &str, line: Option<impl Display>) -> String {
    match line {
        Some(line) => format!("{path}:{line}"),
        None => path.to_owned(),
    }
}

/// `line` without what differs from run to run of a command: the numbers after
/// each mention of `path`, which move with the code, and the thread id that
/// Rust prints after the name of a panicking thread.
pub fn comparable_line(line: &str, path: &str) -> String {
    let mut pieces = line.split(path);
    let mut text = pieces.next().unwrap_or_default().to_owned();
    for after in pieces {
        text.push_str(path);
        let location = |c: char| c.is_ascii_digit() || ":(),".contains(c);
        text.push_str(after.trim_start_matches(location));
    }
    without_thread_id(text)
}

fn without_thread_id(text: String) -> String {
    let Some((name, after)) = text.split_once("' (") else {
        return text;
    };
    let rest = after.trim_start_matches(|c: char| c.is_ascii_digit());
    match rest.strip_prefix(") panicked") {
        Some(panic) => format!("{name}' panicked{panic}"),
        None => text,
    }
}

/// Whether `line` is one a compiler prints below the message of a diagnostic:
/// a span or a piece of the source. `…` marks the cut of a long line.
pub fn is_span_or_source(line: &str) -> bool {
    let text = line.trim_start();
    let gutter = text.trim_start_matches(|c: char| c.is_ascii_digit());
    let marks = ["-->", ":::", "...", "=", "…"];
    gutter.trim_start().starts_with('|') || marks.iter().any(|mark| text.starts_with(mark))
}

/// Whether nothing but a place in `path` is on `line`, so that its message
/// stands above it.
pub fn names_only_a_place(line: &str, path: &str) -> bool {
    let text = comparable_line(line, path);
    let Some((before, after)) = text.split_once(path) else {
        return false;
    };
    // A tool may print a directory in front of the project's path.
    let before = before.trim_end_matches(|c: char| !c.is_whitespace());
    !before
        .chars()
        .chain(after.chars())
        .any(char::is_alphanumeric)
}

/// Each mention of a place in `output`, in its order.
pub fn each_mention(output: &str, checkout: &Checkout<'_>) -> Vec<Place> {
    let longest = checkout.longest_name();
    let lines = output.lines().enumerate();
    let named = lines.flat_map(|(at, text)| checkout.named_in(text, at, longest));
    named.collect()
}

/// The places of `output` in its order, each path and line once.
pub fn places(output: &str, checkout: &Checkout<'_>) -> Vec<Place> {
    let mut seen = HashSet::new();
    let mut found = each_mention(output, checkout);
    found.retain(|place| seen.insert((place.path.clone(), place.line)));
    found
}

impl Checkout<'_> {
    fn named_in<'a>(
        &'a self,
        text: &'a str,
        output_line: usize,
        longest: usize,
    ) -> impl Iterator<Item = Place> + 'a {
        markers(text).filter_map(move |(end, line)| {
            let before = &text[..end];
            let mut starts = starts(before, longest);
            let path = starts.find_map(|start| self.file(&before[start..]))?;
            Some(Place {
                path,
                line,
                output_line,
            })
        })
    }

    /// No longer text can name a file, so that a long line stays cheap.
    fn longest_name(&self) -> usize {
        let root = self.roots.iter().map(String::len).max().unwrap_or(0);
        let file = self.files.iter().map(String::len).max().unwrap_or(0);
        root + self.prefix.len() + file + "/./".len()
    }

    /// The project's path of a name the output used, if such a file exists.
    fn file(&self, name: &str) -> Option<String> {
        if name.starts_with('/') {
            let mut roots = self.roots.iter();
            let below =
                roots.find_map(|root| name.strip_prefix(root.as_str())?.strip_prefix('/'))?;
            return self.listed(below.strip_prefix(self.prefix)?);
        }
        let name = name.trim_start_matches("./");
        let from_root = name.strip_prefix(self.prefix);
        let from_root = from_root.and_then(|name| self.listed(name));
        from_root.or_else(|| self.listed(name))
    }

    fn listed(&self, name: &str) -> Option<String> {
        self.files.contains(name).then(|| name.to_owned())
    }
}

/// Where a line number follows a name: the end of the name and the number.
fn markers(text: &str) -> impl Iterator<Item = (usize, usize)> + '_ {
    let marks = text.match_indices([':', '(']);
    marks.filter_map(|(at, mark)| Some((at, number(&text[at + 1..], mark == "(")?)))
}

/// The line number `after` begins with. After `(` a `)` or a column closes it.
fn number(after: &str, parenthesized: bool) -> Option<usize> {
    let digits = after.find(|c: char| !c.is_ascii_digit());
    let (digits, rest) = after.split_at(digits.unwrap_or(after.len()));
    let next = rest.chars().next();
    let ends = match parenthesized {
        true => matches!(next, Some(')' | ',')),
        false => !next.is_some_and(char::is_alphanumeric),
    };
    let line = digits.parse().ok().filter(|line| *line > 0)?;
    ends.then_some(line)
}

/// Where a path that ends `before` may begin, the longest path first.
fn starts(before: &str, longest: usize) -> impl Iterator<Item = usize> + '_ {
    let from = before.floor_char_boundary(before.len().saturating_sub(longest));
    let whole = (from == 0).then_some(0);
    let breaks = before[from..].match_indices(is_break);
    let after_breaks = breaks.map(move |(at, mark)| from + at + mark.len());
    whole.into_iter().chain(after_breaks)
}

/// What may stand right before a path.
fn is_break(c: char) -> bool {
    c.is_whitespace() || "\"'`([{<>=:,|".contains(c)
}
