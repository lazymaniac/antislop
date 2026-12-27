use super::*;
use super::{relies_on_live_cli, role_introduction};
use crate::lean::prompt_context::SessionStart;

/// Sections whose body is stable per conversation or task; a resumed session
/// may skip them when it already received the identical rendering. Dynamic
/// sections are excluded because identical bodies can encode different input.
const REPEATED_IDENTITY_SECTIONS: [&str; 4] = [
    prompts::REVIEW_ONLY_LABEL,
    prompts::READ_ONLY_COORDINATION_LABEL,
    prompts::EXECUTION_MODE_LABEL,
    prompts::ALLOCATION_LABEL,
];

/// A resumed session that predates this daemon start gets the one-line
/// restart notice in its Assignment instead of a full re-paste.
pub(super) fn session_context(
    core: &Core,
    state: &TurnState<'_>,
    switched: bool,
) -> Result<SessionContext> {
    let restarted = state.resume.is_some() && role_introduction(core, state)?;
    // Whether the CLI asked has the conversation.
    let continued = state.resume.is_some() || relies_on_live_cli(core, state)?;
    Ok(SessionContext {
        start: if continued {
            SessionStart::Resumed
        } else {
            SessionStart::Initial
        },
        restarted,
        // A CLI that continues was not cut off and has the earlier messages.
        switched: switched && !continued,
    })
}

pub(super) fn render_prompt(
    core: &Core,
    state: &TurnState<'_>,
    mut context: PromptContext,
    inputs: &mut TurnInputs,
) -> Result<String> {
    let required = inputs.required_read_instructions();
    // Required reads gate completion, so a turn with unread inputs always
    // shows its full prompt; only settled turns may skip repeated sections.
    if required.is_empty()
        && let Some(session) = state.resume.as_deref()
        && let Some(seen) = core
            .store
            .prompt_section_hashes(state.conversation, session)?
    {
        context.retain_undelivered(&seen, &REPEATED_IDENTITY_SECTIONS);
    }
    context.prepend_required_inputs(required);
    let text = context.render();
    core.store.append_event(state.conversation, Some(&state.turn.id), state.turn.plan_id.as_deref(), "prompt_sections", &json!({"body_bytes":text.len(),"sections":context.bytes(),"section_hashes":context.section_hashes(),"measurement":"UTF-8 prompt body bytes; excludes footer, provider context and tokens"}))?;
    Ok(text)
}
