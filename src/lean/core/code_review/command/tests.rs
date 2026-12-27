use super::*;

const PATH: &str = "src/a.rs";

/// Whether `later` still reports the finding of the line `at` of `output`.
fn still_reported(output: &str, at: usize, later: &str) -> bool {
    let lines: Vec<&str> = output.lines().collect();
    let text = FindingText {
        problem: message(&lines, at),
        evidence: excerpt(&lines, at),
        suggestion: String::new(),
    };
    let finding = Reported {
        path: PATH,
        text: &text,
    };
    let later: Vec<&str> = later.lines().collect();
    let files = HashSet::from([PATH.to_owned(), "src/x/b.rs".to_owned()]);
    let checkout = Checkout {
        roots: &[],
        prefix: "",
        files: &files,
    };
    let lookup = Lookup::new(&checkout);
    let mut named = (0..later.len()).filter(|at| later[*at].contains("a.rs"));
    named.any(|at| same_message(&finding, &later, at, &lookup))
}

#[test]
fn a_finding_is_still_reported_by_another_spelling_of_its_path() {
    let told = |name: &str, line| format!("{name}:{line}:1: two");
    let alone = |name: &str, line| format!("error: two\n  --> {name}:{line}:1");
    let (dotted, plain) = ("src/x/../a.rs", PATH);

    for (before, after) in [(dotted, plain), (plain, dotted), (dotted, "./src/a.rs")] {
        assert!(still_reported(&told(before, 3), 0, &told(after, 5)));
        assert!(still_reported(&alone(before, 3), 1, &alone(after, 5)));
    }
    let other = format!("{plain}:5:1: three");
    assert!(!still_reported(&told(dotted, 3), 0, &other));
}

#[test]
fn a_panic_is_still_reported_by_another_thread() {
    let panic = |id| format!("thread 'broken' ({id}) panicked at src/a.rs:3:5:\nBROKEN");

    assert!(still_reported(&panic(656229021), 0, &panic(7)));
}

#[test]
fn a_long_place_line_is_still_found_in_the_evidence() {
    let place = format!("  --> /{}/src/a.rs:3:5", "deep/".repeat(60));
    let output = format!("error: first\n{place}\nafter");

    assert!(still_reported(&output, 1, &output));
    let other = output.replace("first", "second");
    assert!(!still_reported(&output, 1, &other));
}

/// A second span stands below the source of the first one, far from the message.
fn spans(message: &str) -> String {
    format!(
        "error: {message}\n --> src/b.rs:1:1\n  |\n1 | one\n  | ^^^\n  |\n ::: src/a.rs:7:1\n  |"
    )
}

#[test]
fn a_second_span_is_told_apart_by_the_message_of_its_diagnostic() {
    assert!(still_reported(&spans("first"), 6, &spans("first")));
    assert!(!still_reported(&spans("first"), 6, &spans("second")));
}

#[test]
fn the_evidence_keeps_a_far_message_without_the_lines_in_between() {
    let rows: String = (1..=4000)
        .map(|row| format!("\n| src/a.rs:{row}: x"))
        .collect();
    let output = format!("error: table{rows}");
    let lines: Vec<&str> = output.lines().collect();

    let evidence = excerpt(&lines, 4000);

    assert_eq!(evidence.lines().next(), Some("error: table"));
    assert_eq!(evidence.lines().count(), BEFORE + 2);
}
