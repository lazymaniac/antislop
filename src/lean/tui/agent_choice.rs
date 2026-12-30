//! The popup where the user chooses the optional agents of a goal or of a fix.
//! It holds the choice until it is confirmed; the app applies it.

mod profiles;
mod render;
mod rows;
#[cfg(test)]
mod tests;

use super::view::{View, clean_line};
use crate::lean::tasks::{AgentSet, OptionalAgent, SuggestedAgent};
use crossterm::event::{KeyCode, KeyEvent, KeyEventKind};
use profiles::{ProfileEdit, Profiles};
use ratatui::layout::{Position, Rect};
use rows::{ROWS, Row};
use serde_json::Value;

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
    /// The configuration that is being saved.
    saving: Option<String>,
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
                agent: suggested.agent,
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
            saving: None,
            problem: None,
            cursor: 0,
            hits: Vec::new(),
        };
        choice.cursor = choice.first_choice();
        choice
    }

    /// The first row that Space changes.
    fn first_choice(&self) -> usize {
        let mut rows = ROWS.iter();
        rows.position(|row| row.optional().is_some() && !self.locked(*row))
            .unwrap_or(0)
    }

    /// The configuration as the daemon returned it.
    pub fn show_profiles(&mut self, reply: Result<Value, String>) {
        self.profiles = Some(reply.and_then(Profiles::read));
    }

    /// The changed configuration to save before the choice applies.
    pub(in crate::lean::tui) fn save_profiles(&mut self) -> Option<ProfileEdit> {
        let Some(Ok(profiles)) = &self.profiles else {
            return None;
        };
        let edit = profiles.edit();
        match edit {
            Ok(edit) => {
                self.saving = edit.as_ref().map(|edit| edit.toml.clone());
                edit
            }
            Err(error) => {
                self.problem = Some(error);
                None
            }
        }
    }

    pub fn has_problem(&self) -> bool {
        self.problem.is_some()
    }

    pub fn is_saving(&self, toml: &str) -> bool {
        self.saving.as_deref() == Some(toml)
    }

    pub fn save_failed(&mut self, error: String) {
        self.saving = None;
        self.problem = Some(error);
    }

    pub fn key(&mut self, key: KeyEvent) -> Outcome {
        if self.saving.is_some() && key.code != KeyCode::Esc {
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
            KeyCode::End => self.cursor = ROWS.len() - 1,
            KeyCode::Char(' ') => self.toggle(),
            KeyCode::Char('p') => self.next_profile(),
            KeyCode::Char('a') => self.replace(AgentSet::all()),
            KeyCode::Char('0') => self.replace(AgentSet::NONE),
            _ => {}
        }
        Outcome::Stay
    }

    pub fn step(&mut self, down: bool) {
        self.cursor = if down {
            (self.cursor + 1).min(ROWS.len() - 1)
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

    fn locked(&self, row: Row) -> bool {
        self.planned && row.optional().is_some_and(OptionalAgent::prepares_plan)
    }

    fn next_profile(&mut self) {
        let row = ROWS[self.cursor];
        if self.locked(row) {
            return;
        }
        self.problem = match &mut self.profiles {
            None => Some("The configuration is still being read.".into()),
            Some(Err(error)) => Some(error.clone()),
            Some(Ok(profiles)) => (!profiles.next(row.seat()))
                .then(|| "There is only one profile. Add another in the configuration (C).".into()),
        };
    }

    fn toggle(&mut self) {
        use OptionalAgent::{CodeQuality, StaticChecks};
        let row = ROWS[self.cursor];
        let Some(agent) = row.optional().filter(|_| !self.locked(row)) else {
            return;
        };
        self.agents = if self.agents.has(agent) {
            self.agents.without(agent)
        } else if agent == CodeQuality && !self.agents.has(StaticChecks) {
            self.agents.with(StaticChecks)
        } else {
            self.agents.with(agent)
        };
    }

    fn replace(&mut self, chosen: AgentSet) {
        let locked = |agent: &OptionalAgent| self.locked(Row::Optional(*agent));
        let kept = self.agents.iter().filter(locked);
        let new = chosen.iter().filter(|agent| !locked(agent));
        self.agents = kept.chain(new).collect();
    }

    /// The form in which the agent of a row works, if the user chose it.
    fn form(&self, row: Row) -> Option<OptionalAgent> {
        let kind = row.optional()?.kind();
        self.agents.iter().find(|agent| agent.kind() == kind)
    }

    /// Why the orchestrator suggests the agent of a row.
    fn reason(&self, row: Row) -> &str {
        let Some(agent) = row.optional() else {
            return "";
        };
        let mut suggested = self.suggested.iter();
        suggested
            .find(|suggested| suggested.agent.kind() == agent.kind())
            .map_or("", |suggested| &suggested.reason)
    }
}
