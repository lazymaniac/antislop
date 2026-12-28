//! Search patterns, Ruby's percent literals and text blocks (`<<END`).

use super::super::syntax::Shape;
use super::{Line, Masker, Span, is_name};

const PAIRS: &[(&str, &str)] = &[
    ("{", "}"),
    ("[", "]"),
    ("(", ")"),
    ("/", "/"),
    ("|", "|"),
    ("!", "!"),
];

impl Masker<'_> {
    /// A `/pattern/`, which may hold quotes and brackets.
    pub(super) fn pattern(&mut self) -> bool {
        if !self.syntax.patterns || self.chars[self.at] != '/' || !self.expects_value() {
            return false;
        }
        let Some(length) = self.pattern_length() else {
            return false;
        };
        self.push('"');
        self.push('"');
        self.at += length;
        true
    }

    fn expects_value(&self) -> bool {
        let before = self.line.text.trim_end();
        let next = self.chars.get(self.at + 1);
        let argument =
            before.len() < self.line.text.len() && next.is_some_and(|c| *c != ' ' && *c != '=');
        if argument && self.syntax.line_comments == ["#"] {
            return true;
        }
        let word = before.rsplit(|c: char| !is_name(c)).next().unwrap_or("");
        before.ends_with("=>")
            || before
                .chars()
                .last()
                .is_none_or(|c| "(,=:[!&|?{};~+".contains(c))
            || matches!(
                word,
                "return" | "if" | "unless" | "and" | "or" | "not" | "when" | "split"
            )
    }

    /// Ruby's `%r{…}`, `%w[…]` and their kin.
    pub(super) fn percent_text(&mut self) -> bool {
        let kind = self.chars.get(self.at + 1);
        let named = self.syntax.patterns && kind.is_some_and(|c| "rqQwWiI".contains(*c));
        let open = self.chars.get(self.at + 2).copied();
        let pair = PAIRS
            .iter()
            .find(|(c, _)| Some(*c) == open.map(String::from).as_deref());
        let Some((open, close)) = pair.filter(|_| named && self.sees("%")) else {
            return false;
        };
        self.push('"');
        self.at += 3;
        self.skip(Span {
            open: Some(*open).filter(|open| open != close),
            close,
            escapes: true,
            text: true,
        });
        self.push('"');
        true
    }

    fn pattern_length(&self) -> Option<usize> {
        let mut class = false;
        let mut escaped = false;
        for (offset, c) in self.chars[self.at..].iter().enumerate().skip(1) {
            match c {
                '\n' => return None,
                _ if escaped => escaped = false,
                '\\' => escaped = true,
                '[' => class = true,
                ']' => class = false,
                '/' if !class => return Some(offset + 1),
                _ => {}
            }
        }
        None
    }

    pub(super) fn heredoc(&mut self) -> bool {
        let shell = self.syntax.shape == Shape::Calls;
        if !self.syntax.heredocs || !self.sees("<<") || (shell && self.in_arithmetic()) {
            return false;
        }
        if shell && self.sees("<<<") {
            // A here-string: the text follows on the same line.
            "<<<".chars().for_each(|c| self.push(c));
            self.at += 3;
            return true;
        }
        let rest: String = self.chars[self.at + 2..]
            .iter()
            .take_while(|c| **c != '\n')
            .collect();
        let start = rest.trim_start_matches(|c| "<-~\"'\\".contains(c) || (shell && c == ' '));
        let name: String = start.chars().take_while(|c| is_name(*c)).collect();
        if !name.starts_with(|c: char| c.is_uppercase() || c == '_') {
            return false;
        }
        let quoted = usize::from(start[name.len()..].starts_with(['"', '\'']));
        self.at += 2 + (rest.len() - start.len()) + name.chars().count() + quoted;
        self.push('"');
        self.push('"');
        self.heredocs.push(name);
        true
    }

    /// Whether `((` is open on this line, where `<<` shifts a number.
    fn in_arithmetic(&self) -> bool {
        let text = &self.line.text;
        text.rfind("((")
            .is_some_and(|open| !text[open..].contains("))"))
    }

    pub(super) fn skip_heredocs(&mut self) {
        for name in std::mem::take(&mut self.heredocs) {
            let mut ended = false;
            while !ended && self.at < self.chars.len() {
                ended = self.heredoc_ends(&name);
            }
            self.complete &= ended;
        }
    }

    /// Takes one line of a text block and says whether it closes the block.
    fn heredoc_ends(&mut self, name: &str) -> bool {
        let rest = self.chars[self.at..].iter();
        let line: String = rest.take_while(|c| **c != '\n').collect();
        self.at = (self.at + line.chars().count() + 1).min(self.chars.len());
        self.lines.push(Line {
            code: !line.trim().is_empty(),
            continued: true,
            ..Line::default()
        });
        let after = line.trim().strip_prefix(name);
        after.is_some_and(|after| !after.starts_with(is_name))
    }
}
