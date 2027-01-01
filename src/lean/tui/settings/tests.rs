use super::choice::Choice;
use super::*;
use crate::config::{CommandTime, ListingSource};
use crate::lean::doctor::{PREFERRED, Presence};
use crate::lean::tui::App;
use crate::lean::tui::tests::{key_press, terminal_text};
use crossterm::event::KeyCode;
use ratatui::{Terminal, backend::TestBackend};

mod own_agents;

impl SettingsScreen {
    /// The panel with the profiles `agent`, which does all the work, and `names`.
    pub(in crate::lean::tui) fn loaded(names: &[&str]) -> Self {
        let mut screen = Self::default();
        screen.show(Ok(Settings::with_profiles(names)), false);
        screen
    }

    /// The panel while `text` is typed as the name of a new profile.
    pub(in crate::lean::tui) fn typing(text: &str) -> Self {
        let mut screen = Self::loaded(&[]);
        screen.key(key_press(KeyCode::Char('2')));
        screen.key(key_press(KeyCode::Char('n')));
        screen.paste(text);
        screen
    }

    /// The panel on the page of the models of `agent`, with this answer of its
    /// program.
    pub(in crate::lean::tui) fn with_models(listing: ModelListing) -> Self {
        let mut screen = Self::loaded(&[]);
        let launch = screen.launch_of("agent").expect("the profile is there");
        screen.show_models(launch, listing);
        screen.open_tab(Tab::Profiles);
        let page = Page::Choice(Choice::Model("agent".into()));
        screen.places.push(Place::new(page));
        screen.key(key_press(KeyCode::End));
        screen
    }
}

/// The panel with the settings that the daemon keeps for it.
struct Panel {
    screen: SettingsScreen,
    settings: Settings,
}

impl Panel {
    /// Only the profiles `agent` and `names` can work here.
    fn new(names: &[&str]) -> Self {
        let mut screen = SettingsScreen::loaded(names);
        let missing = PREFERRED.map(|program| (program, Presence::Missing));
        screen.show_programs(missing.to_vec());
        Self {
            screen,
            settings: Settings::with_profiles(names),
        }
    }

    fn key(&mut self, code: KeyCode) -> Act {
        let act = self.screen.key(key_press(code));
        self.save(act)
    }

    /// Saves what the panel wants to change and answers it. Returns the rest.
    fn save(&mut self, act: Act) -> Act {
        let Act::Change(scope, changes) = act else {
            return act;
        };
        let mut settings = self.settings.clone();
        let saved = settings.apply(scope, &changes);
        let checked = saved.and_then(|()| settings.config());
        let reply = checked.map(|_| settings.clone());
        if reply.is_ok() {
            self.settings = settings;
        }
        let reply = reply.map_err(|error| error.to_string());
        self.screen.show(reply, true);
        Act::None
    }

    /// Types letters; a line break is Enter.
    fn press(&mut self, keys: &str) -> &mut Self {
        for key in keys.chars() {
            self.key(match key {
                '\n' => KeyCode::Enter,
                letter => KeyCode::Char(letter),
            });
        }
        self
    }

    /// Moves the cursor to the row with this name.
    fn on(&mut self, label: &str) -> &mut Self {
        let labels = self.screen.items().into_iter().map(|item| item.label);
        let labels: Vec<_> = labels.collect();
        let row = labels.iter().position(|other| other == label);
        let row = row.unwrap_or_else(|| panic!("no row {label:?} in {labels:?}"));
        self.key(KeyCode::Home);
        for _ in 0..row {
            self.key(KeyCode::Down);
        }
        self
    }

    fn row(&self) -> Item {
        self.screen.current().expect("a row")
    }

    fn note(&self) -> &str {
        self.screen.note_of(&self.row())
    }

    fn is_on(&self) -> bool {
        self.row().switch.expect("a checkbox").on
    }

    fn here(&self) -> Config {
        self.settings.config().unwrap()
    }

    fn problem(&self) -> &str {
        self.screen.problem.as_deref().unwrap_or_default()
    }

    fn drawn(&mut self, width: u16, height: u16) -> String {
        let mut app = App::test_app();
        app.settings = Some(self.screen.clone());
        let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
        terminal.draw(|frame| app.draw(frame)).unwrap();
        self.screen = app.settings.take().unwrap();
        let text: Vec<char> = terminal_text(&terminal).chars().collect();
        let rows = text.chunks(width.into()).map(|row| row.iter().collect());
        rows.collect::<Vec<String>>().join("\n")
    }

    /// Clicks where `text` was drawn last.
    fn click(&mut self, text: &str) -> Act {
        let drawn = self.drawn(100, 40);
        let row = drawn.lines().position(|line| line.contains(text));
        let row = row.unwrap_or_else(|| panic!("no {text:?} in\n{drawn}"));
        let line = drawn.lines().nth(row).unwrap();
        let column = line[..line.find(text).unwrap()].chars().count();
        let at = Position::new(column as u16 + 1, row as u16);
        let act = self.screen.click(at);
        self.save(act)
    }
}

#[test]
fn a_change_holds_for_all_projects_or_only_for_this_one() {
    let mut panel = Panel::new(&["fast", "strict"]);
    panel.press("3").on("Workers").press("p");
    assert_eq!(panel.row().value, "fast · reviewed by agent");
    assert_eq!(panel.note(), "");
    panel.press("op");
    assert_eq!(panel.row().value, "strict · reviewed by agent");
    assert_eq!(panel.note(), "only here");
    panel.press("o");
    assert_eq!(panel.row().value, "fast · reviewed by agent");
    assert_eq!(panel.note(), "differs in this project");
    panel.press("ox");
    assert_eq!(panel.row().value, "fast · reviewed by agent");
    assert_eq!(panel.note(), "");
    panel.press("ox");
    assert_eq!(panel.row().value, "agent · reviewed by agent");
}

#[test]
fn an_agent_shows_its_profile_its_reviewer_and_its_checks() {
    let mut panel = Panel::new(&["fast"]);
    panel.press("3").on("Workers").press("\n");
    panel.on("Reviewer").press("\n").on("fast").press("\n");
    assert_eq!(panel.row().value, "fast", "back on the page of the agent");
    let first = panel
        .screen
        .items()
        .into_iter()
        .find(|item| item.switch.is_some());
    let first = first.expect("a check").label;
    panel.on(&first);
    assert!(panel.is_on());
    panel.press(" ");
    assert!(!panel.is_on());
    panel.press("x");
    assert!(panel.is_on(), "as shipped");
}

#[test]
fn a_new_check_belongs_to_the_agent_it_was_written_for() {
    let mut panel = Panel::new(&[]);
    panel.press("3").on("Security and performance").press("\nn");
    panel.press("Money is a float.\nLook at every sum.\n");
    panel.on("Money is a float.");
    assert!(panel.is_on());
    assert_eq!(panel.note(), "your check");
    let config = panel.here();
    assert!(config.has_check("security_performance", "R900", false));
    assert!(!config.has_check("implementation", "R900", false));

    // The same check for one more agent, from its own page.
    panel.press("\n").on("Workers").press(" ");
    assert!(panel.is_on());
    assert!(panel.here().has_check("implementation", "R900", false));
    panel.on("How to find it").press("\n");
    panel.screen.prompt.as_mut().unwrap().input.clear();
    panel.press("Search for f64.\n");
    assert_eq!(panel.here().own_checks["R900"].detect, "Search for f64.");

    // A check that only this project has cannot replace a shared one.
    panel.press("4on").press("One.\nTwo.\n");
    assert_eq!(panel.screen.page(), &Page::Check("R5000".into()));
    panel.key(KeyCode::Esc);
    panel.on("One.").press("x");
    assert_eq!(panel.problem(), "Press x again to delete: One.");
    panel.press("x");
    assert!(!panel.here().own_checks.contains_key("R5000"));
}

#[test]
fn a_check_of_another_agent_is_found_and_added() {
    let mut panel = Panel::new(&[]);
    panel.press("3").on("Workers").press("\na/");
    let everything = panel.screen.items().len();
    panel.press("credentials\n");
    let found = panel.screen.items();
    assert!(!found.is_empty() && found.len() < everything, "{found:?}");
    assert!(!panel.is_on());
    let label = panel.row().label;
    panel.press(" ");
    assert!(panel.is_on());
    // The first Esc ends the search, the next one leaves the list.
    panel.key(KeyCode::Esc);
    assert_eq!(panel.screen.items().len(), everything);
    panel.key(KeyCode::Esc);
    assert!(
        panel.on(&label).is_on(),
        "it stands with those of the agent"
    );
}

#[test]
fn a_check_of_every_code_change_can_be_switched_off() {
    let mut panel = Panel::new(&[]);
    panel.press("4 ");
    let row = panel.row();
    assert_eq!(row.heading, "Every code change");
    assert!(!panel.is_on());
    let id = &row.switch.unwrap().change.path[2];
    assert!(!panel.here().has_check("every_change", id, true));
}

#[test]
fn a_profile_is_copied_changed_and_deleted_once_nobody_uses_it() {
    let mut panel = Panel::new(&[]);
    panel.press("2").on("agent").press("nfast\n");
    assert_eq!(panel.screen.page(), &Page::Profile("fast".into()));
    panel.on("Effort").press("\n").on("low").press("\n");
    assert_eq!(panel.row().value, "low");
    panel.on("Command").press("\n --profile 'my own'\n");
    let command = panel.here().profiles["fast"].command.clone();
    assert_eq!(command.unwrap().0, ["sh", "--profile", "my own"]);

    panel
        .press("3")
        .on("Workers")
        .press("p2")
        .on("fast")
        .press("x");
    let used = "fast is in use by Workers. Give them another profile first.";
    assert_eq!(panel.problem(), used);
    panel.press("x");
    assert!(panel.here().profiles.contains_key("fast"));
    panel
        .press("3")
        .on("Workers")
        .press("p2")
        .on("fast")
        .press("xkjx");
    assert!(
        panel.here().profiles.contains_key("fast"),
        "x twice in a row"
    );
    panel.press("x");
    assert_eq!(panel.problem(), "");
    assert!(!panel.here().profiles.contains_key("fast"));
}

#[test]
fn keys_pressed_while_a_change_is_saved_wait_for_the_answer() {
    let mut app = App::test_app();
    let mut screen = SettingsScreen::loaded(&["fast"]);
    screen.key(key_press(KeyCode::Char('3')));
    app.settings = Some(screen);
    let next = [KeyCode::Char('p'), KeyCode::Down, KeyCode::Char('4')];
    for code in next {
        app.settings_key(key_press(code));
    }
    let tab = |app: &App| app.settings.as_ref().unwrap().tab();
    assert_eq!(tab(&app), Tab::Agents, "the profile is being saved");
    let settings = Settings::with_profiles(&["fast"]);
    let reply = |result| SettingsReply::Settings {
        saved: true,
        result,
    };
    let project = app.client.state_dir().to_owned();
    app.apply_settings(project.clone(), reply(Ok(settings)));
    assert_eq!(tab(&app), Tab::Checks);

    // What was typed after a change that was refused is dropped.
    for code in [KeyCode::Char(' '), KeyCode::Char('5')] {
        app.settings_key(key_press(code));
    }
    app.apply_settings(project, reply(Err("no".into())));
    assert_eq!(tab(&app), Tab::Checks);
}

#[test]
fn a_name_that_is_taken_keeps_the_text() {
    let mut panel = Panel::new(&["fast"]);
    panel.press("2").on("agent").press("nfast\n");
    assert_eq!(panel.problem(), "There is a profile fast already.");
    panel.press("er\n");
    assert_eq!(panel.screen.page(), &Page::Profile("faster".into()));
}

#[test]
fn a_refusal_of_the_daemon_keeps_the_text_too() {
    let mut panel = Panel::new(&[]);
    panel.press("5").on("Lines in a function").press("\n");
    panel.key(KeyCode::Backspace);
    panel.key(KeyCode::Backspace);
    panel.press("0\n");
    assert!(
        panel.problem().contains("max_function_lines"),
        "{}",
        panel.problem()
    );
    assert!(panel.screen.has_unsaved_text());
    panel.key(KeyCode::Esc);
    assert_eq!(panel.row().value, "up to 29");
}

#[test]
fn profiles_take_over_in_the_order_in_which_they_were_ticked() {
    let mut panel = Panel::new(&["one", "two"]);
    panel
        .press("2")
        .on("agent")
        .press("\n")
        .on("Takes over")
        .press("\n");
    panel.on("two").press(" ").on("one").press(" ");
    assert_eq!(panel.here().profiles["agent"].fallback, ["two", "one"]);
    assert!(panel.row().value.starts_with("2. "), "{:?}", panel.row());
    panel.on("two").press(" ");
    assert_eq!(panel.here().profiles["agent"].fallback, ["one"]);
}

#[test]
fn commands_of_the_project_are_added_switched_off_and_deleted() {
    let mut panel = Panel::new(&[]);
    panel.press("5nmake test\nnmake lint\n");
    let commands = panel.here().commands;
    let runs = commands
        .iter()
        .map(|(id, command)| (id.as_str(), command.run.as_str()));
    let runs: Vec<_> = runs.collect();
    assert_eq!(runs, [("501", "make test"), ("502", "make lint")]);
    panel.on("make test").press(" ");
    assert!(!panel.here().commands["501"].enabled);
    panel.press("xx");
    assert!(!panel.here().commands.contains_key("501"));
    // One for all projects comes before those of this one.
    panel.press("onmake all\n");
    assert_eq!(panel.here().commands.keys().next().unwrap(), "001");
}

#[test]
fn a_command_of_the_project_can_wait_for_the_end_of_the_plan() {
    let mut panel = Panel::new(&[]);
    panel.press("5nmake test\n").on("make test");
    assert_eq!(panel.row().value, "after every task");
    panel.press("\n");
    assert_eq!(panel.row().label, "after every task", "the one in use");
    panel.on("once at the end").press("\n");
    assert_eq!(panel.row().label, "make test", "back in the list");
    assert_eq!(panel.row().value, "once at the end");
    assert_eq!(panel.here().commands["501"].when, CommandTime::PlanEnd);

    panel.press("\n").on("Command").press("\n --all\n");
    assert_eq!(panel.here().commands["501"].run, "make test --all");
    assert_eq!(panel.here().commands["501"].when, CommandTime::PlanEnd);
}

#[test]
fn the_models_of_a_program_are_asked_for_once() {
    let mut panel = Panel::new(&[]);
    panel.press("2").on("agent").press("\n").on("Model");
    let Act::ListModels(launch) = panel.key(KeyCode::Enter) else {
        panic!("the program was not asked");
    };
    assert_eq!(launch.command.0, ["sh"]);
    assert!(panel.row().about.contains("being asked"));
    let listing = ModelListing {
        models: vec!["big".into(), "small".into()],
        source: ListingSource::Live,
        failure: None,
    };
    panel.screen.show_models(launch, listing);
    panel.on("small").press("\n");
    assert_eq!(panel.row().value, "small");
    assert_eq!(panel.key(KeyCode::Enter), Act::None, "the answer is known");
    assert_eq!(panel.row().label, "small", "the one in use");
}

#[test]
fn a_program_says_what_it_needs() {
    let mut panel = Panel::new(&[]);
    panel.screen.show_programs(Vec::new());
    assert_eq!(panel.row().value, "looking for it · antislop-no-such-cli");
    panel.screen.show_programs(vec![
        (ProviderKind::Agy, Presence::NeedsSetup),
        (ProviderKind::Claude, Presence::Missing),
        (ProviderKind::Codex, Presence::Ready("codex 1.2".into())),
        (ProviderKind::Gemini, Presence::NeedsSetup),
    ]);
    let last = panel.screen.items().pop().unwrap();
    assert_eq!(last.label, "Claude Code", "what is not there comes last");
    panel.on("Agy");
    assert_eq!(panel.key(KeyCode::Char('s')), Act::SetUpAgy);
    panel.on("Gemini CLI");
    let copied = Act::Copy("sudo antislop setup gemini");
    assert_eq!(panel.key(KeyCode::Char('s')), copied);
    assert!(panel.problem().contains("sudo antislop setup gemini"));
    panel.on("Codex");
    assert_eq!(panel.key(KeyCode::Char('s')), Act::None);
    assert_eq!(panel.key(KeyCode::Char('r')), Act::LookAgain);
}

#[test]
fn a_profile_whose_program_is_missing_is_not_offered() {
    let mut panel = Panel::new(&[]);
    panel.screen.show_programs(Vec::new());
    panel.press("2");
    assert!(
        panel
            .screen
            .items()
            .iter()
            .any(|item| item.label == "claude")
    );
    let missing = vec![(ProviderKind::Claude, Presence::Missing)];
    panel.screen.show_programs(missing);
    assert!(
        !panel
            .screen
            .items()
            .iter()
            .any(|item| item.label == "claude")
    );
}

#[test]
fn everything_is_reached_by_clicks() {
    let mut panel = Panel::new(&["fast"]);
    panel.click("3 Agents");
    assert_eq!(panel.screen.tab(), Tab::Agents);
    panel.click("only this project");
    assert_eq!(panel.screen.scope(), Scope::Project);
    panel.click("Workers");
    assert_eq!(panel.row().label, "Workers", "the first click moves");
    panel.click("Workers");
    assert!(
        matches!(panel.screen.page(), Page::Agent(_)),
        "the next opens"
    );
    panel.click("[x]");
    assert!(!panel.is_on());
    panel.click("← Agents");
    assert_eq!(panel.screen.page(), &Page::Tab(Tab::Agents));
}

#[test]
fn a_narrow_screen_shows_values_below_their_names() {
    let mut panel = Panel::new(&["fast"]);
    panel.press("3");
    let wide = panel.drawn(80, 24);
    let workers = |text: &str| {
        let line = text.lines().find(|line| line.contains("Workers"));
        line.unwrap().to_owned()
    };
    assert!(
        workers(&wide).contains("agent · reviewed by agent"),
        "{wide}"
    );
    assert!(
        wide.contains("Talks to you and leads the others."),
        "{wide}"
    );
    let narrow = panel.drawn(40, 24);
    assert!(!workers(&narrow).contains("reviewed"), "{narrow}");
    assert!(narrow.contains("    agent · reviewed by agent"), "{narrow}");
    assert!(narrow.contains(" 1  2  3 Agents  4  5 "), "{narrow}");
}
