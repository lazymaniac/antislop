//! Command palette and active-view help overlays.
mod app;
mod catalog;
mod help;
mod picker;
mod picker_layout;

use super::view::{View, agent_name, truncate};
use ratatui::{
    Frame,
    layout::Rect,
    style::Modifier,
    text::{Line, Span},
    widgets::Paragraph,
};
use unicode_width::UnicodeWidthStr;

pub use catalog::{Action, Command, ConversationItem, Kind, Picker, ProjectItem};
pub use help::Help;
pub(super) use help::wrap_hint;

#[cfg(test)]
mod tests;

#[cfg(test)]
mod app_tests;
