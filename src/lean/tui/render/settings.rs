//! Draws the settings panel: the tabs, the rows of the page on top, what the
//! row with the cursor is for, and the keys.

mod below;
mod list;

use super::super::input_owner::{InputKind, InputOwner};
use super::super::settings::{Hit, SettingsScreen, Tab};
use super::super::view::fit_hint;
use super::super::*;
use super::clear_of_mode_badge;
use super::direction::{Head, paint_head_line};
use super::key_row::draw_keys;
use super::review::roomy;
use super::rows::{Row, Rows, Scroll};
use crate::config;

/// From this width every tab shows its name, not only the open one.
const NAMES_FROM: u16 = 64;

/// Draws the panel over the whole frame; false while it is hidden.
pub(super) fn draw_settings(
    app: &mut App,
    frame: &mut Frame,
    theme: &Theme,
    head: Option<&Head>,
) -> bool {
    if !app.settings_visible() {
        return false;
    }
    let project = project_name(app);
    let typing = app.input_owner(InputKind::Key) == InputOwner::Config;
    let [top, middle, bottom] = Layout::vertical([
        Constraint::Length(1),
        Constraint::Min(0),
        Constraint::Length(1),
    ])
    .areas(frame.area());
    let Some(screen) = app.settings.as_mut() else {
        return false;
    };
    screen.hits.clear();
    frame.buffer_mut().set_style(middle, theme.overlay());
    draw_title(frame, top, screen, theme);
    draw_middle(frame, middle, (screen, &project), theme, typing);
    draw_footer(app, frame, bottom, theme, head);
    super::chrome::settings_attention_badge(frame, app, theme);
    app.text_selection = Default::default();
    true
}

fn project_name(app: &App) -> String {
    let project = app.projects.get(app.active_project);
    project.map_or("this project".to_owned(), |project| project.name.clone())
}

fn draw_title(frame: &mut Frame, area: Rect, screen: &SettingsScreen, theme: &Theme) {
    let bold = theme.accent().add_modifier(Modifier::BOLD);
    let mut spans = vec![Span::styled(" Settings", bold)];
    if !matches!(screen.page(), settings::Page::Tab(_)) {
        spans.push(Span::styled(" / ", theme.dim()));
        spans.push(Span::styled(
            theme.clean(&screen.page().title()),
            theme.title(),
        ));
    }
    if screen.is_saving() {
        spans.push(Span::styled(theme.chrome("   saving…"), theme.dim()));
    }
    frame.render_widget(Paragraph::new(Line::from(spans)), area);
}

/// Everything between the title and the keys.
fn draw_middle(
    frame: &mut Frame,
    area: Rect,
    (screen, project): (&mut SettingsScreen, &str),
    theme: &Theme,
    typing: bool,
) {
    let spaced = roomy(frame.area());
    let top = top_rows((screen, project), area.width, spaced, theme);
    let below = below::rows(screen, area.width, theme);
    let free = area.height.saturating_sub(top.height());
    let [head, middle, foot] = Layout::vertical([
        Constraint::Length(top.height()),
        Constraint::Min(0),
        Constraint::Length(below_height(&below, free, screen)),
    ])
    .areas(area);
    let list = list::rows(screen, area.width, spaced, theme);
    let mut start = 0;
    top.show(frame, head, &mut screen.hits, following(&mut start), false);
    let scroll = following(&mut screen.scroll);
    list.show(frame, middle, &mut screen.hits, scroll, typing);
    let mut start = 0;
    below.show(frame, foot, &mut screen.hits, following(&mut start), typing);
}

/// The tabs, and for whom the settings hold.
fn top_rows(
    (screen, project): (&SettingsScreen, &str),
    width: u16,
    spaced: bool,
    theme: &Theme,
) -> Rows<Hit> {
    let mut top = Rows::new(width);
    top.push(tabs(screen, width, theme));
    if screen.tab().differs_by_project() {
        top.push(scope(screen, project, width, theme));
    }
    if spaced {
        top.gap();
    }
    top
}

/// How much of `free` the part below the rows gets. A text that is being typed,
/// and what is wrong with it, needs the room more than the rows.
fn below_height(below: &Rows<Hit>, free: u16, screen: &SettingsScreen) -> u16 {
    let most = match screen.prompt {
        Some(_) => free.saturating_sub(1),
        None => free / 2,
    };
    below.height().min(most)
}

/// Keeps the row with the cursor in view.
fn following(top: &mut usize) -> Scroll<'_> {
    Scroll { top, follow: true }
}

fn tabs(screen: &SettingsScreen, width: u16, theme: &Theme) -> Row<Hit> {
    let mut row = Row::default();
    if let Some(before) = screen.page_before() {
        let back = theme.chrome(&format!(" ← {} ", theme.clean(&before.title())));
        row.button(back, theme.accent(), Hit::Back);
        return row;
    }
    for (at, tab) in Tab::ALL.into_iter().enumerate() {
        let open = tab == screen.tab();
        let style = if open {
            theme.tab_active()
        } else {
            theme.dim()
        };
        let label = match open || width >= NAMES_FROM {
            true => format!(" {} {} ", at + 1, tab.title()),
            false => format!(" {} ", at + 1),
        };
        row.button(label, style, Hit::Tab(tab));
    }
    row
}

/// For whom the settings below hold.
fn scope(screen: &SettingsScreen, project: &str, width: u16, theme: &Theme) -> Row<Hit> {
    let here = screen.scope() == config::Scope::Project;
    let everywhere = if width < NAMES_FROM {
        "all"
    } else {
        "all projects"
    };
    let mut row = Row::default();
    row.push(" For: ", theme.dim());
    for (chosen, label) in [
        (!here, everywhere.to_owned()),
        (here, format!("only {}", theme.clean(project))),
    ] {
        let (mark, style) = match chosen {
            true => ("(x)", theme.accent()),
            false => ("( )", theme.dim()),
        };
        row.button(format!("{mark} {label}"), style, Hit::Scope);
        row.push("  ", theme.dim());
    }
    row
}

/// A decision that waits takes the row of the keys.
fn draw_footer(app: &mut App, frame: &mut Frame, row: Rect, theme: &Theme, head: Option<&Head>) {
    if let Some(head) = head {
        return paint_head_line(frame, row, head, theme);
    }
    let held = app.is_held(InputOwner::Config);
    let row = clear_of_mode_badge(row, frame.area());
    let width = usize::from(row.width);
    let keys = app.settings.as_ref().map(SettingsScreen::keys);
    let hint = match held {
        true => app::jump_guard::move_hint(theme, width, true),
        false => fit_hint(&keys.unwrap_or_default(), width, true),
    };
    app.chrome_keys = draw_keys(frame, row, (&hint, held), &mut app.scenery, theme);
}
