use super::*;
use crate::config::Config;
use unicode_width::UnicodeWidthStr;

fn text(row: &Row) -> &str {
    match row {
        Row::Heading(row) | Row::Text(row) | Row::Sample(row) => row,
    }
}

#[test]
fn every_topic_has_a_title_and_fits_a_phone_and_a_wide_terminal() {
    for topic in TOPICS {
        assert!(!topic.title().is_empty(), "{}", topic.name);
        for width in [20, 36, 80] {
            let rows = topic.rows(width);
            assert!(rows.len() > 5, "{}", topic.name);
            for row in &rows {
                assert!(text(row).width() <= width, "{}: {row:?}", topic.name);
                assert!(!text(row).starts_with('#'), "{}: {row:?}", topic.name);
            }
        }
    }
}

#[test]
fn a_topic_joins_its_lines_and_keeps_lists_headings_and_samples() {
    let topic = Topic {
        name: "sample",
        text: "# Title\n\nOne\ntwo.\n\n## Part\n\n- first\n  goes on\n- second\n\n    [a]\n    b = 1\n",
    };
    let rows = topic.rows(40);
    let blank = || Row::Text(String::new());
    assert_eq!(
        rows,
        [
            Row::Text("One two.".into()),
            blank(),
            Row::Heading("Part".into()),
            blank(),
            Row::Text("- first goes on".into()),
            Row::Text("- second".into()),
            blank(),
            Row::Sample("    [a]".into()),
            Row::Sample("    b = 1".into()),
        ]
    );
}

#[test]
fn a_topic_is_printed_by_its_name_and_an_unknown_one_names_the_others() {
    let printed_text = printed("fallback").unwrap();
    assert!(printed_text.starts_with("WHEN A PROVIDER STOPS\n\n"));
    assert!(printed_text.contains("fallback = [\"planner-backup\"]"));
    let error = printed("nonsense").unwrap_err().to_string();
    for topic in TOPICS {
        assert!(error.contains(topic.name) && error.contains(topic.title()));
    }
}

/// Settings and commands that a topic names exist under that name.
#[test]
fn the_topics_name_only_settings_and_topics_that_exist() {
    let example = include_str!("../../../examples/antislop.toml");
    for setting in [
        "local_commits",
        "single_agent",
        "[verification]",
        "[code_size]",
        "max_function_lines",
        "exclude",
        "fallback",
        "review_risks",
        "code_review",
    ] {
        assert!(example.contains(setting), "{setting}");
        let bare = setting.trim_matches(['[', ']']);
        let named = TOPICS.iter().any(|topic| topic.text.contains(bare));
        assert!(named, "{setting}");
    }
    let referred = TOPICS
        .iter()
        .flat_map(|topic| topic.text.split("the topic ").skip(1));
    for rest in referred {
        let name = rest.split(|end: char| !end.is_alphanumeric()).next();
        assert!(TOPICS.iter().any(|topic| Some(topic.name) == name));
    }
}

/// The sample of the README loads, also with each sample of the topics added.
#[test]
fn the_samples_are_valid_settings() {
    let readme = include_str!("../../../README.md");
    let (_, sample) = readme.split_once("```toml\n").unwrap();
    let (sample, _) = sample.split_once("```").unwrap();
    Config::from_toml(sample).unwrap();
    let profiles = ["review", "coder", "planner-backup"]
        .map(|name| format!("[profiles.{name}]\nprovider = \"claude\"\neffort = \"high\"\n"));
    let base = format!("{sample}\n{}", profiles.concat());
    for topic in TOPICS {
        let rows = topic.rows(200).into_iter();
        let lines: Vec<_> = rows
            .filter_map(|row| match row {
                Row::Sample(line) => Some(line),
                _ => None,
            })
            .collect();
        let settings = format!("{base}\n{}\n", lines.join("\n"));
        if let Err(error) = Config::from_toml(&settings) {
            panic!("{}: {error}", topic.name);
        }
    }
}
