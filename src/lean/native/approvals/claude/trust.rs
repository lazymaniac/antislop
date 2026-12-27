//! Claude Code's trust dialogs and the paths they name.
use super::{Approval, Kind, finish, is_solid_rule, navigation_choices};
use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Title {
    Folder,
    /// The title of earlier versions for `Folder`.
    Workspace,
    /// Shown in a linked worktree, or a subfolder of the main folder, of a
    /// repository that was never trusted.
    Repository,
}

impl Title {
    fn of(line: &str) -> Option<Self> {
        let line = line.trim_start();
        [Self::Folder, Self::Workspace, Self::Repository]
            .into_iter()
            .find(|title| line.starts_with(title.text()))
    }

    fn text(self) -> &'static str {
        match self {
            Self::Folder => "Trust this folder?",
            Self::Workspace => "Accessing workspace:",
            Self::Repository => "Trust this repository?",
        }
    }
}

/// The dialog under the newest trust title, whose choices start at `first`.
pub(super) fn detect(
    lines: &[&str],
    screen: &str,
    first: usize,
    marked: (Vec<String>, usize),
) -> Option<Approval> {
    let (at, title) = newest_title(lines)?;
    let body = lines.get(at + 1..first)?;
    if title == Title::Workspace && !body.iter().any(|line| line.contains("one you trust")) {
        return None;
    }
    let rows = Rows::under(screen, title, lines[first].trim())?;
    let (summary, trust_folder) = named_paths(&rows, title)?;
    finish(Kind::Trust, summary, navigation_choices(marked)).map(|approval| Approval {
        trust_folder,
        ..approval
    })
}

fn newest_title(lines: &[&str]) -> Option<(usize, Title)> {
    lines
        .iter()
        .enumerate()
        .rev()
        .find_map(|(at, line)| Some((at, Title::of(line)?)))
}

/// What the approval says about the paths and, when that is more than the
/// folder a yes trusts, the folder.
fn named_paths(rows: &Rows, title: Title) -> Option<(String, Option<String>)> {
    let opens = |text: &str| title == Title::Repository && opened_from(text).is_some();
    let (folder, at) = rows.path(0, rows.text(0)?, opens);
    // Only a path stopped at `Opened from` leaves a row of the paths behind it.
    // The CLI shows none when started in a subfolder of the main folder.
    let Some(row) = rows.continuation(at) else {
        return Some((folder, None));
    };
    let opened = opened_path(rows, at, opened_from(&row)?)?;
    Some((format!("{folder}\nOpened from {opened}"), Some(folder)))
}

/// The folder the CLI was started in: `head` is what follows the words on row
/// `at`.
fn opened_path(rows: &Rows, mut at: usize, head: &str) -> Option<String> {
    let mut head = head.to_owned();
    // A long path may start on the row below the words.
    if head.is_empty() {
        at += 1;
        head = rows.continuation(at)?;
    }
    Some(rows.path(at, head, |_| false).0)
}

/// What follows `Opened from` on a row that starts with those words.
fn opened_from(text: &str) -> Option<&str> {
    let rest = text.strip_prefix("Opened from")?;
    (rest.is_empty() || rest.starts_with(" /")).then(|| rest.trim_start())
}

fn unmarked(row: &str) -> &str {
    row.trim().trim_start_matches('│').trim_start()
}

/// The rows of a trust dialog from its first path on, as Claude Code wraps
/// them.
struct Rows<'a> {
    rows: Vec<&'a str>,
    /// Wrapped paths carry a bar in front of every row.
    barred: bool,
    /// Columns of a row that was broken inside a name.
    full_width: Option<usize>,
    first_choice: &'a str,
}

impl<'a> Rows<'a> {
    fn under(screen: &'a str, title: Title, first_choice: &'a str) -> Option<Self> {
        let mut rows: Vec<&str> = screen.lines().map(str::trim_end).collect();
        let at = rows
            .iter()
            .rposition(|line| line.trim_start().starts_with(title.text()))?;
        let full_width = rows[..at]
            .iter()
            .rfind(|line| !line.trim().is_empty())
            .filter(|line| is_solid_rule(line))
            .map(|line| line.width() - 1);
        let start = rows[at + 1..]
            .iter()
            .position(|line| unmarked(line).starts_with('/'))?;
        rows.drain(..at + 1 + start);
        Some(Self {
            barred: rows[0].trim_start().starts_with('│'),
            rows,
            full_width,
            first_choice,
        })
    }

    /// Row `at` without its indent and bar.
    fn text(&self, at: usize) -> Option<String> {
        let row = self.rows.get(at)?.trim();
        let text = if self.barred { unmarked(row) } else { row };
        Some(text.to_owned())
    }

    /// The text of row `at`, when it still belongs to the paths.
    fn continuation(&self, at: usize) -> Option<String> {
        let row = self.rows.get(at)?.trim();
        let ends = if self.barred {
            !row.starts_with('│')
        } else {
            row.is_empty()
                || row == self.first_choice
                || row.starts_with("Files here can run code")
                || row.starts_with("Quick safety check")
        };
        (!ends).then(|| self.text(at)).flatten()
    }

    /// The path that starts with `head` on row `at`, up to the first row that
    /// `stops` it or is not part of the paths, and that row's index.
    fn path(&self, mut at: usize, head: String, stops: impl Fn(&str) -> bool) -> (String, usize) {
        let mut path = head;
        while let Some(next) = self.continuation(at + 1).filter(|next| !stops(next)) {
            if let Some(separator) = self.separator(self.rows[at], &next) {
                path.push(separator);
            }
            path.push_str(&next);
            at += 1;
        }
        (path, at + 1)
    }

    /// What the wrapping dropped between row `above` and `next`. A newline
    /// marks a break that cannot be told apart.
    fn separator(&self, above: &str, next: &str) -> Option<char> {
        let next_starts_wide = next.chars().next().and_then(UnicodeWidthChar::width) == Some(2);
        match self.full_width {
            Some(full) if above.width() >= full => None,
            Some(full) if above.width() + 1 == full && next_starts_wide => Some('\n'),
            Some(_) => Some(' '),
            None => Some('\n'),
        }
    }
}
