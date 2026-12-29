//! The checks that every review of written work owes beside its own goal,
//! criteria and risks.

use super::super::*;

/// Stable ids for the hygiene obligations appended to independent code
/// reviews. Reserved in authored acceptance criteria so a verdict cannot
/// have two different obligations under one coverage key. H002 is retired:
/// the runtime measures whitespace itself.
pub const HYGIENE_OBLIGATION_IDS: [&str; 10] = [
    "H001", "H003", "H004", "H005", "H006", "H007", "H008", "H009", "H010", "H011",
];

/// The obligation that also binds work without code, since every task writes
/// at least a report.
pub const CONTEXT_CHECK: &str = "H011";

const HYGIENE_OBLIGATION_TEXT: [(&str, &str); 10] = [
    (
        "H001",
        "Minimal imports: inspect the imports themselves, not a report about them; flag an unnecessary fully qualified import and allow one only for a genuine naming conflict or ambiguity; preserving existing style and avoiding unrelated import rewrites do not excuse a style-only qualified import",
    ),
    (
        "H003",
        "Cleanup: no scratch, helper, temporary, log or cache artifact of finished work is left in the commit or, after a task, in the worker checkout; intentional source, tests, fixtures, declared outputs, required project files, and user or baseline files stay",
    ),
    (
        "H004",
        "Comments: code must be clear without them. Flag a comment that says what the code does. Allow a short one that says why the code is unusual: an outside constraint, a workaround, an order that matters. Documentation the project requires is no violation",
    ),
    (
        "H005",
        "Size: the runtime measured this change and its result is given with the changes; do not count again. For each place it lists as over a limit, judge the worker's reason: it is an issue when there is no reason or when a split would make the code clearer. Also flag a function cut into pieces that have no purpose of their own, or lines squeezed together to pass. Without a measurement, only check the added lines of source for spaces or tabs at the end",
    ),
    (
        "H006",
        "Reuse: a function, type, constant or rule must not repeat another one in the repository or in the same change. Search for it by behavior as well as by name, and say in the note what you searched for. The same rule in two places is an issue; code that only looks alike is not",
    ),
    (
        "H007",
        "Structure: each function does one thing at one level of detail. Logic stays apart from storage, network and screen code where the rest of the project keeps them apart",
    ),
    (
        "H008",
        "Hard to misuse: invalid state is ruled out by a type or checked on entry, and only what others need is visible outside. Several adjacent boolean parameters, or calls that work only in an order nothing enforces, are an issue",
    ),
    (
        "H009",
        "Simplicity: no abstraction with a single hypothetical use, no code that nothing uses or reaches, no old version left beside the new one, and no clearly shorter solution with the same behavior",
    ),
    (
        "H010",
        "Readability: names say what the code does in the project's own terms, and a number or text whose meaning its place does not show has a name. Layout and conventions follow the project's written rules, where it has any, and the neighbouring code; when flagging a departure, name the rule or the existing pattern",
    ),
    (
        CONTEXT_CHECK,
        "Context: a reader who knows the field but not this work can follow every text it writes, from a report or document down to a single comment. The text says what it is about, what it is for and what made it necessary. It explains each term and concept before using it, or derives it from ones already explained, and goes from the basics to what builds on them, so that the reader gains a working model to reason with. It is an issue when the reader cannot follow without asking: name the term, purpose, reason or step that is missing or comes too late. One sentence of context can be enough for a comment",
    ),
];

/// Whether an id belongs to the hygiene set.
pub fn is_hygiene_obligation_id(id: &str) -> bool {
    HYGIENE_OBLIGATION_IDS.contains(&id)
}

/// The hygiene obligations, in stable order.
pub fn hygiene_obligations() -> Vec<(String, String)> {
    HYGIENE_OBLIGATION_TEXT
        .iter()
        .map(|(id, text)| ((*id).to_owned(), (*text).to_owned()))
        .collect()
}

/// Whether this is an independent task review that owes the hygiene checks:
/// a `reviewer:` turn for a code-changing task that is not an Options task,
/// an Options owner, an Options-prerequisite dependent, a report-only
/// review, or an integration batch. Other review roles (plain `code-review`,
/// `auditor`, `plan-reviewer`) keep the authored list.
pub fn task_review_applies(task: &TaskContract, role: &str) -> bool {
    role.strip_prefix("reviewer:").is_some()
        && !task.integration_batch
        && !is_report_only_review_task(task)
        && task.changes_code()
        && task.kind != WorkKind::Options
        && task.options_for.is_none()
        && !super::super::worker::has_options_prerequisite(task)
}

/// Whether the reviewer judges texts of the task itself. An integration only
/// brings together what other tasks wrote.
pub(super) fn text_review_applies(task: &TaskContract, role: &str) -> bool {
    role.starts_with("reviewer:") && !task.integration_batch
}
