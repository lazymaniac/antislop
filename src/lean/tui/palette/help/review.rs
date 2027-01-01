//! The keys of the code review screen.

const SCREEN: &[&str] = &[
    "Code review screen",
    "↑/↓              previous / next field, or entry of the list below a field",
    "Tab / Shift+Tab  next / previous field, past that list",
    "←/→              change the kind of scope or a choice; move in a text field",
    "Type             search the paths, names, commits, branches and tags to choose from",
    "Enter            take the chosen entry; check the scope; press again to start",
    "Looks for        quality, security with dependencies, or both",
    "PgUp/PgDn        scroll",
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
    "Tap or click     choose a finding, again to open it; [ ] marks; a hint is a button",
];

const COVERAGE: &[&str] = &[
    "Coverage:",
    "g / z            group by check or file / fold",
    "f / /            filter by state / by text",
    "Enter            open a file; findings of a failed check; else the whole reason",
    "i                the whole reason of any row, a failed one too",
];

const FIX: &[&str] = &[
    "Fix:",
    "Space            mark or unmark a finding, also one that failed again or was left",
    "Enter            on the button create the fix plan; on a finding open the detail",
    "                 with nothing marked: mark all findings of a severity and worse",
    "t                choose the optional agents, for this fix only",
    "a                in rounds: who approves the plans, you or their reviewer",
    "x                start no further round; the fix that runs goes on",
    "p                show the plan and work of the fix under the cursor, or of the newest",
    "r                read again after a failed read",
    "Esc              close the detail",
    "Ctrl+X / Ctrl+R  any tab: stop the review / continue what is missing, recheck a fix",
];

const ANYWHERE: &[&str] = &[
    "+ / -            more / fewer reviewers at a time, also while the review runs",
    "s                report findings of low severity too, or not",
    "n                choose the scope of a new review",
    "Esc              back one level, then hide the screen",
    "Outside a text field:",
    ":                command palette",
    "o                switch session",
    "J                what needs you; Ctrl+G also from a text field",
    "?                help",
    "Ctrl+C           quit frontend; daemon work continues",
];

pub(super) fn lines() -> Vec<String> {
    let parts = [SCREEN, FINDINGS, COVERAGE, FIX, ANYWHERE];
    parts.concat().into_iter().map(str::to_owned).collect()
}

#[cfg(test)]
mod tests;
