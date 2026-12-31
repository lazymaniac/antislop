//! The popup where the user chooses the optional agents of a goal or of a fix.
//! It holds the choice until it is confirmed; the app applies it.

mod profiles;
mod render;
pub(super) mod rows;
#[cfg(test)]
mod tests;

use super::view::{View, clean_line};
use crate::config::{Change, OwnAgents, Settings};
use crate::lean::tasks::{AgentSet, OptionalAgent, SuggestedAgent};
use crossterm::event::{KeyCode, KeyEvent, KeyEventKind};
use profiles::Profiles;
pub(super) use profiles::following;
use ratatui::layout::{Position, Rect};
use rows::Row;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Purpose {
    /// Confirms a scope with this answer, which the chosen agents complete.
    Scope(String),
    /// Changes the agents of the goal at hand.
    Goal,
    /// One fix of review findings.
    Fix,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    Stay,
    Close,
    Confirm,
}

#[derive(Debug)]
pub struct AgentChoice {
    pub purpose: Purpose,
    pub agents: AgentSet,
    suggested: Vec<SuggestedAgent>,
    /// Planning has started, so nothing can prepare it any more.
    planned: bool,
    /// Missing until the daemon has answered.
    profiles: Option<Result<Profiles, String>>,
    /// The changed profiles are being saved.
    saving: bool,
    /// Why the last key did nothing.
    problem: Option<String>,
    cursor: usize,
    /// Where each visible row was drawn, for the mouse.
    hits: Vec<(usize, Rect)>,
}

impl AgentChoice {
    pub fn of_goal(purpose: Purpose, view: &View) -> Self {
        let interviewing = view.workflow_phase.as_deref().unwrap_or("interview") == "interview";
        let suggested = view
            .suggested_agents
            .iter()
            .map(|suggested| SuggestedAgent {
                agent: suggested.agent.clone(),
                reason: clean_line(&suggested.reason),
            });
        let mut choice = Self {
            suggested: suggested.collect(),
            planned: !interviewing,
            ..Self::new(purpose, view.goal_agents())
        };
        choice.cursor = choice.first_choice();
        choice
    }

    pub fn of_fix(agents: AgentSet) -> Self {
        Self::new(Purpose::Fix, agents)
    }

    fn new(purpose: Purpose, agents: AgentSet) -> Self {
        let mut choice = Self {
            purpose,
            agents,
            suggested: Vec::new(),
            planned: false,
            profiles: None,
            saving: false,
            problem: None,
            cursor: 0,
            hits: Vec::new(),
        };
        choice.cursor = choice.first_choice();
        choice
    }

    /// The agents that the user added, as far as they are known yet.
    fn own_agents(&self) -> &OwnAgents {
        static NOBODY: OwnAgents = OwnAgents::new();
        match &self.profiles {
            Some(Ok(profiles)) => profiles.own_agents(),
            _ => &NOBODY,
        }
    }

    fn rows(&self) -> Vec<Row> {
        rows::rows(self.own_agents())
    }

    fn last_row(&self) -> usize {
        self.rows().len() - 1
    }

    /// The first row that Space changes.
    fn first_choice(&self) -> usize {
        let mut rows = self.rows().into_iter();
        rows.position(|row| row.optional().is_some() && !self.locked(&row))
            .unwrap_or(0)
    }

    /// The settings as the daemon returned them.
    pub fn show_profiles(&mut self, reply: Result<Settings, String>) {
        self.profiles = Some(reply.and_then(|settings| Profiles::read(&settings)));
    }

    /// The changed profiles, to save before the choice applies.
    pub fn save_profiles(&mut self) -> Vec<Change> {
        let changes = match &self.profiles {
            Some(Ok(profiles)) => profiles.changes(),
            _ => Vec::new(),
        };
        self.saving = !changes.is_empty();
        changes
    }

    pub fn is_saving(&self) -> bool {
        self.saving
    }

    pub fn save_failed(&mut self, error: String) {
        self.saving = false;
        self.problem = Some(error);
    }

    pub fn key(&mut self, key: KeyEvent) -> Outcome {
        if self.saving && key.code != KeyCode::Esc {
            return Outcome::Stay;
        }
        self.problem = None;
        match key.code {
            KeyCode::Esc => return Outcome::Close,
            // A held Enter that opened the popup must not confirm it as well.
            KeyCode::Enter if key.kind == KeyEventKind::Press => return Outcome::Confirm,
            KeyCode::Up | KeyCode::Char('k') => self.step(false),
            KeyCode::Down | KeyCode::Char('j') => self.step(true),
            KeyCode::Home => self.cursor = 0,
            KeyCode::End => self.cursor = self.last_row(),
            KeyCode::Char(' ') => self.toggle(),
            KeyCode::Char('p') => self.next_profile(),
            KeyCode::Char('a') => self.choose_everybody(),
            KeyCode::Char('0') => self.replace(&AgentSet::NONE),
            _ => {}
        }
        Outcome::Stay
    }

    pub fn step(&mut self, down: bool) {
        self.cursor = if down {
            (self.cursor + 1).min(self.last_row())
        } else {
            self.cursor.saturating_sub(1)
        };
    }

    pub fn click(&mut self, at: Position) {
        let hit = self.hits.iter().find(|(_, area)| area.contains(at));
        if let Some((row, _)) = hit {
            self.cursor = *row;
            self.toggle();
        }
    }

    fn locked(&self, row: &Row) -> bool {
        self.planned && row.optional().is_some_and(OptionalAgent::prepares_plan)
    }

    fn next_profile(&mut self) {
        let row = self.rows().swap_remove(self.cursor);
        if self.locked(&row) {
            return;
        }
        self.problem = match &mut self.profiles {
            None => Some("The settings are still being read.".into()),
            Some(Err(error)) => Some(error.clone()),
            Some(Ok(profiles)) => (!profiles.next(row.seat()))
                .then(|| "There is only one profile. Add another in the settings (C).".into()),
        };
    }

    fn toggle(&mut self) {
        use OptionalAgent::{CodeQuality, StaticChecks};
        let row = self.rows().swap_remove(self.cursor);
        let Some(agent) = row.optional().filter(|_| !self.locked(&row)) else {
            return;
        };
        let agents = self.agents.clone();
        self.agents = if agents.has(agent) {
            agents.without(agent)
        } else if *agent == CodeQuality && !agents.has(&StaticChecks) {
            agents.with(StaticChecks)
        } else {
            agents.with(agent.clone())
        };
    }

    fn choose_everybody(&mut self) {
        let rows = self.rows();
        let everybody = rows.iter().filter_map(Row::optional).cloned();
        self.replace(&everybody.collect());
    }

    fn replace(&mut self, chosen: &AgentSet) {
        let locked = |agent: &OptionalAgent| self.locked(&Row::Optional(agent.clone()));
        let kept = self.agents.iter().filter(|agent| locked(agent));
        let new = chosen.iter().filter(|agent| !locked(agent));
        self.agents = kept.chain(new).cloned().collect();
    }

    /// The form in which the agent of a row works, if the user chose it.
    fn form(&self, row: &Row) -> Option<&OptionalAgent> {
        let agent = row.optional()?;
        self.agents.iter().find(|chosen| chosen.stands_for(agent))
    }

    /// Why the orchestrator suggests the agent of a row.
    fn reason(&self, row: &Row) -> &str {
        let Some(agent) = row.optional() else {
            return "";
        };
        let mut suggested = self.suggested.iter();
        suggested
            .find(|suggested| suggested.agent.stands_for(agent))
            .map_or("", |suggested| &suggested.reason)
    }
}
