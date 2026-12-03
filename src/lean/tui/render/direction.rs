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
mod tests;
