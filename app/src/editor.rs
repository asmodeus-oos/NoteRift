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
            let _ = layout.SetFontFamilyName(&windows::core::HSTRING::from(fam), range);
            let _ = layout.SetFontWeight(
                if r.fmt.bold {
                    DWRITE_FONT_WEIGHT_BOLD
                } else {
                    DWRITE_FONT_WEIGHT_NORMAL
                },
                range,
            );
            let _ = layout.SetFontStyle(
                if r.fmt.italic {
                    DWRITE_FONT_STYLE_ITALIC
                } else {
                    DWRITE_FONT_STYLE_NORMAL
                },
                range,
            );
            let _ = layout.SetFontSize(size, range);
            let _ = layout.SetUnderline(BOOL(if r.fmt.underline { 1 } else { 0 }), range);
            let _ = layout.SetStrikethrough(BOOL(if r.fmt.strike { 1 } else { 0 }), range);
            if let Some(c) = r.fmt.color {
                if let Some(b) = gfx.create_solid(c) {
                    if let Ok(u) = b.cast::<IUnknown>() {
                        let _ = layout.SetDrawingEffect(&u, range);
                    }
                }
            }
        }
    }
    let mut height = lh;
    unsafe {
        let mut m = DWRITE_TEXT_METRICS::default();
        if layout.GetMetrics(&mut m).is_ok() {
            height = m.height.max(lh);
        }
    }
    let _ = theme;
    ParaLayout {
        layout: Some(layout),
        text,
        key,
        height,
        y: 0.0,
        text_x,
        width: avail,
        base_size,
        prefix: None,
        has_text: true,
    }
}

fn u16_from_byte(text: &str, off: usize) -> u32 {
    let off = off.min(text.len());
    let mut o = off;
    while o > 0 && !text.is_char_boundary(o) {
        o -= 1;
    }
    text[..o].encode_utf16().count() as u32
}

fn byte_from_u16(text: &str, u16pos: u32) -> usize {
    let mut acc: u32 = 0;
    for (b, c) in text.char_indices() {
        let n = c.len_utf16() as u32;
        if acc + n > u16pos {
            return b;
        }
        acc += n;
        if acc >= u16pos {
            return b + c.len_utf8();
        }
    }
    text.len()
}

/// Top-left of the ink for a paragraph, in document coordinates.
pub fn para_origin(pl: &ParaLayout) -> (f32, f32) {
    (pl.text_x, pl.y)
}

pub fn pos_from_point(view: &EditorView, doc: &Doc, x: f32, y: f32) -> Pos {
    if view.paras.is_empty() {
        return Pos::default();
    }
    let mut pi = view.paras.len() - 1;
    for (i, pl) in view.paras.iter().enumerate() {
        if y < pl.y + pl.height {
            pi = i;
            break;
        }
    }
    let pl = &view.paras[pi];
    let Some(layout) = &pl.layout else {
        return Pos::new(pi, 0);
    };
    let lx = x - pl.text_x;
    let ly = y - pl.y;
    let mut trailing = BOOL(0);
    let mut inside = BOOL(0);
    let mut m = DWRITE_HIT_TEST_METRICS::default();
    unsafe {
        if layout
            .HitTestPoint(lx, ly, &mut trailing, &mut inside, &mut m)
            .is_err()
        {
            return Pos::new(pi, 0);
        }
    }
    let mut u = m.textPosition;
    if trailing.as_bool() {
        u += m.length;
    }
    let off = byte_from_u16(&pl.text, u);
    let _ = doc;
    Pos::new(pi, off)
}

pub fn caret_rect(view: &EditorView, pos: Pos, scroll: f32) -> Rect {
    if view.paras.is_empty() {
        return Rect::new(0.0, -scroll, 1.5, 18.0);
    }
    let pi = pos.para.min(view.paras.len() - 1);
    let pl = &view.paras[pi];
    let Some(layout) = &pl.layout else {
        return Rect::new(
            pl.text_x,
            pl.y - scroll,
            1.6,
            line_h(pl.base_size, 1.0),
        );
    };
    let u = u16_from_byte(&pl.text, pos.off);
    let mut x = 0.0f32;
    let mut y = 0.0f32;
    let mut m = DWRITE_HIT_TEST_METRICS::default();
    unsafe {
        let _ = layout.HitTestTextPosition(u, BOOL(0), &mut x, &mut y, &mut m);
    }
    Rect::new(pl.text_x + x, pl.y - scroll + y, 1.6, m.height.max(10.0))
}

pub fn range_rects(view: &EditorView, a: Pos, b: Pos, scroll: f32) -> Vec<Rect> {
    let mut out = Vec::new();
    if view.paras.is_empty() || a >= b {
        return out;
    }
    for pi in a.para..=b.para.min(view.paras.len() - 1) {
        let pl = &view.paras[pi];
        let Some(layout) = &pl.layout else {
            let h = line_h(pl.base_size, 1.0);
            // An empty paragraph has no DirectWrite layout. A 3 px caret-width
            // rect made blank lines inside a selection look like gaps; cover
            // the text column instead.
            let w = if pl.text.is_empty() {
                pl.width.max(24.0)
            } else {
                3.0
            };
            out.push(Rect::new(pl.text_x, pl.y - scroll, w, h));
            continue;
        };
        let start = if pi == a.para { a.off } else { 0 };
        let end = if pi == b.para { b.off } else { pl.text.len() };
        let u0 = u16_from_byte(&pl.text, start);
        let u1 = u16_from_byte(&pl.text, end);
        if u1 <= u0 {
            let h = pl.height.min(line_h(pl.base_size, 1.0));
            out.push(Rect::new(pl.text_x, pl.y - scroll, 3.0, h));
            continue;
        }
        // DirectWrite reports `E_NOT_SUFFICIENT_BUFFER` plus the required count
        // when the buffer is too small — it does NOT accept a null metrics
        // pointer for a count query. Grow the buffer until it fits; a wrapped
        // paragraph can produce more fragments than any fixed-size buffer holds.
        let mut metrics: Vec<DWRITE_HIT_TEST_METRICS> =
            vec![DWRITE_HIT_TEST_METRICS::default(); 32];
        let mut count = 0u32;
        unsafe {
            loop {
                count = 0;
                let hr = layout.HitTestTextRange(
                    u0,
                    u1 - u0,
                    0.0,
                    0.0,
                    Some(&mut metrics),
                    &mut count,
                );
                if hr.is_ok() {
                    break;
                }
                let needed = count as usize;
                if needed <= metrics.len() || metrics.len() >= 8192 {
                    count = 0;
                    break;
                }
                metrics = vec![DWRITE_HIT_TEST_METRICS::default(); needed];
            }
            for m in metrics.iter().take(count as usize) {
                out.push(Rect::new(
                    pl.text_x + m.left,
                    pl.y - scroll + m.top,
                    m.width.max(1.5),
                    m.height,
                ));
            }
            if pi < b.para && count > 0 {
                let m = &metrics[(count as usize) - 1];
                out.push(Rect::new(
                    pl.text_x + m.left + m.width,
                    pl.y - scroll + m.top,
                    4.0,
                    m.height,
                ));
            }
        }
    }
    out
}

fn draw_prefix(
    gfx: &mut Gfx,
    tab: &Tab,
    pi: usize,
    pl: &ParaLayout,
    theme: &Theme,
    scroll: f32,
    area: Rect,
    hits: &mut Vec<Hit>,
    now: f64,
) {
    let p = &tab.doc.paras[pi];
    if !p.block.list.is_list() {
        return;
    }
    let top = pl.y - scroll;
    let lh = line_h(pl.base_size, p.block.line_height.mult());
    let cy = top + lh * 0.5;
    let x = pl.text_x - 14.0;
    let hovered = tab.hover_task == Some(pi);
    match p.block.list {
        ListKind::Bullet => {
            gfx.fill_circle(x, cy, 2.4, theme.text_muted);
        }
        ListKind::Number => {
            if let Some(label) = &pl.prefix {
                let (w, _) = gfx.measure_text(label, &tab.doc.default_font, pl.base_size * 0.92, false, false);
                gfx.draw_text(
                    label,
                    Rect::new(pl.text_x - 10.0 - w, cy - pl.base_size * 0.62, w + 2.0, pl.base_size * 1.3),
                    &tab.doc.default_font,
                    pl.base_size * 0.92,
                    false,
                    false,
                    theme.text_muted,
                    0,
                );
            }
        }
        ListKind::Task => {
            let box_r = Rect::new(pl.text_x - 25.0, cy - 8.0, 16.0, 16.0);
            let target = p.block.checked;
            let progress = tab
                .checks
                .get(&pi)
                .map(|(t0, target_at_start)| {
                    let pr = ((now - t0) / 0.22).clamp(0.0, 1.0) as f32;
                    if *target_at_start {
                        pr
                    } else {
                        1.0 - pr
                    }
                })
                .unwrap_or(if target { 1.0 } else { 0.0 });
            task_box(
                gfx,
                box_r,
                target,
                if target { 1.0 } else { progress },
                theme.accent,
                if hovered {
                    theme.text_muted
                } else {
                    theme.hairline_strong
                },
                theme.text_on_accent,
            );
            hits.push(Hit {
                rect: box_r.inset(-4.0, -4.0),
                act: Act::TaskToggle(pi),
                cursor: Cursor::Hand,
            });
            if target {
                // Animated strike-through across every wrapped line.
                let p01 = tab
                    .checks
                    .get(&pi)
                    .map(|(t0, t)| {
                        if *t {
                            ((now - t0) / 0.28).clamp(0.0, 1.0) as f32
                        } else {
                            1.0
                        }
                    })
                    .unwrap_or(1.0);
                for r in range_rects(
                    &tab.view,
                    Pos::new(pi, 0),
                    Pos::new(pi, pl.text.len()),
                    scroll,
                ) {
                    let y = r.y + r.h * 0.52;
                    let w = r.w * p01;
                    if let Some(l) = &pl.layout {
                        let _ = l;
                    }
                    gfx.fill_rect(Rect::new(r.x, y - 0.6, w, 1.2), theme.task_done.mul_alpha(0.75));
                }
            }
        }
        ListKind::None => {}
    }
    let _ = area;
}

pub fn draw_text(
    gfx: &mut Gfx,
    tab: &Tab,
    theme: &Theme,
    area: Rect,
    scroll: f32,
    hits: &mut Vec<Hit>,
    now: f64,
    show_caret: bool,
) {
    let view = &tab.view;
    if view.paras.is_empty() {
        return;
    }
    // Selection and find highlights first.
    let (sa, sb) = tab.sel.ordered();
    if sa != sb {
        for r in range_rects(view, sa, sb, scroll) {
            gfx.fill_rect(r, theme.selection);
        }
    }
    if tab.find.open && !tab.find.matches.is_empty() {
        for (i, (a, b)) in tab.find.matches.iter().enumerate() {
            let col = if i == tab.find.current {
                theme.find_current
            } else {
                theme.find_match
            };
            for r in range_rects(view, *a, *b, scroll) {
                gfx.fill_rect(r, col);
            }
        }
    }

    let first = view
        .paras
        .iter()
        .position(|p| p.y + p.height - scroll > area.y)
        .unwrap_or(0);
    let last = view
        .paras
        .iter()
        .position(|p| p.y - scroll > area.bottom())
        .unwrap_or(view.paras.len());

    for pi in first..last.max(first + 1) {
        if pi >= view.paras.len() {
            break;
        }
        let pl = &view.paras[pi];
        let p = &tab.doc.paras[pi];
        if !pl.has_text && p.block.list == ListKind::None {
            continue;
        }
        draw_prefix(gfx, tab, pi, pl, theme, scroll, area, hits, now);
        // Inline highlights behind text.
        for sp in &p.spans {
            if let Some(h) = sp.fmt.highlight {
                if h.3 > 0 {
                    let a = Pos::new(pi, sp.start);
                    let b = Pos::new(pi, sp.end);
                    for r in range_rects(view, a, b, scroll) {
                        gfx.fill_rect(r, h);
                    }
                }
            }
        }
        if let Some(layout) = &pl.layout {
            let checked = p.block.list == ListKind::Task && p.block.checked;
            let base_color = if checked { theme.task_done } else { theme.text };
            let brush = gfx.brush(base_color);
            let origin = D2D_POINT_2F {
                x: pl.text_x,
                y: pl.y - scroll,
            };
            unsafe {
                let _ = gfx.ctx.DrawTextLayout(origin, layout, &brush, D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT);
            }
        }
    }

    if show_caret && tab.sel.is_collapsed() {
        let r = caret_rect(view, tab.sel.caret, scroll);
        if r.bottom() > area.y - 4.0 && r.y < area.bottom() + 4.0 {
            gfx.fill_rect(r, theme.caret);
        }
    }
}

/// Scroll offset required to keep the caret visible.
pub fn caret_scroll(view: &EditorView, pos: Pos, scroll: f32, viewport_h: f32) -> f32 {
    let r = caret_rect(view, pos, 0.0);
    let top = view.top;
    let mut s = scroll;
    if r.y < top + s + 10.0 {
        s = (r.y - top - 10.0).max(0.0);
    }
    if r.bottom() > top + s + viewport_h - 12.0 {
        s = r.bottom() - top - viewport_h + 12.0;
    }
    s.max(0.0)
}

pub fn scroll_to(view: &EditorView, a: Pos, b: Pos, scroll: f32, viewport_h: f32) -> f32 {
    let pa = if a.para < view.paras.len() {
        view.paras[a.para].y
    } else {
        0.0
    };
    let pb = if b.para < view.paras.len() {
        view.paras[b.para].y + view.paras[b.para].height
    } else {
        pa
    };
    let top = view.top;
    if pa < top + scroll + 10.0 {
        (pa - top - 10.0).max(0.0)
    } else if pb > top + scroll + viewport_h - 16.0 {
        pb - top - viewport_h + 16.0
    } else {
        scroll
    }
}

/// Task checkbox icon used by the toolbar / menus.
pub fn checklist_icon(g: &mut Gfx, r: Rect, c: Rgba) {
    crate::icons::icon(g, Icon::Checklist, r, c);
}

pub fn checks_map() -> HashMap<usize, (f64, bool)> {
    HashMap::new()
}

pub fn tf(_: bool) -> BOOL {
    BOOL(0)
}
