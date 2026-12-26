//! What the author of a result says while the project's own checks run on it:
//! to them, that is the CI.

use super::*;
use crate::lean::tui::view::CheckStep;

/// What a check command mostly does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::lean::tui::graph::office) enum Kind {
    Build,
    Test,
    Lint,
    Format,
}

impl Kind {
    /// Told by the first word that says so; many a command says nothing.
    pub(in crate::lean::tui::graph::office) fn of(command: &str) -> Option<Self> {
        let words = command.split(|c: char| c.is_whitespace() || ";&|()'\":=".contains(c));
        words.filter_map(Self::of_word).next()
    }

    fn of_word(word: &str) -> Option<Self> {
        // `./scripts/lint.sh` is a word for `lint`.
        let name = std::path::Path::new(word).file_stem()?.to_str()?;
        Some(match name.to_lowercase().as_str() {
            "build" | "compile" | "compileall" | "package" | "assemble" | "tsc" | "webpack" => {
                Self::Build
            }
            "test" | "tests" | "pytest" | "unittest" | "nextest" | "jest" | "vitest" | "ctest"
            | "rspec" | "phpunit" | "playwright" => Self::Test,
            "lint" | "clippy" | "ruff" | "eslint" | "golangci-lint" | "shellcheck" | "mypy"
            | "pylint" | "flake8" | "analyze" | "vet" => Self::Lint,
            "fmt" | "format" | "rustfmt" | "gofmt" | "prettier" | "black" => Self::Format,
            _ => return None,
        })
    }

    fn headlines(self) -> [&'static str; 2] {
        match self {
            Self::Build => ["The project is building.", "It compiles. I hold my breath."],
            Self::Test => ["The tests are running.", "Come on, tests. Be green."],
            Self::Lint => ["The linter reads every line.", "What will the linter say?"],
            Self::Format => ["CI looks for crooked lines.", "CI checks that all is neat."],
        }
    }
}

/// They fit every command.
const ANY: [&str; 3] = [
    "I wait for CI.",
    "My part is in. CI has a look.",
    "CI is at it. Fingers crossed.",
];

pub(super) fn waiting_for(step: &CheckStep) -> Vec<Speech> {
    match step {
        CheckStep::Waiting => vec![
            say("I am in line for CI.", "Another task's checks go first."),
            say("My part is in.", "CI is busy with another task."),
            say("CI is taken. I water the plants.", "Another task is on it."),
        ],
        CheckStep::Running { at_base: true, .. } => vec![
            say(
                "Red. Was it red before me, too?",
                "CI runs it on the old code.",
            ),
            say(
                "CI is red. Is that my fault?",
                "The old code gets the same check.",
            ),
        ],
        CheckStep::Running {
            command,
            position,
            total,
            ..
        } => {
            let own = Kind::of(command).map(Kind::headlines);
            let headlines = own.iter().flatten().chain(&ANY);
            let what = check(command, *position, *total);
            headlines.map(|line| say(*line, &what)).collect()
        }
    }
}

/// Which check it is. A command longer than a row is a script, and nobody
/// says one aloud.
fn check(command: &str, position: u64, total: u64) -> String {
    let several = total > 1;
    let short = command.width() <= WIDE;
    match (several, short) {
        (true, true) => format!("{position} of {total}: {command}"),
        (true, false) => format!("Check {position} of {total}."),
        (false, true) => command.to_owned(),
        (false, false) => String::new(),
    }
}
