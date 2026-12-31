//! The form that names what to review.

use super::suggest::Suggest;
use crate::lean::code_review::{Choices, Offered, Scope, Suggestions, Topic};
use crate::lean::tui::{InputBuffer, sanitize_single_line_paste};
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Kind {
    #[default]
    Project,
    Path,
    Symbol,
    Commit,
    Range,
    Uncommitted,
}

impl Kind {
    pub const ALL: [Self; 6] = [
        Self::Project,
        Self::Path,
        Self::Symbol,
        Self::Commit,
        Self::Range,
        Self::Uncommitted,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Project => "Whole project",
            Self::Path => "Path",
            Self::Symbol => "Symbol",
            Self::Commit => "Commit",
            Self::Range => "Range",
            Self::Uncommitted => "Uncommitted changes",
        }
    }

    /// The label where all kinds stand side by side.
    pub fn short(self) -> &'static str {
        match self {
            Self::Uncommitted => "Uncommitted",
            _ => self.label(),
        }
    }

    /// The text fields of this kind.
    pub fn fields(self) -> &'static [Field] {
        match self {
            Self::Project | Self::Uncommitted => &[],
            Self::Path => &[Field::Path],
            Self::Symbol => &[Field::Symbol],
            Self::Commit => &[Field::Commit],
            Self::Range => &[Field::From, Field::To],
        }
    }

    fn turned(self, back: bool) -> Self {
        let count = Self::ALL.len();
        let step = if back { count - 1 } else { 1 };
        Self::ALL[(self as usize + step) % count]
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Field {
    Path,
    Symbol,
    Commit,
    From,
    To,
    /// What the review looks for.
    Topic,
    /// How many reviewers work at the same time.
    Reviewers,
    /// Whether findings of low severity are reported.
    Trifles,
}

/// What is chosen for every kind of scope.
pub const CHOICES: [Field; 3] = [Field::Topic, Field::Reviewers, Field::Trifles];

impl Field {
    pub fn label(self) -> &'static str {
        match self {
            Self::Path => "Path",
            Self::Symbol => "Symbol",
            Self::Commit => "Commit",
            Self::From => "From",
            Self::To => "To",
            Self::Topic => "Looks for",
            Self::Reviewers => "Reviewers",
            Self::Trifles => "Severity",
        }
    }

    pub fn is_choice(self) -> bool {
        CHOICES.contains(&self)
    }

    /// What the daemon can list for a text field.
    pub fn offered(self) -> Option<Offered> {
        match self {
            Self::Path => Some(Offered::Paths),
            Self::Symbol => Some(Offered::Symbols),
            Self::Commit => Some(Offered::Commits),
            Self::From | Self::To => Some(Offered::Revisions),
            Self::Topic | Self::Reviewers | Self::Trifles => None,
        }
    }
}

/// The chosen kind, the focused field and the text of every field, which each
/// keeps while another kind is chosen.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ScopeForm {
    pub kind: Kind,
    /// `None` is the kind itself.
    pub focus: Option<Field>,
    pub topic: Topic,
    /// What the user chose instead of the usual for the scope.
    reviewers: Option<u32>,
    trifles: Option<bool>,
    texts: [InputBuffer; 5],
    /// The paths of a prepared scope, which may be more than one.
    listed: Vec<String>,
    pub suggest: Suggest,
}

impl ScopeForm {
    pub fn text(&self, field: Field) -> &InputBuffer {
        &self.texts[field as usize]
    }

    pub fn choices(&self) -> Choices {
        let usual = Choices::usual(&self.scope(), self.topic);
        Choices {
            reviewers: self.reviewers.unwrap_or(usual.reviewers),
            trifles: self.trifles.unwrap_or(usual.trifles),
            ..usual
        }
    }

    /// Whether the focused field takes what is typed.
    pub fn typing(&self) -> bool {
        self.focus.is_some_and(|field| !field.is_choice())
    }

    fn typed(&self, field: Field) -> String {
        self.text(field).text.trim().to_owned()
    }

    pub fn scope(&self) -> Scope {
        match self.kind {
            Kind::Project => Scope::Project,
            Kind::Path => Scope::Paths(self.paths()),
            Kind::Symbol => Scope::Symbol(self.typed(Field::Symbol)),
            Kind::Commit => Scope::Commit(self.typed(Field::Commit)),
            Kind::Range => Scope::Range {
                from: self.typed(Field::From),
                to: self.typed(Field::To),
            },
            Kind::Uncommitted => Scope::WorkingDiff,
        }
    }

    /// The listed paths while their field still shows them, else the one typed.
    fn paths(&self) -> Vec<String> {
        let typed = self.typed(Field::Path);
        if typed == self.listed.join(", ") {
            return self.listed.clone();
        }
        let typed = Some(typed).filter(|path| !path.is_empty());
        typed.into_iter().collect()
    }

    /// Puts a scope that was named elsewhere on the form, for a review that
    /// looks for `topic`.
    pub fn fill(&mut self, scope: &Scope, topic: Topic) {
        self.focus = None;
        self.topic = topic;
        self.kind = match scope {
            Scope::Project => Kind::Project,
            Scope::WorkingDiff => Kind::Uncommitted,
            Scope::Paths(paths) => {
                let paths = paths.iter();
                self.listed = paths.map(|path| sanitize_single_line_paste(path)).collect();
                self.set(Field::Path, &self.listed.join(", "));
                Kind::Path
            }
            Scope::Symbol(name) => {
                self.set(Field::Symbol, name);
                Kind::Symbol
            }
            Scope::Commit(name) => {
                self.set(Field::Commit, name);
                Kind::Commit
            }
            Scope::Range { from, to } => {
                self.set(Field::From, from);
                self.set(Field::To, to);
                Kind::Range
            }
        };
    }

    fn set(&mut self, field: Field, text: &str) {
        self.texts[field as usize] = InputBuffer::with_text(sanitize_single_line_paste(text));
    }

    pub fn turn(&mut self, back: bool) {
        self.take_kind(self.kind.turned(back));
    }

    pub fn take_kind(&mut self, kind: Kind) {
        self.kind = kind;
        self.focus = None;
        self.suggest.retry();
    }

    pub fn take_topic(&mut self, topic: Topic) {
        self.focus = Some(Field::Topic);
        self.topic = topic;
    }

    pub fn take_trifles(&mut self, trifles: bool) {
        self.focus = Some(Field::Trifles);
        self.trifles = Some(trifles);
    }

    /// The arrows beside a choice.
    pub fn choose(&mut self, field: Field, back: bool) {
        self.focus = Some(field);
        let choices = self.choices();
        match field {
            Field::Topic => self.topic = self.topic.turned(back),
            Field::Reviewers => self.reviewers = Some(choices.stepped(!back).reviewers),
            Field::Trifles => self.trifles = Some(!choices.trifles),
            _ => {}
        }
    }

    /// The kind, its fields and the choices, from the top.
    fn stops(&self) -> Vec<Option<Field>> {
        let fields = self.kind.fields().iter().chain(&CHOICES);
        let fields = fields.map(|field| Some(*field));
        [None].into_iter().chain(fields).collect()
    }

    /// Tab and Shift+Tab go around, past the menu of a field.
    fn step_focus(&mut self, back: bool) {
        let stops = self.stops();
        let step = if back { stops.len() - 1 } else { 1 };
        let next = (self.stop(&stops) + step) % stops.len();
        self.focus_on(stops[next]);
    }

    fn stop(&self, stops: &[Option<Field>]) -> usize {
        let now = stops.iter().position(|stop| *stop == self.focus);
        now.unwrap_or_default()
    }

    /// The arrows go through the menu and past its ends to the next field;
    /// false at the end of the form.
    pub fn move_by_one(&mut self, down: bool) -> bool {
        if self.choosing() && self.suggest.step(down) {
            return true;
        }
        let stops = self.stops();
        let now = self.stop(&stops);
        let next = match down {
            true => now + 1,
            false => now.wrapping_sub(1),
        };
        let next = stops.get(next).copied();
        if let Some(next) = next {
            self.focus_on(next);
        }
        next.is_some()
    }

    /// The menu opens with its field, unless that already holds an entry.
    pub fn focus_on(&mut self, focus: Option<Field>) {
        self.focus = focus;
        self.narrow();
        self.suggest.open = !self.holds_entry();
    }

    /// What the daemon lists for the focused field.
    pub fn offered(&self) -> Option<Offered> {
        self.focus.and_then(Field::offered)
    }

    /// The list that the chosen kind needs and nobody has asked for yet.
    pub(super) fn ask_list(&mut self) -> Option<Offered> {
        let offered = self.kind.fields().first()?.offered()?;
        self.suggest.ask(offered).then_some(offered)
    }

    pub(super) fn take_list(&mut self, offered: Offered, result: Result<Suggestions, String>) {
        self.suggest.answer(offered, result);
        if self.offered() == Some(offered) {
            self.narrow();
        }
    }

    fn narrow(&mut self) {
        if let Some((field, offered)) = self.focus.zip(self.offered()) {
            let typed = self.typed(field);
            self.suggest.narrow(offered, &typed);
        }
    }

    fn holds_entry(&self) -> bool {
        let focused = self.focus.zip(self.offered());
        focused.is_some_and(|(field, offered)| self.suggest.is_exact(offered, &self.typed(field)))
    }

    /// Whether the menu shows entries to choose from.
    pub fn choosing(&self) -> bool {
        self.offered().is_some() && self.suggest.open && self.suggest.len() > 0
    }

    /// Takes the entry under the menu's cursor. False when the field already
    /// holds it, so that Enter goes on to the check.
    pub(super) fn take_entry(&mut self) -> bool {
        let held = self.suggest.cursor == 0 && self.holds_entry();
        if held {
            self.suggest.open = false;
        } else {
            self.take_row(self.suggest.cursor);
        }
        !held
    }

    pub(super) fn take_row(&mut self, row: usize) {
        let Some((field, offered)) = self.focus.zip(self.offered()) else {
            return;
        };
        let Some(entry) = self.suggest.entry(offered, row) else {
            return;
        };
        let value = entry.value.clone();
        self.set(field, &value);
        self.narrow();
        self.suggest.open = false;
        if field == Field::From && self.typed(Field::To).is_empty() {
            self.focus_on(Some(Field::To));
        }
    }

    /// Every key but Enter, Esc, ↑ and ↓ and the scroll keys.
    pub fn key(&mut self, key: KeyEvent) {
        let control = key.modifiers.contains(KeyModifiers::CONTROL);
        match (key.code, self.focus) {
            (KeyCode::Tab, _) => self.step_focus(false),
            (KeyCode::BackTab, _) => self.step_focus(true),
            (KeyCode::Left, None) => self.turn(true),
            (KeyCode::Right, None) => self.turn(false),
            (code, Some(field)) if field.is_choice() => match code {
                KeyCode::Left => self.choose(field, true),
                KeyCode::Right | KeyCode::Char(' ') => self.choose(field, false),
                _ => {}
            },
            // Ctrl+J is a newline, which a one-line field cannot hold.
            (KeyCode::Char('j'), _) if control => {}
            (_, Some(field)) => self.edit_text(field, |text| text.edit_key(key)),
            (_, None) => {}
        }
    }

    /// Another text looks for other entries; a moved cursor does not.
    fn edit_text(&mut self, field: Field, edit: impl FnOnce(&mut InputBuffer)) {
        let before = self.text(field).text.clone();
        edit(&mut self.texts[field as usize]);
        if self.text(field).text != before {
            self.narrow();
            self.suggest.open = true;
        }
    }

    pub fn paste(&mut self, text: &str) {
        if let Some(field) = self.focus.filter(|field| !field.is_choice()) {
            let text = sanitize_single_line_paste(text);
            self.edit_text(field, |field| field.insert_str(&text));
        }
    }
}
