use super::{CommandBuilder, ProviderKind, Spec};
use serde_json::Value;

/// The configured arguments, minus the ones this runtime owns. Permission and
/// sandbox switches are not among them: the CLI's own policy applies, and the
/// dialogs it shows reach the runtime. OpenCode's agent is the runtime's own.
pub(super) fn runtime_args(command: &mut CommandBuilder, spec: &Spec) {
    if spec.provider != ProviderKind::Opencode {
        command.args(&spec.args);
        return;
    }
    let mut args = spec.args.iter();
    while let Some(arg) = args.next() {
        if arg.split('=').next() == Some("--agent") {
            if !arg.contains('=') {
                args.next();
            }
        } else {
            command.arg(arg);
        }
    }
}

pub(crate) fn toml_string(text: &str) -> String {
    Value::String(text.into()).to_string()
}
