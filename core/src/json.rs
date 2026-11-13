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
        let mut paras: