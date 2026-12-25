use super::*;

const ROOT: &str = "/state/verification/baseline";

fn files() -> HashSet<String> {
    let files = [
        "src/a.rs",
        "src/b.ts",
        "a.rs",
        "docs/Zażółć/żółw 🐢.md",
        "my dir/c.py",
        "app/(auth)/page.tsx",
    ];
    files.map(str::to_owned).into()
}

/// The paths and lines that `output` names in a checkout with `prefix`.
fn found_below(prefix: &str, output: &str) -> Vec<(String, usize)> {
    let roots = [ROOT.to_owned(), format!("/private{ROOT}")];
    let checkout = Checkout {
        roots: &roots,
        prefix,
        files: &files(),
    };
    let places = places(output, &checkout).into_iter();
    places.map(|place| (place.path, place.line)).collect()
}

fn found(output: &str) -> Vec<(String, usize)> {
    found_below("", output)
}

fn place(path: &str, line: usize) -> Vec<(String, usize)> {
    vec![(path.to_owned(), line)]
}

#[test]
fn common_forms_name_a_place() {
    let outputs = [
        "src/a.rs:12",
        "src/a.rs:12:",
        "src/a.rs:12:5: error: no",
        "src/a.rs(12): warning",
        "src/a.rs(12,5): error TS2304",
        "./src/a.rs:12:5",
        "  --> src/a.rs:12:5",
        "thread 't' panicked at src/a.rs:12:5:",
        "file=src/a.rs:12",
        "error:src/a.rs:12",
        "see 'src/a.rs:12'.",
        "[src/a.rs:12]",
    ];
    for output in outputs {
        assert_eq!(found(output), place("src/a.rs", 12), "{output}");
    }
}

#[test]
fn an_absolute_path_inside_the_checkout_names_the_file_below_it() {
    for root in [ROOT.to_owned(), format!("/private{ROOT}")] {
        let diff = format!("Diff in {root}/src/a.rs:12:");
        assert_eq!(found(&diff), place("src/a.rs", 12), "{diff}");
        let trace = format!("    at run ({root}/src/b.ts:3:9)");
        assert_eq!(found(&trace), place("src/b.ts", 3), "{trace}");
    }
    let elsewhere = [
        "/other/src/a.rs:12",
        "/state/verification/baseline-2/src/a.rs:12",
        "Diff in /state/verification/src/a.rs:12:",
    ];
    for output in elsewhere {
        assert_eq!(found(output), [], "{output}");
    }
}

#[test]
fn paths_with_unicode_spaces_and_brackets_are_whole() {
    let output = "✗ docs/Zażółć/żółw 🐢.md:7 — błąd\nmy dir/c.py:2\napp/(auth)/page.tsx(4,1)";
    let expected = [
        ("docs/Zażółć/żółw 🐢.md", 7),
        ("my dir/c.py", 2),
        ("app/(auth)/page.tsx", 4),
    ];
    let expected = expected.map(|(path, line)| (path.to_owned(), line));
    assert_eq!(found(output), expected);
}

#[test]
fn a_long_line_is_read_up_to_its_places() {
    let filler = "ż: (1) ".repeat(20_000);
    let output = format!("{filler}src/a.rs:12 {filler}");
    assert_eq!(found(&output), place("src/a.rs", 12));
}

#[test]
fn a_path_and_line_are_listed_once_with_the_first_line_that_names_them() {
    let roots = [ROOT.to_owned()];
    let checkout = Checkout {
        roots: &roots,
        prefix: "",
        files: &files(),
    };
    let output = "none\nsrc/a.rs:12:1 and src/a.rs:12:9\n./src/a.rs(12)\nsrc/a.rs:13";
    let listed = places(output, &checkout);
    let at = |line, output_line| Place {
        path: "src/a.rs".into(),
        line,
        output_line,
    };
    assert_eq!(listed, [at(12, 1), at(13, 3)]);
}

#[test]
fn text_that_looks_like_a_place_but_names_no_file_is_none() {
    let outputs = [
        "src/missing.rs:12",
        "other/src/a.rs:12",
        "xsrc/a.rs:12",
        "src/a.rsx:12",
        "src/a.rs",
        "src/a.rs: 12",
        "src/a.rs:0",
        "src/a.rs:12abc",
        "src/a.rs:99999999999999999999999",
        "src/a.rs(12 items)",
        "finished at 12:30:05 (2 warnings)",
    ];
    for output in outputs {
        assert_eq!(found(output), [], "{output}");
    }
}

#[test]
fn a_project_below_the_checkout_is_named_from_either_place() {
    let diff = format!("Diff in {ROOT}/app/src/a.rs:12:");
    for output in ["app/src/a.rs:12", "src/a.rs:12", &diff] {
        assert_eq!(found_below("app/", output), place("src/a.rs", 12));
    }
    let outside = format!("{ROOT}/src/a.rs:12");
    assert_eq!(found_below("app/", &outside), []);
}
