//! What a project asks of every change, and how antislop works in it.

use super::SettingsScreen;
use super::item::{Enter, Item};
use super::prompt::Question;
use crate::config::{Config, EVERY_CHANGE, Scope};
use crate::lean::code_size::{Limits, Rule};

/// How a size rule is called here, and where its limit is.
fn rule_words(rule: Rule, limits: &Limits) -> (&'static str, Option<(&'static str, usize)>) {
    match rule {
        Rule::FunctionLines => (
            "Lines in a function",
            Some(("max_function_lines", limits.max_function_lines)),
        ),
        Rule::FileLines => (
            "Lines in a file",
            Some(("max_file_lines", limits.max_file_lines)),
        ),
        Rule::Nesting => (
            "Blocks inside each other",
            Some(("max_nesting", limits.max_nesting)),
        ),
        Rule::Parameters => (
            "Parameters of a function",
            Some(("max_parameters", limits.max_parameters)),
        ),
        Rule::Branches => (
            "Branches in a function",
            Some(("max_branches", limits.max_branches)),
        ),
        Rule::TrailingSpaces => ("Spaces at the ends of lines", None),
    }
}

impl SettingsScreen {
    pub(super) fn project_items(&self, config: &Config) -> Vec<Item> {
        let commands = config.commands.iter().map(|(number, command)| {
            Item::new(&command.run, "")
                .with_switch(&["commands", number, "enabled"], command.enabled)
                .under("Commands that have to pass")
                .about("Runs after every task that changes code, before its review. The task goes on only when it ends well.")
                .at(&["commands", number])
                .enter(Enter::Ask(Question::Command(Some(number.clone()))))
        });
        let add = Item::new("add a command…", "")
            .under("Commands that have to pass")
            .about("Such as the formatter, the linter or the tests of the project.")
            .enter(Enter::Ask(Question::Command(None)));
        let rules = Rule::ALL.map(|rule| rule_item(config, rule));
        commands
            .chain([add])
            .chain(rules)
            .chain(policy_items(config))
            .collect()
    }

    /// A number that no other command or check has. The numbers of a project
    /// start higher than the shared ones, so that both can be added to.
    pub(super) fn free_id(&self, table: &str) -> String {
        let (prefix, shared, project, width) = match table {
            "commands" => ("", 1, 501, 3),
            _ => ("R", 900, 5000, 0),
        };
        let first = match self.scope() {
            Scope::Shared => shared,
            Scope::Project => project,
        };
        let taken = |id: &String| {
            let known = self.known.as_ref().map(|known| &known.settings);
            let path = [table.to_owned(), id.clone()];
            let scopes = [Scope::Shared, Scope::Project];
            known.is_some_and(|known| scopes.iter().any(|scope| known.sets(*scope, &path)))
        };
        let numbers = (first..).map(|number: usize| format!("{prefix}{number:0width$}"));
        let mut free = numbers.skip_while(taken);
        free.next().expect("there are more numbers than checks")
    }
}

fn rule_item(config: &Config, rule: Rule) -> Item {
    let (label, limit) = rule_words(rule, &config.code_size);
    let id = rule.check_id();
    let on = config.has_check(EVERY_CHANGE, &id, true);
    let item = Item::switched(label, &["checks", EVERY_CHANGE, &id], on)
        .under("Size of new code")
        .about("Code over the limit is sent back once; then the worker has to say why it stays.");
    match limit {
        None => item,
        Some((key, number)) => Item {
            value: format!("up to {number}"),
            ..item
                .at(&["code_size", key])
                .enter(Enter::Ask(Question::Limit(key)))
        },
    }
}

fn policy_items(config: &Config) -> [Item; 2] {
    let policy =
        |label, key, on| Item::switched(label, &["policy", key], on).under("How antislop works");
    [
        policy("Commit accepted work", "local_commits", config.policy.local_commits)
            .about("Accepted changes become commits on the branch of the session. Without it they stay uncommitted."),
        policy("One agent at a time", "single_agent", config.policy.single_agent)
            .about("The others wait for their turn. For models that run on this computer."),
    ]
}
