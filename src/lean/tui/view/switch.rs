use super::{clean, clean_line};
use crate::lean::local_time::local_datetime;
use crate::lean::native::blocks::BlockCause;
use serde_json::Value;

pub(in crate::lean) fn profile_label(profile: Option<&str>, provider: &str) -> String {
    let provider = clean_line(provider);
    match profile
        .map(clean_line)
        .filter(|profile| !profile.is_empty())
    {
        Some(profile) if provider.is_empty() => profile,
        Some(profile) => format!("{profile} ({provider})"),
        None => provider,
    }
}

pub(in crate::lean) struct AgentSwitch {
    from: String,
    to: String,
    cause: String,
    resets_at: Option<String>,
    reason: String,
}

impl AgentSwitch {
    pub(in crate::lean) fn read(payload: &Value) -> Self {
        let text = |field: &str| payload[field].as_str().unwrap_or_default();
        let agent = |side: &str| {
            profile_label(
                payload[format!("{side}_profile")].as_str(),
                text(&format!("{side}_provider")),
            )
        };
        Self {
            from: agent("from"),
            to: agent("to"),
            cause: cause_words(text("cause")),
            resets_at: payload["resets_at_ms"].as_i64().and_then(local_datetime),
            reason: clean(text("reason")),
        }
    }

    pub(in crate::lean) fn card(&self, agent: &str) -> String {
        let mut text = format!(
            "{agent}: {} → {}\nCause: {}",
            self.from, self.to, self.cause
        );
        if let Some(resets_at) = &self.resets_at {
            text.push_str(&format!("\nResets: {resets_at}"));
        }
        if !self.reason.is_empty() {
            text.push_str(&format!("\nReason: {}", self.reason));
        }
        text
    }

    pub(in crate::lean) fn line(&self, at_ms: Option<i64>) -> String {
        let mut line = format!("switched {} → {}: {}", self.from, self.to, self.cause);
        if let Some(at) = at_ms.filter(|ms| *ms > 0).and_then(local_datetime) {
            line.push_str(&format!(" · at {at}"));
        }
        if let Some(resets_at) = &self.resets_at {
            line.push_str(&format!(" · resets {resets_at}"));
        }
        let reason = clean_line(&self.reason);
        if !reason.is_empty() {
            line.push_str(&format!(" · {reason}"));
        }
        line
    }
}

fn cause_words(name: &str) -> String {
    match BlockCause::parse(name) {
        Some(BlockCause::Quota) => "usage limit reached",
        Some(BlockCause::Login) => "login required",
        Some(BlockCause::CliMissing) => "CLI not installed",
        Some(BlockCause::StartFailed) => "CLI failed to start",
        Some(BlockCause::Unavailable) => "provider unavailable",
        None => return clean_line(name),
    }
    .to_owned()
}
