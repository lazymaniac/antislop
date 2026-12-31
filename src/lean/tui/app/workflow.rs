use super::super::*;

impl App {
    pub fn handle_plan_action(&mut self, action: PlanAction) {
        match action {
            PlanAction::Close => self.plan_view = None,
            PlanAction::Accept => self.accept_plan(),
            PlanAction::Reject => self.open_plan_rejection(),
            PlanAction::None => {}
            PlanAction::Unavailable(reason) => self.notice = Some(format!("✗ {reason}")),
            PlanAction::CommentLine { line, .. } => self.open_plan_comment(Some(line)),
            PlanAction::CommentWholePlan => self.open_plan_comment(None),
            PlanAction::SubmitReview => self.submit_plan_review(),
            PlanAction::ChooseAgents => self.run_workflow(Command::ChooseAgents),
            PlanAction::RetireTask => self.run_workflow(Command::RetireTask),
            PlanAction::TaskMenu => self.open_agent_menu(),
            PlanAction::ToggleResolveComment { id, next_status } => {
                self.set_comment(id, &next_status)
            }
        }
    }

    pub(super) fn open_plan_rejection(&mut self) {
        if let Some(plan) = self.view.plan.clone().filter(|_| self.view.plan_proposed()) {
            self.open_comment_editor(format!("reject:{plan}"));
        } else {
            self.notice = Some("✗ there is no plan to reject".into());
        }
    }

    pub(super) fn open_plan_comment(&mut self, line: Option<usize>) {
        let Some(plan) = self
            .view
            .plan
            .clone()
            .or_else(|| self.plan_view.as_ref().map(|p| p.plan_id.clone()))
        else {
            self.notice = Some("✗ there is no plan to comment on".into());
            return;
        };
        let target = line.map_or_else(
            || format!("plan:{plan}"),
            |line| format!("plan:{plan}:line:{line}"),
        );
        self.open_comment_editor(target);
    }

    fn submit_plan_review(&self) {
        if let Some(plan) = self
            .view
            .plan
            .clone()
            .or_else(|| self.plan_view.as_ref().map(|p| p.plan_id.clone()))
        {
            self.request(
                Request::Conversation(crate::lean::daemon::ConversationRequest::ReviewComments {
                    conversation: self.conversation.clone(),
                    operation_id: Some(crate::id()),
                    plan,
                }),
                Some("comments sent to the agent for review"),
            );
        }
    }

    /// The layers whose opening or closing counts as navigation too.
    pub(in crate::lean::tui) fn open_layers(&self) -> (Option<Help>, [bool; 8]) {
        (
            self.help,
            [
                self.picker.is_some(),
                self.agent_choice.is_some(),
                self.plan_view.is_some(),
                self.plan_history.is_some(),
                self.editor.is_some(),
                self.agent_menu.is_some(),
                self.confirm.is_some(),
                self.review_visible(),
            ],
        )
    }

    pub fn key(&mut self, key: event::KeyEvent) -> bool {
        self.graph_follow.rest();
        if self.holds_back(&key) {
            return true;
        }
        if key.kind != event::KeyEventKind::Release {
            self.jump_guard = None;
            if self.repeats_spent_key(&key) {
                return true;
            }
        }
        self.dispatch_key(key)
    }

    pub(in crate::lean::tui) fn dispatch_key(&mut self, key: event::KeyEvent) -> bool {
        if self.held_overlay_consumes(&key) {
            return true;
        }
        let before = (self.navigation.clone(), self.open_layers());
        let revision = self.navigation_revision;
        let keep_running = self.key_inner(key);
        if before != (self.navigation.clone(), self.open_layers())
            && self.navigation_revision == revision
        {
            self.navigation_revision = self.navigation_revision.wrapping_add(1);
            self.cancel_superseded_attention_landing();
        }
        self.settle_attention_landing();
        self.text_selection
            .invalidate_context(&self.selection_context());
        if self.selection_blocked() {
            self.text_selection = Default::default();
        }
        keep_running
    }
}
