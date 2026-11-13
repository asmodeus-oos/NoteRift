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
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

pub const FILE_EXT: &str = "noterift";
/// Extension used by pre-rebrand documents.
pub const LEGACY_FILE_EXT: &str = "micanote";
