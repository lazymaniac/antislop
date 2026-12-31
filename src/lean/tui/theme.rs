//! Visual tokens shared by every panel.
//! Cards are separated by background and accents, not heavy borders;
//! NO_COLOR keeps only modifiers, and ASCII mode keeps only ASCII glyphs.

use unicode_segmentation::UnicodeSegmentation;
use unicode_width::UnicodeWidthStr;

#[cfg(test)]
thread_local! {
    pub(super) static MATERIALIZED_ROWS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    /// Rendering variables pinned for this thread only. libtest runs tests on
    /// parallel threads, so a fixture must not change the process environment.
    pub(super) static PINNED_VARIABLES: std::cell::RefCell<Vec<(&'static str, Option<&'static str>)>> =
        const { std::cell::RefCell::new(Vec::new()) };
}

/// An environment variable that selects how the terminal is painted.
pub(super) fn rendering_variable(name: &str) -> Option<std::ffi::OsString> {
    #[cfg(test)]
    if let Some(value) = PINNED_VARIABLES.with_borrow(|pinned| {
        pinned
            .iter()
            .find(|(key, _)| *key == name)
            .map(|(_, value)| value.map(Into::into))
    }) {
        return value;
    }
    std::env::var_os(name)
}

mod tokens;
pub use tokens::{ASCII, Glyphs, Theme, Tone, UNICODE, ayu, tone};

mod ascii;
pub(super) use ascii::ascii_character;
mod palette;

mod wrapping;
pub(super) use wrapping::{Paragraphs, wrapped_rows};

/// Word wrap by display width, respecting grapheme cluster boundaries.
/// The eager API collects the same producer used by bounded previews.
pub fn wrap(text: &str, width: usize) -> Vec<String> {
    wrapped_rows([text], width, Paragraphs::Split).collect()
}

/// Like [`wrap`], but at most `max` lines; a cut text ends in `…`.
pub(super) fn fit_lines(text: &str, width: usize, max: usize) -> Vec<String> {
    if width == 0 || max == 0 {
        return Vec::new();
    }
    let mut lines = wrap(text, width);
    if lines.len() > max {
        lines.truncate(max);
        let last = lines
            .last_mut()
            .expect("a wrapped text has at least one line");
        // Force an ellipsis even when the final visible line has spare columns.
        let mut used = 0;
        let prefix: String = last
            .trim_end()
            .graphemes(true)
            .take_while(|g| {
                used += g.width();
                used < width
            })
            .collect();
        *last = format!("{prefix}…");
    }
    lines
}

mod rows;
pub(super) use rows::conversation_card;
pub use rows::{CardProps, Row, card, draw_rows, scrollbar, section, split_row, title_row};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn theme_tones_and_glyphs() {
        assert_eq!(tone("running"), Tone::Active);
        assert_eq!(tone("reviewed"), Tone::Done);
        assert_eq!(tone("failed"), Tone::Failed);
        assert_eq!(tone("paused"), Tone::Waiting);
        assert_eq!(tone("queued"), Tone::Queued);

        let t_uni = Theme::new(true, false);
        assert_eq!(t_uni.glyphs().done, "✓");
        assert_eq!(t_uni.status_glyph("completed"), "✓");

        let t_ascii = Theme::new(false, true);
        assert_eq!(t_ascii.glyphs().done, "x");
        assert_eq!(t_ascii.status_glyph("completed"), "x");
    }

    #[test]
    fn theme_grapheme_wrapping_and_fit() {
        let t = Theme::new(true, false);
        let wrapped = wrap("cat on mat", 7);
        assert_eq!(wrapped, ["cat on ", "mat"]);

        let fit_res = t.fit("verylongsampletext", 10);
        assert!(fit_res.ends_with('…'));
        assert_eq!(fit_res.width(), 10);
    }
}

#[cfg(test)]
mod role_tests {
    use super::*;

    #[test]
    fn role_icons_and_spinner_frames_are_one_column_wide() {
        for glyphs in [&UNICODE, &ASCII] {
            let icons = [
                glyphs.waiting,
                glyphs.problem,
                glyphs.orchestrator,
                glyphs.plan_reviewer,
                glyphs.auditor,
                glyphs.worker,
                glyphs.reviewer,
            ];
            for icon in icons.iter().chain(glyphs.spinner) {
                assert_eq!(icon.width(), 1, "{icon}");
            }
        }
        assert!(ASCII.spinner.iter().all(|frame| frame.is_ascii()));
    }

    #[test]
    fn spinner_wraps_and_roles_get_distinct_icons() {
        let theme = Theme::new(true, false);
        let frames = UNICODE.spinner.len() as u64;
        assert_eq!(theme.spinner(0), theme.spinner(frames));
        let keys = [
            "orchestrator",
            "plan_reviewer",
            "auditor",
            "worker:t1",
            "reviewer:t1",
        ];
        let icons: std::collections::BTreeSet<_> =
            keys.iter().map(|key| theme.role_icon(key)).collect();
        assert_eq!(icons.len(), keys.len());
    }
}
