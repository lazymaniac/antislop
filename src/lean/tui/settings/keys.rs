//! The keys and the pointer of the panel.

use super::super::agent_choice::following;
use super::item::Enter;
use super::page::{Page, Place, Tab};
use super::programs::GEMINI_SETUP;
use super::prompt::{Next, Question};
use super::{Hit, Launch, SettingsScreen};
use crate::config::{Change, ProviderKind, Scope};
use crate::lean::doctor::Presence;
use crossterm::event::{KeyCode, KeyEvent};
use ratatui::layout::Position;

/// What the app has to do for the panel.
#[derive(Debug, Clone, PartialEq)]
pub(in crate::lean::tui) enum Act {
    None,
    Close,
    Change(Scope, Vec<Change>),
    /// Look for the agent CLIs again.
    LookAgain,
    /// Ask the CLI which models it has.
    ListModels(Launch),
    /// Tell Agy about antislop, which it needs once.
    SetUpAgy,
    Copy(&'static str),
}

/// Rows that a page key moves by.
const PAGE: isize = 10;

impl SettingsScreen {
    pub fn key(&mut self, key: KeyEvent) -> Act {
        if self.is_saving() {
            self.waiting.push(key);
            return Act::None;
        }
        self.problem = None;
        if self.is_typing() {
            return self.typing_key(key);
        }
        let doomed = self.doomed.take();
        match key.code {
            KeyCode::Up | KeyCode::Char('k') => self.step(-1),
            KeyCode::Down | KeyCode::Char('j') => self.step(1),
            KeyCode::PageUp => self.step(-PAGE),
            KeyCode::PageDown => self.step(PAGE),
            KeyCode::Home => self.go_to(0),
            KeyCode::End => self.go_to(usize::MAX),
            KeyCode::Left | KeyCode::BackTab => self.turn(-1),
            KeyCode::Right | KeyCode::Tab => self.turn(1),
            KeyCode::Esc => return self.back(),
            KeyCode::Enter => return self.enter(),
            KeyCode::Char(' ') => return self.switch(),
            KeyCode::Char('x') => return self.take_back(doomed),
            KeyCode::Char(letter) => return self.letter(letter),
            _ => {}
        }
        Act::None
    }

    fn typing_key(&mut self, key: KeyEvent) -> Act {
        match key.code {
            KeyCode::Enter if key.modifiers.is_empty() => return self.confirm_text(),
            KeyCode::Esc if self.prompt.take().is_none() => {
                let place = self.place_mut();
                place.searching = false;
                place.search.clear();
            }
            KeyCode::Esc => {}
            _ => {
                if let Some(input) = self.input() {
                    input.edit_key(key);
                }
                if self.prompt.is_none() {
                    self.go_to(0);
                }
            }
        }
        Act::None
    }

    fn confirm_text(&mut self) -> Act {
        let Some(prompt) = &self.prompt else {
            self.place_mut().searching = false;
            return Act::None;
        };
        match self.answer(prompt) {
            Ok(Next::Ask(question)) => self.ask(question),
            Ok(Next::Save(changes, page)) => return self.change(changes, page),
            Err(problem) => self.problem = Some(problem),
        }
        Act::None
    }

    fn letter(&mut self, letter: char) -> Act {
        match (letter, self.page().clone()) {
            ('1'..='5', _) => self.open_tab(Tab::ALL[letter as usize - '1' as usize]),
            ('o', _) if self.tab().differs_by_project() => {
                let tab = self.tab() as usize;
                self.only_here[tab] = !self.only_here[tab];
                self.go_to(self.cursor());
            }
            ('/', page) if page.is_searchable() => self.place_mut().searching = true,
            ('r', Page::Tab(Tab::Programs)) => {
                self.programs.clear();
                return Act::LookAgain;
            }
            ('s', Page::Tab(Tab::Programs)) => return self.set_up(),
            ('n' | 'y', Page::Tab(Tab::Profiles) | Page::Profile(_)) => self.copy_profile(),
            ('p', Page::Tab(Tab::Agents) | Page::Agent(_)) => return self.next_profile(),
            ('n', Page::Tab(Tab::Agents)) => self.ask(Question::NewAgent),
            ('n', Page::Tab(Tab::Checks)) => self.ask(Question::NewCheck(None)),
            ('n', Page::Agent(agent)) if agent.name().is_some() => {
                self.ask(Question::NewCheck(Some(agent)));
            }
            ('a', Page::Agent(agent)) if agent.name().is_some() => {
                self.places.push(Place::new(Page::Library(agent)));
            }
            ('n', Page::Tab(Tab::Project)) => self.ask(Question::Command(None)),
            _ => {}
        }
        Act::None
    }

    fn step(&mut self, by: isize) {
        self.go_to(self.cursor().saturating_add_signed(by));
    }

    fn go_to(&mut self, row: usize) {
        let last = self.items().len().saturating_sub(1);
        self.place_mut().cursor = row.min(last);
    }

    /// Moves to the tab before or after this one.
    fn turn(&mut self, by: isize) {
        let tabs = Tab::ALL.len() as isize;
        let next = (self.tab() as isize + by).rem_euclid(tabs);
        self.open_tab(Tab::ALL[next as usize]);
    }

    pub(super) fn open_tab(&mut self, tab: Tab) {
        self.places = vec![Place::new(Page::Tab(tab))];
        self.scroll = 0;
        self.welcome = None;
    }

    fn back(&mut self) -> Act {
        if !self.search().is_empty() {
            self.place_mut().search.clear();
        } else if self.places.len() > 1 {
            self.leave_page();
        } else {
            self.welcome = None;
            return Act::Close;
        }
        Act::None
    }

    /// Goes back to the row that opens the page, which can be a new one.
    fn leave_page(&mut self) {
        let left = self.places.pop().map(|place| Enter::Open(place.page));
        let items = self.items();
        let row = items
            .iter()
            .position(|item| Some(&item.enter) == left.as_ref());
        self.go_to(row.unwrap_or(self.cursor()));
    }

    fn enter(&mut self) -> Act {
        let Some(item) = self.current() else {
            return Act::None;
        };
        match item.enter {
            Enter::Switch => return self.switch(),
            Enter::Ask(question) => {
                // The page it was chosen on has nothing else to offer.
                if matches!(self.page(), Page::Choice(_)) {
                    self.places.pop();
                }
                self.ask(question);
            }
            Enter::Take(change) => {
                self.places.pop();
                return self.change(vec![change], None);
            }
            Enter::Open(page) => return self.open(page),
        }
        Act::None
    }

    fn open(&mut self, page: Page) -> Act {
        self.places.push(Place::new(page));
        let items = self.items();
        let used = items.iter().position(|item| item.note == "in use");
        self.go_to(used.unwrap_or(0));
        let Page::Choice(super::choice::Choice::Model(profile)) = self.page() else {
            return Act::None;
        };
        let launch = self.launch_of(profile);
        let unknown = launch.filter(|launch| self.listing(launch).is_none());
        unknown.map_or(Act::None, Act::ListModels)
    }

    fn switch(&mut self) -> Act {
        match self.current().and_then(|item| item.switch) {
            Some(switch) => self.change(vec![switch.change], None),
            None => Act::None,
        }
    }

    fn copy_profile(&mut self) {
        let model = match self.page() {
            Page::Profile(name) => Some(name.clone()),
            _ => self.current().and_then(|item| item.path.last().cloned()),
        };
        if let Some(model) = model {
            self.ask(Question::NewProfile(model));
        }
    }

    fn next_profile(&mut self) -> Act {
        let Some((config, agent)) = self.config().zip(self.agent_here()) else {
            return Act::None;
        };
        let next = following(&self.offered_profiles(config), agent.profile(config));
        let path = agent.profile_path();
        let path: Vec<_> = path.iter().map(String::as_str).collect();
        let change = Change::set(&path, next);
        self.change(vec![change], None)
    }

    fn set_up(&mut self) -> Act {
        let waiting = self.program_here().filter(|program| {
            let presence = self.presence(*program);
            presence == Some(&Presence::NeedsSetup)
        });
        match waiting {
            Some(ProviderKind::Gemini) => {
                self.problem = Some(format!(
                    "Copied. Run it in a terminal, then press r: {GEMINI_SETUP}"
                ));
                Act::Copy(GEMINI_SETUP)
            }
            Some(_) => Act::SetUpAgy,
            None => Act::None,
        }
    }

    /// A click. The first one on a row moves the cursor there, the next one
    /// does what Enter does.
    pub fn click(&mut self, at: Position) -> Act {
        let Some(hit) = self.hit(at).filter(|_| !self.is_saving()) else {
            return Act::None;
        };
        if self.prompt.is_some() {
            return Act::None;
        }
        match hit {
            Hit::Tab(tab) => self.open_tab(tab),
            Hit::Scope => return self.letter('o'),
            Hit::Back => return self.back(),
            Hit::Switch(row) => {
                self.go_to(row);
                return self.switch();
            }
            Hit::Row(row) if row == self.cursor() => return self.enter(),
            Hit::Row(row) => self.go_to(row),
        }
        Act::None
    }

    pub fn wheel(&mut self, down: bool) {
        self.step(if down { 1 } else { -1 });
    }
}
