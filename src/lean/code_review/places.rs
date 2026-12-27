//! Finds the places a command's output names: `path:line`,
//! `path:line:column`, `path(line)` and `path(line,column)`. No tool has a
//! parser of its own; a text is a path only if the checkout holds such a file.

use super::scope::collapse_dots;
use std::borrow::Cow;
use std::collections::HashSet;
use std::fmt::Display;

#[cfg(test)]
mod tests;

/// A spelling with `..` may be this many bytes longer than the name of its
/// file. Reading a long line costs the square of it.
const DETOUR: usize = 256;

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

/// A checkout ready to look names up: what each look asks for is found once.
pub struct Lookup<'a> {
    checkout: &'a Checkout<'a>,
    /// No longer text can name a file, unless it has a `..`, so that a long
    /// line stays cheap.
    longest: usize,
    /// Every directory of the project that holds a file, relative to it.
    directories: HashSet<&'a str>,
}

/// The places of `output` in its order, each path and line once.
pub fn places(output: &str, checkout: &Checkout<'_>) -> Vec<Place> {
    let mut seen = HashSet::new();
    let mut found = Lookup::new(checkout).each_place(output);
    found.retain(|place| seen.insert((place.path.clone(), place.line)));
    found
}

impl<'a> Lookup<'a> {
    pub fn new(checkout: &'a Checkout<'a>) -> Self {
        let root = checkout.roots.iter().map(String::len).max().unwrap_or(0);
        let file = checkout.files.iter().map(String::len).max().unwrap_or(0);
        let parents = |file: &'a String| file.match_indices('/').map(|(at, _)| &file[..at]);
        Self {
            checkout,
            longest: root + checkout.prefix.len() + file + "/./".len(),
            directories: checkout.files.iter().flat_map(parents).collect(),
        }
    }

    /// Each mention of a place in `output`, in its order.
    pub fn each_place(&self, output: &str) -> Vec<Place> {
        let lines = output.lines().enumerate();
        let named = lines.flat_map(|(at, text)| self.named_in(text, at));
        named.map(|(_, place)| place).collect()
    }

    /// `line` with each name of `path` spelled as the path, so that two
    /// spellings of one name read the same.
    pub fn unify_spellings(&self, line: &str, path: &str) -> String {
        let named = self.named_in(line, 0);
        let at_path = named.filter(|(_, place)| place.path == path);
        at_path.fold(line.to_owned(), |plain, (name, _)| {
            plain.replace(name, path)
        })
    }

    /// Each place that `text` names, with the name it used.
    fn named_in<'t>(
        &'t self,
        text: &'t str,
        output_line: usize,
    ) -> impl Iterator<Item = (&'t str, Place)> + 't {
        markers(text).filter_map(move |(end, line)| {
            let before = &text[..end];
            let (from, dotted) = window(before, self.longest);
            let mut names = starts(before, from).map(|start| &before[start..]);
            let (name, path) = names.find_map(|name| Some((name, self.file(name, dotted)?)))?;
            let place = Place {
                path,
                line,
                output_line,
            };
            Some((name, place))
        })
    }

    /// The project's path of a name the output used, if such a file exists.
    /// `dotted` is whether the name can have a `.` or `..` part.
    fn file(&self, name: &str, dotted: bool) -> Option<String> {
        let (name, found) = match name.starts_with('/') {
            true => {
                let mut roots = self.checkout.roots.iter();
                let below =
                    roots.find_map(|root| name.strip_prefix(root.as_str())?.strip_prefix('/'))?;
                (below, self.below_root(below, dotted)?)
            }
            false => (name, self.relative(name, dotted)?),
        };
        (!dotted || self.leaves_real_directories(name)).then_some(found)
    }

    /// The file of the name `below` a root.
    fn below_root(&self, below: &str, dotted: bool) -> Option<String> {
        let path = without_dots(below, dotted)?;
        self.listed(path.strip_prefix(self.checkout.prefix)?)
    }

    /// The file of a name from the root or from the project.
    fn relative(&self, name: &str, dotted: bool) -> Option<String> {
        let path = without_dots(name, dotted)?;
        let prefix = self.checkout.prefix;
        let within = |name: &str| name.starts_with(prefix);
        // Read from the root, a name that enters the project and leaves it
        // again is of no file there.
        let left = || within(name.trim_start_matches("./")) && !within(&path);
        let from_root = path.strip_prefix(prefix);
        let from_root = from_root.and_then(|path| self.listed(path));
        from_root.or_else(|| self.listed(&path).filter(|_| !left()))
    }

    /// Whether each directory that a `..` of `name` leaves is there. Words
    /// around a name join one of its directories to one that is not.
    fn leaves_real_directories(&self, name: &str) -> bool {
        let slashes = name.match_indices('/');
        let mut parents = slashes.filter(|(at, _)| name[*at..].starts_with("/../"));
        parents
            .all(|(at, _)| collapse_dots(&name[..at]).is_some_and(|left| self.has_directory(&left)))
    }

    /// Whether `directory`, from the root or from the project, is there.
    fn has_directory(&self, directory: &str) -> bool {
        let prefix = self.checkout.prefix;
        let holds_project = prefix.strip_prefix(directory);
        let below = directory.strip_prefix(prefix).unwrap_or(directory);
        holds_project.is_some_and(|rest| rest.starts_with('/')) || self.directories.contains(below)
    }

    fn listed(&self, name: &str) -> Option<String> {
        self.checkout.files.contains(name).then(|| name.to_owned())
    }
}

/// `name` without `.` and `..`; nothing when it leaves the directory it is
/// relative to.
fn without_dots(name: &str, dotted: bool) -> Option<Cow<'_, str>> {
    if !dotted || !name.split('/').any(|part| matches!(part, "." | "..")) {
        return Some(Cow::Borrowed(name));
    }
    collapse_dots(name).map(Cow::Owned)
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

/// How far back a path that ends `before` may begin, and whether it can have a
/// `.` or `..` part. A name with `..` reaches farther back than the name of its
/// file; its last `..` does not.
fn window(before: &str, longest: usize) -> (usize, bool) {
    let back = |bytes| before.floor_char_boundary(before.len().saturating_sub(bytes));
    let near = &before[back(longest)..];
    // Asked once for every name that could end here, to keep long lines cheap.
    let dotted = near.contains("./");
    match dotted && near.contains("../") {
        true => (back(longest + DETOUR), dotted),
        false => (back(longest), dotted),
    }
}

/// Where a path that ends `before` may begin, the longest path first.
fn starts(before: &str, from: usize) -> impl Iterator<Item = usize> + '_ {
    let whole = (from == 0).then_some(0);
    let breaks = before[from..].match_indices(is_break);
    let after_breaks = breaks.map(move |(at, mark)| from + at + mark.len());
    whole.into_iter().chain(after_breaks)
}

/// What may stand right before a path.
fn is_break(c: char) -> bool {
    c.is_whitespace() || "\"'`([{<>=:,|".contains(c)
}
