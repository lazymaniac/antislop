//! Read-only Workbench summary projections built from the existing view.
//! Completion actions remain owned by the existing session-action commands.

use super::{TranscriptCard, view};

#[derive(Debug, Clone, PartialEq)]
pub enum Summary {
    Completion(Completion),
    Empty,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Completion {
    pub branch: Option<String>,
    pub summary: String,
    pub actions: Vec<view::CompletionActionState>,
    pub selected: usize,
    pub latest_result: Option<String>,
}

pub fn project(view: &view::View, key: &str) -> Summary {
    if key == "conversation" {
        return view
            .active_completion()
            .and_then(|card| {
                if let TranscriptCard::Completion {
                    branch,
                    summary,
                    actions,
                    selected,
                    latest_result,
                    ..
                } = card
                {
                    Some(Summary::Completion(Completion {
                        branch: branch.clone(),
                        summary: summary.clone(),
                        actions: actions.clone(),
                        selected: *selected,
                        latest_result: latest_result.clone(),
                    }))
                } else {
                    None
                }
            })
            .unwrap_or(Summary::Empty);
    }
    Summary::Empty
}

/// Compare borrowed inputs before cloning or wrapping potentially large text.
pub(in crate::lean::tui) fn unchanged(summary: &Summary, view: &view::View, key: &str) -> bool {
    if key == "conversation" {
        let card = view.active_completion();
        return match (summary, card) {
            (Summary::Empty, None) => true,
            (
                Summary::Completion(old),
                Some(TranscriptCard::Completion {
                    branch,
                    summary,
                    actions,
                    selected,
                    latest_result,
                    ..
                }),
            ) => {
                &old.branch == branch
                    && &old.summary == summary
                    && &old.actions == actions
                    && old.selected == *selected
                    && &old.latest_result == latest_result
            }
            _ => false,
        };
    }
    matches!(summary, Summary::Empty)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lean::daemon::{SessionActionKind, SessionActionResult};

    #[test]
    fn completion_projection_keeps_branch_summary_actions_and_real_result_state() {
        let mut view = view::View::default();
        view.cards.push(TranscriptCard::Completion {
            sent_at: None,
            seq: 8,
            branch: Some("feature/session".into()),
            summary: "Delivered result".into(),
            actions: [
                SessionActionKind::ContinueWork,
                SessionActionKind::CreatePr,
                SessionActionKind::MergeWithMain,
            ]
            .into_iter()
            .map(|kind| view::CompletionActionState {
                kind,
                result: (kind == SessionActionKind::CreatePr).then_some(
                    SessionActionResult::Failed {
                        details: "gh raw error".into(),
                    },
                ),
            })
            .collect(),
            selected: 1,
            latest_result: Some("Failed: gh raw error".into()),
        });
        let Summary::Completion(projected) = project(&view, "conversation") else {
            panic!("expected completion summary");
        };
        assert_eq!(projected.branch.as_deref(), Some("feature/session"));
        assert_eq!(projected.summary, "Delivered result");
        assert_eq!(projected.selected, 1);
        assert_eq!(
            projected.latest_result.as_deref(),
            Some("Failed: gh raw error")
        );
        assert_eq!(
            projected
                .actions
                .iter()
                .find(|action| action.kind == SessionActionKind::CreatePr)
                .expect("create_pr stays an action")
                .result,
            Some(SessionActionResult::Failed {
                details: "gh raw error".into()
            })
        );
    }
}
