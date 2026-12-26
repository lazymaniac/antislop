//! Keyboard-owned interview card with an independent, grapheme-safe draft.
use super::{InputBuffer, Theme, sanitize_paste};
use crate::lean::interview::Question;

const EMPTY_ANSWER: &str = "Enter your answer first.";

#[derive(Debug, Clone, PartialEq, Default)]
struct ScopeCache {
    key: Option<ScopeCacheKey>,
    row_count: Option<usize>,
    window: Option<ScopeWindow>,
    checkpoints: Vec<render::ScopeCheckpoint>,
    #[cfg(test)]
    scans: usize,
    #[cfg(test)]
    processed_graphemes: usize,
}

#[derive(Debug, Clone, PartialEq)]
struct ScopeCacheKey {
    revision: u64,
    width: usize,
    ascii: bool,
}

#[derive(Debug, Clone, PartialEq)]
struct ScopeWindow {
    start: usize,
    count: usize,
    rows: Vec<String>,
}

impl ScopeCache {
    fn clear_layout(&mut self) {
        self.key = None;
        self.row_count = None;
        self.window = None;
        self.checkpoints.clear();
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Form {
    pub event: u64,
    pub question: Question,
    scope_summary: Option<String>,
    scope_revision: u64,
    scope_source_revision: Option<u64>,
    scope_cache: std::cell::RefCell<ScopeCache>,
    pub selected: usize,
    pub input: InputBuffer,
    pub visible: bool,
    pub(in crate::lean::tui) summoned: bool,
    pub sending: bool,
    pub sent: bool,
    pub(in crate::lean::tui) resolved: bool,
    pub error: Option<String>,
    pub(in crate::lean::tui) history_wait: Option<u64>,
    pub(in crate::lean::tui) choice_areas: Vec<(ratatui::layout::Rect, usize)>,
    /// How far this body is scrolled down. `Form` moves it itself, and the
    /// decision queue pages it through [`Form::scroll_question_rows`] while its
    /// head holds the page keys, which is why the value is readable across the
    /// frontend rather than private to this module.
    pub(in crate::lean::tui) scroll: usize,
    scroll_step: usize,
    manual_scroll: bool,
}

impl Form {
    pub fn new(event: u64, question: Question) -> Self {
        Self {
            event,
            question,
            scope_summary: None,
            scope_revision: 0,
            scope_source_revision: None,
            scope_cache: Default::default(),
            selected: 0,
            input: InputBuffer::new(),
            visible: true,
            summoned: false,
            sending: false,
            sent: false,
            resolved: false,
            error: None,
            history_wait: None,
            choice_areas: Vec::new(),
            scroll: 0,
            scroll_step: 1,
            manual_scroll: false,
        }
    }

    pub(in crate::lean::tui) fn answer_message(&self, answer: &str) -> String {
        format!(
            "Interview answer ({})\nQuestion: {}\nAnswer: {}",
            self.question.id, self.question.question, answer
        )
    }

    pub fn paste(&mut self, text: &str) {
        if !self.sending {
            self.selected = self.question.options.len();
            self.manual_scroll = false;
            self.input.insert_str(&sanitize_paste(text));
        }
    }

    pub(in crate::lean::tui) fn wait_for_history(&mut self, generation: u64) {
        self.history_wait = Some(generation);
        self.error.take_if(|error| error == EMPTY_ANSWER);
    }

    pub fn set_scope_summary(&mut self, summary: Option<&str>) {
        if self.scope_summary.as_deref() != summary {
            self.scope_summary = summary.map(str::to_owned);
            self.scope_revision = self.scope_revision.wrapping_add(1);
            self.scope_cache.get_mut().clear_layout();
            self.scroll = 0;
            self.manual_scroll = summary.is_some();
        }
    }

    pub(in crate::lean::tui) fn summon(&mut self) {
        self.visible = true;
        self.summoned = true;
    }

    pub(super) fn sync_scope_summary(&mut self, summary: Option<&str>, source_revision: u64) {
        if self.scope_source_revision != Some(source_revision) {
            self.set_scope_summary(summary);
            self.scope_source_revision = Some(source_revision);
        }
    }
}

mod keyboard;
mod render;

#[cfg(test)]
mod tests {
    use super::*;
    use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
    use ratatui::{Terminal, backend::TestBackend};

    fn form() -> Form {
        Form::new(7, serde_json::from_value(serde_json::json!({"id":"scope","context":"This determines delivery time.","question":"Which scope?","options":[{"label":"Small","description":"Earlier delivery"},{"label":"Full","description":"More complete"}]})).unwrap())
    }

    /// The queue head owns PgUp and PgDn while it waits, and a question is the
    /// only head with more rows than its head line: those keys page this
    /// body, by the same step the form's own PgUp and PgDn use, and never the
    /// transcript behind it.
    #[test]
    fn the_queue_head_pages_the_question_it_offers() {
        let mut form = form();
        let step = form.scroll_step;
        assert!(step > 0, "a body with no step cannot be paged");
        form.scroll_question_rows(true);
        assert_eq!(form.scroll, step, "PgDn did not page by the form's step");
        assert!(form.manual_scroll, "a paged body still follows the tail");
        form.scroll_question_rows(false);
        assert_eq!(form.scroll, 0, "PgUp did not come back up the body");
        // Paging never touches what the user was writing.
        assert!(form.input.text.is_empty());
    }

    #[test]
    fn choices_and_custom_answers_require_explicit_submission() {
        let mut form = form();
        assert!(
            form.key(KeyEvent::new(KeyCode::Down, KeyModifiers::NONE))
                .is_none()
        );
        assert!(
            form.key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE))
                .unwrap()
                .ends_with("Answer: Full")
        );
        form.key(KeyEvent::new(KeyCode::Tab, KeyModifiers::NONE));
        assert!(
            form.key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE))
                .is_none()
        );
        form.paste("3 👩‍💻e\u{301}");
        form.key(KeyEvent::new(KeyCode::Backspace, KeyModifiers::NONE));
        assert_eq!(form.input.text, "3 👩‍💻");
        form.key(KeyEvent::new(KeyCode::Backspace, KeyModifiers::NONE));
        assert_eq!(form.input.text, "3 ");
        form.paste("custom answer");
        assert!(
            form.key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE))
                .unwrap()
                .ends_with("Answer: 3 custom answer")
        );
        form.sending = true;
        form.paste("must not edit pending answer");
        assert_eq!(form.input.text, "3 custom answer");
    }

    #[test]
    fn question_context_choices_and_custom_field_render_in_a_bounded_viewport() {
        let mut form = form();
        for (width, height) in [(94, 25), (40, 12), (12, 5)] {
            let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
            terminal
                .draw(|frame| form.draw(frame, frame.area(), &Theme::new(false, true)))
                .unwrap();
            assert_eq!(
                terminal.backend().buffer().content.len(),
                usize::from(width * height)
            );
            if width == 94 {
                let text = terminal
                    .backend()
                    .buffer()
                    .content
                    .iter()
                    .map(|cell| cell.symbol())
                    .collect::<String>();
                for required in [
                    "This determines delivery time.",
                    "Which scope?",
                    "Small",
                    "Full",
                    "Other / own answer:",
                ] {
                    assert!(text.contains(required), "missing {required}");
                }
            }
            form.selected = form.question.options.len();
            form.paste("A long custom answer 👩‍💻".repeat(8).as_str());
            terminal
                .draw(|frame| form.draw(frame, frame.area(), &Theme::new(false, true)))
                .unwrap();
        }
    }

    #[test]
    fn unchanged_scope_summary_keeps_its_allocation() {
        let mut form = form();
        let summary = "A potentially long scope summary".repeat(100);
        form.set_scope_summary(Some(&summary));
        let allocation = form.scope_summary.as_ref().unwrap().as_ptr();
        let capacity = form.scope_summary.as_ref().unwrap().capacity();

        form.set_scope_summary(Some(&summary));

        let stored = form.scope_summary.as_ref().unwrap();
        assert_eq!(stored.as_ptr(), allocation);
        assert_eq!(stored.capacity(), capacity);
    }

    #[test]
    fn scope_sync_checks_content_only_when_the_source_revision_changes() {
        let mut form = form();
        form.sync_scope_summary(Some("scope at event 10"), 10);
        let revision = form.scope_revision;

        // The event revision is stable across redraws, so no summary comparison or
        // cache invalidation is needed on those frames.
        form.sync_scope_summary(Some("scope at event 11"), 10);
        assert_eq!(form.scope_summary.as_deref(), Some("scope at event 10"));
        assert_eq!(form.scope_revision, revision);

        form.sync_scope_summary(Some("scope at event 11"), 11);
        assert_eq!(form.scope_summary.as_deref(), Some("scope at event 11"));
        assert_eq!(form.scope_revision, revision.wrapping_add(1));
    }

    #[test]
    fn full_scope_and_decision_choices_are_reachable_on_minimum_terminal() {
        let question = serde_json::from_value(serde_json::json!({
            "id":"scope-confirmation",
            "context":"Planning must use the approved scope.",
            "question":"Confirm this scope?",
            "options":[
                {"label":"Confirm scope","description":"Proceed with planning."},
                {"label":"Request changes","description":"Keep the interview open."}
            ]
        }))
        .unwrap();
        let mut form = Form::new(7, question);
        let scope = (0..18)
            .map(|index| format!("PART{index:02}"))
            .collect::<Vec<_>>()
            .join(" ");
        form.set_scope_summary(Some(&scope));
        let mut terminal = Terminal::new(TestBackend::new(12, 5)).unwrap();
        let mut visited = String::new();
        terminal
            .draw(|frame| form.draw(frame, frame.area(), &Theme::new(false, true)))
            .unwrap();
        while form.scroll > 0 {
            form.key(KeyEvent::new(KeyCode::PageUp, KeyModifiers::NONE));
            terminal
                .draw(|frame| form.draw(frame, frame.area(), &Theme::new(false, true)))
                .unwrap();
        }
        let mut previous_scroll = usize::MAX;
        for _ in 0..100 {
            terminal
                .draw(|frame| form.draw(frame, frame.area(), &Theme::new(false, true)))
                .unwrap();
            visited.push_str(
                &terminal
                    .backend()
                    .buffer()
                    .content
                    .iter()
                    .map(|cell| cell.symbol())
                    .collect::<String>(),
            );
            if form.scroll == previous_scroll {
                break;
            }
            previous_scroll = form.scroll;
            form.key(KeyEvent::new(KeyCode::PageDown, KeyModifiers::NONE));
        }
        for part in (0..18).map(|index| format!("PART{index:02}")) {
            assert!(
                visited.contains(&part),
                "scope text was not reachable: {part}"
            );
        }
        for (selected, label, second_word) in [(0, "Confirm", "scope"), (1, "Request", "changes")] {
            form.selected = selected;
            form.manual_scroll = false;
            terminal
                .draw(|frame| form.draw(frame, frame.area(), &Theme::new(false, true)))
                .unwrap();
            let text = terminal
                .backend()
                .buffer()
                .content
                .iter()
                .map(|cell| cell.symbol())
                .collect::<String>();
            assert!(
                text.contains(label) && text.contains(second_word),
                "choice is not visible: {label} {second_word}; rendered={text:?}; scroll={}",
                form.scroll
            );
            let answer = form
                .key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE))
                .unwrap();
            assert!(answer.ends_with(&format!(
                "Answer: {}",
                if selected == 0 {
                    "Confirm scope"
                } else {
                    "Request changes"
                }
            )));
        }
    }
}
