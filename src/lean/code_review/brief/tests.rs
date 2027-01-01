use super::*;
use crate::config::CodeReviewUse;
use crate::lean::code_review::{FindingState, NewFinding, Origin, Severity, Source};
use crate::lean::code_size::{Effect, Report, Rule, Unmeasured};
use crate::lean::prompt_context::reference_text_in_prompt;
use crate::lean::store::ReviewFinding;
use std::fs;

const CONTENT: &str = "FILE_CONTENT_SENTINEL";

fn check(id: &str) -> Check {
    Check {
        id: id.into(),
        source: Source::Hygiene,
        text: format!("TEXT_OF_{id}"),
        enabled: true,
        used: CodeReviewUse::All,
    }
}

fn files() -> Vec<PartFile> {
    vec![PartFile {
        path: "src/a.rs".into(),
        first_line: 10,
        last_line: 90,
    }]
}

fn measured(places: &[Place]) -> Report {
    Report {
        places: places.to_vec(),
        unmeasured: Vec::new(),
    }
}

fn place(path: &str, line: usize) -> Place {
    Place {
        path: path.into(),
        line,
        function: Some("long_one".into()),
        rule: Rule::FunctionLines,
        value: 44,
        limit: 29,
        base: None,
        effect: Effect::Fix,
    }
}

fn candidate(problem: &str) -> Candidate {
    Candidate {
        id: "finding-1".into(),
        finding: NewFinding {
            check: "R001".into(),
            origin: Origin::Judged,
            severity: Severity::High,
            state: FindingState::Candidate,
            path: Some("src/a.rs".into()),
            line: Some(12),
            end_line: Some(13),
            function: None,
            problem: problem.into(),
            evidence: "seen".into(),
            suggestion: "fix".into(),
        },
    }
}

fn brief<'a>(files: &'a [PartFile], checks: &'a [Check]) -> Brief<'a> {
    Brief {
        dir: "/checkout",
        target: Target::Existing,
        files,
        checks,
        sizes: None,
        trifles: true,
        commands: None,
    }
}

/// Both prompts for one brief over a checkout that holds the part's file.
fn prompts_for(target: Target<'_>, checks: &[Check], sizes: Option<&Report>) -> [String; 2] {
    let checkout = tempfile::tempdir().unwrap();
    fs::create_dir(checkout.path().join("src")).unwrap();
    fs::write(checkout.path().join("src/a.rs"), CONTENT).unwrap();
    let files = files();
    let brief = Brief {
        dir: checkout.path().to_str().unwrap(),
        target,
        files: &files,
        checks,
        sizes,
        trifles: true,
        commands: None,
    };
    let candidates = [candidate("CANDIDATE_PROBLEM")];
    [
        check_prompt(&brief, false),
        confirm_prompt(&brief, &candidates, &[], &mut TurnInputs::default()),
    ]
}

#[test]
fn prompts_name_files_and_checks_without_contents_and_are_read_only() {
    let brief = brief(&[], &[]);
    let rules = [reading_rules(&brief), trying_rules(&brief)];
    let prompts = prompts_for(Target::Existing, &[check("R001")], None);
    for (prompt, rules) in prompts.iter().zip(rules) {
        assert!(prompt.contains("- src/a.rs lines 10-90"), "{prompt}");
        assert!(prompt.contains("- R001: TEXT_OF_R001"), "{prompt}");
        assert!(prompt.contains(&rules), "{prompt}");
        assert!(!prompt.contains(CONTENT), "{prompt}");
    }
}

#[test]
fn existing_code_counts_existing_violations() {
    let [check_text, confirm_text] = prompts_for(Target::Existing, &[check("R001")], None);
    for prompt in [&check_text, &confirm_text] {
        assert!(prompt.contains("existing violations count"), "{prompt}");
        assert!(!prompt.contains("adds or makes worse"), "{prompt}");
    }
    assert!(check_text.contains("no user interface"), "{check_text}");
}

#[test]
fn a_change_is_judged_against_its_base() {
    for (result, range) in [
        (Some("new1"), "`git diff old1 new1`"),
        (None, "`git diff old1` (the working tree is the change)"),
    ] {
        let target = Target::Change {
            base: "old1",
            result,
        };
        for prompt in prompts_for(target, &[check("R001")], None) {
            assert!(prompt.contains("a change on base old1"), "{prompt}");
            assert!(prompt.contains(range), "{prompt}");
            assert!(prompt.contains("adds or makes worse"), "{prompt}");
            assert!(!prompt.contains("existing violations count"), "{prompt}");
        }
    }
}

fn size_check() -> Check {
    let found = tasks::hygiene_obligations()
        .into_iter()
        .find(|(id, _)| id == "H005");
    let (id, text) = found.unwrap();
    Check { text, ..check(&id) }
}

#[test]
fn both_agents_get_the_size_places_of_the_part_over_the_h005_text() {
    let places = [
        place("src/a.rs", 20),
        place("src/a.rs", 200),
        place("src/other.rs", 20),
    ];
    let sizes = measured(&places);
    for prompt in prompts_for(Target::Existing, &[size_check()], Some(&sizes)) {
        let (text, rules) = prompt.split_once("\nH005: its text").unwrap();
        assert!(text.contains("Without a measurement, only check"));
        assert!(rules.contains("nor its rule for a change without a measurement"));
        assert!(rules.contains("`src/a.rs:long_one:function_lines` (line 20): 44 lines"));
        assert!(
            !rules.contains("line 200") && !rules.contains("src/other.rs"),
            "{rules}"
        );
        assert!(
            rules.contains("cut into pieces without a purpose"),
            "{rules}"
        );
        assert!(rules.contains("squeezed together"), "{rules}");
    }
}

#[test]
fn unmeasured_sizes_are_not_reported_as_measured() {
    let nothing = measured(&[]);
    for (sizes, expected, absent) in [
        (
            Some(&nothing),
            prompts::NO_SIZE_PLACES,
            prompts::SIZES_NOT_MEASURED,
        ),
        (None, prompts::SIZES_NOT_MEASURED, "The runtime measured"),
    ] {
        for prompt in prompts_for(Target::Existing, &[size_check()], sizes) {
            assert!(prompt.contains(expected), "{prompt}");
            assert!(!prompt.contains(absent), "{prompt}");
        }
    }
    let sizes = measured(&[place("src/a.rs", 20)]);
    for prompt in prompts_for(Target::Existing, &[check("R001")], Some(&sizes)) {
        assert!(
            !prompt.contains("H005") && !prompt.contains("long_one"),
            "{prompt}"
        );
    }
}

#[test]
fn files_of_the_part_that_could_not_be_measured_are_named() {
    let unread = |path: &str| Unmeasured {
        path: path.into(),
        reason: "a text literal never ends",
    };
    let sizes = Report {
        places: Vec::new(),
        unmeasured: vec![unread("src/a.rs"), unread("src/other.rs")],
    };
    for prompt in prompts_for(Target::Existing, &[size_check()], Some(&sizes)) {
        assert!(
            prompt.contains("Not measured, look at the size"),
            "{prompt}"
        );
        assert!(prompt.contains("- src/a.rs: a text literal never ends"));
        assert!(!prompt.contains("src/other.rs"), "{prompt}");
    }
}

#[test]
fn candidates_are_untrusted_data_to_reproduce() {
    let [_, prompt] = prompts_for(Target::Existing, &[check("R001")], None);
    let block = reference_text_in_prompt(&prompt, prompts::CANDIDATE_FINDINGS_LABEL).unwrap();
    assert!(block.contains("finding-1") && block.contains("CANDIDATE_PROBLEM"));
    assert_eq!(prompt.matches("CANDIDATE_PROBLEM").count(), 1);
    assert!(prompt.contains("Reject a candidate when the code shows that it is wrong"));
}

#[test]
fn large_candidates_must_be_read_before_confirming() {
    let files = files();
    let brief = brief(&files, &[]);
    let mut inputs = TurnInputs::default();
    let problem = "long ".repeat(3000);
    let prompt = confirm_prompt(&brief, &[candidate(&problem)], &[], &mut inputs);
    assert!(
        prompt.contains("read_turn_input with input=input-1"),
        "{prompt}"
    );
    assert!(inputs.require_reads("confirm_findings").is_err());
}

fn ran(status: CheckStatus, note: &str) -> [CommandResult; 1] {
    [CommandResult {
        command: "make test".into(),
        result: CheckResult {
            check: "cmd:test".into(),
            status,
            note: note.into(),
        },
    }]
}

/// What a reviewer, a gate and a confirm agent are told.
fn all_prompts(commands: Option<&[CommandResult]>) -> [String; 3] {
    let files = files();
    let brief = Brief {
        commands,
        ..brief(&files, &[])
    };
    [
        check_prompt(&brief, false),
        gate_check_prompt(&brief, &mut TurnInputs::default()),
        confirm_prompt(&brief, &[], &[], &mut TurnInputs::default()),
    ]
}

#[test]
fn every_agent_gets_the_results_of_the_projects_commands_and_runs_none_of_them() {
    for prompt in all_prompts(Some(&ran(CheckStatus::Passed, "log: /state/test.log"))) {
        let results = reference_text_in_prompt(&prompt, prompts::COMMAND_RESULTS_LABEL).unwrap();
        assert!(results.contains("- `make test`: passed. log: /state/test.log"));
        assert!(prompt.contains(prompts::COMMANDS_RAN), "{prompt}");
    }
    for prompt in all_prompts(Some(&[])) {
        assert!(prompt.contains(prompts::NO_COMMANDS), "{prompt}");
    }
    for prompt in all_prompts(None) {
        assert!(prompt.contains(prompts::NO_COMMAND_RESULTS), "{prompt}");
    }
}

#[test]
fn only_an_agent_with_a_checkout_of_its_own_is_told_how_to_build() {
    let [reviewer, gate, confirm] = all_prompts(None);
    assert!(!reviewer.contains("__build"), "{reviewer}");
    for prompt in [gate, confirm] {
        assert!(prompt.contains("__build"), "{prompt}");
        assert!(
            prompt.contains("Never run the whole test suite"),
            "{prompt}"
        );
    }
}

#[test]
fn a_command_without_a_result_is_not_given_as_run() {
    let unrun = ran(CheckStatus::NotReached, "the command was stopped");
    for prompt in all_prompts(Some(&unrun)) {
        assert!(prompt.contains(prompts::COMMANDS_UNRUN), "{prompt}");
        assert!(prompt.contains("- `make test`: not_reached. the command was stopped"));
        assert!(!prompt.contains(prompts::COMMANDS_RAN), "{prompt}");
        assert!(!prompt.contains(prompts::NO_COMMANDS), "{prompt}");
    }
}

fn reported(number: u32, state: FindingState) -> ReviewFinding {
    ReviewFinding {
        id: format!("id{number}"),
        number,
        part: 0,
        check: "R002".into(),
        origin: Origin::Judged,
        severity: Severity::Low,
        state,
        path: Some("src/a.rs".into()),
        line: Some(7),
        end_line: None,
        function: None,
        problem: format!("KNOWN_PROBLEM_{number}"),
        marked: false,
        outcome: None,
        outcome_note: String::new(),
        fix: None,
        unchecked: false,
        also: Vec::new(),
        revision: 1,
    }
}

#[test]
fn a_confirm_agent_compares_its_findings_with_those_of_others() {
    let files = files();
    let brief = brief(&files, &[]);
    let told = |candidates: &[Candidate], known: &[ReviewFinding]| {
        confirm_prompt(&brief, candidates, known, &mut TurnInputs::default())
    };
    let one = [candidate("ONE")];
    assert!(!told(&one, &[]).contains("same_as"), "nothing to compare");
    let two = [candidate("ONE"), candidate("TWO")];
    assert!(told(&two, &[]).contains("same_as"));

    let known = [
        reported(3, FindingState::Open),
        reported(4, FindingState::Candidate),
        reported(5, FindingState::NotChecked),
    ];
    let prompt = told(&one, &known);
    let block = reference_text_in_prompt(&prompt, prompts::KNOWN_FINDINGS_LABEL).unwrap();
    for line in [
        "- F3 [low, confirmed] src/a.rs:7: KNOWN_PROBLEM_3",
        "- F4 [low, not decided yet] src/a.rs:7: KNOWN_PROBLEM_4",
        "- F5 [low, could not be tested] src/a.rs:7: KNOWN_PROBLEM_5",
    ] {
        assert!(block.contains(line), "{line:?} missing in {block}");
    }
}

#[test]
fn check_and_gate_agents_report_one_defect_once() {
    let files = files();
    let brief = brief(&files, &[]);
    let gate = gate_check_prompt(&brief, &mut TurnInputs::default());
    for prompt in [check_prompt(&brief, false), gate] {
        assert!(prompt.contains(prompts::FINDING_RULES), "{prompt}");
    }
}

#[test]
fn both_agents_of_a_dependency_check_are_told_how_to_ask_its_registry() {
    let manifests = ["Cargo.toml", "crates/a/Cargo.toml"].map(|path| PartFile {
        path: path.into(),
        first_line: 1,
        last_line: 20,
    });
    let checks = [Check {
        source: Source::Dependency,
        ..check("D001")
    }];
    let brief = brief(&manifests, &checks);
    let looks = gate_check_prompt(&brief, &mut TurnInputs::default());
    let tests = confirm_prompt(&brief, &[], &[], &mut TurnInputs::default());
    for prompt in [looks, tests] {
        assert_eq!(
            prompt.matches("cargo update --dry-run").count(),
            1,
            "{prompt}"
        );
        assert!(!prompt.contains("npm outdated"), "{prompt}");
        assert!(prompt.contains("api.osv.dev"), "{prompt}");
        assert!(!prompt.contains(prompts::NO_COMMANDS), "{prompt}");
    }
}
