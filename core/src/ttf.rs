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
    let mut groups: Vec<(u32, u32, u3