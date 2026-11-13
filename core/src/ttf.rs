//! Minimal TrueType reader: enough to embed real fonts and measure real glyphs
//! for vector PDF export (no print-to-PDF, no browser).

use std::collections::HashMap;
use std::path::{Path, PathBuf};

#[derive(Clone, Debug)]
pub struct Font {
    pub data: Vec<u8>,
    pub units_per_em: u16,
    pub ascent: i16,
    pub descent: i16,
    pub cap_height: i16,
    pub bbox: [i16; 4],
    pub italic_angle: f32,
    pub num_glyphs: u16,
    pub bold: bool,
    pub ps_name: String,
    bmp: Vec<u16>,
    groups: Vec<(u32, u32, u32)>,
    widths: Vec<u16>,
}

fn be16(d: &[u8], o: usize) -> u16 {
    u16::from_be_bytes([d[o], d[o + 1]])
}
fn bei16(d: &[u8], o: usize) -> i16 {
    be16(d, o) as i16
}
fn be32(d: &[u8], o: usize) -> u32 {
    u32::from_be_bytes([d[o], d[o + 1], d[o + 2], d[o + 3]])
}

fn table<'a>(data: &'a [u8], tag: &[u8; 4]) -> Option<&'a [u8]> {
    if data.len() < 12 {
        return None;
    }
    let num = be16(data, 4) as usize;
    for i in 0..num {
        let rec = 12 + i * 16;
        if rec + 16 > data.len() {
            break;
        }
        if &data[rec..rec + 4] == tag {
            let off = be32(data, rec + 8) as usize;
            let len = be32(data, rec + 12) as usize;
            if off + len <= data.len() {
                return Some(&data[off..off + len]);
            }
        }
    }
    None
}

impl Font {
    pub fn parse(data: Vec<u8>, ps_name: &str) -> Result<Font, String> {
        if data.len() < 12 {
            return Err("font too short".into());
        }
        let head = table(&data, b"head").ok_or("no head table")?;
        let hhea = table(&data, b"hhea").ok_or("no hhea table")?;
        let maxp = table(&data, b"maxp").ok_or("no maxp table")?;
        let hmtx = table(&data, b"hmtx").ok_or("no hmtx table")?;
        let cmap = table(&data, b"cmap").ok_or("no cmap table")?;
        let units_per_em = be16(head, 18);
        if units_per_em == 0 {
            return Err("zero unitsPerEm".into());
        }
        let bbox = [
            bei16(head, 36),
            bei16(head, 38),
            bei16(head, 40),
            bei16(head, 42),
        ];
        let mut ascent = bei16(hhea, 4);
        let mut descent = bei16(hhea, 6);
        let mut cap_height = 0i16;
        let mut bold = false;
        if let Some(os2) = table(&data, b"OS/2") {
            if os2.len() >= 72 {
                let weight = be16(os2, 4);
                bold = weight >= 600;
                let ta = bei16(os2, 68);
                let td = bei16(os2, 70);
                if ta != 0 {
                    ascent = ta;
                }
                if td != 0 {
                    descent = td;
                }
            }
            if os2.len() >= 90 {
                cap_height = bei16(os2, 88);
            }
        }
        if cap_height <= 0 {
            cap_height = (ascent as f32 * 0.72) as i16;
        }
        let italic_angle = table(&data, b"post")
            .filter(|p| p.len() >= 8)
            .map(|p| bei16(p, 4) as f32 + be16(p, 6) as f32 / 65536.0)
            .unwrap_or(0.0);
        let num_glyphs = be16(maxp, 4);
        let num_hmetrics = be16(hhea, 34).max(1);
        let mut widths = Vec::with_capacity(num_hmetrics as usize);
        for i in 0..num_hmetrics as usize {
            let o = i * 4;
            if o + 2 <= hmtx.len() {
                widths.push(be16(hmtx, o));
            } else if let Some(w) = widths.last().copied() {
                widths.push(w);
            } else {
                widths.push(units_per_em / 2);
            }
        }
        if widths.is_empty() {
            widths.push(units_per_em / 2);
        }
        let (bmp, groups) = parse_cmap(cmap)?;
        Ok(Font {
            data,
            units_per_em,
            ascent,
            descent,
            cap_height,
            bbox,
            italic_angle,
            num_glyphs,
            bold,
            ps_name: ps_name.to_string(),
            bmp,
            groups,
            widths,
        })
    }

    pub fn gid(&self, c: char) -> u16 {
        let cp = c as u32;
        if cp < 0x10000 {
            let g = self.bmp[cp as usize];
            if g != 0 {
                return g;
            }
        }
        for (a, b, g) in &self.groups {
            if cp >= *a && cp <= *b {
                return (*g + (cp - *a)) as u16;
            }
        }
        0
    }

    pub fn advance(&self, gid: u16) -> u16 {
        if (gid as usize) < self.widths.len() {
            self.widths[gid as usize]
        } else {
            *self.widths.last().unwrap()
        }
    }

    /// Advance width in 1000-unit glyph space (PDF text space).
    pub fn advance_1000(&self, gid: u16) -> f32 {
        self.advance(gid) as f32 * 1000.0 / self.units_per_em as f32
    }

    pub fn width(&self, text: &str, size: f32) -> f32 {
        let mut w = 0.0;
        for c in text.chars() {
            w += self.advance(self.gid(c)) as f32 * size / self.units_per_em as f32;
        }
        w
    }

    pub fn ascent_1000(&self) -> f32 {
        self.ascent as f32 * 1000.0 / self.units_per_em as f32
    }

    pub fn descent_1000(&self) -> f32 {
        self.descent as f32 * 1000.0 / self.units_per_em as f32
    }

    pub fn cap_1000(&self) -> f32 {
        self.cap_height as f32 * 1000.0 / self.units_per_em as f32
    }

    pub fn bbox_1000(&self) -> [f32; 4] {
        let k = 1000.0 / self.units_per_em as f32;
        [
            self.bbox[0] as f32 * k,
            self.bbox[1] as f32 * k,
            self.bbox[2] as f32 * k,
            self.bbox[3] as f32 * k,
        ]
    }
}

fn parse_cmap(cmap: &[u8]) -> Result<(Vec<u16>, Vec<(u32, u32, u32)>), String> {
    let mut bmp = vec![0u16; 0x10000];
    let mut groups: Vec<(u32, u32, u32)> = Vec::new();
    if cmap.len() < 4 {
        return Err("cmap too short".into());
    }
    let n = be16(cmap, 2) as usize;
    let mut best: Option<(u32, usize)> = None;
    for i in 0..n {
        let rec = 4 + i * 8;
        if rec + 8 > cmap.len() {
            break;
        }
        let plat = be16(cmap, rec);
        let enc = be16(cmap, rec + 2);
        let off = be32(cmap, rec + 4) as usize;
        let score = match (plat, enc) {
            (3, 10) => 100,
            (0, 4) | (0, 6) => 90,
            (3, 1) => 80,
            (0, 3) => 70,
            (3, 0) => 60,
            (1, 0) => 10,
            _ => 0,
        };
        if off + 2 <= cmap.len() {
            let fmt = be16(cmap, off);
            let s = score + if fmt == 12 { 5 } else { 0 };
            if best.map(|(b, _)| s > b).unwrap_or(true) {
                best = Some((s, off));
            }
        }
    }
    let off = best.ok_or("no usable cmap subtable")?.1;
    let fmt = be16(cmap, off);
    match fmt {
        4 => {
            if off + 14 > cmap.len() {
                return Err("bad cmap4".into());
            }
            let seg_x2 = be16(cmap, off + 6) as usize;
            let seg = seg_x2 / 2;
            let ends = off + 14;
            let starts = ends + seg_x2 + 2;
            let deltas = starts + seg_x2;
            let ranges = deltas + seg_x2;
            for s in 0..seg {
                let eo = ends + s * 2;
                let so = starts + s * 2;
                let dof = deltas + s * 2;
                let ro = ranges + s * 2;
                if ro + 2 > cmap.len() {
                    break;
                }
                let end = be16(cmap, eo) as u32;
                let start = be16(cmap, so) as u32;
                let delta = bei16(cmap, dof) as i32;
                let range_off = be16(cmap, ro) as usize;
                if start > end || end > 0xFFFE {
                    continue;
                }
                for c in start..=end {
                    let g = if range_off == 0 {
                        (c as i32 + delta) as u16
                    } else {
                        let addr = ro + range_off + 2 * (c as usize - start as usize);
                        if addr + 2 > cmap.len() {
                            0
                        } else {
                            let g0 = be16(cmap, addr) as i32;
                            if g0 == 0 {
                                0
                            } else {
                                (g0 + delta) as u16
                            }
                        }
                    };
                    bmp[c as usize] = g;
                }
            }
        }
        12 => {
            if off + 16 > cmap.len() {
                return Err("bad cmap12".into());
            }
            let ngroups = be32(cmap, off + 12) as usize;
            for i in 0..ngroups {
                let g = off + 16 + i * 12;
                if g + 12 > cmap.len() {
                    break;
                }
                let a = be32(cmap, g);
                let b = be32(cmap, g + 4);
                let sg = be32(cmap, g + 8);
                if b < a || b - a > 0x10000 {
                    continue;
                }
                if b < 0x10000 {
                    for c in a..=b {
                        bmp[c as usize] = (sg + (c - a)) as u16;
                    }
                } else {
                    groups.push((a, b, sg));
                }
            }
        }
        _ => return Err(format!("unsupported cmap format {fmt}")),
    }
    Ok((bmp, groups))
}

/// A resolved family: regular / bold / italic / bold-italic faces.
#[derive(Default)]
pub struct FaceSet {
    pub regular: Option<Font>,
    pub bold: Option<Font>,
    pub italic: Option<Font>,
    pub bold_italic: Option<Font>,
    pub family: String,
    /// True when the requested family had no embeddable face and this set is
    /// Segoe UI standing in for it.
    pub fallback: bool,
}

impl FaceSet {
    pub fn is_empty(&self) -> bool {
        self.regular.is_none()
    }

    pub fn face(&self, bold: bool, italic: bool) -> Option<&Font> {
        match (bold, italic) {
            (true, true) => self
                .bold_italic
                .as_ref()
                .or(self.bold.as_ref())
                .or(self.italic.as_ref())
                .or(self.regular.as_ref()),
            (true, false) => self.bold.as_ref().or(self.regular.as_ref()),
            (false, true) => self.italic.as_ref().or(self.regular.as_ref()),
            (false, false) => self.regular.as_ref(),
        }
    }
}

/// Windows static face files for the families offered in the font picker.
/// System face files for a family we know how to embed. `None` means the
/// family is not embeddable as a static file, so the caller must substitute.
pub fn faces_for_family(family: &str) -> Option<[&'static str; 4]> {
    let f = family.to_ascii_lowercase();
    let m = if f.starts_with("segoe ui") {
        ["segoeui.ttf", "segoeuib.ttf", "segoeuii.ttf", "segoeuiz.ttf"]
    } else if f.starts_with("calibri") {
        ["calibri.ttf", "calibrib.ttf", "calibrii.ttf", "calibriz.ttf"]
    } else if f.starts_with("arial") {
        ["arial.ttf", "arialbd.ttf", "ariali.ttf", "arialbi.ttf"]
    } else if f.starts_with("times") {
        ["times.ttf", "timesbd.ttf", "timesi.ttf", "timesbi.ttf"]
    } else if f.starts_with("georgia") {
        ["georgia.ttf", "georgiab.ttf", "georgiai.ttf", "georgiaz.ttf"]
    } else if f.starts_with("consolas") {
        ["consola.ttf", "consolab.ttf", "consolai.ttf", "consolaz.ttf"]
    } else if f.starts_with("courier") {
        ["cour.ttf", "courbd.ttf", "couri.ttf", "courbi.ttf"]
    } else if f.starts_with("verdana") {
        ["verdana.ttf", "verdanab.ttf", "verdanai.ttf", "verdanaz.ttf"]
    } else if f.starts_with("tahoma") {
        ["tahoma.ttf", "tahomabd.ttf", "tahoma.ttf", "tahomabd.ttf"]
    } else if f.starts_with("trebuchet") {
        ["trebuc.ttf", "trebucbd.ttf", "trebucit.ttf", "trebucbi.ttf"]
    } else if f.starts_with("cascadia") {
        ["CascadiaCode.ttf", "CascadiaCode.ttf", "CascadiaCode.ttf", "CascadiaCode.ttf"]
    } else if f.starts_with("cambria") {
        ["cambria.ttc", "cambriab.ttf", "cambriai.ttf", "cambriaz.ttf"]
    } else if f.starts_with("candara") {
        ["candara.ttf", "candarab.ttf", "candarai.ttf", "candaraz.ttf"]
    } else if f.starts_with("corbel") {
        ["corbel.ttf", "corbelb.ttf", "corbeli.ttf", "corbelz.ttf"]
    } else if f.starts_with("constantia") {
        ["constan.ttf", "constanb.ttf", "constani.ttf", "constanz.ttf"]
    } else if f.starts_with("palatino") {
        ["pala.ttf", "palab.ttf", "palai.ttf", "palabi.ttf"]
    } else if f.starts_with("franklin") {
        ["framd.ttf", "framdb.ttf", "framdi.ttf", "framdz.ttf"]
    } else if f.starts_with("lucida console") {
        ["lucon.ttf", "lucon.ttf", "lucon.ttf", "lucon.ttf"]
    } else if f.starts_with("lucida sans") {
        ["lsans.ttf", "lsansd.ttf", "lsansi.ttf", "lsansdi.ttf"]
    } else {
        return None;
    };
    Some(m)
}

pub fn fonts_dir() -> PathBuf {
    PathBuf::from(r"C:\Windows\Fonts")
}

pub struct FontCache {
    dir: PathBuf,
    cache: HashMap<String, Option<Font>>,
}

impl Default for FontCache {
    fn default() -> Self {
        Self::new(fonts_dir())
    }
}

impl FontCache {
    pub fn new(dir: PathBuf) -> Self {
        Self {
            dir,
            cache: HashMap::new(),
        }
    }

    fn load(&mut self, file: &str) -> Option<Font> {
        if let Some(f) = self.cache.get(file) {
            return f.clone();
        }
        let path: PathBuf = self.dir.join(file);
        let font = load_font_file(&path);
        self.cache.insert(file.to_string(), font.clone());
        font
    }

    /// Resolve a family name to four real faces, falling back to Segoe UI.
    fn load_faces(&mut self, files: &[&'static str; 4]) -> [Option<Font>; 4] {
        [
            self.load(files[0]),
            self.load(files[1]),
            self.load(files[2]),
            self.load(files[3]),
        ]
    }

    pub fn resolve(&mut self, family: &str) -> FaceSet {
        let mut set = FaceSet {
            family: family.to_string(),
            ..Default::default()
        };
        let mut fallback = false;
        match faces_for_family(family) {
            Some(files) => {
                let faces = self.load_faces(&files);
                set.regular = faces[0].clone();
                set.bold = faces[1].clone();
                set.italic = faces[2].clone();
                set.bold_italic = faces[3].clone();
                fallback = set.regular.is_none();
            }
            None => fallback = true,
        }
        // Fill anything missing (unknown family, absent face file, TTC-only
        // family) from Segoe UI, which is always present.
        let needs_fill = set.regular.is_none()
            || set.bold.is_none()
            || set.italic.is_none()
            || set.bold_italic.is_none();
        if needs_fill {
            if let Some(files) = faces_for_family("Segoe UI") {
                let faces = self.load_faces(&files);
                if set.regular.is_none() {
                    set.regular = faces[0].clone();
                }
                if set.bold.is_none() {
                    set.bold = faces[1].clone();
                }
                if set.italic.is_none() {
                    set.italic = faces[2].clone();
                }
                if set.bold_italic.is_none() {
                    set.bold_italic = faces[3].clone();
                }
            }
        }
        set.fallback = fallback;
        set
    }
}

fn load_font_file(path: &Path) -> Option<Font> {
    let data = std::fs::read(path).ok()?;
    let name = path
        .file_stem()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_else(|| "Font".into());
    // TrueType collections are not supported for PDF embedding; fall back to
    // the caller's Segoe UI path instead of failing the whole export.
    if data.len() > 12 && &data[0..4] == b"ttcf" {
        return None;
    }
    let bytes = data;
    Font::parse(bytes, &name).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_a_real_windows_font_and_measures_text() {
        let path = fonts_dir().join("segoeui.ttf");
        if !path.exists() {
            eprintln!("segoeui.ttf not present, skipping");
            return;
        }
        let f = load_font_file(&path).expect("parse segoeui.ttf");
        assert!(f.units_per_em >= 1000);
        assert!(f.num_glyphs > 100);
        let a = f.gid('A');
        assert_ne!(a, 0, "cmap must map 'A'");
        let w = f.advance(a);
        assert!(w > 0);
        assert!(f.width("Hello, world", 15.0) > 60.0);
        assert!(f.gid('é') != 0);
        assert!(f.gid('—') != 0, "em dash should be present in Segoe UI");
        assert!(f.ascent_1000() > 500.0);
    }

    #[test]
    fn resolves_families_with_fallback() {
        let mut c = FontCache::default();
        let s = c.resolve("Georgia");
        assert!(!s.is_empty());
        assert!(s.face(true, true).is_some());
        let s2 = c.resolve("No Such Font 123");
        assert!(!s2.is_empty(), "falls back to Segoe UI");
        assert!(s2.fallback, "an unknown family must be reported as substituted");
        let s3 = c.resolve("Segoe UI");
        assert!(!s3.fallback, "a known family must not be reported as substituted");
    }
}
