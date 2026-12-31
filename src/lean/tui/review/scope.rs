//! The form that names what to review.

use crate::lean::code_review::{Choices, Scope, Topic, Wishes};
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
    const ALL: [Self; 6] = [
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
}

impl ScopeForm {
    pub fn text(&self, field: Field) -> &InputBuffer {
        &self.texts[field as usize]
    }

    pub fn choices(&self) -> Choices {
        let wishes = Wishes {
            topic: self.topic,
            reviewers: self.reviewers,
            trifles: self.trifles,
        };
        wishes.choices(&self.scope())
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

    fn paths(&self) -> Vec<String> {
        let typed = Some(self.typed(Field::Path)).filter(|path| !path.is_empty());
        typed.into_iter().collect()
    }

    /// Chooses the whole project for a review that looks for `topic`.
    pub fn choose_project(&mut self, topic: Topic) {
        self.focus = None;
        self.topic = topic;
        self.kind = Kind::Project;
    }

    pub fn turn(&mut self, back: bool) {
        self.kind = self.kind.turned(back);
        self.focus = None;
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

    /// Tab and Shift+Tab move between the kind, its fields and the choices.
    fn step_focus(&mut self, back: bool) {
        let fields = [self.kind.fields(), &CHOICES].concat();
        let now = self
            .focus
            .and_then(|focus| fields.iter().position(|field| *field == focus));
        let count = fields.len() + 1;
        let step = if back { count - 1 } else { 1 };
        let next = (now.map_or(0, |index| index + 1) + step) % count;
        self.focus = next.checked_sub(1).map(|index| fields[index]);
    }

    /// Every key but Enter, Esc and the scroll keys.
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
            (_, Some(field)) => self.texts[field as usize].edit_key(key),
            (_, None) => {}
        }
    }

    pub fn paste(&mut self, text: &str) {
        if let Some(field) = self.focus.filter(|field| !field.is_choice()) {
            let text = sanitize_single_line_paste(text);
            self.texts[field as usize].insert_str(&text);
        }
    }
}
