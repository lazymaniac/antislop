use super::super::view::{CODE_CHECKS, View, agent_name, is_check_role};
use super::super::*;
use std::collections::HashSet;

impl App {
    pub(in crate::lean::tui) fn follow_ended_checks(&mut self, events: &[Value]) {
        let ended = self.ended_checks(events);
        if ended.is_empty() {
            return;
        }
        self.follow_ended_terminals(&ended);
        self.follow_ended_selection(&ended);
        self.follow_ended_target(&ended);
    }

    fn ended_checks(&self, events: &[Value]) -> HashSet<String> {
        events
            .iter()
            .filter(|event| event["kind"] == "turn_finished")
            .filter_map(|event| event["payload"]["role"].as_str())
            .filter(|role| is_check_role(role) && !self.view.agents.contains_key(*role))
            .map(str::to_owned)
            .collect()
    }

    fn follow_ended_terminals(&mut self, ended: &HashSet<String>) {
        let shown =
            (self.navigation.screen == Screen::Workbench).then_some(&self.navigation.target);
        let shown = shown.cloned();
        for (target, presentation) in &mut self.navigation.presentations {
            if let Some(owner) = &mut presentation.terminal_owner
                && ended.contains(owner)
            {
                *owner = CODE_CHECKS.into();
                presentation.native_input &= shown.as_ref() == Some(target);
            }
        }
    }

    fn follow_ended_selection(&mut self, ended: &HashSet<String>) {
        if ended.contains(&self.selected) {
            self.selected = CODE_CHECKS.into();
        }
        for key in [
            &mut self.graph_expanded,
            &mut self.graph_visibility_exception,
        ]
        .into_iter()
        .flatten()
        {
            if ended.contains(key) {
                *key = CODE_CHECKS.into();
            }
        }
    }

    fn follow_ended_target(&mut self, ended: &HashSet<String>) {
        let detailed = (self.details.as_ref()).is_some_and(|d| ended.contains(&d.key));
        let targeted =
            matches!(&self.navigation.target, WorkbenchTarget::Agent(key) if ended.contains(key));
        if detailed {
            self.reopen_on_collected_entry();
        } else if targeted {
            self.navigation.target = WorkbenchTarget::Agent(CODE_CHECKS.into());
        }
    }

    fn reopen_on_collected_entry(&mut self) {
        let focus = self.navigation.focus;
        let composing =
            (self.details.as_ref()).map(|d| (d.editing, d.searching, d.composer_key().1));
        self.carry_panes_and_key_hold_to_collected_entry();
        self.open_details(CODE_CHECKS.into());
        self.navigation.focus = focus;
        if let Some(details) = &mut self.details
            && let Some((editing, searching, draft)) = composing
        {
            details.editing = editing;
            details.searching = searching;
            details.kept_draft_role = Some(draft).filter(|role| is_check_role(role));
        }
    }

    fn carry_panes_and_key_hold_to_collected_entry(&mut self) {
        let shown = self.navigation.presentation();
        self.navigation
            .update_presentation(|presentation| presentation.native_input = false);
        let collected = WorkbenchTarget::Agent(CODE_CHECKS.into());
        self.navigation.presentations.insert(collected, shown);
    }

    pub(in crate::lean::tui) fn prepare_message_editor(&mut self) -> bool {
        let Some(details) = self.details.as_mut().filter(|d| d.key == CODE_CHECKS) else {
            return true;
        };
        details.kept_draft_role = find_kept_draft_role(&self.view, details);
        self.notice = Some(kept_draft_notice(details.kept_draft_role.as_deref()));
        details.kept_draft_role.is_some()
    }

    pub(in crate::lean::tui) fn refuse_collected_send(&mut self) -> bool {
        let Some(details) = self.details.as_ref().filter(|d| d.key == CODE_CHECKS) else {
            return false;
        };
        self.notice = Some(kept_draft_notice(details.kept_draft_role.as_deref()));
        true
    }
}

fn find_kept_draft_role(view: &View, details: &Details) -> Option<String> {
    let drafts = details.drafts.borrow();
    let mut left: Vec<&String> = drafts
        .iter()
        .filter(|((conversation, role), composer)| {
            *conversation == details.conversation_key()
                && is_check_role(role)
                && !view.agents.contains_key(role)
                && !composer.input.text.is_empty()
        })
        .map(|((_, role), _)| role)
        .collect();
    left.sort();
    let shown = details
        .kept_draft_role
        .as_ref()
        .filter(|role| left.contains(role));
    shown.or(left.last().copied()).cloned()
}

fn kept_draft_notice(ended: Option<&str>) -> String {
    match ended {
        Some(role) => format!(
            "{} has ended · its draft is kept and cannot be sent",
            agent_name(role)
        ),
        None => "code checks takes no messages".into(),
    }
}
