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
        if idx >= self.pieces.len() {
            self.pieces.push(np);
        } else if local == 0 {
            self.pieces.insert(idx, np);
        } else {
            let p = self.pieces[idx];
            if local == p.len {
                self.pieces.insert(idx + 1, np);
            } else {
                self.pieces[idx].len = local;
                self.pieces.insert(
                    idx + 1,
                    Piece {
                        add: p.add,
                        start: p.start + local,
                        len: p.len - local,
                    },
                );
                self.pieces.insert(idx + 1, np);
            }
        }
        self.len += text.len();
        self.coalesce();
    }

    pub fn remove(&mut self, range: Range<usize>) {
        let start = range.start.min(self.len);
        let end = range.end.min(self.len);
        if start >= end {
            return;
        }
        let mut out: Vec<Piece> = Vec::with_capacity(self.pieces.len() + 1);
        let mut acc = 0usize;
        for p in self.pieces.iter().copied() {
            let p_start = acc;
            let p_end = acc + p.len;
            acc = p_end;
            if p_end <= start || p_start >= end {
                out.push(p);
                continue;
            }
            if p_start < start {
                out.push(Piece {
                    len: start - p_start,
                    ..p
                });
            }
            if p_end > end {
                out.push(Piece {
                    start: p.start + (end - p_start),
                    len: p_end - end,
                    ..p
                });
            }
        }
        self.pieces = out;
        self.len -= end - start;
        self.coalesce();
    }

    fn coalesce(&mut self) {
        let mut out: Vec<Piece> = Vec::with_capacity(self.pieces.len());
        for p in self.pieces.drain(..) {
            if p.len == 0 {
                continue;
            }
            if let Some(last) = out.last_mut() {
                if last.add == p.add && last.start + last.len == p.start {
                    last.len += p.len;
                    continue;
                }
            }
            out.push(p);
        }
        self.pieces = out;
    }

    pub fn to_string(&self) -> String {
        let mut s = String::with_capacity(self.len);
        for p in &self.pieces {
            let src = if p.add { &self.add } else { &self.orig };
            s.push_str(&src[p.start..p.start + p.len]);
        }
        s
    }

    pub fn slice(&self, start: usize, end: usize) -> String {
        let start = start.min(self.len);
        let end = end.min(self.len);
        if start >= end {
            return String::new();
        }
        let mut out = String::with_capacity(end - start);
        let mut acc = 0usize;
        for p in &self.pieces {
            let s = acc;
            let e = acc + p.len;
            acc = e;
            if e <= start || s >= end {
                continue;
            }
            let from = start.max(s) - s;
            let to = end.min(e) - s;
            let src = if p.add { &self.add } else { &self.orig };
            out.push_str(&src[p.start + from..p.start + to]);
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn insert_middle_delete_and_read() {
        let mut pt = PieceTable::new("Hello world");
        pt.insert(5, ",");
        assert_eq!(pt.to_string(), "Hello, world");
        pt.insert(12, "!");
        assert_eq!(pt.to_string(), "Hello, world!");
        pt.remove(0..6);
        assert_eq!(pt.to_string(), " world!");
        pt.remove(6..7);
        assert_eq!(pt.to_string(), " world");
        pt.insert(0, "brave");
        assert_eq!(pt.to_string(), "brave world");
        assert_eq!(pt.len(), 11);
        assert_eq!(pt.slice(6, 11), "world");
    }

    #[test]
    fn delete_everything_then_type() {
        let mut pt = PieceTable::new("abcdef");
        pt.remove(0..6);
        assert_eq!(pt.to_string(), "");
        assert!(pt.is_empty());
        pt.insert(0, "new");
        assert_eq!(pt.to_string(), "new");
    }

    #[test]
    fn many_edits_keep_order() {
        let mut pt = PieceTable::new("0123456789");
        for i in 0..50 {
            pt.insert(i * 2, "*");
        }
        let s = pt.to_string();
        assert_eq!(s.matches('*').count(), 50);
        assert_eq!(s.len(), 60);
        // digits remain in order
        let digits: String = s.chars().filter(|c| c.is_ascii_digit()).collect();
        assert_eq!(digits, "0123456789");
    }

    #[test]
    fn utf8_roundtrip() {
        let mut pt = PieceTable::new("héllo — 世界");
        let mid = "héllo ".len();
        pt.insert(mid, "wide ");
        assert_eq!(pt.to_string(), "héllo wide — 世界");
        pt.remove(0..mid);
        assert_eq!(pt.to_string(), "wide — 世界");
    }
}
