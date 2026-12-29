use super::*;

pub(super) fn route(context: &Context<'_>, request: TerminalRequest) -> Result<Value> {
    use TerminalRequest::*;
    let core = context.core;
    Ok(match request {
        TerminalOpen {
            conversation,
            role,
            columns,
            rows,
            retry,
        } => {
            context.check_conversation(&conversation)?;
            json!(core.terminal_open(&conversation, &role, columns, rows, retry)?)
        }
        TerminalRead {
            conversation,
            role,
            handle,
            after,
        } => {
            context.check_conversation(&conversation)?;
            json!(core.terminal_read(&conversation, &role, &handle, after)?)
        }
        TerminalInput {
            conversation,
            role,
            handle,
            sequence,
            input,
        } => {
            context.check_conversation(&conversation)?;
            json!(core.terminal_input(&conversation, &role, &handle, sequence, input)?)
        }
        TerminalResize {
            conversation,
            role,
            handle,
            columns,
            rows,
        } => {
            context.check_conversation(&conversation)?;
            json!(core.terminal_resize(&conversation, &role, &handle, columns, rows)?)
        }
        TerminalDetach {
            conversation,
            role,
            handle,
        } => {
            context.check_conversation(&conversation)?;
            json!(core.terminal_detach(&conversation, &role, &handle)?)
        }
    })
}
