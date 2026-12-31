use super::*;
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
    assert!(printed_text.contains("WHAT SWITCHES\n\n"));
    let error = printed("nonsense").unwrap_err().to_string();
    for topic in TOPICS {
        assert!(error.contains(topic.name) && error.contains(topic.title()));
    }
}

#[test]
fn a_topic_refers_only_to_topics_that_exist() {
    let referred = TOPICS
        .iter()
        .flat_map(|topic| topic.text.split("the topic ").skip(1));
    for rest in referred {
        let name = rest.split(|end: char| !end.is_alphanumeric()).next();
        assert!(TOPICS.iter().any(|topic| Some(topic.name) == name));
    }
}
