//! CommonMark export. Fonts, colors and highlights are dropped silently, as
//! specified; structure (lists, tasks, indent) and emphasis survive.

use crate::doc::{numbering, Doc, ListKind};

fn escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 8);
    for c in s.chars() {
        match c {
            '\\' | '*' | '_' | '`' | '[' | ']' | '<' | '>' | '~' | '|' | '#' => {
                out.push('\\');
                out.push(c);
            }
            _ => out.push(c),
        }
    }
    out
}

fn inline(text: &str, spans: &[crate::doc::Span]) -> String {
    let mut out = String::new();
    let mut cur = 0usize;
    for s in spans {
        let a = s.start.max(cur);
        let b = s.end.min(text.len());
        if b <= a {
            continue;
        }
        if a > cur && text.is_char_boundary(cur) && text.is_char_boundary(a) {
            out.push_str(&escape(&text[cur..a]));
        }
        if !(text.is_char_boundary(a) && text.is_char_boundary(b)) {
            continue;
        }
        let seg = escape(&text[a..b]);
        let lead_space = seg.starts_with(' ');
        let trail_space = seg.ends_with(' ') && seg.len() > 1;
        let core = seg.trim();
        if core.is_empty() {
            out.push_str(&seg);
            cur = b;
            continue;
        }
        let mut piece = String::new();
        if s.fmt.strike {
            piece.push_str("~~");
        }
        if s.fmt.bold {
            piece.push_str("**");
        }
        if s.fmt.italic {
            piece.push('*');
        }
        piece.push_str(core);
        if s.fmt.italic {
            piece.push('*');
        }
        if s.fmt.bold {
            piece.push_str("**");
        }
        if s.fmt.strike {
            piece.push_str("~~");
        }
        if lead_space {
            piece.insert(0, ' ');
        }
        if trail_space {
            piece.push(' ');
        }
        out.push_str(&piece);
        cur = b;
    }
    if cur < text.len() && text.is_char_boundary(cur) {
        out.push_str(&escape(&text[cur..]));
    }
    out
}

/// A plain paragraph whose first characters would be read back as a list or
/// thematic break gets its marker escaped, so structure survives a round trip.
fn protect_line_start(s: &str) -> Str