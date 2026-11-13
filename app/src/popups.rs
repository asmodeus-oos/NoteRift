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

    let list = Rect