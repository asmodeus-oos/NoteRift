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
fn protect_line_start(s: &str) -> String {
    let b = s.as_bytes();
    match b.first() {
        Some(b'-') | Some(b'+') if b.get(1) == Some(&b' ') => format!("\\{s}"),
        Some(c) if c.is_ascii_digit() => {
            let mut i = 0;
            while i < b.len() && b[i].is_ascii_digit() {
                i += 1;
            }
            if i > 0
                && i + 1 < b.len()
                && (b[i] == b'.' || b[i] == b')')
                && b[i + 1] == b' '
            {
                let mut out = String::with_capacity(s.len() + 1);
                out.push_str(&s[..i]);
                out.push('\\');
                out.push_str(&s[i..]);
                out
            } else {
                s.to_string()
            }
        }
        _ => s.to_string(),
    }
}

pub fn to_markdown(doc: &Doc) -> String {
    let mut out = String::new();
    let numbers = numbering(doc);

    for (pi, p) in doc.paras.iter().enumerate() {
        let text = p.text.to_string();
        let mut line = String::new();
        let indent = "  ".repeat(p.block.indent as usize);
        match p.block.list {
            ListKind::None => {
                line.push_str(&indent);
            }
            ListKind::Bullet => {
                line.push_str(&indent);
                line.push_str("- ");
            }
            ListKind::Number => {
                let num = numbers.get(pi).copied().flatten().unwrap_or(1);
                line.push_str(&indent);
                line.push_str(&format!("{num}. "));
            }
            ListKind::Task => {
                line.push_str(&indent);
                line.push_str(if p.block.checked { "- [x] " } else { "- [ ] " });
            }
        }
        let body = inline(&text, &p.spans);
        if p.block.list == ListKind::None {
            line.push_str(&protect_line_start(&body));
        } else {
            line.push_str(&body);
        }
        out.push_str(line.trim_end_matches(' '));
        out.push('\n');
        if p.block.list == ListKind::None {
            out.push('\n');
        }
    }
    // Collapse runs of blank lines and end with exactly one newline.
    while out.ends_with('\n') {
        out.pop();
    }
    if !out.is_empty() {
        out.push('\n');
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate: