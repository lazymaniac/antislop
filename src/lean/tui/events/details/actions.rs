use super::super::super::*;
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

mod navigation;

impl App {
    pub(super) fn details_primary_key(&mut self, key: KeyEvent, plain: bool) -> bool {
        if self.details_close_or_search(key) {
            return true;
        }
        if (plain && self.details_comment_status(key)) || self.details_overview_key(key, plain) {
            return true;
        }
        if plain && key.code == KeyCode::Char('u') {
            let target = self.details.as_ref().map(|details| details.key.clone());
            if let Some(target) = target {
                if target == "conversation" {
                    self.open_unblock(Some(crate::lean::tui::ORCHESTRATOR.into()));
                } else if let Some((_, task)) = target
                    .split_once(':')
                    .filter(|(role, _)| matches!(*role, "worker" | "reviewer"))
                {
                    self.open_unblock(Some(task.into()));
                } else {
                    self.open_unblock(Some(target));
                }
            }
            return true;
        }
        if self.details_completion_key(key, plain) {
            return true;
        }
        let missing = match key.code {
            KeyCode::Char('L' | 'T' | 'm') => true,
            KeyCode::Char('e') => !self
                .details
                .as_ref()
                .is_some_and(|details| details.dashboard_visible()),
            KeyCode::Char('v') => self
                .details
                .as_ref()
                .is_none_or(|details| !details.key.contains(':')),
            _ => false,
        };
        if plain && missing {
            self.notice = Some("✗ that is not available on this view".into());
            return true;
        }
        if plain && key.code == KeyCode::Char('c') {
            self.details_open_comment();
            return true;
        }
        false
    }

    fn details_completion_key(&mut self, key: KeyEvent, plain: bool) -> bool {
        if !self
            .details
            .as_ref()
            .is_some_and(|details| details.key == "conversation")
        {
            return false;
        }
        if plain && let KeyCode::Char(action @ '1'..='3') = key.code {
            return self.session_action_shortcut((action as usize) - ('1' as usize));
        }
        let retry = key.code == KeyCode::Enter
            || (key.code == KeyCode::Char('r') && key.modifiers.contains(KeyModifiers::ALT));
        if !self.workbench_completion_holds_retry_keys() || !retry {
            return false;
        }
        let Some(head) = self.decision_queue().into_iter().next() else {
            return false;
        };
        let option = self.head_option(&head);
        self.route_completion_retry(&head.id, option, key)
    }

    pub(in crate::lean::tui) fn close_workbench(&mut self) {
        let tab = self.navigation.presentation().tab;
        if let Some(details) = &mut self.details {
            details.save_current_tab();
            details.workbench_memory.insert(
                (details.key.clone(), tab),
                (details.scroll, details.query.clone()),
            );
            self.workbench_memory
                .extend(details.workbench_memory.clone());
            self.details_scroll_memory
                .extend(details.scroll_memory.clone());
            self.details_query_memory
                .extend(details.query_memory.clone());
        }
        self.remember_workbench();
        self.details = None;
        self.navigation.screen = Screen::Graph;
        self.set_focus(Focus::Graph);
    }

    fn details_close_or_search(&mut self, key: KeyEvent) -> bool {
        let Some(details) = &mut self.details else {
            return false;
        };
        match key.code {
            KeyCode::Esc => {
                self.close_workbench();
                true
            }
            KeyCode::Char('/')
                if !key
                    .modifiers
                    .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT)
                    && (details.on_tab(WorkbenchTab::Conversation)
                        || !details.overview()
                        || details.is_workbench_summary()
                        || details.dashboard_visible()) =>
            {
                details.searching = true;
                details.follow = false;
                details.query.clear();
                details.scroll = 0;
                self.release_question();
                true
            }
            _ => false,
        }
    }

    fn details_overview_key(&mut self, key: KeyEvent, plain: bool) -> bool {
        self.details_resume_round(key, plain)
            || self.details_retry_native(key, plain)
            || self.details_start_composer(key, plain)
            || self.details_toggle_info(key, plain)
    }

    fn details_resume_round(&mut self, key: KeyEvent, plain: bool) -> bool {
        let Some(details) = &mut self.details else {
            return false;
        };
        if key.code != KeyCode::Char('L') || !details.overview() || !plain {
            return false;
        }
        if details.selected_round.is_none() {
            self.notice = Some("✗ select an earlier round with , before resuming it".into());
        } else {
            details.resume_round = true;
        }
        true
    }

    fn details_retry_native(&mut self, key: KeyEvent, plain: bool) -> bool {
        let Some(details) = &self.details else {
            return false;
        };
        if key.code != KeyCode::Char('T') || !details.overview() || !plain {
            return false;
        }
        self.native_retry();
        true
    }

    fn details_start_composer(&mut self, key: KeyEvent, plain: bool) -> bool {
        let Some(details) = &mut self.details else {
            return false;
        };
        if key.code != KeyCode::Char('i') || !details.overview() || !plain {
            return false;
        }
        if details.key == "conversation"
            || details.selected_round.is_some()
            || (details.task_id().is_some() && details.task_uuid.is_none())
        {
            return false;
        }
        details.editing = true;
        let key = details.composer_key();
        details.drafts.borrow_mut().entry(key).or_default();
        self.enter_composer();
        self.rearm_dismissed_decision();
        true
    }

    fn details_toggle_info(&mut self, key: KeyEvent, plain: bool) -> bool {
        let Some(details) = &mut self.details else {
            return false;
        };
        // The conversation has no session to swap its information for.
        let session = details.key != "conversation";
        if key.code != KeyCode::Char('m')
            || !details.overview()
            || details.is_workbench_summary()
            || !plain
            || details.split
            || !session
        {
            return false;
        }
        details.show_info = !details.show_info;
        details.scroll = 0;
        details.follow = !details.show_info;
        true
    }

    fn details_open_comment(&mut self) {
        if let Some(details) = &self.details {
            let target = match (details.selected_check(), details.task_id()) {
                (Some(check), Some(task)) => format!("check:{task}:{check}"),
                _ => details.key.clone(),
            };
            self.open_comment_editor(target);
        }
    }

    fn details_comment_status(&mut self, key: KeyEvent) -> bool {
        let KeyCode::Char(ch @ ('r' | 'd')) = key.code else {
            return false;
        };
        let Some(details) = &self.details else {
            return false;
        };
        let Some(comment) = details.selected_comment(&self.view) else {
            self.notice = Some("✗ no comment is selected".into());
            return true;
        };
        let open = self
            .view
            .comments
            .get(&comment)
            .is_some_and(|item| item.status == "open");
        let status = match ch {
            'd' => "deleted",
            _ if open => "resolved",
            _ => "open",
        };
        self.set_comment(comment, status);
        true
    }
}

#[cfg(test)]
mod workbench_memory_tests {
    use super::*;
    use crate::lean::tui::WorkbenchTab;
    use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

    #[test]
    fn closing_details_persists_each_workbench_tab_state() {
        let mut app = App::test_app();
        app.details = Some(Details::new("worker:t1".into()));
        let details = app.details.as_mut().unwrap();
        details.workbench_memory.insert(
            ("worker:t1".into(), WorkbenchTab::Summary),
            (3, "summary query".into()),
        );
        details.workbench_memory.insert(
            ("worker:t1".into(), WorkbenchTab::Conversation),
            (8, "conversation query".into()),
        );
        details.scroll = 13;
        details.query = "diff query".into();
        app.navigation
            .update_presentation(|presentation| presentation.tab = WorkbenchTab::Diff);

        assert!(app.details_close_or_search(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE)));
        assert!(app.details.is_none());
        for (tab, expected) in [
            (WorkbenchTab::Diff, (13, "diff query")),
            (WorkbenchTab::Summary, (3, "summary query")),
            (WorkbenchTab::Conversation, (8, "conversation query")),
        ] {
            assert_eq!(
                app.workbench_memory.get(&("worker:t1".into(), tab)),
                Some(&(expected.0, expected.1.into()))
            );
        }
    }
}
