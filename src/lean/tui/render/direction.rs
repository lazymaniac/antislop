//! One bottom dock for direction, editing, questions and contextual actions.
use super::super::decision_queue::{HeadKeys, QueueId, Subject};
use super::super::input_owner::{InputKind, InputOwner, Mode};
use super::super::sanitize::sanitize_bounded;
use super::super::*;
use crate::lean::daemon::SessionActionResult;
use unicode_width::UnicodeWidthStr;

mod offer;

/// What a click on one dock row does. The dock renders only the head of the
/// decision queue, so an option row either raises an option as the one to
/// confirm ([`Action::Highlight`], which posts nothing) or confirms the option
/// the dock already highlights.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(in crate::lean::tui) enum Action {
    /// Raise this head option as the one to confirm; posts nothing.
    Highlight(usize),
    /// Confirm the raised head option: an interview answer, an approval choice
    /// or a session completion action. Every queued decision is asked as a
    /// question, so confirming an option is always the answer to it.
    Answer(usize),
    /// Expand the question's own answer surface; also its wheel-scroll target.
    Review,
    /// Open the proposed plan for review.
    Plan,
}

/// Every queued decision reaches the user as a question from the orchestrator,
/// whichever kind of decision it happens to be.
const HEAD_LABEL: &str = "orchestrator question";
/// Stands in for [`HEAD_LABEL`] on a row too narrow to carry the whole label.
const HEAD_MARKER: &str = "?";
/// Rows the dock keeps for a queued decision: the head line, its detail and
/// the raised option, which is the pair a confirm needs.
const HEAD_ROWS: u16 = 3;
/// Rows an expanded question form needs before its own padding is worth it;
/// below this it paints compact, because padding would erase the only option.
const FORM_ROWS: u16 = 5;
/// The narrowest terminal whose option rows still carry their number.
const NUMBERED_COLUMNS: u16 = 20;
/// Stands in for an option label no decision offers, so the head line never
/// reads as a dangling separator.
const NO_OPTION: &str = "nothing to confirm";

fn editing(app: &App) -> bool {
    app.interview_visible()
        || (app.input_owner(InputKind::Key) != InputOwner::Decision
            && (app.navigation.focus == NavigationFocus::Composer
                || app.details.as_ref().is_some_and(|details| details.editing)))
}

/// Whether an editor or the plan review owns the dock's rows, so [`draw`] and
/// [`keybar`] leave them to that surface.
fn claimed(app: &App) -> bool {
    app.editor.is_some()
        || app.flow_editor.is_some()
        || app.plan_view.is_some()
        || app.review_visible()
}

/// One run of the text the dock paints, tagged with who wrote it.
///
/// The dock writes its own separators and labels; a CLI, the orchestrator or
/// the daemon writes everything else. Only what the dock wrote may be polished
/// to the terminal's glyph set, because the command a user is asked to approve
/// has to read exactly as it arrived.
#[derive(Clone)]
struct Text {
    text: String,
    /// Whether this surface wrote these bytes.
    ours: bool,
}

impl Text {
    /// Separators and labels this surface wrote.
    fn chrome(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            ours: true,
        }
    }

    /// Words a CLI, the orchestrator or the daemon supplied.
    fn verbatim(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            ours: false,
        }
    }

    /// Whether a run has anything to show.
    fn filled(&self) -> bool {
        !self.text.is_empty()
    }
}

/// The bytes a row or the head line shows: every run sanitized to visible
/// characters and no further than the row can show, however long a CLI made
/// it, and re-lettered for an ascii terminal only where the dock wrote it.
fn painted(text: &[Text], width: usize, theme: &Theme) -> String {
    text.iter()
        .map(|run| {
            let visible = sanitize_bounded(&run.text, width.max(1).saturating_mul(64));
            if run.ours {
                theme.chrome(&visible)
            } else {
                visible
            }
        })
        .collect()
}

/// One dock row of the queue head.
struct Row {
    /// What the row says, in the runs it was built from. Sanitized and cut only
    /// when painted, so the height a decision needs never depends on what the
    /// terminal's width happens to be.
    label: Vec<Text>,
    /// What a click takes, or `None` for a row that only informs.
    action: Option<Action>,
    /// How the row reads.
    mark: Mark,
}

/// The standing prompt to review a proposed plan. It names its key only while
/// that key reaches it.
fn plan_prompt(keyed: bool) -> Row {
    let label = if keyed {
        "Review plan · p"
    } else {
        "Review plan"
    };
    Row {
        label: vec![Text::chrome(label)],
        action: Some(Action::Plan),
        mark: Mark::Prompt,
    }
}

/// Options are numbered like the ones of an open question, and the digit
/// raises the option it names. A minimum terminal keeps the columns.
fn option_number(index: usize, viewport: Rect) -> Option<String> {
    (viewport.width >= NUMBERED_COLUMNS).then(|| format!("{}. ", index + 1))
}

/// A click on the raised option answers with it; on another one it raises it.
fn option_row(index: usize, label: Vec<Text>, raised: usize, viewport: Rect) -> Row {
    let number = option_number(index, viewport).map(Text::chrome);
    let (mark, action) = if index == raised {
        (Mark::Raised, Action::Answer(index))
    } else {
        (Mark::Option, Action::Highlight(index))
    };
    Row {
        label: number.into_iter().chain(label).collect(),
        action: Some(action),
        mark,
    }
}

/// What one queued decision offers the dock to paint.
struct Offering {
    /// Line naming the decision: the summary a CLI asked about, the question,
    /// or the session work that finished.
    detail: Vec<Text>,
    /// One entry per option: the label the head line shows and the label the
    /// row shows. They differ once a completion reports what it already did.
    options: Vec<(Vec<Text>, Vec<Text>)>,
}

struct Diagnostic {
    card: QueueId,
    operation_id: String,
    heading: Vec<String>,
    selected: Vec<String>,
    reason: Option<&'static str>,
    preferred_rows: u16,
}

enum DeliveryLabel<'a> {
    Uncertain(&'a str),
    Retry {
        action: &'a str,
        hint: Option<&'a str>,
    },
}

impl Diagnostic {
    fn new(
        card: &QueueId,
        operation_id: &str,
        error: &str,
        viewport: Rect,
        label: DeliveryLabel<'_>,
    ) -> Self {
        let width = super::chrome::inset(viewport).width;
        let heading_width = width.saturating_sub(2);
        let wrap = |text: &str| diagnostic_rows(text, heading_width).collect::<Vec<_>>();
        let (heading, selected, reason) = match label {
            DeliveryLabel::Uncertain(action) => {
                let status = "delivery uncertain";
                let combined = format!("{action} · {status}");
                let heading = if combined.width() <= usize::from(heading_width) {
                    vec![combined]
                } else {
                    let mut heading = wrap(action);
                    heading.extend(wrap(status));
                    heading
                };
                let reason = [
                    view::COMPLETION_RETRY_RISK,
                    "Retry may repeat.",
                    "May repeat",
                ]
                .into_iter()
                .find(|reason| reason.width() <= usize::from(heading_width));
                (heading, Vec::new(), reason)
            }
            DeliveryLabel::Retry { action, hint } => {
                let heading = hint.map_or_else(Vec::new, |hint| {
                    wrap(if heading_width < 15 {
                        hint.split_whitespace().next().unwrap_or(hint)
                    } else {
                        hint
                    })
                });
                (heading, wrap(&format!("> Retry {action}")), None)
            }
        };
        let preferred_rows = diagnostic_rows(error, width)
            .take(usize::from(diagnostic_cap(viewport)))
            .count() as u16;
        Self {
            card: card.clone(),
            operation_id: operation_id.to_owned(),
            heading,
            selected,
            reason,
            preferred_rows,
        }
    }

    fn context_height(&self) -> u16 {
        (self.heading.len() + self.selected.len()) as u16
    }

    fn minimum_height(&self) -> u16 {
        self.context_height() + 1
    }
}

#[derive(Default)]
pub(in crate::lean::tui) struct ErrorScroll {
    pub(in crate::lean::tui) area: Rect,
    operation_id: String,
    size: (u16, u16),
    explanation: [Option<&'static str>; 2],
    offset: usize,
    more: bool,
}

impl ErrorScroll {
    pub(in crate::lean::tui) fn step(&mut self, down: bool) -> bool {
        if self.area.is_empty() || (!self.more && self.offset == 0) {
            return false;
        }
        if down && self.more {
            self.offset += 1;
            // Until the next draw, the new window's end is unknown.
            self.more = false;
        } else if !down {
            self.offset = self.offset.saturating_sub(1);
        }
        true
    }
}

/// The queue head as one frame paints it: what its head line states, the rows
/// under it, and which surface owns those rows. A frame builds it once and
/// hands it to every caller that asks about the head, so a long CLI summary is
/// formatted once per draw rather than once per surface that looks.
pub(in crate::lean::tui) struct Head {
    /// 1-based position of this selected decision in the arrival-ordered queue.
    position: usize,
    /// Decisions the dock can put in front of the user, the first of which is
    /// the default head, so the head line reads `position of N`. A dialog still held by the
    /// orchestrator is not in this count: it has no row to show, and only
    /// [`App::decisions_waiting`] reports it, in the header.
    waiting: usize,
    /// Index of the option the dock highlights, and the only one a confirm
    /// posts for.
    raised: usize,
    /// Label of that option, for the head line.
    option: Vec<Text>,
    /// An uncertain action and its status take priority over the queue heading.
    delivery_uncertain: bool,
    diagnostic: Option<Diagnostic>,
    rows: Vec<Row>,
    /// The head is a live question whose own answer surface paints the body
    /// under the head line instead of the option rows built here.
    question_body: bool,
    /// What this head claims of the chat surface's keys, read from the same
    /// state the keyboard applies them from. The hint below names these, so it
    /// can never promise a key the head left with the composer, and a frame
    /// reads the queue once for the head rather than once per surface that
    /// asks.
    keys: HeadKeys,
    pub(super) confirm_key: (&'static str, KeyCode, KeyModifiers),
    /// The raw failure that keeps this head unanswered, as the daemon wrote it.
    /// The status line shows it ahead of the chat notice, so the reason a retry
    /// is needed is the daemon's own words; resolved with the head itself.
    failure: Option<String>,
    /// The head is the review offer: it has no head line, and a click anywhere
    /// on it reaches it.
    offer: bool,
}

/// The row that offers a typed reply instead of one of the question's options.
const OWN_ANSWER_ROW: &str = "Other / own answer…";

impl Head {
    /// What this head claims of the chat surface's keys, for a surface that
    /// keeps a key row of its own: that row names the rule the queue applies so
    /// it can never promise a key the head answers with.
    pub(super) fn claimed_keys(&self) -> HeadKeys {
        self.keys
    }

    /// The queue head as this frame paints it: a detail row naming the
    /// decision, then one row per option with the highlighted option carrying
    /// the confirm action and every other option a raise. `None` while nothing
    /// is queued.
    pub(in crate::lean::tui) fn docked(app: &App) -> Option<Self> {
        let (head, position, waiting) = app.selected_decision_slot()?;
        if let Subject::Offer(offered) = head.subject {
            return offer::head(app, offered, position);
        }
        let head = &head;
        let failures: Vec<_> = app.completion_delivery_failures(&head.id).collect();
        if let Some(&(attempt, error)) = failures
            .iter()
            .find(|(attempt, _)| attempt.delivery_uncertain)
        {
            return Some(Self {
                position,
                waiting,
                raised: 0,
                option: vec![Text::chrome(format!(
                    "{} · delivery uncertain",
                    view::session_action_name(attempt.action)
                ))],
                delivery_uncertain: true,
                diagnostic: Some(Diagnostic::new(
                    &head.id,
                    &attempt.operation_id,
                    error,
                    app.terminal_area,
                    DeliveryLabel::Uncertain(view::session_action_name(attempt.action)),
                )),
                rows: Vec::new(),
                question_body: false,
                keys: app.head_keys(true),
                confirm_key: ("waiting for history", KeyCode::Enter, KeyModifiers::NONE),
                failure: None,
                offer: false,
            });
        }
        let retry_error = |action: &view::CompletionActionState| {
            let Some(SessionActionResult::Failed { details }) = &action.result else {
                return None;
            };
            failures.iter().find_map(|&(attempt, error)| {
                (attempt.action == action.kind && error == details.as_str()).then_some(error)
            })
        };
        let raised = app.head_option(head);
        let keys = app.head_keys(false);
        let retry = app.completion_retry(&head.id, raised);
        let needs_retry_arm = retry.is_some_and(|item| !item.retry_armed);
        let retry_hint = retry
            .filter(|_| keys.confirm || app.workbench_completion_holds_retry_keys())
            .map(|_| {
                if needs_retry_arm {
                    "Alt+R then Enter to retry".to_owned()
                } else if app.enter_held() {
                    let unbreakable_keys = format!("{}→Enter", raised + 1);
                    format!("{unbreakable_keys} to retry")
                } else {
                    "Enter to retry".to_owned()
                }
            });
        let offering = match head.subject {
            Subject::Approval(approval) => Offering {
                detail: vec![
                    Text::verbatim(approval.role.clone()),
                    Text::chrome(" · "),
                    Text::verbatim(approval.summary.clone()),
                ],
                options: approval
                    .options
                    .iter()
                    .map(|(_, label, _)| {
                        let label = Text::verbatim(label.clone());
                        (vec![label.clone()], vec![label])
                    })
                    .collect(),
            },
            Subject::Question(form) => Offering {
                detail: vec![Text::verbatim(form.question.question.clone())],
                options: form
                    .question
                    .options
                    .iter()
                    .map(|choice| {
                        let label = Text::verbatim(choice.label.clone());
                        (vec![label.clone()], vec![label])
                    })
                    .chain(std::iter::once((
                        vec![Text::chrome("own answer")],
                        vec![Text::chrome(OWN_ANSWER_ROW)],
                    )))
                    .collect(),
            },
            Subject::Completion(view::TranscriptCard::Completion {
                branch,
                summary,
                actions,
                ..
            }) => {
                let mut detail = vec![Text::verbatim(summary.clone())];
                if let Some(branch) = branch {
                    detail.extend([Text::chrome(" · "), Text::verbatim(branch.clone())]);
                }
                Offering {
                    detail,
                    options: actions
                        .iter()
                        .enumerate()
                        .map(|(index, action)| {
                            completion_option(action, retry_error(action), index == raised)
                        })
                        .collect(),
                }
            }
            Subject::Completion(_) | Subject::Offer(_) => return None,
        };
        let question_body = match head.subject {
            Subject::Question(form) => app.question_body_is_shown(form),
            _ => false,
        };
        let Offering { detail, options } = offering;
        // A decision that offers nothing still needs a head line that does not
        // read as a dangling separator.
        let option = options
            .get(raised)
            .filter(|(option, _)| option.iter().any(Text::filled))
            .map_or_else(
                || vec![Text::chrome(NO_OPTION)],
                |(option, _)| option.clone(),
            );
        let mut rows: Vec<_> = options
            .into_iter()
            .enumerate()
            .map(|(index, (_, label))| option_row(index, label, raised, app.terminal_area))
            .collect();
        let diagnostic = if let Some(attempt) = retry
            && let Some(SessionActionResult::Failed { details }) = &attempt.result
        {
            rows.remove(raised);
            Some(Diagnostic::new(
                &head.id,
                &attempt.operation_id,
                details,
                app.terminal_area,
                DeliveryLabel::Retry {
                    action: view::session_action_name(attempt.action),
                    hint: retry_hint.as_deref(),
                },
            ))
        } else {
            rows.insert(
                0,
                Row {
                    label: detail,
                    action: None,
                    mark: Mark::Detail,
                },
            );
            None
        };
        Some(Self {
            position,
            waiting,
            raised,
            option,
            delivery_uncertain: false,
            diagnostic,
            rows,
            question_body,
            // What the head claims of the chat keys, and the failure that keeps
            // it waiting: both read here, with the queue already built, so
            // neither the key hint nor the status line asks the queue again.
            keys,
            confirm_key: if needs_retry_arm {
                ("alt+r arm retry", KeyCode::Char('r'), KeyModifiers::ALT)
            } else {
                ENTER_CONFIRM
            },
            failure: match head.subject {
                Subject::Completion(_) => None,
                _ => app.submission(&head.id).error().map(str::to_owned),
            },
            offer: false,
        })
    }
}

/// One completion option: the action's name, and what the daemon has already
/// said about it when it has said anything.
fn completion_option(
    action: &view::CompletionActionState,
    retry_error: Option<&str>,
    raised: bool,
) -> (Vec<Text>, Vec<Text>) {
    let label = view::session_action_name(action.kind);
    if let Some(error) = retry_error {
        let label = Text::chrome(format!("Retry {label}"));
        let mut row = vec![label.clone()];
        if !raised {
            row.extend([Text::chrome(" · "), Text::verbatim(error)]);
        }
        return (vec![label], row);
    }
    let row = match &action.result {
        Some(result) => vec![
            Text::chrome(format!("{label} · ")),
            Text::verbatim(view::session_action_words(result)),
        ],
        None => vec![Text::chrome(label)],
    };
    (vec![Text::chrome(label)], row)
}

/// The dock's one head line: that the orchestrator waits, the head's position
/// in the queue, and the option a confirm sends. The widest form that fits
/// `width` wins, and the result never splits a grapheme cluster.
fn head_line(head: &Head, width: usize, theme: &Theme) -> String {
    // The dock is application chrome: what it writes itself is polished to the
    // terminal's glyph set, and a CLI's words are sanitized and cut but keep
    // their own characters.
    let option = painted(&head.option, width, theme);
    captioned_head_line(
        head.position,
        head.waiting,
        &option,
        width,
        theme,
        head.delivery_uncertain,
    )
}

fn captioned_head_line(
    position: usize,
    waiting: usize,
    option: &str,
    width: usize,
    theme: &Theme,
    prioritize_option: bool,
) -> String {
    for marker in [
        format!("{HEAD_LABEL} · {position} of {waiting} · "),
        format!("{HEAD_MARKER} {position} of {waiting} · "),
        format!("{HEAD_MARKER} {position}/{waiting} "),
    ] {
        let marker = theme.chrome(&marker);
        let room = width.saturating_sub(marker.width());
        if room == 0 || (prioritize_option && option.width() > room) {
            continue;
        }
        let line = format!("{marker}{}", theme.fit(option, room));
        if line.width() <= width {
            return line;
        }
    }
    if prioritize_option {
        return theme.fit(option, width);
    }
    // With no room left for the option, the position is the part that stays:
    // it is what tells the user another decision waits behind this one.
    let position = theme.chrome(&format!("{HEAD_MARKER} {position}/{waiting}"));
    if position.width() <= width {
        return position;
    }
    theme.fit(&theme.chrome(HEAD_MARKER), width)
}

/// The width the dock's rows get: the dock spans the body, so the rows read
/// the same inset the delivery diagnostic takes its headings from, less the
/// padding of one column on each side.
fn dock_row_width(viewport: Rect) -> usize {
    usize::from(super::chrome::inset(viewport).width.saturating_sub(2)).max(1)
}

/// One dock row as the dock has it to show: the label painted to visible
/// characters and wrapped to the width the row gets, so a long question reads
/// in full instead of being cut to its first row. Every row has at least one.
fn wrapped_row(row: &Row, width: usize, theme: &Theme) -> Vec<String> {
    let text = painted(&row.label, width, theme);
    let lines =
        theme::wrapped_rows([text.as_str()], width, theme::Paragraphs::Lines).collect::<Vec<_>>();
    if lines.is_empty() {
        vec![String::new()]
    } else {
        lines
    }
}

fn extension_cap(viewport: Rect) -> u16 {
    // Half the terminal at generous sizes, but never less than the head needs:
    // a queued decision that cannot be read cannot be answered.
    (viewport.height / 2).max(HEAD_ROWS)
}

fn diagnostic_cap(viewport: Rect) -> u16 {
    extension_cap(viewport).max(5)
}

fn extension_height(app: &App, viewport: Rect, head: Option<&Head>, theme: &Theme) -> u16 {
    let cap = extension_cap(viewport);
    if head.is_some_and(|head| head.question_body)
        && let Some(form) = app.live_question()
    {
        let budget = max_interview_height(viewport);
        let keybar = u16::from(budget > 3);
        let body = budget.saturating_sub(question_input_height(app, viewport) + keybar + 1);
        let width = super::chrome::inset(viewport).width;
        return 1 + form.inline_height(width, body < FORM_ROWS, theme).min(body);
    }
    if let Some(head) = head {
        if let Some(diagnostic) = &head.diagnostic {
            let reason_rows = u16::from(diagnostic.reason.is_some());
            let context_rows = diagnostic.context_height()
                + reason_rows
                + if head.delivery_uncertain {
                    1
                } else {
                    head.rows.len() as u16
                };
            return (context_rows + diagnostic.preferred_rows)
                .min(diagnostic_cap(viewport).max(diagnostic.minimum_height() + reason_rows))
                .max(diagnostic.minimum_height());
        }
        // The dock adjusts to what the head has to show: every row wraps to
        // the width it gets, so a long question grows the dock far enough to
        // read in full, bounded by the cap a stray CLI payload cannot breach.
        let width = dock_row_width(viewport);
        let content: u16 = head
            .rows
            .iter()
            .map(|row| wrapped_row(row, width, theme).len() as u16)
            .sum();
        return (u16::from(!head.offer) + content).max(HEAD_ROWS).min(cap);
    }
    // With nothing queued the only standing prompt is the one to review a
    // proposed plan, and it asks for a single row.
    u16::from(app.view.plan_proposed()).min(cap)
}

pub(super) fn max_interview_height(viewport: Rect) -> u16 {
    (u32::from(viewport.height) * 3 / 4) as u16
}

fn question_input_height(app: &App, viewport: Rect) -> u16 {
    // Leave room for the heading, at least one content row and the shortcut
    // bar (when it fits), even with a multiline draft on a short terminal.
    input_height(app, viewport).min(max_interview_height(viewport).saturating_sub(3).max(1))
}

fn input_height(app: &App, viewport: Rect) -> u16 {
    let lines = if app.interview_visible() {
        app.live_question()
            .map_or(1, |form| form.input.text.lines().take(5).count().max(1))
    } else if let Some(details) = app.details.as_ref().filter(|details| details.editing) {
        details
            .drafts
            .borrow()
            .get(&details.composer_key())
            .map_or(1, |draft| draft.input.text.lines().take(5).count().max(1))
    } else {
        app.input.text.lines().take(5).count().max(1)
    };
    if editing(app) {
        lines as u16 + 2
    } else if viewport.height < 20 {
        1
    } else {
        3
    }
}

pub(in crate::lean::tui) fn footer_height(
    app: &App,
    viewport: Rect,
    head: Option<&Head>,
    theme: &Theme,
) -> u16 {
    let extension = extension_height(app, viewport, head, theme);
    if head.is_some_and(|head| head.question_body) {
        let budget = max_interview_height(viewport);
        return (question_input_height(app, viewport) + extension + u16::from(budget > 3))
            .min(budget);
    }
    let input = input_height(app, viewport);
    let budget = if head.is_some() {
        viewport.height
    } else {
        viewport.height.saturating_sub(1).max(1)
    };
    (input + extension + 1).min(budget)
}

/// What a key row calls Enter while a queued decision answers with it. Both the
/// dock's row and the canvas row name that confirm from here, so the two cannot
/// drift apart in wording.
const ENTER_CONFIRM: (&str, KeyCode, KeyModifiers) =
    ("enter confirm", KeyCode::Enter, KeyModifiers::NONE);
const ENTER_ANSWER: (&str, KeyCode, KeyModifiers) =
    ("enter answer", KeyCode::Enter, KeyModifiers::NONE);

/// What key rows call moving between the options of a decision.
/// [`hold_enter`] finds those keys by these labels.
pub(super) const ARROW_CHOICE: &str = "↑ ↓ choice";
const TAB_CHOICES: &str = "tab choices";
const TAB_CHOICE: &str = "tab choice";
const CHOICE_LABELS: [&str; 3] = [ARROW_CHOICE, TAB_CHOICES, TAB_CHOICE];

pub(super) fn hold_enter(
    app: &App,
    claim: HeadKeys,
    keys: &mut Vec<(&str, KeyCode, KeyModifiers)>,
    width: u16,
) {
    if !app.enter_held() {
        return;
    }
    let confirms = keys
        .iter()
        .any(|key| *key == ENTER_CONFIRM || *key == ENTER_ANSWER);
    let selects = confirms && (app.interview_visible() || claim.selection);
    keys.retain(|key| {
        let plain_enter = (key.1, key.2) == (KeyCode::Enter, KeyModifiers::NONE);
        !(plain_enter || selects && CHOICE_LABELS.contains(&key.0))
    });
    if !selects {
        return;
    }
    let digits_type_text = app.interview_visible()
        && app
            .live_question()
            .is_some_and(|form| form.selected == form.question.options.len());
    let full = if digits_type_text {
        "↑/↓ or type, then Enter"
    } else {
        "↑/↓ or 1-9, then Enter"
    };
    let label = [full, "↑↓ → Enter"]
        .into_iter()
        .find(|label| label.width() <= usize::from(width))
        .unwrap_or("↑↓→Enter");
    let highlight_only_key = KeyCode::Down;
    keys.insert(0, (label, highlight_only_key, KeyModifiers::NONE));
}

pub(super) fn keybar(
    app: &mut App,
    frame: &mut Frame,
    area: Rect,
    theme: &Theme,
    head: Option<&Head>,
) -> bool {
    if claimed(app) {
        // The editor keeps the dock's rows and Enter, so the queue has to show
        // on the one row the editor leaves free. Its keys still work; only
        // their labels give that row to the queued head.
        if let Some(head) = head {
            paint_head_line(frame, area, head, theme);
            return true;
        }
    }
    let room = super::clear_of_mode_badge(area, frame.area()).width;
    if app.input_owner(InputKind::Key) == InputOwner::Decision
        && let Some(head) = head
    {
        let mut keys = vec![
            (ARROW_CHOICE, KeyCode::Down, KeyModifiers::NONE),
            head.confirm_key,
            ("esc back", KeyCode::Esc, KeyModifiers::NONE),
            (": actions", KeyCode::Char(':'), KeyModifiers::NONE),
            ("? help", KeyCode::Char('?'), KeyModifiers::NONE),
            ("i type", KeyCode::Char('i'), KeyModifiers::NONE),
        ];
        hold_enter(app, head.keys, &mut keys, room);
        super::chrome::keybar(app, frame, area, &keys, theme);
        return true;
    }
    if !editing(app) {
        return false;
    }
    let claim = head.map_or(HeadKeys::NONE, |head| head.keys);
    let mut keys = if app.interview_visible() {
        let mut keys = vec![
            ENTER_ANSWER,
            (TAB_CHOICES, KeyCode::Tab, KeyModifiers::NONE),
            ("PgDn review", KeyCode::PageDown, KeyModifiers::NONE),
            ("esc back", KeyCode::Esc, KeyModifiers::NONE),
        ];
        if app.mode() == Mode::Navigation {
            keys.push((": actions", KeyCode::Char(':'), KeyModifiers::NONE));
            keys.push(("? help", KeyCode::Char('?'), KeyModifiers::NONE));
            keys.push(("i type", KeyCode::Char('i'), KeyModifiers::NONE));
        }
        keys
    } else if claim.confirm {
        // A queued decision holds Enter, which it does only while the composer
        // is empty, so the hint says what the keys do now rather than
        // promising a send. It names the send chord this terminal reports:
        // Ctrl+Enter where that differs from Enter, else Ctrl+S.
        let send = if app.enhanced_keyboard {
            ("ctrl enter send", KeyCode::Enter, KeyModifiers::CONTROL)
        } else {
            ("ctrl s send", KeyCode::Char('s'), KeyModifiers::CONTROL)
        };
        // An uncertain completion offers no option to move to, so the hint
        // names the newline rather than promise a Tab the head does not take.
        let choice = if claim.selection {
            (TAB_CHOICE, KeyCode::Tab, KeyModifiers::NONE)
        } else {
            ("alt enter newline", KeyCode::Enter, KeyModifiers::ALT)
        };
        vec![
            head.map_or(ENTER_CONFIRM, |head| head.confirm_key),
            send,
            choice,
            ("esc back", KeyCode::Esc, KeyModifiers::NONE),
        ]
    } else {
        let mut keys = vec![
            ("enter send", KeyCode::Enter, KeyModifiers::NONE),
            ("alt enter newline", KeyCode::Enter, KeyModifiers::ALT),
            (
                "ctrl r recipient",
                KeyCode::Char('r'),
                KeyModifiers::CONTROL,
            ),
            ("ctrl t mode", KeyCode::Char('t'), KeyModifiers::CONTROL),
            ("esc back", KeyCode::Esc, KeyModifiers::NONE),
        ];
        if app.offer_takes_tab() {
            keys.insert(0, ("tab offer", KeyCode::Tab, KeyModifiers::NONE));
        }
        keys
    };
    hold_enter(app, claim, &mut keys, room);
    super::chrome::keybar(app, frame, area, &keys, theme);
    true
}

/// Write the queue's head line across one row of a surface that owns the
/// dock's rows. Such a surface has no dock of its own to draw, so this row is
/// the only sign a decision waits while it is open.
pub(super) fn paint_head_line(frame: &mut Frame, area: Rect, head: &Head, theme: &Theme) {
    let area = super::clear_of_mode_badge(area, frame.area());
    let line = head_line(head, usize::from(area.width), theme);
    let width = line.width().min(usize::from(area.width));
    frame.render_widget(
        Paragraph::new(line).style(theme.decision()),
        Rect::new(area.x, area.y, width as u16, 1),
    );
}

/// Split the area a full-frame surface was given into the rows it may use and
/// the last row, which stays the dock's for [`head_line`]. `queued` is whether
/// a decision waits: with none the surface keeps every row and the returned row
/// is empty. [`keybar`] writes that row, and names no keys while a surface
/// claims the dock, so the head is all the user gets there.
pub(in crate::lean::tui) fn reserve_head_row(area: Rect, queued: bool) -> (Rect, Rect) {
    let keep = u16::from(queued && area.height > 1);
    (
        Rect {
            height: area.height - keep,
            ..area
        },
        Rect {
            x: area.x,
            y: area.bottom() - keep,
            width: area.width,
            height: keep,
        },
    )
}

pub(super) fn dock_areas(area: Rect, head: Option<&Head>) -> (Rect, Rect) {
    // At minimum size, the generic shortcuts yield to the delivery context and
    // the first line of the daemon error.
    let keybar = !head.is_some_and(|head| head.question_body && area.height <= 3)
        && head
            .and_then(|head| head.diagnostic.as_ref())
            .is_none_or(|diagnostic| diagnostic.minimum_height() + 1 < area.height);
    reserve_head_row(area, keybar)
}

fn paint_over_head_line(frame: &mut Frame, extension: Rect, text: &str, theme: &Theme) {
    let row = Rect::new(extension.x, extension.y, extension.width, 1);
    frame.render_widget(Clear, row);
    frame.render_widget(
        Paragraph::new(theme.fit(&theme.chrome(text), usize::from(row.width))).style(theme.error()),
        row,
    );
}

pub(super) fn draw(app: &mut App, frame: &mut Frame, theme: &Theme, head: Option<&Head>) {
    if claimed(app) || app.direction_area.is_empty() {
        return;
    }
    let area = app.direction_area;
    // Keep an input row whenever the delivery context and an error row fit.
    let input = u16::from(
        head.and_then(|head| head.diagnostic.as_ref())
            .is_none_or(|diagnostic| diagnostic.minimum_height() < area.height),
    );
    let extra =
        extension_height(app, frame.area(), head, theme).min(area.height.saturating_sub(input));
    let [extension, input_area] =
        Layout::vertical([Constraint::Length(extra), Constraint::Min(input)]).areas(area);
    draw_extension(app, frame, extension, head, theme);
    let history_wait = app.question_history_wait();
    let status_row_missing = input_area.height < 3;
    if let Some(wait) = history_wait
        && status_row_missing
        && !extension.is_empty()
    {
        paint_over_head_line(frame, extension, wait, theme);
    }
    if input_area.is_empty() {
        return;
    }
    if !editing(app) {
        let failure = head
            .and_then(|head| head.failure.as_deref())
            .or(history_wait)
            .or(app.notice.as_deref());
        let prompt_only = failure.is_none();
        super::chrome::direction(
            frame,
            input_area,
            matches!(app.navigation.target, WorkbenchTarget::Session)
                || app.navigation.screen == Screen::Graph,
            failure,
            theme,
        );
        app.composer_opener = Some(input_area);
        if prompt_only {
            super::chrome::keep_attention_mark(frame, app, input_area, theme);
        }
        return;
    }
    let answering = app.interview_visible();
    let agent = !answering && app.details.as_ref().is_some_and(|details| details.editing);
    let session = !agent && !answering;
    let meta = u16::from(input_area.height >= 3);
    let inner = Rect::new(
        input_area.x + u16::from(input_area.width >= 6) * 2,
        input_area.y + meta,
        input_area
            .width
            .saturating_sub(u16::from(input_area.width >= 6) * 4),
        input_area.height.saturating_sub(meta),
    );
    let inner = super::clear_of_mode_badge(inner, frame.area());
    if inner.is_empty() {
        return;
    }
    app.direction_input_area = inner;
    let wrap_width = usize::from(inner.width.saturating_sub(1)).max(1);
    let (input, recipient, mode, status) = if answering {
        let form = app.live_question().unwrap();
        (
            form.input.clone(),
            "Answer to antislop".to_owned(),
            String::new(),
            form.error.clone().unwrap_or_else(|| {
                if let Some(wait) = history_wait {
                    wait.into()
                } else if form.sending {
                    "Sending answer…".into()
                } else {
                    "Tab choices · type your own answer".into()
                }
            }),
        )
    } else if agent {
        let details = app.details.as_mut().unwrap();
        details.input_width[details.active_panel] = wrap_width;
        let key = details.composer_key();
        let composer = details
            .drafts
            .borrow()
            .get(&key)
            .cloned()
            .unwrap_or_default();
        (
            composer.input,
            composer.address.unwrap_or(key.1),
            composer.mode.name().to_owned(),
            composer.error.or(composer.delivery).unwrap_or_default(),
        )
    } else {
        app.input_width = wrap_width;
        let recipient = app
            .input
            .text
            .strip_prefix('@')
            .and_then(|rest| {
                rest.split_once(char::is_whitespace)
                    .map(|(recipient, _)| recipient)
            })
            .unwrap_or(ORCHESTRATOR)
            .to_owned();
        let images = app
            .image_drafts
            .get(&app.active_conversation_key())
            .map_or(0, Vec::len);
        // A failure that keeps the queue head unanswered outranks the chat
        // notice: the dock is asking the user to answer that decision, so it
        // says why the last answer did not land. The head carries it already,
        // resolved with the queue this frame read.
        let status = head
            .and_then(|head| head.failure.clone())
            .or_else(|| app.failed_send.clone())
            .or_else(|| history_wait.map(str::to_owned))
            .or_else(|| app.notice.clone())
            .unwrap_or_else(|| {
                if images > 0 {
                    format!("{images} images attached")
                } else {
                    String::new()
                }
            });
        (
            app.input.clone(),
            recipient,
            app.navigation.session_delivery.name().to_owned(),
            status,
        )
    };
    let fill = if answering {
        theme.raised()
    } else {
        theme.focus_surface()
    };
    frame.render_widget(Block::default().style(fill), input_area);
    let direct = session
        && app
            .input
            .text
            .trim()
            .strip_prefix("/direct")
            .is_some_and(|rest| rest.is_empty() || rest.starts_with(char::is_whitespace));
    if meta > 0 {
        let buttons = input_area.width >= 45;
        let held = head.filter(|head| session && head.keys.confirm);
        let confirm = held
            .filter(|head| head.confirm_key == ENTER_CONFIRM && !app.enter_held())
            .map(|_| theme.chrome("↵ confirm"));
        let send_label = theme.chrome(if held.is_some() || app.enter_held() {
            "Send"
        } else {
            "Send ↵"
        });
        let send_width = send_label.width() as u16 + 3;
        let cancel_width = "Cancel".width() as u16 + 1;
        let confirm_width = confirm.as_ref().map_or(0, |hint| hint.width() as u16 + 2);
        let column = confirm_width + send_width + 1 + cancel_width + 2;
        let reserve = if buttons { column + 1 } else { 0 };
        let label = if status.is_empty() {
            let dot = theme.glyphs().dot;
            if direct {
                format!("Direct execution {dot} {}", app.view.rigor_label())
            } else if session {
                format!(
                    "To: {recipient} {dot} {mode} {dot} {}",
                    app.view.rigor_label()
                )
            } else {
                format!("To: {recipient} {dot} {mode}")
            }
        } else {
            status.clone()
        };
        frame.render_widget(
            Paragraph::new(theme.fit(
                &theme.clean(&label),
                usize::from(input_area.width.saturating_sub(4 + reserve)),
            ))
            .style(theme.dim()),
            Rect::new(
                input_area.x + 2,
                input_area.y,
                input_area.width.saturating_sub(4 + reserve),
                1,
            ),
        );
        if buttons {
            let cancel = Rect::new(
                input_area.right() - cancel_width - 2,
                input_area.y,
                cancel_width,
                1,
            );
            let send = Rect::new(cancel.x - 1 - send_width, input_area.y, send_width, 1);
            if let Some(hint) = confirm {
                frame.render_widget(
                    Paragraph::new(hint).style(theme.text()),
                    Rect::new(send.x - confirm_width, input_area.y, confirm_width, 1),
                );
            }
            frame.render_widget(Paragraph::new(send_label).style(theme.accent()), send);
            frame.render_widget(Paragraph::new("Cancel").style(theme.dim()), cancel);
            if app.picker.is_none() && app.help.is_none() {
                app.direction_actions = Some((send, cancel));
            }
        }
    }
    let (column, row) = input.visual_cursor(wrap_width);
    let first = row.saturating_sub(usize::from(inner.height.saturating_sub(1)));
    if session {
        app.input_shown = first;
    }
    let lines = visual_text_lines(&input.text, wrap_width)
        .into_iter()
        .skip(first)
        .take(usize::from(inner.height))
        .map(Line::raw)
        .collect::<Vec<_>>();
    frame.render_widget(Paragraph::new(lines).style(theme.text()), inner);
    if app.picker.is_none() && app.help.is_none() {
        frame.set_cursor_position((
            inner.x + column.min(inner.width.saturating_sub(1)),
            inner.y + (row - first) as u16,
        ));
    }
}

/// How a dock row reads: information the user acts on, a choice they can raise
/// or confirm, or a standing prompt that is neither.
#[derive(Clone, Copy)]
enum Mark {
    Detail,
    Raised,
    Option,
    Prompt,
}

/// The prefix a click target's first row carries and how the row reads.
fn row_mark(mark: Mark, theme: &Theme) -> (&'static str, ratatui::style::Style) {
    match mark {
        Mark::Detail => ("  ", theme.dim()),
        Mark::Raised => ("> ", theme.accent()),
        Mark::Option => ("  ", theme.text()),
        Mark::Prompt => ("", theme.accent()),
    }
}

/// Paint one queue-head row and record what a click on it takes. A detail row
/// only informs, so it claims no click.
fn paint_row(app: &mut App, frame: &mut Frame, row: Rect, item: &Row, theme: &Theme) {
    let (prefix, style) = row_mark(item.mark, theme);
    frame.render_widget(
        Paragraph::new(theme.fit(
            &format!(
                "{prefix}{}",
                painted(&item.label, usize::from(row.width), theme)
            ),
            usize::from(row.width),
        ))
        .style(style),
        row,
    );
    if let Some(action) = item.action {
        app.direction_choices.push((row, action));
    }
}

fn draw_extension(
    app: &mut App,
    frame: &mut Frame,
    area: Rect,
    head: Option<&Head>,
    theme: &Theme,
) {
    if area.is_empty() {
        return;
    }
    if head.is_some_and(|head| head.diagnostic.is_some()) {
        frame.render_widget(Clear, area);
    }
    frame.render_widget(Block::default().style(theme.card()), area);
    let head_row = Rect::new(area.x + 1, area.y, area.width.saturating_sub(2), 1);
    let Some(head) = head else {
        // With nothing queued the dock keeps its one standing prompt. While a
        // decision waits, it yields: the head is the only inline surface.
        if app.view.plan_proposed() {
            paint_row(app, frame, head_row, &plan_prompt(true), theme);
        }
        return;
    };
    if let Some(diagnostic) = &head.diagnostic {
        let first = draw_delivery_diagnostic(app, frame, area, head, diagnostic, theme);
        for (y, item) in (first..area.bottom()).zip(&head.rows) {
            paint_row(
                app,
                frame,
                Rect::new(head_row.x, y, head_row.width, 1),
                item,
                theme,
            );
        }
        return;
    }
    let head_line = u16::from(!head.offer);
    if !head.offer {
        paint_head_line(frame, head_row, head, theme);
    }
    let body_area = Rect::new(
        area.x,
        area.y.saturating_add(head_line),
        area.width,
        area.height.saturating_sub(head_line),
    );
    if head.question_body {
        let focused = app.interview_visible();
        let active = app.active_conversation_key();
        if let Some(form) = app.interview_forms.get_mut(&active) {
            let raised = head.raised;
            // The form owns its own padding, which costs two of the rows a
            // minimum terminal can give; below that it paints compact.
            form.draw_inline(
                frame,
                body_area,
                theme,
                body_area.height < FORM_ROWS,
                focused,
            );
            app.direction_choices
                .extend(form.choice_areas.iter().map(|(rect, index)| {
                    (
                        *rect,
                        if *index == raised {
                            Action::Answer(*index)
                        } else {
                            Action::Highlight(*index)
                        },
                    )
                }));
            app.direction_choices.push((body_area, Action::Review));
        }
        return;
    }
    let rows = Rect::new(head_row.x, body_area.y, head_row.width, body_area.height);
    let width = usize::from(rows.width);
    let body_rows = usize::from(rows.height);
    let wrapped: Vec<Vec<String>> = head
        .rows
        .iter()
        .map(|item| wrapped_row(item, width, theme))
        .collect();
    let total: usize = wrapped.iter().map(|lines| lines.len()).sum();
    // A row wraps to the rows the content asks for, so a long question reads
    // in full. When the body is too small for all of it, the detail row gives
    // its rows to the options, so the raised option a confirm needs never
    // leaves the screen for a wrapped question.
    let budgets: Vec<usize> = if total <= body_rows {
        wrapped.iter().map(|lines| lines.len()).collect()
    } else {
        let options = head
            .rows
            .iter()
            .filter(|item| item.action.is_some())
            .count();
        let detail = body_rows.saturating_sub(options).max(1);
        head.rows
            .iter()
            .zip(&wrapped)
            .map(|(item, lines)| {
                if item.action.is_none() {
                    detail.min(lines.len())
                } else {
                    1
                }
            })
            .collect()
    };
    let mut y = rows.y;
    for ((item, lines), budget) in head.rows.iter().zip(wrapped).zip(budgets) {
        if y >= rows.bottom() {
            break;
        }
        let height = budget.min(usize::from(rows.bottom() - y)) as u16;
        let mut lines = lines;
        let truncated = lines.len() > usize::from(height);
        if truncated && height > 0 {
            // Mark the cut with a cue, so more content is visibly there.
            lines.truncate(usize::from(height));
            let cue = if theme.ascii { "..." } else { "…" };
            let last = lines.len() - 1;
            lines[last] = format!(
                "{}{cue}",
                theme.fit(&lines[last], width.saturating_sub(cue.width()))
            );
        } else if truncated {
            lines.clear();
        }
        let (prefix, style) = row_mark(item.mark, theme);
        for (offset, line) in lines.iter().enumerate() {
            let text = if offset == 0 {
                format!("{prefix}{line}")
            } else {
                format!("{}{line}", " ".repeat(prefix.width()))
            };
            frame.render_widget(
                Paragraph::new(theme.fit(&text, width)).style(style),
                Rect::new(rows.x, y + offset as u16, rows.width, 1),
            );
        }
        if let Some(action) = item.action {
            app.direction_choices
                .push((Rect::new(rows.x, y, rows.width, height), action));
        }
        y += height;
    }
    // Listed after the option rows, which a click reaches first.
    if head.offer {
        app.direction_choices
            .push((area, Action::Highlight(head.raised)));
    }
}

fn draw_delivery_diagnostic(
    app: &mut App,
    frame: &mut Frame,
    area: Rect,
    head: &Head,
    diagnostic: &Diagnostic,
    theme: &Theme,
) -> u16 {
    let context = area.inner(ratatui::layout::Margin::new(1, 0));
    let mut y = context.y;
    let context_end = context.bottom().saturating_sub(1);
    for line in &diagnostic.heading {
        if y >= context_end {
            break;
        }
        let mut line = theme.chrome(line);
        if diagnostic.heading.len() == 1 {
            line = captioned_head_line(
                head.position,
                head.waiting,
                &line,
                usize::from(context.width),
                theme,
                true,
            );
        }
        frame.render_widget(
            Paragraph::new(line).style(theme.decision()),
            Rect::new(context.x, y, context.width, 1),
        );
        y += 1;
    }
    for line in &diagnostic.selected {
        if y >= context_end {
            break;
        }
        let row = Rect::new(context.x, y, context.width, 1);
        frame.render_widget(Paragraph::new(line.as_str()).style(theme.accent()), row);
        app.direction_choices
            .push((row, Action::Answer(head.raised)));
        y += 1;
    }
    let reason = diagnostic.reason.filter(|_| y < context_end);
    if let Some(reason) = reason {
        frame.render_widget(
            Paragraph::new(reason).style(theme.dim()),
            Rect::new(context.x, y, context.width, 1),
        );
        y += 1;
    }
    let body = Rect::new(area.x, y, area.width, area.bottom() - y);
    let width = usize::from(body.width);
    const SHORT_WAIT: &str = "Waiting for history.";
    // With one text row and a scroll cue, keep the explanation readable in
    // one scroll position when the shorter wording fits.
    let wait = if body.height == 2
        && (SHORT_WAIT.width()..view::COMPLETION_DELIVERY_WAIT.width()).contains(&width)
    {
        SHORT_WAIT
    } else {
        view::COMPLETION_DELIVERY_WAIT
    };
    let explanation = [
        head.delivery_uncertain.then_some(wait),
        (head.delivery_uncertain && reason.is_none()).then_some(view::COMPLETION_RETRY_RISK),
    ];
    y + draw_diagnostic(app, frame, theme, diagnostic, body, explanation)
}

fn diagnostic_rows(error: &str, width: u16) -> impl Iterator<Item = String> + '_ {
    theme::wrapped_rows([error], usize::from(width), theme::Paragraphs::Lines)
}

fn draw_diagnostic(
    app: &mut App,
    frame: &mut Frame,
    theme: &Theme,
    diagnostic: &Diagnostic,
    area: Rect,
    explanation: [Option<&'static str>; 2],
) -> u16 {
    let area = super::clear_of_mode_badge(area, frame.area());
    if area.is_empty() {
        return 0;
    }
    let size = (area.width, area.height);
    let scroll = &app.completion_error_scroll;
    let offset = if scroll.operation_id == diagnostic.operation_id
        && scroll.size == size
        && scroll.explanation == explanation
    {
        scroll.offset
    } else {
        0
    };
    let Some((_, error)) = app
        .completion_delivery_failures(&diagnostic.card)
        .find(|(attempt, _)| attempt.operation_id == diagnostic.operation_id)
    else {
        return 0;
    };
    let rows = |width| {
        let explanation = explanation
            .into_iter()
            .flatten()
            .flat_map(move |line| diagnostic_rows(line, width))
            .map(|row| (row, theme.dim()));
        diagnostic_rows(error, width)
            .map(|row| (row, theme.error()))
            .chain(explanation)
    };
    // Keep wrapping stable while scrolling. The wrapper can yield a wider
    // row for an indivisible grapheme, so let that row borrow cue columns.
    let cues = if theme.ascii {
        ["Alt+^/v", "Alt^v", "^/v"]
    } else {
        ["Alt+↑/↓", "Alt↑↓", "↑/↓"]
    };
    let cue = cues
        .into_iter()
        .find(|cue| usize::from(area.width) >= cue.width() + 5);
    let hint_width = cue.map_or(0, |cue| cue.width() as u16);
    let inline_hint = area.height == 1 && cue.is_some() && rows(area.width).nth(1).is_some();
    let wrap_width = area.width - if inline_hint { hint_width + 1 } else { 0 };
    let (mut visible, more) = {
        let mut rows = rows(wrap_width).skip(offset);
        let visible: Vec<_> = rows.by_ref().take(usize::from(area.height)).collect();
        (visible, rows.next().is_some())
    };
    let scrolling = more || offset != 0;
    let hint = scrolling && area.height > 1;
    let more = more || (hint && visible.len() == usize::from(area.height));
    if hint {
        visible.truncate(usize::from(area.height - 1));
    }
    let used = visible.len() as u16 + u16::from(hint);
    let width = usize::from(area.width);
    for (y, (line, style)) in (area.y..).zip(visible) {
        let line = line.trim_end_matches(' ');
        // A hanging indent can take columns away from a wide grapheme.
        let line_width = line.width();
        let (line, line_width) = if line_width > width {
            let line = line.trim_start_matches(' ');
            (line, line.width())
        } else {
            (line, line_width)
        };
        let mut row = Rect::new(area.x, y, area.width, 1);
        let room = width.saturating_sub(line_width);
        if inline_hint && let Some(cue) = cues.into_iter().find(|cue| cue.width() <= room) {
            let columns = cue.width() as u16;
            row.width -= columns;
            frame.render_widget(
                Paragraph::new(cue).style(theme.dim()),
                Rect::new(row.right(), y, columns, 1),
            );
        }
        frame.render_widget(Paragraph::new(line).style(style), row);
    }
    if hint {
        let text = if area.width >= 21 {
            theme.chrome("Alt+↑/↓ scroll error")
        } else if theme.ascii {
            "Alt+arrows".into()
        } else {
            "Alt+↑/↓".into()
        };
        frame.render_widget(
            Paragraph::new(text).style(theme.dim()),
            Rect::new(area.x, area.y + used - 1, area.width, 1),
        );
    }
    app.completion_error_scroll = ErrorScroll {
        area: Rect::new(area.x, area.y, area.width, used),
        operation_id: diagnostic.operation_id.clone(),
        size,
        explanation,
        offset,
        more,
    };
    used
}

#[cfg(test)]
mod tests;
