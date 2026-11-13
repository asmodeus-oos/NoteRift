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
            get(&self.fmt_at(a2