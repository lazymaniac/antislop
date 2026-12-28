//! Quoted text and characters.

use super::super::syntax::Shape;
use super::{Masker, Span, is_name};

impl Masker<'_> {
    pub(super) fn text(&mut self) -> bool {
        let c = self.chars[self.at];
        if self.syntax.long_brackets && (self.sees("[[") || self.sees("[=[")) {
            let close = if self.sees("[[") { "]]" } else { "]=]" };
            return self.take_text(close.len(), close, false);
        }
        if self.syntax.shape == Shape::Forms
            && matches!(c, '#' | '?')
            && self.sees_at(self.at + 1, "\\")
        {
            self.push('c');
            self.at = (self.at + 3).min(self.chars.len());
            return true;
        }
        match c {
            '"' if self.syntax.double_quotes => self.double_quoted(),
            '\'' if self.syntax.single_quotes => self.single_quoted(),
            '\'' => self.character(),
            '`' if self.syntax.backticks => {
                self.take_text(1, "`", self.syntax.shape == Shape::Calls)
            }
            _ => false,
        }
    }

    fn take_text(&mut self, opening: usize, close: &str, escapes: bool) -> bool {
        self.push('"');
        self.at += opening;
        self.skip(Span {
            open: None,
            close,
            escapes,
            text: true,
        });
        self.line.code = true;
        if !self.line.continued {
            self.push('"');
        }
        true
    }

    /// Text standing alone under a header or at the top of the file is
    /// documentation, not code.
    fn documents(&self) -> bool {
        let before = self.lines.iter().rev().find(|line| line.placed());
        self.syntax.triple_quotes
            && self.syntax.line_comments == ["#"]
            && matches!(self.line.text.as_str(), "" | "r" | "R" | "u")
            && before.is_none_or(|line| {
                let header = line.text.trim_end();
                header.ends_with(':') && !header.ends_with("\":")
            })
    }

    fn take_documentation(&mut self, quotes: &str) -> bool {
        self.line.text.clear();
        self.line.code = false;
        self.at += quotes.len();
        self.skip(Span {
            open: None,
            close: quotes,
            escapes: true,
            text: false,
        });
        true
    }

    fn quoted(&mut self, quotes: &str, escapes: bool) -> bool {
        if self.documents() {
            return self.take_documentation(quotes);
        }
        self.take_text(quotes.len(), quotes, escapes)
    }

    fn double_quoted(&mut self) -> bool {
        if self.syntax.triple_quotes && self.sees("\"\"\"") {
            return self.quoted("\"\"\"", self.syntax.escapes);
        }
        if self.syntax.raw_text
            && let Some((opening, close)) = self.raw_text()
        {
            return self.take_text(opening, &close, false);
        }
        self.quoted("\"", self.syntax.escapes)
    }

    fn single_quoted(&mut self) -> bool {
        if self.syntax.triple_quotes && self.sees("'''") {
            return self.quoted("'''", self.syntax.escapes);
        }
        let shell = self.syntax.shape == Shape::Calls && self.syntax.heredocs;
        let escaped = shell && self.line.text.ends_with('\\');
        let script = self.syntax.backticks;
        if escaped || (script && self.stands_alone()) {
            return false;
        }
        self.quoted("'", self.syntax.escapes && !shell)
    }

    /// Whether nothing closes this quote on its line: it is an apostrophe in
    /// the text of a page.
    fn stands_alone(&self) -> bool {
        let rest = self.chars[self.at + 1..].iter();
        let rest: String = rest.take_while(|c| **c != '\n').collect();
        !rest.contains('\'') && !rest.ends_with('\\')
    }

    /// Opening length and end of `r#"…"#`, `R"x(…)x"` or `@"…"`.
    fn raw_text(&self) -> Option<(usize, String)> {
        let bare = self.line.text.trim_end_matches('#');
        let hashes = self.line.text.len() - bare.len();
        let start = bare.rfind(|c| !is_name(c)).map_or(0, |at| at + 1);
        let prefix = bare.get(start..).unwrap_or_default();
        if hashes > 0 || matches!(prefix, "r" | "br" | "cr") || bare.ends_with('@') {
            return Some((1, format!("\"{}", "#".repeat(hashes))));
        }
        if !matches!(prefix, "R" | "LR" | "uR" | "UR" | "u8R") {
            return None;
        }
        let name: String = self.chars[self.at + 1..]
            .iter()
            .take_while(|c| **c != '(')
            .collect();
        Some((name.chars().count() + 2, format!("){name}\"")))
    }

    /// A character such as `'{'`; a lone quote (`'a`, `x'`) stays code.
    fn character(&mut self) -> bool {
        let word = self.line.text.rsplit(|c| !is_name(c)).next();
        if !matches!(word, None | Some("" | "b" | "L" | "u" | "U" | "u8")) {
            return false;
        }
        let length = if self.sees_at(self.at + 1, "\\") {
            (3..12).find(|offset| self.sees_at(self.at + offset, "'"))
        } else {
            self.sees_at(self.at + 2, "'").then_some(2)
        };
        let Some(length) = length else {
            return false;
        };
        self.push('"');
        self.push('"');
        self.at += length + 1;
        true
    }
}
