//! Input ownership is derived, never stored alongside navigation or drafts.
//! The order preserves keyboard priority: an active text field ranks above a
//! waiting decision. Event adapters explicitly delegate
//! supported actions; an unsupported event belongs to the same layer and stops.
//! An arriving question or approval focuses the decision dock, which takes keys
//! once no text field is active, until the user dismisses it or answers the waiting prompts. F1, application
//! exit, the config palette shortcut and the interview's conversation/palette
//! shortcuts keep their existing positions in the keyboard adapter. Native key
//! releases are still admitted only by shell's native_focused gate; other
//! terminal events remain ignored there. No owner is cached across actions or
//! conversation swaps.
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
    Config,
    Flow,
    Filters,
    Consent,
    Recovery,
    Editor,
    Interview,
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
            Navigation => {
                self.navigation.background_focus == Focus::Chat
                    && self.diff.is_none()
                    && (self.details.is_none() || self.graph_expanded.is_some())
            }
            Confirm | History | Help | Filters | Consent | Recovery | Decision | Plan => false,
        };
        if text { Mode::Text } else { Mode::Navigation }
    }

    pub(super) fn input_owner(&self, kind: InputKind) -> InputOwner {
        use InputOwner::*;
        if self.confirm.is_some() {
            Confirm
        } else if self.help.is_some() {
            Help
        } else if self.picker.is_some() {
            Picker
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
        } else if self.plan_view.is_some() {
            Plan
        } else if self.details.as_ref().is_some_and(|details| details.editing) {
            DetailsInput
        } else if self.navigation.focus == NavigationFocus::Composer {
            // A search can remain open behind the session composer.
            Composer
        } else if self
            .details
            .as_ref()
            .is_some_and(|details| details.searching)
        {
            DetailsInput
        } else if self.prompt_focus == decision_queue::PromptFocus::Focused {
            Decision
        } else {
            Navigation
        }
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
