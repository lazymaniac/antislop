//! What is going on in one room, in the words the user reads: how the work
//! stands, what holds it back and what can be done about it.

use super::jobs::Job;
use super::props::{Board, Note};
use super::*;
use crate::lean::code_review::AgentWork;
use crate::lean::tui::view::{CheckWords, ReviewChecks, Story, review_desk};
use crate::lean::tui::{taskinfo, unblock};
use std::borrow::Cow;

/// Why a unit in trouble stopped, the most urgent first.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum Stop {
    /// Only the user can move it on.
    NeedsUser,
    Failed,
    /// The orchestrator is working out what to do.
    Coordinating,
}

/// What a unit of the work asks of the user right now, the most first.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Attention {
    /// It stands still until the user decides or helps.
    NeedsUser,
    /// It stopped, and the user can start it again.
    Failed,
    /// It stopped, and the orchestrator works out what to do.
    Blocked,
    Working,
    Reviewing,
    Waiting,
    Done,
}

impl Attention {
    /// The sign and the words for `count` units like this, of `all` tasks.
    pub(in crate::lean::tui) fn count(self, count: usize, all: usize, theme: &Theme) -> String {
        let glyphs = theme.glyphs();
        match self {
            Self::NeedsUser if count == 1 => "! 1 needs you".into(),
            Self::NeedsUser => format!("! {count} need you"),
            Self::Failed => format!("{} {count} failed", glyphs.failed),
            Self::Blocked => format!("{} {count} blocked", glyphs.paused),
            Self::Working => format!(
                "{} {count} working",
                theme.status_glyph(Health::Working.name())
            ),
            Self::Reviewing => format!("{} {count} reviewing", glyphs.reviewer),
            Self::Waiting => format!(
                "{} {count} waiting",
                theme.status_glyph(Health::Idle.name())
            ),
            Self::Done => format!("{} {count} of {all} done", glyphs.done),
        }
    }

    pub(in crate::lean::tui) const ALL: [Self; 7] = [
        Self::NeedsUser,
        Self::Failed,
        Self::Blocked,
        Self::Working,
        Self::Reviewing,
        Self::Waiting,
        Self::Done,
    ];

    /// Whether the user has something to do here.
    pub(in crate::lean::tui) fn calls(self) -> bool {
        matches!(self, Self::NeedsUser | Self::Failed)
    }

    /// Whether an agent is at it.
    pub(in crate::lean::tui) fn at_work(self) -> bool {
        matches!(self, Self::Working | Self::Reviewing)
    }

    /// Whether nothing happens here.
    pub(in crate::lean::tui) fn is_quiet(self) -> bool {
        matches!(self, Self::Waiting | Self::Done)
    }
}

pub(super) struct Brief<'a> {
    pub(super) view: &'a View,
    pub(super) unit: &'a WorkUnit,
    /// The stage somebody works on, or worked on last.
    pub(super) stage: &'a str,
    pub(super) job: Job,
    pub(super) state: State,
    pub(super) act: Act,
    /// The task of that stage.
    pub(super) task: Option<&'a TaskRow>,
    /// What just happened to the unit, and how many milliseconds ago.
    pub(super) moment: Option<(Moment, i64)>,
}

impl<'a> Brief<'a> {
    pub(super) fn new(view: &'a View, unit: &'a WorkUnit) -> Self {
        let stage = unit.active_stage(view).id.0.as_str();
        let task = task_of(view, stage);
        let job = Job::of(view, stage);
        Self {
            view,
            unit,
            stage,
            job,
            state: state(view, unit, stage, task),
            act: act(view, stage, job, task),
            task,
            moment: unit.task.as_deref().and_then(|task| view.moment(task)),
        }
    }

    pub(super) fn is_held(&self) -> bool {
        held(self.view, self.unit)
    }

    /// Whether nothing goes on here, so that the room may be closed. `None`
    /// for one that never is.
    pub(super) fn rests(&self) -> Option<bool> {
        use crate::lean::tui::work_units::WorkUnitId;
        if self.unit.id == WorkUnitId::Orchestration || self.state == State::Asking {
            return None;
        }
        let rests = match self.state {
            State::Failed => return None,
            State::Done | State::Planned => true,
            State::Waiting => self.is_held() || self.unit.health(self.view) == Health::Idle,
            _ => false,
        };
        Some(rests && self.moment.is_none())
    }

    /// How the room looks. Nobody waits where there is nothing left to do.
    pub(super) fn scenery(&self) -> State {
        match self.state {
            State::Waiting if self.is_off() => State::Done,
            state => state,
        }
    }

    /// Whether the task is not done and will not be.
    pub(super) fn is_off(&self) -> bool {
        let off = [status::SKIPPED, status::CANCELLED, status::REVISED];
        self.task
            .is_some_and(|task| off.contains(&task.status.as_str()))
    }

    /// What stands beside the title of a closed room: the result, or what
    /// has to happen first.
    pub(super) fn outcome(&self, theme: &Theme) -> String {
        if self.state != State::Waiting {
            return self.result();
        }
        match self.waiting_on()[..] {
            [] => self.standing(theme).1.into_owned(),
            _ if self.is_held() || self.is_off() => self.standing(theme).1.into_owned(),
            [only] => format!("after {only}"),
            ref several => format!("after {} tasks", several.len()),
        }
    }

    /// When the provider limit that parked the agent resets.
    pub(super) fn parked(&self) -> Option<&'a str> {
        let parked = self.view.agents.get(self.stage)?.parked.as_deref()?;
        Some(parked.strip_prefix("parked — ").unwrap_or(parked))
    }

    /// The task whose round and checks the room shows: the unit's own, also
    /// while somebody still compares the options for it.
    pub(super) fn subject(&self) -> Option<&'a TaskRow> {
        let own = self.unit.task.as_deref();
        let own = own.and_then(|id| self.view.tasks.iter().find(|task| task.id == id));
        own.or(self.task)
    }

    pub(super) fn round(&self) -> u64 {
        self.subject().map_or(0, |task| task.round)
    }

    pub(super) fn checks(&self) -> Option<&'a ReviewChecks> {
        self.view.review_checks.get(&self.subject()?.id)
    }

    pub(super) fn story(&self) -> Option<&'a Story> {
        self.view.stories.get(&self.subject()?.id)
    }

    /// How many checks held and how many there are, as far as is known.
    pub(super) fn tally(&self) -> Option<(usize, usize)> {
        let task = self.subject()?;
        // The goal is a check, too.
        let criteria = self.criteria().map_or(0, |criteria| criteria.len() + 1);
        if let Some(checks) = self.checks() {
            return Some((checks.ok(), checks.known.max(criteria)));
        }
        let count = |name: &str| {
            let coverage = task.obligations.as_ref();
            coverage.and_then(|coverage| coverage[name].as_u64())
        };
        if let Some(total) = count("total") {
            let ok = count("ok").unwrap_or(0) + count("na").unwrap_or(0);
            return Some((ok as usize, total as usize));
        }
        let ok = if task.status == status::APPROVED {
            criteria
        } else {
            0
        };
        (criteria > 1).then_some((ok, criteria))
    }

    fn criteria(&self) -> Option<&'a [crate::lean::tasks::AcceptanceCriterion]> {
        let meta = self.view.task_meta.get(&self.subject()?.id)?;
        Some(&meta.acceptance_criteria)
    }

    /// What the check `code` is about.
    pub(super) fn check(&self, code: &str) -> CheckWords<'a> {
        let task = self.subject().map_or("", |task| task.id.as_str());
        self.view.check_words(task, code)
    }

    /// The board in the room. It holds eight notes: every kind of result has
    /// one at least, and what did not hold is never crowded out.
    pub(super) fn board(&self) -> Board {
        const NOTES: usize = 8;
        let (ok, total) = self.tally().unwrap_or_default();
        let wrong = self.checks().map_or(0, |checks| checks.rejected().count());
        let open = total.saturating_sub(ok + wrong);
        let share = |count: usize| {
            if total <= NOTES {
                count
            } else {
                (count * NOTES / total).max(count.min(1))
            }
        };
        let (wrong, open) = (share(wrong).min(NOTES), share(open));
        let ok = share(ok).min(NOTES - wrong);
        let open = open.min(NOTES - wrong - ok);
        let mending = self.state == State::Working;
        let bad = if mending {
            Note::InRepair
        } else {
            Note::Rejected
        };
        let mut notes = vec![Note::Passed; ok];
        notes.extend(vec![bad; wrong]);
        notes.extend(vec![Note::Open; open]);
        Board {
            notes,
            round: self.round(),
            tasks: score(self.view),
        }
    }

    pub(super) fn stop(&self) -> Stop {
        self.unit
            .stages
            .iter()
            .filter_map(|stage| task_of(self.view, &stage.id.0))
            .filter_map(stop_of)
            .min()
            // An agent that reports an error before its task does.
            .unwrap_or(Stop::Failed)
    }

    pub(super) fn attention(&self) -> Attention {
        match self.state {
            State::Asking => Attention::NeedsUser,
            State::Failed => match self.stop() {
                Stop::NeedsUser => Attention::NeedsUser,
                Stop::Failed => Attention::Failed,
                Stop::Coordinating => Attention::Blocked,
            },
            State::Working => Attention::Working,
            State::Reviewing => Attention::Reviewing,
            State::Done => Attention::Done,
            State::Waiting | State::Planned | State::Shared => Attention::Waiting,
        }
    }

    /// The state as a sign and in words, so it never depends on color alone.
    /// What the user has to act on comes first, then what holds the work back.
    /// Why it is so is what the people say, and stands nowhere else.
    pub(super) fn standing(&self, theme: &Theme) -> (String, Cow<'a, str>) {
        let (sign, state) = self.stands(theme);
        match self.quiet_minutes() {
            Some(minutes) => (sign, format!("quiet for {minutes} min").into()),
            None => (sign, state.into()),
        }
    }

    fn stands(&self, theme: &Theme) -> (String, &'a str) {
        let view = self.view;
        let health = self.unit.health(view);
        let status = self.task.map_or("", |task| task.status.as_str());
        let sign = |health: Health| theme.status_glyph(health.name()).to_owned();
        let paused = theme.glyphs().paused.to_owned();
        let checked = self.task.filter(|task| task.check.is_some());
        match self.state {
            State::Asking => ("!".into(), "needs your decision"),
            State::Failed => match self.stop() {
                Stop::NeedsUser => ("!".into(), "needs you"),
                Stop::Coordinating => (paused, "blocked"),
                Stop::Failed => (theme.glyphs().failed.into(), "failed"),
            },
            State::Done => (sign(health), "done"),
            _ if self.is_held() => (paused, "held"),
            _ if let Some(task) = checked => (sign(health), taskinfo::state_label(task)),
            // A parked agent leaves its task waiting, but goes on by itself.
            _ if self.parked().is_some() => (paused, "parked"),
            _ if status == status::WAITING => (paused, "waiting"),
            State::Waiting if view.paused => (paused, "paused"),
            _ if view.queued_position(self.stage).is_some() => {
                (health::stage_glyph(view, self.stage, theme), "in line")
            }
            State::Working | State::Reviewing => {
                let doing = view.doing.get(self.stage).map(|doing| doing_label(*doing));
                // Checking somebody's work is not doing it.
                if self.state == State::Reviewing {
                    (theme.glyphs().reviewer.into(), doing.unwrap_or("reviewing"))
                } else {
                    (sign(health), doing.unwrap_or("working"))
                }
            }
            _ => match status {
                status::SKIPPED | status::CANCELLED | status::REVISED => {
                    ("–".into(), status_label(status))
                }
                status::PROPOSED => (sign(health), status),
                _ => (sign(health), health.name()),
            },
        }
    }

    /// The tasks a queued one still waits for, by their titles.
    pub(super) fn waiting_on(&self) -> Vec<&'a str> {
        self.task
            .map_or_else(Vec::new, |task| taskinfo::waiting_on_names(self.view, task))
    }

    /// How many tasks wait for this one, if it is the `most` awaited of all
    /// and somebody has begun it.
    pub(super) fn queue(&self, most: Option<(&str, usize)>) -> usize {
        if matches!(self.state, State::Waiting | State::Done | State::Planned) {
            return 0;
        }
        let own = self.unit.task.as_deref();
        most.filter(|(task, _)| own == Some(*task))
            .map_or(0, |(_, waiting)| waiting)
    }

    /// For how many minutes nothing has come from whoever works here, once
    /// that is unusual.
    pub(super) fn quiet_minutes(&self) -> Option<u64> {
        let works = matches!(self.state, State::Working | State::Reviewing);
        let checked = self.task.is_some_and(|task| task.check.is_some());
        (works && !checked).then(|| self.view.quiet_minutes(self.stage))?
    }

    /// Whoever only waits for a command is awake.
    pub(super) fn dozes(&self) -> bool {
        self.act != Act::Run && self.quiet_minutes().is_some()
    }

    /// What the agent says it does, in its own words, once it has any.
    pub(super) fn own_words(&self) -> &'a str {
        let agent = self.view.agents.get(self.stage);
        let words = agent.map_or("", |agent| agent.activity.trim());
        if words == "starting turn" { "" } else { words }
    }

    /// What whoever is here works on in a code review.
    pub(super) fn review_work(&self) -> Option<&'a AgentWork> {
        self.view.agents.get(self.stage)?.review.as_ref()
    }

    /// The CLI and the model at work here.
    pub(super) fn model(&self) -> Option<String> {
        let agent = self.view.agents.get(self.stage)?;
        let model = agent.model.as_deref().unwrap_or_default();
        let who = [agent.provider.as_str(), model];
        let who: Vec<_> = who.into_iter().filter(|part| !part.is_empty()).collect();
        (!who.is_empty()).then(|| clean(&who.join(" · ")))
    }

    /// What the user can do about a unit that stopped.
    pub(super) fn action(&self) -> Option<String> {
        if self.state == State::Asking {
            return Some(match self.unit.decisions(self.view) {
                0 | 1 => "answer below".into(),
                count => format!("{count} decisions · answer below"),
            });
        }
        // The auditor has no task: the view knows whether it can be retried.
        if self.stage == AUDITOR && self.view.audit_retryable() {
            return Some("u unblocks".into());
        }
        if self.state != State::Failed {
            let waits = self.parked().is_none()
                && self.task.is_some_and(|task| task.status == status::WAITING);
            return waits.then(|| "u unblocks".into());
        }
        if self.stop() == Stop::Coordinating {
            return Some("with orchestrator".into());
        }
        self.way_to_recovery()
    }

    /// Recovery opens only for a task that says it stopped, and `u` asks for
    /// the task of the stage in the room. Another stage has to be chosen first.
    fn way_to_recovery(&self) -> Option<String> {
        let urgency = |stage: &str| {
            task_of(self.view, stage)
                .filter(|task| unblock::is_blocked(&task.status))
                .map(|task| (stop_of(task).is_none(), stop_of(task)))
        };
        let (most, stopped) = self
            .unit
            .stages
            .iter()
            .filter_map(|stage| Some((urgency(&stage.id.0)?, &stage.id.0)))
            .min_by_key(|(urgency, _)| *urgency)?;
        Some(if urgency(self.stage) == Some(most) {
            "u unblocks".into()
        } else {
            format!("Tab to {} · u", Job::of(self.view, stopped).title())
        })
    }

    /// How many checks hold, or how much is planned.
    pub(super) fn result(&self) -> String {
        let (_, total) = score(self.view);
        match self.tally().filter(|_| self.unit.task.is_some()) {
            Some((0, total)) if self.checks().is_none() => format!("{total} checks"),
            Some((ok, total)) => format!("✓ {ok}/{total}"),
            None if total == 0 => String::new(),
            None if self.stage == crate::lean::PLANNER => format!("{total} tasks"),
            None => String::new(),
        }
    }

    /// The round the work is in, and the comments still open on it.
    pub(super) fn history(&self) -> String {
        let mut parts = Vec::new();
        let comments = self
            .unit
            .stages
            .iter()
            .flat_map(|stage| self.view.comments_on(&stage.id.0))
            .filter(|comment| comment.status == "open")
            .count();
        match comments {
            0 => {}
            1 => parts.push("1 comment".into()),
            count => parts.push(format!("{count} comments")),
        }
        if self.unit.task.is_some() && self.round() > 0 {
            parts.push(format!("round {}", self.round()));
        }
        parts.join(" · ")
    }
}

/// Finished tasks and all tasks of the plan.
pub(super) fn score(view: &View) -> (usize, usize) {
    let done = view
        .tasks
        .iter()
        .filter(|task| task.status == status::APPROVED);
    (done.count(), view.tasks.len())
}

/// The user holds this unit's task back.
fn held(view: &View, unit: &WorkUnit) -> bool {
    unit.task
        .as_deref()
        .and_then(|id| view.task_meta.get(id))
        .is_some_and(|meta| meta.deferred)
}

fn state(view: &View, unit: &WorkUnit, stage: &str, task: Option<&TaskRow>) -> State {
    if unit.decisions(view) > 0 {
        return State::Asking;
    }
    let reviews = matches!(stage, PLAN_REVIEWER | AUDITOR)
        || review_desk(stage).is_some()
        || task_role(stage).is_some_and(|(_, reviewer)| reviewer);
    match unit.health(view) {
        Health::Problem => State::Failed,
        Health::Done => State::Done,
        _ if held(view, unit) => State::Waiting,
        Health::Working if view.paused || view.queued_position(stage).is_some() => State::Waiting,
        Health::Working if reviews => State::Reviewing,
        Health::Working => State::Working,
        Health::Idle if task.is_some_and(|task| task.status == status::PROPOSED) => State::Planned,
        Health::Waiting | Health::Idle => State::Waiting,
    }
}

/// The work on the screens, as far as the agent's CLI shows it.
fn act(view: &View, stage: &str, job: Job, task: Option<&TaskRow>) -> Act {
    if task.is_some_and(|task| task.check.is_some()) {
        return Act::Run;
    }
    match view.doing.get(stage) {
        Some(Doing::Thinking) => Act::Think,
        Some(Doing::Reading) => Act::Read,
        Some(Doing::Searching) => Act::Search,
        Some(Doing::Editing) => Act::Edit,
        Some(Doing::Running) => Act::Run,
        Some(Doing::Browsing) => Act::Browse,
        Some(Doing::Planning) => Act::Plan,
        Some(Doing::Talking) => Act::Talk,
        None => job.usual(),
    }
}

fn doing_label(doing: Doing) -> &'static str {
    match doing {
        Doing::Thinking => "thinking",
        Doing::Reading => "reading files",
        Doing::Searching => "searching the code",
        Doing::Editing => "editing files",
        Doing::Running => "running a command",
        Doing::Browsing => "browsing the web",
        Doing::Planning => "updating the plan",
        Doing::Talking => "making a call",
    }
}

fn stop_of(task: &TaskRow) -> Option<Stop> {
    match task.status.as_str() {
        status::NEEDS_USER => Some(Stop::NeedsUser),
        status::FAILED => Some(Stop::Failed),
        status::COORDINATING => Some(Stop::Coordinating),
        _ => None,
    }
}
