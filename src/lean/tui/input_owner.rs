//! Input ownership is derived, never stored alongside navigation or drafts.
//! The order preserves keyboard priority: an active text field ranks above a
//! waiting decision. Event adapters explicitly delegate supported actions; an
//! unsupported event belongs to the same layer and stops. An arriving question,
//! approval or session completion focuses the decision dock, which takes keys
//! once no text field is active, until the user dismisses it or answers the
//! waiting prompts.
//! Application exit keeps its position in the keyboard adapter. Native key
//! releases are still admitted only by shell's native_focused gate; other
//! terminal events remain ignored there. No owner is cached across actions or
//! conversation swaps.
use super::review::ReviewScreen;
use super::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum InputKind {
    Key,
    Paste,
    Mouse,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum InputOwner {
    Confirm,
    History,
    Help,
    Picker,
    AgentChoice,
    Attention,
    Config,
    Flow,
    Filters,
    AgentMenu,
    Consent,
    Recovery,
    Editor,
    Interview,
    Review,
    Decision,
    Plan,
    Composer,
    DetailsInput,
    Navigation,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Mode {
    Navigation,
    Text,
    Pty,
}

impl App {
    pub(super) fn mode(&self) -> Mode {
        use InputOwner::*;
        if self.native_focused() {
            return Mode::Pty;
        }
        let text = match self.input_owner(InputKind::Key) {
            Picker => self
                .picker
                .as_ref()
                .is_some_and(|picker| !picker.confirm_delete),
            Config => self
                .config_editor
                .as_ref()
                .is_some_and(|editor| editor.accepts_text()),
            Flow => self.flow_editor.as_ref().is_some_and(|editor| {
                !matches!(editor.mode, flow_editor::FlowEditMode::Retire { .. })
            }),
            Editor | Composer | DetailsInput => true,
            Interview => self
                .live_question()
                .is_some_and(|form| !form.sending && form.selected == form.question.options.len()),
            Review => self.review.as_ref().is_some_and(ReviewScreen::typing),
            Confirm | History | Help | AgentChoice | Attention | Filters | AgentMenu | Consent
            | Recovery | Decision | Plan | Navigation => false,
        };
        if text { Mode::Text } else { Mode::Navigation }
    }

    pub(super) fn input_owner(&self, kind: InputKind) -> InputOwner {
        let composer_covers_search = self.navigation.focus == NavigationFocus::Composer;
        use InputOwner::*;
        if self.confirm.is_some() {
            Confirm
        } else if self.help.is_some() {
            Help
        } else if self.picker.is_some() {
            Picker
        } else if self.agent_choice.is_some() {
            AgentChoice
        } else if self.attention_list.is_some() {
            Attention
        } else if self.plan_history.is_some() {
            History
        } else if self
            .config_editor
            .as_ref()
            .is_some_and(|editor| editor.visible)
        {
            Config
        } else if self.flow_editor.is_some() {
            Flow
        } else if self.graph_filters.is_some() {
            Filters
        } else if self.agent_menu.is_some() {
            AgentMenu
        } else if self.recovery_consent.is_some() {
            Consent
        } else if self.unblock.is_some() {
            Recovery
        } else if self.editor.is_some() {
            // A summoned form receives keys, while the comment editor keeps
            // paste and pointer events.
            if kind == InputKind::Key && self.interview_visible() {
                Interview
            } else {
                Editor
            }
        } else if self.interview_visible() {
            Interview
        } else if self.review_visible() {
            Review
        } else if self.plan_view.is_some() {
            Plan
        } else if self.details.as_ref().is_some_and(|details| details.editing) {
            DetailsInput
        } else if self.offer_holds_keys() {
            Decision
        } else if composer_covers_search {
            Composer
        } else if self
            .details
            .as_ref()
            .is_some_and(|details| details.searching)
        {
            DetailsInput
        } else if self.prompt_focus == decision_queue::PromptFocus::Focused && !self.offer_is_head()
        {
            Decision
        } else {
            Navigation
        }
    }

    /// Whether a layer that can lie over every surface is open.
    pub(in crate::lean::tui) fn foreground_open(&self) -> bool {
        self.help.is_some() || self.picker.is_some() || self.agent_choice.is_some()
    }

    pub(in crate::lean::tui) fn text_field_active(&self) -> bool {
        self.editor.is_some()
            || self.navigation.focus == NavigationFocus::Composer
            || self
                .details
                .as_ref()
                .is_some_and(|details| details.editing || details.searching)
    }

    pub(in crate::lean::tui) fn native_input_blocked(&self) -> bool {
        self.input_owner(InputKind::Key) != InputOwner::Navigation
    }
}
