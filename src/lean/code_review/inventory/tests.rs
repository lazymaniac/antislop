use super::*;
use crate::config::shipped_review_risks;
use crate::lean::code_review::{Scope, ScopeFile, Topic};
use std::collections::BTreeSet;

fn config_with(extra: &str) -> Config {
    let example = crate::config::EXAMPLE_TOML;
    Config::from_toml(&format!("{example}\n{extra}")).unwrap()
}

fn files(paths: &[&str]) -> Vec<ScopeFile> {
    let file = |path: &&str| ScopeFile::new(path, 1, "x");
    paths.iter().map(file).collect()
}

/// The checks of a review of existing code.
fn code() -> Reviewed {
    Reviewed::new(&Scope::Project, &files(&["a.rs"]))
}

fn checks_of(config: &Config) -> Vec<Check> {
    inventory(config, code()).unwrap()
}

fn ids(checks: &[Check], wanted: fn(Source) -> bool) -> BTreeSet<String> {
    let matching = checks.iter().filter(|check| wanted(check.source));
    matching.map(|check| check.id.clone()).collect()
}

fn disabled(checks: &[Check]) -> BTreeSet<String> {
    let off = checks.iter().filter(|check| !check.enabled);
    off.map(|check| check.id.clone()).collect()
}

fn shipped_ids(kind: WorkKind) -> BTreeSet<String> {
    let rows = shipped_review_risks().get(&kind).into_iter().flatten();
    rows.map(|risk| risk.id.clone()).collect()
}

fn custom_risk(kind: &str, id: &str) -> String {
    format!("[[review_risks.{kind}]]\nid = \"{id}\"\nproblem = \"Own\"\ndetect = \"Look\"\n")
}

#[test]
fn default_inventory_holds_the_checks_of_every_source_that_judge_code() {
    let commands = ["cargo fmt --check", "cargo test"];
    let config = config_with(&format!("[verification]\ncommands = {commands:?}\n"));
    let checks = checks_of(&config);

    let size = Rule::ALL.map(|rule| format!("size:{}", rule.name()));
    let command = commands.map(|command| format!("cmd:{}", &hash(command)[..16]));
    let mut hygiene = BTreeSet::from(tasks::HYGIENE_OBLIGATION_IDS.map(str::to_owned));
    assert!(hygiene.remove("H005"), "the size checks answer for it");
    assert!(
        hygiene.remove("H001"),
        "imports are judged in a change only"
    );
    let gates = tasks::GATES
        .iter()
        .map(|gate| format!("gate:{}", gate.id))
        .collect::<BTreeSet<_>>();
    let risks = ids(&checks, |s| matches!(s, Source::Risk(_)));

    assert_eq!(ids(&checks, |s| s == Source::Size), BTreeSet::from(size));
    assert_eq!(
        ids(&checks, |s| s == Source::Command),
        BTreeSet::from(command)
    );
    assert_eq!(ids(&checks, |s| s == Source::Hygiene), hygiene);
    assert_eq!(ids(&checks, |s| matches!(s, Source::Gate(_))), gates);
    assert_eq!((risks.len(), gates.len()), (56, 3));
    assert_eq!(
        checks.len(),
        Rule::ALL.len() + 2 + 56 + 8 + 3,
        "no id repeats"
    );
    let unique: BTreeSet<&str> = checks.iter().map(|check| check.id.as_str()).collect();
    assert_eq!(unique.len(), checks.len());
    assert!(checks.iter().all(|check| !check.text.trim().is_empty()));
    assert!(disabled(&checks).is_empty());
}

#[test]
fn checks_of_plans_reports_and_tasks_are_left_out() {
    let all = files(&["a.rs", "README.md"]);
    let commit = Scope::Commit("c1".into());
    let checks = inventory(&config_with(""), Reviewed::new(&commit, &all)).unwrap();
    let kinds = [
        WorkKind::Planning,
        WorkKind::Options,
        WorkKind::Research,
        WorkKind::Analysis,
        WorkKind::Orchestration,
    ];
    for check in &checks {
        if let Source::Risk(kind) = check.source {
            assert!(!kinds.contains(&kind), "{}", check.id);
        }
        for word in [
            "worker",
            "acceptance criteri",
            "the diff",
            "this change",
            "verdict",
        ] {
            let hygiene = check.source == Source::Hygiene;
            assert!(
                hygiene || !check.text.contains(word),
                "{}: {word}",
                check.id
            );
        }
    }
}

#[test]
fn a_check_of_a_change_needs_a_change_and_one_of_documents_a_document() {
    let config = config_with("");
    let found = |scope: Scope, paths: &[&str]| -> BTreeSet<String> {
        let checks = inventory(&config, Reviewed::new(&scope, &files(paths))).unwrap();
        ids(&checks, |source| {
            matches!(source, Source::Risk(_) | Source::Hygiene)
        })
    };
    let set = |ids: &[&str]| -> BTreeSet<String> { ids.iter().map(|id| (*id).into()).collect() };
    let code = found(Scope::Project, &["a.rs"]);
    let change = found(Scope::WorkingDiff, &["a.rs"]);
    let both = found(Scope::Project, &["a.rs", "README.md"]);
    let documents = found(Scope::WorkingDiff, &["README.md"]);

    assert_eq!(
        &change - &code,
        set(&["H001", "R038", "R172", "R175", "R332"])
    );
    let texts = set(&["R088", "R089", "R090", "R200", "R263"]);
    assert_eq!(&both - &code, texts);
    let everywhere = set(&["H011", "R260"]);
    assert_eq!(documents, &(&both - &code) | &everywhere);
}

#[test]
fn a_review_of_documents_starts_no_gate_and_no_check_of_code() {
    let reviewed = Reviewed::new(&Scope::Project, &files(&["README.md", "docs/a.rst"]));
    let checks = inventory(&config_with(""), reviewed).unwrap();
    assert!(ids(&checks, |source| matches!(source, Source::Gate(_))).is_empty());
    let hygiene = ids(&checks, |source| source == Source::Hygiene);
    assert_eq!(hygiene, BTreeSet::from([tasks::CONTEXT_CHECK.to_owned()]));
}

#[test]
fn a_project_says_what_a_code_review_judges_with_its_own_entry() {
    let shipped = custom_risk("code_quality", "R181");
    let own = custom_risk("planning", "R900") + "code_review = \"code\"\n";
    let off = custom_risk("implementation", "R901") + "code_review = \"never\"\n";
    let checks = checks_of(&config_with(&(shipped + &own + &off)));
    let listed = ids(&checks, |source| matches!(source, Source::Risk(_)));

    assert!(
        !listed.contains("R181"),
        "it keeps the use it is shipped with"
    );
    assert!(listed.contains("R900") && !listed.contains("R901"));
}

#[test]
fn gates_are_told_to_judge_and_not_to_change() {
    for check in checks_of(&config_with("")) {
        let Source::Gate(kind) = check.source else {
            continue;
        };
        let gate = tasks::GATES.iter().find(|gate| gate.kind == kind).unwrap();
        assert_ne!(check.text, gate.focus, "{}", check.id);
    }
}

#[test]
fn command_checks_carry_the_command_once() {
    let config = config_with("[verification]\ncommands = [\"make\", \"make\"]\n");
    let checks = checks_of(&config);
    let commands: Vec<_> = checks
        .iter()
        .filter(|check| check.source == Source::Command)
        .map(|check| check.text.as_str())
        .collect();
    assert_eq!(commands, ["make"]);
}

#[test]
fn custom_risk_appears_under_its_kind() {
    let checks = checks_of(&config_with(&custom_risk("ui_design", "R900")));
    let custom = checks.iter().find(|check| check.id == "R900").unwrap();
    assert_eq!(custom.source, Source::Risk(WorkKind::UiDesign));
    assert_eq!(custom.text, "Own How to check: Look");
    assert!(custom.enabled);
}

#[test]
fn emptied_list_disables_its_shipped_risks() {
    let checks = checks_of(&config_with("[review_risks]\nsecurity_performance = []\n"));
    assert_eq!(
        disabled(&checks),
        shipped_ids(WorkKind::SecurityPerformance)
    );
}

#[test]
fn replaced_list_disables_only_the_missing_shipped_risks() {
    let kept = shipped_ids(WorkKind::SecurityPerformance)
        .pop_first()
        .unwrap();
    let extra =
        custom_risk("security_performance", &kept) + &custom_risk("security_performance", "R900");
    let checks = checks_of(&config_with(&extra));

    let mut missing = shipped_ids(WorkKind::SecurityPerformance);
    missing.remove(&kept);
    assert_eq!(disabled(&checks), missing);
    let replaced = checks.iter().find(|check| check.id == kept).unwrap();
    assert_eq!(replaced.text, "Own How to check: Look");
}

#[test]
fn switched_off_code_size_disables_the_size_checks() {
    let checks = checks_of(&config_with("[code_size]\nenabled = false\n"));
    assert_eq!(disabled(&checks), ids(&checks, |s| s == Source::Size));
    assert_eq!(disabled(&checks).len(), Rule::ALL.len());
}

#[test]
fn size_texts_name_the_configured_limits() {
    let checks = checks_of(&config_with("[code_size]\nmax_parameters = 7\n"));
    let parameters = checks.iter().find(|check| check.id == "size:parameters");
    assert!(parameters.unwrap().text.contains('7'));
}

#[test]
fn invalid_catalog_returns_the_existing_error() {
    let mut config = config_with(&custom_risk("analysis", "R900"));
    config.review_risks.get_mut(&WorkKind::Analysis).unwrap()[0].id = "bad".into();
    let expected = risks::try_effective_for_kind(&config, WorkKind::Analysis).unwrap_err();
    let error = inventory(&config, code()).unwrap_err();
    assert_eq!(error.to_string(), expected.to_string());
}

#[test]
fn checks_survive_storage() {
    let checks = checks_of(&config_with(""));
    let stored = serde_json::to_string(&checks).unwrap();
    let read: Vec<Check> = serde_json::from_str(&stored).unwrap();
    assert_eq!(read, checks);
}

#[test]
fn a_check_stored_without_its_use_still_judges_every_file() {
    let mut stored = serde_json::to_value(&checks_of(&config_with(""))[0]).unwrap();
    assert!(stored.as_object_mut().unwrap().remove("used").is_some());
    let read: Check = serde_json::from_value(stored).unwrap();
    assert_eq!(read.used, CodeReviewUse::All);
}

fn checks_about(topic: Topic, config: &Config, paths: &[&str]) -> Vec<Check> {
    let reviewed = Reviewed::new(&Scope::Project, &files(paths));
    inventory(config, reviewed.about(topic)).unwrap()
}

fn security_checks_of(config: &Config, paths: &[&str]) -> Vec<Check> {
    checks_about(Topic::Security, config, paths)
}

#[test]
fn a_security_review_asks_about_weaknesses_and_dependencies_only() {
    let config = config_with("[verification]\ncommands = [\"cargo test\"]\n");
    let checks = security_checks_of(&config, &["a.rs", "Cargo.toml", "README.md"]);
    let weaknesses: BTreeSet<String> = (1..=14).map(|number| format!("S{number:03}")).collect();
    let dependencies = BTreeSet::from(["D001", "D002", "D003"].map(str::to_owned));
    let gate = BTreeSet::from(["gate:security".to_owned()]);
    assert_eq!(ids(&checks, |s| s == Source::Security), weaknesses);
    assert_eq!(ids(&checks, |s| s == Source::Dependency), dependencies);
    assert_eq!(ids(&checks, |s| matches!(s, Source::Gate(_))), gate);
    assert_eq!(checks.len(), 14 + 3 + 1, "nothing else is asked");
    assert_eq!(Topic::of(&checks), Topic::Security);
    assert_eq!(Topic::of(&checks_of(&config)), Topic::Quality);
    for check in checks.iter().filter(|check| check.id != "gate:security") {
        let title = check_title(&check.id, Some(check.source), &check.text);
        assert!(
            title.len() < check.text.len(),
            "how to look is no title: {title}"
        );
    }
}

#[test]
fn quality_and_security_in_one_review_ask_each_question_once() {
    let own = custom_risk("security_performance", "R950");
    let commands = "[verification]\ncommands = [\"cargo test\"]\n";
    let config = config_with(&(commands.to_owned() + &own));
    let paths = ["a.rs", "Cargo.toml", "README.md"];
    let all = |topic| ids(&checks_about(topic, &config, &paths), |_| true);
    let checks = checks_about(Topic::Both, &config, &paths);
    assert_eq!(ids(&checks, |_| true).len(), checks.len(), "no id repeats");
    assert_eq!(Topic::of(&checks), Topic::Both);

    let both = all(Topic::Both);
    let set = |ids: &[&str]| -> BTreeSet<String> { ids.iter().map(|id| (*id).into()).collect() };
    assert_eq!(&all(Topic::Security) - &both, set(&[]));
    let asked_by_security = set(&[
        "R051",
        "R052",
        "R053",
        "R054",
        "R055",
        "R056",
        "R058",
        "R061",
        "R416",
        "gate:security-performance-audit",
    ]);
    assert_eq!(&all(Topic::Quality) - &both, asked_by_security);
    let added = &(&both - &all(Topic::Quality)) - &all(Topic::Security);
    assert_eq!(added, set(&["gate:performance"]));
    let gate = checks.iter().find(|check| check.id == "gate:performance");
    let gate = gate.unwrap();
    let title = check_title(&gate.id, Some(gate.source), &gate.text);
    assert_eq!(title, "Performance Audit");
    assert!(!gate.text.contains("secrets"));
}

#[test]
fn a_risk_that_the_project_worded_anew_is_asked_beside_the_weaknesses() {
    let own = custom_risk("security_performance", "R052");
    let checks = checks_about(Topic::Both, &config_with(&own), &["a.rs"]);
    let asked: Vec<&str> = checks
        .iter()
        .filter(|check| check.id == "R052")
        .map(|check| check.text.as_str())
        .collect();
    assert_eq!(asked, ["Own How to check: Look"]);
}

#[test]
fn dependencies_are_asked_about_only_where_a_file_names_some() {
    let checks = security_checks_of(&config_with(""), &["a.rs", "Cargo.lock"]);
    assert!(ids(&checks, |source| source == Source::Dependency).is_empty());
    // A document can hold a secret and nothing else that is asked about.
    let checks = security_checks_of(&config_with(""), &["README.md"]);
    let all: Vec<&str> = checks.iter().map(|check| check.id.as_str()).collect();
    assert_eq!(all, ["S008"]);
}

#[test]
fn a_security_review_asks_what_the_project_itself_wants_to_know() {
    let own = custom_risk("security_performance", "R950");
    let checks = security_checks_of(&config_with(&own), &["a.rs"]);
    let own = ids(&checks, |source| matches!(source, Source::Risk(_)));
    assert_eq!(own, BTreeSet::from(["R950".to_owned()]));
}
