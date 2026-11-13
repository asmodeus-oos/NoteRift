//! NoteRift core: document model, piece table, exporters and design tokens.
//! Deliberately free of any Windows/UI dependency so it can be unit-tested headless.

pub mod color;
pub mod doc;
pub mod json;
pub mod md;
pub mod pdf;
p