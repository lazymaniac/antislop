//! The keys of the code review screen.

const SCREEN: &[&str] = &[
    "Code review screen",
    "Tab / Shift+Tab  next / previous field",
    "←/→              change the kind of scope; move in a text field",
    "Enter            check the scope; press again to start the review",
    "↑/↓, PgUp/PgDn   scroll",
    "1 / 2 / 3        Findings / Coverage / Fix",
];

const FINDINGS: &[&str] = &[
    "Findings:",
    "Space            mark a finding or a group",
    "a                mark or unmark all shown",
    "g / z            group by check or file / fold",
    "f / /            filter menu / filter by text",
    "r                read again after a failed read",
    "Enter, Tab       open the detail / change sides",
    "←/→, Esc         next finding / back to the list",
    "Ctrl+Y           copy the selection or the finding",
];

const COVERAGE: &[&str] = &[
    "Coverage:",
    "g / z            group by check or file / fold",
    "f / /            filter by state / by text",
    "Enter            open a file; findings of a failed check; else the whole reason",
    "i                the whole reason of any row, a failed one too",
    "Ctrl+X / Ctrl+R  stop the review / continue what is missing",
];

const ANYWHERE: &[&str] = &[
    "n                choose the scope of a new review",
    "Esc              back one level, then hide the screen",
    "Outside a text field:",
    ":                command palette",
    "o                switch session",
    "J                what needs you; F9 also from a text field",
    "?                help",
    "Ctrl+C           quit frontend; daemon work continues",
];

pub(super) fn lines() -> Vec<String> {
    let parts = [SCREEN, FINDINGS, COVERAGE, ANYWHERE];
    parts.concat().into_iter().map(str::to_owned).collect()
}
