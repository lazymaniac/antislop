//! What led to where somebody stands, told from the beginning, a page at a
//! time: what their part is and why, what was there before, and what the
//! review changed. What the session is about is for those who lead it to
//! tell: the orchestrator and the planner. What happens now is the last page,
//! and [`talk`] tells it.

use super::brief::Brief;
use super::jobs::Job;
use super::talk::{self, Speech, listed, say};
use super::*;
use crate::lean::tui::view::{CheckWords, first_sentence};

const MY_PART: &str = "This is my part:";
const WHY_CHECK_ALL: &str = "Every part was checked on its own. Together they can still go wrong.";

/// How long somebody in focus takes to tell their story, for whoever turns
/// its pages.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(in crate::lean::tui) struct Tale {
    /// Ticks to read each page before the last one.
    pub(in crate::lean::tui) reading: Vec<u64>,
    /// What happens now cannot wait until the story is over.
    pub(in crate::lean::tui) urgent: bool,
}

impl Tale {
    pub(super) fn new(brief: &Brief<'_>) -> Self {
        /// Ticks to look at a page, and characters read in a tick.
        const LOOK: usize = 25;
        const PACE: f64 = 1.6;
        let reading = |page: Speech| {
            let letters: usize = page.iter().map(|sentence| sentence.width()).sum();
            (LOOK + (letters as f64 / PACE) as usize) as u64
        };
        Self {
            reading: pages(brief).into_iter().map(reading).collect(),
            urgent: brief.attention().calls()
                || brief.moment.is_some()
                || brief.quiet_minutes().is_some(),
        }
    }
}

/// The pages before the one about now, the first one first. None of them is
/// empty.
pub(super) fn pages(brief: &Brief<'_>) -> Vec<Speech> {
    let view = brief.view;
    let pages = match brief.stage {
        ORCHESTRATOR => vec![
            goal(view, "This is what we want to reach:"),
            way(view),
            so_far(view),
        ],
        crate::lean::PLANNER => vec![goal(view, "This is what we all work on:"), way(view)],
        AUDITOR => vec![audit(), so_far(view)],
        _ if brief.unit.task.is_none() => Vec::new(),
        _ => {
            let mut pages = vec![part(brief)];
            pages.extend(basis(brief));
            pages.push(course(brief));
            pages
        }
    };
    let pages = pages.into_iter().map(talk::cleaned);
    pages.filter(|page| !page.is_empty()).collect()
}

/// The last row of a bubble: which page of how many it is, and the keys that
/// turn it.
pub(super) fn foot(page: usize, pages: usize) -> String {
    let back = if page > 0 { "[,] back   " } else { "" };
    let on = if page + 1 < pages {
        "next"
    } else {
        "start over"
    };
    format!("{back}{}/{pages}   [.] {on}", page + 1)
}

fn goal(view: &View, headline: &str) -> Speech {
    if view.goal.is_empty() {
        return Speech::new();
    }
    say(headline, view.goal.as_str())
}

/// Whether `task` is a part of the work the planner split it into, not a
/// check of all of it or a comparison before one.
fn is_part(view: &View, task: &TaskRow) -> bool {
    view.task_meta.get(&task.id).is_none_or(|meta| {
        !meta.quality_gate && !meta.integration_batch && meta.options_for.is_none()
    })
}

/// How the plan gets to the goal: its sections, or its first tasks.
fn way(view: &View) -> Speech {
    let parts: Vec<_> = view
        .tasks
        .iter()
        .filter(|task| is_part(view, task))
        .collect();
    let headline = match parts.len() {
        0 => return Speech::new(),
        1 => "One task leads there:".into(),
        count => format!("{count} tasks lead there:"),
    };
    let mut sections: Vec<(&str, usize, usize)> = Vec::new();
    for task in &parts {
        let name = task.section.as_deref().unwrap_or_default().trim();
        let done = usize::from(task.status == status::APPROVED);
        match sections.iter_mut().find(|(known, _, _)| *known == name) {
            Some((_, tasks, ready)) => (*tasks, *ready) = (*tasks + 1, *ready + done),
            None => sections.push((name, 1, done)),
        }
    }
    let named = sections.iter().all(|(name, _, _)| !name.is_empty());
    if !named || sections.len() < 2 {
        return listed(headline, parts.iter().map(|task| task.name()), 6);
    }
    let sections: Vec<String> = sections
        .into_iter()
        .map(|(name, tasks, ready)| {
            let many = if tasks == 1 { "" } else { "s" };
            let ready = match ready {
                0 => String::new(),
                _ if ready == tasks => ", done".into(),
                _ => format!(", {ready} done"),
            };
            format!("{name}: {tasks} task{many}{ready}")
        })
        .collect();
    listed(headline, sections.iter().map(String::as_str), 8)
}

/// The finished `task` with what it brought in a sentence: that of the plan,
/// which every plan tells the user.
fn brought(view: &View, task: &TaskRow) -> String {
    let planned = task.summary.as_deref();
    let planned = planned.filter(|summary| !summary.trim().is_empty());
    let told = planned.or_else(|| view.handed_in(task));
    match sentence(told.unwrap_or_default()) {
        told if told.is_empty() => task.name().to_owned(),
        told => format!("{}: {told}", task.name()),
    }
}

/// The first sentence of `text`, whole.
fn sentence(text: &str) -> String {
    let mut sentence = first_sentence(text);
    if sentence.ends_with(|last: char| last.is_alphanumeric() || "`”\")’".contains(last)) {
        sentence.push('.');
    }
    sentence
}

/// What the finished parts brought, the last of them in the plan's order.
fn so_far(view: &View) -> Speech {
    const MOST: usize = 3;
    let ready = |task: &&TaskRow| task.status == status::APPROVED && is_part(view, task);
    let ready: Vec<_> = view.tasks.iter().filter(ready).collect();
    let headline = match ready.len() {
        0 => return Speech::new(),
        1..=MOST => "This is what we have by now:".into(),
        count => format!("We have {count} parts by now. The last of them:"),
    };
    let last = ready[ready.len().saturating_sub(MOST)..].iter();
    let last: Vec<String> = last.map(|task| brought(view, task)).collect();
    listed(headline, last.iter().map(String::as_str), MOST)
}

/// The finished work the task stands on with what each of it brought, a few
/// at a time. Where everything comes together the names have to do.
fn basis(brief: &Brief<'_>) -> Vec<Speech> {
    const PAGE: usize = 3;
    const TOLD: usize = 2 * PAGE;
    let view = brief.view;
    let Some(task) = brief.subject() else {
        return Vec::new();
    };
    let ready: Vec<_> = task
        .depends_on
        .iter()
        .filter_map(|id| view.tasks.iter().find(|task| task.id == *id))
        .filter(|task| task.status == status::APPROVED)
        .collect();
    if ready.len() > TOLD {
        let headline = format!("{} parts are ready, and here they meet:", ready.len());
        return vec![listed(headline, ready.iter().map(|task| task.name()), PAGE)];
    }
    let first = match brief.job {
        Job::Reviewer => "It builds on what was ready before:",
        _ => "I build on what was ready before me:",
    };
    let headlines = std::iter::once(first).chain(std::iter::repeat("And on this:"));
    let pages = headlines.zip(ready.chunks(PAGE));
    pages
        .map(|(headline, ready)| {
            let ready: Vec<_> = ready.iter().map(|task| brought(view, task)).collect();
            listed(headline, ready.iter().map(String::as_str), PAGE)
        })
        .collect()
}

/// What the task is, in the words of the plan.
fn what(brief: &Brief<'_>) -> Option<String> {
    let task = brief.subject()?;
    let summary = task.summary.as_deref().unwrap_or_default().trim();
    Some(if summary.is_empty() {
        task.name().to_owned()
    } else {
        summary.to_owned()
    })
}

/// What the task is and why the plan needs it.
fn part(brief: &Brief<'_>) -> Speech {
    let (Some(task), Some(what)) = (brief.subject(), what(brief)) else {
        return Speech::new();
    };
    let headline = match brief.job {
        Job::Reviewer => "This is the part I check:",
        Job::SolutionsEngineer => "I look for the best way to do this part:",
        _ => MY_PART,
    };
    let checks_all = brief
        .view
        .task_meta
        .get(&task.id)
        .is_some_and(|meta| meta.quality_gate);
    let why = if checks_all {
        WHY_CHECK_ALL.into()
    } else if brief.state == State::Done || sentence(&what) != clean_line(&what) {
        // The plan tells why, or it is said with what came of the task.
        String::new()
    } else {
        let names = followers(brief.view, task);
        names.map_or_else(String::new, |names| {
            format!("{names} cannot start without it.")
        })
    };
    vec![headline.into(), what, why]
}

/// The part of the auditor, which no plan has as a task.
fn audit() -> Speech {
    let what = "I check whether all of it together is what we wanted to reach.";
    vec![MY_PART.into(), what.into(), WHY_CHECK_ALL.into()]
}

/// The part somebody works on in a few words, for whoever only passes by.
pub(super) fn part_in_short(brief: &Brief<'_>) -> Option<Speech> {
    let what = sentence(&what(brief)?);
    Some(talk::cleaned(say(MY_PART, what)))
}

/// The tasks that build on `task`, by their names.
fn followers(view: &View, task: &TaskRow) -> Option<String> {
    const MOST: usize = 2;
    let off = [status::SKIPPED, status::CANCELLED, status::REVISED];
    let builds = |other: &&TaskRow| {
        other.depends_on.contains(&task.id)
            && is_part(view, other)
            && !off.contains(&other.status.as_str())
    };
    let names: Vec<_> = view
        .tasks
        .iter()
        .filter(builds)
        .map(|other| format!("“{}”", other.name()))
        .collect();
    match names.len() {
        0 => None,
        1..=MOST => Some(names.join(" and ")),
        count => Some(format!(
            "{} and {} more",
            names[..MOST].join(", "),
            count - MOST
        )),
    }
}

/// Who builds on the finished part.
pub(super) fn what_comes_of_it(brief: &Brief<'_>) -> Option<String> {
    let names = followers(brief.view, brief.subject()?)?;
    let verb = if names.contains("” and ") || names.contains("”, ") {
        "build"
    } else {
        "builds"
    };
    Some(format!("{names} {verb} on it."))
}

/// What the review did not accept at first and what holds since.
fn course(brief: &Brief<'_>) -> Speech {
    const MOST: usize = 3;
    let Some(story) = brief.story() else {
        return Speech::new();
    };
    let returned = story.rounds().iter().flat_map(|round| &round.rejected);
    let repaired: Vec<String> = returned
        .filter(|(check, _)| story.holds(check) == Some(true))
        .map(
            |(check, issue)| match (issue.as_str(), brief.check(check)) {
                ("", CheckWords::Goal) => "The goal was not met yet.".into(),
                ("", CheckWords::Holds(text)) => sentence(text),
                ("", CheckWords::Flaw(name)) => name.to_owned(),
                ("", CheckWords::Own(_)) => "Something the review found on its own.".into(),
                (issue, _) => sentence(issue),
            },
        )
        .collect();
    if repaired.is_empty() {
        return Speech::new();
    }
    let headline = match brief.job {
        Job::Reviewer => "I sent it back for this, and it is right now:",
        _ => "The review sent it back for this, and it is right now:",
    };
    listed(headline, repaired.iter().map(String::as_str), MOST)
}
