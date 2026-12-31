use super::*;
use crate::lean::prompts;
use crate::lean::turn_result::{TurnResult, task_tool_result};

fn code_task(id: &str) -> TaskContract {
    serde_json::from_value(serde_json::json!({
        "id": id, "title": "T", "acceptance_criteria": [{"id": "C1", "text": "The task goal is verified"}],
        "goal": "g", "change_kind": "code", "kind": "implementation",
        "reviewer": {"summary": "f"}
    }))
    .unwrap()
}

// --- Concrete fixtures -------------------------------------------------------
// Each source fixture has a path, a before/after pair and a small diff region.
// Reviewer notes are built from those lines and paths, not from claims that an
// inspection happened.

const SOURCE_PATH: &str = "src/lib.rs";

const H001_BEFORE: &[&str] = &[
    "use crate::other::Value;",
    "",
    "pub fn parse_value(value: Value) -> Value { value }",
];
// Style-only: line 3 fully qualifies `crate::other::Value` although line 1
// already imports that exact type.
const H001_STYLE_ONLY: &[&str] = &[
    "use crate::other::Value;",
    "",
    "pub fn parse_value(value: crate::other::Value) -> crate::other::Value { value }",
];
// The before image has two different `Value` imports. The after image keeps
// the local import and qualifies the other type, so the qualification is
// necessary to resolve the ambiguity.
const H001_CONFLICT_BEFORE: &[&str] = &[
    "use crate::local::Value;",
    "use crate::other::Value;",
    "",
    "pub fn parse_value(value: Value) -> Value { value }",
];
const H001_CONFLICT: &[&str] = &[
    "use crate::local::Value;",
    "",
    "pub fn parse_value(value: crate::other::Value) -> crate::other::Value { value }",
];

struct PathInventory {
    delivered: &'static [&'static str],
    checkout: &'static [&'static str],
    declared: &'static [&'static str],
    required: &'static [&'static str],
    baseline: &'static [&'static str],
    user: &'static [&'static str],
    scratch: &'static [&'static str],
}

const H003_VIOLATION: PathInventory = PathInventory {
    delivered: &[
        "src/lib.rs",
        "tests/fixtures/sample.json",
        "output/report.md",
        "debug-scratch.rs",
        "tmp/run.log",
    ],
    checkout: &[
        "src/lib.rs",
        "tests/fixtures/sample.json",
        "output/report.md",
        "Cargo.toml",
        "README.md",
        "docs/baseline.md",
        "docs/user-notes.md",
        "scratch.py",
        ".cache/build.lock",
        "debug-scratch.rs",
        "tmp/run.log",
    ],
    declared: &["output/report.md"],
    required: &["Cargo.toml", "README.md"],
    baseline: &["docs/baseline.md"],
    user: &["docs/user-notes.md"],
    scratch: &[
        "debug-scratch.rs",
        "tmp/run.log",
        "scratch.py",
        ".cache/build.lock",
    ],
};

const H003_ACCEPTED: PathInventory = PathInventory {
    delivered: &[
        "src/lib.rs",
        "tests/fixtures/sample.json",
        "output/report.md",
    ],
    checkout: &[
        "src/lib.rs",
        "tests/fixtures/sample.json",
        "output/report.md",
        "Cargo.toml",
        "README.md",
        "docs/baseline.md",
        "docs/user-notes.md",
    ],
    declared: &["output/report.md"],
    required: &["Cargo.toml", "README.md"],
    baseline: &["docs/baseline.md"],
    user: &["docs/user-notes.md"],
    scratch: &[],
};

const H004_BEFORE: &[&str] = &[
    "// legacy: keep this comment, it is unrelated",
    "pub fn legacy() -> i32 { 1 }",
    "",
];
// New lines 4-7 only make sense with the explanatory comment on line 5:
// the '!' sentinel and magic 42 are unexplained by the code itself.
const H004_OPAQUE: &[&str] = &[
    "// legacy: keep this comment, it is unrelated",
    "pub fn legacy() -> i32 { 1 }",
    "",
    "pub fn parse_value(value: &str) -> Option<u32> {",
    "    // flag means retry once; magic is intentional",
    "    if value.ends_with('!') { Some(42) } else { None }",
    "}",
];
// New lines 4-7 read from descriptive names and structure alone; the
// unrelated pre-existing comment on line 1 is untouched.
const H004_CLEAR: &[&str] = &[
    "// legacy: keep this comment, it is unrelated",
    "pub fn legacy() -> i32 { 1 }",
    "",
    "pub fn parse_value(input: &str) -> Result<u32, ParseError> {",
    "    let digits = input.strip_suffix(\"k\").ok_or(ParseError::MissingSuffix)?;",
    "    digits.parse()",
    "}",
];

/// Return the one contiguous added/changed region of a source fixture. The
/// fixtures keep their unchanged prefix and suffix explicit, so this is a
/// small diff fixture helper, not a source parser.
fn changed_lines<'a>(before: &[&str], after: &'a [&str]) -> Vec<(usize, &'a str)> {
    let prefix = before
        .iter()
        .zip(after.iter())
        .take_while(|(before, after)| before == after)
        .count();
    let suffix_limit = before.len().min(after.len()).saturating_sub(prefix);
    let suffix = before
        .iter()
        .rev()
        .zip(after.iter().rev())
        .take(suffix_limit)
        .take_while(|(before, after)| before == after)
        .count();
    let end = after.len() - suffix;
    after[prefix..end]
        .iter()
        .enumerate()
        .map(|(index, line)| (prefix + index + 1, *line))
        .collect()
}

fn scratch_in<'a>(inventory: &PathInventory, paths: &'a [&str]) -> Vec<&'a str> {
    paths
        .iter()
        .copied()
        .filter(|path| {
            inventory.scratch.contains(path)
                && !inventory.declared.contains(path)
                && !inventory.required.contains(path)
                && !inventory.baseline.contains(path)
                && !inventory.user.contains(path)
        })
        .collect()
}

fn clean_checks(task: &TaskContract) -> serde_json::Map<String, serde_json::Value> {
    let obligations = obligations_for(task, crate::lean::risks::default_for_task(task));
    let mut coverage: serde_json::Map<String, serde_json::Value> = obligations
        .iter()
        .map(|(id, _)| {
            (
                id.clone(),
                serde_json::json!({"status": "ok", "note": format!("inspected {id}")}),
            )
        })
        .collect();
    coverage["H001"] = serde_json::json!({"status": "ok", "note":
        format!("{SOURCE_PATH}:3 qualifies crate::other::Value because line 1 imports crate::local::Value; the before image also imports both Value types, so this resolves a real conflict")});
    coverage["H003"] = serde_json::json!({"status": "ok", "note":
        "delivered contains intentional src/lib.rs, tests/fixtures/sample.json and declared output/report.md; checkout also preserves required Cargo.toml/README.md, baseline docs/baseline.md and user docs/user-notes.md; no scratch paths"});
    coverage["H004"] = serde_json::json!({"status": "ok", "note":
        format!("new lines 4-7 in {SOURCE_PATH} use strip_suffix/parse with descriptive names and structure; unrelated pre-existing comment on line 1 is preserved")});
    coverage
}

fn review_verdict(
    task: &TaskContract,
    checks: serde_json::Map<String, serde_json::Value>,
    findings: serde_json::Value,
) -> Verdict {
    let result = task_tool_result(
        "review",
        &serde_json::json!({"report": "Reviewed", "checks": checks, "findings": findings}),
    )
    .unwrap();
    result
        .validate_task_with_selection(task, true, &crate::lean::risks::default_for_task(task))
        .unwrap();
    match result {
        TurnResult::Review { verdict, .. } => verdict,
        _ => panic!("a review"),
    }
}

fn clean_verdict(task: &TaskContract) -> Verdict {
    review_verdict(task, clean_checks(task), serde_json::json!([]))
}

fn issue_verdict(task: &TaskContract, id: &str, note: String) -> Verdict {
    let mut checks = clean_checks(task);
    checks[id] = serde_json::json!({"status": "issue", "note": note});
    review_verdict(task, checks, serde_json::json!([]))
}

fn settle_review(task: &TaskContract, verdict: &mut Verdict) {
    settle(
        verdict,
        &obligations_for(task, crate::lean::risks::default_for_task(task)),
    );
}

fn assert_settle_blocks_with_ordinary_finding(
    task: &TaskContract,
    mut verdict: Verdict,
    id: &str,
    location: &str,
) {
    assert!(verdict.findings.is_empty());
    assert!(
        !verdict.approved,
        "{id} issue must not approve on admission"
    );
    settle_review(task, &mut verdict);
    assert!(
        !verdict.approved,
        "{id} issue must not approve after settlement"
    );
    assert!(
        verdict.findings.iter().any(|finding| {
            finding["check"] == id
                && finding["severity"] == "medium"
                && finding["issue"]
                    .as_str()
                    .unwrap_or_default()
                    .contains(location)
        }),
        "{id} settlement must supply a blocking check finding at {location}: {:?}",
        verdict.findings
    );
}

fn assert_clean_approves(task: &TaskContract) {
    let mut verdict = clean_verdict(task);
    settle_review(task, &mut verdict);
    assert!(
        verdict.approved && verdict.findings.is_empty(),
        "{:?}",
        verdict.findings
    );
}

// --- Obligation list, applicability and reserved ids -------------------------

#[test]
fn quality_rules_go_with_the_checks_they_are_about() {
    let task = code_task("t1");
    let checks = crate::lean::risks::default_for_task(&task);
    let ruled = |checks: &[(String, String)]| {
        let rules = crate::lean::prompts::QUALITY_CHECK_RULES;
        reviewer_prompt("/p", &task, "report", None, checks).contains(rules)
            && reviewer_followup(&task, "report", None, checks).contains(rules)
    };
    assert!(ruled(&checks));
    let texts: Vec<_> = checks
        .into_iter()
        .filter(|(id, _)| id == CONTEXT_CHECK || !is_hygiene_obligation_id(id))
        .collect();
    assert!(!ruled(&texts));
}

#[test]
fn code_that_follows_a_comparison_of_options_owes_the_hygiene_checks() {
    for options in ["t1-options", "t1-options-2"] {
        let mut task = code_task("t1");
        task.depends_on = vec![options.into()];
        assert!(task_review_applies(&task), "{options}");
        let risks = crate::lean::risks::default_for_task(&task);
        for prompt in [
            reviewer_prompt("/p", &task, "report", None, &risks),
            reviewer_followup(&task, "report", None, &risks),
        ] {
            assert!(prompt.contains("H006"), "{options}");
            assert!(prompt.contains(prompts::QUALITY_CHECK_RULES), "{options}");
        }
        assert!(
            reviewer_prompt("/p", &task, "report", None, &risks).contains(prompts::OPTIONS_REVIEW)
        );
    }
}

#[test]
fn tasks_that_write_no_code_are_checked_only_for_texts() {
    assert!(task_review_applies(&code_task("t1")));
    let changed = |change: fn(&mut TaskContract)| {
        let mut task = code_task("t1");
        change(&mut task);
        task
    };
    for task in [
        changed(|task| task.kind = crate::config::WorkKind::Options),
        changed(|task| task.options_for = Some("t1-options".into())),
        changed(|task| task.change_kind = ChangeKind::None),
    ] {
        assert!(!task_review_applies(&task));
        let checks = crate::lean::risks::default_for_task(&task);
        let hygiene = checks.iter().filter(|(id, _)| is_hygiene_obligation_id(id));
        let hygiene: Vec<&str> = hygiene.map(|(id, _)| id.as_str()).collect();
        assert_eq!(hygiene, [CONTEXT_CHECK]);
    }
}

#[test]
fn authored_hygiene_ids_are_reserved() {
    let mut task = code_task("t1");
    task.acceptance_criteria.push(AcceptanceCriterion {
        id: "H006".into(),
        text: "Authored reuse check".into(),
    });
    assert!(validate(&[task]).is_err());
}

// --- Concrete H001 fixtures --------------------------------------------

#[test]
fn h001_style_only_is_an_issue_but_a_real_name_conflict_approves() {
    assert_eq!(
        changed_lines(H001_BEFORE, H001_STYLE_ONLY),
        vec![(3, H001_STYLE_ONLY[2])]
    );
    assert_eq!(H001_CONFLICT_BEFORE[1], "use crate::other::Value;");
    assert_eq!(H001_CONFLICT[0], "use crate::local::Value;");
    assert!(H001_CONFLICT[2].contains("crate::other::Value"));

    let task = code_task("t1");
    let verdict = issue_verdict(
        &task,
        "H001",
        format!(
            "{SOURCE_PATH}:3 uses crate::other::Value fully qualified although line 1 imports that type; style-only, no name conflict"
        ),
    );
    assert_settle_blocks_with_ordinary_finding(&task, verdict, "H001", "src/lib.rs:3");
    assert_clean_approves(&task);
}

// --- Concrete H003 path inventories ------------------------------------------

#[test]
fn h003_scratch_in_delivered_commit_or_checkout_is_an_issue_but_intentional_paths_approve() {
    let delivered_scratch = scratch_in(&H003_VIOLATION, H003_VIOLATION.delivered);
    let checkout_scratch = scratch_in(&H003_VIOLATION, H003_VIOLATION.checkout);
    assert_eq!(delivered_scratch, vec!["debug-scratch.rs", "tmp/run.log"]);
    assert_eq!(
        checkout_scratch,
        vec![
            "scratch.py",
            ".cache/build.lock",
            "debug-scratch.rs",
            "tmp/run.log"
        ]
    );
    assert!(scratch_in(&H003_ACCEPTED, H003_ACCEPTED.delivered).is_empty());
    assert!(scratch_in(&H003_ACCEPTED, H003_ACCEPTED.checkout).is_empty());
    for path in [
        "src/lib.rs",
        "tests/fixtures/sample.json",
        "output/report.md",
        "Cargo.toml",
        "README.md",
        "docs/baseline.md",
        "docs/user-notes.md",
    ] {
        assert!(H003_ACCEPTED.checkout.contains(&path), "missing {path}");
        assert!(
            !H003_ACCEPTED.scratch.contains(&path),
            "unexpected scratch {path}"
        );
    }

    let task = code_task("t1");
    let note = format!(
        "delivered commit: {}; worker checkout: {}",
        delivered_scratch.join(", "),
        checkout_scratch.join(", ")
    );
    let verdict = issue_verdict(&task, "H003", note);
    assert_settle_blocks_with_ordinary_finding(&task, verdict, "H003", "debug-scratch.rs");
    assert_clean_approves(&task);
}

// --- Concrete H004 fixtures ---------------------------------------------------

#[test]
fn h004_comment_dependent_new_code_is_an_issue_but_clear_code_approves() {
    assert_eq!(H004_OPAQUE[0], H004_BEFORE[0]);
    assert_eq!(H004_CLEAR[0], H004_BEFORE[0]);
    let opaque = changed_lines(H004_BEFORE, H004_OPAQUE);
    assert_eq!(
        opaque.iter().map(|(line, _)| *line).collect::<Vec<_>>(),
        vec![4, 5, 6, 7]
    );
    assert!(opaque[1].1.contains("// flag means retry once"));
    assert!(opaque[2].1.contains("Some(42)") && opaque[2].1.contains("'!'"));
    let clear = changed_lines(H004_BEFORE, H004_CLEAR);
    assert_eq!(
        clear.iter().map(|(line, _)| *line).collect::<Vec<_>>(),
        vec![4, 5, 6, 7]
    );
    assert!(clear.iter().all(|(_, line)| !line.contains("//")));
    assert!(
        clear
            .iter()
            .any(|(_, line)| line.contains("strip_suffix(\"k\")"))
    );

    let task = code_task("t1");
    let verdict = issue_verdict(
        &task,
        "H004",
        format!(
            "{SOURCE_PATH}:6 uses '!' and magic 42 only explained by the comment on line 5; new code is not self-explanatory"
        ),
    );
    assert_settle_blocks_with_ordinary_finding(&task, verdict, "H004", "src/lib.rs:6");
    assert_clean_approves(&task);
}

// --- H005 size limits ---------------------------------------------------------

#[test]
fn a_size_violation_blocks_and_the_writer_knows_the_limits() {
    let task = code_task("t1");
    let writer = worker_prompt("/p", &task);
    assert!(writer.contains("under 30 lines of code, each source file under 300"));
    let note = format!("{SOURCE_PATH}:6 parse has 34 lines of code, 21 in the base");
    let verdict = issue_verdict(&task, "H005", note);
    assert_settle_blocks_with_ordinary_finding(&task, verdict, "H005", "src/lib.rs:6");
    assert_clean_approves(&task);
}

// --- Code quality checks -------------------------------------------------------

#[test]
fn quality_checks_reach_the_reviewer_the_writer_and_the_planner() {
    let task = code_task("t1");
    let risks = crate::lean::risks::default_for_task(&task);
    let first = reviewer_prompt("/p", &task, "report", None, &risks);
    let followup = reviewer_followup(&task, "report", None, &risks);
    for prompt in [&first, &followup] {
        for id in HYGIENE_OBLIGATION_IDS {
            assert_eq!(prompt.matches(&format!("- {id}: ")).count(), 1, "{id}");
        }
        assert!(prompt.contains("names the place and a concrete better version"));
        assert!(!prompt.contains("H002"));
    }
    assert!(first.contains("report every defect you find in this one review"));
    assert!(worker_prompt("/p", &task).contains("search the repository for an existing one"));
    assert!(planner_instructions().contains("existing functions, types, and patterns to reuse"));

    let mut report = code_task("t1");
    report.change_kind = ChangeKind::None;
    let risks = crate::lean::risks::default_for_task(&report);
    let prompt = reviewer_prompt("/p", &report, "report", None, &risks);
    assert!(!prompt.contains("a concrete better version"));
    assert!(!worker_prompt("/p", &report).contains("search the repository for an existing one"));
}

#[test]
fn repeated_code_blocks_but_taste_alone_does_not() {
    let task = code_task("t1");
    let note = format!("{SOURCE_PATH}:9 repeats parse_value in src/value.rs; call that instead");
    let verdict = issue_verdict(&task, "H006", note);
    assert_settle_blocks_with_ordinary_finding(&task, verdict, "H006", "src/lib.rs:9");

    let taste = serde_json::json!([{"check": "H010", "severity": "low",
        "issue": "a shorter name is possible", "where": "src/lib.rs:9"}]);
    let mut verdict = review_verdict(&task, clean_checks(&task), taste);
    settle_review(&task, &mut verdict);
    assert!(verdict.approved, "{:?}", verdict.findings);
}

// --- Ordinary settlement edges ------------------------------------------------

#[test]
fn settlement_keeps_reasoned_na_blocked_missing_and_empty_notes() {
    let task = code_task("t1");
    let obligations = obligations_for(&task, crate::lean::risks::default_for_task(&task));

    let mut na_checks = clean_checks(&task);
    na_checks["H008"] = serde_json::json!({"status": "n/a", "note":
        "the change only renames a private helper; it adds no parameter, type or state"});
    let mut na = review_verdict(&task, na_checks, serde_json::json!([]));
    settle(&mut na, &obligations);
    assert!(na.approved, "reasoned n/a must approve: {:?}", na.findings);

    let mut blocked_checks = clean_checks(&task);
    blocked_checks["H001"] = serde_json::json!({"status": "blocked", "note":
        format!("could not inspect {SOURCE_PATH}")});
    let mut blocked = review_verdict(&task, blocked_checks, serde_json::json!([]));
    assert!(!blocked.approved);
    settle(&mut blocked, &obligations);
    assert!(!blocked.approved);
    assert!(
        blocked
            .findings
            .iter()
            .any(|finding| finding["check"] == "H001")
    );

    let mut missing = clean_verdict(&task);
    missing.coverage.remove("H003");
    settle(&mut missing, &obligations);
    assert!(!missing.approved, "a missing H entry never approves");
    assert!(missing.findings.iter().any(|finding| {
        finding["issue"]
            .as_str()
            .unwrap_or_default()
            .contains("H003")
    }));

    let mut empty_checks = clean_checks(&task);
    empty_checks["H003"] = serde_json::json!({"status": "n/a", "note": "  "});
    let error = task_tool_result(
        "review",
        &serde_json::json!({"report": "Reviewed", "checks": empty_checks, "findings": []}),
    )
    .unwrap_err();
    assert!(error.to_string().contains("checks.H003"));
}

// --- Texts --------------------------------------------------------------------

#[test]
fn every_worker_and_its_reviewer_know_how_texts_introduce_their_context() {
    for kind in crate::config::WorkKind::ALL {
        for change_kind in [ChangeKind::Code, ChangeKind::None] {
            let mut task = code_task("t1");
            (task.kind, task.change_kind) = (kind, change_kind);
            let writer = worker_prompt("/p", &task);
            assert!(writer.contains(prompts::CLEAR_TEXT_RULES), "{kind:?}");
            let risks = crate::lean::risks::default_for_task(&task);
            let reviewer = reviewer_prompt("/p", &task, "report", None, &risks);
            assert_eq!(reviewer.matches("- H011: ").count(), 1, "{kind:?}");
        }
    }
}

#[test]
fn a_report_that_explains_nothing_goes_back() {
    let mut task = code_task("t1");
    task.change_kind = ChangeKind::None;
    task.kind = crate::config::WorkKind::Research;
    let review = |status: &str, note: &str| {
        let obligations = obligations_for(&task, crate::lean::risks::default_for_task(&task));
        let mut checks: serde_json::Map<String, serde_json::Value> = obligations
            .into_iter()
            .map(|(id, _)| (id, serde_json::json!({"status": "ok", "note": "read"})))
            .collect();
        checks[CONTEXT_CHECK] = serde_json::json!({"status": status, "note": note});
        let mut verdict = review_verdict(&task, checks, serde_json::json!([]));
        settle_review(&task, &mut verdict);
        verdict
    };
    assert!(review("ok", "every term is introduced").approved);
    let verdict = review(
        "issue",
        "report.md:4 uses \"lease\" before it says what one is",
    );
    assert!(!verdict.approved, "{:?}", verdict.findings);
}
