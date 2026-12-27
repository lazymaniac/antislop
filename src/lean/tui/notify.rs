//! A word to the user through the terminal, wherever its window is.

use super::sanitize::sanitize_line;
use std::io::Write;

/// The notification of the terminal, and a bell for one that has none.
fn sequence(text: &str) -> String {
    format!("\x1b]9;{}\x07\x07", sanitize_line(text))
}

pub(super) fn notify(terminal: &mut impl Write, text: &str) -> std::io::Result<()> {
    terminal.write_all(sequence(text).as_bytes())?;
    terminal.flush()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_notification_is_one_control_string_whatever_the_text_holds() {
        let mut terminal = Vec::new();
        notify(
            &mut terminal,
            "antislop: demo\x07 \x1b]52;c;eA==\x07has\na question",
        )
        .unwrap();
        let written = String::from_utf8(terminal).unwrap();
        let text = written.strip_prefix("\x1b]9;").unwrap();
        let text = text.strip_suffix("\x07\x07").unwrap();
        assert!(text.starts_with("antislop: demo"), "{text:?}");
        assert!(text.ends_with("a question"), "{text:?}");
        assert!(!text.contains(char::is_control), "{text:?}");
    }
}
