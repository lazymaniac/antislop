//! One line of the coverage list, and the words for a state.

use super::super::super::super::review::{CheckInfo, Coverage, CoverageGroup, CoverageKey};
use super::super::super::super::review::{CoverageLine, FileCheck, FileRow, Findings, Item};
use super::super::super::super::review::{ReviewInfo, Skipped, SkippedFile};
use super::super::super::super::theme::Theme;
use super::super::super::super::*;
use super::super::row::NARROW;
use super::super::rows::count;
use super::super::text::fit_end;
use super::written::{SUMMARY_TITLE, said_of_summary, summary_look};
use crate::lean::code_review::{CheckStatus, Source};
use unicode_width::UnicodeWidthStr;

/// The state column: "not reached" and two spaces.
const STATE: usize = 13;
/// The same where only the short words fit.
const SHORT_STATE: usize = 5;
/// Cursor, indent, mark and its space.
const LEAD: usize = 5;
/// With less room than this for title and note, the title takes all of it.
const NOTE_FROM: usize = 16;
const TITLE_MOST: usize = 40;

pub(super) fn state_name(status: CheckStatus) -> &'static str {
    match status {
        CheckStatus::Failed => "failed",
        CheckStatus::Passed => "passed",
        CheckStatus::NotApplicable => "n/a",
        CheckStatus::NotReached => "not reached",
        CheckStatus::SwitchedOff => "switched off",
    }
}

/// The mark, the word, the word on a narrow terminal and their style. Marks are
/// no states of their own: ASCII has too few of them to tell all apart.
pub(super) fn state_look(
    status: CheckStatus,
    theme: &Theme,
) -> (&'static str, &'static str, &'static str, Style) {
    let bold = |style: Style| style.add_modifier(Modifier::BOLD);
    match status {
        CheckStatus::Failed => ("✕", "FAILED", "FAIL", bold(theme.error())),
        CheckStatus::Passed => ("✓", "passed", "ok", theme.ok()),
        CheckStatus::NotApplicable => ("−", "n/a", "n/a", theme.dim()),
        CheckStatus::NotReached => ("?", "not reached", "?", bold(theme.warning())),
        CheckStatus::SwitchedOff => (" ", "switched off", "off", theme.metadata()),
    }
}

/// How often a failed check found something: "12 places". Those a fix removed
/// are named apart, because the Findings tab does not list them.
fn places(inside: u64, outside: u64, fixed: u64) -> String {
    let listed = match outside {
        0 => (inside > 0 || fixed == 0).then(|| count(inside, "place")),
        _ => Some(format!("{inside} in scope, {outside} outside")),
    };
    let fixed = (fixed > 0).then(|| format!("{fixed} fixed"));
    let said: Vec<String> = listed.into_iter().chain(fixed).collect();
    said.join(", ")
}

/// The last line of a reason says what happened: a command's output ends with
/// its error.
pub(super) fn short_reason(note: &str) -> &str {
    let mut lines = note.lines().rev();
    let last = lines.find(|line| !line.trim().is_empty());
    last.unwrap_or_default().trim()
}

/// What a row says beside the title; `counted` are the places of a failure.
fn note(status: CheckStatus, reason: &str, counted: &str) -> String {
    let reason = short_reason(reason);
    match status {
        CheckStatus::SwitchedOff => "in antislop.toml".into(),
        CheckStatus::NotReached if reason.is_empty() => "not run yet".into(),
        CheckStatus::Failed => {
            let said = [counted, reason].into_iter();
            let said: Vec<&str> = said.filter(|part| !part.is_empty()).collect();
            said.join("; ")
        }
        _ => reason.into(),
    }
}

/// The note of a result of the whole review, with the files it has not reached.
fn check_note(check: &CheckInfo) -> String {
    // A command's note repeats the counts and names its log.
    let repeated = check.status == CheckStatus::Failed && check.source == Some(Source::Command);
    let reason = if repeated { "" } else { &check.note };
    let number = |state: &str| check.findings.get(state).copied().unwrap_or_default();
    let counted = places(number("open"), number("outside"), number("fixed"));
    let said = note(check.status, reason, &counted);
    match check.files_left {
        0 => said,
        left if said.is_empty() => format!("{} left", count(left, "file")),
        left => format!("{said}, {} left", count(left, "file")),
    }
}

/// What a file row says of its checks, and the result that stands for them.
fn summary(file: &FileRow) -> (String, CheckStatus) {
    let clean = file.passed + file.not_applicable;
    match (file.failed, file.not_reached) {
        (0, 0) => {
            let said = format!("no findings, {}", count(clean, "check"));
            (said, CheckStatus::Passed)
        }
        (0, left) => {
            let said = format!("{} not reached", count(left, "check"));
            (said, CheckStatus::NotReached)
        }
        (failed, 0) => (format!("{failed} failed"), CheckStatus::Failed),
        (failed, left) => {
            let said = format!("{failed} failed, {left} not reached");
            (said, CheckStatus::Failed)
        }
    }
}

fn padded(text: &str, width: usize, theme: &Theme) -> String {
    let text = theme.fit(text, width);
    let gap = width.saturating_sub(text.width());
    text + &" ".repeat(gap)
}

/// What the lines of one frame share.
pub(super) struct Rows<'a> {
    coverage: &'a Coverage,
    review: &'a ReviewInfo,
    findings: &'a Findings,
    width: usize,
    theme: &'a Theme,
}

impl<'a> Rows<'a> {
    pub(super) fn new(
        coverage: &'a Coverage,
        held: (&'a ReviewInfo, &'a Findings),
        width: usize,
        theme: &'a Theme,
    ) -> Self {
        let (review, findings) = held;
        Self {
            coverage,
            review,
            findings,
            width,
            theme,
        }
    }

    fn narrow(&self) -> bool {
        self.width < NARROW
    }

    /// The widths of the title and the note.
    fn columns(&self) -> (usize, usize) {
        let room = self.width.saturating_sub(LEAD + STATE);
        if room < NOTE_FROM {
            return (room, 0);
        }
        let title = (room / 2).min(TITLE_MOST);
        (title, room - title - 1)
    }

    pub(super) fn line(&self, line: CoverageLine, current: bool) -> Line<'static> {
        let groups = &self.coverage.index.groups;
        let mut spans = match line {
            CoverageLine::Group(at) => self.group(&groups[at]),
            CoverageLine::Row(at, row) => match &groups[at].rows[row].item {
                Item::Check { at } => self.check(&self.review.results[*at]),
                Item::InFile(found) => self.in_file(found),
                Item::Skipped(at) => self.skipped(*at),
                Item::Summary => self.summary(),
            },
        };
        let marker = if current {
            self.theme.chrome("▸")
        } else {
            " ".into()
        };
        spans.insert(0, Span::raw(marker));
        self.finish(spans, current)
    }

    /// Cuts the line to the width and fills it, for the cursor's background.
    fn finish(&self, spans: Vec<Span<'static>>, current: bool) -> Line<'static> {
        let mut used = 0;
        let mut cut: Vec<Span> = Vec::new();
        for span in spans {
            let text = self
                .theme
                .fit(&span.content, self.width.saturating_sub(used));
            used += text.width();
            cut.push(Span::styled(text, span.style));
        }
        cut.push(Span::raw(" ".repeat(self.width.saturating_sub(used))));
        let style = if current {
            self.theme.selected()
        } else {
            self.theme.text()
        };
        Line::from(cut).style(style)
    }

    fn check(&self, check: &CheckInfo) -> Vec<Span<'static>> {
        self.judged(&check.check, check.status, &check_note(check))
    }

    fn in_file(&self, found: &FileCheck) -> Vec<Span<'static>> {
        let counted = match (found.places, found.fixed) {
            (0, 0) => String::new(),
            (open, fixed) => places(open, 0, fixed),
        };
        let note = note(found.status, &found.note, &counted);
        self.judged(&found.check, found.status, &note)
    }

    fn judged(&self, check: &str, status: CheckStatus, note: &str) -> Vec<Span<'static>> {
        let known = self.findings.checks.get(check);
        let title = known.map_or(check, |known| &known.title);
        let (mark, word, short, style) = state_look(status, self.theme);
        let note = self.theme.clean(note);
        self.state_row((mark, word, short, style), title, &note)
    }

    fn state_row(
        &self,
        (mark, word, short, style): (&str, &str, &str, Style),
        title: &str,
        note: &str,
    ) -> Vec<Span<'static>> {
        if self.narrow() {
            let word = Span::styled(format!("{short:<SHORT_STATE$}"), style);
            return vec![word, Span::raw(title.to_owned())];
        }
        let mark = self.theme.chrome(mark);
        let state = Span::styled(format!("{mark} {word:<STATE$}"), style);
        let (title_width, note_width) = self.columns();
        let title = padded(title, title_width, self.theme);
        let note = self.theme.fit(note, note_width);
        let note = Span::styled(format!(" {note}"), self.theme.dim());
        vec![Span::raw("  "), state, Span::raw(title), note]
    }

    fn skipped(&self, at: usize) -> Vec<Span<'static>> {
        let Skipped::Listed(files) = &self.coverage.skipped else {
            return Vec::new();
        };
        let SkippedFile {
            path,
            reason,
            unreadable,
        } = &files[at];
        let look = match unreadable {
            true => ("?", "unreadable", "?", self.theme.warning()),
            false => ("−", "skipped", "skip", self.theme.metadata()),
        };
        let (title_width, _) = self.columns();
        let room = if self.narrow() {
            self.width.saturating_sub(1 + SHORT_STATE)
        } else {
            title_width
        };
        let path = fit_end(&self.theme.clean(path).replace('\n', " "), room, self.theme);
        let reason = self.theme.clean(reason).replace('\n', " ");
        self.state_row(look, &path, &reason)
    }

    fn summary(&self) -> Vec<Span<'static>> {
        let Some(part) = self.review.written_summary() else {
            return Vec::new();
        };
        let look = summary_look(part, self.theme);
        let said = self.theme.clean(said_of_summary(part)).replace('\n', " ");
        self.state_row(look, SUMMARY_TITLE, &said)
    }

    /// A file with what its checks came to, in the columns of the rows.
    fn file(&self, fold: &str, file: &FileRow) -> Vec<Span<'static>> {
        let (said, status) = summary(file);
        let (_, _, short, style) = state_look(status, self.theme);
        let path = self.theme.clean(&file.path).replace('\n', " ");
        let (title_width, note_width) = self.columns();
        // Too narrow for the counts: the word alone, and no fold mark, so
        // that enough of the path is left to tell the files apart.
        if self.narrow() || note_width == 0 {
            let room = self.width.saturating_sub(2 + short.len());
            let short = Span::styled(format!("{short} "), style);
            return vec![short, Span::raw(fit_end(&path, room, self.theme))];
        }
        let width = LEAD + STATE + title_width - 1;
        let path = fit_end(&path, width.saturating_sub(2), self.theme);
        let title = padded(&format!("{fold} {path}"), width, self.theme);
        let note = self.theme.fit(&said, note_width);
        let note = Span::styled(format!(" {note}"), style);
        vec![Span::styled(title, self.theme.title()), note]
    }

    fn group(&self, group: &CoverageGroup) -> Vec<Span<'static>> {
        let fold = self.theme.chrome(if group.folded { "▸" } else { "▼" });
        if let Some(file) = &group.file {
            return self.file(&fold, file);
        }
        let room = self.width.saturating_sub(3);
        let title = format!("{fold} {}", self.group_title(&group.key, room));
        if !group.off {
            return vec![Span::styled(title, self.theme.title())];
        }
        if self.narrow() {
            let off = Span::styled(" off", self.theme.metadata());
            return vec![Span::styled(title, self.theme.title()), off];
        }
        // In the column of the notes.
        let (title_width, _) = self.columns();
        let title = padded(&title, LEAD + STATE + title_width - 1, self.theme);
        let note = Span::styled(" switched off in antislop.toml", self.theme.metadata());
        vec![Span::styled(title, self.theme.title()), note]
    }

    fn group_title(&self, key: &CoverageKey, room: usize) -> String {
        match key {
            CoverageKey::Skipped => self.skipped_title(),
            CoverageKey::Summary => "Summary".into(),
            CoverageKey::Size => "Size".into(),
            CoverageKey::Commands => "Project commands".into(),
            CoverageKey::Risks(kind) => format!("Risks: {kind}"),
            CoverageKey::Hygiene => "Hygiene".into(),
            CoverageKey::Gates => "Gates".into(),
            CoverageKey::Other => "Other checks".into(),
            CoverageKey::File(path) => fit_end(&self.theme.clean(path), room, self.theme),
            CoverageKey::Scope => "Whole project".into(),
        }
    }

    fn skipped_title(&self) -> String {
        let pending = match self.coverage.skipped {
            Skipped::Unread | Skipped::Reading => " (reading)",
            Skipped::Failed(_) => " (not read; r reads again)",
            Skipped::Listed(_) => "",
        };
        format!("Unreadable and skipped files{pending}")
    }
}
