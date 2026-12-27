use super::*;
pub(super) fn add_to_total(view: &mut View, ended: Agent, failed: bool) {
    let total = view.agents.entry(CODE_CHECKS.into()).or_default();
    add_usage(total, &ended);
    if !ended.provider.is_empty() {
        total.provider = ended.provider;
        total.model = ended.model;
        total.effort = ended.effort;
    }
    if failed || total.activity.is_empty() {
        total.activity = ended.activity;
    }
}

fn add_usage(total: &mut Agent, ended: &Agent) {
    total.turns += ended.turns;
    total.busy_ms += ended.busy_ms;
    total.last_ms = ended.last_ms.or(total.last_ms);
    total.reported += ended.reported;
    total.tokens_in = add_reported(total.tokens_in, ended.tokens_in);
    total.tokens_out = add_reported(total.tokens_out, ended.tokens_out);
    total.estimated += ended.estimated;
    total.estimated_in += ended.estimated_in;
    total.estimated_out += ended.estimated_out;
}
fn add_reported(total: Option<u64>, ended: Option<u64>) -> Option<u64> {
    match (total, ended) {
        (Some(total), Some(ended)) => Some(total + ended),
        (total, ended) => total.or(ended),
    }
}
