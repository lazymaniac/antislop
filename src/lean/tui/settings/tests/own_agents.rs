use super::super::agents::Agent;
use super::*;
use crate::config::OwnAgent;

/// The panel on the page of a new agent, Menus.
fn with_menus() -> Panel {
    let mut panel = Panel::new(&["fast"]);
    panel.press("3nMenus\nReads every menu.\n");
    panel
}

#[test]
fn a_new_agent_gets_a_page_like_those_of_the_others() {
    let mut panel = with_menus();
    assert_eq!(panel.screen.page(), &Page::Agent(Agent::own("Menus")));
    let agent = OwnAgent {
        task: "Reads every menu.".into(),
        changes_code: false,
    };
    assert_eq!(panel.here().agents["Menus"], agent);
    panel.on("May change code").press(" ");
    assert!(panel.here().agents["Menus"].changes_code);
    panel.on("Profile").press("\n").on("fast").press("\n");
    assert_eq!(panel.here().executor_profile("Menus"), "fast");
    panel.on("What it does").press("\n Twice.\n");
    let task = panel.here().agents["Menus"].task.clone();
    assert_eq!(task, "Reads every menu. Twice.");
    // It would be nothing without its task.
    panel.press("xx");
    assert!(panel.here().agents.contains_key("Menus"));
    panel.key(KeyCode::Esc);
    let row = panel.row();
    assert_eq!(
        (row.label.as_str(), row.heading.as_str()),
        ("Menus", "After coding")
    );
    assert_eq!(row.value, "fast · reviewed by agent");
    assert_eq!(panel.note(), "your agent");
}

#[test]
fn a_new_agent_has_no_checks_until_it_is_given_some() {
    let mut panel = with_menus();
    let checks = |panel: &Panel| {
        let items = panel.screen.items().into_iter();
        items
            .filter(|item| item.label != "May change code" && item.switch.is_some())
            .count()
    };
    assert_eq!(checks(&panel), 0);
    // One from the library, and one of its own.
    panel.press("a/credentials\n ");
    panel.key(KeyCode::Esc);
    panel.key(KeyCode::Esc);
    assert_eq!(checks(&panel), 1);
    panel.press("nA menu has no title.\nOpen each.\n");
    assert_eq!(checks(&panel), 2);
    let config = panel.here();
    assert!(config.has_check("Menus", "R900", false));
    assert_eq!(config.checks["Menus"].len(), 2);
}

#[test]
fn a_deleted_agent_takes_its_settings_with_it() {
    let mut panel = with_menus();
    panel.press("nA menu has no title.\nOpen each.\n");
    panel.on("Profile").press("\n").on("fast").press("\n");
    panel.key(KeyCode::Esc);
    panel.on("Menus").press("x");
    assert_eq!(panel.problem(), "Press x again to delete: Menus");
    panel.press("x");
    let config = panel.here();
    assert!(config.agents.is_empty());
    assert!(!config.routing.contains_key("Menus") && !config.checks.contains_key("Menus"));
    assert!(config.own_checks.contains_key("R900"), "others can use it");
}

#[test]
fn a_name_that_means_something_else_is_refused() {
    let mut panel = Panel::new(&[]);
    for name in ["testing", "every_change", "a/b"] {
        panel.press("3n");
        panel.press(name).press("\n");
        assert!(!panel.problem().is_empty(), "{name}");
        panel.key(KeyCode::Esc);
        assert!(panel.here().agents.is_empty());
    }
    let mut panel = with_menus();
    panel.key(KeyCode::Esc);
    panel.press("nMenus\n");
    assert!(panel.problem().contains("Menus"), "{}", panel.problem());
}
