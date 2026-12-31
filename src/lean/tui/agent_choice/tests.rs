use super::rows::ROWS;
use super::*;
use crate::config::Scope;
use crate::lean::tasks::OptionalAgent::*;
use crate::lean::tui::tests::{key_press, terminal_text};
use crate::lean::tui::theme::Theme;
use ratatui::{Terminal, backend::TestBackend};
use serde_json::json;

fn goal(agents: AgentSet, phase: &str) -> AgentChoice {
    let mut view = View::default();
    view.chosen_agents = Some(agents);
    view.workflow_phase = Some(phase.into());
    AgentChoice::of_goal(Purpose::Goal, &view)
}

fn press(choice: &mut AgentChoice, keys: &str) {
    for key in keys.chars() {
        let code = KeyCode::Char(key);
        assert_eq!(choice.key(key_press(code)), Outcome::Stay, "{key:?}");
    }
}

fn drawn(choice: &mut AgentChoice, (width, height): (u16, u16)) -> String {
    let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
    let theme = Theme::new(true, false);
    terminal.draw(|frame| choice.draw(frame, &theme)).unwrap();
    terminal_text(&terminal)
}

#[test]
fn space_goes_through_both_forms_of_the_quality_check() {
    let mut choice = goal(AgentSet::NONE, "interview");
    press(&mut choice, "jjjj");
    for (agents, mark) in [
        (AgentSet::NONE.with(StaticChecks), "[~] Code quality"),
        (AgentSet::NONE.with(CodeQuality), "[x] Code quality"),
        (AgentSet::NONE, "[ ] Code quality"),
    ] {
        press(&mut choice, " ");
        assert_eq!(choice.agents, agents);
        assert!(drawn(&mut choice, (90, 30)).contains(mark), "{mark}");
    }
}

#[test]
fn a_and_0_choose_everybody_and_nobody() {
    let mut choice = goal(AgentSet::NONE, "interview");
    press(&mut choice, "a");
    assert_eq!(choice.agents, AgentSet::all());
    assert!(choice.agents.has(&CodeQuality), "the full form");
    press(&mut choice, "0");
    assert_eq!(choice.agents, AgentSet::NONE);
}

#[test]
fn once_planning_has_started_its_agents_stay_as_they_are() {
    let started = AgentSet::NONE.with(Architecture).with(Testing);
    let mut choice = goal(started.clone(), "planning");
    assert_eq!(
        ROWS[choice.cursor],
        Row::Optional(Options),
        "the first open row"
    );
    press(&mut choice, "kkk");
    press(&mut choice, " ");
    assert_eq!(choice.agents, started);
    press(&mut choice, "0");
    assert_eq!(choice.agents, AgentSet::NONE.with(Architecture));
    press(&mut choice, "a");
    assert_eq!(choice.agents, AgentSet::all().without(&UiDesign));
    let text = drawn(&mut choice, (90, 30));
    assert_eq!(text.matches("planning has started").count(), 3, "{text}");
}

#[test]
fn a_scope_starts_from_the_suggestions_and_their_reasons() {
    let long = "Retries can now run twice, so the order of the writes matters a lot";
    let suggested = json!([
        {"agent": "static_checks", "reason": "Small\u{1b}[31m fix"},
        {"agent": "testing", "reason": long},
    ]);
    let mut view = View::default();
    view.suggested_agents = serde_json::from_value(suggested).unwrap();
    let mut choice = AgentChoice::of_goal(Purpose::Scope("Confirm scope".into()), &view);
    let suggested = AgentSet::NONE.with(StaticChecks).with(Testing);
    assert_eq!(choice.agents, suggested);
    let text = drawn(&mut choice, (90, 30));
    assert!(text.contains("static checks only · Small fix"), "{text}");
    assert!(text.contains("Enter start"), "{text}");
    assert!(!text.contains(long), "{text}");
    // The focused row says in full what its line cuts off.
    press(&mut choice, "jjjjj");
    let text = drawn(&mut choice, (90, 30));
    assert!(
        text.contains("Suggested: Retries can now run twice"),
        "{text}"
    );
    assert!(text.contains("of the writes matters"), "{text}");
}

#[test]
fn a_click_toggles_the_row_under_it_and_nothing_else() {
    let mut choice = goal(AgentSet::NONE, "interview");
    drawn(&mut choice, (90, 30));
    let (row, area) = choice.hits[8];
    assert_eq!(ROWS[row], Row::Optional(Testing));
    choice.click(Position::new(area.x, area.y));
    assert_eq!(choice.agents, AgentSet::NONE.with(Testing));
    for outside in [(area.x - 2, area.y), (area.x, area.y + 5), (0, 0)] {
        choice.click(outside.into());
        assert_eq!(choice.agents, AgentSet::NONE.with(Testing));
    }
}

#[test]
fn the_focused_row_stays_visible_on_every_terminal() {
    for size in [(90, 30), (80, 24), (30, 12), (12, 5), (12, 4)] {
        let mut choice = goal(AgentSet::NONE, "interview");
        choice.key(key_press(KeyCode::Home));
        for (row, agent) in ROWS.iter().enumerate() {
            let start: String = agent.title().chars().take(3).collect();
            let mark = if agent.optional().is_some() { ' ' } else { 'x' };
            let text = drawn(&mut choice, size);
            let shown = format!("[{mark}] {start}");
            assert!(text.contains(&shown), "{size:?} {text}");
            assert!(choice.hits.iter().any(|(hit, _)| *hit == row), "{size:?}");
            press(&mut choice, "j");
        }
        assert_eq!(choice.cursor, ROWS.len() - 1);
    }
    for size in [(1, 1), (4, 2), (12, 3)] {
        drawn(&mut goal(AgentSet::all(), "interview"), size);
    }
}

#[test]
fn a_held_enter_does_not_confirm() {
    let mut choice = goal(AgentSet::NONE, "interview");
    let enter = key_press(KeyCode::Enter);
    let held = KeyEvent {
        kind: KeyEventKind::Repeat,
        ..enter
    };
    assert_eq!(choice.key(held), Outcome::Stay);
    assert_eq!(choice.key(enter), Outcome::Confirm);
    assert_eq!(choice.key(key_press(KeyCode::Esc)), Outcome::Close);
}

/// A choice for which the daemon returned these profiles and `agent`.
fn with_profiles(names: &[&str], routes: &[Change]) -> AgentChoice {
    let mut settings = Settings::with_profiles(names);
    settings.apply(Scope::Shared, routes).unwrap();
    let mut choice = goal(AgentSet::NONE, "interview");
    choice.show_profiles(Ok(settings));
    choice
}

#[test]
fn p_gives_an_agent_the_next_profile_and_enter_saves_only_that() {
    let mut choice = with_profiles(&["coder", "strict"], &[]);
    let text = drawn(&mut choice, (90, 30));
    assert_eq!(text.matches("agent ").count(), ROWS.len(), "{text}");
    assert!(!text.contains("Enter saves"), "{text}");
    choice.key(key_press(KeyCode::Home));
    press(&mut choice, "jp");
    let text = drawn(&mut choice, (90, 30));
    assert!(
        text.contains("[x] Workers                    → coder"),
        "{text}"
    );
    assert!(text.contains("Enter saves the profiles"), "{text}");
    let worker = Change::set(&["routing", "implementation", "executor"], "coder");
    assert_eq!(choice.save_profiles(), [worker]);
}

#[test]
fn going_through_all_profiles_changes_nothing() {
    let named = Change::set(&["routing", "testing", "executor"], "agent");
    for routes in [vec![], vec![named]] {
        let mut choice = with_profiles(&["coder", "strict"], &routes);
        choice.key(key_press(KeyCode::End));
        press(&mut choice, "kkppp");
        assert_eq!(ROWS[choice.cursor], Row::Optional(Testing));
        assert_eq!(choice.save_profiles(), []);
    }
}

#[test]
fn the_audit_shares_the_profile_of_the_plan_reviewer() {
    let mut choice = with_profiles(&["strict"], &[]);
    choice.key(key_press(KeyCode::End));
    press(&mut choice, "p");
    let text = drawn(&mut choice, (90, 30));
    assert_eq!(text.matches("→ strict").count(), 2, "{text}");
    let reviewer = Change::set(&["routing", "orchestration", "reviewer"], "strict");
    assert_eq!(choice.save_profiles(), [reviewer]);
}

#[test]
fn an_agent_of_the_users_own_comes_last_with_its_own_profile() {
    let mut choice = goal(AgentSet::NONE, "interview");
    let mut settings = Settings::with_profiles(&["strict"]);
    let task = Change::set(&["agents", "Menus", "task"], "Reads every menu.");
    settings.apply(Scope::Shared, &[task]).unwrap();
    choice.show_profiles(Ok(settings));
    choice.key(key_press(KeyCode::End));
    press(&mut choice, " p");
    let menus = AgentSet::NONE.with(Own("Menus".into()));
    assert_eq!(choice.agents, menus);
    let text = drawn(&mut choice, (90, 30));
    assert!(text.contains("[x] Menus"), "{text}");
    assert!(text.contains("Reads every menu."), "{text}");
    let profile = Change::set(&["routing", "Menus", "executor"], "strict");
    assert_eq!(choice.save_profiles(), [profile]);
}

#[test]
fn an_agent_that_always_works_stays_when_space_is_pressed() {
    let mut choice = goal(AgentSet::NONE, "interview");
    choice.key(key_press(KeyCode::Home));
    press(&mut choice, " ");
    assert_eq!(choice.agents, AgentSet::NONE);
    assert!(drawn(&mut choice, (90, 30)).contains("[x] Planner"));
}

#[test]
fn p_says_why_it_changes_nothing() {
    let mut choice = goal(AgentSet::NONE, "interview");
    let mut said = |reply: Option<Result<Settings, String>>| {
        if let Some(reply) = reply {
            choice.show_profiles(reply);
        }
        press(&mut choice, "p");
        assert_eq!(choice.save_profiles(), []);
        drawn(&mut choice, (90, 30))
    };
    assert!(said(None).contains("still being read"));
    let failed = said(Some(Err("the daemon is gone".into())));
    assert!(failed.contains("the daemon is gone"));
    let alone = said(Some(Ok(Settings::with_profiles(&[]))));
    assert!(alone.contains("only one profile"), "{alone}");
}

#[test]
fn while_the_profiles_are_saved_only_esc_works() {
    let mut choice = with_profiles(&["strict"], &[]);
    press(&mut choice, "p");
    assert!(!choice.is_saving());
    choice.save_profiles();
    assert!(choice.is_saving());
    press(&mut choice, "a");
    assert_eq!(choice.agents, AgentSet::NONE);
    assert_eq!(choice.key(key_press(KeyCode::Enter)), Outcome::Stay);
    assert!(drawn(&mut choice, (90, 30)).contains("Saving the profiles"));
    choice.save_failed("changed elsewhere".into());
    assert!(drawn(&mut choice, (90, 30)).contains("changed elsewhere"));
    assert_eq!(choice.key(key_press(KeyCode::Enter)), Outcome::Confirm);
}
