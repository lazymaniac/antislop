//! Text that must not be taken for code, and code that must not be taken for
//! text.

use super::{functions, named};
use crate::lean::code_size::{files, mask};

fn complete(path: &str, text: &str) -> bool {
    let syntax = files::syntax_of(path, text).unwrap();
    mask::mask(text, &syntax).complete
}

#[test]
fn a_shift_and_a_here_string_open_no_text_block() {
    let text =
        "a() {\n  b=$((1 << WIDTH))\n  read c <<<\"HEAD\"\n  read d <<<HEAD\n}\ne() {\n  f\n}\n";
    let found = [named("a", 5, 0, 0), named("e", 3, 0, 0)];
    assert_eq!(functions("a.sh", text), found);
}

#[test]
fn an_apostrophe_in_page_text_opens_no_text() {
    let text =
        "function a() {\n  return <p>Don't</p>;\n}\nfunction b() {\n  return <p>Can't</p>;\n}\n";
    let found = [named("a", 3, 0, 0), named("b", 3, 0, 0)];
    assert_eq!(functions("a.tsx", text), found);
}

#[test]
fn a_pattern_may_follow_an_arrow() {
    let text = "const a = (x) => /[\"']/.test(x);\nfunction b() {\n  c();\n}\n";
    assert_eq!(functions("a.js", text), [named("b", 3, 0, 0)]);
}

#[test]
fn text_and_notes_that_never_end_leave_the_file_unread() {
    assert!(!complete("a.sh", "cat <<END\nx\n"));
    assert!(!complete("a.py", "def f():\n    \"\"\"Says\n    x()\n"));
    assert!(!complete("a.c", "/* note\nint a;\n"));
    assert!(complete("a.sh", "cat <<END\nx\nEND\n"));
}
