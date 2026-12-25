//! What people say. Every line comes from the work itself: the check they
//! repair, the round, what they wait for, why they stopped.

use super::brief::{Brief, Stop, score};
use super::jobs::Job;
use super::*;

/// Columns and rows of a bubble's text.
pub(super) const COLUMNS: usize = 34;
const ROWS: usize = 2;
/// Ticks until somebody at work says something else.
const TICKS_PER_LINE: u64 = 400;

/// Two rows of speech. A row that is too long loses its end, not the bubble.
type Speech = [String; ROWS];

fn say(first: impl Into<String>, second: impl Into<String>) -> Speech {
    [first.into(), second.into()]
}

/// What the person in the room has to say at `tick`, fitted to `columns`.
pub(super) fn speech(brief: &Brief<'_>, theme: &Theme, tick: u64, columns: usize) -> Vec<String> {
    let lines = topics(brief);
    let salt = seed(&brief.unit.card);
    let turn = (tick + salt % TICKS_PER_LINE) / TICKS_PER_LINE + salt % 7;
    let Some(speech) = lines.get(turn as usize % lines.len().max(1)) else {
        return Vec::new();
    };
    speech
        .iter()
        .map(|row| theme.fit(&clean_line(row), columns))
        .filter(|row| !row.is_empty())
        .collect()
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
        State::Planned => vec![say(
            "Only a drawing so far.",
            "Accept the plan and I move in.",
        )],
    }
}

fn asking(brief: &Brief<'_>) -> Vec<Speech> {
    let approval = brief.unit.approvals_awaiting_user(brief.view).next();
    if let Some(approval) = approval {
        let what = approval.summary.lines().next().unwrap_or_default();
        return vec![
            say("I need a yes or a no for this:", what),
            say("I stop here until you decide.", what),
        ];
    }
    let question = brief.view.interview_question.as_ref();
    let question = question.map_or("", |(_, question)| question.question.as_str());
    vec![
        say("I need your call to go on.", question),
        say("One question for you:", question),
    ]
}

fn stopped(brief: &Brief<'_>) -> Speech {
    let reason = brief
        .task
        .and_then(|task| task.reason.as_deref())
        .or_else(|| {
            let agent = brief.view.agents.get(brief.stage)?;
            Some(agent.activity.trim_start_matches(['✗', '⚠', ' ']))
        })
        .map(str::trim)
        .filter(|reason| !reason.is_empty())
        .unwrap_or("I stopped, and nobody said why.");
    let next = match brief.stop() {
        Stop::Coordinating => "The Tech Lead looks into it.",
        Stop::NeedsUser => "I cannot fix this one without you.",
        Stop::Failed if brief.stage == AUDITOR => "Press u and I check it again.",
        Stop::Failed => "Press u and I start again.",
    };
    say(reason, next)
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
            format!("My part is in. Check {position} of {total}:"),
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
    let mut lines = Vec::new();
    let title = brief.unit.title.as_str();
    let round = brief.round();
    let rejected: Vec<&str> = brief
        .checks()
        .into_iter()
        .flat_map(|checks| checks.rejected())
        .collect();
    // Repairs come first: that is what this round is about.
    for check in rejected.iter().take(3) {
        lines.push(say(
            format!("Round {round}. I am fixing"),
            named(brief, check),
        ));
    }
    if let [_, _, ..] = rejected[..] {
        lines.push(say(
            format!("{} checks came back to me:", rejected.len()),
            rejected.join(", "),
        ));
    }
    if rejected.is_empty() && round > 1 {
        lines.push(say(
            format!("Round {round}, with the review at hand."),
            title,
        ));
    }
    lines.push(match brief.job {
        Job::TechLead => return leading(brief),
        Job::Coordinator => say("I read your comments", "and tell whom they concern."),
        Job::ProjectManager => return planning(brief),
        _ => by_activity(brief),
    });
    if let Some(ready) = brief.task.and_then(|task| task.depends_on.last()) {
        lines.push(say(format!("{ready} is ready."), "I am building on it."));
    }
    lines.push(match brief.tally() {
        Some((_, total)) if rejected.is_empty() && round <= 1 => say(
            format!("{total} checks wait for me in review."),
            "Better get them right now.",
        ),
        _ => say("I am on this one:", title),
    });
    lines
}

fn by_activity(brief: &Brief<'_>) -> Speech {
    let title = brief.unit.title.as_str();
    let Some(doing) = brief.view.doing.get(brief.stage) else {
        return say("I am on this one:", title);
    };
    match (doing, brief.job) {
        (Doing::Thinking, _) => say("Let me think this through:", title),
        (Doing::Reading, Job::Writer) => say("First I read how it works.", "Then I explain it."),
        (Doing::Reading, _) => say("I read the code around it first.", title),
        (Doing::Searching, _) => say("Where else is this used?", "I search the whole project."),
        (Doing::Editing, Job::Tester) => say("I write a test that fails first.", title),
        (Doing::Editing, Job::Writer) => say("Shorter sentences. Fewer words.", title),
        (Doing::Editing, Job::CodeQuality) => say("Same behavior, less code:", title),
        (Doing::Editing, _) => say("I am writing it now:", title),
        (Doing::Running, Job::Tester) => say("Running it. Now I try to break it.", title),
        (Doing::Running, _) => say("It is running. Let us see", "what it has to say."),
        (Doing::Browsing, _) => say("The documentation should know.", title),
        (Doing::Planning, _) => say("I sort out my steps for", title),
        (Doing::Talking, _) => say("I ask the others about", title),
    }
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
        lines.push(say(
            format!("{} needs you.", task.id),
            "Look at that one first.",
        ));
    }
    if let Some(task) = with(&[status::COORDINATING, status::FAILED]) {
        lines.push(say(
            format!("{} is stuck.", task.id),
            "I work out how to go on.",
        ));
    }
    let (done, total) = score(view);
    if total == 0 {
        lines.push(say(
            "Tell me what we are building.",
            "I find the people for it.",
        ));
        return lines;
    }
    let busy = view
        .tasks
        .iter()
        .filter(|task| [status::WORKING, status::REVIEWING].contains(&task.status.as_str()));
    lines.push(match busy.count() {
        0 => say(
            format!("{done} of {total} tasks are done."),
            "I pick what comes next.",
        ),
        1 => say(
            "One task is in work,",
            format!("{done} of {total} are done."),
        ),
        busy => say(
            format!("{busy} tasks are in work,"),
            format!("{done} of {total} are done."),
        ),
    });
    lines
}

fn planning(brief: &Brief<'_>) -> Vec<Speech> {
    let tasks = brief.view.tasks.len();
    let mut lines = vec![say(
        "Who does what, and in what order?",
        "That is what I work out.",
    )];
    if tasks > 0 {
        lines.push(say(
            format!("{tasks} tasks on the wall so far."),
            "Every one needs a way to check it.",
        ));
    }
    lines
}

fn reviewing(brief: &Brief<'_>) -> Vec<Speech> {
    let tasks = brief.view.tasks.len();
    match brief.job {
        Job::StaffEngineer => {
            return vec![
                say(
                    "I read the plan before we start.",
                    format!("{tasks} tasks. Is one missing?"),
                ),
                say("Can every task be checked?", "If not, it goes back."),
            ];
        }
        Job::Principal => {
            return vec![
                say(
                    format!("{tasks} tasks, one result."),
                    "Does it do what you asked for?",
                ),
                say("I check the whole thing,", "from one end to the other."),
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
    if let Some((ok, total)) = brief.tally()
        && ok > 0
    {
        lines.push(say(
            format!("{ok} of {total} checks hold."),
            "Now the rest.",
        ));
    }
    lines.push(match brief.round() {
        0 | 1 => say("Show me what you changed for", brief.unit.title.as_str()),
        round => say(
            format!("Review round {round}. Is it fixed?"),
            brief.unit.title.as_str(),
        ),
    });
    lines
}

fn waiting(brief: &Brief<'_>) -> Speech {
    if brief.is_held() {
        return say("You put this one on hold.", "Tell me when to go.");
    }
    if let Some(task) = brief.task.filter(|task| task.status == status::WAITING) {
        let reason = task.reason.as_deref().unwrap_or("I have to wait.");
        return say(reason, "Press u if you can help.");
    }
    if brief.view.paused {
        return say("Everything is paused.", "I use the time for a coffee.");
    }
    if let Some(position) = brief.view.queued_position(brief.stage) {
        return say(
            format!("Number {position} in line."),
            "I start when it is my turn.",
        );
    }
    match brief.waiting_on()[..] {
        [] => say("Ready when you are.", brief.unit.title.as_str()),
        [only] => say(
            format!("I wait for {only}."),
            "I start as soon as it lands.",
        ),
        [first, ref others @ ..] => say(
            format!("I wait for {first}"),
            format!("and {} more.", others.len()),
        ),
    }
}

fn done(brief: &Brief<'_>) -> Speech {
    let effect = brief.task.and_then(|task| task.effect.as_deref());
    let round = brief.round();
    let headline = match (brief.tally(), round) {
        (_, 0) => "All done here.".to_owned(),
        (Some((ok, total)), _) if ok == total => {
            format!("All {total} checks hold, round {round}.")
        }
        _ => format!("Approved in round {round}."),
    };
    say(headline, effect.unwrap_or("I am off to get a coffee."))
}
