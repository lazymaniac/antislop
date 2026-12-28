//! Nesting in the ways a block may be laid out.

use super::{functions, named};

#[test]
fn a_brace_on_its_own_line_opens_a_block() {
    let text = "void F(int a)\n{\n    if (a)\n    {\n        while (a)\n        {\n            a--;\n        }\n    }\n    else\n    {\n        switch (a)\n        {\n            default: break;\n        }\n    }\n}\n";
    assert_eq!(functions("A.cs", text), [named("F", 17, 2, 1)]);
}

#[test]
fn a_wrapped_condition_keeps_its_block_open() {
    let text = "fn f(a: bool) {\n    if a\n        && a\n    {\n        for b in a {\n            b;\n        }\n    }\n}\n";
    assert_eq!(functions("a.rs", text), [named("f", 9, 2, 1)]);
}

#[test]
fn the_other_branch_nests_as_deep_as_the_first() {
    let rust = "fn f(a: bool) {\n    if a {\n        b();\n    } else {\n        for c in a {\n            c;\n        }\n    }\n    let Some(d) = a else {\n        return;\n    };\n}\n";
    assert_eq!(functions("a.rs", rust), [named("f", 12, 2, 1)]);
    let python =
        "def f(a):\n    if a:\n        b()\n    else:\n        for c in a:\n            c()\n";
    assert_eq!(functions("a.py", python), [named("f", 6, 2, 1)]);
}
