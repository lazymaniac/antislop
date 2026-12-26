//! The graph keeps whoever works in focus, until the user looks elsewhere.

use super::super::input_owner::{InputKind, InputOwner};
use super::super::work_units::{WorkUnit, WorkUnitId};
use super::super::*;
use graph::Attention;
use std::time::{Duration, Instant};

/// What the graph put in focus on its own.
#[derive(Debug, Clone, PartialEq)]
pub(in crate::lean::tui) struct Follow {
    /// The card it chose. Once another one is selected, whoever selected it
    /// has decided what to look at, and the graph stays there.
    card: Option<String>,
    /// The newest prompt for the user it went to.
    prompt: Option<u64>,
    /// It stays where it is until then.
    rests_until: Option<Instant>,
}

impl Default for Follow {
    fn default() -> Self {
        Self {
            card: Some(ORCHESTRATOR.into()),
            prompt: None,
            rests_until: None,
        }
    }
}

impl Follow {
    /// So long nothing moves after the user pressed a key or used the mouse.
    const USER_PAUSE: Duration = Duration::from_secs(4);
    /// So long a card stays in focus at least.
    const STAY: Duration = Duration::from_secs(3);

    pub(in crate::lean::tui) fn rest(&mut self) {
        self.rests_until = Some(Instant::now() + Self::USER_PAUSE);
    }

    pub(in crate::lean::tui) fn stop(&mut self) {
        self.card = None;
    }
}

/// The units of the graph on screen, with what they ask of the user.
fn shown_units<'a>(view: &View, graph: &'a Graph) -> Vec<(&'a WorkUnit, Attention)> {
    let shown = |unit: &&WorkUnit| graph.node(&unit.card).is_some_and(|node| node.visible);
    let units = graph.work.units.iter().filter(shown);
    units
        .map(|unit| (unit, graph::attention(view, unit)))
        .collect()
}

/// The tasks come before those who plan and check them, and the orchestrator,
/// who is busy whenever anybody is, comes last.
fn rank(unit: &WorkUnit) -> u8 {
    match unit.id {
        WorkUnitId::Task(_) => 0,
        WorkUnitId::Orchestration => 2,
        _ => 1,
    }
}

impl App {
    /// Whether the graph moves on its own to whoever works.
    pub(in crate::lean::tui) fn follows_work(&self) -> bool {
        self.graph_follow.card.as_ref() == Some(&self.selected)
    }

    /// Selects `card` in place of one that is gone or part of another now.
    /// That is nobody's choice, so it does not end the following.
    pub(in crate::lean::tui) fn replace_selection(&mut self, card: String) {
        let follows = self.follows_work();
        self.selected = card;
        if follows {
            self.graph_follow.card = Some(self.selected.clone());
        }
    }

    /// Moves the focus to who asks something new, or else to the first at
    /// work once the one in focus is through.
    pub(in crate::lean::tui) fn follow_work(&mut self, graph: &Graph) {
        if !self.follows_work() || !self.may_move_focus() {
            return;
        }
        let units = shown_units(&self.view, graph);
        let newest = self.newest_prompt_arrival();
        let asks = (newest > self.graph_follow.prompt)
            .then(|| {
                let mut units = units.iter();
                units.find(|(unit, _)| unit.decisions(&self.view) > 0)
            })
            .flatten();
        let stays = units.iter().any(|(unit, attention)| {
            unit.card == self.selected
                && unit.id != WorkUnitId::Orchestration
                && (attention.at_work() || attention.calls())
        });
        let first = |wanted: fn(Attention) -> bool| {
            let units = units.iter().filter(|(_, attention)| wanted(*attention));
            units.min_by_key(|(unit, _)| rank(unit))
        };
        let next = match asks {
            None if stays => None,
            None => first(Attention::at_work).or_else(|| first(Attention::calls)),
            asks => asks,
        };
        let next = next.map(|(unit, _)| unit.card.clone());
        self.graph_follow.prompt = self.graph_follow.prompt.max(newest);
        if let Some(card) = next.filter(|card| *card != self.selected) {
            self.graph_follow.rests_until = Some(Instant::now() + Follow::STAY);
            self.focus_card(graph, card);
        }
    }

    /// Nothing on screen depends on the card in focus staying the same.
    fn may_move_focus(&self) -> bool {
        use InputOwner::*;
        let rests = self.graph_follow.rests_until;
        let owner = self.input_owner(InputKind::Key);
        self.graph_expanded.is_none()
            && self.graph_anim.is_none()
            && self.graph_link_source.is_none()
            && self.details.is_none()
            && self.diff.is_none()
            && matches!(owner, Navigation | Composer | Decision | Interview)
            && !self.history_replay_pending()
            && rests.is_none_or(|until| until <= Instant::now())
    }

    /// Selects `card` in the middle of the view and goes on following there.
    fn focus_card(&mut self, graph: &Graph, card: String) {
        self.select_node(card);
        self.graph_follow.card = Some(self.selected.clone());
        self.graph_revealed = None;
        if let (Some(node), Some((_, height))) = (graph.node(&self.selected), self.graph_viewport) {
            self.offset.1 = node.mid_y().saturating_sub(height / 2);
        }
    }

    /// Goes to the next one who needs the user or works, or only to those of
    /// one `kind`; from a card the user chose, back to the most important.
    pub(in crate::lean::tui) fn focus_next(&mut self, kind: Option<Attention>) {
        let graph = self.graph_for_key();
        let mut units = shown_units(&self.view, &graph);
        units.retain(|(_, attention)| match kind {
            Some(kind) => *attention == kind,
            None => attention.calls() || attention.at_work(),
        });
        units.sort_by_key(|(unit, attention)| (*attention, rank(unit)));
        let current = units
            .iter()
            .position(|(unit, _)| unit.card == self.selected);
        let next = match current {
            Some(index) if kind.is_some() || self.follows_work() => (index + 1) % units.len(),
            _ => 0,
        };
        let Some((unit, attention)) = units.get(next) else {
            self.notice = Some("Nobody works or needs you right now".into());
            return;
        };
        let (card, quiet) = (unit.card.clone(), attention.is_quiet());
        self.focus_card(&graph, card);
        self.set_focus(Focus::Graph);
        if quiet {
            // Looking at who rests is a choice, not something to leave again.
            self.graph_follow.stop();
        }
    }
}

#[cfg(test)]
mod tests;
