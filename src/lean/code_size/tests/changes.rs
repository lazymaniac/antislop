use crate::lean::code_size::{Effect, Limits, Place, Report, Rule, measure};
use std::path::Path;
use std::process::Command;

struct Repository(tempfile::TempDir);

impl Repository {
    fn new() -> Self {
        let repository = Self(tempfile::tempdir().unwrap());
        repository.git(&["init", "-q"]);
        repository
    }

    fn git(&self, args: &[&str]) -> String {
        let identity = ["-c", "user.name=t", "-c", "user.email=t@example.invalid"];
        let output = Command::new("git")
            .current_dir(self.0.path())
            .args(identity)
            .args(args)
            .output()
            .unwrap();
        assert!(output.status.success(), "{output:?}");
        String::from_utf8(output.stdout).unwrap().trim().to_owned()
    }

    fn commit(&self, files: &[(&str, String)]) -> String {
        for (path, text) in files {
            let path = self.0.path().join(path);
            std::fs::create_dir_all(path.parent().unwrap_or(Path::new("."))).unwrap();
            std::fs::write(path, text).unwrap();
        }
        self.git(&["add", "-A"]);
        self.git(&["commit", "-q", "--allow-empty", "-m", "x"]);
        self.git(&["rev-parse", "HEAD"])
    }

    fn measure(&self, base: &str, result: &str, exclude: &[&str]) -> Report {
        let exclude = exclude.iter().map(|glob| (*glob).to_owned()).collect();
        let limits = Limits {
            exclude,
            ..Limits::default()
        };
        measure(self.0.path(), base, result, &limits).unwrap()
    }
}

/// A function of `lines` code lines.
fn function(name: &str, lines: usize) -> String {
    format!("fn {name}() {{\n{}}}\n", "    step();\n".repeat(lines - 2))
}

fn brief(report: &Report) -> Vec<(Rule, usize, Option<usize>, Effect)> {
    let read = |place: &Place| (place.rule, place.value, place.base, place.effect);
    report.places.iter().map(read).collect()
}

#[test]
fn new_and_newly_long_functions_are_to_be_fixed() {
    let repository = Repository::new();
    let base = repository.commit(&[("a.rs", function("a", 29))]);
    let grown = function("a", 30) + &function("b", 31) + &function("c", 29);
    let result = repository.commit(&[("a.rs", grown)]);
    let expected = [
        (Rule::FunctionLines, 30, Some(29), Effect::Fix),
        (Rule::FunctionLines, 31, None, Effect::Fix),
    ];
    assert_eq!(brief(&repository.measure(&base, &result, &[])), expected);
}

#[test]
fn old_long_code_and_tests_are_only_noted() {
    let repository = Repository::new();
    let old = [("a.rs", function("a", 40)), ("b.rs", function("b", 50))];
    let base = repository.commit(&old);
    let grown = [("a.rs", function("a", 41)), ("b.rs", function("b", 45))];
    repository.commit(&grown);
    let result = repository.commit(&[("tests/c.rs", function("c", 60))]);
    let expected = [
        (Rule::FunctionLines, 41, Some(40), Effect::Note),
        (Rule::FunctionLines, 60, None, Effect::Note),
    ];
    assert_eq!(brief(&repository.measure(&base, &result, &[])), expected);
}

#[test]
fn moving_old_code_does_not_make_it_new() {
    let repository = Repository::new();
    let old = function("a", 40) + &function("b", 5);
    let base = repository.commit(&[("a.rs", old)]);
    let parts = [("a.rs", function("b", 5)), ("deep/b.rs", function("a", 40))];
    let result = repository.commit(&parts);
    assert_eq!(repository.measure(&base, &result, &[]), Report::default());
}

#[test]
fn a_moved_function_is_told_from_one_that_only_shares_its_name() {
    let repository = Repository::new();
    let other = function("run", 40).replace("step", "walk");
    let old = [
        ("a.rs", function("run", 45)),
        ("b.rs", other.clone()),
        ("c.rs", function("c", 5)),
    ];
    let base = repository.commit(&old);
    // The new `run` comes first; the old one of `b.rs` moved to `z.rs`.
    let new = [
        ("a.rs", function("a", 5)),
        ("b.rs", function("b", 5)),
        ("c.rs", function("run", 42).replace("step", "swim")),
        ("z.rs", other),
    ];
    let result = repository.commit(&new);
    let expected = [(Rule::FunctionLines, 42, None, Effect::Fix)];
    assert_eq!(brief(&repository.measure(&base, &result, &[])), expected);
}

#[test]
fn a_flat_function_with_many_conditions_is_to_be_fixed() {
    let repository = Repository::new();
    let conditions = |count| format!("fn a() {{\n{}}}\n", "    if b { c(); }\n".repeat(count));
    let base = repository.commit(&[("a.rs", conditions(10))]);
    let result = repository.commit(&[("a.rs", conditions(11))]);
    let expected = [(Rule::Branches, 11, Some(10), Effect::Fix)];
    assert_eq!(brief(&repository.measure(&base, &result, &[])), expected);
}

#[test]
fn a_file_counts_as_a_whole() {
    let repository = Repository::new();
    let short: String = (0..14).map(|n| function(&format!("f{n}"), 20)).collect();
    let base = repository.commit(&[("a.rs", short.clone())]);
    let result = repository.commit(&[("a.rs", short + &function("g", 20))]);
    let expected = [(Rule::FileLines, 300, Some(280), Effect::Fix)];
    assert_eq!(brief(&repository.measure(&base, &result, &[])), expected);
}

#[test]
fn trailing_spaces_count_only_on_added_lines_the_project_may_change() {
    let repository = Repository::new();
    let base = repository.commit(&[("a.rs", "fn a() {} \n".into())]);
    let files = [
        ("a.rs", "fn a() {} \nfn b() {}\t\n".to_owned()),
        ("ż.md", "line  \n".to_owned()),
        ("vendor/a.rs", "fn a() {} \n".to_owned()),
        ("made/a.rs", "fn a() {} \n".to_owned()),
        ("b.rs", "// @generated\nfn a() {} \n".to_owned()),
        ("a.tsv", "a\t\n".to_owned()),
        ("a.toml", "a = 1 \n".to_owned()),
    ];
    let result = repository.commit(&files);
    let report = repository.measure(&base, &result, &["made/**"]);
    let places = report.places.iter();
    let places: Vec<_> = places
        .map(|place| (place.path.as_str(), place.line, place.rule))
        .collect();
    let spaces = Rule::TrailingSpaces;
    assert_eq!(places, [("a.rs", 2, spaces), ("a.toml", 1, spaces)]);
}

#[test]
fn an_unreadable_file_is_reported_and_never_blocks() {
    let repository = Repository::new();
    let base = repository.commit(&[]);
    let broken = function("a", 40) + "const A: &str = \"never ends;\n";
    let result = repository.commit(&[("a.rs", broken), ("b.odd", "x\ny\n".into())]);
    let report = repository.measure(&base, &result, &[]);
    assert_eq!(report.places, []);
    let paths: Vec<&str> = report
        .unmeasured
        .iter()
        .map(|file| file.path.as_str())
        .collect();
    assert_eq!(paths, ["a.rs", "b.odd"]);
}
