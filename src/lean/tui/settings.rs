//! The settings panel. It lists what holds for every project or for this one,
//! and saves each change at once: the screen says what to change, the app asks
//! the daemon, and the reply is what the screen shows next.

mod agents;
mod app;
mod checks;
mod choice;
mod hints;
mod item;
mod keys;
mod page;
mod profiles;
mod programs;
mod project;
mod prompt;
mod take_back;
#[cfg(test)]
mod tests;

use super::InputBuffer;
use crate::config::{Change, CommandLine, Config, ModelListing, ProviderKind, Scope, Settings};
pub use app::SettingsReply;
pub(in crate::lean::tui) use app::{ModelRun, ask};
use crossterm::event::KeyEvent;
pub(in crate::lean::tui) use item::Item;
pub(in crate::lean::tui) use keys::Act;
use page::Place;
pub(in crate::lean::tui) use page::{Page, Tab};
pub(in crate::lean::tui) use programs::Program;
pub(in crate::lean::tui) use prompt::Prompt;
use ratatui::layout::{Position, Rect};
use std::collections::BTreeMap;

/// What a click on the drawn panel means.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::lean::tui) enum Hit {
    Tab(Tab),
    /// A row of the list.
    Row(usize),
    /// The checkbox of such a row.
    Switch(usize),
    /// Between all projects and this one.
    Scope,
    Back,
}

/// An agent CLI as a profile starts it, for the list of its models.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct Launch {
    pub provider: ProviderKind,
    pub command: CommandLine,
}

/// The settings, and what they come to.
#[derive(Debug, Clone)]
struct Known {
    settings: Settings,
    /// For a project without exceptions.
    shared: Config,
    /// For the project on screen.
    here: Config,
}

impl Known {
    fn new(settings: Settings) -> crate::Result<Self> {
        let shared = Settings {
            shared: settings.shared.clone(),
            ..Settings::default()
        };
        Ok(Self {
            shared: shared.config()?,
            here: settings.config()?,
            settings,
        })
    }
}

#[derive(Debug, Clone)]
pub(in crate::lean::tui) struct SettingsScreen {
    pub visible: bool,
    /// Missing until the daemon has answered.
    known: Option<Known>,
    /// The tabs that show what holds in this project alone.
    only_here: [bool; Tab::ALL.len()],
    /// A tab, and the pages that were opened from it.
    places: Vec<Place>,
    /// The text that is being asked for.
    pub prompt: Option<Prompt>,
    /// Empty until the CLIs were looked for.
    programs: Vec<Program>,
    models: BTreeMap<Launch, ModelListing>,
    /// A change is on its way; then this page opens in place of the prompt.
    saving: Option<Option<Page>>,
    /// Keys pressed meanwhile. They mean what they do after the change.
    waiting: Vec<KeyEvent>,
    /// Why the last key did nothing.
    pub problem: Option<String>,
    /// What `x` deletes when it is pressed again.
    doomed: Option<Vec<String>>,
    /// The first start has just picked a CLI, or found none.
    welcome: Option<String>,
    /// Where the drawn rows can be clicked.
    pub hits: Vec<(Rect, Hit)>,
    pub scroll: usize,
}

impl Default for SettingsScreen {
    fn default() -> Self {
        Self {
            visible: true,
            known: None,
            only_here: Tab::ALL.map(|tab| tab == Tab::Project),
            places: vec![Place::new(Page::Tab(Tab::default()))],
            prompt: None,
            programs: Vec::new(),
            models: BTreeMap::new(),
            saving: None,
            waiting: Vec::new(),
            problem: None,
            doomed: None,
            welcome: None,
            hits: Vec::new(),
            scroll: 0,
        }
    }
}

impl SettingsScreen {
    /// The settings as the daemon returned them; `saved` when it was asked to
    /// change them.
    pub fn show(&mut self, reply: Result<Settings, String>, saved: bool) {
        let known = reply.and_then(|reply| Known::new(reply).map_err(|error| error.to_string()));
        match known {
            // The change that is on its way has the newer answer.
            Ok(_) if self.saving.is_some() && !saved => {}
            Ok(known) => {
                self.known = Some(known);
                self.problem = None;
                if let Some(next) = self.saving.take() {
                    self.prompt = None;
                    self.places.extend(next.map(Place::new));
                }
            }
            Err(problem) => {
                self.saving = None;
                self.waiting.clear();
                self.problem = Some(problem);
            }
        }
    }

    pub fn show_programs(&mut self, programs: Vec<Program>) {
        self.programs = programs;
    }

    pub fn show_models(&mut self, launch: Launch, listing: ModelListing) {
        self.models.insert(launch, listing);
    }

    pub fn is_loaded(&self) -> bool {
        self.known.is_some()
    }

    /// Whether text that the user has typed would be lost.
    pub fn has_unsaved_text(&self) -> bool {
        self.prompt.as_ref().is_some_and(Prompt::is_changed)
    }

    /// Whether letters are text.
    pub fn is_typing(&self) -> bool {
        self.prompt.is_some() || self.place().searching
    }

    /// Where typed text goes.
    fn input(&mut self) -> Option<&mut InputBuffer> {
        if let Some(prompt) = &mut self.prompt {
            return Some(&mut prompt.input);
        }
        let place = self.places.last_mut()?;
        place.searching.then_some(&mut place.search)
    }

    pub fn paste(&mut self, text: &str) {
        if let Some(input) = self.input() {
            input.insert_str(&super::sanitize_single_line_paste(text));
        }
    }

    pub fn tab(&self) -> Tab {
        match self.places[0].page {
            Page::Tab(tab) => tab,
            _ => unreachable!("the first page is a tab"),
        }
    }

    /// The page on top.
    pub fn page(&self) -> &Page {
        &self.place().page
    }

    /// The page that this one was opened from.
    pub fn page_before(&self) -> Option<&Page> {
        self.places.iter().nth_back(1).map(|place| &place.page)
    }

    pub fn is_searching(&self) -> bool {
        self.prompt.is_none() && self.place().searching
    }

    pub fn search(&self) -> &InputBuffer {
        &self.place().search
    }

    pub fn cursor(&self) -> usize {
        self.place().cursor
    }

    fn place(&self) -> &Place {
        self.places.last().expect("there is always a page")
    }

    fn place_mut(&mut self) -> &mut Place {
        self.places.last_mut().expect("there is always a page")
    }

    /// Where a change is saved. Programs and profiles are the same everywhere.
    pub fn scope(&self) -> Scope {
        let tab = self.tab();
        match tab.differs_by_project() && self.only_here[tab as usize] {
            true => Scope::Project,
            false => Scope::Shared,
        }
    }

    /// What holds in the scope on screen; `None` before the daemon has answered.
    fn config(&self) -> Option<&Config> {
        let known = self.known.as_ref()?;
        Some(match self.scope() {
            Scope::Shared => &known.shared,
            Scope::Project => &known.here,
        })
    }

    /// Whether the user set one of the values at `paths` in `scope`.
    fn sets(&self, scope: Scope, item: &Item) -> bool {
        let settings = self.known.as_ref().map(|known| &known.settings);
        let mut paths = item.paths();
        settings.is_some_and(|settings| paths.any(|path| settings.sets(scope, path)))
    }

    /// What a row says about the other scope, or else about itself.
    pub fn note_of(&self, item: &Item) -> &'static str {
        match self.scope() {
            _ if !self.tab().differs_by_project() => item.note,
            Scope::Project if self.sets(Scope::Project, item) => "only here",
            Scope::Shared if self.sets(Scope::Project, item) => "differs in this project",
            _ => item.note,
        }
    }

    pub fn welcome(&self) -> Option<&str> {
        self.welcome.as_deref()
    }

    pub fn is_saving(&self) -> bool {
        self.saving.is_some()
    }

    /// The keys to press again once a change is saved.
    pub fn take_waiting(&mut self) -> Vec<KeyEvent> {
        std::mem::take(&mut self.waiting)
    }

    fn change(&mut self, changes: Vec<Change>, then: Option<Page>) -> Act {
        self.saving = Some(then);
        Act::Change(self.scope(), changes)
    }

    fn hit(&self, at: Position) -> Option<Hit> {
        let mut hits = self.hits.iter().rev();
        hits.find(|(area, _)| area.contains(at))
            .map(|(_, hit)| *hit)
    }
}
