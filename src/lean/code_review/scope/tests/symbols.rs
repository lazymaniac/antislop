//! Which words declare a name in each language.

use super::*;

#[test]
fn a_type_after_const_or_static_is_not_a_declaration() {
    let dir = init();
    let root = dir.path();
    write(root, "syntax.rs", "pub struct Syntax {}\n");
    write(
        root,
        "mask.rs",
        "struct Mask {\n    syntax: &'static Syntax,\n}\n",
    );
    write(root, "raw.rs", "static mut RAW: *const Syntax = null();\n");
    write(root, "let.rs", "static S: &'static mut Syntax = make();\n");
    write(
        root,
        "panel.hpp",
        "typedef struct {\n  int w;\n} Panel, *PanelRef;\n",
    );
    write(root, "draw.hpp", "void draw(const Panel &panel);\n");
    write(root, "tag.h", "typedef struct Tag {\n  int w;\n} Tag;\n");
    write(root, "tint.rs", "pub enum Tint {\n    Shade,\n}\n");
    write(
        root,
        "paint.rs",
        "struct Paint {\n    color: &'static Shade,\n}\n",
    );
    write(root, "limit.go", "package d\nconst Limit Size = 4\n");
    write(
        root,
        "title.c",
        "static const char *const kTitle = \"x\";\n",
    );
    write(root, "key.m", "static NSString *const kKey = @\"k\";\n");
    commit(root, "types");
    let cases = [
        ("Syntax", "syntax.rs"),
        ("Panel", "panel.hpp"),
        ("PanelRef", "panel.hpp"),
        ("Tag", "tag.h"),
        ("RAW", "raw.rs"),
        ("S", "let.rs"),
        ("Limit", "limit.go"),
        ("kTitle", "title.c"),
        ("kKey", "key.m"),
    ];
    for (name, file) in cases {
        let found = resolved(root, Scope::Symbol(name.into()));
        assert_eq!(found.files[0].path, file, "{name}");
    }
    let error = refusal(root, Scope::Symbol("Shade".into()));
    assert!(error.contains("no function or declaration"), "{error}");
}
