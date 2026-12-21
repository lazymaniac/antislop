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
    assert_eq!(canonical.matches('\n').count(), 92);
    assert_eq!(
        crate::hash(canonical),
        "28e8fac066e0838800d82f5c6e6e312931f91a3f950551a62853074ca8f463e4"
    );
    assert_eq!(
        counts,
        BTreeMap::from([
            ("analysis", 5),
            ("architecture", 9),
            ("code_quality", 11),
            ("delivery", 6),
            ("implementation", 14),
            ("options", 6),
            ("orchestration", 3),
            ("planning", 10),
            ("research", 6),
            ("security_performance", 13),
            ("testing", 6),
            ("ui_design", 0),
            ("writing", 3),
        ])
    );
}
