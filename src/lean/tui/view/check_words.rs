//! What a check of a review is about, for somebody who knows none of the
//! codes: `R027` says nothing, "errors that nobody gets to see" does.

use super::{View, clean_line};
use crate::lean::tasks::GOAL_CHECK;

/// A check in words. How a sentence goes on depends on what it is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CheckWords<'a> {
    /// The task does what it is for.
    Goal,
    /// What has to be true, as the plan says it.
    Holds(&'a str),
    /// What must not be there, as in "I am looking for …".
    Flaw(&'static str),
    /// A check of the project's own, and what the reviewer last wrote on it.
    Own(Option<&'a str>),
}

impl CheckWords<'_> {
    /// `code` and what it stands for, where both belong side by side.
    pub fn beside(self, code: &str) -> String {
        match self {
            Self::Goal => "The goal is met".into(),
            Self::Holds(text) => format!("{code} {}", clean_line(text)),
            Self::Flaw(name) => format!("{code} {name}"),
            Self::Own(_) => format!("{} from the review", clean_line(code)),
        }
    }
}

impl View {
    /// What the check `code` of `task` is about.
    pub fn check_words(&self, task: &str, code: &str) -> CheckWords<'_> {
        if code == GOAL_CHECK {
            return CheckWords::Goal;
        }
        let meta = self.task_meta.get(task);
        let mut criteria = meta.iter().flat_map(|meta| &meta.acceptance_criteria);
        if let Some(criterion) = criteria.find(|criterion| criterion.id == code) {
            return CheckWords::Holds(&criterion.text);
        }
        if let Some(name) = flaw(code) {
            return CheckWords::Flaw(name);
        }
        let rounds = self
            .stories
            .get(task)
            .map_or(&[][..], |story| story.rounds());
        let written = rounds.iter().rev().filter_map(|round| {
            let issue = round.rejected.get(code)?;
            (!issue.is_empty()).then_some(issue.as_str())
        });
        CheckWords::Own(written.into_iter().next())
    }
}

/// What the check `code` looks for, if antislop ships it.
pub fn flaw(code: &str) -> Option<&'static str> {
    let mut flaws = FLAWS.iter();
    let known = flaws.find(|(known, _)| *known == code);
    known.map(|(_, name)| *name)
}

/// The checks antislop ships, each as the flaw it looks for.
const FLAWS: &[(&str, &str)] = &[
    // Code quality of every change.
    ("H001", "long paths where an import would do"),
    ("H002", "spaces left at the ends of lines"),
    ("H003", "temporary files left behind"),
    ("H004", "comments that only repeat the code"),
    ("H005", "functions or files that grew too long"),
    ("H006", "code that already exists somewhere else"),
    ("H007", "functions that do more than one thing"),
    ("H008", "code that is easy to use the wrong way"),
    ("H009", "code more complicated than it has to be"),
    ("H010", "code that is hard to read"),
    ("H011", "texts that do not explain what they are about"),
    // Analysis.
    ("R086", "mistakes in the numbers or their units"),
    ("R087", "gaps and guesses the report keeps quiet about"),
    ("R241", "conclusions that do not follow from the facts"),
    ("R243", "guesses told as facts"),
    ("R244", "a method that does not answer the question"),
    // Architecture.
    ("R023", "layers and patterns nobody needs"),
    ("R155", "types of a library that callers must not need"),
    ("R157", "hidden state that several parts share"),
    ("R201", "parts that depend on each other in a circle"),
    ("R202", "business rules in the wrong place"),
    ("R207", "steps that work only in an order nobody wrote down"),
    ("R208", "failures nobody has thought through"),
    ("R210", "old data or users the change leaves behind"),
    ("R247", "rules that can be bypassed"),
    // Delivery.
    ("R033", "work called done while something is missing"),
    ("R194", "tests that do not prove what they are cited for"),
    ("R198", "hard questions waved off as not relevant"),
    (
        "R200",
        "claims about things that were never checked or done",
    ),
    ("R260", "instructions that leave out a step or a danger"),
    ("R263", "open problems without a next step"),
    // Implementation.
    ("R022", "the same code written twice"),
    ("R026", "placeholders and leftovers instead of real code"),
    ("R027", "errors that nobody gets to see"),
    ("R163", "bad input that makes it crash"),
    ("R164", "changes to data that others still use"),
    ("R211", "settings that nobody explains"),
    ("R212", "mix-ups between empty and missing values"),
    (
        "R215",
        "trouble with huge numbers, odd text or cut-off input",
    ),
    ("R271", "conditions that do not follow the rule"),
    ("R272", "items that are skipped or handled twice"),
    ("R273", "data that gets lost or changes without a word"),
    ("R274", "mix-ups that touch the wrong data"),
    ("R275", "early exits that skip the cleanup"),
    ("R276", "success reported before the work is done"),
    ("R401", "situations the code has no answer for"),
    ("R402", "work that a crash or restart loses or does twice"),
    ("R403", "steps in the wrong order or waits without an end"),
    ("R404", "trouble when two things happen at the same time"),
    ("R405", "parts that should follow the same rule but do not"),
    ("R406", "help and comments that do not match the code"),
    ("R407", "wrong ideas about how another program works"),
    ("R408", "screens that break when empty, failed or small"),
    ("R409", "steps that delete or stop something still needed"),
    ("R410", "mix-ups with clocks, dates and time zones"),
    ("R411", "things that only work on this one machine"),
    (
        "R412",
        "different failures treated as if they were the same",
    ),
    ("R415", "saved results used after their basis changed"),
    // Options.
    ("R231", "a first idea that won without real rivals"),
    ("R234", "a comparison that favors one option"),
    ("R235", "a winner that misses a requirement"),
    ("R236", "ratings without evidence"),
    ("R237", "simpler solutions nobody considered"),
    ("R286", "downsides the choice keeps quiet about"),
    // Orchestration.
    ("R011", "agents that leave their role or ignore the others"),
    ("R012", "rounds that go in circles"),
    ("R289", "changes the others were not told about"),
    // Security and performance.
    ("R051", "access for those who should not have it"),
    ("R052", "input that could run as code"),
    ("R053", "file paths that lead out of their folder"),
    ("R054", "outside data that is trusted without a check"),
    ("R055", "passwords or private data in code, logs or reports"),
    ("R056", "weak encryption or unsafe defaults"),
    ("R058", "risky new dependencies"),
    ("R061", "outside text that could give the model orders"),
    ("R071", "work that gets far too slow or big with more data"),
    ("R072", "the same work done over and over"),
    ("R074", "locks and waits that block everything else"),
    ("R076", "retries and cancelled work that keep costing"),
    ("R079", "speed claims without a fair measurement"),
    (
        "R414",
        "scripts that hide a failure or publish unchecked work",
    ),
    ("R416", "memory that is read or written the wrong way"),
    // Planning.
    ("R006", "guesses treated as requirements"),
    ("R007", "a plan that forgets review or migration"),
    ("R008", "tasks that are too big, too small or too vague"),
    ("R127", "parts that do not fit together"),
    ("R128", "situations nobody decided about"),
    ("R131", "steps without a way back when they fail"),
    ("R133", "waits that may never end"),
    ("R148", "extras nobody asked for"),
    ("R299", "requirements that no task takes care of"),
    ("R301", "tasks that lack something they need"),
    // Code quality as a task of its own.
    ("R024", "old mess left in the code that was touched"),
    ("R172", "cleanup that changes how it behaves"),
    ("R173", "abstractions nobody needs yet"),
    ("R175", "cleanup that wanders off into other code"),
    ("R178", "settings or options that do nothing"),
    ("R181", "code the analysis never looked at"),
    ("R183", "warnings behind a green result"),
    ("R184", "warnings switched off without a reason"),
    ("R186", "new problems brushed off as old ones"),
    ("R305", "functions that mix too many things"),
    ("R316", "parts that reach into each other"),
    ("R331", "error messages that do not say what failed"),
    ("R413", "decisions that hang on the wording of a message"),
    // Research.
    ("R081", "sources that do not say what they are cited for"),
    ("R083", "outdated facts"),
    ("R084", "sources picked to fit the answer"),
    ("R326", "findings from a different situation"),
    (
        "R329",
        "things called impossible only because nobody found them",
    ),
    ("R330", "questions left without an answer"),
    // Testing.
    ("R031", "requirements or fixed bugs without a test"),
    ("R034", "tests that only repeat the code"),
    ("R035", "tests that pass even when the result is wrong"),
    ("R036", "stand-ins that hide real problems"),
    ("R038", "tests weakened until they pass"),
    ("R039", "tests that fail only now and then"),
    ("R332", "old data, settings or clients that stop working"),
    // Writing.
    ("R088", "text that says nothing"),
    ("R089", "parts that contradict each other"),
    ("R090", "claims that go too far"),
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lean::tasks::HYGIENE_OBLIGATION_IDS;
    use serde_json::json;
    use std::collections::BTreeSet;

    #[test]
    fn every_shipped_check_has_words_that_fit_into_a_sentence() {
        let shipped = crate::config::shipped_review_risks().values().flatten();
        let mut codes: BTreeSet<&str> = shipped.map(|risk| risk.id.as_str()).collect();
        codes.extend(HYGIENE_OBLIGATION_IDS);
        // Reviews of older sessions still name these two.
        codes.extend(["H002", "R022"]);
        let named: BTreeSet<&str> = FLAWS.iter().map(|(code, _)| *code).collect();
        assert_eq!(named, codes);
        assert_eq!(named.len(), FLAWS.len(), "a code has two names");
        let names: BTreeSet<&str> = FLAWS.iter().map(|(_, name)| *name).collect();
        assert_eq!(names.len(), FLAWS.len(), "a name stands for two codes");
        for name in names {
            let begins = name.chars().next().unwrap().is_ascii_lowercase();
            assert!(begins && name.is_ascii() && name.len() <= 56, "{name}");
            assert!(!name.ends_with('.'), "{name}");
        }
    }

    #[test]
    fn a_check_is_told_by_the_plan_by_its_name_or_by_the_reviewer() {
        let mut view = View::default();
        view.apply(
            &json!({"seq": 1, "kind": "plan_proposed", "plan_id": "p", "payload": {
            "tasks": [{"id": "t1", "title": "Part", "goal": "g", "kind": "implementation",
                "change_kind": "code", "depends_on": [],
                "acceptance_criteria": [{"id": "C1", "text": "It is\nfast"}]}]}}),
        );
        assert_eq!(view.check_words("t1", "goal"), CheckWords::Goal);
        let fast = view.check_words("t1", "C1");
        assert_eq!(fast.beside("C1"), "C1 It is fast");
        let errors = view.check_words("t1", "R027");
        assert_eq!(errors.beside("R027"), "R027 errors that nobody gets to see");
        assert_eq!(view.check_words("t1", "R900"), CheckWords::Own(None));
        let story = view.stories.entry("t1".into()).or_default();
        story.explain(1, &[json!({"check": "R900", "issue": "The logo is blue."})]);
        story.judge(2, "R900", "issue");
        let own = view.check_words("t1", "R900");
        assert_eq!(own, CheckWords::Own(Some("The logo is blue.")));
        assert_eq!(own.beside("R900"), "R900 from the review");
        // Another task knows nothing of it.
        assert_eq!(view.check_words("t2", "C1"), CheckWords::Own(None));
    }
}
