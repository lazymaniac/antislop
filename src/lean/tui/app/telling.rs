//! Whoever is in focus tells their story. Its pages turn by themselves until
//! it reaches the present, or as the user turns them.

use super::super::work_units::WorkUnits;
use super::super::*;
use graph::Tale;
use std::collections::HashSet;

/// How far the story of the card in focus is told.
#[derive(Debug, Default)]
pub(in crate::lean::tui) struct Telling {
    card: String,
    at: At,
    /// The cards whose stories were told to the end.
    told: HashSet<String>,
    /// The user knows what the session is about.
    knows_goal: bool,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
enum At {
    /// The pages turn by themselves. This one, if there is any yet, is on
    /// since that tick.
    Turning(Option<usize>, u64),
    /// The user turned to this page and reads it as long as it takes.
    Page(usize),
    /// The story is told, and what happens now is on.
    #[default]
    Now,
}

impl Telling {
    /// The page of `tale` to show for `card` at `tick`. The one after the
    /// last of its pages tells what happens now.
    fn page(&mut self, card: &str, tale: &Tale, tick: u64) -> usize {
        let now = tale.reading.len();
        if self.card != card {
            self.card = card.to_owned();
            self.at = if self.told.contains(card) {
                At::Now
            } else {
                At::Turning(None, tick)
            };
        }
        match self.at {
            At::Page(page) => page.min(now),
            At::Now => now,
            // The story waits meanwhile.
            At::Turning(page, _) if tale.urgent => {
                self.at = At::Turning(page, tick);
                now
            }
            At::Turning(page, mut since) => {
                let first = usize::from(tale.opens_with_goal && self.knows_goal);
                let mut page = page.unwrap_or(first);
                while let Some(reading) = tale.reading.get(page) {
                    if tick.saturating_sub(since) < *reading {
                        self.at = At::Turning(Some(page), since);
                        return page;
                    }
                    self.knows_goal |= page == 0 && tale.opens_with_goal;
                    since += reading;
                    page += 1;
                }
                self.at = At::Now;
                self.told.insert(card.to_owned());
                now
            }
        }
    }

    /// Turns one page of a story with `pages` pages before the last one.
    /// After the last one it starts over.
    fn turn(&mut self, page: usize, pages: usize, forward: bool) {
        let page = match (page, forward) {
            (page, true) if page >= pages => 0,
            (page, true) => page + 1,
            (page, false) => page.saturating_sub(1),
        };
        self.at = if page == pages {
            At::Now
        } else {
            At::Page(page)
        };
    }
}

impl App {
    /// The page of its story that the card in focus is at.
    pub(in crate::lean::tui) fn told_page(&mut self, units: &WorkUnits) -> Option<usize> {
        if !self.office_layout() {
            return None;
        }
        let unit = units.for_stage(&self.selected)?;
        let tale = graph::tale(&self.view, unit);
        let tick = self.scene_tick();
        Some(self.telling.page(&unit.card, &tale, tick))
    }

    /// Turns a page of the story in focus, or says where there is one.
    pub(in crate::lean::tui) fn turn_page(&mut self, forward: bool) {
        let units = WorkUnits::new(&self.view);
        let Some(page) = self.told_page(&units) else {
            let hint =
                "Agents tell their story in the office: \u{201c}Graph style\u{201d} in the palette";
            self.notice = Some(hint.into());
            return;
        };
        let unit = units.for_stage(&self.selected);
        let pages = unit.map_or(0, |unit| graph::tale(&self.view, unit).reading.len());
        if pages > 0 {
            self.telling.turn(page, pages, forward);
        } else {
            self.notice = Some("There is no story to tell yet".into());
        }
    }
}

#[cfg(test)]
mod tests;
