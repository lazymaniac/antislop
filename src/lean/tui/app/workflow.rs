use super::super::*;
use crate::lean::daemon::SessionActionResult;

impl App {
    pub(in crate::lean::tui) fn select_session_action(&mut self, index: usize) -> bool {
        let Some(TranscriptCard::Completion { seq, actions, .. }) = self.view.active_completion()
        else {
            return false;
        };
        let Some(action) = actions.get(index).map(|entry| entry.kind) else {
            return false;
        };
        let completion = *seq;
        if self.view.history_pending
            || self
                .conversation_states
                .get(&self.conversation)
                .is_some_and(|state| completion < state.completion_history_after)
        {
            self.notice =
                Some("Wait for session history to catch up before choosing an action.".into());
            return true;
        }
        let queued_in_view = actions
            .iter()
            .any(|entry| matches!(entry.result, Some(SessionActionResult::Queued { .. })));
        let conversation = self.conversation.clone();
        let submissions = self
            .session_action_submissions
            .entry(conversation.clone())
            .or_default()
            .entry(completion)
            .or_default();
        // An empty history page cannot tell us whether the daemon committed
        // the request before the acknowledgement was lost.
        if submissions.iter().any(|item| item.delivery_uncertain) {
            self.notice = Some("Wait for session history to confirm the previous action.".into());
            return true;
        }
        if queued_in_view
            || submissions.iter().any(|item| {
                item.result
                    .as_ref()
                    .is_none_or(|result| matches!(result, SessionActionResult::Queued { .. }))
            })
        {
            self.notice = Some(
                "A session action is already queued; wait for its result before choosing another."
                    .into(),
            );
            return true;
        }

        let operation_id = crate::id();
        submissions.retain(|item| item.action != action);
        submissions.push(decision_queue::SessionActionSubmission {
            action,
            operation_id: operation_id.clone(),
            after: self.view.after,
            result: None,
            delivery_uncertain: false,
        });
        self.view.set_local_session_action_result(
            completion,
            action,
            SessionActionResult::Queued { message: 0 },
            self.view.after,
        );

        let client = self.client.clone();
        let updates = self.updates.clone();
        std::thread::spawn(move || {
            let (result, delivery_uncertain) =
                client.submit_session_action(conversation.clone(), action);
            let _ = updates.send(Update::SessionAction {
                conversation,
                completion,
                operation_id,
                action,
                result,
                delivery_uncertain,
            });
        });
        true
    }

    pub fn handle_plan_action(&mut self, action: PlanAction) {
        match action {
            PlanAction::Close => self.plan_view = None,
            PlanAction::Accept => self.accept_plan(),
            PlanAction::Reject => self.open_plan_rejection(),
            PlanAction::None => {}
            PlanAction::CommentLine { line, .. } => self.open_plan_comment(Some(line)),
            PlanAction::CommentWholePlan => self.open_plan_comment(None),
            PlanAction::SubmitReview => self.submit_plan_review(),
            PlanAction::ToggleResolveComment { id, next_status } => {
                self.set_comment(id, &next_status)
            }
        }
    }

    fn open_plan_rejection(&mut self) {
        if let Some(plan) = self.view.plan.clone().filter(|_| self.view.plan_proposed()) {
            self.open_comment_editor(format!("reject:{plan}"));
        } else {
            self.notice = Some("✗ there is no plan to reject".into());
        }
    }

    fn open_plan_comment(&mut self, line: Option<usize>) {
        let Some(plan) = self
            .view
            .plan
            .clone()
            .or_else(|| self.plan_view.as_ref().map(|p| p.plan_id.clone()))
        else {
            return;
        };
        let target = line.map_or_else(
            || format!("plan:{plan}"),
            |line| format!("plan:{plan}:line:{line}"),
        );
        self.open_comment_editor(target);
    }

    fn open_comment_editor(&mut self, target: String) {
        let input = self.get_comment_draft(&target);
        self.editor = Some(Editor { target, input });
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

    /// The header as it would read, and the only place its buttons, panels and
    /// action labels are assembled. No frame paints this line: the screen's own
    /// identity row is drawn by `chrome::brand` plus the paragraph beside it, so
    /// a test reads this line for the header's text while the user sees the
    /// other surface. Retiring one of the two, or drawing this one, is a change
    /// to what the header shows rather than a cleanup, and is not made here.
    /// Every header reads its waiting count through `App::decisions_waiting`.
    pub fn header_line(&self, width: u16) -> Line<'static> {
        self.header_line_themed(width, &Theme::from_env())
    }

    pub(in crate::lean::tui) fn header_line_themed(
        &self,
        width: u16,
        theme: &Theme,
    ) -> Line<'static> {
        let panel_focus = match self.navigation.background_focus {
            Focus::Chat => PanelFocus::Chat,
            Focus::Graph => PanelFocus::Graph,
        };
        let label = self.header_project_label(theme);
        let waiting = self.decisions_waiting();
        let mut line = view::render_header_themed(
            &label,
            &self.conversation,
            &theme.chrome(self.header_status(waiting).trim_end_matches(" · ")),
            panel_focus,
            width,
            self.view.controls(),
            theme,
        );
        self.prepend_header_notice(&mut line, theme);
        line
    }

    fn header_project_label(&self, theme: &Theme) -> String {
        let project = workspace::others_summary(&self.projects, self.active_project).map_or_else(
            || self.project.clone(),
            |others| format!("{} ({others})", self.project),
        );
        let branch = self.view.session_branch.as_ref();
        branch.map_or(project.clone(), |branch| {
            format!("{project} {} branch: {branch}", theme.glyphs().dot)
        })
    }

    fn prepend_header_notice(&self, line: &mut Line<'static>, theme: &Theme) {
        if let Some(notice) = &self.notice {
            line.spans.insert(
                0,
                Span::styled(
                    format!(" {} {} ", sanitize(notice), theme.glyphs().dot),
                    theme.title(),
                ),
            );
        }
    }

    /// The header's status text: the stage, then what is going on. `waiting`
    /// is what [`App::decisions_waiting`] counts - the queue plus a dialog the
    /// orchestrator still holds - so every header states the same wait, and the
    /// dock's narrower `1 of N` stays the count of what it can draw.
    pub(in crate::lean::tui) fn header_status(&self, waiting: usize) -> String {
        let status = [
            self.observer.then(|| "observer".to_owned()),
            self.view.paused.then(|| "paused".to_owned()),
            self.view.autonomous.then(|| "approvals: auto".to_owned()),
            (waiting > 0).then(|| Self::decisions_waiting_text(waiting)),
            view::Usage::total(self.view.agents.values())
                .short()
                .map(|usage| format!("tokens {usage}")),
        ]
        .into_iter()
        .flatten()
        .collect::<Vec<_>>()
        .join(" · ");
        let status = status.as_str();
        let stage = self.view.stage();
        let strip = stage.strip(Theme::from_env().glyphs());
        match stage {
            view::Stage::Executing => format!("{strip} · {status} [Task actions]"),
            // The way out is one click away whenever something is stuck.
            view::Stage::Blocked => format!("{strip} · {status} [Unblock]"),
            _ => format!("{strip} · {status}"),
        }
    }

    pub fn key(&mut self, key: event::KeyEvent) -> bool {
        let before = self.navigation.clone();
        let overlay_before = (
            self.help,
            self.picker.is_some(),
            self.plan_view.is_some(),
            self.plan_history.is_some(),
            self.editor.is_some(),
        );
        let keep_running = self.key_inner(key);
        if self.navigation != before
            || overlay_before
                != (
                    self.help,
                    self.picker.is_some(),
                    self.plan_view.is_some(),
                    self.plan_history.is_some(),
                    self.editor.is_some(),
                )
        {
            self.navigation_revision = self.navigation_revision.wrapping_add(1);
        }
        self.text_selection
            .invalidate_context(&self.selection_context());
        if self.selection_blocked() {
            self.text_selection = Default::default();
        }
        keep_running
    }
}
