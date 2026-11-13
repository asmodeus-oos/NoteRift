//! Shell chrome: title bar, tab strip, toolbar, page card and status bar.
//! Everything is geometry + DirectWrite glyphs; no child windows exist.

use nrcore::color::Rgba;
use nrcore::theme::{Metrics, Theme};
use nrcore::doc::ListKind;
use crate::app::{fmt_pt, time_ago, App, FlagState};
use crate::gfx::Gfx;
use crate::icons::{self, Icon};
use crate::ui::{Act, Cursor, Hit, Rect, TextField};

fn ellipsize(gfx: &mut Gfx, text: &str, family: &str, size: f32, max: f32) -> String {
    if max <= 4.0 {
        return String::new();
    }
    let (w, _) = gfx.measure_text(text, family, size, false, false);
    if w <= max {
        return text.to_string();
    }
    let mut s = text.to_string();
    while !s.is_empty() {
        s.pop();
        let t = format!("{s}\u{2026}");
        let (w2, _) = gfx.measure_text(&t, family, size, false, false);
        if w2 <= max {
            return t;
        }
    }
    String::new()
}

pub fn titlebar(app: &App, gfx: &mut Gfx, hits: &mut Vec<Hit>, w: f32) -> f32 {
    let theme = &app.theme;
    let h = Metrics::TITLEBAR_H;
    // Window buttons, right to left.
    let bw = 46.0;
    let close = Rect::new(w - bw, 0.0, bw, h);
    let max_r = Rect::new(w - bw * 2.0, 0.0, bw, h);
    let min_r = Rect::new(w - bw * 3.0, 0.0, bw, h);
    for (i, (r, act, kind)) in [
        (min_r, Act::Min, Icon::Min),
        (
            max_r,
            Act::Max,
            if app.maximized { Icon::Restore } else { Icon::Max },
        ),
        (close, Act::CloseWindow, Icon::Close),
    ]
    .into_iter()
    .enumerate()
    {
        let anim = app.caption_anim.get(i).copied().unwrap_or(0.0);
        let pressed = app.pressed == Some(act);
        if anim > 0.001 {
            let base = if act == Act::CloseWindow {
                theme.danger.mul_alpha(if pressed { 1.0 } else { 0.92 })
            } else if pressed {
                theme.control_pressed
            } else {
                theme.control_hover
            };
            gfx.fill_rect(r, base.mul_alpha(anim));
        }
        let target = if act == Act::CloseWindow && anim > 0.01 {
            Rgba::WHITE
        } else if anim > 0.01 {
            theme.text
        } else {
            theme.text_muted
        };
        let col = if anim <= 0.001 {
            theme.text_muted
        } else {
            theme.text_muted.mix(target, anim)
        };
        icons::icon(gfx, kind, Rect::new(r.x + 15.0, r.y + 12.0, 16.0, 16.0), col);
        hits.push(Hit {
            rect: r,
            act,
            cursor: Cursor::Hand,
        });
    }

    // Brand mark: the app icon, drawn from geometry.
    icons::logo(gfx, Rect::new(13.0, 10.0, 20.0, 20.0));
    gfx.draw_text(
        "NoteRift",
        Rect::new(40.0, 11.0, 130.0, 20.0),
        "Segoe UI Variable Display",
        13.0,
        true,
        false,
        theme.text,
        0,
    );
    h
}

pub fn tabstrip(app: &App, gfx: &mut Gfx, hits: &mut Vec<Hit>, w: f32, y: f32) -> f32 {
    let theme = &app.theme;
    let h = Metrics::TABSTRIP_H;
    gfx.fill_rect(Rect::new(0.0, y, w, h), theme.chrome(0x33));
    gfx.line(0.0, y + h - 0.5, w, y + h - 0.5, theme.hairline, 1.0);

    // Print, Share (Export) and the theme toggle sit on the right of the tab
    // bar, drawn at the same size and in the same style as the new-tab button.
    let side = h - 10.0;
    let gap = 6.0;
    let right: [(Act, Icon); 3] = [
        (Act::Print, Icon::Printer),
        (Act::Export, Icon::Export),
        (
            Act::ThemeToggle,
            if theme.dark { Icon::Moon } else { Icon::Sun },
        ),
    ];
    let right_w = right.len() as f32 * side + (right.len() as f32 - 1.0) * gap + 12.0;

    let mut x = 12.0;
    for (i, tab) in app.tabs.iter().enumerate() {
        let title = tab.title();
        let (tw, _) = gfx.measure_text(&title, "Segoe UI", 12.5, false, false);
        let width = (tw + 98.0).clamp(174.0, 264.0);
        // Keep room for the new-tab button and the right-hand controls.
        if x + width + gap + side + 4.0 > w - right_w {
            break;
        }
        let r = Rect::new(x, y + 5.0, width, h - 10.0);
        let active = i == app.active;
        if active {
            gfx.fill_rrect(r, 9.0, theme.raised);
            gfx.stroke_rrect(r, 9.0, theme.raised_border, 1.0);
        } else if app.hover == Act::Tab(i) {
            gfx.fill_rrect(r, 9.0, theme.control_hover);
        }
        let col = if active { theme.text } else { theme.text_muted };
        // Document mark, as the explorer's tabs carry one.
        let mark = Rect::new(r.x + 11.0, r.y + (r.h - 16.0) * 0.5, 16.0, 16.0);
        icons::icon(
            gfx,
            Icon::Page,
            mark,
            if active { theme.text_muted } else { theme.text_faint },
        );
        let name = ellipsize(gfx, &title, "Segoe UI", 12.5, width - 76.0);
        gfx.draw_text(
            &name,
            Rect::new(r.x + 33.0, r.y + (r.h - 18.0) * 0.5, width - 72.0, 18.0),
            "Segoe UI",
            12.5,
            active,
            false,
            col,
            0,
        );
        if tab.dirty {
            // Unsaved mark sits on the document's corner, badge-style.
            gfx.fill_circle(mark.right() - 4.0, mark.bottom() - 3.0, 2.4, theme.text_muted);
        }
        let close_r = Rect::new(r.right() - 32.0, r.y + (r.h - 24.0) * 0.5, 24.0, 24.0);
        let close_hot = app.hover == Act::TabClose(i);
        if close_hot {
            gfx.fill_rrect(close_r, 6.0, theme.control_hover);
        }
        icons::icon(
            gfx,
            Icon::Close,
            Rect::new(close_r.x + 6.0, close_r.y + 6.0, 12.0, 12.0),
            if close_hot {
                theme.text
            } else if active {
                theme.text_muted
            } else {
                theme.text_faint.mul_alpha(0.6)
            },
        );
        hits.push(Hit {
            rect: r,
            act: Act::Tab(i),
            cursor: Cursor::Hand,
        });
        hits.push(Hit {
            rect: close_r.inset(-2.0, -2.0),
            act: Act::TabClose(i),
            cursor: Cursor::Hand,
        });
        x += width + gap;
    }

    // New tab: a square icon button, matching the tab height.
    let plus = Rect::new(x + 2.0, y + 5.0, side, side);
    if plus.right() + gap <= w - right_w {
        let hot = app.hover == Act::TabNew;
        gfx.fill_rrect(plus, 8.0, if hot { theme.control_hover } else { theme.sunken });
        gfx.stroke_rrect(plus, 8.0, theme.hairline, 1.0);
        icons::icon(
            gfx,
            Icon::Plus,
            Rect::new(plus.x + 9.0, plus.y + 9.0, side - 18.0, side - 18.0),
            if hot { theme.text } else { theme.text_muted },
        );
        hits.push(Hit {
            rect: plus,
            act: Act::TabNew,
            cursor: Cursor::Hand,
        });
    }

    // Right-hand controls: same footprint and treatment as the new-tab button.
    let mut rx = w - 8.0 - side;
    for (act, icon) in right.into_iter().rev() {
        let r = Rect::new(rx, y + 5.0, side, side);
        let hot = app.hover == act;
        gfx.fill_rrect(r, 8.0, if hot { theme.control_hover } else { theme.sunken });
        gfx.stroke_rrect(r, 8.0, theme.hairline, 1.0);
        icons::icon(
            gfx,
            icon,
           