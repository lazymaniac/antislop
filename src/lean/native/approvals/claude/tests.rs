use super::super::tests::fixture;
use super::super::{Approval, Decision, Key, Kind, detect};
use crate::config::ProviderKind;

const REPOSITORY: &str =
    include_str!("../../../../../tests/fixtures/approvals/claude/trust_repository_live.txt");
const REPOSITORY_WRAPPED: &str = include_str!(
    "../../../../../tests/fixtures/approvals/claude/trust_repository_wrapped_live.txt"
);
const REPOSITORY_SUBFOLDER: &str = include_str!(
    "../../../../../tests/fixtures/approvals/claude/trust_repository_subfolder_live.txt"
);
const FOLDER: &str = include_str!("../../../../../tests/fixtures/approvals/claude/trust_live.txt");
const WORKSPACE: &str = include_str!("../../../../../tests/fixtures/approvals/claude/trust.txt");

const MAIN: &str = "/private/tmp/claude358/main";
const PATH_ROWS: &str = "/private/tmp/claude358/main\n Opened from /private/tmp/claude358/lane";

fn claude(screen: &str) -> Option<Approval> {
    detect(ProviderKind::Claude, screen)
}

/// The dialog as captured and as `terminal::tail` shows it, without blank rows.
fn assert_names(shown: &str, main: &str, opened: &str) {
    let compact: Vec<&str> = shown.lines().filter(|line| !line.is_empty()).collect();
    for shown in [shown.to_owned(), compact.join("\n")] {
        let approval = claude(&shown).expect("dialog");
        assert_eq!(approval.kind, Kind::Trust);
        assert_eq!(
            approval.summary,
            format!("{main}\nOpened from {opened}"),
            "{shown}"
        );
        assert_eq!(approval.trust_folder.as_deref(), Some(main), "{shown}");
    }
}

#[test]
fn claude_2_1_358_repository_trust_names_both_folders() {
    assert_names(fixture(REPOSITORY), MAIN, "/private/tmp/claude358/lane");
    let opened = format!("/private/tmp/claude358/{}/lane", "m".repeat(130));
    assert_names(fixture(REPOSITORY_WRAPPED), MAIN, &opened);
}

/// Layouts that 2.1.358 shows for other path lengths.
#[test]
fn claude_2_1_358_repository_trust_keeps_the_two_paths_apart() {
    let barred = |rows: &[&str]| {
        let rows: Vec<String> = rows.iter().map(|row| format!("│ {row}")).collect();
        fixture(REPOSITORY).replace(PATH_ROWS, &rows.join("\n "))
    };
    let lane = "/private/tmp/claude358/lane";
    let after = format!("Opened from {lane}");
    // 116 columns of path fill a row behind its bar.
    let full = format!("/private/tmp/claude358/{}", "r".repeat(93));
    let unbarred = fixture(REPOSITORY).replace(PATH_ROWS, &format!("{full}\n {after}"));
    assert_names(&unbarred, &full, lane);
    assert_names(&barred(&[&full, &after]), &full, lane);
    let rest = "s".repeat(40);
    let long = format!("{full}{rest}");
    assert_names(&barred(&[&full, &rest, &after]), &long, lane);
    let opened = format!("/private/tmp/claude358/{}/lane", "n".repeat(82));
    assert_names(&barred(&[MAIN, "Opened from", &opened]), MAIN, &opened);
}

/// Checks both choices and their keys, and returns the dialog's fingerprint.
fn assert_choices(shown: &str, no: &[Key], yes: &[Key]) -> String {
    let approval = claude(shown).expect("dialog");
    let [refuse, trust] = approval.choices.as_slice() else {
        panic!("{approval:?}");
    };
    assert_eq!(refuse.label, "No, exit");
    assert_eq!(refuse.decision, Decision::Deny);
    assert_eq!(trust.label, "Yes, I trust this repository");
    assert_eq!(trust.decision, Decision::Allow);
    assert_eq!((refuse.keys.as_slice(), trust.keys.as_slice()), (no, yes));
    approval.fingerprint
}

#[test]
fn claude_2_1_358_repository_trust_moves_from_the_choice_the_screen_marks() {
    let on_no = fixture(REPOSITORY);
    let on_yes = on_no
        .replace(" ❯ No, exit", "   No, exit")
        .replace("   Yes, I trust", " ❯ Yes, I trust");
    assert_eq!(
        assert_choices(on_no, &[Key::Enter], &[Key::Down, Key::Enter]),
        assert_choices(&on_yes, &[Key::Up, Key::Enter], &[Key::Enter])
    );
}

#[test]
fn claude_2_1_358_repository_trust_from_a_subfolder_names_the_main_folder_alone() {
    let shown = fixture(REPOSITORY_SUBFOLDER);
    // A main folder of this length is broken over two barred rows.
    let long = format!("/private/tmp/claude358/{}", "r".repeat(130));
    let (first, rest) = long.split_at(116);
    let wrapped = shown.replace(MAIN, &format!("│ {first}\n │ {rest}"));
    for (shown, main) in [(shown, MAIN), (&wrapped, &long)] {
        let compact: Vec<&str> = shown.lines().filter(|line| !line.is_empty()).collect();
        for shown in [shown.to_owned(), compact.join("\n")] {
            let approval = claude(&shown).expect("dialog");
            assert_eq!(approval.kind, Kind::Trust);
            assert_eq!(approval.summary, main, "{shown}");
            assert_eq!(approval.trust_folder, None);
        }
    }
    assert_choices(shown, &[Key::Enter], &[Key::Down, Key::Enter]);
}

#[test]
fn claude_newest_trust_title_counts_for_each_pair_of_titles() {
    let dialogs = [
        (fixture(FOLDER), "/private/tmp/claude353/trustproj"),
        (fixture(WORKSPACE), "/private/tmp/claude-501/"),
        (
            fixture(REPOSITORY),
            "/private/tmp/claude358/main\nOpened from",
        ),
    ];
    for (older, (previous, _)) in dialogs.iter().enumerate() {
        for (newer, (current, path)) in dialogs.iter().enumerate() {
            if older == newer {
                continue;
            }
            let both = format!("{previous}\n{}\n{current}", "status\n".repeat(12));
            let approval = claude(&both).expect("current dialog");
            assert!(approval.summary.starts_with(path), "{}", approval.summary);
            assert_eq!(approval.trust_folder.is_some(), newer == 2, "{both}");
        }
    }
}
