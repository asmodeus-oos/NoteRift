//! `.noterift` JSON document model — the native, lossless save format.

use crate::color::Rgba;
use crate::doc::{clip_spans, normalize_file_spans, Block, Doc, Fmt, LineHeight, ListKind, Para, Span};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FilePara {
    pub text: String,
    #[serde(default)]
    pub list: ListKind,
    #[serde(default)]
    pub indent: u8,
    #[serde(default)]
    pub line_height: LineHeight,
    #[serde(default)]
    pub checked: bool,
    #[serde(default)]
    pub spans: Vec<Span>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FileDoc {
    pub format: String,
    pub version: u32,
    pub title: String,
    pub default_font: String,
    pub default_size: f32,
    pub created_at: i64,
    pub updated_at: i64,
    pub paragraphs: Vec<FilePara>,
}

pub const FORMAT: &str = "noterift";
/// Format id written by releases before the rebrand; still readable.
pub const LEGACY_FORMAT: &str = "micanote";
pub const FORMAT_VERSION: u32 = 1;

/// PDF-style UTC date string: `YYYYMMDDHHMMSSZ`.
pub fn date_string(unix: i64) -> String {
    let secs = unix.max(0);
    let mut days = secs / 86_400;
    let mut rem = secs % 86_400;
    let hh = rem / 3600;
    rem %= 3600;
    let mm = rem / 60;
    let ss = rem % 60;
    // civil_from_days (Howard Hinnant)
    days += 719_468;
    let era = days.div_euclid(146_097);
    let doe = days.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = if m <= 2 { y + 1 } else { y };
    format!("{y:04}{m:02}{d:02}{hh:02}{mm:02}{ss:02}Z")
}

impl Doc {
    pub fn to_file_doc(&self) -> FileDoc {
        FileDoc {
            format: FORMAT.to_string(),
            version: FORMAT_VERSION,
            title: self.title.clone(),
            default_font: self.default_font.clone(),
            default_size: self.default_size,
            created_at: self.created_at,
            updated_at: self.updated_at.max(crate::now_unix()),
            paragraphs: self
                .paras
                .iter()
                .map(|p| {
                    let text = p.text.to_string();
                    let spans = if text.is_empty() {
                        Vec::new()
                    } else {
                        clip_spans(&p.spans, 0, text.len())
                    };
                    FilePara {
                        text,
                        list: p.block.list,
                        indent: p.block.indent,
                        line_height: p.block.line_height,
                        checked: p.block.checked,
                        spans,
                    }
                })
                .collect(),
        }
    }

    pub fn from_file_doc(f: FileDoc) -> Doc {
        let mut paras: Vec<Para> = Vec::with_capacity(f.paragraphs.len());
        for fp in f.paragraphs {
            let mut p = Para::new("");
            p.text.insert(0, &fp.text);
            p.spans = normalize_file_spans(&fp.text, fp.spans);
            p.block = Block {
                list: fp.list,
                indent: fp.indent.min(9),
                line_height: fp.line_height,
                checked: fp.checked,
            };
            paras.push(p);
        }
        if paras.is_empty() {
            paras.push(Para::new(""));
        }
        Doc {
            paras,
            default_font: truncate_chars(&f.default_font, 128),
            // A corrupt file can carry NaN or 1e30 here; both poison every
            // downstream line-height calculation, so clamp to a sane range.
            default_size: if f.default_size.is_finite() && f.default_size > 0.0 {
                f.default_size.clamp(6.0, 400.0)
            } else {
                15.0
            },
            title: truncate_chars(&f.title, 512),
            created_at: f.created_at,
            updated_at: f.updated_at,
            version: 1,
        }
    }

    pub fn to_json(&self) -> String {
        serde_json::to_string_pretty(&self.to_file_doc()).unwrap_or_else(|_| "{}".into())
    }

    pub fn from_json(s: &str) -> Result<Doc, String> {
        if s.len() > MAX_FILE_BYTES {
            return Err(format!(
                "file is larger than the {} MB limit",
                MAX_FILE_BYTES >> 20
            ));
        }
        let f: FileDoc =
            serde_json::from_str(s).map_err(|e| format!("invalid .noterift: {e}"))?;
        if f.format != FORMAT && f.format != LEGACY_FORMAT {
            return Err(format!("unknown format '{}'", f.format));
        }
        if f.paragraphs.len() > MAX_PARAGRAPHS {
            return Err("document has too many paragraphs".into());
        }
        let mut bytes = 0usize;
        for p in &f.paragraphs {
            bytes = bytes.saturating_add(p.text.len());
            if bytes > MAX_TEXT_BYTES {
                return Err("document text is too large".into());
            }
        }
        Ok(Doc::from_file_doc(f))
    }
}

/// Refuse files bigger than this before parsing them. NoteRift notes are text;
/// anything this large is corrupt or not ours.
pub const MAX_FILE_BYTES: usize = 64 * 1024 * 1024;
const MAX_TEXT_BYTES: usize = 64 * 1024 * 1024;
const MAX_PARAGRAPHS: usize = 200_000;

fn truncate_chars(s: &str, max: usize) -> String {
    if s.chars().count() <= max {
        s.to_string()
    } else {
        s.chars().take(max).collect()
    }
}

/// Convenience for the "Insert Task" and checklist features in tests.
pub fn task_line(text: &str, checked: bool) -> FilePara {
    FilePara {
        text: text.to_string(),
        list: ListKind::Task,
        indent: 0,
        line_height: LineHeight::P10,
        checked,
        spans: vec![Span {
            start: 0,
            end: text.len(),
            fmt: Fmt {
                highlight: Some(Rgba::rgb(232, 184, 75)),
                ..Default::default()
            },
        }],
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::doc::{Pos, Sel};

    #[test]
    fn lossless_roundtrip() {
        let mut d = Doc::new("Segoe UI Variable Text", 15.0);
        d.insert_text(Pos::new(0, 0), "Title line\nBold move\nbullet one\ntask one\n");
        d.paras[1].block.list = ListKind::Bullet;
        d.paras[1].block.indent = 1;
        d.paras[2].block.list = ListKind::Task;
        d.paras[2].block.checked = true;
        d.paras[2].block.line_height = LineHeight::P15;
        d.apply_fmt(Pos::new(0, 0), Pos::new(0, 5), &mut |f| {
            f.bold = true;
            f.color = Some(Rgba::rgb(232, 184, 75));
            f.highlight = Some(Rgba::rgb(255, 240, 180));
            f.font = Some("Georgia".into());
            f.size = Some(22.0);
            f.underline = true;
            f.italic = true;
            f.strike = true;
        });

        let json = d.to_json();
        let d2 = Doc::from_json(&json).unwrap();

        assert_eq!(d.plain_text(), d2.plain_text());
        assert_eq!(d.paras.len(), d2.paras.len());
        assert_eq!(d.default_font, d2.default_font);
        assert_eq!(d.default_size, d2.default_size);
        for (a, b) in d.paras.iter().zip(d2.paras.iter()) {
            assert_eq!(a.block, b.block);
            assert_eq!(a.spans, b.spans);
        }
        assert_eq!(d.selection_text(Sel::collapsed(Pos::new(0, 0))).len(), 0);
        // Re-serialising produces byte-identical JSON.
        assert_eq!(json, d2.to_json());
    }

    #[test]
    fn recovers_from_bad_spans() {
        let json = r##"{
          "format":"noterift","version":1,"title":"t","defaultFont":"Segoe UI","defaultSize":15,
          "createdAt":0,"updatedAt":0,
          "paragraphs":[{"text":"hello","spans":[{"start":0,"end":99,"bold":true},{"start":3,"end":5}]}]
        }"##;
        let d = Doc::from_json(json).unwrap();
        let total: usize = d.paras[0].spans.iter().map(|s| s.end - s.start).sum();
        assert_eq!(total, 5);
        assert!(d.paras[0].spans[0].fmt.bold);
    }

    #[test]
    fn clamps_degenerate_file_values() {
        let json = r##"{
          "format":"noterift","version":1,"title":"t","defaultFont":"Segoe UI","defaultSize":1e30,
          "createdAt":0,"updatedAt":0,
          "paragraphs":[{"text":"hello","spans":[],"indent":250}]
        }"##;
        let d = Doc::from_json(json).unwrap();
        assert_eq!(d.default_size, 400.0);
        assert_eq!(d.paras[0].block.indent, 9);
    }

    #[test]
    fn rejects_oversized_input() {
        let big = "x".repeat(MAX_FILE_BYTES + 1);
        assert!(Doc::from_json(&big).is_err());
    }

    #[test]
    fn memory_bytes_counts_retained_text() {
        let mut d = Doc::new("Segoe UI", 15.0);
        let base = d.memory_bytes();
        d.insert_text(Pos::new(0, 0), &"abc".repeat(1000));
        d.delete_range(Pos::new(0, 0), Pos::new(0, 900));
        // Deleted bytes stay in the piece table's original buffer.
        assert!(d.memory_bytes() > base);
        assert!(d.memory_bytes() >= 3000);
    }
}
