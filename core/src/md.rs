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
    use crate::doc::{Fmt, Pos};

    #[test]
    fn exports_structure_and_emphasis() {
        let mut d = Doc::new("Segoe UI", 15.0);
        d.insert_text(Pos::new(0, 0), "Shopping\nMilk\nEggs\nOne\nTwo\nFix CI");
        d.paras[1].block.list = ListKind::Task;
        d.paras[2].block.list = ListKind::Task;
        d.paras[2].block.checked = true;
        d.paras[3].block.list = ListKind::Number;
        d.paras[4].block.list = ListKind::Number;
        d.paras[5].block.list = ListKind::Task;
        d.paras[1].block.indent = 1;
        d.paras[2].block.indent = 1;
        d.apply_fmt(Pos::new(0, 0), Pos::new(0, 8), &mut |f| {
            f.bold = true;
            f.highlight = Some(crate::Rgba::rgb(232, 184, 75));
        });
        d.apply_fmt(Pos::new(0, 9), Pos::new(0, 14), &mut |f| f.strike = true);

        let md = to_markdown(&d);
        let expected = "**Shopping**\n\n  - [ ] Milk\n  - [x] Eggs\n1. One\n2. Two\n- [ ] Fix CI\n";
        assert_eq!(md, expected);
        assert!(!md.contains("E8B84B"));
    }

    #[test]
    fn escapes_markdown_metacharacters() {
        let mut d = Doc::new("Segoe UI", 15.0);
        d.insert_text(Pos::new(0, 0), "a*b_c[d]");
        let md = to_markdown(&d);
        assert_eq!(md, "a\\*b\\_c\\[d\\]\n");
    }

    #[test]
    fn protects_leading_list_markers() {
        let mut d = Doc::new("Segoe UI", 15.0);
        d.insert_text(Pos::new(0, 0), "- not a list\n1. not a step\nwell-being stays");
        assert_eq!(
            to_markdown(&d),
            "\\- not a list\n\n1\\. not a step\n\nwell-being stays\n"
        );
    }

    #[test]
    fn nested_ordered_lists_restart_per_depth() {
        let mut d = Doc::new("Segoe UI", 15.0);
        d.insert_text(Pos::new(0, 0), "a\nb\nc");
        for i in 0..3 {
            d.paras[i].block.list = ListKind::Number;
        }
        d.paras[1].block.indent = 1;
        assert_eq!(to_markdown(&d), "1. a\n  1. b\n2. c\n");
    }

    #[test]
    fn indent_nests() {
        let mut d = Doc::new("Segoe UI", 15.0);
        d.insert_text(Pos::new(0, 0), "a\nb");
        d.paras[0].block.list = ListKind::Bullet;
        d.paras[1].block.list = ListKind::Bullet;
        d.paras[1].block.indent = 2;
        assert_eq!(to_markdown(&d), "- a\n    - b\n");
        let _ = Fmt::default();
    }
}
