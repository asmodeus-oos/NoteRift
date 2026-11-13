//! Floating surfaces: font picker, line height, colour pickers, export menu,
//! delete confirmation, print preview and the Word-style context menu.
//!
//! Everything is hand-drawn on the same Direct2D surface as the editor; each
//! popup pushes its own hit regions so the shared hit list stays authoritative.

use nrcore::color::Rgba;
use nrcore::doc::{LineHeight, ListKind};
use nrcore::theme::{Theme, HIGHLIGHT_SWATCHES, TEXT_SWATCHES};

use crate::app::App;
use crate::gfx::Gfx;
use crate::icons::{self, Icon};
use crate::ui::{Act, Cursor, Hit, Rect, TextField};

// ------------------------------------------------------------------ context menu

/// Row labels and shortcuts for the custom right-click menu.
pub const CTX_ITEMS: [(&str, &str); 10] = [
    ("Cut", "Ctrl+X"),
    ("Copy", "Ctrl+C"),
    ("Paste", "Ctrl+V"),
    ("Paste as plain text", "Ctrl+Shift+V"),
    ("Undo", "Ctrl+Z"),
    ("Redo", "Ctrl+Y"),
    ("Font\u{2026}", ""),
    ("Bullets & Numbering", "\u{203A}"),
    ("Insert task", ""),
    ("Select all", "Ctrl+A"),
];

/// Icon shown at the start of each context-menu row.
pub fn ctx_icon(i: usize) -> Option<Icon> {
    Some(match i {
        0 => Icon::Cut,
        1 => Icon::Copy,
        2 => Icon::Paste,
        3 => Icon::Paste,
        4 => Icon::Undo,
        5 => Icon::Redo,
        6 => Icon::FontFamily,
        7 => Icon::BulletList,
        8 => Icon::Checklist,
        9 => Icon::SelectAll,
        _ => return None,
    })
}

/// Index of the item that opens the nested submenu.
pub const CTX_SUB_INDEX: usize = 7;

pub const CTX_SUB_ITEMS: [&str; 5] = [
    "Bulleted list",
    "Numbered list",
    "Remove list",
    "Increase indent",
    "Decrease indent",
];

pub fn ctx_item_action(i: usize) -> Option<Act> {
    Some(match i {
        0 => Act::Cut,
        1 => Act::Copy,
        2 => Act::Paste,
        3 => Act::PastePlain,
        4 => Act::Undo,
        5 => Act::Redo,
        6 => Act::FontPicker,
        7 => Act::SubMenuOpen,
        8 => Act::InsertTask,
        9 => Act::SelectAll,
        _ => return None,
    })
}

pub fn sub_item_action(i: usize) -> Option<Act> {
    Some(match i {
        0 => Act::SubBullet,
        1 => Act::SubNumber,
        2 => Act::SubNone,
        3 => Act::SubIndentInc,
        4 => Act::SubIndentDec,
        _ => return None,
    })
}

// ---------------------------------------------------------------------- popup

pub enum Popup {
    Font { search: TextField, scroll: f32 },
    LineHeight,
    TextColor(TextField),
    Highlight(TextField),
    Export,
    ConfirmDelete,
    Print(PrintState),
    Context { at: (f32, f32), sub: bool, sel: usize },
}

/// Everything the custom print sheet needs to hold while it is open.
pub struct PrintState {
    pub page: usize,
    /// Every printer the spooler reports, plus the `Microsoft Print to PDF`
    /// fallback so the list is never empty.
    pub printers: Vec<String>,
    pub selected: usize,
    pub copies: u32,
    pub current_only: bool,
    pub picker: bool,
}

impl PrintState {
    pub fn new() -> PrintState {
        let mut printers = crate::win::printers();
        if printers.is_empty() {
            printers.push("Microsoft Print to PDF".to_string());
        }
        PrintState {
            page: 0,
            printers,
            selected: 0,
            copies: 1,
            current_only: false,
            picker: false,
        }
    }

    pub fn printer(&self) -> &str {
        self.printers
            .get(self.selected)
            .map(|s| s.as_str())
            .unwrap_or("Microsoft Print to PDF")
    }
}

// --------------------------------------------------------------------- helpers

fn panel(gfx: &mut Gfx, theme: &Theme, r: Rect) {
    gfx.fill_rrect(r.offset(0.0, 5.0), 10.0, theme.shadow.mul_alpha(0.55));
    gfx.fill_rrect(r, 10.0, theme.raised);
    gfx.stroke_rrect(r, 10.0, theme.raised_border, 1.0);
}

fn backdrop(gfx: &mut Gfx, theme: &Theme, r: Rect) {
    let a = if theme.dark { 0x58 } else { 0x30 };
    gfx.fill_rect(r, Rgba::rgba(0, 0, 0, a));
}

fn blink(now: f64) -> bool {
    (now % 1.06) < 0.55
}

fn clamp_pos(x: f32, y: f32, w: f32, h: f32, sw: f32, sh: f32) -> (f32, f32) {
    let x = x.min((sw - w - 8.0).max(8.0)).max(8.0);
    let y = y.min((sh - h - 8.0).max(8.0)).max(8.0);
    (x, y)
}

fn push(hits: &mut Vec<Hit>, r: Rect, act: Act, cursor: Cursor) {
    hits.push(Hit {
        rect: r,
        act,
        cursor,
    });
}

fn hover_row(app: &App, r: Rect) -> bool {
    r.contains(app.mouse.0, app.mouse.1)
}

/// Row background used by every menu-style popup.
fn row_bg(gfx: &mut Gfx, theme: &Theme, app: &App, r: Rect, hot: bool) {
    if hot {
        gfx.fill_rrect(r, 6.0, theme.control_hover);
    }
    let _ = app;
}

/// A field-like sunken box with a caret. Returns the text origin.
fn field_box(
    gfx: &mut Gfx,
    theme: &Theme,
    r: Rect,
    text: &str,
    placeholder: &str,
    cursor: usize,
    focus: bool,
    now: f64,
) {
    gfx.fill_rrect(r, 7.0, theme.sunken);
    gfx.stroke_rrect(r, 7.0, if focus { theme.accent_soft } else { theme.hairline }, 1.0);
    let shown = if text.is_empty() {
        (placeholder, theme.text_faint)
    } else {
        (text, theme.text)
    };
    let tx = r.x + 10.0;
    gfx.draw_text(
        shown.0,
        Rect::new(tx, r.y + (r.h - 18.0) * 0.5, r.w - 20.0, 18.0),
        "Segoe UI",
        12.5,
        false,
        false,
        shown.1,
        0,
    );
    if focus && blink(now) {
        let (cw, _) = gfx.measure_text(&text[..cursor.min(text.len())], "Segoe UI", 12.5, false, false);
        gfx.fill_rect(
            Rect::new(tx + cw + 0.5, r.y + (r.h - 16.0) * 0.5, 1.2, 16.0),
            theme.caret,
        );
    }
}

fn button(
    gfx: &mut Gfx,
    theme: &Theme,
    app: &App,
    hits: &mut Vec<Hit>,
    r: Rect,
    label: &str,
    act: Act,
    primary: bool,
    danger: bool,
) {
    let hot = hover_row(app, r);
    let base = if primary {
        if hot {
            theme.accent_strong
        } else {
            theme.accent
        }
    } else if danger {
        if hot {
            theme.danger
        } else {
            theme.danger.mul_alpha(0.88)
        }
    } else if hot {
        theme.control_hover
    } else {
        theme.sunken
    };
    gfx.fill_rrect(r, 8.0, base);
    if !primary && !danger {
        gfx.stroke_rrect(r, 8.0, theme.hairline, 1.0);
    }
    let col = if primary {
        theme.text_on_accent
    } else if danger {
        Rgba::WHITE
    } else {
        theme.text
    };
    gfx.draw_text(
        label,
        Rect::new(r.x + 6.0, r.y + (r.h - 18.0) * 0.5, r.w - 12.0, 18.0),
        "Segoe UI",
        12.5,
        primary,
        false,
        col,
        1,
    );
    push(hits, r, act, Cursor::Hand);
}

// -------------------------------------------------------------------- find bar

fn icon_button(
    gfx: &mut Gfx,
    theme: &Theme,
    app: &App,
    hits: &mut Vec<Hit>,
    r: Rect,
    icon: Icon,
    act: Act,
) {
    let hot = hover_row(app, r);
    if hot {
        gfx.fill_rrect(r, 6.0, theme.control_hover);
    }
    let isz = (r.h * 0.42).clamp(12.0, 17.0);
    icons::icon(
        gfx,
        icon,
        Rect::new(r.x + (r.w - isz) * 0.5, r.y + (r.h - isz) * 0.5, isz, isz),
        if hot { theme.text } else { theme.text_muted },
    );
    push(hits, r, act, Cursor::Hand);
}

/// Floating, non-modal find & replace strip. It only claims the regions it
/// paints, so the canvas behind it keeps working.
pub fn find_bar(app: &App, gfx: &mut Gfx, hits: &mut Vec<Hit>, now: f64) {
    let tab = app.tab();
    if !tab.find.open {
        return;
    }
    let theme = app.theme.clone();
    let canvas = app.canvas_rect;
    let w = 640.0f32;
    let h = 152.0f32;
    let r = Rect::new(
        (canvas.right() - w - 22.0).max(12.0),
        canvas.y + 14.0,
        w,
        h,
    );
    push(hits, r, Act::None, Cursor::Arrow);
    panel(gfx, &theme, r);

    // Header: title on the left, live match counter on the right.
    gfx.draw_text(
        "Find & replace",
        Rect::new(r.x + 18.0, r.y + 15.0, 200.0, 18.0),
        "Segoe UI",
        12.5,
        true,
        false,
        theme.text,
        0,
    );

    let row1 = r.y + 44.0;
    let row2 = r.y + 96.0;
    let fw = 396.0f32;
    let fx = r.x + 18.0;

    let q = Rect::new(fx, row1, fw, 36.0);
    field_box(
        gfx,
        &theme,
        q,
        &tab.find.query.value,
        tab.find.query.placeholder,
        tab.find.query.cursor,
        tab.find.focus == Some(false),
        now,
    );
    icons::icon(
        gfx,
        Icon::Search,
        Rect::new(q.right() - 26.0, q.y + 11.0, 14.0, 14.0),
        theme.text_faint,
    );
    push(hits, q, Act::FocusFindQuery, Cursor::IBeam);

    // Live match counter: current / total.
    let total = tab.find.matches.len();
    let label = if total == 0 {
        "0/0".to_string()
    } else {
        format!("{}/{}", tab.find.current + 1, total)
    };
    gfx.draw_text(
        &label,
        Rect::new(r.right() - 130.0, r.y + 15.0, 112.0, 18.0),
        "Segoe UI",
        12.0,
        false,
        false,
        if total == 0 {
            theme.text_faint
        } else {
            theme.text_muted
        },
        2,
    );

    let close = Rect::new(r.right() - 50.0, row1, 32.0, 36.0);
    let next = Rect::new(close.x - 38.0, close.y, 32.0, 36.0);
    let prev = Rect::new(next.x - 38.0, close.y, 32.0, 36.0);
    icon_button(gfx, &theme, app, hits, prev, Icon::ChevronUp, Act::FindPrev);
    icon_button(gfx, &theme, app, hits, next, Icon::ChevronDown, Act::FindNext);
    icon_button(gfx, &theme, app, hits, close, Icon::Close, Act::FindClose);

    let rep = Rect::new(fx, row2, fw, 36.0);
    field_box(
        gfx,
        &theme,
        rep,
        &tab.find.replace.value,
        tab.find.replace.placeholder,
        tab.find.replace.cursor,
        tab.find.focus == Some(true),
        now,
    );
    push(hits, rep, Act::FocusFindReplace, Cursor::IBeam);

    button(
        gfx,
        &theme,
        app,
        hits,
        Rect::new(r.x + 426.0, row2, 92.0, 36.0),
        "Replace",
        Act::FindReplaceOne,
        false,
        false,
    );
    button(
        gfx,
        &theme,
        app,
        hits,
        Rect::new(r.x + 526.0, row2, 96.0, 36.0),
        "Replace All",
        Act::FindReplaceAll,
        true,
        false,
    );
}

// ------------------------------------------------------------------------ paint

pub fn paint(app: &App, gfx: &mut Gfx, hits: &mut Vec<Hit>, now: f64) {
    let theme = app.theme.clone();
    let w = gfx.width;
    let h = gfx.height;
    match &app.popup {
        None => {}
        Some(Popup::Font { search, scroll }) => {
            font_picker(app, gfx, hits, now, &theme, w, h, search, *scroll)
        }
        Some(Popup::LineHeight) => line_height(app, gfx, hits, &theme, w, h),
        Some(Popup::TextColor(tf)) => color_picker(app, gfx, hits, now, &theme, w, h, tf, false),
        Some(Popup::Highlight(tf)) => color_picker(app, gfx, hits, now, &theme, w, h, tf, true),
        Some(Popup::Export) => export_menu(app, gfx, hits, &theme, w, h),
        Some(Popup::ConfirmDelete) => confirm_delete(app, gfx, hits, &theme, w, h),
        Some(Popup::Print(st)) => print_sheet(app, gfx, hits, &theme, w, h, st),
        Some(Popup::Context { at, sub, sel }) => {
            context_menu(app, gfx, hits, &theme, w, h, *at, *sub, *sel)
        }
    }
}

// -------------------------------------------------------------------- font menu

fn font_picker(
    app: &App,
    gfx: &mut Gfx,
    hits: &mut Vec<Hit>,
    now: f64,
    theme: &Theme,
    w: f32,
    h: f32,
    search: &TextField,
    scroll: f32,
) {
    let fonts = app.filtered_fonts();
    let anchor = app
        .hit_act(Act::FontPicker)
        .unwrap_or(Rect::new(14.0, 88.0, 158.0, 30.0));
    let width = 318.0f32;
    let height = 392.0f32;
    let (x, y) = clamp_pos(anchor.x, anchor.bottom() + 6.0, width, height, w, h);
    let r = Rect::new(x, y, width, height);

    push(hits, Rect::new(0.0, 0.0, w, h), Act::Dismiss, Cursor::Arrow);
    panel(gfx, theme, r);
    gfx.draw_text(
        "Font",
        Rect::new(r.x + 14.0, r.y + 10.0, 120.0, 18.0),
        "Segoe UI Variable Display",
        13.0,
        true,
        false,
        theme.text,
        0,
    );
    let count = format!("{} families", fonts.len());
    gfx.draw_text(
        &count,
        Rect::new(r.right() - 130.0, r.y + 11.0, 116.0, 16.0),
        "Segoe UI",
        11.0,
        false,
        false,
        theme.text_faint,
        2,
    );

    let fld = Rect::new(r.x + 10.0, r.y + 34.0, r.w - 20.0, 32.0);
    field_box(
        gfx,
        theme,
        fld,
        &search.value,
        search.placeholder,
        search.cursor,
        true,
        now,
    );
    icons::icon(
        gfx,
        Icon::Search,
        Rect::new(fld.right() - 25.0, fld.y + 9.0, 14.0, 14.0),
        theme.text_faint,
    );
    push(hits, fld, Act::FocusFontSearch, Cursor::IBeam);

    let list = Rect::new(r.x + 6.0, r.y + 74.0, r.w - 12.0, r.h - 84.0);
    let row_h = 38.0;
    let max_scroll = ((fonts.len() as f32 * row_h) - list.h).max(0.0);
    let scroll = scroll.clamp(0.0, max_scroll);
    gfx.clip(list);
    let first = (scroll / row_h).floor().max(0.0) as usize;
    let last = ((scroll + list.h) / row_h).ceil() as usize + 1;
    let current = app
        .eff_fmt()
        .font
        .clone()
        .unwrap_or_else(|| app.tab().doc.default_font.clone());
    for i in first..last.min(fonts.len()) {
        let name = &fonts[i];
        let ry = list.y + i as f32 * row_h - scroll;
        let rr = Rect::new(list.x + 4.0, ry + 1.0, list.w - 12.0, row_h - 2.0);
        let hot = hover_row(app, rr);
        row_bg(gfx, theme, app, rr, hot);
        if *name == current {
            gfx.fill_rrect(
                Rect::new(rr.x + 1.0, rr.y + 8.0, 2.5, rr.h - 16.0),
                1.2,
                theme.accent,
            );
        }
        gfx.draw_text(
            name,
            Rect::new(rr.x + 12.0, rr.y + 5.0, rr.w - 78.0, 20.0),
            name,
            13.5,
            false,
            false,
            if hot { theme.text } else { theme.text_muted },
            0,
        );
        gfx.draw_text(
            "Ag",
            Rect::new(rr.right() - 54.0, rr.y + 4.0, 48.0, 22.0),
            name,
            15.0,
            false,
            false,
            theme.text_faint,
            2,
        );
        push(hits, rr, Act::FontItem(i), Cursor::Hand);
    }
    if fonts.is_empty() {
        gfx.draw_text(
            "No fonts match",
            Rect::new(list.x + 10.0, list.y + 10.0, list.w - 20.0, 20.0),
            "Segoe UI",
            12.0,
            false,
            false,
            theme.text_faint,
            0,
        );
    }
    gfx.unclip();

    if max_scroll > 0.0 {
        let track = Rect::new(r.right() - 8.0, list.y, 4.0, list.h);
        gfx.fill_rrect(track, 2.0, theme.hairline);
        let frac = list.h / (fonts.len() as f32 * row_h).max(1.0);
        let th = (track.h * frac).max(24.0);
        let ty = track.y + (track.h - th) * (scroll / max_scroll).clamp(0.0, 1.0);
        gfx.fill_rrect(Rect::new(track.x, ty, 4.0, th), 2.0, theme.scrollbar);
    }
}

// ----------------------------------------------------------------- line height

fn line_height(app: &App, gfx: &mut Gfx, hits: &mut Vec<Hit>, theme: &Theme, w: f32, h: f32) {
    let anchor = app
        .hit_act(Act::LineHeight)
        .unwrap_or(Rect::new(200.0, 88.0, 30.0, 30.0));
    let width = 208.0f32;
    let row_h = 34.0f32;
    let height = 26.0 + row_h * LineHeight::ALL.len() as f32;
    let (x, y) = clamp_pos(anchor.x - width + anchor.w, anchor.bottom() + 6.0, width, height, w, h);
    let r = Rect::new(x, y, width, height);
    push(hits, Rect::new(0.0, 0.0, w, h), Act::Dismiss, Cursor::Arrow);
    panel(gfx, theme, r);
    gfx.draw_text(
        "Line height",
        Rect::new(r.x + 14.0, r.y + 9.0, 150.0, 16.0),
        "Segoe UI",
        11.0,
        true,
        false,
        theme.text_faint,
        0,
    );
    let block = app.tab().doc.block_at(app.tab().sel.caret);
    for (i, lh) in LineHeight::ALL.iter().enumerate() {
        let rr = Rect::new(r.x + 6.0, r.y + 26.0 + i as f32 * row_h, r.w - 12.0, row_h - 2.0);
        let hot = hover_row(app, rr);
        row_bg(gfx, theme, app, rr, hot);
        gfx.draw_text(
            lh.label(),
            Rect::new(rr.x + 12.0, rr.y + 7.0, rr.w - 48.0, 18.0),
            "Segoe UI",
            12.5,
            false,
            false,
            theme.text,
            0,
        );
        if block.line_height == *lh {
            gfx.fill_circle(rr.right() - 18.0, rr.y + rr.h * 0.5, 3.2, theme.accent);
        }
        push(hits, rr, Act::LineHeightItem(i), Cursor::Hand);
    }
}


fn color_picker(
    app: &App,
    gfx: &mut Gfx,
    hits: &mut Vec<Hit>,
    now: f64,
    theme: &Theme,
    w: f32,
    h: f32,
    tf: &TextField,
    highlight: bool,
) {
    let anchor_act = if highlight {
        Act::HighlightColor
    } else {
        Act::TextColor
    };
    let anchor = app
        .hit_act(anchor_act)
        .unwrap_or(Rect::new(300.0, 88.0, 30.0, 30.0));
    let width = 264.0f32;
    let sw = 34.0f32;
    let gap = 8.0f32;
    let cols = 6usize;
    let rows = 2usize;
    let grid_h = rows as f32 * sw + (rows as f32 - 1.0) * gap;
    let height = 46.0 + grid_h + 54.0;
    // Centred on its toolbar button, not edge-aligned.
    let (x, y) = clamp_pos(
        anchor.x + (anchor.w - width) * 0.5,
        anchor.bottom() + 6.0,
        width,
        height,
        w,
        h,
    );
    let r = Rect::new(x, y, width, height);
    push(hits, Rect::new(0.0, 0.0, w, h), Act::Dismiss, Cursor::Arrow);
    panel(gfx, theme, r);
    gfx.draw_text(
        if highlight { "Highlight" } else { "Text colour" },
        Rect::new(r.x + 14.0, r.y + 9.0, 160.0, 18.0),
        "Segoe UI Variable Display",
        13.0,
        true,
        false,
        theme.text,
        0,
    );
    let current = if highlight {
        app.eff_fmt().highlight
    } else {
        app.eff_fmt().color
    };
    if let Some(c) = current {
        gfx.fill_rrect(
            Rect::new(r.right() - 46.0, r.y + 9.0, 32.0, 18.0),
            5.0,
            c,
        );
        gfx.stroke_rrect(
            Rect::new(r.right() - 46.0, r.y + 9.0, 32.0, 18.0),
            5.0,
            theme.hairline_strong,
            1.0,
        );
    }

    let grid_x = r.x + (r.w - (cols as f32 * sw + (cols as f32 - 1.0) * gap)) * 0.5;
    let grid_y = r.y + 40.0;
    let swatches: &[Rgba] = if highlight {
        &HIGHLIGHT_SWATCHES
    } else {
        &TEXT_SWATCHES
    };
    for i in 0..(cols * rows).min(swatches.len()) {
        let cx = grid_x + (i % cols) as f32 * (sw + gap);
        let cy = grid_y + (i / cols) as f32 * (sw + gap);
        let sr = Rect::new(cx, cy, sw, sw);
        let hot = hover_row(app, sr);
        let c = swatches[i];
        if c.3 < 255 {
            // checkerboard under translucent swatches
            gfx.fill_rrect(sr, 7.0, theme.card);
            let half = sw * 0.5;
            gfx.fill_rect(Rect::new(sr.x, sr.y, half, half), Rgba::rgba(0, 0, 0, 0x10));
            gfx.fill_rect(
                Rect::new(sr.x + half, sr.y + half, half, half),
                Rgba::rgba(0, 0, 0, 0x10),
            );
        }
        gfx.fill_rrect(sr, 7.0, c);
        gfx.stroke_rrect(
            sr,
            7.0,
            if hot {
                theme.accent
            } else {
                theme.hairline_strong
            },
            if hot { 2.0 } else { 1.0 },
        );
        push(
            hits,
            sr,
            if highlight {
                Act::SwatchHighlight(i)
            } else {
                Act::SwatchText(i)
            },
            Cursor::Hand,
        );
    }

    let fy = grid_y + grid_h + 14.0;
    let fld = Rect::new(r.x + 10.0, fy, r.w - 92.0, 32.0);
    field_box(gfx, theme, fld, &tf.value, tf.placeholder, tf.cursor, true, now);
    push(hits, fld, Act::FocusHex, Cursor::IBeam);
    let btn = Rect::new(r.right() - 76.0, fy, 66.0, 32.0);
    button(
        gfx,
        theme,
        app,
        hits,
        btn,
        "Apply",
        if highlight {
            Act::HexApplyHighlight
        } else {
            Act::HexApplyText
        },
        true,
        false,
    );
}

// --------------------------------------------------------------------- export

fn export_menu(app: &App, gfx: &mut Gfx, hits: &mut Vec<Hit>, theme: &Theme, w: f32, h: f32) {
    let anchor = app
        .hit_act(Act::Export)
        .unwrap_or(Rect::new(760.0, 88.0, 30.0, 30.0));
    let width = 246.0f32;
    let row_h = 46.0f32;
    let height = 52.0 + row_h * 4.0;
    let (x, y) = clamp_pos(anchor.x - width + anchor.w, anchor.bottom() + 6.0, width, height, w, h);
    let r = Rect::new(x, y, width, height);
    push(hits, Rect::new(0.0, 0.0, w, h), Act::Dismiss, Cursor::Arrow);
    panel(gfx, theme, r);
    gfx.draw_text(
        "Share & export",
        Rect::new(r.x + 14.0, r.y + 9.0, 150.0, 16.0),
        "Segoe UI",
        11.0,
        true,
        false,
        theme.text_faint,
        0,
    );
    let items = [
        ("PDF document", "Vector text, selectable, A4"),
        ("Markdown", "CommonMark, drops styling"),
        ("Plain text", "Unstyled .txt, no formatting"),
        ("JSON", "Lossless .noterift model"),
    ];
    for (i, (name, sub)) in items.iter().enumerate() {
        let rr = Rect::new(r.x + 6.0, r.y + 30.0 + i as f32 * row_h, r.w - 12.0, row_h - 4.0);
        let hot = hover_row(app, rr);
        row_bg(gfx, theme, app, rr, hot);
        gfx.draw_text(
            name,
            Rect::new(rr.x + 12.0, rr.y + 4.0, rr.w - 24.0, 18.0),
            "Segoe UI",
            12.5,
            false,
            false,
            theme.text,
            0,
        );
        gfx.draw_text(
            sub,
            Rect::new(rr.x + 12.0, rr.y + 21.0, rr.w - 24.0, 16.0),
            "Segoe UI",
            10.5,
            false,
            false,
            theme.text_faint,
            0,
        );
        if hot {
            gfx.fill_rrect(
                Rect::new(rr.right() - 22.0, rr.y + rr.h * 0.5 - 2.0, 4.0, 4.0),
                2.0,
                theme.accent,
            );
        }
        push(hits, rr, Act::ExportItem(i), Cursor::Hand);
    }
}

// -------------------------------------------------------------------- dialogs

fn confirm_delete(app: &App, gfx: &mut Gfx, hits: &mut Vec<Hit>, theme: &Theme, w: f32, h: f32) {
    let all = Rect::new(0.0, 0.0, w, h);
    backdrop(gfx, theme, all);
    push(hits, all, Act::Dismiss, Cursor::Arrow);
    let r = Rect::new((w - 400.0) * 0.5, (h - 190.0) * 0.5, 400.0, 190.0);
    panel(gfx, theme, r);
    icons::icon(
        gfx,
        Icon::Trash,
        Rect::new(r.x + 20.0, r.y + 20.0, 18.0, 18.0),
        theme.danger,
    );
    let saved = !app.tab().path.as_os_str().is_empty();
    gfx.draw_text(
        if saved {
            "Delete this note?"
        } else {
            "Discard this note?"
        },
        Rect::new(r.x + 48.0, r.y + 18.0, r.w - 68.0, 22.0),
        "Segoe UI Variable Display",
        15.5,
        true,
        false,
        theme.text,
        0,
    );
    let body = if saved {
        "The file moves to the Recycle Bin, where you can restore it."
    } else {
        "This note has never been saved. Closing it discards its contents."
    };
    gfx.draw_text_wrapped(
        body,
        Rect::new(r.x + 48.0, r.y + 46.0, r.w - 72.0, 52.0),
        "Segoe UI",
        12.0,
        false,
        false,
        theme.text_muted,
    );
    let name = app.tab().title();
    gfx.draw_text(
        &name,
        Rect::new(r.x + 48.0, r.y + 98.0, r.w - 72.0, 18.0),
        "Segoe UI",
        12.0,
        true,
        false,
        theme.text,
        0,
    );
    let cancel = Rect::new(r.right() - 210.0, r.bottom() - 50.0, 92.0, 34.0);
    let del = Rect::new(r.right() - 108.0, r.bottom() - 50.0, 92.0, 34.0);
    button(gfx, theme, app, hits, cancel, "Cancel", Act::ConfirmDeleteNo, false, false);
    button(
        gfx,
        theme,
        app,
        hits,
        del,
        if saved { "Delete" } else { "Discard" },
        Act::ConfirmDeleteYes,
        false,
        true,
    );
}

fn print_sheet(
    app: &App,
    gfx: &mut Gfx,
    hits: &mut Vec<Hit>,
    theme: &Theme,
    w: f32,
    h: f32,
    st: &PrintState,
) {
    let all = Rect::new(0.0, 0.0, w, h);
    backdrop(gfx, theme, all);
    push(hits, all, Act::Dismiss, Cursor::Arrow);

    let cw = 764.0f32.min(w - 48.0);
    let ch = 460.0f32.min(h - 48.0);
    let r = Rect::new((w - cw) * 0.5, (h - ch) * 0.5, cw, ch);
    panel(gfx, theme, r);

    // ---- header
    gfx.draw_text(
        "Print",
        Rect::new(r.x + 28.0, r.y + 20.0, 200.0, 24.0),
        "Segoe UI Variable Display",
        17.0,
        true,
        false,
        theme.text,
        0,
    );
    let title = app.tab().title();
    gfx.draw_text(
        &title,
        Rect::new(r.x + 28.0, r.y + 46.0, cw - 120.0, 16.0),
        "Segoe UI",
        11.5,
        false,
        false,
        theme.text_faint,
        0,
    );
    let close = Rect::new(r.right() - 44.0, r.y + 16.0, 28.0, 28.0);
    if hover_row(app, close) {
        gfx.fill_rrect(close, 6.0, theme.control_hover);
    }
    icons::icon(gfx, Icon::Close, close.inset(7.0, 7.0), theme.text_muted);
    push(hits, close, Act::PrintClose, Cursor::Hand);
    gfx.line(
        r.x + 28.0,
        r.y + 74.0,
        r.right() - 28.0,
        r.y + 74.0,
        theme.hairline,
        1.0,
    );

    // ---- paper preview (left)
    let pw = 246.0f32;
    let ph = 312.0f32;
    let paper = Rect::new(r.x + 28.0, r.y + 96.0, pw, ph);
    gfx.fill_rrect(paper.offset(0.0, 4.0), 6.0, theme.shadow.mul_alpha(0.40));
    gfx.fill_rect(paper, Rgba::WHITE);
    gfx.stroke_rect(paper, Rgba::rgba(0, 0, 0, 0x1A), 1.0);
    // The preview is 246 px wide: thousands of characters are never visible,
    // and shaping the whole note here runs on the paint path every frame.
    const PREVIEW_CHARS: usize = 3000;
    let mut text = String::new();
    let mut used = 0usize;
    'paras: for (i, p) in app.tab().doc.paras.iter().enumerate() {
        if i > 0 {
            text.push('\n');
        }
        for ch in p.str().chars() {
            if used >= PREVIEW_CHARS {
                break 'paras;
            }
            text.push(ch);
            used += 1;
        }
    }
    gfx.clip(paper.inset(1.0, 1.0));
    gfx.draw_text_wrapped(
        &text,
        Rect::new(paper.x + 24.0, paper.y + 26.0, paper.w - 48.0, paper.h - 46.0),
        "Segoe UI",
        6.6,
        false,
        false,
        Rgba::rgb(0x1A, 0x1A, 0x1C),
    );
    gfx.unclip();
    gfx.draw_text(
        "Preview",
        Rect::new(paper.x, paper.bottom() + 10.0, pw, 16.0),
        "Segoe UI",
        10.5,
        false,
        false,
        theme.text_faint,
        1,
    );

    // ---- settings (right)
    let rx = r.x + 304.0;
    let rw = r.right() - 28.0 - rx;
    let caption = |gfx: &mut Gfx, s: &str, x: f32, y: f32| {
        gfx.draw_text(
            s,
            Rect::new(x, y, 200.0, 14.0),
            "Segoe UI",
            10.5,
            true,
            false,
            theme.text_faint,
            0,
        );
    };

    let ry = r.y + 96.0;
    caption(gfx, "PRINTER", rx, ry);
    let field = Rect::new(rx, ry + 18.0, rw, 40.0);
    let field_hot = hover_row(app, field);
    gfx.fill_rrect(field, 8.0, theme.sunken);
    gfx.stroke_rrect(
        field,
        8.0,
        if field_hot || st.picker {
            theme.accent_soft
        } else {
            theme.hairline
        },
        1.0,
    );
    icons::icon(
        gfx,
        Icon::Printer,
        Rect::new(field.x + 12.0, field.y + 12.0, 16.0, 16.0),
        theme.text_muted,
    );
    let name = st.printer();
    let mut shown = name.to_string();
    while gfx
        .measure_text(&shown, "Segoe UI", 12.5, false, false)
        .0
        > rw - 62.0
        && shown.len() > 4
    {
        shown.pop();
    }
    if shown != name {
        shown.push('\u{2026}');
    }
    gfx.draw_text(
        &shown,
        Rect::new(field.x + 36.0, field.y + 11.0, rw - 74.0, 20.0),
        "Segoe UI",
        12.5,
        false,
        false,
        theme.text,
        0,
    );
    icons::icon(
        gfx,
        if st.picker {
            Icon::ChevronUp
        } else {
            Icon::ChevronDown
        },
        Rect::new(field.right() - 26.0, field.y + 14.0, 14.0, 14.0),
        theme.text_faint,
    );
    push(hits, field, Act::PrintPicker, Cursor::Hand);

    if st.picker {
        let row_h = 34.0f32;
        let list_h = (st.printers.len() as f32 * row_h + 10.0).min(178.0);
        let list = Rect::new(rx, field.bottom() + 4.0, rw, list_h);
        panel(gfx, theme, list);
        gfx.clip(list.inset(4.0, 4.0));
        for (i, pname) in st.printers.iter().enumerate() {
            let rr = Rect::new(
                list.x + 5.0,
                list.y + 5.0 + i as f32 * row_h,
                list.w - 10.0,
                row_h,
            );
            if rr.bottom() > list.bottom() - 4.0 {
                break;
            }
            let hot = hover_row(app, rr);
            if hot {
                gfx.fill_rrect(rr, 6.0, theme.control_hover);
            }
            gfx.draw_text(
                pname,
                Rect::new(rr.x + 10.0, rr.y + 7.0, rr.w - 44.0, 20.0),
                "Segoe UI",
                12.0,
                i == st.selected,
                false,
                if i == st.selected {
                    theme.text
                } else {
                    theme.text_muted
                },
                0,
            );
            if i == st.selected {
                gfx.fill_circle(rr.right() - 20.0, rr.y + rr.h * 0.5, 3.2, theme.accent);
            }
            push(hits, rr, Act::PrintItem(i), Cursor::Hand);
        }
        gfx.unclip();
    }

    // copies and page range each get their own column
    let row = if st.picker {
        r.y + 96.0 + 18.0 + 40.0 + 12.0 + 178.0
    } else {
        r.y + 96.0 + 18.0 + 40.0 + 28.0
    };
    caption(gfx, "COPIES", rx, row);
    let step = Rect::new(rx, row + 18.0, 132.0, 38.0);
    gfx.fill_rrect(step, 8.0, theme.sunken);
    gfx.stroke_rrect(step, 8.0, theme.hairline, 1.0);
    let dec = Rect::new(step.x + 3.0, step.y + 3.0, 34.0, 32.0);
    let inc = Rect::new(step.right() - 37.0, step.y + 3.0, 34.0, 32.0);
    for (br, act, ic) in [
        (dec, Act::PrintCopiesDec, Icon::Min),
        (inc, Act::PrintCopiesInc, Icon::Plus),
    ] {
        if hover_row(app, br) {
            gfx.fill_rrect(br, 6.0, theme.control_hover);
        }
        icons::icon(
            gfx,
            ic,
            Rect::new(
                br.x + (br.w - 14.0) * 0.5,
                br.y + (br.h - 14.0) * 0.5,
                14.0,
                14.0,
            ),
            theme.text_muted,
        );
        push(hits, br, act, Cursor::Hand);
    }
    let copies = st.copies.to_string();
    gfx.draw_text(
        &copies,
        Rect::new(step.x + 40.0, step.y + 10.0, step.w - 80.0, 20.0),
        "Segoe UI",
        13.0,
        true,
        false,
        theme.text,
        1,
    );

    let px = rx + 152.0;
    caption(gfx, "PAGES", px, row);
    let seg = Rect::new(px, row + 18.0, rw - 152.0, 38.0);
    gfx.fill_rrect(seg, 8.0, theme.sunken);
    let half = Rect::new(seg.x + 3.0, seg.y + 3.0, (seg.w - 6.0) * 0.5, 32.0);
    for (i, (label, act, on)) in [
        ("All pages", Act::PrintRangeAll, !st.current_only),
        ("Current page", Act::PrintRangeCurrent, st.current_only),
    ]
    .into_iter()
    .enumerate()
    {
        let br = Rect::new(half.x + i as f32 * half.w, half.y, half.w, half.h);
        if on {
            gfx.fill_rrect(br, 6.0, theme.raised);
            gfx.stroke_rrect(br, 6.0, theme.raised_border, 1.0);
        } else if hover_row(app, br) {
            gfx.fill_rrect(br, 6.0, theme.control_hover);
        }
        gfx.draw_text(
            label,
            Rect::new(br.x + 4.0, br.y + 9.0, br.w - 8.0, 18.0),
            "Segoe UI",
            11.5,
            on,
            false,
            if on { theme.text } else { theme.text_muted },
            1,
        );
        push(hits, br, act, Cursor::Hand);
    }

    // ---- actions
    let by = r.bottom() - 62.0;
    gfx.line(
        r.x + 28.0,
        by - 16.0,
        r.right() - 28.0,
        by - 16.0,
        theme.hairline,
        1.0,
    );
    let printer_short = if st.printer().chars().count() > 30 {
        format!("{}\u{2026}", st.printer().chars().take(29).collect::<String>())
    } else {
        st.printer().to_string()
    };
    let summary = format!(
        "{} \u{00B7} {} \u{00B7} {}",
        if st.copies == 1 {
            "1 copy".to_string()
        } else {
            format!("{} copies", st.copies)
        },
        if st.current_only {
            "Current page"
        } else {
            "All pages"
        },
        printer_short
    );
    gfx.draw_text(
        &summary,
        Rect::new(r.x + 28.0, by + 11.0, cw - 290.0, 18.0),
        "Segoe UI",
        11.5,
        false,
        false,
        theme.text_faint,
        0,
    );
    let cancel = Rect::new(r.right() - 250.0, by, 100.0, 38.0);
    let print = Rect::new(r.right() - 138.0, by, 110.0, 38.0);
    button(
        gfx,
        theme,
        app,
        hits,
        cancel,
        "Cancel",
        Act::PrintClose,
        false,
        false,
    );
    button(gfx, theme, app, hits, print, "Print", Act::PrintConfirm, true, false);
}


// --------------------------------------------------------------- context menu

fn context_menu(
    app: &App,
    gfx: &mut Gfx,
    hits: &mut Vec<Hit>,
    theme: &Theme,
    w: f32,
    h: f32,
    at: (f32, f32),
    sub: bool,
    sel: usize,
) {
    let width = 262.0f32;
    let row_h = 32.0f32;
    let pad = 6.0f32;
    let seps = [3usize, 6usize];
    let sepH = 9.0f32;
    let sep_count = seps.len() as f32;
    let height = pad * 2.0 + CTX_ITEMS.len() as f32 * row_h + sep_count * sepH;
    let (x, y) = clamp_pos(at.0, at.1, width + 240.0, height, w, h);
    let r = Rect::new(x, y, width, height);
    push(hits, Rect::new(0.0, 0.0, w, h), Act::Dismiss, Cursor::Arrow);
    panel(gfx, theme, r);

    let mut ry = r.y + pad;
    let mut row_rects: Vec<Rect> = Vec::with_capacity(CTX_ITEMS.len());
    for (i, (label, shortcut)) in CTX_ITEMS.iter().enumerate() {
        if seps.contains(&i) {
            gfx.line(
                r.x + 10.0,
                ry + sepH * 0.5,
                r.right() - 10.0,
                ry + sepH * 0.5,
                theme.hairline,
                1.0,
            );
            ry += sepH;
        }
        let rr = Rect::new(r.x + pad, ry, r.w - pad * 2.0, row_h);
        row_rects.push(rr);
        let hot = (i == sel && !sub) || hover_row(app, rr);
        if hot {
            gfx.fill_rrect(rr, 6.0, theme.control_hover);
        }
        let disabled = !app.ctx_enabled(i);
        let base = if disabled {
            theme.text_faint
        } else if hot {
            theme.text
        } else {
            theme.text
        };
        if let Some(ic) = ctx_icon(i) {
            icons::icon(
                gfx,
                ic,
                Rect::new(rr.x + 12.0, rr.y + 9.0, 14.0, 14.0),
                if disabled {
                    theme.text_faint
                } else if hot {
                    theme.text
                } else {
                    theme.text_muted
                },
            );
        }
        gfx.draw_text(
            label,
            Rect::new(rr.x + 36.0, rr.y + 6.0, rr.w - 112.0, 20.0),
            "Segoe UI",
            12.5,
            false,
            false,
            if disabled { theme.text_faint } else { base },
            0,
        );
        if !shortcut.is_empty() {
            gfx.draw_text(
                shortcut,
                Rect::new(rr.right() - 74.0, rr.y + 7.0, 60.0, 18.0),
                "Segoe UI",
                11.0,
                false,
                false,
                theme.text_faint,
                2,
            );
        }
        if disabled {
            // No hit region: a greyed row cannot be clicked by accident.
            ry += row_h;
            continue;
        }
        push(hits, rr, Act::MenuItem(i), Cursor::Hand);
        ry += row_h;
    }

    if sub {
        let sub_w = 230.0f32;
        let sub_h = pad * 2.0 + CTX_SUB_ITEMS.len() as f32 * row_h;
        let anchor = row_rects
            .get(CTX_SUB_INDEX)
            .copied()
            .unwrap_or(Rect::new(r.x, r.y, width, row_h));
        let (sx, sy) = clamp_pos(r.right() + 4.0, anchor.y - pad, sub_w, sub_h, w, h);
        let sr = Rect::new(sx, sy, sub_w, sub_h);
        panel(gfx, theme, sr);
        let block = app.tab().doc.block_at(app.tab().sel.caret);
        for (i, label) in CTX_SUB_ITEMS.iter().enumerate() {
            let rr = Rect::new(sr.x + pad, sr.y + pad + i as f32 * row_h, sr.w - pad * 2.0, row_h);
            let sub_disabled = !app.ctx_sub_enabled(i);
            let hot = !sub_disabled && hover_row(app, rr);
            if hot {
                gfx.fill_rrect(rr, 6.0, theme.control_hover);
            }
            let sub_icon = match i {
                0 => Some(Icon::BulletList),
                1 => Some(Icon::NumberList),
                2 => Some(Icon::Close),
                3 => Some(Icon::IndentInc),
                4 => Some(Icon::IndentDec),
                _ => None,
            };
            if let Some(ic) = sub_icon {
                icons::icon(
                    gfx,
                    ic,
                    Rect::new(rr.x + 12.0, rr.y + 9.0, 14.0, 14.0),
                    if hot { theme.text } else { theme.text_faint },
                );
            }
            gfx.draw_text(
                label,
                Rect::new(rr.x + 36.0, rr.y + 6.0, rr.w - 70.0, 20.0),
                "Segoe UI",
                12.5,
                false,
                false,
                if sub_disabled {
                    theme.text_faint
                } else if hot {
                    theme.text
                } else {
                    theme.text_muted
                },
                0,
            );
            let active = match i {
                0 => block.list == ListKind::Bullet,
                1 => block.list == ListKind::Number,
                2 => block.list == ListKind::None,
                _ => false,
            };
            if active {
                gfx.fill_circle(rr.right() - 16.0, rr.y + rr.h * 0.5, 3.0, theme.accent);
            }
            if !sub_disabled {
                push(
                    hits,
                    rr,
                    sub_item_action(i).unwrap_or(Act::None),
                    Cursor::Hand,
                );
            }
        }
    }
}
