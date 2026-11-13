//! Document model: paragraphs -> formatting spans + block attributes.
//!
//! * Text lives in a [`PieceTable`] per paragraph (fast edits on long notes).
//! * Formatting is a partition of the paragraph's bytes into [`Span`]s, so a
//!   paragraph always has exactly one span per byte range and spans are merged
//!   whenever neighbouring spans carry identical formatting.
//! * A "run" for rendering is derived on demand from span boundaries.

use crate::color::Rgba;
use crate::piecetable::PieceTable;
use serde::{Deserialize, Serialize};

fn is_false(b: &bool) -> bool {
    !*b
}
fn is_none<T>(v: &Option<T>) -> bool {
    v.is_none()
}

/// Inline character formatting. `None` means "inherit document default".
#[derive(Clone, Debug, PartialEq, Default, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Fmt {
    #[serde(skip_serializing_if = "is_false")]
    pub bold: bool,
    #[serde(skip_serializing_if = "is_false")]
    pub italic: bool,
    #[serde(skip_serializing_if = "is_false")]
    pub underline: bool,
    #[serde(skip_serializing_if = "is_false")]
    pub strike: bool,
    #[serde(skip_serializing_if = "is_none")]
    pub font: Option<String>,
    #[serde(skip_serializing_if = "is_none")]
    pub size: Option<f32>,
    #[serde(skip_serializing_if = "is_none")]
    pub color: Option<Rgba>,
    #[serde(skip_serializing_if = "is_none")]
    pub highlight: Option<Rgba>,
}

impl Fmt {
    pub fn is_plain(&self) -> bool {
        *self == Fmt::default()
    }
    pub fn with_bold(mut self, v: bool) -> Self {
        self.bold = v;
        self
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Span {
    pub start: usize,
    pub end: usize,
    #[serde(flatten)]
    pub fmt: Fmt,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, Serialize, Deserialize, Hash)]
#[serde(rename_all = "camelCase")]
pub enum ListKind {
    #[default]
    None,
    Bullet,
    Number,
    Task,
}

impl ListKind {
    pub fn is_list(self) -> bool {
        !matches!(self, ListKind::None)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, Serialize, Deserialize, Hash)]
pub enum LineHeight {
    #[default]
    #[serde(rename = "1.0", alias = "single")]
    P10,
    #[serde(rename = "0.8", alias = "point8")]
    P08,
    #[serde(rename = "1.25")]
    P125,
    #[serde(rename = "1.5", alias = "oneFive")]
    P15,
    #[serde(rename = "1.75")]
    P175,
    #[serde(rename = "2.0", alias = "double")]
    P20,
    #[serde(rename = "2.25")]
    P225,
    #[serde(rename = "2.5")]
    P25,
    /// Legacy 1.15 setting from older files.
    #[serde(rename = "1.15", alias = "oneFifteen")]
    P115,
}

impl LineHeight {
    pub fn mult(self) -> f32 {
        match self {
            LineHeight::P08 => 0.8,
            LineHeight::P10 => 1.0,
            LineHeight::P115 => 1.15,
            LineHeight::P125 => 1.25,
            LineHeight::P15 => 1.5,
            LineHeight::P175 => 1.75,
            LineHeight::P20 => 2.0,
            LineHeight::P225 => 2.25,
            LineHeight::P25 => 2.5,
        }
    }
    pub fn label(self) -> &'static str {
        match self {
            LineHeight::P08 => "0.8",
            LineHeight::P10 => "1.0",
            LineHeight::P115 => "1.15",
            LineHeight::P125 => "1.25",
            LineHeight::P15 => "1.5",
            LineHeight::P175 => "1.75",
            LineHeight::P20 => "2.0",
            LineHeight::P225 => "2.25",
            LineHeight::P25 => "2.5",
        }
    }
    /// Spacing presets offered in the toolbar menu.
    pub const ALL: [LineHeight; 8] = [
        LineHeight::P08,
        LineHeight::P10,
        LineHeight::P125,
        LineHeight::P15,
        LineHeight::P175,
        LineHeight::P20,
        LineHeight::P225,
        LineHeight::P25,
    ];
}

#[derive(Clone, Copy, Debug, PartialEq, Default, Serialize, Deserialize, Hash)]
#[serde(default, rename_all = "camelCase")]
pub struct Block {
    pub list: ListKind,
    pub indent: u8,
    pub line_height: LineHeight,
    pub checked: bool,
}

#[derive(Clone, Debug)]
pub struct Para {
    pub text: PieceTable,
    pub spans: Vec<Span>,
    pub block: Block,
}

impl Para {
    pub fn new(text: &str) -> Self {
        let mut p = Para {
            text: PieceTable::new(text),
            spans: Vec::new(),
            block: Block::default(),
        };
        if !text.is_empty() {
            p.spans.push(Span {
                start: 0,
                end: text.len(),
                fmt: Fmt::default(),
            });
        }
        p
    }

    pub fn with_fmt(text: &str, fmt: Fmt) -> Self {
        let mut p = Para::new(text);
        for s in &mut p.spans {
            s.fmt = fmt.clone();
        }
        p
    }

    pub fn str(&self) -> String {
        self.text.to_string()
    }

    pub fn byte_len(&self) -> usize {
        self.text.len()
    }

    pub fn char_len(&self) -> usize {
        self.text.to_string().chars().count()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Default, Hash)]
pub struct Pos {
    pub para: usize,
    pub off: usize,
}

impl Pos {
    pub fn new(para: usize, off: usize) -> Self {
        Self { para, off }
    }
}

/// Anchor + caret. `anchor == caret` means "no selection".
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct Sel {
    pub anchor: Pos,
    pub caret: Pos,
}

impl Sel {
    pub fn collapsed(p: Pos) -> Self {
        Self {
            anchor: p,
            caret: p,
        }
    }
    pub fn is_collapsed(&self) -> bool {
        self.anchor == self.caret
    }
    pub fn ordered(&self) -> (Pos, Pos) {
        if self.anchor <= self.caret {
            (self.anchor, self.caret)
        } else {
            (self.caret, self.anchor)
        }
    }
    pub fn start(&self) -> Pos {
        self.ordered().0
    }
    pub fn end(&self) -> Pos {
        self.ordered().1
    }
}

#[derive(Clone, Debug)]
pub struct Doc {
    pub paras: Vec<Para>,
    pub default_font: String,
    pub default_size: f32,
    pub title: String,
    pub created_at: i64,
    pub updated_at: i64,
    /// Bumped on every mutation; the renderer uses it to invalidate caches.
    pub version: u64,
}

impl Doc {
    pub fn new(font: &str, size: f32) -> Self {
        Self {
            paras: vec![Para::new("")],
            default_font: font.to_string(),
            default_size: size,
            title: "Untitled note".into(),
            created_at: 0,
            updated_at: 0,
            version: 1,
        }
    }

    pub fn default_fmt(&self) -> Fmt {
        Fmt {
            font: Some(self.default_font.clone()),
            size: Some(self.default_size),
            ..Default::default()
        }
    }

    pub fn para_count(&self) -> usize {
        self.paras.len()
    }

    pub fn para_len(&self, i: usize) -> usize {
        self.paras[i].text.len()
    }

    pub fn clamp_pos(&self, p: Pos) -> Pos {
        let para = p.para.min(self.paras.len().saturating_sub(1));
        let mut off = p.off.min(self.paras[para].text.len());
        let s = self.paras[para].str();
        while off > 0 && !s.is_char_boundary(off) {
            off -= 1;
        }
        Pos { para, off }
    }

    pub fn end_pos(&self) -> Pos {
        let i = self.paras.len() - 1;
        Pos::new(i, self.paras[i].text.len())
    }

    pub fn plain_text(&self) -> String {
        let mut s = String::new();
        for (i, p) in self.paras.iter().enumerate() {
            if i > 0 {
                s.push('\n');
            }
            s.push_str(&p.text.to_string());
        }
        s
    }

    /// Rough heap footprint of a clone of this document.
    ///
    /// Used by the undo stack to keep history inside a byte budget: piece
    /// tables keep their original buffer forever, so `plain_text().len()`
    /// badly understates what a snapshot costs.
    pub fn memory_bytes(&self) -> usize {
        let spans: usize = self.paras.iter().map(|p| p.spans.capacity() * std::mem::size_of::<Span>()).sum();
        let text: usize = self.paras.iter().map(|p| p.text.storage_bytes()).sum();
        text + spans
            + self.paras.capacity() * std::mem::size_of::<Para>()
            + self.default_font.capacity()
            + self.title.capacity()
            + 128
    }

    pub fn char_count(&self) -> usize {
        self.paras
            .iter()
            .map(|p| p.text.to_string().chars().filter(|c| *c != '\n').count())
            .sum()
    }

    pub fn word_count(&self) -> usize {
        let mut n = 0;
        let mut in_word = false;
        for c in self.plain_text().chars() {
            if is_word_char(c) {
                if !in_word {
                    n += 1;
                    in_word = true;
                }
            } else {
                in_word = false;
            }
        }
        n
    }

    /// 1-based line/column (lines are paragraphs) for the status bar.
    pub fn line_col(&self, p: Pos) -> (usize, usize) {
        let p = self.clamp_pos(p);
        let col = self.paras[p.para].text.slice(0, p.off).chars().count() + 1;
        (p.para + 1, col)
    }

    // ----------------------------------------------------------------- spans

    pub fn typing_fmt(&self, at: Pos) -> Fmt {
        let at = self.clamp_pos(at);
        let p = &self.paras[at.para];
        if !p.spans.is_empty() {
            if at.off == 0 {
                return p.spans[0].fmt.clone();
            }
            for s in &p.spans {
                if at.off > s.start && at.off <= s.end {
                    return s.fmt.clone();
                }
            }
            return p.spans.last().unwrap().fmt.clone();
        }
        // Empty paragraph: inherit the formatting of the previous paragraph's tail.
        if at.para > 0 {
            if let Some(s) = self.paras[at.para - 1].spans.last() {
                return s.fmt.clone();
            }
        }
        self.default_fmt()
    }

    pub fn fmt_at(&self, at: Pos) -> Fmt {
        let at = self.clamp_pos(at);
        let p = &self.paras[at.para];
        if p.spans.is_empty() {
            return self.typing_fmt(at);
        }
        for s in &p.spans {
            if at.off >= s.start && at.off < s.end {
                return s.fmt.clone();
            }
        }
        p.spans.last().unwrap().fmt.clone()
    }

    /// Apply `f` to every character in `[a, b)`.
    pub fn apply_fmt(&mut self, a: Pos, b: Pos, f: &mut dyn FnMut(&mut Fmt)) {
        let (a, b) = ordered(a, b);
        let (a, b) = (self.clamp_pos(a), self.clamp_pos(b));
        if a == b {
            return;
        }
        self.version += 1;
        for pi in a.para..=b.para {
            let ps = if pi == a.para { a.off } else { 0 };
            let pe = if pi == b.para {
                b.off
            } else {
                self.paras[pi].text.len()
            };
            if ps >= pe {
                continue;
            }
            let mut out: Vec<Span> = Vec::with_capacity(self.paras[pi].spans.len() + 2);
            for s in self.paras[pi].spans.drain(..) {
                let (s0, s1) = (s.start, s.end);
                if s1 <= ps || s0 >= pe {
                    out.push(s);
                    continue;
                }
                if s0 < ps {
                    out.push(Span {
                        start: s0,
                        end: ps,
                        fmt: s.fmt.clone(),
                    });
                }
                let mut mid = s.fmt.clone();
                f(&mut mid);
                out.push(Span {
                    start: s0.max(ps),
                    end: s1.min(pe),
                    fmt: mid,
                });
                if s1 > pe {
                    out.push(Span {
                        start: pe,
                        end: s1,
                        fmt: s.fmt,
                    });
                }
            }
            self.paras[pi].spans = normalize_spans(out);
        }
    }

    /// Set a global flag (bold, italic, ...) over a range, using "toggle to the
    /// majority value" semantics like Word.
    pub fn toggle_flag(&mut self, a: Pos, b: Pos, get: fn(&Fmt) -> bool, set: fn(&mut Fmt, bool)) {
        let (a2, b2) = ordered(a, b);
        let all_on = if a2 == b2 {
            get(&self.fmt_at(a2))
        } else {
            self.range_all(a2, b2, get)
        };
        self.apply_fmt(a, b, &mut |f| set(f, !all_on));
    }

    pub fn range_has(&self, a: Pos, b: Pos, get: fn(&Fmt) -> bool) -> bool {
        let (a, b) = (self.clamp_pos(a), self.clamp_pos(b));
        let mut any = false;
        for pi in a.para..=b.para {
            let ps = if pi == a.para { a.off } else { 0 };
            let pe = if pi == b.para { b.off } else { self.paras[pi].text.len() };
            for s in &self.paras[pi].spans {
                if s.end > ps && s.start < pe && get(&s.fmt) {
                    any = true;
                }
            }
        }
        any
    }

    /// True when the whole range shares the flag (used to render toolbar state).
    pub fn range_all(&self, a: Pos, b: Pos, get: fn(&Fmt) -> bool) -> bool {
        let (a, b) = (self.clamp_pos(a), self.clamp_pos(b));
        if a == b {
            return get(&self.fmt_at(a));
        }
        for pi in a.para..=b.para {
            let ps = if pi == a.para { a.off } else { 0 };
            let pe = if pi == b.para { b.off } else { self.paras[pi].text.len() };
            for s in &self.paras[pi].spans {
                if s.end > ps && s.start < pe && !get(&s.fmt) {
                    return false;
                }
            }
        }
        true
    }

    pub fn set_all_font(&mut self, a: Pos, b: Pos, font: Option<String>, size: Option<f32>) {
        let (a2, b2) = ordered(a, b);
        if a2 == b2 {
            return;
        }
        self.apply_fmt(a, b, &mut |f| {
            if let Some(font) = &font {
                f.font = Some(font.clone());
            }
            if let Some(sz) = size {
                f.size = Some(sz);
            }
        });
    }

    // ---------------------------------------------------------------- blocks

    pub fn paragraphs_in(&self, a: Pos, b: Pos) -> Vec<usize> {
        let (a, b) = (self.clamp_pos(a), self.clamp_pos(b));
        let mut v: Vec<usize> = (a.para..=b.para).collect();
        if b.off == 0 && b.para > a.para {
            v.pop();
        }
        if v.is_empty() {
            v.push(a.para);
        }
        v
    }

    pub fn apply_block(&mut self, a: Pos, b: Pos, f: &mut dyn FnMut(&mut Block)) {
        let ps = self.paragraphs_in(a, b);
        self.version += 1;
        for i in ps {
            f(&mut self.paras[i].block);
        }
    }

    pub fn block_at(&self, p: Pos) -> Block {
        let p = self.clamp_pos(p);
        self.paras[p.para].block
    }

    // ---------------------------------------------------------------- editing

    pub fn insert_text(&mut self, at: Pos, s: &str) -> Pos {
        let fmt = self.typing_fmt(at);
        self.insert_typed(at, s, &fmt)
    }

    pub fn insert_typed(&mut self, at: Pos, s: &str, fmt: &Fmt) -> Pos {
        if s.is_empty() {
            return at;
        }
        self.version += 1;
        self.updated_at = crate::now_unix();
        let at = self.clamp_pos(at);
        let mut pos = at;
        let parts: Vec<&str> = s.split('\n').collect();
        for (i, part) in parts.iter().enumerate() {
            if i > 0 {
                let mut nb = self.paras[pos.para].block;
                nb.checked = false;
                let np = self.split_para(pos, nb);
                pos = np;
            }
            if !part.is_empty() {
                self.insert_in_para(pos.para, pos.off, part, fmt);
                pos.off += part.len();
            }
        }
        self.sync_title();
        pos
    }

    fn insert_in_para(&mut self, pi: usize, off: usize, text: &str, fmt: &Fmt) {
        let p = &mut self.paras[pi];
        p.text.insert(off, text);
        if p.spans.is_empty() {
            p.spans.push(Span {
                start: 0,
                end: text.len(),
                fmt: fmt.clone(),
            });
            return;
        }
        // Split the partition at the insertion point so typed text keeps the
        // formatting it was typed with (pending bold/italic/size/colour)
        // instead of inheriting the neighbouring run.
        let mut out: Vec<Span> = Vec::with_capacity(p.spans.len() + 2);
        for s in p.spans.drain(..) {
            if s.end <= off {
                out.push(s);
            } else if s.start >= off {
                out.push(Span {
                    start: s.start + text.len(),
                    end: s.end + text.len(),
                    fmt: s.fmt,
                });
            } else {
                out.push(Span {
                    start: s.start,
                    end: off,
                    fmt: s.fmt.clone(),
                });
                out.push(Span {
                    start: off + text.len(),
                    end: s.end + text.len(),
                    fmt: s.fmt,
                });
            }
        }
        out.push(Span {
            start: off,
            end: off + text.len(),
            fmt: fmt.clone(),
        });
        p.spans = normalize_spans(out);
    }

    fn split_para(&mut self, at: Pos, new_block: Block) -> Pos {
        let pi = at.para;
        let len = self.paras[pi].text.len();
        let off = at.off.min(len);
        let tail = self.paras[pi].text.slice(off, len);
        let tail_spans = clip_spans(&self.paras[pi].spans, off, len);
        self.paras[pi].text.remove(off..len);
        spans_delete(&mut self.paras[pi].spans, off, len);
        let mut np = Para::new("");
        np.text.insert(0, &tail);
        np.spans = tail_spans;
        np.block = new_block;
        if np.spans.is_empty() && !tail.is_empty() {
            np.spans.push(Span {
                start: 0,
                end: tail.len(),
                fmt: self.typing_fmt(at),
            });
        }
        self.paras.insert(pi + 1, np);
        Pos::new(pi + 1, 0)
    }

    pub fn delete_range(&mut self, a: Pos, b: Pos) -> Pos {
        let (a, b) = ordered(self.clamp_pos(a), self.clamp_pos(b));
        if a == b {
            return a;
        }
        self.version += 1;
        self.updated_at = crate::now_unix();
        if a.para == b.para {
            let p = &mut self.paras[a.para];
            p.text.remove(a.off..b.off);
            spans_delete(&mut p.spans, a.off, b.off);
            return a;
        }
        // Remove the tail of the first paragraph, keep the tail of the last.
        let la = self.paras[a.para].text.len();
        let lb = self.paras[b.para].text.len();
        let tail = self.paras[b.para].text.slice(b.off, lb);
        let mut tail_spans = clip_spans(&self.paras[b.para].spans, b.off, lb);
        self.paras[a.para].text.remove(a.off..la);
        spans_delete(&mut self.paras[a.para].spans, a.off, la);
        if !tail.is_empty() {
            self.paras[a.para].text.insert(a.off, &tail);
            if self.paras[a.para].spans.is_empty() {
                let fmt = tail_spans
                    .first()
                    .map(|s| s.fmt.clone())
                    .unwrap_or_else(|| self.default_fmt());
                self.paras[a.para].spans.push(Span {
                    start: 0,
                    end: tail.len(),
                    fmt,
                });
            } else {
                spans_insert(&mut self.paras[a.para].spans, a.off, tail.len());
            }
            for s in &mut tail_spans {
                s.start += a.off;
                s.end += a.off;
            }
            let mut merged = self.paras[a.para].spans.clone();
            merged.extend(tail_spans);
            merged.sort_by_key(|s| s.start);
            self.paras[a.para].spans = normalize_spans(merged);
        }
        self.paras.drain(a.para + 1..=b.para);
        if self.paras.is_empty() {
            self.paras.push(Para::new(""));
        }
        self.sync_title();
        a
    }

    pub fn delete_selection(&mut self, sel: Sel) -> Pos {
        self.delete_range(sel.start(), sel.end())
    }

    pub fn selection_text(&self, sel: Sel) -> String {
        let (a, b) = ordered(self.clamp_pos(sel.start()), self.clamp_pos(sel.end()));
        if a == b {
            return String::new();
        }
        if a.para == b.para {
            return self.paras[a.para].text.slice(a.off, b.off);
        }
        let mut out = String::new();
        out.push_str(&self.paras[a.para].text.slice(a.off, self.paras[a.para].text.len()));
        for pi in a.para + 1..b.para {
            out.push('\n');
            out.push_str(&self.paras[pi].text.to_string());
        }
        out.push('\n');
        out.push_str(&self.paras[b.para].text.slice(0, b.off));
        out
    }

    /// Move one character left/right across paragraph boundaries.
    pub fn prev_char(&self, p: Pos) -> Pos {
        let p = self.clamp_pos(p);
        if p.off == 0 {
            if p.para == 0 {
                return p;
            }
            let prev = p.para - 1;
            let s = self.paras[prev].str();
            let mut off = s.len();
            let mut it = s.char_indices().rev();
            if it.next().is_some() {
                if let Some((i, _)) = it.next() {
                    off = i + s[i..].chars().next().map(|c| c.len_utf8()).unwrap_or(0);
                } else {
                    off = 0;
                }
            } else {
                off = 0;
            }
            return Pos::new(prev, off);
        }
        let s = self.paras[p.para].str();
        let mut prev = 0usize;
        for (i, _) in s.char_indices() {
            if i < p.off {
                prev = i;
            } else {
                break;
            }
        }
        Pos::new(p.para, prev)
    }

    pub fn next_char(&self, p: Pos) -> Pos {
        let p = self.clamp_pos(p);
        let len = self.paras[p.para].text.len();
        if p.off >= len {
            if p.para + 1 < self.paras.len() {
                return Pos::new(p.para + 1, 0);
            }
            return p;
        }
        let s = self.paras[p.para].str();
        let mut off = p.off + 1;
        while off < len && !s.is_char_boundary(off) {
            off += 1;
        }
        Pos::new(p.para, off)
    }

    pub fn word_range_at(&self, p: Pos) -> (Pos, Pos) {
        let p = self.clamp_pos(p);
        let s = self.paras[p.para].str();
        let chars: Vec<(usize, char)> = s.char_indices().collect();
        if chars.is_empty() {
            return (p, p);
        }
        // Find the character index at or before the byte offset.
        let mut ci = 0usize;
        for (k, (b, _)) in chars.iter().enumerate() {
            if *b <= p.off {
                ci = k;
            } else {
                break;
            }
        }
        if ci >= chars.len() {
            ci = chars.len() - 1;
        }
        if !is_word_char(chars[ci].1) {
            return (Pos::new(p.para, chars[ci].0), Pos::new(p.para, chars[ci].0 + chars[ci].1.len_utf8()));
        }
        let mut a = ci;
        while a > 0 && is_word_char(chars[a - 1].1) {
            a -= 1;
        }
        let mut b = ci;
        while b + 1 < chars.len() && is_word_char(chars[b + 1].1) {
            b += 1;
        }
        let start = chars[a].0;
        let end = chars[b].0 + chars[b].1.len_utf8();
        (Pos::new(p.para, start), Pos::new(p.para, end))
    }

    pub fn home_pos(&self, p: Pos) -> Pos {
        Pos::new(self.clamp_pos(p).para, 0)
    }

    pub fn end_of_para(&self, p: Pos) -> Pos {
        let p = self.clamp_pos(p);
        Pos::new(p.para, self.paras[p.para].text.len())
    }

    pub fn toggle_task(&mut self, pi: usize) {
        if pi < self.paras.len() {
            self.paras[pi].block.checked = !self.paras[pi].block.checked;
            self.version += 1;
            self.updated_at = crate::now_unix();
        }
    }

    pub fn sync_title(&mut self) {
        if let Some(first) = self.paras.first() {
            let t = first.str();
            let t = t.trim();
            if !t.is_empty() {
                let mut title: String = t.chars().take(48).collect();
                if t.chars().count() > 48 {
                    title.push('…');
                }
                self.title = title;
            }
        }
    }

    pub fn insert_task_para_after(&mut self, pi: usize) -> Pos {
        let mut b = Block {
            list: ListKind::Task,
            indent: self.paras[pi].block.indent,