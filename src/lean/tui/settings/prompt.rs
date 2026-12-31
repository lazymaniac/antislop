//! The texts that the panel asks for, and what an answer changes.

use super::super::InputBuffer;
use super::SettingsScreen;
use super::agents::Agent;
use super::page::Page;
use super::profiles::users;
use crate::config::{Change, CommandLine, Config, ProviderKind, check_agent_name};
use crate::lean::agent;
use toml::Value;

/// One of the two texts of a check.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::lean::tui) enum Text {
    Problem,
    Detect,
}

impl Text {
    /// As the settings call it.
    pub(super) fn key(self) -> &'static str {
        match self {
            Self::Problem => "problem",
            Self::Detect => "detect",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(in crate::lean::tui) enum Question {
    /// The command that starts a program.
    Program(ProviderKind),
    /// The one that this profile starts it with.
    ProfileCommand(String),
    /// The name of a new profile, which begins as a copy of this one.
    NewProfile(String),
    Model(String),
    /// The name of a new agent.
    NewAgent,
    /// What the agent with this name does, which may be a new one.
    AgentTask(String),
    /// A text of the check with this id.
    Check(String, Text),
    /// The problem of a new check, for this agent if there is one.
    NewCheck(Option<Agent>),
    /// How to find the problem that the user has just written.
    NewCheckDetect(Option<Agent>, String),
    /// A command of the project; `None` for a new one.
    Command(Option<String>),
    /// A size limit, by its key.
    Limit(&'static str),
}

/// What comes after an answer.
pub(super) enum Next {
    Ask(Question),
    Save(Vec<Change>, Option<Page>),
}

#[derive(Debug, Clone)]
pub(in crate::lean::tui) struct Prompt {
    pub question: Question,
    pub input: InputBuffer,
    /// The text that the settings have now.
    before: String,
}

impl Prompt {
    fn new(question: Question, before: String) -> Self {
        Self {
            question,
            input: InputBuffer::with_text(before.clone()),
            before,
        }
    }

    pub fn is_changed(&self) -> bool {
        self.input.text != self.before
    }
}

impl Question {
    pub fn title(&self) -> String {
        match self {
            Self::Program(provider) => {
                format!("Command that starts {}", super::programs::title(*provider))
            }
            Self::ProfileCommand(name) => format!("Command that starts {name}"),
            Self::NewProfile(_) => "Name of the new profile".into(),
            Self::Model(name) => format!("Model of {name}"),
            Self::NewAgent => "Name of the new agent".into(),
            Self::AgentTask(name) => format!("What does {name} do?"),
            Self::Check(_, Text::Problem) | Self::NewCheck(_) => "What must not be there?".into(),
            Self::Check(_, Text::Detect) | Self::NewCheckDetect(..) => {
                "How does a reviewer find it?".into()
            }
            Self::Command(_) => "Command that has to pass".into(),
            Self::Limit(_) => "The largest number that is fine".into(),
        }
    }

    pub fn hint(&self) -> &'static str {
        match self {
            Self::Program(_) => "As in a shell. Empty: as shipped.",
            Self::ProfileCommand(_) => "As in a shell. Empty: the one under Programs.",
            Self::NewProfile(_) => "Letters, digits, - and _.",
            Self::Model(_) => "As the program expects it. Empty: its own model.",
            Self::NewAgent => "Letters, digits, spaces, - and _, such as: Accessibility.",
            Self::AgentTask(_) => {
                "Its task after the code is written, such as: Try every screen without a mouse."
            }
            Self::Check(_, Text::Problem) | Self::NewCheck(_) => {
                "One problem in one sentence, such as: A button has no visible focus."
            }
            Self::Check(_, Text::Detect) | Self::NewCheckDetect(..) => {
                "What to look at or try, such as: Go through every screen with Tab."
            }
            Self::Command(_) => "Runs in the top directory of the project.",
            Self::Limit(_) => "A whole number.",
        }
    }
}

impl SettingsScreen {
    pub(super) fn ask(&mut self, question: Question) {
        let before = self.config().map(|config| written(config, &question));
        self.prompt = Some(Prompt::new(question, before.unwrap_or_default()));
    }

    /// What Enter does with the text that was typed.
    pub(super) fn answer(&self, prompt: &Prompt) -> Result<Next, String> {
        let text = prompt.input.text.trim();
        match &prompt.question {
            Question::Program(provider) => {
                command(&["providers", agent::name(*provider), "command"], text)
            }
            Question::ProfileCommand(name) => command(&["profiles", name, "command"], text),
            Question::Model(name) => Ok(save(&["profiles", name, "model"], text)),
            _ if text.is_empty() => Err("Nothing is written yet.".into()),
            Question::NewProfile(model) => self.name_profile(model, text),
            Question::NewAgent => self.name_agent(text),
            Question::AgentTask(name) => Ok(self.give_task(name, text)),
            Question::Check(id, part) => Ok(save(&["own_checks", id, part.key()], text)),
            Question::NewCheck(agent) => {
                let next = Question::NewCheckDetect(agent.clone(), text.to_owned());
                Ok(Next::Ask(next))
            }
            Question::NewCheckDetect(agent, problem) => {
                let (id, changes) = self.new_check((problem, text), agent.as_ref());
                let page = agent.is_none().then_some(Page::Check(id));
                Ok(Next::Save(changes, page))
            }
            Question::Command(number) => {
                let number = number.clone().unwrap_or_else(|| self.free_id("commands"));
                Ok(save(&["commands", &number, "run"], text))
            }
            Question::Limit(key) => limit(key, text),
        }
    }

    /// The page of a new agent opens once it has a task.
    fn give_task(&self, name: &str, task: &str) -> Next {
        let mut agents = self
            .config()
            .into_iter()
            .flat_map(|config| config.agents.keys());
        let is_new = agents.all(|agent| agent != name);
        let page = is_new.then(|| Page::Agent(Agent::own(name)));
        let change = Change::set(&["agents", name, "task"], task);
        Next::Save(vec![change], page)
    }

    fn name_profile(&self, model: &str, name: &str) -> Result<Next, String> {
        let config = self.config().ok_or("The settings are still being read.")?;
        if config.profiles.contains_key(name) {
            return Err(format!("There is a profile {name} already."));
        }
        let model = config.profiles.get(model).ok_or("Nothing to copy.")?;
        let page = Page::Profile(name.to_owned());
        Ok(Next::Save(Self::new_profile(name, model), Some(page)))
    }

    fn name_agent(&self, name: &str) -> Result<Next, String> {
        let config = self.config().ok_or("The settings are still being read.")?;
        if config.agents.contains_key(name) {
            return Err(format!("There is an agent {name} already."));
        }
        check_agent_name(name).map_err(|error| error.to_string())?;
        Ok(Next::Ask(Question::AgentTask(name.to_owned())))
    }

    /// Why `name` cannot be deleted.
    pub(super) fn still_used(&self, name: &str) -> Option<String> {
        let known = self.known.as_ref()?;
        let config = [&known.shared, &known.here].into_iter();
        let mut used = config.filter(|config| !config.users_of(name).is_empty());
        let users = users(used.next()?, name);
        Some(format!(
            "{name} is in use by {users}. Give them another profile first."
        ))
    }
}

/// An empty text leaves the setting as if it had never been touched.
fn save(path: &[&str], text: &str) -> Next {
    let change = match text.is_empty() {
        true => Change::reset(path),
        false => Change::set(path, text),
    };
    Next::Save(vec![change], None)
}

fn command(path: &[&str], text: &str) -> Result<Next, String> {
    let command = CommandLine::typed(text).ok_or("A quote has no end.")?;
    let change = match command.0.is_empty() {
        true => Change::reset(path),
        false => Change::set(path, command.0),
    };
    Ok(Next::Save(vec![change], None))
}

fn limit(key: &str, text: &str) -> Result<Next, String> {
    let number: u32 = text.parse().map_err(|_| "That is no whole number.")?;
    let change = Change::set(&["code_size", key], i64::from(number));
    Ok(Next::Save(vec![change], None))
}

/// The answer that the settings have now.
fn written(config: &Config, question: &Question) -> String {
    match question {
        Question::Program(provider) => {
            let program = config.providers.get(provider);
            program.map(|program| program.command.to_string())
        }
        Question::ProfileCommand(name) => {
            let command = config.profiles.get(name).map(|own| own.command.as_ref());
            command.flatten().map(ToString::to_string)
        }
        Question::Model(name) => config.profiles.get(name).and_then(|own| own.model.clone()),
        Question::AgentTask(name) => config.agents.get(name).map(|agent| agent.task.clone()),
        Question::Check(id, part) => config.own_checks.get(id).map(|check| match part {
            Text::Problem => check.problem.clone(),
            Text::Detect => check.detect.clone(),
        }),
        Question::Command(number) => {
            let command = config.commands.get(number.as_deref().unwrap_or_default());
            command.map(|command| command.run.clone())
        }
        Question::Limit(key) => limit_now(config, key),
        Question::NewProfile(_)
        | Question::NewAgent
        | Question::NewCheck(_)
        | Question::NewCheckDetect(..) => None,
    }
    .unwrap_or_default()
}

fn limit_now(config: &Config, key: &str) -> Option<String> {
    let limits = Value::try_from(&config.code_size).ok()?;
    Some(limits.get(key)?.to_string())
}
