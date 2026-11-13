//! Canvas rendering: per-paragraph DirectWrite layouts (mixed runs on one line),
//! hit testing, caret, selection rects, lists, animated task checkboxes and
//! find-match highlighting.

use std::collections::HashMap;
use std::hash::{Hash, Hasher};

use nrcore::color::Rgba;
use nrcore::doc::{runs_for, Doc, Fmt, ListKind, Pos};
use nrcore::theme::Theme;
use windows::core::{Interface, IUnknown};
use windows::Win32::Graphics::Direct2D::Common::*;
use windows::Win32::Graphics::Direct2D::*;
use windows::Win32::Graphics::DirectWrite::*;
use windows::Win32::Foundation::BOOL;

use crate::app::Tab;
use crate::gfx::Gfx;
use crate::icons::{task_box, Icon};
use crate::ui::{Act, Cursor, Hit, Rect};

pub const LIST_PAD: f32 = 28.0;
pub const INDENT_STEP: f32 = 22.0;

pub fn line_h(size: f32, mult: f32) -> f32 {
    (size * 1.45 * mult).max(size * 1.2)
}

pub fn para_size(doc: &Doc, pi: usize) -> f32 {
    let mut s = doc.default_size;
    for sp in &doc.paras[pi].spans {
        if let Some(z) = sp.fmt.size {
            s = s.max(z);
        }
    }
    s
}

pub struct ParaLayout {
    pub layout: Option<IDWriteTextLayout>,
    pub text: String,
    pub key: u64,
    pub height: f32,
    pub y: f32,
    pub text_x: f32,
    pub width: f32,
    pub base_size: f32,
    pub prefix: Option<String>,
    pub has_text: bool,
}

impl ParaLayout {
    fn empty() -> Self {
        Self {
            layout: None,
            text: String::new(),
            key: 0,
            height: 0.0,
            y: 0.0,
            text_x: 0.0,
            width: 0.0,
            base_size: 15.0,
            prefix: None,
            has_text: false,
        }
    }
}

pub struct EditorView {
    pub paras: Vec<ParaLayout>,
    pub content_h: f32,
    pub width: f32,
    /// Window-space y of the first pixel of document space.
    pub top: f32,
    pub epoch: u64,
    pub version: u64,
}

impl Default for EditorView {
    fn default() -> Self {
        Self {
            paras: Vec::new(),
            content_h: 0.0,
            width: -1.0,
            top: 0.0,
            epoch: u64::MAX,
            version: u64::MAX,
        }
    }
}

fn fmt_hash(h: &mut impl Hasher, f: &Fmt) {
    f.bold.hash(h);
    f.italic.hash(h);
    f.underline.hash(h);
    f.strike.hash(h);
    f.font.hash(h);
    f.size.map(|v| v.to_bits()).hash(h);
    f.color.hash(h);
    f.highlight.hash(h);
}

fn para_key(doc: &Doc, pi: usize, width: f32, epoch: u64) -> u64 {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    let p = &doc.paras[pi];
    p.text.to_string().hash(&mut h);
    for s in &p.spans {
        s.start.hash(&mut h);
        s.end.hash(&mut h);
        fmt_hash(&mut h, &s.fmt);
    }
    p.block.hash(&mut h);
    doc.default_font.hash(&mut h);
    doc.default_size.to_bits().hash(&mut h);
    width.to_bits().hash(&mut h);
    epoch.hash(&mut h);
    h.finish()
}

impl EditorView {
    pub fn update(
        &mut self,
        gfx: &mut Gfx,
        doc: &Doc,
        theme: &Theme,
        base_x: f32,
        width: f32,
        top: f32,
        epoch: u64,
    ) {
        let need = self.version != doc.version
            || (self.width - width).abs() > 0.01
            || (self.top - top).abs() > 0.01
            || self.epoch != epoch;
        self.width = width;
        self.top = top;
        self.epoch = epoch;
        self.version = doc.version;
        if !need && self.paras.len() == doc.paras.len() {
            return;
        }
        if self.paras.len() != doc.paras.len() {
            self.paras
                .resize_with(doc.paras.len(), ParaLayout::empty);
        }
        // Numbering comes from the shared core pass so the editor, PDF export
        // and Markdown export can never disagree.
        let numbers = nrcore::doc::numbering(doc);
        let mut y = top;
        for pi in 0..doc.paras.len() {
            let p = &doc.paras[pi];
            let key = para_key(doc, pi, width, epoch);
            let pl = &mut self.paras[pi];
            if pl.key != key || pl.layout.is_none() && !p.text.to_string().is_empty() {
                *pl = build_layout(gfx, doc, pi, width, base_x, theme, key);
            }
            pl.y = y;
            y += pl.height;
            if !p.block.list.is_list() {
                y += 2.0;
            }
            if p.block.list == ListKind::Number {
                let n = numbers.get(pi).copied().flatten().unwrap_or(1);
                pl.prefix = Some(format!("{n}."));
            } else {
                pl.prefix = None;
            }
        }
        self.content_h = y + 24.0 - top;
    }

    pub fn total_height(&self) -> f32 {
        self.content_h
    }
}

fn build_layout(
    gfx: &mut Gfx,
    doc: &Doc,
    pi: usize,
    width: f32,
    base_x: f32,
    theme: &Theme,
    key: u64,
) -> ParaLayout {
    let p = &doc.paras[pi];
    let text = p.text.to_string();
    let base_size = para_size(doc, pi);
    let mult = p.block.line_height.mult();
    let indent = p.block.indent.min(9) as f32 * INDENT_STEP;
    let prefix_w = if p.block.list.is_list() { LIST_PAD } else { 0.0 };
    let text_x = base_x + indent + prefix_w;
    let avail = (width - indent - prefix_w).max(24.0);
    let lh = line_h(base_size, mult);

    if text.is_empty() {
        return ParaLayout {
            layout: None,
            text,
            key,
            height: lh,
            y: 0.0,
            text_x,
            width: avail,
            base_size,
            prefix: None,
            has_text: false,
        };
    }

    let family = doc.default_font.clone();
    let fmt = gfx.text_format(&family, base_size, false, false, true, 0);
    let utf16: Vec<u16> = text.encode_utf16().collect();
    let layout = unsafe {
        match gfx.dwrite.CreateTextLayout(&utf16, &fmt, avail, 1_000_000.0) {
            Ok(l) => l,
            Err(_) => {
                return ParaLayout {
                    layout: None,
                    text,
                    key,
                    height: lh,
                    y: 0.0,
                    text_x,
                    width: avail,
                    base_size,
                    prefix: None,
                    has_text: true,
                }
            }
        }
    };
    unsafe {
        let _ = layout.SetLineSpacing(DWRITE_LINE_SPACING_METHOD_UNIFORM, lh, lh * 0.78);
    }
    let runs = runs_for(p, &doc.default_fmt());
    for r in runs {
        if r.end <= r.start {
            continue;
        }
        let u_start = text[..r.start.min(text.len())].encode_utf16().count() as u32;
        let u_end = text[..r.end.min(text.len())].encode_utf16().count() as u32;
        if u_end <= u_start {
            continue;
        }
        let range = DWRITE_TEXT_RANGE {
            startPosition: u_start,
            length: u_end - u_start,
        };
        let fam = r.fmt.font.clone().unwrap_or_else(|| family.clone());
        let size = r.fmt.size.unwrap_or(base_size);
        unsafe {
            let _ = layout.SetFontFamilyName(&windows::core::