//! The rows of the review screen, whose clicks mean a `Hit`.

use super::super::super::review::Hit;
use super::super::rows;
pub(in crate::lean::tui::render) use rows::count;
pub(super) use rows::{Scroll, grouped};

pub(super) type Row = rows::Row<Hit>;
pub(super) type Rows = rows::Rows<Hit>;
