//! What people say. Every line comes from the work itself: the check they
//! repair, what they wait for, why they stopped. What stands below the room
//! (the task, the state, the round, the count of checks) they do not repeat.
//! Nobody has to know a check by its code: they say what it is about.

use super::brief::Brief;
use super::jobs::Job;
use super::story;
use super::*;
use crate::lean::code_review::{AgentWork, Step};
use crate::lean::tui::view::CheckWords;

pub(super) mod ci;

/// Columns of a bubble's text: of a few words, and of a whole story.
pub(super) const COLUMNS: usize = 34;
pub(super) const WIDE: usize = 56;
/// Rows of a small bubble, and of the longest story.
pub(super) const SMALL: usize = 3;
pub(super) const TALL: usize = 14;
/// Ticks until somebody at work says something else.
const TICKS_PER_LINE: u64 = 400;

/// Sentences, each on rows of its own. Empty ones are not said.
pub(super) type Speech = Vec<String>;

pub(super) fn say(first: impl Into<String>, second: impl Into<String>) -> Speech {
    vec![first.into(), second.into()]
}

fn tell(sentence: impl Into<String>) -> Speech {
    vec![sentence.into()]
}

/// Everything the person in the room has to say, each time sentence by
/// sentence.
pub(super) fn lines(brief: &Brief<'_>) -> Vec<Speech> {
    topics(brief).into_iter().map(cleaned).collect()
}

/// `speech` as it is said, without empty sentences.
pub(super) fn cleaned(speech: Speech) -> Speech {
    let sentences = speech.iter().map(|sentence| clean_line(sentence));
    sentences.filter(|sentence| !sentence.is_empty()).collect()
}

/// What of it they say at `tick`.
pub(super) fn speech(brief: &Brief<'_>, tick: u64) -> Speech {
    pick(brief, lines(brief), tick)
}

/// What of it is heard at `tick` by whoever only passes by: people at work
/// also say what they work on, as nobody asks them for their story.
pub(super) fn overheard(brief: &Brief<'_>, tick: u64) -> Speech {
    let mut lines = lines(brief);
    if brief.attention().at_work() && brief.moment.is_none() && brief.quiet_minutes().is_none() {
        lines.extend(story::part_in_short(brief));
    }
    pick(brief, lines, tick)
}

fn pick(brief: &Brief<'_>, mut lines: Vec<Speech>, tick: u64) -> Speech {
    let salt = seed(&brief.unit.card);
    let turn = (tick + salt % TICKS_PER_LINE) / TICKS_PER_LINE + salt % 7;
    if lines.is_empty() {
        return Vec::new();
    }
    lines.swap_remove(turn as usize % lines.len())
}

fn wrapped(speech: &[String], columns: usize) -> Vec<String> {
    let rows = speech.iter();
    rows.flat_map(|sentence| crate::lean::tui::theme::wrap(sentence, columns))
        .collect()
}

/// The columns for `speech` where `widest` fit: a few words stay together.
pub(super) fn columns(speech: &[String], widest: usize) -> usize {
    let small = COLUMNS.min(widest);
    if wrapped(speech, small).len() > SMALL {
        WIDE.min(widest)
    } else {
        small
    }
}

/// `speech` on at most `most` rows. One that is too long loses its end after
/// a whole word, not the bubble.
pub(super) fn rows(speech: &[String], columns: usize, most: usize) -> Vec<String> {
    let mut rows = wrapped(speech, columns);
    if rows.len() > most {
        rows.truncate(most);
        if let Some(last) = rows.last_mut() {
            let kept = last.trim_end();
            let kept = match kept.rsplit_once(' ') {
                Some((kept, _)) if last.trim_end().width() == columns => kept,
                _ => kept,
            };
            *last = truncate(&format!("{kept}…"), columns);
        }
    }
    rows
}

fn topics(brief: &Brief<'_>) -> Vec<Speech> {
    if brief.quiet_minutes().is_some() {
        return vec![quiet(brief)];
    }
    let task = brief.task.filter(|_| !brief.is_held());
    let check = task.and_then(|task| Some(&task.check.as_ref()?.step));
    match brief.state {
        State::Working if let Some(news) = came_back(brief) => vec![news],
        State::Working | State::Done
            if brief.job == Job::TechLead && brief.view.stage() == Phase::Done =>
        {
            vec![tell("That was the last task. Well done, everybody!")]
        }
        State::Asking => asking(brief),
        State::Failed => vec![stopped(brief)],
        State::Reviewing => reviewing(brief),
        State::Working | State::Waiting if let Some(step) = check => ci::waiting_for(step),
        State::Working => working(brief),
        State::Waiting | State::Shared => vec![waiting(brief)],
        State::Done => vec![done(brief)],
        State::Planned => vec![tell("Accept the plan and I move in.")],
    }
}

fn asking(brief: &Brief<'_>) -> Vec<Speech> {
    let approval = brief.unit.approvals_awaiting_user(brief.view).next();
    if let Some(approval) = approval {
        return vec![say("I stop here until you decide:", &approval.summary)];
    }
    let question = brief.view.interview_question.as_ref();
    let question = question.map_or("", |(_, question)| question.question.trim());
    vec![if question.is_empty() {
        tell("I need your call to go on.")
    } else {
        tell(question)
    }]
}

/// For how long nothing has come stands below the room; what to do about it
/// is said here.
fn quiet(brief: &Brief<'_>) -> Speech {
    tell(match brief.view.doing.get(brief.stage) {
        Some(Doing::Running) => "My command takes its time. Press t to see what it does.",
        _ => "Am I stuck? Press t and look at my terminal.",
    })
}

/// Why the work stopped; who can move it on stands below the room.
fn stopped(brief: &Brief<'_>) -> Speech {
    let reason = brief
        .task
        .and_then(|task| task.reason.as_deref())
        .unwrap_or_else(|| brief.own_words().trim_start_matches(['✗', '⚠', ' ']))
        .trim();
    tell(if reason.is_empty() {
        "I stopped, and nobody said why."
    } else {
        reason
    })
}

/// The author repairs what the review did not accept.
fn repairing(check: CheckWords<'_>) -> Speech {
    match check {
        CheckWords::Goal => tell("The goal is not met yet. I keep at it."),
        CheckWords::Holds(text) => say("This does not hold yet. I am on it:", text),
        CheckWords::Flaw(name) => tell(format!("I am fixing {name}.")),
        CheckWords::Own(Some(issue)) => say("The review found this. I am on it:", issue),
        CheckWords::Own(None) => tell("I am fixing what the review found."),
    }
}

/// The reviewer looks at one of the checks.
fn looking(check: CheckWords<'_>) -> Speech {
    match check {
        CheckWords::Goal => tell("Does it do what the task asks for?"),
        CheckWords::Holds(text) => say("Does this hold?", text),
        CheckWords::Flaw(name) => tell(format!("I am looking for {name}.")),
        CheckWords::Own(_) => tell("I go through my list, point by point."),
    }
}

/// The reviewer does not accept one of them.
fn objecting(check: CheckWords<'_>) -> Speech {
    match check {
        CheckWords::Goal => tell("It does not do yet what the task asks for."),
        CheckWords::Holds(text) => say("This does not hold yet:", text),
        CheckWords::Flaw(name) => tell(format!("I found {name}.")),
        CheckWords::Own(Some(issue)) => say("I found this:", issue),
        CheckWords::Own(None) => tell("I found something that has to change."),
    }
}

/// The most things somebody lists one by one.
const MOST: usize = 3;

/// After `headline` one thing, or the first `most` of a list.
pub(super) fn listed<'a>(
    headline: impl Into<String>,
    things: impl ExactSizeIterator<Item = &'a str>,
    most: usize,
) -> Speech {
    let all = things.len();
    let mark = if all > 1 { "- " } else { "" };
    let mut speech = tell(headline);
    speech.extend(things.take(most).map(|thing| format!("{mark}{thing}")));
    if all > most {
        speech.push(format!("and {} more", all - most));
    }
    speech
}

/// What came back, after `headline`.
fn returned<'a>(
    headline: impl Into<String>,
    checks: impl ExactSizeIterator<Item = CheckWords<'a>>,
) -> Speech {
    let about = checks.map(|check| match check {
        CheckWords::Goal => "The goal is not met yet.",
        CheckWords::Holds(text) => text,
        CheckWords::Flaw(name) => name,
        CheckWords::Own(issue) => issue.unwrap_or("Something the review found."),
    });
    listed(headline, about, MOST)
}

fn working(brief: &Brief<'_>) -> Vec<Speech> {
    match brief.job {
        Job::TechLead => return leading(brief),
        Job::Coordinator => {
            return vec![tell("I read your comments and tell whom they concern.")];
        }
        Job::ProjectManager => return planning(),
        _ => {}
    }
    let rejected: Vec<&str> = brief
        .checks()
        .into_iter()
        .flat_map(|checks| checks.rejected())
        .collect();
    // Repairs come first: that is what this round is about.
    let mut lines: Vec<Speech> = rejected
        .iter()
        .take(3)
        .map(|check| repairing(brief.check(check)))
        .collect();
    if let [_, _, ..] = rejected[..] {
        let checks = rejected.iter().map(|check| brief.check(check));
        lines.push(returned("These came back to me:", checks));
    }
    lines.push(by_activity(brief));
    lines
}

/// What the agent does, with its own words about it.
fn by_activity(brief: &Brief<'_>) -> Speech {
    let words = brief.own_words();
    let Some(doing) = brief.view.doing.get(brief.stage) else {
        return if words.is_empty() {
            tell("I am just getting started.")
        } else {
            tell(words)
        };
    };
    let headline = match (doing, brief.job) {
        (Doing::Thinking, _) => "Let me think this through.",
        (Doing::Reading, Job::Writer) => "First I read how it works.",
        (Doing::Reading, _) => "I read the code around it first.",
        (Doing::Searching, _) => "Where else is this used?",
        (Doing::Editing, Job::Tester) => "I write a test that fails first.",
        (Doing::Editing, Job::Writer) => "Shorter sentences. Fewer words.",
        (Doing::Editing, Job::CodeQuality) => "Same behavior, less code.",
        (Doing::Editing, _) => "Now I write it down.",
        (Doing::Running, Job::Tester) => "Now I try to break it.",
        (Doing::Running, _) => "Let us see what it has to say.",
        (Doing::Browsing, _) => "The documentation should know.",
        (Doing::Planning, _) => "I sort out my steps.",
        (Doing::Talking, _) => "I ask the others.",
    };
    say(headline, words)
}

/// The orchestrator speaks about the others.
fn leading(brief: &Brief<'_>) -> Vec<Speech> {
    let view = brief.view;
    let with = |wanted: &[&str]| {
        let mut tasks = view.tasks.iter();
        tasks.find(|task| wanted.contains(&task.status.as_str()))
    };
    let mut lines = Vec::new();
    if let Some(task) = with(&[status::NEEDS_USER]) {
        lines.push(say("Look at this first. It needs you:", task.name()));
    }
    if let Some(task) = with(&[status::COORDINATING, status::FAILED]) {
        lines.push(say(
            "This is stuck, and I work out how to go on:",
            task.name(),
        ));
    }
    if view.tasks.is_empty() {
        lines.push(tell("Tell me what we are building."));
        return lines;
    }
    let busy: Vec<&str> = view
        .tasks
        .iter()
        .filter(|task| [status::WORKING, status::REVIEWING].contains(&task.status.as_str()))
        .map(TaskRow::name)
        .collect();
    lines.push(match busy[..] {
        [] => tell("I pick what comes next."),
        [_] => listed("All eyes on this:", busy.into_iter(), MOST),
        _ => listed("In work now:", busy.into_iter(), MOST),
    });
    lines
}

fn planning() -> Vec<Speech> {
    vec![
        tell("Who does what, and in what order?"),
        tell("Every task needs a way to check it."),
    ]
}

fn reviewing(brief: &Brief<'_>) -> Vec<Speech> {
    if let Some(work) = brief.review_work() {
        return in_code_review(brief, work);
    }
    match brief.job {
        Job::StaffEngineer => {
            return vec![
                tell("I read the plan before we start. Is a task missing?"),
                tell("Can every task be checked? If not, it goes back."),
            ];
        }
        Job::Principal => {
            return vec![
                tell("Does it do what you asked for?"),
                tell("I check the whole thing, from one end to the other."),
            ];
        }
        _ => {}
    }
    let mut lines = Vec::new();
    if let Some(checks) = brief.checks() {
        if let Some(current) = checks.current() {
            lines.push(looking(brief.check(current)));
        }
        for check in checks.rejected().take(2) {
            lines.push(objecting(brief.check(check)));
        }
    }
    let headline = match brief.round() {
        0 | 1 => "Show me what you changed.",
        _ => "Is it fixed this time?",
    };
    lines.push(say(headline, brief.own_words()));
    lines
}

/// Whoever takes part in a code review says what they look at. Where they do
/// it is the title of the room.
fn in_code_review(brief: &Brief<'_>, work: &AgentWork) -> Vec<Speech> {
    let part = match work.step {
        Step::Check if work.topics.is_empty() => tell("I read it with fresh eyes."),
        Step::Check => {
            let headline = match (work.list, work.lists) {
                (_, 0 | 1) => "I look at this:".to_owned(),
                (list, lists) => format!("I look at this, list {list} of {lists}:"),
            };
            listed(headline, work.topics.iter().map(String::as_str), MOST)
        }
        Step::Confirm if work.findings == 1 => tell("One problem was found here. Is it real?"),
        Step::Confirm => tell(format!(
            "{} problems were found here. Which of them are real?",
            work.findings
        )),
        Step::Recheck => tell("This was fixed. Does it hold now?"),
    };
    let words = brief.own_words();
    let doing = (!words.is_empty()).then(|| tell(words));
    std::iter::once(part).chain(doing).collect()
}

fn waiting(brief: &Brief<'_>) -> Speech {
    if brief.is_held() {
        return tell("Press H and I go on.");
    }
    if let Some(parked) = brief.parked() {
        return say("My usage limit is reached,", format!("{parked}."));
    }
    if let Some(task) = brief.task.filter(|task| task.status == status::WAITING) {
        return tell(task.reason.as_deref().unwrap_or("I have to wait."));
    }
    if brief.view.paused {
        return tell("I use the time for a coffee.");
    }
    if brief.view.queued_position(brief.stage).is_some() {
        return tell("I start when it is my turn.");
    }
    let awaited = brief.waiting_on();
    match awaited[..] {
        _ if brief.is_off() => tell("Nobody needs this any more."),
        [] => tell("Ready when you are."),
        [_] => listed("I wait for this:", awaited.into_iter(), MOST),
        _ => listed("I wait for these:", awaited.into_iter(), MOST),
    }
}

/// What came of the work, in the words it was handed in with, and who goes
/// on from there.
fn done(brief: &Brief<'_>) -> Speech {
    let result = brief.task.and_then(|task| brief.view.handed_in(task));
    let mut speech = match brief.moment {
        Some((Moment::Approved, _)) => say("It is approved!", result.unwrap_or_default()),
        _ => tell(result.unwrap_or("I am off to get a coffee.")),
    };
    speech.extend(story::what_comes_of_it(brief));
    speech
}

/// The review just sent the work back: over what, and how often by now.
fn came_back(brief: &Brief<'_>) -> Option<Speech> {
    brief
        .moment
        .filter(|(moment, _)| *moment == Moment::SentBack)?;
    let story = brief.story()?;
    let rejected = story.last_rejected()?;
    let stubborn = story.stubborn();
    let again = stubborn
        .iter()
        .find(|(check, _)| rejected.contains_key(*check));
    Some(match again {
        Some((check, times)) => returned(
            format!("Back again, for the {} time:", ordinal(*times)),
            std::iter::once(brief.check(check)),
        ),
        None => {
            let headline = match rejected.len() {
                1 => "This came back to me:",
                _ => "These came back to me:",
            };
            returned(headline, rejected.keys().map(|check| brief.check(check)))
        }
    })
}

pub(super) fn ordinal(number: usize) -> String {
    let ending = match (number % 100, number % 10) {
        (11..=13, _) => "th",
        (_, 1) => "st",
        (_, 2) => "nd",
        (_, 3) => "rd",
        _ => "th",
    };
    format!("{number}{ending}")
}
