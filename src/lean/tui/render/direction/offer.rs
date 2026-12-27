//! The dock rows of the offer to review the whole project. Its words are the
//! dock's own and are shortened to what the terminal can show.

use super::super::review::count;
use super::*;

const ACCEPT: [&str; 3] = ["Show the scope and checks first", "Show scope", "Scope"];
const DECLINE: [&str; 2] = ["No, do not offer this again", "No"];

/// `None` while a surface covers the dock: the offer waits for no one, so no
/// other surface mentions it.
pub(super) fn head(app: &App, offer: &view::ReviewOffer, position: usize) -> Option<Head> {
    let settings = app.config_editor.as_ref().is_some_and(|e| e.visible);
    if claimed(app) || settings || app.plan_history.is_some() {
        return None;
    }
    let raised = app.raised_offer_option();
    Some(Head {
        position,
        waiting: 0,
        raised,
        option: Vec::new(),
        delivery_uncertain: false,
        diagnostic: None,
        rows: rows(app, offer, raised),
        question_body: false,
        keys: app.head_keys(false),
        confirm_key: ENTER_CONFIRM,
        failure: app.submission(&QueueId::Offer).error().map(str::to_owned),
        offer: true,
    })
}

fn rows(app: &App, offer: &view::ReviewOffer, raised: usize) -> Vec<Row> {
    let viewport = app.terminal_area;
    let room = dock_row_width(viewport).saturating_sub(2).max(1);
    let detail_rows = usize::from(extension_cap(viewport).saturating_sub(2)).max(1);
    let question = Row {
        label: vec![Text::chrome(question(offer, room, detail_rows))],
        action: None,
        mark: Mark::Detail,
    };
    let options = [&ACCEPT[..], &DECLINE[..]].into_iter().enumerate();
    let options = options.map(|(index, labels)| {
        let number = option_number(index, viewport).map_or(0, |number| number.len());
        let label = fitting(labels, room.saturating_sub(number));
        option_row(index, vec![Text::chrome(label)], raised, viewport)
    });
    // The dock's prompt for a proposed plan yields to decisions only. A focused
    // offer takes its key.
    let keyed = !app.offer_holds_keys();
    let plan = app.view.plan_proposed().then(|| plan_prompt(keyed));
    std::iter::once(question)
        .chain(options)
        .chain(plan)
        .collect()
}

/// The longest of `labels` that fits `room`, else the last and shortest one.
fn fitting(labels: &[&'static str], room: usize) -> &'static str {
    let fits = labels.iter().find(|label| label.len() <= room);
    fits.unwrap_or(&labels[labels.len() - 1])
}

/// The longest wording that wraps into `rows` rows of `width` columns.
fn question(offer: &view::ReviewOffer, width: usize, rows: usize) -> String {
    let files = count(offer.files, "file");
    let lines = count(offer.lines, "line");
    let size = format!("Review the whole project? {files}, {lines}.");
    let head = format!("{size} A full run");
    let tail = "can take long. Nothing starts before you confirm the scope.";
    let full = if head.len().max(tail.len()) <= width {
        format!("{head}\n{tail}")
    } else {
        format!("{head} {tail}")
    };
    [full, size, "Review the project?".to_owned()]
        .iter()
        .map(|text| wrapped(text, width))
        .find(|wrapped| wrapped.len() <= rows)
        .map_or_else(|| "Review?".to_owned(), |wrapped| wrapped.join("\n"))
}

fn wrapped(text: &str, width: usize) -> Vec<String> {
    let rows = theme::wrapped_rows([text], width, theme::Paragraphs::Lines);
    rows.map(|row| row.trim_end().to_owned()).collect()
}
