use super::*;
use std::collections::BTreeMap;

fn example() -> &'static str {
    include_str!("../../examples/antislop.toml")
}

fn with_extra(extra: &str) -> String {
    format!("{}\n{extra}", example())
}

fn risk_entry(kind: &str, id: &str, problem: &str, detect: &str) -> String {
    format!(
        "[[review_risks.{kind}]]\nid = \"{id}\"\nproblem = \"{problem}\"\ndetect = \"{detect}\"\n"
    )
}

#[test]
fn risk_catalog_defaults_overrides_and_roundtrip() {
    let omitted = Config::from_toml(example()).unwrap();
    assert!(omitted.review_risks.is_empty());
    assert!(
        !serde_json::to_value(&omitted)
            .unwrap()
            .as_object()
            .unwrap()
            .contains_key("review_risks")
    );

    let empty = Config::from_toml(&with_extra(
        "[review_risks]\nanalysis = []\nui_design = []\n",
    ))
    .unwrap();
    assert!(empty.review_risks[&WorkKind::Analysis].is_empty());
    assert!(empty.review_risks[&WorkKind::UiDesign].is_empty());
    let value = serde_json::to_value(&empty).unwrap();
    assert_eq!(value["review_risks"]["analysis"], serde_json::json!([]));
    let restored: Config = serde_json::from_value(value).unwrap();
    assert_eq!(restored, empty);

    let replacement = Config::from_toml(&with_extra(&risk_entry(
        "analysis",
        "R900",
        "Replacement problem",
        "Replacement detection",
    )))
    .unwrap();
    assert_eq!(replacement.review_risks[&WorkKind::Analysis].len(), 1);
    assert_eq!(replacement.review_risks[&WorkKind::Analysis][0].id, "R900");
    let restored: Config =
        serde_json::from_value(serde_json::to_value(&replacement).unwrap()).unwrap();
    assert_eq!(restored, replacement);
}

#[test]
fn shipped_risks_leave_the_ids_from_r900_to_projects() {
    let shipped = super::review_risks::shipped().values().flatten();
    let numbers = shipped.map(|risk| risk.id[1..].parse::<u32>().unwrap());
    assert!(numbers.max().unwrap() < 900);
}

#[test]
fn an_entry_keeps_what_a_code_review_judges_with_it() {
    let entry = risk_entry("analysis", "R900", "problem", "detect");
    let named = Config::from_toml(&with_extra(&format!("{entry}code_review = \"code\"\n")));
    let named = named.unwrap();
    let value = serde_json::to_value(&named).unwrap();
    assert_eq!(value["review_risks"]["analysis"][0]["code_review"], "code");
    let restored: Config = serde_json::from_value(value).unwrap();
    assert_eq!(restored, named);

    let unnamed = Config::from_toml(&with_extra(&entry)).unwrap();
    let value = serde_json::to_value(&unnamed).unwrap();
    let entry = value["review_risks"]["analysis"][0].as_object().unwrap();
    assert!(!entry.contains_key("code_review"));
}

#[test]
fn risk_catalog_rejects_bad_entries_without_echoing_values() {
    let cases = [
        (
            "[review_risks.context]\nexecutor = \"secret-value\"\n",
            "unknown",
            "review_risks",
        ),
        (
            "[review_risks.secret-value]\nid = \"R900\"\n",
            "unknown review risk work kind",
            "review_risks",
        ),
        (
            "[review_risks.refactoring]\nid = \"R900\"\n",
            "unknown review risk work kind",
            "review_risks.refactoring",
        ),
        (
            "[[review_risks.analysis]]\nvalue = \"secret-value\"\n",
            "unknown field",
            "value",
        ),
        (
            &risk_entry("analysis", "R900", "problem", "detect")
                .replace("detect = \"detect\"", "detect = 42"),
            "incorrect value or type",
            "expected a string",
        ),
        (
            &risk_entry("analysis", "R900", "problem", "detect")
                .replace("detect = \"detect\"\n", ""),
            "missing field",
            "detect",
        ),
        (
            &(risk_entry("analysis", "R900", "problem", "detect")
                + "code_review = \"secret-value\"\n"),
            "expected one of `never`, `code`, `change`, `documents`, `all`",
            "review_risks.analysis[0]",
        ),
        (
            &risk_entry("analysis", "R900", " ", "detect"),
            "nonblank",
            "problem",
        ),
        (
            &risk_entry("analysis", "r900", "problem", "detect"),
            "ASCII digits",
            "id",
        ),
    ];
    for (extra, expected, location) in cases {
        let error = Config::from_toml(&with_extra(extra))
            .unwrap_err()
            .to_string();
        assert!(error.contains(expected), "{error}");
        assert!(error.contains(location), "{error}");
        assert!(!error.contains("secret-value"), "{error}");
    }
}

#[test]
fn risk_catalog_diagnostics_follow_legal_toml_source_forms() {
    let cases = [
        (
            with_extra(
                "[[review_risks.analysis]] # keep this comment\nid = \"R900\"\nproblem = \"problem\"\ndetect = 42\n",
            ),
            "review_risks.analysis[0]",
        ),
        (
            format!("review_risks = \"secret-value\"\n{}", example()),
            "review risk catalog review_risks:",
        ),
        (
            format!(
                "review_risks.analysis = [{{ id = \"R900\", problem = \"problem\", detect = 42 }}]\n{}",
                example()
            ),
            "review_risks.analysis[0]",
        ),
        (
            format!(
                "[review_risks] # keep this comment\nanalysis = \"secret-value\"\n{}",
                example()
            ),
            "review_risks.analysis",
        ),
        (
            format!(
                "[review_risks.\"analysis\"] # quoted dotted key\nid = 42\n{}",
                example()
            ),
            "review_risks.analysis",
        ),
    ];
    for (source, location) in cases {
        let error = Config::from_toml(&source).unwrap_err().to_string();
        assert!(error.contains("review risk catalog"), "{error}");
        assert!(error.contains(location), "{error}");
        assert!(!error.contains("secret-value"), "{error}");
    }
}

#[test]
fn risk_catalog_rejects_duplicates_and_builtin_reassignment() {
    let duplicate = format!(
        "{}{}{}",
        risk_entry("analysis", "R900", "one", "one"),
        risk_entry("analysis", "R900", "two", "two"),
        risk_entry("ui_design", "R901", "three", "three")
    );
    let error = Config::from_toml(&with_extra(&duplicate))
        .unwrap_err()
        .to_string();
    assert!(error.contains("duplicate"), "{error}");
    assert!(
        error.contains("analysis[0]") && error.contains("analysis[1]"),
        "{error}"
    );

    let across = format!(
        "{}{}",
        risk_entry("analysis", "R900", "one", "one"),
        risk_entry("ui_design", "R900", "two", "two")
    );
    let error = Config::from_toml(&with_extra(&across))
        .unwrap_err()
        .to_string();
    assert!(error.contains("duplicate"), "{error}");
    assert!(
        error.contains("analysis[0]") && error.contains("ui_design[0]"),
        "{error}"
    );

    let inherited = risk_entry("ui_design", "R086", "reassigned", "reassigned");
    let error = Config::from_toml(&with_extra(&inherited))
        .unwrap_err()
        .to_string();
    assert!(error.contains("reassign"), "{error}");
    assert!(error.contains("ui_design[0]"), "{error}");
    assert!(error.contains("review_risks.analysis[0].id"), "{error}");
    assert!(error.contains("duplicate locations"), "{error}");

    let disabled = format!(
        "[review_risks]\nanalysis = []\n{}",
        risk_entry("implementation", "R086", "reassigned", "reassigned")
    );
    let error = Config::from_toml(&with_extra(&disabled))
        .unwrap_err()
        .to_string();
    assert!(error.contains("reassign"), "{error}");
    assert!(error.contains("implementation[0]"), "{error}");
}

#[test]
fn risk_catalog_enforces_reserved_ids_and_admission_byte_limits() {
    for id in ["goal", "C1", "R", "r900", "R１２"] {
        let error = Config::from_toml(&with_extra(&risk_entry(
            "analysis", id, "problem", "detect",
        )))
        .unwrap_err()
        .to_string();
        assert!(error.contains("review_risks.analysis[0].id"), "{error}");
        assert!(
            error.contains("risk ID") || error.contains("reserved"),
            "{error}"
        );
    }

    let long_id = format!("R{}", "1".repeat(16));
    let error = Config::from_toml(&with_extra(&risk_entry(
        "analysis", &long_id, "problem", "detect",
    )))
    .unwrap_err()
    .to_string();
    assert!(error.contains("16"), "{error}");
    assert!(error.contains("review_risks.analysis[0].id"), "{error}");

    let field = "é".repeat(128);
    let detect = "d".repeat(256);
    let valid = Config::from_toml(&with_extra(&risk_entry(
        "analysis", "R900", &field, &detect,
    )))
    .unwrap();
    let rendered = crate::lean::risks::effective_for_kind(&valid, WorkKind::Analysis);
    assert_eq!(rendered[0].1.len(), 527);
    assert_eq!(super::review_risks::rendered_risk_limit(), 527);

    let error = Config::from_toml(&with_extra(&risk_entry(
        "analysis",
        "R900",
        &"é".repeat(129),
        "detect",
    )))
    .unwrap_err()
    .to_string();
    assert!(
        error.contains("review_risks.analysis[0].problem"),
        "{error}"
    );
    assert!(error.contains("256"), "{error}");

    let control = risk_entry("analysis", "R900", "problem", "detect")
        .replace("problem = \"problem\"", "problem = \"bad\\ttext\"");
    let error = Config::from_toml(&with_extra(&control))
        .unwrap_err()
        .to_string();
    assert!(error.contains("control"), "{error}");
    assert!(
        error.contains("review_risks.analysis[0].problem"),
        "{error}"
    );
}

#[test]
fn risk_selection_accounting_uses_actual_json_and_rendered_separators() {
    let empty = super::review_risks::account_selection(std::iter::empty::<(&str, &str)>()).unwrap();
    assert_eq!(empty.encoded_bytes, 2);
    assert_eq!(
        super::review_risks::encode_selection(std::iter::empty::<(&str, &str)>())
            .unwrap()
            .len(),
        2
    );
    let entries = [
        ("R1".to_owned(), "quote\" slash\\ é".to_owned()),
        ("R2".to_owned(), "x".repeat(527)),
    ];
    let accounting = super::review_risks::account_selection(
        entries
            .iter()
            .map(|(id, text)| (id.as_str(), text.as_str())),
    )
    .unwrap();
    let encoded = super::review_risks::encode_selection(
        entries
            .iter()
            .map(|(id, text)| (id.as_str(), text.as_str())),
    )
    .unwrap();
    assert_eq!(accounting.encoded_bytes, encoded.len());
    let rendered = entries
        .iter()
        .map(|(id, text)| format!("- {id}: {text}"))
        .collect::<Vec<_>>()
        .join("\n");
    assert_eq!(accounting.rendered_bytes, rendered.len());
    assert_eq!(accounting.rendered_prompt_bytes(), rendered.len() + 1);

    let at_limit = super::review_risks::SelectionAccounting {
        encoded_bytes: super::review_risks::MAX_RISK_SELECTION_BYTES,
        rendered_bytes: super::review_risks::MAX_RISK_SELECTION_BYTES - 1,
        entries: 1,
    };
    super::review_risks::validate_selection_budget(&at_limit).unwrap();
    let over = super::review_risks::SelectionAccounting {
        encoded_bytes: super::review_risks::MAX_RISK_SELECTION_BYTES + 1,
        ..at_limit
    };
    let error = super::review_risks::validate_selection_budget(&over)
        .unwrap_err()
        .to_string();
    assert!(error.contains("1 MiB"), "{error}");
}

#[test]
fn risk_catalog_rejects_an_over_budget_effective_kind() {
    let entries = (0..2200)
        .map(|index| {
            risk_entry(
                "analysis",
                &format!("R{:015}", 900000 + index),
                &"p".repeat(256),
                &"d".repeat(256),
            )
        })
        .collect::<String>();
    let error = Config::from_toml(&with_extra(&entries))
        .unwrap_err()
        .to_string();
    assert!(error.contains("review_risks.analysis"), "{error}");
    assert!(error.contains("1 MiB"), "{error}");
    assert!(error.contains("encoded="), "{error}");
    assert!(error.contains("rendered prompt="), "{error}");
}

#[test]
fn shipped_catalog_matches_the_independent_golden_digest() {
    let mut canonical = String::new();
    let mut counts = BTreeMap::new();
    for kind in WorkKind::ALL {
        let checks = super::review_risks::shipped()
            .get(&kind)
            .cloned()
            .unwrap_or_default();
        counts.insert(crate::lean::tasks::work_kind_name(kind), checks.len());
        for check in checks {
            canonical.push_str(&format!(
                "{}\t{}\t{}\t{}\n",
                crate::lean::tasks::work_kind_name(kind),
                check.id,
                check.problem,
                check.detect
            ));
        }
    }
    assert_eq!(canonical.matches('\n').count(), 108);
    assert_eq!(
        crate::hash(canonical),
        "8b570a83c80f07f8b5dd126a309746383c525cdd80e86401d39576a83f8d1341"
    );
    assert_eq!(
        counts,
        BTreeMap::from([
            ("analysis", 5),
            ("architecture", 9),
            ("code_quality", 13),
            ("delivery", 6),
            ("implementation", 26),
            ("options", 6),
            ("orchestration", 3),
            ("planning", 10),
            ("research", 6),
            ("security_performance", 14),
            ("testing", 7),
            ("ui_design", 0),
            ("writing", 3),
        ])
    );
}
