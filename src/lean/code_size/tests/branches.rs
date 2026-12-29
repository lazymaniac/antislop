//! What counts as a branch, in the ways languages write it.

use super::measured;

/// The branches of every function.
fn branches(path: &str, text: &str) -> Vec<usize> {
    let functions = measured(path, text).functions.into_iter();
    functions.map(|function| function.branches).collect()
}

#[test]
fn every_condition_and_loop_counts_wherever_it_stands() {
    let rust = "fn f(a: u8) -> u8 {\n    if a > 1 {\n        b();\n    } else if a > 2 {\n        c();\n    } else {\n        d();\n    }\n    for e in a {\n        e();\n    }\n    loop {\n        break;\n    }\n    let g = if a { 1 } else { 2 };\n    while g {\n        h();\n    }\n    g\n}\n";
    assert_eq!(branches("a.rs", rust), [6]);
    let python = "def f(a):\n    if a:\n        b()\n    elif a > 1:\n        c()\n    d = 1 if a else 2\n    return [e for e in d if e]\n";
    assert_eq!(branches("a.py", python), [5]);
    let c = "int f(int a)\n{\n    if (a)\n        return a > 1 ? 1 : 2;\n    do {\n        a--;\n    } while (a);\n    return 0;\n}\n";
    assert_eq!(branches("a.c", c), [3]);
    let sql =
        "CREATE FUNCTION f(a int) AS\n  BEGIN\n    IF a THEN\n      b;\n    END IF;\n  END;\n";
    assert_eq!(branches("a.sql", sql), [1]);
}

#[test]
fn a_selection_counts_once_and_a_condition_in_it_too() {
    let cases = "        2 => b(),\n".repeat(30);
    let rust =
        format!("fn f(a: u8) {{\n    match a {{\n{cases}        c if c > 3 => d(),\n    }}\n}}\n");
    assert_eq!(branches("a.rs", &rust), [2]);
    let java = "int f(int a) {\n  switch (a) {\n    case 1: {\n      return 1;\n    }\n    case 2:\n      return 2;\n    default:\n      return 3;\n  }\n}\n";
    assert_eq!(branches("A.java", java), [1]);
    let script = "function f(a) {\n  try {\n    b();\n  } catch (c) {\n    d();\n  }\n}\n";
    assert_eq!(branches("a.js", script), [1]);
}

#[test]
fn names_and_the_text_of_a_page_are_no_branches() {
    let c = "int f(int cond, int match) {\n  a.for(cond);\n  b(match, cond);\n  return cond;\n}\n";
    assert_eq!(branches("a.c", c), [0]);
    let page = "function F(a) {\n  if (a) return null;\n  return (\n    <p>\n      Ask for help if you wait for more than a while\n    </p>\n  );\n}\n";
    assert_eq!(branches("a.tsx", page), [1]);
}
