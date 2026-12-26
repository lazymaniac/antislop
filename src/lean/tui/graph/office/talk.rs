//! What people say. Every line comes from the work itself: the check they
//! repair, what they wait for, why they stopped. What stands below the room
//! (the task, the state, the round, the count of checks) they do not repeat.

use super::brief::Brief;
use super::jobs::Job;
use super::*;

/// Columns and rows of a bubble's text.
pub(super) const COLUMNS: usize = 34;
const ROWS: usize = 2;
/// Ticks until somebody at work says something else.
const TICKS_PER_LINE: u64 = 400;

/// Two rows of speech. One that is too long loses its end, not the bubble.
type Speech = [String; ROWS];

fn say(first: impl Into<String>, second: impl Into<String>) -> Speech {
    [first.into(), second.into()]
}

/// One sentence, over both rows when it needs them.
fn tell(sentence: impl Into<String>) -> Speech {
    say(sentence, "")
}

/// What the person in the room has to say at `tick`, fitted to `columns`.
pub(super) fn speech(brief: &Brief<'_>, theme: &Theme, tick: u64, columns: usize) -> Vec<String> {
    let lines = topics(brief);
    let salt = seed(&brief.unit.card);
    let turn = (tick + salt % TICKS_PER_LINE) / TICKS_PER_LINE + salt % 7;
    let Some(speech) = lines.get(turn as usize % lines.len().max(1)) else {
        return Vec::new();
    };
    let [first, second] = speech.each_ref().map(|row| clean_line(row));
    if !second.is_empty() {
        return vec![theme.fit(&first, columns), theme.fit(&second, columns)];
    }
    let mut rows = crate::lean::tui::theme::wrap(&first, columns);
    if rows.len() > ROWS {
        let rest = rows.split_off(ROWS - 1).join(" ");
        rows.push(theme.fit(&rest, columns));
    }
    rows
}

fn topics(brief: &Brief<'_>) -> Vec<Speech> {
    match brief.state {
        State::Asking => asking(brief),
        State::Failed => vec![stopped(brief)],
        State::Reviewing => reviewing(brief),
        State::Working if brief.task.is_some_and(|task| task.check.is_some()) => {
            vec![project_check(brief)]
        }
        State::Working => working(brief),
        State::Waiting | State::Shared => vec![waiting(brief)],
        State::Done => vec![done(brief)],
        State::Planned => vec![tell("Accept the plan and I move in.")],
    }
}

fn asking(brief: &Brief<'_>) -> Vec<Speech> {
    let approval = brief.unit.approvals_awaiting_user(brief.view).next();
    if let Some(approval) = approval {
        let what = approval.summary.lines().next().unwrap_or_default();
        return vec![say("I stop here until you decide:", what)];
    }
    let question = brief.view.interview_question.as_ref();
    let question = question.map_or("", |(_, question)| question.question.trim());
    vec![if question.is_empty() {
        tell("I need your call to go on.")
    } else {
        tell(question)
    }]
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

fn project_check(brief: &Brief<'_>) -> Speech {
    use crate::lean::tui::view::CheckStep;
    let step = brief.task.and_then(|task| task.check.as_ref());
    match step.map(|check| &check.step) {
        Some(CheckStep::Running { at_base: true, .. }) => say(
            "Red. Was it red before me, too?",
            "Running it on the old code.",
        ),
        Some(CheckStep::Running {
            command,
            position,
            total,
            ..
        }) => say(
            format!("Now check {position} of {total}:"),
            command.as_str(),
        ),
        _ => say("My part is in.", "Another task's checks go first."),
    }
}

/// `C3: what it asks for`, or only its name.
fn named(brief: &Brief<'_>, check: &str) -> String {
    match brief.check_text(check) {
        Some(text) => format!("{check}: {text}"),
        None => format!("check {check}"),
    }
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
        .map(|check| say("I am fixing", named(brief, check)))
        .collect();
    if let [_, _, ..] = rejected[..] {
        lines.push(say("These came back to me:", rejected.join(", ")));
    }
    lines.push(by_activity(brief));
    if let Some(ready) = brief.task.and_then(|task| task.depends_on.last()) {
        lines.push(tell(format!("{ready} is ready. I am building on it.")));
    }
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
        lines.push(tell(format!("Look at {} first. It needs you.", task.id)));
    }
    if let Some(task) = with(&[status::COORDINATING, status::FAILED]) {
        lines.push(tell(format!(
            "{} is stuck. I work out how to go on.",
            task.id
        )));
    }
    if view.tasks.is_empty() {
        lines.push(tell("Tell me what we are building."));
        return lines;
    }
    let busy: Vec<&str> = view
        .tasks
        .iter()
        .filter(|task| [status::WORKING, status::REVIEWING].contains(&task.status.as_str()))
        .map(|task| task.id.as_str())
        .collect();
    lines.push(match busy[..] {
        [] => tell("I pick what comes next."),
        [only] => tell(format!("All eyes on {only}.")),
        [first, second] => say("In work now:", format!("{first} and {second}")),
        [first, second, ref more @ ..] => say(
            format!("In work now: {first},"),
            format!("{second} and {} more", more.len()),
        ),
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
            lines.push(say("I am looking at", named(brief, current)));
        }
        for check in checks.rejected().take(2) {
            lines.push(say("This does not hold yet:", named(brief, check)));
        }
    }
    let headline = match brief.round() {
        0 | 1 => "Show me what you changed.",
        _ => "Is it fixed this time?",
    };
    lines.push(say(headline, brief.own_words()));
    lines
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
    match brief.waiting_on()[..] {
        [] => tell("Ready when you are."),
        [only] => tell(format!("I wait for {only}.")),
        [first, second] => say(format!("I wait for {first}"), format!("and {second}.")),
        [first, second, ref others @ ..] => say(
            format!("I wait for {first},"),
            format!("{second} and {} more.", others.len()),
        ),
    }
}

/// What came of the work.
fn done(brief: &Brief<'_>) -> Speech {
    let effect = brief.task.and_then(|task| task.effect.as_deref());
    tell(effect.unwrap_or("I am off to get a coffee."))
}
