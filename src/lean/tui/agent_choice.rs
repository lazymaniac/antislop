//! The popup where the user chooses the optional agents of a goal or of a fix.
//! It holds the choice until it is confirmed; the app applies it.

mod render;
#[cfg(test)]
mod tests;

use super::view::{View, clean_line};
use crate::lean::tasks::{AgentSet, OptionalAgent, SuggestedAgent};
use crossterm::event::{KeyCode, KeyEvent, KeyEventKind};
use ratatui::layout::{Position, Rect};

/// Both forms of the code quality check share one row.
const ROWS: [OptionalAgent; 8] = [
    OptionalAgent::Analysis,
    OptionalAgent::Architecture,
    OptionalAgent::UiDesign,
    OptionalAgent::Options,
    OptionalAgent::CodeQuality,
    OptionalAgent::Testing,
    OptionalAgent::SecurityPerformance,
    OptionalAgent::FinalAudit,
];
/// The first row of an agent that works on the finished change.
const AFTER_CODING: usize = 4;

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
        let open = ROWS.iter().position(|agent| !choice.locked(*agent));
        choice.cursor = open.unwrap_or(0);
        choice
    }

    pub fn of_fix(agents: AgentSet) -> Self {
        Self::new(Purpose::Fix, agents)
    }

    fn new(purpose: Purpose, agents: AgentSet) -> Self {
        Self {
            purpose,
            agents,
            suggested: Vec::new(),
            planned: false,
            cursor: 0,
            hits: Vec::new(),
        }
    }

    pub fn key(&mut self, key: KeyEvent) -> Outcome {
        match key.code {
            KeyCode::Esc => return Outcome::Close,
            // A held Enter that opened the popup must not confirm it as well.
            KeyCode::Enter if key.kind == KeyEventKind::Press => return Outcome::Confirm,
            KeyCode::Up | KeyCode::Char('k') => self.step(false),
            KeyCode::Down | KeyCode::Char('j') => self.step(true),
            KeyCode::Home => self.cursor = 0,
            KeyCode::End => self.cursor = ROWS.len() - 1,
            KeyCode::Char(' ') => self.toggle(),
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

    fn locked(&self, agent: OptionalAgent) -> bool {
        self.planned && agent.prepares_plan()
    }

    fn toggle(&mut self) {
        use OptionalAgent::{CodeQuality, StaticChecks};
        let agent = ROWS[self.cursor];
        if self.locked(agent) {
            return;
        }
        self.agents = if self.agents.has(agent) {
            self.agents.without(agent)
        } else if agent == CodeQuality && !self.agents.has(StaticChecks) {
            self.agents.with(StaticChecks)
        } else {
            self.agents.with(agent)
        };
    }

    fn replace(&mut self, chosen: AgentSet) {
        let kept = self.agents.iter().filter(|agent| self.locked(*agent));
        let new = chosen.iter().filter(|agent| !self.locked(*agent));
        self.agents = kept.chain(new).collect();
    }

    /// The form in which the agent of a row works, if it does.
    fn form(&self, row: OptionalAgent) -> Option<OptionalAgent> {
        let forms = self.agents.iter();
        forms.into_iter().find(|agent| agent.kind() == row.kind())
    }

    /// Why the orchestrator suggests the agent of a row.
    fn reason(&self, row: OptionalAgent) -> &str {
        let mut suggested = self.suggested.iter();
        suggested
            .find(|suggested| suggested.agent.kind() == row.kind())
            .map_or("", |suggested| &suggested.reason)
    }
}
