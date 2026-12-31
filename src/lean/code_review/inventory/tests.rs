use super::*;
use crate::lean::code_review::{Scope, ScopeFile, Topic};
use std::collections::BTreeSet;

fn config_with(extra: &str) -> Config {
    let example = crate::config::EXAMPLE_TOML;
    Config::from_toml(&format!("{example}\n{extra}")).unwrap()
}

/// The check commands of a project.
fn commands(commands: &[&str]) -> String {
    let numbered = commands.iter().enumerate();
    let table = |(number, run): (usize, &&str)| format!("[commands.{number:03}]\nrun = {run:?}\n");
    numbered.map(table).collect()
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
    inventory(config, code())
}

fn ids(checks: &[Check], wanted: fn(Source) -> bool) -> BTreeSet<String> {
    let matching = checks.iter().filter(|check| wanted(check.source));
    matching.map(|check| check.id.clone()).collect()
}

fn disabled(checks: &[Check]) -> BTreeSet<String> {
    let off = checks.iter().filter(|check| !check.enabled);
    off.map(|check| check.id.clone()).collect()
}

/// An own check that `kind` has.
fn custom_risk(kind: &str, id: &str) -> String {
    let check = format!("[own_checks.{id}]\nproblem = \"Own\"\ndetect = \"Look\"\n");
    format!("{check}[checks.{kind}]\n{id} = true\n")
}

#[test]
fn default_inventory_holds_the_checks_of_every_source_that_judge_code() {
    let run = ["cargo fmt --check", "cargo test"];
    let config = config_with(&commands(&run));
    let checks = checks_of(&config);

    let size = Rule::ALL.map(Rule::check_id);
    let command = run.map(|command| format!("cmd:{}", &hash(command)[..16]));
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
    let checks = inventory(&config_with(""), Reviewed::new(&commit, &all));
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
        let checks = inventory(&config, Reviewed::new(&scope, &files(paths)));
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
    let checks = inventory(&config_with(""), reviewed);
    assert!(ids(&checks, |source| matches!(source, Source::Gate(_))).is_empty());
    let hygiene = ids(&checks, |source| source == Source::Hygiene);
    assert_eq!(hygiene, BTreeSet::from([tasks::CONTEXT_CHECK.to_owned()]));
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
    let config = config_with(&commands(&["make", "make"]));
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
fn a_risk_is_off_when_no_kind_of_work_has_it() {
    let off =
        "[checks.testing]\nR031 = false\nR034 = false\n[checks.implementation]\nR034 = true\n";
    let checks = checks_of(&config_with(off));
    assert_eq!(disabled(&checks), BTreeSet::from(["R031".to_owned()]));
}

#[test]
fn a_risk_of_several_kinds_is_asked_once() {
    let twice = custom_risk("testing", "R900") + "[checks.implementation]\nR900 = true\n";
    let checks = checks_of(&config_with(&twice));
    assert_eq!(checks.iter().filter(|check| check.id == "R900").count(), 1);
}

#[test]
fn checks_of_every_change_are_switched_one_by_one() {
    let off = "[checks.every_change]\nH004 = false\n\"size:nesting\" = false\n";
    let checks = checks_of(&config_with(off));
    let expected = ["H004", "size:nesting"].map(str::to_owned);
    assert_eq!(disabled(&checks), BTreeSet::from(expected));
}

#[test]
fn size_texts_name_the_configured_limits() {
    let checks = checks_of(&config_with("[code_size]\nmax_parameters = 7\n"));
    let parameters = checks.iter().find(|check| check.id == "size:parameters");
    assert!(parameters.unwrap().text.contains('7'));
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
    inventory(config, reviewed.about(topic))
}

fn security_checks_of(config: &Config, paths: &[&str]) -> Vec<Check> {
    checks_about(Topic::Security, config, paths)
}

#[test]
fn a_security_review_asks_about_weaknesses_and_dependencies_only() {
    let config = config_with(&commands(&["cargo test"]));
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
    let config = config_with(&(commands(&["cargo test"]) + &own));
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
