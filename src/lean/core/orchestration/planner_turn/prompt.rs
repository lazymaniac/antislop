use crate::lean::agent_tools::turn_inputs::{ReadFor, TurnInputs};
use crate::lean::core::orchestration::prompt_helpers::{format_messages, format_retained_history};
use crate::lean::prompts;
use crate::lean::store::RetainedHistory;
use crate::lean::tasks::{AgentSet, OptionalAgent};
use crate::lean::{Message, tasks};
use std::path::Path;

pub(super) struct PlannerPrompt<'a> {
    pub(super) project: &'a Path,
    pub(super) requirements: &'a str,
    pub(super) agents: &'a AgentSet,
    pub(super) asked: &'a [Message],
    pub(super) retained_history: &'a RetainedHistory,
    /// The task contracts of the plan to replace or correct.
    pub(super) replaced: Option<&'a str>,
    /// The approved tasks of the plan that ran, which a new plan may keep.
    pub(super) keepable: Option<&'a str>,
    pub(super) scope_context: Option<&'a str>,
    /// Single-agent policy: no on-demand consultation can run beside the
    /// planner there, so the blocking mockup-decision loop never applies.
    pub(super) single_agent: bool,
}

/// Resumed turns use the same planning rules and the current confirmed scope.
/// The introduction selects the single current variant: the first plan or a
/// draft correction; the two never mix.
pub(super) fn planner_prompt_text(context: PlannerPrompt<'_>, inputs: &mut TurnInputs) -> String {
    let mut prompt = String::new();
    prompt.push_str(&if context.replaced.is_some() {
        format!(
            prompts::template!(PLANNER_DRAFT_CORRECTION_INTRODUCTION),
            context.project.display()
        )
    } else {
        format!(
            prompts::template!(PLANNER_FIRST_PLAN_INTRODUCTION),
            context.project.display()
        )
    });
    prompt.push_str("\n\n");
    prompt.push_str(&tasks::planner_instructions());
    prompt.push_str("\n\nSESSION PHASE: planning.\n");
    match context.scope_context {
        Some(scope) => {
            prompt.push_str(prompts::PLANNER_READ_SOURCES);
            prompt.push_str(&inputs.block("Current scope and sources", scope, ReadFor::Plan));
        }
        None => {
            let confirmed_scope =
                inputs.block("Confirmed scope", context.requirements, ReadFor::Plan);
            prompt.push_str(&confirmed_scope);
        }
    }
    if !context.retained_history.messages.is_empty() {
        prompt.push('\n');
        prompt.push_str(&format_retained_history(context.retained_history, inputs));
        prompt.push('\n');
    }
    prompt.push_str(&format_messages(context.asked, inputs));
    prompt.push_str(&context.agents.plan_note());
    if context.agents.has(&OptionalAgent::Options) {
        prompt.push_str(prompts::PLANNER_OPEN_DECISIONS_GUIDANCE);
    }
    if !context.agents.prepares_plan() {
        prompt.push_str(prompts::PLANNER_WITHOUT_PREPARATION);
    }
    // Another sketch cannot be asked for beside a planner that works alone.
    if context.agents.has(&OptionalAgent::UiDesign) && !context.single_agent {
        prompt.push_str(prompts::PLANNER_MOCKUP_DECISION);
    }
    if let Some(contracts) = context.replaced {
        prompt.push_str(&format!(
            prompts::template!(PLANNER_REPLACEMENT_PLAN),
            contracts = contracts
        ));
    }
    if let Some(keepable) = context.keepable {
        prompt.push_str(keepable);
    }
    prompt.push_str(if context.replaced.is_some() {
        prompts::PLANNER_DRAFT_CORRECTION_CAPABILITIES
    } else {
        prompts::PLANNER_FIRST_PLAN_CAPABILITIES
    });
    prompt
}

#[cfg(test)]
mod tests {
    use super::*;

    const NO_HISTORY: &RetainedHistory = &RetainedHistory {
        messages: Vec::new(),
        left_out: 0,
    };

    fn context(agents: &AgentSet) -> PlannerPrompt<'_> {
        PlannerPrompt {
            project: Path::new("project"),
            requirements: "Preserve drafts",
            agents,
            asked: &[],
            retained_history: NO_HISTORY,
            replaced: None,
            keepable: None,
            scope_context: None,
            single_agent: false,
        }
    }

    fn prompt(context: PlannerPrompt<'_>) -> String {
        planner_prompt_text(context, &mut TurnInputs::default())
    }

    #[test]
    fn the_planner_learns_who_works_and_what_the_runtime_adds() {
        let all = AgentSet::default();
        for agents in OptionalAgent::SHIPPED.map(|agent| all.clone().without(&agent)) {
            let prompt = prompt(context(&agents));
            assert!(prompt.contains(&agents.plan_note()), "{agents}");
            assert_eq!(
                prompt.contains(prompts::PLANNER_OPEN_DECISIONS_GUIDANCE),
                agents.has(&OptionalAgent::Options),
                "{agents}"
            );
            assert_eq!(
                prompt.contains(prompts::PLANNER_WITHOUT_PREPARATION),
                !agents.prepares_plan(),
                "{agents}"
            );
        }
        let alone = prompt(context(&AgentSet::NONE));
        assert!(alone.contains("AGENTS OF THIS GOAL: none."));
        assert!(alone.contains(prompts::PLANNER_WITHOUT_PREPARATION));
    }

    #[test]
    fn broad_attachment_requirements_get_boundary_guidance_on_new_and_resumed_replans() {
        let requirements = "Paste clipboard images and recognize dropped files. Preserve mixed text/image drafts per conversation and recover failed sends. Retain image bytes and compact message references across restart and source removal. Deliver images to providers and expose relevant images to later task workers and reviewers. Verify the complete user journey.";
        let previous = "image-attachments: implement the TUI, daemon, persistence, providers, downstream retrieval and all regression coverage in one task.";
        let approved = "Approved storage work and retained checkpoints remain available.";
        for replaced in [None, Some(previous)] {
            let prompt = prompt(PlannerPrompt {
                requirements,
                replaced,
                keepable: Some(approved),
                ..context(&AgentSet::NONE)
            });
            assert!(prompt.contains(tasks::PLAN_DECOMPOSITION));
            assert_eq!(prompt.matches("TASK DECOMPOSITION:").count(), 1);
            let expected = [
                requirements,
                approved,
                "practical verification method matching change_kind",
                "Assign affected callers, tests, and fixtures to that first task",
                "submit_plan",
                "Keep a cohesive small change together",
                "do not count as decomposition",
                "You are the planner. Project checkout: project.",
            ];
            let variant: &[&str] = if replaced.is_some() {
                &[
                    previous,
                    "Correct or replace the current plan draft for the confirmed scope.",
                    "Submit the complete corrected draft with submit_plan.",
                    "Current draft task index (use read_task_contract for full contracts):",
                ]
            } else {
                &[
                    "Draft the first plan for the confirmed scope.",
                    "Use submit_plan when the draft covers the confirmed scope",
                ]
            };
            for text in expected.iter().chain(variant) {
                assert!(prompt.contains(text), "missing {text}");
            }
        }
    }

    #[test]
    fn only_a_chosen_ui_design_asks_the_user_about_its_sketch() {
        let sketched = AgentSet::NONE.with(OptionalAgent::UiDesign);
        let asks = |context| prompt(context).contains(prompts::PLANNER_MOCKUP_DECISION);
        assert!(asks(context(&sketched)));
        let usual = AgentSet::default();
        assert!(!asks(context(&usual)));
        assert!(!asks(PlannerPrompt {
            single_agent: true,
            ..context(&sketched)
        }));
    }

    #[test]
    fn the_mockup_decision_guidance_is_blocking_generic_and_frontends_agnostic() {
        // The guidance carries the whole loop: sketch to ask_user, wait before
        // submit_plan, accept proceeds, revise re-consults with feedback and a
        // fresh ask, no-sketch reports are never asked about, and no round
        // budget exists.
        let guidance = prompts::PLANNER_MOCKUP_DECISION;
        for rule in [
            "ask_user",
            "submit_plan",
            "unanswered",
            "accept answer lets you proceed to submit_plan",
            "consult_planning",
            "ui_design",
            "refresh true",
            "ask the user again",
            "revise rounds are never limited",
            "no sketch",
            "do not ask",
        ] {
            assert!(guidance.contains(rule), "missing {rule}");
        }
        // Genericity: no runtime, repository or framework names anywhere.
        for forbidden in [
            "antislop", "src/", ".rs", "React", "Vue", "Svelte", "Angular", "SwiftUI", "Flutter",
            "WPF", "Tkinter",
        ] {
            assert!(
                !guidance.contains(forbidden),
                "{forbidden} leaked into the guidance"
            );
        }
    }

    #[test]
    fn session_phase_emits_one_block_and_keeps_the_read_sources_sentence() {
        for scope_context in [None, Some("Original request document text.")] {
            let prompt = prompt(PlannerPrompt {
                scope_context,
                ..context(&AgentSet::default())
            });
            assert_eq!(prompt.matches("SESSION PHASE:").count(), 1);
            assert!(!prompt.contains("SESSION PHASE: planning. Scope:"));
            match scope_context {
                Some(scope) => {
                    assert!(prompt.contains(
                        "SESSION PHASE: planning.\nRead any original source documents named in the scope.\n"
                    ));
                    assert!(prompt.contains(scope));
                    assert!(!prompt.contains("Preserve drafts"));
                }
                None => {
                    assert!(prompt.contains("SESSION PHASE: planning.\n"));
                    assert!(prompt.contains("Preserve drafts"));
                }
            }
        }
    }
}
