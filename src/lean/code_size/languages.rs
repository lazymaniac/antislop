//! How known languages write comments and text, by file extension.

use super::syntax::{Shape, Syntax};

pub(super) const PLAIN: Syntax = Syntax {
    shape: Shape::Words,
    braces: false,
    line_comments: &[],
    block_comments: &[],
    nested_comments: false,
    double_quotes: true,
    single_quotes: false,
    triple_quotes: false,
    backticks: false,
    escapes: true,
    raw_text: false,
    long_brackets: false,
    heredocs: false,
    patterns: false,
};

const SLASH: Syntax = Syntax {
    braces: true,
    line_comments: &["//"],
    block_comments: &[("/*", "*/")],
    ..PLAIN
};

const HASH: Syntax = Syntax {
    line_comments: &["#"],
    single_quotes: true,
    ..PLAIN
};

const DASH: Syntax = Syntax {
    line_comments: &["--"],
    ..PLAIN
};

const PERL_NOTES: &[(&str, &str)] = &[
    ("=pod", "=cut"),
    ("=head", "=cut"),
    ("=over", "=cut"),
    ("=item", "=cut"),
    ("=for", "=cut"),
    ("=begin", "=cut"),
    ("=encoding", "=cut"),
];

const CALLS: Syntax = Syntax {
    shape: Shape::Calls,
    raw_text: true,
    triple_quotes: true,
    ..SLASH
};

const SCRIPT: Syntax = Syntax {
    heredocs: true,
    ..HASH
};

const HASH_BRACES: Syntax = Syntax {
    braces: true,
    ..HASH
};

const CLAUSES: Syntax = Syntax {
    shape: Shape::Clauses,
    nested_comments: true,
    ..PLAIN
};

const NESTED: Syntax = Syntax {
    shape: Shape::Words,
    nested_comments: true,
    ..CALLS
};

const LANGUAGES: &[(&[&str], Syntax)] = &[
    (
        &[
            "c", "h", "cc", "cpp", "cxx", "hpp", "hh", "hxx", "mm", "java", "cs", "d", "vala",
            "glsl", "hlsl", "ino", "cu",
        ],
        CALLS,
    ),
    (
        &["dart", "groovy"],
        Syntax {
            single_quotes: true,
            ..CALLS
        },
    ),
    (
        &["js", "jsx", "ts", "tsx", "mjs", "cjs", "mts", "cts"],
        Syntax {
            single_quotes: true,
            backticks: true,
            patterns: true,
            triple_quotes: false,
            raw_text: false,
            ..CALLS
        },
    ),
    (
        &["rs"],
        Syntax {
            triple_quotes: false,
            ..NESTED
        },
    ),
    (&["swift", "kt", "kts", "scala", "sc"], NESTED),
    (
        &["go"],
        Syntax {
            backticks: true,
            ..SLASH
        },
    ),
    (&["zig", "v", "odin", "sol"], SLASH),
    (
        &["php"],
        Syntax {
            line_comments: &["//", "#"],
            single_quotes: true,
            heredocs: true,
            ..SLASH
        },
    ),
    (
        &["py", "pyi", "pyx", "ex", "exs"],
        Syntax {
            triple_quotes: true,
            ..HASH
        },
    ),
    (&["fish", "nim", "coffee"], HASH),
    (&["r", "awk"], HASH_BRACES),
    (
        &["tcl"],
        Syntax {
            single_quotes: false,
            ..HASH_BRACES
        },
    ),
    (
        &["ps1", "psm1"],
        Syntax {
            block_comments: &[("<#", "#>")],
            escapes: false,
            ..HASH_BRACES
        },
    ),
    (
        &["jl"],
        Syntax {
            block_comments: &[("#=", "=#")],
            single_quotes: false,
            triple_quotes: true,
            ..HASH
        },
    ),
    (
        &["rb", "cr"],
        Syntax {
            block_comments: &[("=begin", "=end")],
            patterns: true,
            ..SCRIPT
        },
    ),
    (
        &["pl", "pm", "t"],
        Syntax {
            braces: true,
            block_comments: PERL_NOTES,
            patterns: true,
            ..SCRIPT
        },
    ),
    (
        &["sh", "bash", "zsh", "ksh"],
        Syntax {
            shape: Shape::Calls,
            braces: true,
            ..SCRIPT
        },
    ),
    (
        &["lua"],
        Syntax {
            block_comments: &[("--[[", "]]"), ("--[==[", "]==]"), ("--[=[", "]=]")],
            single_quotes: true,
            long_brackets: true,
            ..DASH
        },
    ),
    (
        &["sql"],
        Syntax {
            block_comments: &[("/*", "*/")],
            single_quotes: true,
            escapes: false,
            ..DASH
        },
    ),
    (&["adb", "ads", "vhd", "vhdl"], DASH),
    (
        &["hs", "elm", "purs", "idr", "agda"],
        Syntax {
            line_comments: &["--"],
            block_comments: &[("{-", "-}")],
            ..CLAUSES
        },
    ),
    (
        &["ml", "mli", "sml"],
        Syntax {
            block_comments: &[("(*", "*)")],
            ..CLAUSES
        },
    ),
    (
        &["fs", "fsx"],
        Syntax {
            line_comments: &["//"],
            block_comments: &[("(*", "*)")],
            triple_quotes: true,
            ..CLAUSES
        },
    ),
    (
        &["erl", "hrl"],
        Syntax {
            line_comments: &["%"],
            single_quotes: true,
            ..CLAUSES
        },
    ),
    (
        &[
            "lisp", "cl", "el", "scm", "ss", "rkt", "clj", "cljs", "cljc",
        ],
        Syntax {
            shape: Shape::Forms,
            line_comments: &[";"],
            block_comments: &[("#|", "|#")],
            ..PLAIN
        },
    ),
    (
        &["f", "f90", "f95", "f03", "f08"],
        Syntax {
            line_comments: &["!"],
            single_quotes: true,
            escapes: false,
            ..PLAIN
        },
    ),
    (
        &["pas", "pp", "dpr"],
        Syntax {
            line_comments: &["//"],
            block_comments: &[("{", "}"), ("(*", "*)")],
            single_quotes: true,
            escapes: false,
            ..PLAIN
        },
    ),
    (
        &["vb", "bas", "vbs"],
        Syntax {
            line_comments: &["'"],
            escapes: false,
            ..PLAIN
        },
    ),
    (
        &["vim"],
        Syntax {
            line_comments: &["\""],
            double_quotes: false,
            single_quotes: true,
            ..PLAIN
        },
    ),
];

pub(super) fn known(extension: &str) -> Option<Syntax> {
    let found = LANGUAGES
        .iter()
        .find(|(names, _)| names.contains(&extension));
    found.map(|(_, syntax)| *syntax)
}
