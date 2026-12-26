use super::*;
use crate::config::shipped_review_risks;
use std::collections::BTreeSet;

fn config_with(extra: &str) -> Config {
    let example = include_str!("../../../../examples/antislop.toml");
    Config::from_toml(&format!("{example}\n{extra}")).unwrap()
}

fn checks_of(config: &Config) -> Vec<Check> {
    inventory(config).unwrap()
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
fn default_inventory_holds_every_check_of_every_source() {
    let commands = ["cargo fmt --check", "cargo test"];
    let config = config_with(&format!("[verification]\ncommands = {commands:?}\n"));
    let checks = checks_of(&config);

    let size = Rule::ALL.map(|rule| format!("size:{}", rule.name()));
    let command = commands.map(|command| format!("cmd:{}", &hash(command)[..16]));
    let risk: BTreeSet<String> = WorkKind::ALL.into_iter().flat_map(shipped_ids).collect();
    let hygiene = tasks::HYGIENE_OBLIGATION_IDS.map(str::to_owned);
    let gates = tasks::PREDEFINED_AGENT_POOL
        .iter()
        .filter(|agent| tasks::GATE_KINDS.contains(&agent.kind))
        .map(|agent| format!("gate:{}", agent.id))
        .collect::<BTreeSet<_>>();

    assert_eq!(ids(&checks, |s| s == Source::Size), BTreeSet::from(size));
    assert_eq!(
        ids(&checks, |s| s == Source::Command),
        BTreeSet::from(command)
    );
    assert_eq!(ids(&checks, |s| matches!(s, Source::Risk(_))), risk);
    assert_eq!(
        ids(&checks, |s| s == Source::Hygiene),
        BTreeSet::from(hygiene)
    );
    assert_eq!(ids(&checks, |s| matches!(s, Source::Gate(_))), gates);
    assert_eq!((risk.len(), gates.len()), (93, 3));
    assert_eq!(checks.len(), 5 + 2 + 93 + 9 + 3, "no id repeats");
    let unique: BTreeSet<&str> = checks.iter().map(|check| check.id.as_str()).collect();
    assert_eq!(unique.len(), checks.len());
    assert!(checks.iter().all(|check| !check.text.trim().is_empty()));
    assert!(disabled(&checks).is_empty());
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
    let checks = checks_of(&config_with("[review_risks]\nanalysis = []\n"));
    assert_eq!(disabled(&checks), shipped_ids(WorkKind::Analysis));
}

#[test]
fn replaced_list_disables_only_the_missing_shipped_risks() {
    let kept = shipped_ids(WorkKind::Analysis).pop_first().unwrap();
    let extra = custom_risk("analysis", &kept) + &custom_risk("analysis", "R900");
    let checks = checks_of(&config_with(&extra));

    let mut missing = shipped_ids(WorkKind::Analysis);
    missing.remove(&kept);
    assert_eq!(disabled(&checks), missing);
    let replaced = checks.iter().find(|check| check.id == kept).unwrap();
    assert_eq!(replaced.text, "Own How to check: Look");
}

#[test]
fn switched_off_code_size_disables_the_size_checks() {
    let checks = checks_of(&config_with("[code_size]\nenabled = false\n"));
    assert_eq!(disabled(&checks), ids(&checks, |s| s == Source::Size));
    assert_eq!(disabled(&checks).len(), 5);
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
    let error = inventory(&config).unwrap_err();
    assert_eq!(error.to_string(), expected.to_string());
}

#[test]
fn checks_survive_storage() {
    let checks = checks_of(&config_with(""));
    let stored = serde_json::to_string(&checks).unwrap();
    let read: Vec<Check> = serde_json::from_str(&stored).unwrap();
    assert_eq!(read, checks);
}
