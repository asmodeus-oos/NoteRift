//! NoteRift core: document model, piece table, exporters and design tokens.
//! Deliberately free of any Windows/UI dependency so it can be unit-tested headless.

pub mod color;
pub mod doc;
pub mod json;
pub mod md;
pub mod pdf;
pub mod piecetable;
pub mod theme;
pub mod ttf;

pub use color::Rgba;
pub use doc::{Block, Doc, Fmt, LineHeight, ListKind, Para, Pos, Sel, Span};

use std::time::{SystemTime, UNIX_EPOCH};

pub fn now_unix() -> i64 {
    SystemTime::n