//! Tells a command that only formats the code. Such a command builds nothing and
//! takes moments, so it does not wait until one of the builds ends.

use std::path::Path;

/// What formatters are called in many languages: as the end of a program's name,
/// like `gofmt` and `clang-format`, or as a task of a tool, like `cargo fmt`.
const NAMES: [&str; 2] = ["fmt", "format"];

/// Only the first word after the program can name its task: `cargo test format`
/// runs tests. What is not clear counts as a build.
pub(super) fn only_formats(command: &[String]) -> bool {
    let Some((program, arguments)) = command.split_first() else {
        return false;
    };
    let program = Path::new(program).file_stem().unwrap_or_default();
    let program = program.to_string_lossy();
    // As in `cargo +nightly fmt` and `npm run format`.
    let mut words = arguments.iter().map(String::as_str);
    let task = words.find(|word| !word.starts_with('+') && *word != "run");
    let formats = |name: &str| program.ends_with(name) || task == Some(name);
    NAMES.into_iter().any(formats)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn formats(command: &str) -> bool {
        let words: Vec<String> = command.split_whitespace().map(str::to_owned).collect();
        only_formats(&words)
    }

    #[test]
    fn a_command_that_formats_is_known_in_any_language() {
        for command in [
            "cargo fmt",
            "./cargo.sh fmt --check",
            "cargo +nightly fmt --all",
            "go fmt ./...",
            "/usr/local/bin/gofmt -l .",
            "rustfmt --edition 2024 src/lib.rs",
            "clang-format -i main.c",
            "mix format",
            "ruff format .",
            "npm run format",
            "./scripts/format.sh",
        ] {
            assert!(formats(command), "{command}");
        }
    }

    #[test]
    fn what_may_build_waits_for_its_turn() {
        for command in [
            "",
            "make",
            "cargo test fmt",
            "./cargo.sh test --lib -- format",
            "cargo --config fmt test",
            "npm run test format",
            "cargo run",
            "./gradlew formatted",
        ] {
            assert!(!formats(command), "{command}");
        }
        let script = ["sh", "-c", "cargo fmt && cargo test"].map(str::to_owned);
        assert!(!only_formats(&script));
    }
}
