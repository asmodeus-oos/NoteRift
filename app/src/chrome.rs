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
            Rect::new(r.x + 9.0, r.y + 9.0, side - 18.0, side - 18.0),
            if hot { theme.text } else { theme.text_muted },
        );
        hits.push(Hit {
            rect: r,
            act,
            cursor: Cursor::Hand,
        });
        rx -= side + gap;
    }

    y + h
}

struct Bar<'a> {
    gfx: &'a mut Gfx,
    theme: &'a Theme,
    hits: &'a mut Vec<Hit>,
    hover: Act,
    pressed: Option<Act>,
    x: f32,
    y: f32,
    h: f32,
}

impl Bar<'_> {
    fn bg(&mut self, r: Rect, act: Act, active: bool) {
        self.bg_state(r, act, active, false);
    }

    /// `mixed` paints the "part of the selection has this format" state, which
    /// native rich-text editors show instead of lying about on/off.
    fn bg_state(&mut self, r: Rect, act: Act, active: bool, mixed: bool) {
        if active {
            self.gfx.fill_rrect(r, 7.0, self.theme.control_active);
            self.gfx.stroke_rrect(r, 7.0, self.theme.hairline_strong, 1.0);
        } else if mixed {
            self.gfx.fill_rrect(r, 7.0, self.theme.control_hover);
            self.gfx.stroke_rrect(r, 7.0, self.theme.hairline, 1.0);
        } else if self.pressed == Some(act) {
            self.gfx.fill_rrect(r, 7.0, self.theme.control_pressed);
        } else if self.hover == act {
            self.gfx.fill_rrect(r, 7.0, self.theme.control_hover);
        }
    }

    fn icon(&mut self, act: Act, kind: Icon, active: bool) {
        self.icon_state(act, kind, active, false, true);
    }

    fn icon_state(&mut self, act: Act, kind: Icon, active: bool, mixed: bool, enabled: bool) {
        let r = Rect::new(self.x, self.y, 30.0, self.h);
        if enabled {
            self.bg_state(r, act, active, mixed);
        }
        let col = if !enabled {
            self.theme.text_faint.mul_alpha(0.45)
        } else {
            self.theme.text
        };
        icons::icon(self.gfx, kind, r.inset(6.0, 6.0), col);
        if enabled {
            self.hits.push(Hit {
                rect: r,
                act,
                cursor: Cursor::Hand,
            });
        }
        self.x += 34.0;
    }

    /// Colour control: glyph plus a bar in the colour that would be applied.
    fn color(&mut self, act: Act, highlight: bool, active: bool, bar: Rgba) {
        let r = Rect::new(self.x, self.y, 30.0, self.h);
        self.bg(r, act, active);
        let col = self.theme.text;
        let base = if self.theme.dark {
            Rgba::rgba(0xFF, 0xFF, 0xFF, 0x18)
        } else {
            Rgba::rgba(0, 0, 0, 0x10)
        };
        icons::color_button(self.gfx, r, highlight, col, bar, base);
        self.hits.push(Hit {
            rect: r,
            act,
            cursor: Cursor::Hand,
        });
        self.x += 34.0;
    }

    /// `- 15.5 +` stepper. One point per click, clamped by the caller. The
    /// number is also a field: clicking it lets a size be typed straight into
    /// the toolbar, with no menu in the way.
    fn size_stepper(&mut self, size: f32, edit: Option<&TextField>, now: f64) {
        let w = 96.0;
        let r = Rect::new(self.x, self.y, w, self.h);
        self.gfx.fill_rrect(r, 7.0, self.theme.sunken);
        self.gfx
            .stroke_rrect(r, 7.0, self.theme.hairline, 1.0);
        let dec = Rect::new(r.x + 2.0, r.y + 2.0, 24.0, r.h - 4.0);
        let inc = Rect::new(r.right() - 26.0, r.y + 2.0, 24.0, r.h - 4.0);
        for (br, act, kind) in [(dec, Act::FontSizeDec, Icon::Min), (inc, Act::FontSizeInc, Icon::Plus)] {
            let hot = self.hover == act;
            if hot {
                self.gfx.fill_rrect(br, 5.0, self.theme.control_hover);
            }
            let enabled = true;
            let col = if !enabled {
                self.theme.text_faint.mul_alpha(0.4)
            } else {
                self.theme.text
            };
            icons::icon(self.gfx, kind, br.inset(6.0, 6.0), col);
            self.hits.push(Hit {
                rect: br,
                act,
                cursor: Cursor::Hand,
            });
        }
        let label = fmt_pt(size);
        let value = Rect::new(dec.right(), r.y + 6.0, inc.x - dec.right(), 18.0);
        let box_r = value.offset(0.0, -3.0).at_size(value.w, 24.0);
        match edit {
            Some(tf) => {
                // Focused: the number sits in a field of its own, with the caret
                // where typing lands.
                self.gfx.fill_rrect(box_r, 5.0, self.theme.card);
                self.gfx
                    .stroke_rrect(box_r, 5.0, self.theme.accent_soft, 1.0);
                let (tw, _) = self.gfx.measure_text(&tf.value, "Segoe UI", 12.0, false, false);
                let tx = value.x + (value.w - tw) * 0.5;
                self.gfx.draw_text(
                    &tf.value,
                    value,
                    "Segoe UI",
                    12.0,
                    false,
                    false,
                    self.theme.text,
                    1,
                );
                if (now % 1.06) < 0.55 {
                    let head = &tf.value[..tf.cursor.min(tf.value.len())];
                    let (cw, _) = self.gfx.measure_text(head, "Segoe UI", 12.0, false, false);
                    self.gfx.fill_rect(
                        Rect::new(tx + cw + 0.5, value.y, 1.2, 18.0),
                        self.theme.caret,
                    );
                }
            }
            None => {
                self.gfx.draw_text(
                    &label,
                    value,
                    "Segoe UI",
                    12.0,
                    false,
                    false,
                    self.theme.text,
                    1,
                );
            }
        }
        // Clicking the number types into it, so a size need not be stepped one
        // point at a time.
        self.hits.push(Hit {
            rect: box_r,
            act: Act::FontSizeField,
            cursor: Cursor::IBeam,
        });
        self.x += w + 4.0;
    }

    fn font(&mut self, act: Act, label: &str, width: f32) {
        let r = Rect::new(self.x, self.y, width, self.h);
        self.bg(r, act, false);
        icons::icon(
            self.gfx,
            Icon::FontFamily,
            Rect::new(r.x + 3.0, r.y + 3.0, 24.0, 24.0),
            self.theme.text,
        );
        let max = (r.w - 52.0).max(10.0);
        let name = ellipsize(self.gfx, label, "Segoe UI", 12.0, max);
        self.gfx.draw_text(
            &name,
            Rect::new(r.x + 29.0, r.y + 7.0, max, 18.0),
            "Segoe UI",
            12.0,
            false,
            false,
            self.theme.text,
            0,
        );
        icons::icon(
            self.gfx,
            Icon::ChevronDown,
            Rect::new(r.right() - 21.0, r.y + 10.0, 13.0, 13.0),
            self.theme.text_faint,
        );
        self.hits.push(Hit {
            rect: r,
            act,
            cursor: Cursor::Hand,
        });
        self.x += width + 4.0;
    }

    fn sep(&mut self) {
        let x = self.x + 4.0;
        self.gfx.line(
            x,
            self.y - 7.0,
            x,
            self.y + self.h + 7.0,
            self.theme.hairline,
            1.0,
        );
        self.x += 13.0;
    }
}

/// (on, mixed) pair for a tri-state toolbar toggle.
fn tri(s: FlagState) -> (b