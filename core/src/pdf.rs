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
    let title = if doc.title.trim().is_empty() {
        "Untitled note"
    } else {
        doc.title.trim()
    };
    let tsize = (doc.default_size + 8.0).min(30.0);
    let tface = book.face(&doc.default_font, true, false)?;
    let tw = book.faces[tface].font.width(title, tsize);
    em.ops.push_str(&format!(
        "BT /{} {:.2} Tf {} rg 1 0 0 1 {:.2} {:.2} Tm <{}> Tj ET\n",
        book.faces[tface].res,
        tsize,
        color_op(default_color),
        MARGIN,
        y - tsize,
        hex_gids(
            &book.faces[tface].font,
            title,
            em.used.entry(tface).or_default()
        )
    ));
    let _ = tw;
    y -= tsize + 12.0;
    em.ops.push_str(&format!(
        "q {} RG 0.7 w {:.2} {:.2} m {:.2} {:.2} l S Q\n",
        color_op(rule),
        MARGIN,
        y,
        PAGE_W - MARGIN,
        y
    ));
    y -= 18.0;

    let numbers = crate::doc::numbering(doc);

    for (pi, p) in doc.paras.iter().enumerate() {
        let chunks = chunks_for(p, &default, &mut book)?;
        let base_size = chunks
            .iter()
            .map(|c| c.size)
            .fold(doc.default_size, f32::max);
        let indent = p.block.indent.min(9) as f32 * INDENT_STEP;
        let prefix_w = match p.block.list {
            ListKind::None => 0.0,
            ListKind::Bullet | ListKind::Number => 24.0,
            ListKind::Task => 22.0,
        };
        let x0 = MARGIN + indent;
        let text_x = x0 + prefix_w;
        let max_w = ((PAGE_W - MARGIN) - text_x).max(40.0);
        let chunks = split_oversized(chunks, max_w, &book);
        let lines = wrap(&chunks, max_w, &book);
        let line_h = (base_size * 1.5 * p.block.line_height.mult()).max(base_size + 4.0);

        for (li, line) in lines.iter().enumerate() {
            if y - line_h < MARGIN + FOOTER_H {
                em.page_break();
                y = PAGE_H - MARGIN;
            }
            y -= line_h;
            let baseline = y + line_h * 0.5 - base_size * 0.25;
            if li == 0 {
                match p.block.list {
                    ListKind::Bullet => {
                        let bx = x0 + 8.0;
                        let s = base_size * 0.22;
                        let cy = baseline - base_size * 0.28;
                        em.ops.push_str(&format!(
                            "q {} rg {:.2} {:.2} m ",
                            color_op(default_color),
                            bx + s,
                            cy
                        ));
                        let k = 0.5523 * s;
                        em.ops.push_str(&format!(
                            "{:.2} {:.2} {:.2} {:.2} {:.2} {:.2} c ",
                            bx + s,
                            cy + k,
                            bx + k,
                            cy + s,
                            bx,
                            cy + s
                        ));
                        em.ops.push_str(&format!(
                            "{:.2} {:.2} {:.2} {:.2} {:.2} {:.2} c ",
                            bx - k,
                            cy + s,
                            bx - s,
                            cy + k,
                            bx - s,
                            cy
                        ));
                        em.ops.push_str(&format!(
                            "{:.2} {:.2} {:.2} {:.2} {:.2} {:.2} c ",
                            bx - s,
                            cy - k,
                            bx - k,
                            cy - s,
                            bx,
                            cy - s
                        ));
                        em.ops.push_str(&format!(
                            "{:.2} {:.2} {:.2} {:.2} {:.2} {:.2} c f Q\n",
                            bx + k,
                            cy - s,
                            bx + s,
                            cy - k,
                            bx + s,
                            cy
                        ));
                    }
                    ListKind::Number => {
                        let n = numbers.get(pi).copied().flatten().unwrap_or(1);
                        let label = format!("{n}.");
                        let f = book.face(&doc.default_font, false, false)?;
                        let sz = base_size * 0.92;
                        let w = book.faces[f].font.width(&label, sz);
                        let lx = x0 + 16.0 - w;
                        em.ops.push_str(&format!(
                            "BT /{} {:.2} Tf {} rg 1 0 0 1 {:.2} {:.2} Tm <{}> Tj ET\n",
                            book.faces[f].res,
                            sz,
                            color_op(default_color),
                            lx.max(x0),
                            baseline,
                            hex_gids(&book.faces[f].font, &label, em.used.entry(f).or_default())
                        ));
                    }
                    ListKind::Task => {
                        draw_task_box(
                            &mut em.ops,
                            x0 + 1.0,
                            baseline,
                            base_size,
                            p.block.checked,
                            if p.block.checked { faint } else { default_color },
                        );
                    }
                    ListKind::None => {}
                }
            }
            let mut x = text_x;
            for s in line {
                emit_run(&mut em, &mut x, baseline, s, &book, default_color);
            }
            if p.block.list == ListKind::Task && p.block.checked && !line.is_empty() {
                let sw = line.iter().map(|s| width_of(s, &book)).sum::<f32>();
                let yy = baseline + base_size * 0.27;
                em.ops.push_str(&format!(
                    "q {} RG 0.7 w {:.2} {:.2} m {:.2} {:.2} l S Q\n",
                    color_op(faint),
                    text_x,
                    yy,
                    text_x + sw,
                    yy
                ));
            }
        }
        if !p.block.list.is_list() {
            y -= 4.0;
        }
    }
    if !em.ops.is_empty() || em.pages.is_empty() {
        em.page_break();
    }

    // Footer: page numbers in faint text (vector).
    let ff = book.face(&doc.default_font, false, false)?;
    let total = em.pages.len();
    for (i, page) in em.pages.iter_mut().enumerate() {
        let left = "NoteRift";
        let right = format!("{} / {}", i + 1, total);
        let sz = 8.5;
        page.push_str(&format!(
            "BT /{} {:.2} Tf {} rg 1 0 0 1 {:.2} {:.2} Tm <{}> Tj ET\n",
            book.faces[ff].res,
            sz,
            color_op(faint),
            MARGIN,
            MARGIN * 0.55,
            hex_gids(&book.faces[ff].font, left, em.used.entry(ff).or_default())
        ));
        let rw = book.faces[ff].font.width(&right, sz);
        page.push_str(&format!(
            "BT /{} {:.2} Tf {} rg 1 0 0 1 {:.2} {:.2} Tm <{}> Tj ET\n",
            book.faces[ff].res,
            sz,
            color_op(faint),
            PAGE_W - MARGIN - rw,
            MARGIN * 0.55,
            hex_gids(&book.faces[ff].font, &right, em.used.entry(ff).or_default())
        ));
    }

    let bytes = write_pdf(doc, &book, &em, title, default_color)?;
    let report: Vec<String> = book.substituted.iter().cloned().collect();
    Ok((bytes, report))
}

fn pdf_name(s: &str) -> String {
    s.chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .collect()
}

fn write_pdf(
    doc: &Doc,
    book: &FontBook,
    em: &Emitter,
    title: &str,
    _color: Rgba,
) -> Result<Vec<u8>, String> {
    let mut objs: Vec<Vec<u8>> = Vec::new();
    fn new_obj(objs: &mut Vec<Vec<u8>>, body: Vec<u8>) -> usize {
        objs.push(body);
        objs.len() // 1-based id
    }
    // 1 catalog, 2 pages (patched later)
    new_obj(&mut objs, b"<<>>".to_vec());
    new_obj(&mut objs, b"<<>>".to_vec());

    let mut font_refs: Vec<(String, usize)> = Vec::new();
    for (i, fe) in book.faces.iter().enumerate() {
        let used = em.used.get(&i).cloned().unwrap_or_default();
        let mut gids: Vec<u16> = used.map.keys().copied().collect();
        gids.sort_unstable();
        let base = format!("Mica{}", pdf_name(&fe.font.ps_name));
        let scale = 1000.0 / fe.font.units_per_em as f32;
        let widths: String = if gids.is_empty() {
            String::new()
        } else {
            let mut w = String::from("[ ");
            for g in &gids {
                let adv = (fe.font.advance(*g) as f32 * scale).round() as i32;
                w.push_str(&format!("{g} [{adv}] "));
            }
            w.push_str("]");
            w
        };

        // ToUnicode CMap
        let mut cmap = String::from(
            "/CIDInit /ProcSet findresource begin\n12 dict begin\nbegincmap\n\
             /CIDSystemInfo << /Registry (Adobe) /Ordering (UCS) /Supplement 0 >> def\n\
             /CMapName /Adobe-Identity-UCS def\n/CMapType 2 def\n\
             1 begincodespacerange\n<0000> <FFFF>\nendcodespacerange\n",
        );
        for chunk in used.map.iter().collect::<Vec<_>>().chunks(100) {
            cmap.push_str(&format!("{} beginbfchar\n", chunk.len()));
            for (gid, c) in chunk {
                let cp = **c as u32;
                if cp <= 0xFFFF {
                    cmap.push_str(&format!("<{gid:04X}> <{cp:04X}>\n"));
                } else {
                    let v = cp - 0x10000;
                    let hi = 0xD800 + (v >> 10);
                    let lo = 0xDC00 + (v & 0x3FF);
                    cmap.push_str(&format!("<{gid:04X}> <{hi:04X}{lo:04X}>\n"));
                }
            }
            cmap.push_str("endbfchar\n");
        }
        cmap.push_str("endcmap\nCMapName currentdict /CMap defineresource pop\nend\nend\n");
        let cmap_id = new_obj(&mut objs, stream_object("", cmap.as_bytes()));

        // Font file
        let ff_id = new_obj(&mut objs, stream_object(&format!("/Length1 {}", fe.font.data.len()), &fe.font.data));

        let bbox = fe.font.bbox_1000();
        let flags = 32 | if fe.font.italic_angle.abs() > 1.0 { 64 } else { 0 } | if fe.font.bold { 262144 } else { 0 };
        let desc = format!(
            "<< /Type /FontDescriptor /FontName /{base} /Flags {flags} /FontBBox [{:.0} {:.0} {:.0} {:.0}] /ItalicAngle {:.1} /Ascent {:.0} /Descent {:.0} /CapHeight {:.0} /StemV 80 /FontFile2 {ff_id} 0 R >>",
            bbox[0], bbox[1], bbox[2], bbox[3],
            fe.font.italic_angle,
            fe.font.ascent_1000(),
            fe.font.descent_1000(),
            fe.font.cap_1000()
        );
        let desc_id = new_obj(&mut objs, desc.into_bytes());
        let cid = format!(
            "<< /Type /Font /Subtype /CIDFontType2 /BaseFont /{base} /CIDSystemInfo << /Registry (Adobe) /Ordering (Identity) /Supplement 0 >> /FontDescriptor {desc_id} 0 R /DW 1000 /W {widths} /CIDToGIDMap /Identity >>"
        );
        let cid_id = new_obj(&mut objs, cid.into_bytes());
        let type0 = format!(
            "<< /Type /Font /Subtype /Type0 /BaseFont /{base} /Encoding /Identity-H /DescendantFonts [{cid_id} 0 R] /ToUnicode {cmap_id} 0 R >>"
        );
        let t0 = new_obj(&mut objs, type0.into_bytes());
        font_refs.push((fe.res.clone(), t0));
    }

    let mut font_dict = String::new();
    for (name, id) in &font_refs {
        font_dict.push_str(&format!("/{name} {id} 0 R "));
    }

    let mut page_ids = Vec::new();
    for page in &em.pages {
        let content = new_obj(&mut objs, stream_object("", page.as_bytes()));
        let page_obj = format!(
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 {PAGE_W:.3} {PAGE_H:.3}] /Resources << /Font << {font_dict}>> /ProcSet [/PDF /Text] >> /Contents {content} 0 R >>"
        );
        page_ids.push(new_obj(&mut objs, page_obj.into_bytes()));
    }
    let kids: String = page_ids
        .iter()
        .map(|i| format!("{i} 0 R"))
        .collect::<Vec<_>>()
        .join(" ");
    objs[1] = format!("<< /Type /Pages /Count {} /Kids [{kids}] >>", page_ids.len()).into_bytes();
    objs[0] = b"<< /Type /Catalog /Pages 2 0 R >>".to_vec();

    let info = format!(
        "<< /Title {} /Producer (NoteRift) /Creator (NoteRift native renderer) /CreationDate (D:{}) >>",
        pdf_text_string(title),
        crate::json::date_string(doc.created_at.max(crate::now_unix()))
    );
    let info_id = new_obj(&mut objs, info.into_bytes());

    // Serialise.
    let mut out: Vec<u8> = Vec::new();
    out.extend_from_slice(b"%PDF-1.7\n%\xE2\xE3\xCF\xD3\n");
    let mut offsets: Vec<usize> = vec![0];
    for (i, o) in objs.iter().enumerate() {
        offsets.push(out.len());
        out.extend_from_slice(format!("{} 0 obj\n", i + 1).as_bytes());
        out.extend_from_slice(o);
        out.extend_from_slice(b"\nendobj\n");
    }
    let xref = out.len();
    out.extend_from_slice(format!("xref\n0 {}\n", objs.len() + 1).as_bytes());
    out.extend_from_slice(b"0000000000 65535 f \n");
    for i in 1..=objs.len() {
        out.extend_from_slice(format!("{:010} 00000 n \n", offsets[i]).as_bytes());
    }
    out.extend_from_slice(
        format!(
            "trailer\n<< /Size {} /Root 1 0 R /Info {info_id} 0 R >>\nstartxref\n{xref}\n%%EOF\n",
            objs.len() + 1
        )
        .as_bytes(),
    );
    Ok(out)
}

/// A PDF text string: literal syntax for ASCII (escaping `\`, `(` and `)`),
/// UTF-16BE hex with a BOM for everything else.
fn pdf_text_string(s: &str) -> String {
    if s.is_ascii() {
        let mut out = String::with_capacity(s.len() + 2);
        out.push('(');
        for c in s.chars() {
            if matches!(c, '\\' | '(' | ')') {
                out.push('\\');
            }
            out.push(c);
        }
        out.push(')');
        out
    } else {
        let mut out = String::from("<FEFF");
        for u in s.encode_utf16() {
            out.push_str(&format!("{u:04X}"));
        }
        out.push('>');
        out
    }
}

fn stream_object(extra: &str, data: &[u8]) -> Vec<u8> {
    let mut v: Vec<u8> = Vec::with_capacity(data.len() + 128);
    v.extend_from_slice(format!("<< /Length {}{} >>\nstream\n", data.len(), extra).as_bytes());
    v.extend_from_slice(data);
    v.extend_from_slice(b"\nendstream");
    v
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::doc::Pos;

    fn sample() -> Doc {
        let mut d = Doc::new("Segoe UI", 15.0);
        d.insert_text(
            Pos::new(0, 0),
            "NoteRift exports\nMixed **formatting** text.\nBullet one\nBullet two\nNumbered\nTask open\nTask done",
        );
        d.paras[1].block.list = ListKind::Bullet;
        d.paras[2].block.list = ListKind::Bullet;
        d.paras[3].block.list = ListKind::Number;
        d.paras[4].block.list = ListKind::Number;
        d.paras[5].block.list = ListKind::Task;
        d.paras[6].block.list = ListKind::Task;
        d.paras[6].block.checked = true;
        d.paras[0].block.indent = 0;
        d.apply_fmt(Pos::new(1, 0), Pos::new(1, 8), &mut |f| {
            f.bold = true;
            f.italic = true;
            f.color = Some(Rgba::rgb(0xC8, 0x96, 0x22));
            f.highlight = Some(Rgba::rgba(0xE8, 0xB8, 0x4B, 0x66));
            f.underline = true;
        });
        d
    }

    #[test]
    fn produces_structurally_valid_pdf() {
        let d = sample();
        let bytes = export_pdf(&d).expect("pdf");
        assert!(bytes.starts_with(b"%PDF-1.7"));
        assert!(bytes.ends_with(b"%%EOF\n"));
        let text = String::from_utf8_lossy(&bytes);
        assert!(text.contains("/FontFile2"));
        assert!(text.contains("/ToUnicode"));
        assert!(text.contains("/Type /Page"));
        assert!(text.contains("Identity-H"));
        // Every xref entry must point at "<n> 0 obj" in the raw byte stream
        // (the lossy text conversion would shift offsets around binary font data).
        let pos = bytes
            .windows(9)
            .rposition(|w| w == b"startxref")
            .expect("startxref");
        let rest = &bytes[pos + 9..];
        let rest = rest.strip_prefix(b"\n").unwrap_or(rest);
        let line = rest.split(|&b| b == b'\n').next().unwrap();
        let off: usize = std::str::from_utf8(line).unwrap().trim().parse().unwrap();
        assert!(bytes[off..].starts_with(b"xref"));
        let xref_block = &bytes[off..];
        let nl = |from: &[u8]| from.iter().position(|&b| b == b'\n').map(|i| i + 1).unwrap_or(from.len());
        let header_start = nl(xref_block);
        let header_end = header_start + nl(&xref_block[header_start..]);
        let header = std::str::from_utf8(&xref_block[header_start..header_end]).unwrap();
        let count: usize = header.split_whitespace().nth(1).unwrap().parse().unwrap();
        // Skip the object-0 free entry.
        let mut at = header_end + nl(&xref_block[header_end..]);
        for i in 1..count {
            let end = at + nl(&xref_block[at..]);
            let line = std::str::from_utf8(&xref_block[at..end]).unwrap();
            let o: usize = line.split_whitespace().next().unwrap().parse().unwrap();
            assert!(
                bytes[o..].starts_with(format!("{i} 0 obj").as_bytes()),
                "object {i} offset mismatch"
            );
            at = end;
        }
    }

    #[test]
    fn title_strings_are_escaped_and_unicode_safe() {
        assert_eq!(pdf_text_string("plain"), "(plain)");
        assert_eq!(pdf_text_string("a(b)c"), "(a\\(b\\)c)");
        assert_eq!(pdf_text_string("back\\slash"), "(back\\\\slash)");
        assert_eq!(pdf_text_string("\u{2014}"), "<FEFF2014>");
    }

    #[test]
    fn unbreakable_word_wraps_inside_the_column() {
        let mut book = FontBook::new();
        let mut p = Para::new("");
        p.text.insert(
            0,
            "https://example.com/a/very/long/unbroken/path/that/cannot/possibly/fit/in/the/column/at/all",
        );
        let chunks = chunks_for(&p, &Fmt::default(), &mut book).unwrap();
        let max_w = 200.0f32;
        let chunks = split_oversized(chunks, max_w, &book);
        let lines = wrap(&chunks, max_w, &book);
        assert!(lines.len() > 1, "the word must be broken across lines");
        for line in &lines {
            let w: f32 = line.iter().map(|s| width_of(s, &book)).sum();
            assert!(w <= max_w + 0.5, "line is {w}pt wide, column is {max_w}pt");
        }
    }

    #[test]
    fn long_document_paginates() {
        let mut d = Doc::new("Segoe UI", 15.0);
        for i in 0..120 {
            d.insert_text(Pos::new(i, 0), &format!("Line {i} with a little bit of body text to force wrapping across the column."));
        }
        let bytes = export_pdf(&d).unwrap();
        let text = String::from_utf8_lossy(&bytes);
        let pages = text.matches("/Type /Page ").count();
        assert!(pages >= 3, "expected pagination, got {pages} pages");
    }
}
