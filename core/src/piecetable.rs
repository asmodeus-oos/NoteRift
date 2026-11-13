//! A piece table: the text storage behind every paragraph.
//!
//! Text is never rewritten in place. New text is appended to an `add` buffer and
//! the document is described by a list of `(source, start, len)` pieces. Typing
//! into the middle of a long note therefore costs one buffer append plus a small
//! vector splice instead of re-copying the paragraph.

use std::ops::Range;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Piece {
    add: bool,
    start: usize,
    len: usize,
}

#[derive(Clone, Debug, Default)]
pub struct PieceTable {
    orig: String,
    add: String,
    pieces: Vec<Piece>,
    len: usize,
}

impl PieceTable {
    pub fn new(text: &str) -> Self {
        let mut pt = Self::default();
        pt.orig.push_str(text);
        if !text.is_empty() {
            pt.pieces.push(Piece {
                add: false,
                start: 0,
                len: text.len(),
            });
            pt.len = text.len();
        }
        pt
    }

    pub fn len(&self) -> usize {
        self.len
    }

    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    /// Number of bytes that have ever been appended (diagnostics + tests).
    pub fn add_len(&self) -> usize {
        self.add.len()
    }

    /// Bytes retained by this table, including text that is no longer visible.
    ///
    /// Cloning a table copies both buffers, so undo snapshots are far larger
    /// than `len()` suggests — the undo budget must use this number.
    pub fn storage_bytes(&self) -> usize {
        self.orig.len()
            + self.add.len()
            + self.pieces.capacity() * std::mem::size_of::<Piece>()
    }

    /// Locate a byte offset, returning the piece index and the offset inside it.
    fn locate(&self, off: usize) -> (usize, usize) {
        let mut acc = 0usize;
        for (i, p) in self.pieces.iter().enumerate() {
            if off <= acc + p.len {
                return (i, off - acc);
            }
            acc += p.len;
        }
        (self.pieces.len(), 0)
    }

    pub fn insert(&mut self, off: usize, text: &str) {
        if text.is_empty() {
            return;
        }
        let off = off.min(self.len);
        let add_start = self.add.len();
        self.add.push_str(text);
        let np = Piece {
            add: true,
            start: add_start,
            len: text.len(),
        };
        let (idx, local) = self.locate(off);
        if idx >= self.pieces