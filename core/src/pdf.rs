//! Vector-text PDF writer.
//!
//! No browser, no print-to-PDF: we paginate the document ourselves, embed real
//! TrueType faces from the system, emit glyph IDs through Identity-H encoding and
//! ship a ToUnicode CMap so the text stays selectable/searchable.

use crate::color::Rgba;
use crate::doc::{runs_for, Doc, Fmt, ListKind, Para};
use crate::ttf::{Font, FontCache};
use std::collections::HashMap;

pub const PAGE_W: f32 = 595.276; // A4 at 72 dpi
pub const PAGE_H: f32 = 841.89;
pub const MARGIN: f32 = 56.0;
const FOOTER_H: f32 = 26.0;
const INDENT_STEP: f32 = 18.0;

struct FaceEntry {
    font: Font,
    res: String,
}

struct FontBook {
    cache: FontCache,
    families: HashMap<String, crate::ttf::FaceSet>,
    faces: Vec<FaceEntry>,
    index: HashMap<(String, bool, bool), usize>,
    /// Families that had to be substituted because no embeddable face exists.
    substituted: std::collections::BTreeSet<String>,
}

impl FontBook {
    fn new() -> Self {
        Self {
            cache: FontCache::default(),
            families: HashMap::new(),
            faces: Vec::new(),
            index: HashMap::new(),
            substituted: std::collections::BTreeSet::new(),
        }
    }

    fn face(&mut self, family: &str, bold: bool, italic: bool) -> Result<usize, String> {
        let key = (family.to_string(), bold, italic);
        if let Some(i) = self.index.get(&key) {
            return Ok(*i);
        }
        if !self.families.contains_key(family) {
            let set = self.cache.resolve(family);
            self.families.insert(family.to_string(), set);
        }
        let set = &self.families[family];
        if set.fallback {
            self.substituted.insert(family.to_string());
        }
        let font = set
            .face(bold, italic)
            .or(set.regular.as_ref())
            .cloned()
            .ok_or_else(|| format!("no embeddable system font for '{family}'"))?;
        let idx = self.faces.len();
        self.faces.push(FaceEntry {
            font,
            res: format!("F{}", idx + 1),
        });
        self.index.insert(key, idx);
        Ok(idx)
    }
}

#[derive(Clone)]
struct Styled {
    text: String,
    fmt: Fmt,
    face: usize,
    size: f32,
}

#[derive(Default, Clone)]
struct UsedGids {
    map: HashMap<u16, char>,
}

fn color_op(c: Rgba) -> String {
    let [r, g, b] = c.sf();
    format!("{r:.4} {g:.4} {b:.4}")
}

fn blend_over_white(c: Rgba) -> Rgba {
    let a = c.3 as f32 / 255.0;
    Rgba(
        255 - ((255 - c.0 as u32) as f32 * a) as u8,
        255 - ((255 - c.1 as u32) as f32 * a) as u8,
        255 - ((255 - c.2 as u32) as f32 * a) as u8,
        255,
    )
}

fn chunks_for(p: &Para, default: &Fmt, book: &mut FontBook) -> Result<Vec<Styled>, String> {
    let dsize = default.size.unwrap_or(15.0);
    let dfont = default.font.clone().unwrap_or_else(|| "Segoe UI".into());
    let mut out: Vec<Styled> = Vec::new();
    for r in runs_for(p, default) {
        let text = p.text.slice(r.start, r.end);
        if text.is_empty() {
            continue;
        }
        let family = r.fmt.font.clone().unwrap_or_else(|| dfont.clone());
        let size = r.fmt.size.unwrap_or(dsize);
        let face = book.face(&family, r.fmt.bold, r.fmt.italic)?;
        let mut cur = String::new();
        let mut cur_ws = false;
        for c in text.chars() {
            let ws = c.is_whitespace();
            if !cur.is_empty() && ws != cur_ws {
                out.push(Styled {
                    text: std::mem::take(&mut cur),
                    fmt: r.fmt.clone(),
                    face,
                    size,
                });
            }
            cur_ws = ws;
            cur.push(c);
        }
        if !cur.is_empty() {
            out.push(Styled {
                text: cur,
                fmt: r.fmt.clone(),
                face,
                size,
            });
        }
    }
    Ok(out)
}

fn width_of(s: &Styled, book: &FontBook) -> f32 {
    book.faces[s.face].font.width(&s.text, s.size)
}

/// Break chunks that are wider than the column into single characters so the
/// wrapper can split long words, URLs and unbroken CJK runs at the margin.
fn split_oversized(chunks: Vec<Styled>, max_w: f32, book: &FontBook) -> Vec<Styled> {
    let mut out: Vec<Styled> = Vec::with_capacity(chunks.len());
    for c in chunks {
        if width_of(&c, book) <= max_w || c.text.chars().count() <= 1 {
            out.push(c);
            continue;
        }
        for ch in c.text.chars() {
            out.push(Styled {
                text: ch.to_string(),
                fmt: c.fmt.clone(),
                face: c.face,
                size: c.size,
            });
        }
    }
    out
}

fn wrap(chunks: &[Styled], max_w: f32, book: &FontBook) -> Vec<Vec<Styled>> {
    let mut lines: Vec<Vec<Styled>> = Vec::new();
    let mut line: Vec<Styled> = Vec::new();
    let mut w = 0.0f32;
    let mut pending_space: Option<Styled> = None;
    for c in chunks {
        let is_ws = c.text.chars().all(|ch| ch.is_whitespace());
        if is_ws {
            pending_space = Some(c.clone());
            continue;
        }
        let cw = width_of(c, book);
        let sw = pending_space.as_ref().map(|s| width_of(s, book)).unwrap_or(0.0);
        if !line.is_empty() && w + sw + cw > max_w {
            lines.push(std::mem::take(&mut line));
            w = 0.0;
            pending_space = None;
        } else if !line.is_empty() {
            if let Some(s) = pending_space.take() {
                w += sw;
                line.push(s);
            }
        } else {
            pending_space = None;
        }
        w += cw;
        line.push(c.clone());
    }
    if !line.is_empty() {
        lines.push(line);
    }
    if lines.is_empty() {
        lines.push(Vec::new());
    }
    lines
}

fn hex_gids(font: &Font, text: &str, used: &mut UsedGids) -> String {
    let mut s = String::with_capacity(text.len() * 4);
    for c in text.chars() {
        let gid = font.gid(c);
        used.map.insert(gid, c);
        s.push_str(&format!("{gid:04X}"));
    }
    s
}

struct Emitter {
    ops: String,
    pages: Vec<String>,
    used: HashMap<usize, UsedGids>,
}

impl Emitter {
    fn page_break(&mut self) {
        self.pages.push(std::mem::take(&mut self.ops));
    }
}

fn emit_run(
    em: &mut Emitter,
    x: &mut f32,
    baseline: f32,
    s: &Styled,
    book: &FontBook,
    default_color: Rgba,
) {
    let face = &book.faces[s.face];
    let w = face.font.width(&s.text, s.size);
    if let Some(hl) = s.fmt.highlight {
        if hl.3 > 0 && w > 0.0 {
            let c = blend_over_white(hl);
            let h = s.size * 1.06;
            let y = baseline - s.size * 0.80;
            em.ops.push_str(&format!(
                "q {} rg {:.2} {:.2} {:.2} {:.2} re f Q\n",
                color_op(c),
                *x,
                y,
                w,
                h
            ));
        }
    }
    let color = s.fmt.color.unwrap_or(default_color);
    let gids = hex_gids(&face.font, &s.text, em.used.entry(s.face).or_default());
    em.ops.push_str(&format!(
        "BT /{} {:.2} Tf {} rg 1 0 0 1 {:.2} {:.2} Tm <{}> Tj ET\n",
        face.res,
        s.size,
        color_op(color),
        *x,
        baseline,
        gids
    ));
    if s.fmt.underline {
        let y = baseline - s.size * 0.14;
        em.ops.push_str(&format!(
            "q {} RG 0.55 w {:.2} {:.2} m {:.2} {:.2} l S Q\n",
            color_op(color),
            *x,
            y,
            *x + w,
            y
        ));
    }
    if s.fmt.strike {
        let y = baseline + s.size * 0.27;
        em.ops.push_str(&format!(
            "q {} RG 0.6 w {:.2} {:.2} m {:.2} {:.2} l S Q\n",
            color_op(color),
            *x,
            y,
            *x + w,
            y
        ));
    }
    *x += w;
}

fn draw_task_box(ops: &mut String, x: f32, baseline: f32, size: f32, checked: bool, color: Rgba) {
    let s = size * 0.82;
    let y = baseline - size * 0.58 + (size * 1.0 - s) * 0.5;
    let t = (s * 0.13).max(0.6);
    ops.push_str(&format!(
        "q {} RG {:.2} w {:.2} {:.2} {:.2} {:.2} re S Q\n",
        color_op(color),
        t,
        x,
        y,
        s,
        s
    ));
    if checked {
        let c = size * 0.16;
        let p = size * 0.055;
        ops.push_str(&format!(
            "q {} RG {:.2} w 1 J 1 j {:.2} {:.2} m {:.2} {:.2} l {:.2} {:.2} l S Q\n",
            color_op(color),
            t.max(1.0),
            x + c,
            y + s * 0.48,
            x + s * 0.42,
            y + s * 0.22,
            x + s - c * 0.7,
            y + s - p * 2.0,
        ));
    }
}

pub fn export_pdf(doc: &Doc) -> Result<Vec<u8>, String> {
    export_pdf_report(doc).map(|(bytes, _)| bytes)
}

/// Export to PDF and report any font families that had to be substituted, so
/// the caller can tell the user that the file does not match what they see.
pub fn export_pdf_report(doc: &Doc) -> Result<(Vec<u8>, Vec<String>), String> {
    let mut book = FontBook::new();
    let default = doc.default_fmt();
    let default_color = Rgba::rgb(0x1E, 0x1E, 0x20);
    let faint = Rgba::rgb(0x8A, 0x8A, 0x90);
    let rule = Rgba::rgb(0xDD, 0xDD, 0xE0);

    let mut em = Emitter {
        ops: String::new(),
        pages: Vec::new(),
        used: HashMap::new(),
    };
    let mut y = PAGE_H - MARGIN;

    // Title block.
    let title = if doc.title.trim().is