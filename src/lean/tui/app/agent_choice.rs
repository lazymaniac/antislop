//! Opens the popup of optional agents and hands on what the user chose there.

use super::super::agent_choice::{AgentChoice, Outcome, Purpose};
use super::super::*;
use crate::lean::daemon::{ControlRequest, ConversationRequest};
use crate::lean::store::AGENTS_ANSWER;
use crate::lean::tasks::AgentSet;

#[cfg(test)]
mod tests;

impl App {
    /// The agents of the goal this session works on.
    pub(super) fn open_goal_agents(&mut self) {
        self.show_agents(AgentChoice::of_goal(Purpose::Goal, &self.view));
    }

    /// The scope is confirmed together with the agents, so that no work starts
    /// before both are known.
    pub(in crate::lean::tui) fn open_scope_agents(&mut self, answer: String) {
        self.show_agents(AgentChoice::of_goal(Purpose::Scope(answer), &self.view));
    }

    pub(super) fn open_fix_agents(&mut self) {
        let agents = self.review.as_ref().and_then(|screen| screen.fix_agents());
        if let Some(agents) = agents {
            self.show_agents(AgentChoice::of_fix(agents));
        }
    }

    fn show_agents(&mut self, choice: AgentChoice) {
        self.agent_choice = Some(choice);
        self.ask_for_profiles(ControlRequest::GetConfig, None);
    }

    fn ask_for_profiles(&self, request: ControlRequest, saved: Option<String>) {
        let client = self.client.clone();
        let updates = self.updates.clone();
        let conversation = self.active_conversation_key();
        std::thread::spawn(move || {
            let reply = client.call(&Request::Control(request));
            let _ = updates.send(Update::AgentProfiles {
                conversation,
                saved,
                reply: reply.map_err(|error| error.to_string()),
            });
        });
    }

    pub(in crate::lean::tui) fn apply_agent_profiles(
        &mut self,
        conversation: ConversationKey,
        saved: Option<String>,
        reply: std::result::Result<Value, String>,
    ) {
        let here = conversation == self.active_conversation_key();
        let choice = self.agent_choice.as_mut().filter(|_| here);
        match (choice, saved) {
            (Some(choice), None) => choice.show_profiles(reply),
            (None, None) => {}
            (Some(choice), Some(toml)) if choice.is_saving(&toml) => match reply {
                Ok(reply) => {
                    self.notice = Some(config::saved_status(&reply));
                    self.apply_agents();
                }
                Err(error) => choice.save_failed(error),
            },
            (_, Some(_)) => {
                let failed = |error| format!("The profiles were not saved: {error}");
                self.notice = reply.err().map(failed).or(self.notice.take());
            }
        }
    }

    pub(in crate::lean::tui) fn agent_choice_key(&mut self, key: event::KeyEvent) {
        let Some(choice) = self.agent_choice.as_mut() else {
            return;
        };
        match choice.key(key) {
            Outcome::Stay => {}
            Outcome::Close => self.agent_choice = None,
            Outcome::Confirm => self.confirm_agents(),
        }
    }

    pub(super) fn agent_choice_mouse(&mut self, mouse: event::MouseEvent) {
        let Some(choice) = self.agent_choice.as_mut() else {
            return;
        };
        match mouse.kind {
            MouseEventKind::ScrollUp => choice.step(false),
            MouseEventKind::ScrollDown => choice.step(true),
            MouseEventKind::Down(MouseButton::Left) => {
                choice.click((mouse.column, mouse.row).into());
            }
            _ => {}
        }
    }

    /// Changed profiles are saved first, so that no agent starts with the old one.
    fn confirm_agents(&mut self) {
        let Some(choice) = self.agent_choice.as_mut() else {
            return;
        };
        if let Some(edit) = choice.save_profiles() {
            let toml = edit.toml.clone();
            let request = ControlRequest::SetConfig {
                toml: edit.toml,
                expected_revision: edit.revision,
            };
            self.ask_for_profiles(request, Some(toml));
        } else if !choice.has_problem() {
            self.apply_agents();
        }
    }

    fn apply_agents(&mut self) {
        let Some(AgentChoice {
            purpose, agents, ..
        }) = self.agent_choice.take()
        else {
            return;
        };
        match purpose {
            Purpose::Scope(answer) if self.scope_awaits(&answer) => {
                self.submit_interview_answer(format!("{answer}\n{AGENTS_ANSWER}{agents}"));
            }
            // It was answered elsewhere, or the orchestrator changed it.
            Purpose::Scope(_) => {
                self.notice = Some("That scope no longer waits for an answer.".into());
            }
            Purpose::Goal => self.change_goal_agents(agents),
            Purpose::Fix => {
                if let Some(screen) = self.review.as_mut() {
                    screen.choose_fix_agents(agents);
                }
            }
        }
    }

    fn change_goal_agents(&mut self, agents: AgentSet) {
        if agents == self.view.goal_agents() {
            return;
        }
        self.send_command(Some("agents of this goal changed"), move |conversation| {
            Request::Conversation(ConversationRequest::ChooseAgents {
                conversation,
                agents,
            })
        });
    }
}
