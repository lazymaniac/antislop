//! Function headers that are easy to miss.

use super::{functions, named};

#[test]
fn rust_functions_visible_in_a_path_are_measured() {
    let text = "pub(in crate::lean) fn f<F: Fn(u8) -> u8>(a: F, b: u8) {\n    b;\n}\npub(super) const fn g() {}\n";
    let found = [named("f", 3, 0, 2), named("g", 1, 0, 0)];
    assert_eq!(functions("a.rs", text), found);
}

#[test]
fn methods_may_be_generic_and_return_any_type() {
    let text = "class A {\n  public string? Get<T>(int a) {\n    b();\n  }\n  Object lock() {\n    b();\n  }\n  java.util.List<Lock> match(int a) {\n    b();\n  }\n  object Clone() {\n    lock (this) {\n      b();\n    }\n  }\n  record P(int x) {\n  }\n}\n";
    let found = [
        named("Get", 3, 0, 1),
        named("lock", 3, 0, 0),
        named("match", 3, 0, 1),
        named("Clone", 5, 0, 0),
    ];
    assert_eq!(functions("A.cs", text), found);
}

#[test]
fn arrow_functions_may_be_typed() {
    let text = "const App: React.FC<Props> = (a, b) => {\n  c();\n};\nexport const pick = <T,>(a: T): Record<string, T> => {\n  c();\n};\nconst rules = {\n  size: (a = 1) => {\n    c();\n  },\n};\n";
    let found = [
        named("App", 3, 0, 2),
        named("pick", 3, 0, 1),
        named("size", 3, 0, 1),
    ];
    assert_eq!(functions("a.ts", text), found);
}

#[test]
fn a_kotlin_function_may_name_its_types_first() {
    let text = "fun <T> pick(a: T): T {\n    return a\n}\n";
    assert_eq!(functions("a.kt", text), [named("pick", 3, 0, 1)]);
}

#[test]
fn a_function_on_one_line_ends_there() {
    let text = "function a() { return 1; }\nconst b = 2;\nvar c = 3;\n";
    assert_eq!(functions("a.js", text), [named("a", 1, 0, 0)]);
}
