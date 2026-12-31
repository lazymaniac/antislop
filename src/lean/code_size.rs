//! Measures how large and how nested the code of a change is, in any
//! programming language. It reads the structure of the text (comments, text
//! literals, brackets and indentation) instead of a grammar per language.

mod branches;
mod change;
mod compare;
mod extent;
mod files;
mod header;
mod languages;
mod listed;
mod mask;
mod metrics;
mod nesting;
mod outline;
mod parameters;
mod syntax;
#[cfg(test)]
mod tests;
mod text;

pub(in crate::lean) use files::{counts_as_code, is_document, is_foreign, is_generated};
pub(in crate::lean) use outline::outline;
pub(in crate::lean) use text::{Exception, note, refusal, unmeasured_text, with_exceptions};

use crate::Result;
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::path::Path;

/// The largest values that need no attention. Kept with a code review, too, so
/// that a reader has to accept what older versions wrote.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Limits {
    pub max_function_lines: usize,
    pub max_file_lines: usize,
    pub max_nesting: usize,
    pub max_parameters: usize,
    pub max_branches: usize,
    /// Globs from the repository root that are not measured.
    pub exclude: Vec<String>,
    /// The rules that are switched off.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub off: Vec<Rule>,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            max_function_lines: 29,
            max_file_lines: 299,
            max_nesting: 3,
            max_parameters: 5,
            max_branches: 10,
            exclude: Vec::new(),
            off: Vec::new(),
        }
    }
}

impl Limits {
    /// Whether any rule is left to measure.
    pub(crate) fn measures(&self) -> bool {
        self.off.len() < Rule::ALL.len()
    }

    pub(crate) fn problem(&self) -> Option<(&'static str, &'static str)> {
        if self.max_function_lines == 0 {
            return Some(("max_function_lines", "must be at least 1"));
        }
        if self.max_file_lines == 0 {
            return Some(("max_file_lines", "must be at least 1"));
        }
        let blank = self.exclude.iter().any(|glob| glob.trim().is_empty());
        blank.then_some(("exclude", "must not contain a blank pattern"))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Rule {
    FunctionLines,
    FileLines,
    Nesting,
    Parameters,
    Branches,
    TrailingSpaces,
}

impl Rule {
    pub const ALL: [Rule; 6] = [
        Self::FunctionLines,
        Self::FileLines,
        Self::Nesting,
        Self::Parameters,
        Self::Branches,
        Self::TrailingSpaces,
    ];

    /// The id of the check that asks for the rule.
    pub fn check_id(self) -> String {
        format!("size:{}", self.name())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Effect {
    /// The change brought this over the limit.
    Fix,
    /// Test code, or code that was over the limit before and grew.
    Note,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Place {
    pub path: String,
    pub line: usize,
    pub function: Option<String>,
    pub rule: Rule,
    pub value: usize,
    pub limit: usize,
    /// The value before the change; `None` for new code.
    pub base: Option<usize>,
    pub effect: Effect,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Unmeasured {
    pub path: String,
    pub reason: &'static str,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Report {
    pub places: Vec<Place>,
    /// Source files whose functions could not be read; a reviewer judges them.
    pub unmeasured: Vec<Unmeasured>,
}

/// Measures the change between two commits or trees of the repository `dir`.
pub fn measure(dir: &Path, base: &str, result: &str, limits: &Limits) -> Result<Report> {
    let mut report = Report::default();
    let mut measured = Vec::new();
    let mut generated = HashSet::new();
    change::read(dir, base, result, limits, |file| {
        generated.extend(generated_path(&file));
        measured.extend(measure_file(file, &mut report.unmeasured));
    })?;
    report.places = compare::places(&measured, limits);
    let spaces = change::trailing_spaces(dir, base, result, limits)?;
    let written = spaces.into_iter();
    let written = written.filter(|(path, _)| !generated.contains(path));
    report.places.extend(written.map(trailing_space));
    let on = |place: &Place| !limits.off.contains(&place.rule);
    report.places.retain(on);
    Ok(report)
}

/// The path of a file that a program wrote. Nobody formats such a file by hand,
/// so spaces at the end of its lines are no finding.
fn generated_path(file: &change::FileChange) -> Option<String> {
    let side = file.after.as_ref()?;
    let text = side.text.as_deref()?;
    files::is_generated(text).then(|| side.path.clone())
}

/// The values of both sides of `file`, adding it to `unmeasured` when its
/// functions cannot be read.
fn measure_file(
    file: change::FileChange,
    unmeasured: &mut Vec<Unmeasured>,
) -> Option<compare::Measured> {
    let side = file.after.as_ref().or(file.before.as_ref())?;
    let path = side.path.clone();
    let after = file.after.as_ref().and_then(read);
    let before = file.before.as_ref().and_then(read);
    let reason = after.as_ref().and_then(|read| read.reason);
    let reason = reason.or(before.as_ref().and_then(|read| read.reason));
    let unread = after.is_some().then_some(reason).flatten();
    unmeasured.extend(unread.map(|reason| Unmeasured {
        path: path.clone(),
        reason,
    }));
    Some(compare::Measured {
        test: files::is_test(&path),
        path,
        before: before.map(|read| read.metrics(reason)),
        after: after.map(|read| read.metrics(reason)),
    })
}

fn trailing_space((path, line): (String, usize)) -> Place {
    Place {
        path,
        line,
        function: None,
        rule: Rule::TrailingSpaces,
        value: 1,
        limit: 0,
        base: None,
        effect: Effect::Fix,
    }
}

struct Read {
    metrics: metrics::Metrics,
    reason: Option<&'static str>,
}

impl Read {
    /// Both sides lose their functions when one side is unreadable, since a
    /// missing counterpart would make old code look new.
    fn metrics(mut self, reason: Option<&'static str>) -> metrics::Metrics {
        if reason.is_some() {
            self.metrics.functions.clear();
        }
        self.metrics
    }
}

fn read(side: &change::Side) -> Option<Read> {
    let text = side.text.as_deref()?;
    if files::is_foreign(&side.path) || files::is_generated(text) {
        return None;
    }
    let syntax = files::syntax_of(&side.path, text)?;
    let source = mask::mask(text, &syntax);
    let metrics = metrics::measure(&source, &syntax);
    let unknown = syntax.shape == syntax::Shape::Unknown;
    let reason = if !source.complete {
        Some("a text literal never ends")
    } else if unknown && metrics.functions.is_empty() && metrics.lines > 0 {
        Some("no functions recognized in this language")
    } else {
        None
    };
    Some(Read { metrics, reason })
}
