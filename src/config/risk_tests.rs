use super::review_risks::{self, effective, library, shipped, validate_selection_structure};
use super::*;
use crate::lean::tasks::work_kind_name;
use std::collections::BTreeMap;

fn own_check(problem: &str, detect: &str) -> OwnCheck {
    OwnCheck {
        problem: problem.into(),
        detect: detect.into(),
    }
}

fn with_own_check(id: &str, check: OwnCheck) -> Config {
    let mut config = Config::example();
    config.own_checks.insert(id.into(), check);
    config
}

fn switch(config: &mut Config, kind: WorkKind, id: &str, on: bool) {
    let group = config.checks.entry(work_kind_name(kind).into());
    group.or_default().insert(id.into(), on);
}

fn ids(config: &Config, kind: WorkKind) -> Vec<String> {
    let checks = effective(config, work_kind_name(kind)).into_iter();
    checks.map(|check| check.id).collect()
}

#[test]
fn shipped_risks_leave_the_ids_from_r900_to_the_user() {
    let numbers = shipped()
        .values()
        .flatten()
        .map(|risk| risk.id[1..].parse::<u32>().unwrap());
    assert!(numbers.max().unwrap() < 900);
}

#[test]
fn a_shipped_check_is_for_its_own_kind_until_the_user_says_otherwise() {
    let mut config = Config::example();
    let analysis = ids(&config, WorkKind::Analysis);
    assert_eq!(analysis.len(), 5);
    let id = analysis[0].clone();
    switch(&mut config, WorkKind::Analysis, &id, false);
    switch(&mut config, WorkKind::Testing, &id, true);
    assert_eq!(ids(&config, WorkKind::Analysis), analysis[1..]);
    assert!(ids(&config, WorkKind::Testing).contains(&id));
    assert_eq!(
        ids(&config, WorkKind::Research),
        ids(&Config::example(), WorkKind::Research)
    );
    config.validate().unwrap();
}

#[test]
fn an_own_check_is_in_the_library_and_with_whom_the_user_gave_it_to() {
    let mut config = with_own_check("R900", own_check("Own", "Look"));
    assert_eq!(library(&config).count(), 110);
    let has = |config: &Config| -> Vec<WorkKind> {
        let kinds = WorkKind::ALL.into_iter();
        kinds
            .filter(|kind| ids(config, *kind).contains(&"R900".into()))
            .collect()
    };
    assert!(has(&config).is_empty());
    switch(&mut config, WorkKind::Writing, "R900", true);
    switch(&mut config, WorkKind::UiDesign, "R900", true);
    assert_eq!(has(&config), [WorkKind::Writing, WorkKind::UiDesign]);
    let rendered = crate::lean::risks::effective_for_kind(&config, WorkKind::UiDesign);
    assert_eq!(rendered, [("R900".into(), "Own How to check: Look".into())]);
}

#[test]
fn an_own_check_that_no_reviewer_could_be_asked_is_refused() {
    let long = "é".repeat(129);
    for (id, problem, expected) in [
        ("goal", "problem", "an R and digits"),
        ("C1", "problem", "an R and digits"),
        ("r900", "problem", "an R and digits"),
        ("R１２", "problem", "an R and digits"),
        ("H001", "problem", "an R and digits"),
        ("R12345678901234567", "problem", "an R and digits"),
        ("R086", "problem", "antislop ships a check with this id"),
        ("R900", " ", "must not be blank"),
        ("R900", "a\ttab", "control characters"),
        ("R900", &long, "at most 256 bytes"),
    ] {
        let config = with_own_check(id, own_check(problem, "detect"));
        let error = config.validate().unwrap_err().to_string();
        assert!(error.starts_with(&format!("check {id}: ")), "{error}");
        assert!(error.contains(expected), "{error}");
    }
    let longest = own_check(&"é".repeat(128), &"d".repeat(256));
    with_own_check("R900", longest).validate().unwrap();
}

#[test]
fn a_selection_has_each_known_check_once() {
    let valid = [("R1", "text"), ("H001", "text")];
    validate_selection_structure(valid).unwrap();
    for (entry, problem) in [
        (("X1", "text"), "no id of a check"),
        (("goal", "text"), "no id of a check"),
        (("R2", " "), "blank"),
        (("H001", "text"), "repeats"),
    ] {
        let entries = valid.into_iter().chain([entry]);
        let error = validate_selection_structure(entries)
            .unwrap_err()
            .to_string();
        assert!(error.contains(problem) && error.contains("[2]"), "{error}");
    }
}

#[test]
fn risk_selection_accounting_uses_actual_json_and_rendered_separators() {
    let empty = review_risks::account_selection(std::iter::empty::<(&str, &str)>()).unwrap();
    assert_eq!(empty.encoded_bytes, 2);
    assert_eq!(
        review_risks::encode_selection(std::iter::empty::<(&str, &str)>())
            .unwrap()
            .len(),
        2
    );
    let entries = [
        ("R1".to_owned(), "quote\" slash\\ é".to_owned()),
        ("R2".to_owned(), "x".repeat(527)),
    ];
    let accounting = review_risks::account_selection(
        entries
            .iter()
            .map(|(id, text)| (id.as_str(), text.as_str())),
    )
    .unwrap();
    let encoded = review_risks::encode_selection(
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

    let at_limit = review_risks::SelectionAccounting {
        encoded_bytes: review_risks::MAX_RISK_SELECTION_BYTES,
        rendered_bytes: review_risks::MAX_RISK_SELECTION_BYTES - 1,
        entries: 1,
    };
    review_risks::validate_selection_budget(&at_limit).unwrap();
    let over = review_risks::SelectionAccounting {
        encoded_bytes: review_risks::MAX_RISK_SELECTION_BYTES + 1,
        ..at_limit
    };
    let error = review_risks::validate_selection_budget(&over)
        .unwrap_err()
        .to_string();
    assert!(error.contains("1 MiB"), "{error}");
}

#[test]
fn more_own_checks_than_fit_one_review_are_refused() {
    let mut config = Config::example();
    let check = own_check(&"p".repeat(256), &"d".repeat(256));
    for number in 0..2200 {
        let id = format!("R{}", 900_000 + number);
        config.own_checks.insert(id.clone(), check.clone());
        switch(&mut config, WorkKind::Analysis, &id, true);
    }
    let error = config.validate().unwrap_err().to_string();
    assert!(error.contains("checks of analysis"), "{error}");
    assert!(error.contains("1 MiB"), "{error}");
}

#[test]
fn shipped_catalog_matches_the_independent_golden_digest() {
    let mut canonical = String::new();
    let mut counts = BTreeMap::new();
    for kind in WorkKind::ALL {
        let checks = shipped().get(&kind).cloned().unwrap_or_default();
        counts.insert(work_kind_name(kind), checks.len());
        for check in checks {
            canonical.push_str(&format!(
                "{}\t{}\t{}\t{}\n",
                work_kind_name(kind),
                check.id,
                check.problem,
                check.detect
            ));
        }
    }
    assert_eq!(canonical.matches('\n').count(), 109);
    assert_eq!(
        crate::hash(canonical),
        "871a5e653c5b1d8cdee6066361142eb95fb3fa8f99004642d0644d1145c37f0f"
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
            ("security_performance", 15),
            ("testing", 7),
            ("ui_design", 0),
            ("writing", 3),
        ])
    );
}
