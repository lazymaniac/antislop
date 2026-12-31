use super::*;

/// The layout already owns most paths. Only a newly routed edge needs storage.
pub(super) type RoutedEdge<'a> = (&'a Edge, std::borrow::Cow<'a, [(u16, u16)]>);

mod render;
mod route;
