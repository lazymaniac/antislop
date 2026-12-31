//! The first start: nobody has said yet which agent CLI does the work, so the
//! first one that is ready here gets it.

use super::daemon::{Client, ControlRequest, Request};
use super::doctor;
use crate::Result;
use crate::config::{Change, Scope, Settings};

/// Whose choice it is.
const DOES_THE_WORK: [&str; 2] = ["orchestrator", "profile"];

/// What the first start came to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FirstStart {
    /// The user has made the choice before.
    Over,
    /// This profile does the work now.
    Chose(&'static str),
    /// No agent CLI can work here.
    NothingFound,
}

pub(in crate::lean) fn first_start(client: &Client) -> Result<FirstStart> {
    let reply = client.call(&Request::Control(ControlRequest::GetSettings))?;
    let settings: Settings = serde_json::from_value(reply)?;
    if settings.sets(Scope::Shared, &DOES_THE_WORK.map(str::to_owned)) {
        return Ok(FirstStart::Over);
    }
    let Some(name) = doctor::first_ready(&settings.config()?) else {
        return Ok(FirstStart::NothingFound);
    };
    client.call(&Request::Control(ControlRequest::ChangeSettings {
        scope: Scope::Shared,
        changes: vec![Change::set(&DOES_THE_WORK, name)],
    }))?;
    Ok(FirstStart::Chose(name))
}
