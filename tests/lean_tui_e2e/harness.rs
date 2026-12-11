use crate::support::{Display, Fixture, Keyboard, cases};
use serde_json::json;
use wezterm_term::{Intensity, Underline, color::ColorAttribute};

const DRAFT: &str = "foreground 👩‍💻 e\u{301} witness";
const ORIGINAL: &str = include_str!("original-cases.txt");

mod foreground_contract {
    use super::*;

    cases! {
        enhanced => ("foreground-contract", "enhanced", || exercise(Keyboard::Enhanced));
        degraded => ("foreground-contract", "degraded", || exercise(Keyboard::Degraded));
        split_stream => ("foreground-contract", "split-stream", assert_split_stream);
        grapheme_lookup => ("foreground-contract", "grapheme-lookup", assert_grapheme_lookup);
        abandoned_frame => ("foreground-contract", "abandoned-frame", abandon_foreground);
    }

    fn assert_grapheme_lookup() {
        let mut display = Display::new(30, 6);
        display.feed("\x1b[2;4H👩‍💻 💻 e\u{301} e!".as_bytes());
        assert_eq!(display.find("💻"), Some((6, 1)));
        assert_eq!(display.find("👩"), None);
        assert_eq!(display.find("e"), Some((11, 1)));
        assert_eq!(display.find("💻 e\u{301}"), Some((6, 1)));
        assert_eq!(display.find("e!"), Some((11, 1)));
    }

    fn abandon_foreground() {
        let mut fixture = Fixture::new(|_, _| {});
        let mut tui = fixture.foreground(180, 45, Keyboard::Enhanced);
        tui.wait_text("antislop");
        let status = tui.abort_and_reap().expect("abort and reap owned frontend");
        assert!(
            status.signal().is_some(),
            "unexpected abort status: {status}"
        );
        let captured = tui.display.raw.len();
        drop(tui);
        eprintln!("abandoned frontend reaped with {status}; saved at least {captured} PTY bytes");
        fixture.stop();
    }

    fn exercise(keyboard: Keyboard) {
        let mut fixture =
            Fixture::new(|store, conversation| {
                store.append_event(conversation, None, None, "approval_requested", &json!({
                "request": "foreground-seed", "role": "worker:fixture", "provider": "codex",
                "decider": "user", "summary": "Foreground decision fixture",
                "options": [
                    {"id":"allow", "label":"Allow", "decision":"allow_once"},
                    {"id":"deny", "label":"Deny", "decision":"deny"}
                ]
            })).unwrap();
            });
        let mut tui = fixture.foreground(120, 27, keyboard);
        tui.wait_text("Foreground decision fixture");
        tui.assert_active();
        let dismiss = tui.wait_text("esc back");
        tui.click(dismiss.0, dismiss.1);
        tui.wait_for("decision relinquishes input on mouse click", |display| {
            display.find("enter confirm").is_none()
        });
        let compose = tui.wait_text("ctrl k");
        tui.click(compose.0, compose.1);
        let (hint, send): (&str, &[u8]) = match keyboard {
            Keyboard::Enhanced => ("ctrl enter send", b"\x1b[13;5u"),
            Keyboard::Degraded => ("ctrl s send", b"\x13"),
        };
        tui.wait_text(hint);
        tui.paste(DRAFT);
        let (x, y) = tui.wait_text(DRAFT);
        assert!(
            tui.display
                .cells()
                .iter()
                .any(|cell| cell.x == x as usize + "foreground ".len()
                    && cell.y == y as usize
                    && cell.text == "👩‍💻"
                    && cell.width == 2)
        );
        assert_eq!(fixture.sent_count(DRAFT), 0);
        tui.resize(44, 4);
        tui.wait_text("Terminal too small (min. 12x5 required)");
        tui.resize(100, 25);
        tui.wait_text(DRAFT);
        tui.wait_text(match keyboard {
            Keyboard::Enhanced => hint,
            Keyboard::Degraded => "enter send",
        });
        tui.key(send);
        tui.wait_for("submitted draft clears visibly", |display| {
            display.find(DRAFT).is_none()
        });
        crate::common::wait_until("pasted message missing from durable history", || {
            fixture.sent_count(DRAFT) == 1
        });
        crate::common::wait_until("the owned provider did not start", || {
            fixture.provider_started()
        });
        tui.key(b"\x03");
        tui.assert_restored();
        drop(tui);
        fixture.stop();
    }
}

fn assert_split_stream() {
    const OSC: &[u8] = b"\x1b]52;c;Zml4dHVyZQ==\x1b\\";
    let input = [
        b"\x1b[2;4H\x1b[1;3;4;38;2;17;34;51;48;5;123m".as_slice(),
        "👩‍💻e\u{301}界".as_bytes(),
        b"\x1b[0mX\x1b[?25l",
        OSC,
    ]
    .concat();
    for mut cuts in [
        vec![input.len()],
        vec![
            1,
            5,
            14,
            33,
            39,
            43,
            46,
            49,
            51,
            input.len() - 1,
            input.len(),
        ],
        (1..=input.len()).collect(),
    ] {
        cuts.sort_unstable();
        let mut display = Display::new(30, 6);
        let mut start = 0;
        for &end in &cuts {
            display.feed(&input[start..end]);
            // Publish cells between reads, including partial UTF-8/CSI/OSC.
            let _ = display.cells();
            start = end;
        }
        let cells = display.cells();
        let row: Vec<_> = cells
            .iter()
            .filter(|cell| cell.y == 1 && (3..9).contains(&cell.x))
            .map(|cell| (cell.x, cell.text.as_str(), cell.width, cell.continuation_of))
            .collect();
        assert_eq!(
            row,
            [
                (3, "👩‍💻", 2, None),
                (4, "", 0, Some(3)),
                (5, "e\u{301}", 1, None),
                (6, "界", 2, None),
                (7, "", 0, Some(6)),
                (8, "X", 1, None),
            ],
            "split points {cuts:?}"
        );
        assert_eq!(display.cursor(), (9, 1, false), "split points {cuts:?}");
        let style = &cells
            .iter()
            .find(|cell| cell.x == 3 && cell.y == 1)
            .unwrap()
            .style;
        assert_eq!(style.intensity(), Intensity::Bold);
        assert!(style.italic());
        assert_eq!(style.underline(), Underline::Single);
        assert_eq!(
            style.foreground(),
            ColorAttribute::TrueColorWithDefaultFallback((17u8, 34u8, 51u8).into())
        );
        assert_eq!(style.background(), ColorAttribute::PaletteIndex(123));
        assert_eq!(display.raw, input);
        assert!(display.raw.ends_with(OSC));
    }
}

#[path = "shell.rs"]
mod shell;

#[path = "editor.rs"]
mod editor;

#[test]
fn original_case_contract() {
    let source = include_str!("../../docs/ui-e2e-test-cases.md");
    let headings: Vec<_> = source
        .lines()
        .filter_map(|line| {
            let (id, _) = line.strip_prefix("### `")?.split_once("`: ")?;
            id.starts_with("UI-").then_some(id)
        })
        .collect();
    let frozen: Vec<_> = ORIGINAL.lines().collect();
    assert_eq!(frozen.len(), 70);
    assert_eq!(
        frozen
            .iter()
            .copied()
            .collect::<std::collections::BTreeSet<_>>()
            .len(),
        70
    );
    assert_eq!(frozen, headings);
}
