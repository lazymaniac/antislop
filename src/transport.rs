//! Bounded JSON transport with duplicate-key rejection and chunked messages.

mod frame;
mod json;

pub use frame::{MAX_FRAME, read, write};
pub use json::decode;

/// Absolute body ceiling for the lean MCP gateway. This is separate from
/// [`MAX_FRAME`]: the daemon's 4 MiB frames chunk large JSON messages, but
/// they do not make an arbitrarily large MCP body transportable.
pub const MCP_BODY: usize = 64 * 1024 * 1024;

#[cfg(test)]
#[path = "transport/tests.rs"]
mod tests;
