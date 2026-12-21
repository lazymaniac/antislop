//! What the people of the office say. Every line fits a speech bubble of
//! three rows of 18 columns.

use super::people::Job;

/// What a line is about: the agent's situation, not each single tool call,
/// so a line stays up while the agent goes about its work.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(in crate::lean::tui::graph) enum Topic {
    Busy,
    Asking,
    Trouble,
}

const BUSY: &[&str] = &[
    "Per my last commit…",
    "This could have been an email.",
    "Let's take this offline. I'm in production.",
    "Who took my stapler?",
    "I'm not late. It's flexible delivery.",
    "Quick sync? It's never quick.",
    "Synergy. I said it. Moving on.",
    "Yes, I'm on mute. On purpose.",
    "The printer looked at me again.",
    "Whose lunch is beeping?",
    "Casual Friday is a state of mind.",
    "I have eleven tabs open and one is music.",
    "Living the dream. The recurring one.",
    "It's not a bug. It's office culture.",
    "Somebody microwaved fish. Again.",
    "I'll circle back. In circles.",
];

const ASKING: &[&str] = &[
    "Got a minute? I need a signature.",
    "Sorry, need a grown-up to approve this.",
    "Boss? Boss. Boss!",
    "Yes or no? I can't feel my arm.",
    "I could decide. HR says I can't.",
    "Form 27-B needs your initials.",
    "Hello? Decision for one, please.",
    "I'll wait here. Arm up. All day.",
];

const TROUBLE: &[&str] = &[
    "Nobody panic. I'll do it for everyone.",
    "It worked in the meeting!",
    "Everything is fine. Ignore the smoke.",
    "Technically, that was already broken.",
    "I'd like to blame the printer.",
    "Who else saw that? Good.",
    "Is there an undo for Tuesday?",
    "That's not a fire. It's a warm bug.",
];

fn job_lines(job: Job) -> &'static [&'static str] {
    match job {
        Job::Manager => &[
            "My door is always open. It's an open space.",
            "I delegate. It's basically cardio.",
            "I'm a boss, a friend, and a calendar.",
            "This mug says best boss. I bought it.",
            "Great work, everyone! What are we doing?",
            "Everybody, conference room! Five minutes!",
            "I don't micromanage. I nano-lead.",
        ],
        Job::Assistant => &[
            "I speak for the manager. Almost.",
            "False. Statistically false.",
            "My stapler is in jelly. Investigating.",
            "I've ranked everyone. You're not first.",
            "I have a badge. I made it myself.",
        ],
        Job::ProjectManager => &[
            "It's on the roadmap. The road is long.",
            "Two weeks. It's always two weeks.",
            "I've put a meeting in to plan the meeting.",
            "The Gantt chart is more of a mood.",
            "Scope creep? I call it scope love.",
        ],
        Job::HumanResources => &[
            "I'll have to write that down.",
            "This plan made someone uncomfortable.",
            "No. And please sign here.",
            "Let's all use our inside code.",
            "There's a form for that feeling.",
        ],
        Job::Developer => &[
            "Works on my desk.",
            "Don't touch it. It knows.",
            "I'll fix the comment. The code can wait.",
            "One small refactor. Cancel my evening.",
            "Tabs or spaces? I choose violence.",
            "It compiles. I'm as surprised as you.",
            "TODO: remove this TODO.",
        ],
        Job::Consultant => &[
            "It depends. That'll be 400 an hour.",
            "Three options. You'll love the middle one.",
            "Let me borrow your watch to tell the time.",
            "I drew a chart. You're bottom left.",
        ],
        Job::Architect => &[
            "It's a box. With an arrow to a box.",
            "We could add a layer. We should not.",
            "I don't draw buildings. I tried once.",
            "Load-bearing whiteboard. Do not erase.",
        ],
        Job::Janitor => &[
            "Who left dead code in the hallway?",
            "I mopped here. Now there's a singleton.",
            "I've seen things in that module.",
            "Wipe your feet before you merge.",
        ],
        Job::Tester => &[
            "What if I click it 400 times?",
            "I ordered minus one coffees.",
            "Define works.",
            "It's green. I don't trust it.",
            "I broke it. You're welcome.",
        ],
        Job::Security => &[
            "Badge, please. And your secrets.",
            "Password on a sticky note? Really?",
            "Nobody gets in. Not even the CEO.",
            "I patrol the perimeter. And the donuts.",
        ],
        Job::Intern => &[
            "I read all of it. Even the footnotes.",
            "Is this a test? Is this my job now?",
            "I made copies. Of the copies.",
            "They know my name! It's 'hey'.",
            "I've googled it. Twice. In two languages.",
        ],
        Job::Copywriter => &[
            "It's not long. It's immersive.",
            "I removed one comma. Big day.",
            "Nobody reads this. I checked.",
            "Lorem ipsum was my best work.",
        ],
        Job::Accountant => &[
            "The numbers don't lie. They sulk.",
            "I found a penny. We're audited.",
            "Column F knows what it did.",
            "I made a spreadsheet of my spreadsheets.",
        ],
        Job::Warehouse => &[
            "It ships when it ships.",
            "Lift with your legs, merge with your heart.",
            "Who labelled this box 'misc'?",
            "Forklift certified. Emotionally too.",
        ],
        Job::Designer => &[
            "Make it pop? It's a spreadsheet.",
            "Two pixels to the left. I can't sleep.",
            "It's not grey. It's melancholy mist.",
            "The logo is big enough.",
        ],
        Job::QualityInspector => &[
            "Hmm.",
            "I have one question. It has nine parts.",
            "Nice. Now show me the evidence.",
            "I'm not angry. I left 14 comments.",
            "Looks good. That's what worries me.",
        ],
        Job::Auditor => &[
            "Corporate sent me. Act natural.",
            "Interesting. Very interesting. No.",
            "I'll need receipts. All of them.",
            "Don't mind me. I'm only writing it down.",
        ],
    }
}

/// The line for `turn`, which moves on slowly; every person starts elsewhere
/// in the list. A busy person mostly talks shop, else about office life.
pub(super) fn line(job: Job, topic: Topic, turn: u64) -> &'static str {
    let common = match topic {
        Topic::Busy => BUSY,
        Topic::Asking => ASKING,
        Topic::Trouble => TROUBLE,
    };
    let own = job_lines(job);
    let pick = |lines: &[&'static str], at: u64| lines[(at % lines.len() as u64) as usize];
    if topic == Topic::Busy && turn % 3 != 2 {
        pick(own, turn - turn / 3)
    } else if topic == Topic::Busy {
        pick(common, turn / 3)
    } else {
        pick(common, turn)
    }
}

#[cfg(test)]
pub(super) fn all() -> impl Iterator<Item = &'static str> {
    [BUSY, ASKING, TROUBLE]
        .into_iter()
        .chain(Job::ALL.into_iter().map(job_lines))
        .flatten()
        .copied()
}
