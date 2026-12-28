//! Removes comments and the content of text literals, so that later steps
//! see only code and its brackets.

mod blocks;
mod literals;

use super::syntax::Syntax;

#[derive(Default, Debug)]
pub(super) struct Line {
    pub text: String,
    pub indent: usize,
    pub code: bool,
    /// The line starts inside a text literal, so its indentation says nothing.
    pub continued: bool,
}

impl Line {
    pub fn placed(&self) -> bool {
        !self.continued && !self.text.trim().is_empty()
    }
}

pub(super) struct Source {
    pub lines: Vec<Line>,
    /// False when a text literal or a comment never ends: the file was misread.
    pub complete: bool,
}

struct Span<'a> {
    open: Option<&'a str>,
    close: &'a str,
    escapes: bool,
    text: bool,
}

struct Masker<'a> {
    syntax: &'a Syntax,
    chars: Vec<char>,
    at: usize,
    line: Line,
    lines: Vec<Line>,
    heredocs: Vec<String>,
    complete: bool,
}

pub(super) fn mask(text: &str, syntax: &Syntax) -> Source {
    let mut masker = Masker {
        syntax,
        chars: text.chars().filter(|c| *c != '\r').collect(),
        at: 0,
        line: Line::default(),
        lines: Vec::new(),
        heredocs: Vec::new(),
        complete: true,
    };
    while masker.at < masker.chars.len() {
        masker.step();
    }
    masker.end_line();
    Source {
        lines: masker.lines,
        complete: masker.complete,
    }
}

fn is_name(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

impl Masker<'_> {
    fn step(&mut self) {
        if self.chars[self.at] == '\n' {
            self.at += 1;
            self.end_line();
            self.skip_heredocs();
        } else if !(self.block_comment()
            || self.line_comment()
            || self.text()
            || self.pattern()
            || self.percent_text()
            || self.heredoc())
        {
            self.push(self.chars[self.at]);
            self.at += 1;
        }
    }

    fn end_line(&mut self) {
        let ends =
            self.syntax.heredocs && matches!(self.line.text.as_str(), "__END__" | "__DATA__");
        if ends {
            self.at = self.chars.len();
        }
        self.lines.push(std::mem::take(&mut self.line));
    }

    fn push(&mut self, c: char) {
        if self.line.text.is_empty() && c.is_whitespace() {
            self.line.indent += if c == '\t' { 8 } else { 1 };
            return;
        }
        self.line.code |= !c.is_whitespace();
        self.line.text.push(c);
    }

    fn sees(&self, marker: &str) -> bool {
        self.sees_at(self.at, marker)
    }

    fn sees_at(&self, at: usize, marker: &str) -> bool {
        marker
            .chars()
            .enumerate()
            .all(|(offset, c)| self.chars.get(at + offset) == Some(&c))
    }

    fn skip(&mut self, span: Span<'_>) {
        let mut depth = 1;
        while self.at < self.chars.len() {
            if self.sees(span.close) {
                self.at += span.close.chars().count();
                depth -= 1;
                if depth == 0 {
                    return;
                }
            } else if span.open.is_some_and(|open| self.sees(open)) {
                self.at += span.open.map_or(1, |open| open.chars().count());
                depth += 1;
            } else {
                self.skip_char(&span);
            }
        }
        // Perl's notes may run to the end of the file.
        self.complete &= span.close == "=cut";
    }

    fn skip_char(&mut self, span: &Span<'_>) {
        let c = self.chars[self.at];
        self.at += 1;
        if c == '\n' {
            self.lines.push(std::mem::take(&mut self.line));
            self.line.continued = span.text;
            return;
        }
        self.line.code |= span.text && !c.is_whitespace();
        if span.escapes && c == '\\' && self.chars.get(self.at).is_some_and(|next| *next != '\n') {
            self.at += 1;
        }
    }

    fn block_comment(&mut self) -> bool {
        let at_start = self.line.text.is_empty() && self.line.indent == 0;
        let found = self
            .syntax
            .block_comments
            .iter()
            .find(|(open, _)| self.sees(open) && (at_start || !open.starts_with('=')));
        let Some((open, close)) = found else {
            return false;
        };
        self.at += open.chars().count();
        self.skip(Span {
            open: self.syntax.nested_comments.then_some(*open),
            close,
            escapes: false,
            text: false,
        });
        true
    }

    fn line_comment(&mut self) -> bool {
        let after_space = self
            .line
            .text
            .chars()
            .last()
            .is_none_or(char::is_whitespace);
        let found = self.syntax.line_comments.iter().any(|marker| {
            let free = matches!(*marker, "//" | "--" | ";");
            self.sees(marker)
                && (free || after_space)
                && !(*marker == "#" && self.sees("#["))
                && !(*marker == "\"" && !self.line.text.is_empty())
        });
        if found {
            while self.chars.get(self.at).is_some_and(|c| *c != '\n') {
                self.at += 1;
            }
        }
        found
    }
}
