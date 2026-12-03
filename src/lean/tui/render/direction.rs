//! One bottom dock for direction, editing, questions and contextual actions.
use super::super::decision_queue::{HeadKeys, Subject};
use super::super::sanitize::sanitize_bounded;
use super::super::*;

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
/// Rows a scope-confirmation summary is worth beside its own paragraph, so the
/// user can read what they are confirming without opening another surface.
const SCOPE_SUMMARY_ROWS: u16 = 16;
/// Stands in for an option label no decision offers, so the head line never
/// reads as a dangling separator.
const NO_OPTION: &str = "nothing to confirm";

fn editing(app: &App) -> bool {
    app.interview_visible()
        || app.navigation.focus == NavigationFocus::Composer
        || app.details.as_ref().is_some_and(|details| details.editing)
}

/// Whether an editor or the plan review owns the dock's rows, so [`draw`] and
/// [`keybar`] leave them to that surface.
fn claimed(app: &App) -> bool {
    app.editor.is_some() || app.flow_editor.is_some() || app.plan_view.is_some()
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

/// What one queued decision offers the dock to paint.
struct Offering {
    /// Line naming the decision: the summary a CLI asked about, the question,
    /// or the session work that finished.
    detail: Vec<Text>,
    /// One entry per option: the label the head line shows and the label the
    /// row shows. They differ once a completion reports what it already did.
    options: Vec<(Vec<Text>, Vec<Text>)>,
}

/// The queue head as one frame paints it: what its head line states, the rows
/// under it, and which surface owns those rows. A frame builds it once and
/// hands it to every caller that asks about the head, so a long CLI summary is
/// formatted once per draw rather than once per surface that looks.
pub(in crate::lean::tui) struct Head {
    /// Decisions the dock can put in front of the user, the first of which is
    /// this head, so the head line reads `1 of N`. A dialog still held by the
    /// orchestrator is not in this count: it has no row to show, and only
    /// [`App::decisions_waiting`] reports it, in the header.
    waiting: usize,
    /// Index of the option the dock highlights, and the only one a confirm
    /// posts for.
    raised: usize,
    /// Label of that option, for the head line.
    option: Vec<Text>,
    rows: Vec<Row>,
    /// The head is a live question whose own answer surface paints the body
    /// under the head line instead of the option rows built here.
    question_body: bool,
    /// That answer surface is the scope-confirmation summary, which reproduces
    /// a whole paragraph and so asks for more rows than an option list needs.
    scope_summary: bool,
    /// What this head claims of the chat surface's keys, read from the same
    /// state the keyboard applies them from. The hint below names these, so it
    /// can never promise a key the head left with the composer, and a frame
    /// reads the queue once for the head rather than once per surface that
    /// asks.
    keys: HeadKeys,
    /// The raw failure that keeps this head unanswered, as the daemon wrote it.
    /// The status line shows it ahead of the chat notice, so the reason a retry
    /// is needed is the daemon's own words; resolved with the head itself.
    failure: Option<String>,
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
        let queue = app.decision_queue();
        let head = queue.first()?;
        let raised = app.head_option(head);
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
                    options: actions.iter().map(completion_option).collect(),
                }
            }
            Subject::Completion(_) => return None,
        };
        // A question's expanded form paints the body, and a scope-confirmation
        // summary is one whether or not the form was opened for it. Which of
        // them asks for the rows is the dock's own count; whether the body is
        // shown at all is the one rule the head's PgUp/PgDn page by.
        let scope_summary = matches!(head.subject, Subject::Question(_))
            && app.view.scope_confirmation_summary.is_some();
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
        let rows = std::iter::once(Row {
            label: detail,
            action: None,
            mark: Mark::Detail,
        })
        .chain(options.iter().enumerate().map(|(index, (_, label))| Row {
            label: label.clone(),
            mark: if index == raised {
                Mark::Raised
            } else {
                Mark::Option
            },
            // Every queued decision is asked as a question, so confirming an
            // option is always the answer to it; the rest only raise themselves.
            action: Some(if index == raised {
                Action::Answer(index)
            } else {
                Action::Highlight(index)
            }),
        }))
        .collect();
        Some(Self {
            waiting: queue.len(),
            raised,
            option,
            rows,
            question_body,
            scope_summary,
            // What the head claims of the chat keys, and the failure that keeps
            // it waiting: both read here, with the queue already built, so
            // neither the key hint nor the status line asks the queue again.
            keys: app.head_keys(),
            failure: app.submission(&head.id).error().map(str::to_owned),
        })
    }
}

/// One completion option: the action's name, and what the daemon has already
/// said about it when it has said anything.
fn completion_option(action: &view::CompletionActionState) -> (Vec<Text>, Vec<Text>) {
    let label = view::session_action_name(action.kind);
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
    for marker in [
        format!("{HEAD_LABEL} · 1 of {} · ", head.waiting),
        format!("{HEAD_MARKER} 1 of {} · ", head.waiting),
        format!("{HEAD_MARKER} 1/{} ", head.waiting),
    ] {
        let marker = theme.chrome(&marker);
        let room = width.saturating_sub(unicode_width::UnicodeWidthStr::width(marker.as_str()));
        if room == 0 {
            continue;
        }
        let line = format!("{marker}{}", theme.fit(&option, room));
        if unicode_width::UnicodeWidthStr::width(line.as_str()) <= width {
            return line;
        }
    }
    // With no room left for the option, the position is the part that stays:
    // it is what tells the user another decision waits behind this one.
    let position = theme.chrome(&format!("{HEAD_MARKER} 1/{}", head.waiting));
    if unicode_width::UnicodeWidthStr::width(position.as_str()) <= width {
        return position;
    }
    theme.fit(&theme.chrome(HEAD_MARKER), width)
}

fn extension_height(app: &App, viewport: Rect, head: Option<&Head>) -> u16 {
    // Half the terminal at generous sizes, but never less than the head needs:
    // a queued decision that cannot be read cannot be answered.
    let cap = (viewport.height / 2).max(HEAD_ROWS);
    // An open question's expanded form paints the rows its head lists, so it
    // needs the same room; only the scope-confirmation summary asks for more,
    // because it reproduces a paragraph the head line can only name.
    if head.is_some_and(|head| head.scope_summary) {
        return SCOPE_SUMMARY_ROWS.min(cap);
    }
    if let Some(head) = head {
        return (1 + head.rows.len() as u16).max(HEAD_ROWS).min(cap);
    }
    // With nothing queued the only standing prompt is the one to review a
    // proposed plan, and it asks for a single row.
    u16::from(app.view.plan_proposed()).min(cap)
}

pub(in crate::lean::tui) fn footer_height(app: &App, viewport: Rect, head: Option<&Head>) -> u16 {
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
    let input = if editing(app) {
        lines as u16 + 2
    } else {
        if viewport.height < 20 { 1 } else { 2 }
    };
    // A queued decision may take the whole footer, because `draw_main` sizes
    // the canvas with `Constraint::Min(0)` and an unanswered decision is the
    // one thing the dock must never drop to fit a graph.
    let budget = if head.is_some() {
        viewport.height
    } else {
        viewport.height.saturating_sub(1).max(1)
    };
    (input + extension_height(app, viewport, head) + 1).min(budget)
}

/// What a key row calls Enter while a queued decision answers with it. Both the
/// dock's row and the canvas row name that confirm from here, so the two cannot
/// drift apart in wording.
pub(in crate::lean::tui) const ENTER_CONFIRM: &str = "enter confirm";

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
    if !editing(app) {
        return false;
    }
    let claim = head.map_or(HeadKeys::NONE, |head| head.keys);
    let keys = if app.interview_visible() {
        vec![
            ("enter answer", KeyCode::Enter, KeyModifiers::NONE),
            ("tab choices", KeyCode::Tab, KeyModifiers::NONE),
            ("PgDn review", KeyCode::PageDown, KeyModifiers::NONE),
            ("esc back", KeyCode::Esc, KeyModifiers::NONE),
            ("F1 help", KeyCode::F(1), KeyModifiers::NONE),
        ]
    } else if claim.confirm {
        // A queued decision holds Enter, so the hint says what the keys do now
        // rather than promising a send the head has taken. The send keeps a
        // chord of its own only where the terminal can tell it from Enter;
        // where it cannot, the draft goes with Ctrl+S.
        let send = if app.enhanced_keyboard {
            ("ctrl enter send", KeyCode::Enter, KeyModifiers::CONTROL)
        } else {
            ("ctrl s send", KeyCode::Char('s'), KeyModifiers::CONTROL)
        };
        // The head does not hold every key while a draft is written: the keys
        // that name or move a highlighted option stay with the composer, so the
        // hint names the one the head really has rather than promising a Tab
        // the composer was given.
        let choice = if claim.selection {
            ("tab choice", KeyCode::Tab, KeyModifiers::NONE)
        } else {
            ("alt enter newline", KeyCode::Enter, KeyModifiers::ALT)
        };
        vec![
            (ENTER_CONFIRM, KeyCode::Enter, KeyModifiers::NONE),
            send,
            choice,
            ("esc back", KeyCode::Esc, KeyModifiers::NONE),
            ("F1 help", KeyCode::F(1), KeyModifiers::NONE),
        ]
    } else {
        vec![
            ("enter send", KeyCode::Enter, KeyModifiers::NONE),
            ("alt enter newline", KeyCode::Enter, KeyModifiers::ALT),
            (
                "ctrl r recipient",
                KeyCode::Char('r'),
                KeyModifiers::CONTROL,
            ),
            ("ctrl t mode", KeyCode::Char('t'), KeyModifiers::CONTROL),
            ("esc back", KeyCode::Esc, KeyModifiers::NONE),
            ("F1 help", KeyCode::F(1), KeyModifiers::NONE),
        ]
    };
    super::chrome::keybar(app, frame, area, &keys, theme);
    true
}

/// Write the queue's head line across one row of a surface that owns the
/// dock's rows. Such a surface has no dock of its own to draw, so this row is
/// the only sign a decision waits while it is open.
pub(super) fn paint_head_line(frame: &mut Frame, area: Rect, head: &Head, theme: &Theme) {
    let line = head_line(head, usize::from(area.width), theme);
    let width = unicode_width::UnicodeWidthStr::width(line.as_str()).min(usize::from(area.width));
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

pub(super) fn draw(app: &mut App, frame: &mut Frame, theme: &Theme, head: Option<&Head>) {
    if claimed(app) || app.direction_area.is_empty() {
        return;
    }
    let area = app.direction_area;
    // The dock always keeps its last row for the composer's input, which is
    // where a typed answer is written; every row above it is the head's.
    let extra = extension_height(app, frame.area(), head).min(area.height.saturating_sub(1));
    let [extension, input_area] =
        Layout::vertical([Constraint::Length(extra), Constraint::Min(1)]).areas(area);
    draw_extension(app, frame, extension, head, theme);
    if !editing(app) {
        super::chrome::direction(
            frame,
            input_area,
            if matches!(app.navigation.target, WorkbenchTarget::Session)
                || app.navigation.screen == Screen::Graph
            {
                "session"
            } else {
                "task"
            },
            head.and_then(|head| head.failure.as_deref()),
            theme,
        );
        app.chrome_keys
            .push((input_area, KeyCode::Char('k'), KeyModifiers::CONTROL));
        return;
    }
    let answering = app.interview_visible();
    let agent = !answering && app.details.as_ref().is_some_and(|details| details.editing);
    let meta = u16::from(input_area.height >= 3);
    let inner = Rect::new(
        input_area.x + u16::from(input_area.width >= 6) * 2,
        input_area.y + meta,
        input_area
            .width
            .saturating_sub(u16::from(input_area.width >= 6) * 4),
        input_area.height.saturating_sub(meta),
    );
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
                if form.sending {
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
        let images = app.image_drafts.get(&app.conversation).map_or(0, Vec::len);
        // A failure that keeps the queue head unanswered outranks the chat
        // notice: the dock is asking the user to answer that decision, so it
        // says why the last answer did not land. The head carries it already,
        // resolved with the queue this frame read.
        let status = head
            .and_then(|head| head.failure.clone())
            .or_else(|| app.failed_send.clone())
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
    frame.render_widget(Block::default().style(theme.raised()), input_area);
    if meta > 0 {
        let buttons = input_area.width >= 45;
        let reserve = if buttons { 20 } else { 0 };
        let label = if status.is_empty() {
            format!("To: {recipient} {} {mode}", theme.glyphs().dot)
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
            let send = Rect::new(input_area.right() - 19, input_area.y, 9, 1);
            let cancel = Rect::new(input_area.right() - 9, input_area.y, 7, 1);
            frame.render_widget(
                Paragraph::new(theme.chrome("Send ↵")).style(theme.accent()),
                send,
            );
            frame.render_widget(Paragraph::new("Cancel").style(theme.dim()), cancel);
            if app.picker.is_none() && app.help.is_none() {
                app.direction_actions = Some((send, cancel));
            }
        }
    }
    let (column, row) = input.visual_cursor(wrap_width);
    let first = row.saturating_sub(usize::from(inner.height.saturating_sub(1)));
    if !agent && !answering {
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

/// Paint one queue-head row and record what a click on it takes. A detail row
/// only informs, so it claims no click.
fn paint_row(app: &mut App, frame: &mut Frame, row: Rect, item: &Row, theme: &Theme) {
    let (prefix, style) = match item.mark {
        Mark::Detail => ("  ", theme.dim()),
        Mark::Raised => ("> ", theme.accent()),
        Mark::Option => ("  ", theme.text()),
        Mark::Prompt => ("", theme.accent()),
    };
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
    frame.render_widget(Block::default().style(theme.card()), area);
    let head_row = Rect::new(area.x + 1, area.y, area.width.saturating_sub(2), 1);
    let Some(head) = head else {
        // With nothing queued the dock keeps its one standing prompt. While a
        // decision waits, it yields: the head is the only inline surface.
        if app.view.plan_proposed() {
            paint_row(
                app,
                frame,
                head_row,
                &Row {
                    label: vec![Text::chrome("Review plan · Ctrl+L")],
                    action: Some(Action::Plan),
                    mark: Mark::Prompt,
                },
                theme,
            );
        }
        return;
    };
    frame.render_widget(
        Paragraph::new(head_line(head, usize::from(head_row.width), theme)).style(theme.decision()),
        head_row,
    );
    let body_area = Rect::new(
        area.x,
        area.y.saturating_add(1),
        area.width,
        area.height.saturating_sub(1),
    );
    if head.question_body {
        if let Some(form) = app.interview_forms.get_mut(&app.conversation) {
            let raised = head.raised;
            // The form owns its own padding, which costs two of the rows a
            // minimum terminal can give; below that it paints compact.
            form.draw_inline(frame, body_area, theme, body_area.height < FORM_ROWS);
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
    for (index, item) in head.rows.iter().enumerate() {
        let row = Rect::new(
            area.x + 1,
            area.y.saturating_add(1 + index as u16),
            area.width.saturating_sub(2),
            1,
        );
        // A row the dock could not keep falls to the option list's end: the
        // head line and the raised option are what a confirm needs, and the
        // input area below must stay its own row.
        if row.y >= area.bottom() {
            break;
        }
        paint_row(app, frame, row, item, theme);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lean::tui::decision_queue::{QueueId, Submit};
    use ratatui::{Terminal, backend::TestBackend};
    use serde_json::{Value, json};
    use unicode_segmentation::UnicodeSegmentation;

    fn approval(seq: u64, request: &str, summary: &str) -> Value {
        json!({"seq": seq, "kind": "approval_requested", "payload": {
            "request": request, "role": "worker:t1", "provider": "codex",
            "summary": summary, "decider": "user",
            "options": [{"id": "allow", "label": "Allow", "decision": "allow"},
                        {"id": "deny", "label": "Deny", "decision": "deny"}]}})
    }

    /// An approval whose option label carries a ZWJ emoji, a combining mark and
    /// an RTL override, as an agent CLI can send them.
    fn tricky_approval(seq: u64) -> Value {
        json!({"seq": seq, "kind": "approval_requested", "payload": {
            "request": "tricky", "role": "worker:t1", "provider": "codex",
            "summary": "Run \u{1b}[31mlong\u{1b}[0m", "decider": "user",
            "options": [{"id": "run", "label": "Run 👩‍💻 café\u{202E}now", "decision": "allow"},
                        {"id": "deny", "label": "Deny", "decision": "deny"}]}})
    }

    fn question(seq: u64) -> Value {
        json!({"seq": seq, "kind": "interview_question", "payload": {
            "id": "scope", "context": "Confirm the scope.",
            "question": "Which scope should the team take?",
            "options": [{"label": "Confirm", "description": "Take it"},
                        {"label": "Widen", "description": "Take more"}]}})
    }

    fn completed(seq: u64) -> Value {
        json!({"seq": seq, "kind": "session_completed",
               "payload": {"branch": "feature/queue", "summary": "Queue work landed"}})
    }

    fn app_with(events: &[Value]) -> App {
        let mut app = App::test_app();
        for event in events {
            app.view.apply(event);
        }
        app.sync_interview();
        app
    }

    fn draw(app: &mut App, width: u16, height: u16, theme: &Theme) -> Terminal<TestBackend> {
        let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
        terminal
            .draw(|frame| app.draw_with_theme(frame, theme))
            .unwrap();
        terminal
    }

    fn painted(terminal: &Terminal<TestBackend>) -> String {
        terminal
            .backend()
            .buffer()
            .content
            .iter()
            .map(|cell| cell.symbol())
            .collect()
    }

    /// The queue head at the smallest terminal the TUI supports, in every
    /// rendering mode: 12 columns leave 10 for a row, so the head line has to
    /// choose what to show, and the highlighted option has to survive as a row
    /// of its own without splitting a grapheme cluster.
    #[test]
    fn the_queue_head_paints_at_the_minimum_terminal_in_every_mode() {
        // `Theme::new(false, true)` is what `NO_COLOR=1 ANTISLOP_ASCII=1`
        // selects; the in-process theme keeps the assertion repeatable.
        for (color, ascii) in [(true, false), (false, true)] {
            let theme = Theme::new(color, ascii);
            for (events, option) in [
                (
                    vec![approval(3, "run", "Run the capture check"), completed(7)],
                    "Allow",
                ),
                (vec![question(5), completed(7)], "Confirm"),
                (vec![completed(7)], "Continue work"),
                (vec![tricky_approval(4)], "Run 👩‍💻 café\u{202E}now"),
            ] {
                let mut app = app_with(&events);
                let waiting = app.decision_queue().len();
                let mut terminal = draw(&mut app, 12, 5, &theme);
                let frame_area = terminal.get_frame().area();
                let screen = painted(&terminal);
                assert!(
                    screen.contains(&format!("? 1/{waiting}")),
                    "the head line names its queue position at 12x5 for {option}: {screen:?}"
                );
                let shown = option.graphemes(true).take(4).collect::<String>();
                assert!(
                    screen.contains(&format!("> {shown}")),
                    "the raised option is the row the user sees for {option}: {screen:?}"
                );
                if ascii {
                    assert!(
                        !screen.contains('·'),
                        "ascii mode kept a unicode separator: {screen:?}"
                    );
                }
                for cell in &terminal.backend().buffer().content {
                    let symbol = cell.symbol();
                    assert!(
                        !symbol.starts_with('\u{200d}') && !symbol.starts_with('\u{301}'),
                        "a cluster was split at 12x5: {symbol:?} in {screen:?}"
                    );
                }
                let dock = app.direction_area;
                for (rect, _) in &app.direction_choices {
                    assert!(
                        frame_area.contains(rect.as_position()),
                        "a dock click target stays on screen at 12x5: {rect:?}"
                    );
                    // The dock's last row belongs to the composer, so an option
                    // that did not fit must not be painted over it.
                    assert!(
                        rect.bottom() <= dock.bottom().saturating_sub(1),
                        "an option row left the queue head for the input area: {rect:?} in {dock:?}"
                    );
                }
            }
        }
    }

    /// A head line is built from a CLI's own text: it must fit the row, cut on
    /// a grapheme cluster, drop control bytes, and use the terminal's glyph set
    /// only for the separators the dock owns.
    #[test]
    fn the_head_line_is_bounded_grapheme_safe_and_mode_correct() {
        let option = "Run 👩‍💻 café\u{202E}now\u{1b}[31mpainted";
        let head = Head {
            waiting: 2,
            raised: 0,
            option: vec![Text::verbatim(option)],
            rows: vec![Row {
                label: vec![
                    Text::verbatim("worker:t1"),
                    Text::chrome(" · "),
                    Text::verbatim("a summary"),
                ],
                action: None,
                mark: Mark::Detail,
            }],
            question_body: false,
            scope_summary: false,
            keys: HeadKeys::NONE,
            failure: None,
        };
        for (color, ascii) in [(true, false), (false, true)] {
            let theme = Theme::new(color, ascii);
            let full = head_line(&head, 120, &theme);
            let lead = if ascii {
                "orchestrator question - 1 of 2 - "
            } else {
                "orchestrator question · 1 of 2 · "
            };
            assert!(full.starts_with(lead), "{full}");
            for width in [78, 40, 20, 10, 5, 1] {
                let line = head_line(&head, width, &theme);
                assert!(
                    unicode_width::UnicodeWidthStr::width(line.as_str()) <= width,
                    "width {width} overflowed: {line:?}"
                );
                assert!(
                    !line.contains('\u{1b}'),
                    "control bytes reached {width}: {line:?}"
                );
                assert!(!ascii || !line.contains('·'), "ascii mode kept ·: {line:?}");
                let core = line
                    .strip_suffix(theme.glyphs().ellipsis)
                    .unwrap_or(&line)
                    .trim_end();
                assert!(
                    full.starts_with(core) || core.starts_with('?'),
                    "width {width} cut inside a cluster: {line:?} of {full:?}"
                );
            }
        }
    }

    /// The work an arbitrarily long summary costs stays bounded by the row, the
    /// coverage `approval.rs` recorded for the card it no longer draws.
    #[test]
    fn a_long_summary_is_sanitized_only_as_far_as_the_row_shows() {
        let head = Head {
            waiting: 1,
            raised: 0,
            option: vec![Text::verbatim(format!("{}👩‍👩‍👧‍👦z", "x".repeat(10_000)))],
            rows: vec![],
            question_body: false,
            scope_summary: false,
            keys: HeadKeys::NONE,
            failure: None,
        };
        let ascii = Theme::new(false, true);
        let narrow = head_line(&head, 10, &ascii);
        assert!(narrow.starts_with("? 1/1 "), "{narrow:?}");
        assert!(unicode_width::UnicodeWidthStr::width(narrow.as_str()) <= 10);
        let wide = head_line(&head, 64, &ascii);
        assert!(wide.starts_with("orchestrator question - 1 of 1 - xxxx"));
        assert!(unicode_width::UnicodeWidthStr::width(wide.as_str()) <= 64);
        assert!(!wide.contains('\u{1b}'));
        // A row too narrow even for the queue position still marks the dock.
        assert_eq!(head_line(&head, 1, &ascii), "?");
    }

    /// A CLI's own words are the thing the user is being asked to approve, so
    /// an ascii terminal polishes the dock's chrome around them and never the
    /// command itself.
    #[test]
    fn a_cli_writes_its_own_summary_and_option_verbatim() {
        let summary = "rm -rf build ✓ · deploy → staging";
        let option = "Allow ✓ · continue → now";
        for (color, ascii) in [(true, false), (false, true)] {
            let theme = Theme::new(color, ascii);
            let mut app = app_with(&[json!({
                "seq": 3, "kind": "approval_requested", "payload": {
                    "request": "deploy", "role": "worker:t1", "provider": "codex",
                    "summary": summary, "decider": "user",
                    "options": [{"id": "allow", "label": option, "decision": "allow"}]}
            })]);
            let terminal = draw(&mut app, 80, 24, &theme);
            let screen = painted(&terminal);
            for words in [summary, option] {
                assert!(
                    screen.contains(words),
                    "a CLI's own text was re-lettered: {words:?} is not in {screen:?}"
                );
            }
            // The seam between the role and that text belongs to the dock, so
            // it is the one character here that follows the terminal's mode.
            let seam = if ascii {
                "worker:t1 - rm"
            } else {
                "worker:t1 · rm"
            };
            assert!(
                screen.contains(seam),
                "the dock's own seam is wrong: {seam:?} is not in {screen:?}"
            );
        }
    }

    /// The head's option rows as the dock paints them at `width` columns.
    fn head_rows(app: &App, width: u16) -> String {
        let theme = Theme::from_env();
        Head::docked(app)
            .unwrap()
            .rows
            .iter()
            .map(|row| super::painted(&row.label, width as usize, &theme))
            .collect::<Vec<_>>()
            .join("\n")
    }

    /// The dock's key hint is the only place the frontend states who owns
    /// Enter, so it has to name the rule the queue applies rather than the one
    /// the keyboard was written for: a waiting head holds the key and posts the
    /// option it highlights, the send keeps a chord of its own only where the
    /// terminal can tell that chord from Enter, the keys the head leaves to a
    /// draft are named as the draft's own, and the standing keys come back the
    /// moment nothing waits.
    #[test]
    fn the_key_hint_names_the_rule_the_gate_applies() {
        let theme = Theme::from_env();
        // The rules differ only in the keys they name, so the pairs read as
        // strings cannot tell them apart: the labels the rows carry decide, and
        // the rows are the only place any of these rules appears.
        for (enhanced, draft, confirm, send, choice) in [
            (true, "", true, "ctrl enter send", "tab choice"),
            (false, "", true, "ctrl s send", "tab choice"),
            // A draft the head may confirm because the send has a chord of its
            // own still keeps the keys that edit it, so the hint names the
            // newline rather than promise a Tab the composer was given.
            (
                true,
                "a draft waiting for its send",
                true,
                "ctrl enter send",
                "alt enter newline",
            ),
            // Written text is a send the head may not make, and without the
            // enhancement it has no chord of its own: the draft keeps Enter.
            (
                false,
                "a draft waiting for its send",
                false,
                "",
                "alt enter newline",
            ),
        ] {
            let mut app = app_with(&[approval(3, "run", "Run the capture check")]);
            app.enhanced_keyboard = enhanced;
            app.set_focus(Focus::Chat);
            app.navigation.focus = NavigationFocus::Composer;
            if !draft.is_empty() {
                app.input = InputBuffer::with_text(draft);
            }
            let screen = painted(&draw(&mut app, 100, 30, &theme));
            let rule = if confirm {
                "enter confirm"
            } else {
                "enter send"
            };
            assert!(
                screen.contains(&theme.chrome(rule)),
                "the hint named no Enter for a head at {enhanced} with {draft:?}: \
                 {screen:?}"
            );
            if confirm {
                assert!(
                    screen.contains(&theme.chrome(send)),
                    "the hint named no way to send at {enhanced} with {draft:?}: \
                     {screen:?}"
                );
                assert!(
                    screen.contains(&theme.chrome(choice)),
                    "the hint forgot the key {choice:?} the head left alone at \
                     {enhanced} with {draft:?}: {screen:?}"
                );
                for delegated in ["ctrl r recipient", "ctrl t mode"] {
                    assert!(
                        !screen.contains(&theme.chrome(delegated)),
                        "the head's hint still promised chat's {delegated:?} key: \
                         {screen:?}"
                    );
                }
            } else {
                assert!(
                    screen.contains(&theme.chrome("alt enter newline")),
                    "the draft's own hint lost its newline: {screen:?}"
                );
                assert!(
                    !screen.contains(&theme.chrome("enter confirm")),
                    "a draft the head cannot confirm still promised its confirm: \
                     {screen:?}"
                );
            }
            // A Tab the head was given is never promised while the keyboard
            // left it to the composer, and the reverse holds too.
            assert_eq!(
                screen.contains(&theme.chrome("tab choice")),
                choice == "tab choice",
                "the hint named a highlight the gate left elsewhere at {enhanced} \
                 with {draft:?}: {screen:?}"
            );
            for standing in ["esc back", "F1 help"] {
                assert!(
                    screen.contains(&theme.chrome(standing)),
                    "the rule lost the key {standing:?} has always had: {screen:?}"
                );
            }
            // The rule the hint paints is the one the head itself carries, so
            // the keyboard and the dock can never disagree about a key.
            let keys = Head::docked(&app).expect("the decision is queued").keys;
            assert_eq!(
                (keys.confirm, keys.selection),
                (confirm, choice == "tab choice"),
                "the hint and the gate disagreed at {enhanced} with {draft:?}"
            );
        }
        // With nothing queued the standing keys come back, and the head's rule
        // names nothing at all.
        let mut idle = App::test_app();
        idle.set_focus(Focus::Chat);
        idle.navigation.focus = NavigationFocus::Composer;
        let screen = painted(&draw(&mut idle, 100, 30, &theme));
        assert!(
            screen.contains(&theme.chrome("enter send")),
            "an empty queue did not give Enter back to chat: {screen:?}"
        );
        assert!(
            !screen.contains(&theme.chrome("enter confirm")),
            "a hint named a head that was never queued: {screen:?}"
        );
        assert_eq!(
            Head::docked(&idle).map_or(HeadKeys::NONE, |head| head.keys),
            HeadKeys::NONE,
            "a queue with nothing in it still claimed a key: {screen:?}"
        );
    }

    /// A daemon's own words are the reason a retry is needed, so the head
    /// carries them to the status line with the rest of the frame's reading of
    /// the queue: ahead of the chat notice, and without asking the queue again.
    #[test]
    fn a_failed_answer_reaches_the_status_line_as_the_daemon_wrote_it() {
        let mut app = app_with(&[approval(3, "run", "Run the capture check")]);
        app.set_focus(Focus::Chat);
        app.navigation.focus = NavigationFocus::Composer;
        let dialog = QueueId::Approval("run".into());
        assert_eq!(app.decision_queue()[0].id, dialog);
        // Answer it, then let the daemon fail that answer, and give chat a
        // notice of its own the head's failure has to outrank.
        app.confirm_head_option(0);
        let operation = match app.submission(&dialog) {
            Submit::Sending { operation_id, .. } => operation_id,
            other => panic!("a confirm posted nothing: {other:?}"),
        };
        app.notice = Some("2 images attached".into());
        app.apply_approval_result(crate::lean::tui::Update::ApprovalResult {
            conversation: app.conversation.clone(),
            request: "run".into(),
            operation_id: operation,
            result: Err("the daemon refused the answer".into()),
            delivery_uncertain: false,
        });
        // The decision stays at the head while its answer waits, which is what
        // gives the dock a head to carry those words on.
        assert_eq!(app.decision_queue()[0].id, dialog);
        let head = Head::docked(&app).expect("the dialog still waits at the head");
        assert_eq!(
            head.failure.as_deref(),
            Some("the daemon refused the answer"),
            "the raw failure is what the head has to carry"
        );
        let theme = Theme::from_env();
        let screen = painted(&draw(&mut app, 100, 30, &theme));
        assert!(
            screen.contains("the daemon refused the answer"),
            "the status line hid the daemon's own reason: {screen:?}"
        );
        assert!(
            !screen.contains("2 images attached"),
            "the chat notice outranked the failure it has to yield to: {screen:?}"
        );
    }

    /// A completion that has already reported something says so on its row, in
    /// the one wording every listing of that action uses.
    #[test]
    fn a_completion_row_reports_what_the_daemon_already_said() {
        use crate::lean::daemon::{SessionActionKind, SessionActionResult};
        let mut app = app_with(&[completed(7)]);
        app.view.set_session_action_result(
            view::CompletionTarget::Sequence(7),
            SessionActionKind::CreatePr,
            SessionActionResult::Queued { message: 0 },
        );
        let theme = Theme::from_env();
        let rows = head_rows(&app, 80);
        // The action's name and the state's own words are the shared ones; only
        // the separator between them belongs to the dock, so that is the part
        // following the terminal's glyph set.
        assert!(
            rows.contains(&theme.chrome("Create PR · queued")),
            "the row names the action and the daemon's state as the card and the\
             summary do: {rows:?}"
        );
    }

    /// A result the daemon reports has to land on the card the dock is showing,
    /// and the row has to move to the action it describes, so the dock cannot
    /// keep offering one story while the card tells another. `merge_with_main`
    /// rather than `continue_work`: a continued session retires its card.
    #[test]
    fn a_result_that_arrives_reaches_the_row_the_dock_shows() {
        let app = app_with(&[
            completed(5),
            json!({"seq": 6, "kind": "session_action_result", "payload": {
                "action": "merge_with_main",
                "result": {"status": "succeeded", "summary": "main caught up"}}}),
        ]);
        let theme = Theme::from_env();
        let head = Head::docked(&app).expect("the completion is queued");
        let rows = head
            .rows
            .iter()
            .map(|row| super::painted(&row.label, 80, &theme))
            .collect::<Vec<_>>();
        assert_eq!(
            rows[1 + head.raised],
            theme.chrome("Merge with main · succeeded: main caught up"),
            "the raised row is the action the daemon just reported on, not the\
             detail row above it: {rows:?}"
        );
    }

    /// Both shells hand the pointer the head option's rectangle, so a click
    /// lands where the row is painted rather than where a modal would be.
    #[test]
    fn head_option_rects_reach_both_shells() {
        for workbench in [false, true] {
            let mut app = app_with(&[approval(3, "run", "Run the capture check")]);
            if workbench {
                app.open_details("conversation".into());
            }
            let mut terminal = draw(&mut app, 120, 30, &Theme::from_env());
            let area = terminal.get_frame().area();
            let rows = app
                .direction_choices
                .iter()
                .filter(|(_, action)| matches!(action, Action::Highlight(_) | Action::Answer(_)))
                .map(|(rect, action)| (*rect, *action))
                .collect::<Vec<_>>();
            assert_eq!(
                rows.iter()
                    .filter(|(_, action)| matches!(action, Action::Answer(0)))
                    .count(),
                1,
                "the raised option is offered exactly once per shell"
            );
            for (rect, _) in &rows {
                assert!(
                    area.contains(rect.as_position()),
                    "{rect:?} outside {area:?}"
                );
                assert!(
                    rect.y >= area.height / 2,
                    "the dock row left the bottom: {rect:?}"
                );
            }
        }
    }

    /// The dock grows only for what it has to show: an idle dock takes no rows
    /// from the work, a proposed plan's standing prompt takes one, and a queued
    /// head takes the head's floor back.
    #[test]
    fn the_dock_grows_only_for_what_it_has_to_show() {
        let idle = app_with(&[]);
        let wide = Rect::new(0, 0, 100, 40);
        assert_eq!(
            0,
            extension_height(&idle, wide, Head::docked(&idle).as_ref()),
            "an idle dock leaves its rows to the work"
        );
        let proposed = app_with(&[serde_json::json!({
            "seq": 1, "kind": "plan_proposed",
            "payload": {"plan": "p1", "tasks": [{"id": "t1", "title": "Prepare implementation",
                "goal": "Implement the change", "kind": "implementation", "change_kind": "code",
                "acceptance_criteria": [], "depends_on": []}]}})]);
        assert!(
            proposed.view.plan_proposed() && proposed.decision_queue().is_empty(),
            "a proposed plan waits for review without queueing a decision"
        );
        assert_eq!(
            1,
            extension_height(&proposed, wide, Head::docked(&proposed).as_ref()),
            "the prompt to review a proposed plan asks for one row"
        );
        let queued = app_with(&[approval(3, "run", "Run the capture check")]);
        assert!(
            !queued.view.plan_proposed() && queued.decision_queue().len() == 1,
            "an approval was queued"
        );
        assert!(
            extension_height(&queued, wide, Head::docked(&queued).as_ref()) >= HEAD_ROWS,
            "a queued head keeps the rows a confirm needs"
        );
    }

    /// A proposed plan and a queued decision both want the dock: the decision
    /// answers now, so the plan's prompt yields to the head and comes back when
    /// the queue empties.
    #[test]
    fn a_queued_head_answers_before_the_prompt_to_review_a_plan() {
        let plan = serde_json::json!({"seq": 1, "kind": "plan_proposed",
            "payload": {"plan": "p1", "tasks": [{"id": "t1", "title": "Prepare implementation",
                "goal": "Implement the change", "kind": "implementation", "change_kind": "code",
                "acceptance_criteria": [], "depends_on": []}]}});
        for (events, prompt_shown) in [
            (vec![plan.clone()], true),
            (
                vec![plan.clone(), approval(3, "run", "Run the capture check")],
                false,
            ),
        ] {
            let mut app = app_with(&events);
            let theme = Theme::from_env();
            let terminal = draw(&mut app, 100, 30, &theme);
            let screen = painted(&terminal);
            let prompt = theme.chrome("Review plan · Ctrl+L");
            assert_eq!(
                screen.contains(&prompt),
                prompt_shown,
                "queue {:?} decided whether the plan prompt shows: {screen:?}",
                app.decision_queue()
                    .iter()
                    .map(|decision| decision.id.clone())
                    .collect::<Vec<_>>()
            );
            if !prompt_shown {
                assert!(
                    screen.contains(&theme.chrome("orchestrator question · 1 of 1 · Allow")),
                    "the head took the prompt's row: {screen:?}"
                );
                // The prompt is not clickable while it is not painted: a click
                // where it used to sit raises an option instead of opening plan
                // review.
                assert!(
                    app.direction_choices
                        .iter()
                        .all(|(_, action)| !matches!(action, Action::Plan)),
                    "the plan action survived the queued head"
                );
            }
        }
    }

    /// A comment editor owns the dock's rows and Enter, so the queue cannot use
    /// them — but an approval must never become invisible while it is open.
    #[test]
    fn the_queue_is_still_indicated_while_an_editor_owns_the_dock() {
        for (color, ascii) in [(true, false), (false, true)] {
            let theme = Theme::new(color, ascii);
            let mut app = app_with(&[approval(3, "run", "Run the capture check")]);
            app.editor = Some(Editor {
                target: "task:t1".into(),
                input: InputBuffer::with_text("a comment for the writer"),
            });
            let terminal = draw(&mut app, 80, 24, &theme);
            let screen = painted(&terminal);
            let head = theme.chrome("orchestrator question · 1 of 1 · Allow");
            assert!(
                screen.contains(&head),
                "the queued head has to show while the editor owns the dock: {screen:?}"
            );
            // Enter stays with the editor: it sends the comment, and the
            // approval keeps no submit state, so nothing was answered.
            app.key(crossterm::event::KeyEvent::new(
                crossterm::event::KeyCode::Enter,
                crossterm::event::KeyModifiers::NONE,
            ));
            assert!(app.sending_comment, "Enter still belongs to the editor");
            assert_eq!(
                app.submission(&QueueId::Approval("run".into())),
                Submit::Idle,
                "the editor's Enter did not answer the approval"
            );
        }
    }

    /// While the flow editor owns the frame the queued decision still has to
    /// be indicated: at the smallest terminal the editor filled every row, and
    /// the head line it covered was the only sign a decision waited.
    #[test]
    fn the_queue_is_still_indicated_while_the_flow_editor_owns_the_frame() {
        for (color, ascii) in [(true, false), (false, true)] {
            let theme = Theme::new(color, ascii);
            let mut app = app_with(&[
                json!({"seq": 2, "kind": "plan_proposed", "payload": {
                    "plan": "p-flow", "tasks": [{"id": "t1", "title": "Work", "change_kind": "code"}]}}),
                approval(3, "run", "Run the capture check"),
            ]);
            app.flow_editor = Some(flow_editor::FlowEditor::add_dependent(&app.view, "t1"));
            let terminal = draw(&mut app, 12, 5, &theme);
            let screen = painted(&terminal);
            assert!(
                screen.contains("Flow"),
                "the flow editor still paints at 12x5: {screen:?}"
            );
            assert!(
                screen.contains("Title"),
                "the form keeps a field row after the one it left free: {screen:?}"
            );
            // The head line is painted on the frame's last row, which is the
            // one the keybar owns and the editor has to leave free.
            let last = row(&terminal, 4, 12);
            let head = theme.chrome("? 1 of 1");
            assert!(
                last.contains(&head),
                "the queued head is on the last row at 12x5, not covered by the \
                 editor: {last:?} in {screen:?}"
            );
        }
    }

    /// While the plan review owns the frame the queued decision still has to be
    /// indicated: the review covers the dock's rows and its Enter, so with no row
    /// left for the head line a decision would vanish for as long as it is open.
    #[test]
    fn the_queue_is_still_indicated_while_the_plan_review_owns_the_frame() {
        for (color, ascii) in [(true, false), (false, true)] {
            let theme = Theme::new(color, ascii);
            for (width, height) in [(12, 5), (80, 24)] {
                let mut app = app_with(&[
                    json!({"seq": 2, "kind": "plan_proposed", "payload": {
                        "plan": "p-plan",
                        "tasks": [{"id": "t1", "title": "Work", "change_kind": "code"}]}}),
                    approval(3, "run", "Run the capture check"),
                ]);
                app.plan_view = Some(crate::lean::tui::PlanView::new("p-plan".into()));
                let terminal = draw(&mut app, width, height, &theme);
                let last = row(&terminal, height - 1, width);
                let head = if width == 12 {
                    theme.chrome("? 1 of 1")
                } else {
                    theme.chrome("orchestrator question · 1 of 1 · Allow")
                };
                assert!(
                    last.contains(&head),
                    "the queued head keeps the frame's last row while the review covers \
                     the dock: {last:?} at {width}x{height}"
                );
                // Enter belongs to the review that owns the frame's keys: it opens
                // the review's own comment editor, and the approval queued behind
                // it is not answered by it.
                app.key(crossterm::event::KeyEvent::new(
                    crossterm::event::KeyCode::Enter,
                    crossterm::event::KeyModifiers::NONE,
                ));
                assert_eq!(
                    app.editor.as_ref().map(|editor| editor.target.as_str()),
                    Some("plan:p-plan"),
                    "Enter reached the review rather than the queue"
                );
                assert_eq!(
                    app.submission(&QueueId::Approval("run".into())),
                    Submit::Idle,
                    "the review's Enter did not answer the approval"
                );
            }
        }
    }

    /// The text one frame row shows, left to right.
    fn row(terminal: &Terminal<TestBackend>, row: u16, width: u16) -> String {
        let buffer = terminal.backend().buffer();
        (0..width)
            .map(|column| buffer[(column, row)].symbol())
            .collect()
    }
}
