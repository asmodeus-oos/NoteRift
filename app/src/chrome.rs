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
fn tri(s: FlagState) -> (bool, bool) {
    match s {
        FlagState::On => (true, false),
        FlagState::Mixed => (false, true),
        FlagState::Off => (false, false),
    }
}

/// One entry in the main toolbar cluster.
enum Tb {
    Sep,
    /// Action, glyph, active, mixed, enabled.
    Icon(Act, Icon, bool, bool, bool),
    /// Action, is-highlight, active, swatch colour.
    Color(Act, bool, bool, Rgba),
    Font(String),
    Stepper(f32),
}

/// Row pitch of the toolbar when it wraps.
const TB_ROW: f32 = 34.0;

impl Tb {
    fn width(&self) -> f32 {
        match self {
            Tb::Sep => 13.0,
            Tb::Icon(..) | Tb::Color(..) => 34.0,
            Tb::Font(_) => 144.0,
            Tb::Stepper(_) => 100.0,
        }
    }
}

/// Give every entry a slot, wrapping to a new row whenever the next control
/// would run into the utility cluster (first row) or past the window edge.
/// Returns the slots and the total height the toolbar needs.
fn tb_layout(items: &[Tb], row0: f32, full: f32) -> (Vec<Option<(f32, f32)>>, f32) {
    let mut slots: Vec<Option<(f32, f32)>> = Vec::with_capacity(items.len());
    let mut x = 14.0f32;
    let mut row = 0.0f32;
    for (i, it) in items.iter().enumerate() {
        let limit = if row == 0.0 { row0 } else { full };
        if x + it.width() > limit && x > 14.0 {
            x = 14.0;
            row += TB_ROW;
            // A separator left dangling at the end of a row is dropped.
            if i > 0 && matches!(items[i - 1], Tb::Sep) {
                slots[i - 1] = None;
            }
        }
        if matches!(it, Tb::Sep) && x <= 14.0 {
            slots.push(None);
            continue;
        }
        slots.push(Some((x, 8.0 + row)));
        x += it.width();
    }
    (slots, 8.0 + row + 30.0 + 8.0)
}

pub fn toolbar(app: &App, gfx: &mut Gfx, hits: &mut Vec<Hit>, w: f32, y: f32) -> f32 {
    let theme = &app.theme;
    let f = app.eff_fmt();
    let block = app.tab().doc.block_at(app.tab().sel.caret);
    let font_name = f
        .font
        .clone()
        .unwrap_or_else(|| app.tab().doc.default_font.clone());

    let can_undo = !app.tab().undo.is_empty();
    let can_redo = !app.tab().redo.is_empty();
    let size = app.size_here();

    // Utility cluster, right aligned on the first row. Print, Share and the
    // theme toggle live on the tab bar instead.
    let find_open = app.tab().find.open;
    let items_util: [(Act, Icon, bool); 4] = [
        (Act::Search, Icon::Search, find_open),
        (Act::Save, Icon::Save, false),
        (Act::Copy, Icon::Copy, false),
        (Act::Delete, Icon::Trash, false),
    ];
    let util_w = items_util.len() as f32 * 34.0;
    let start = (w - 14.0 - util_w).max(360.0);

    let text_col = f.color.unwrap_or(theme.text);
    let hi_col = f.highlight.unwrap_or(Rgba(0, 0, 0, 0));
    let (b_on, b_mix) = tri(app.flag_state(|f| f.bold));
    let (i_on, i_mix) = tri(app.flag_state(|f| f.italic));
    let (u_on, u_mix) = tri(app.flag_state(|f| f.underline));
    let (s_on, s_mix) = tri(app.flag_state(|f| f.strike));
    let items = vec![
        Tb::Icon(Act::Undo, Icon::Undo, false, false, can_undo),
        Tb::Icon(Act::Redo, Icon::Redo, false, false, can_redo),
        Tb::Sep,
        Tb::Icon(Act::Bold, Icon::Bold, b_on, b_mix, true),
        Tb::Icon(Act::Italic, Icon::Italic, i_on, i_mix, true),
        Tb::Icon(Act::Underline, Icon::Underline, u_on, u_mix, true),
        Tb::Icon(Act::Strike, Icon::Strike, s_on, s_mix, true),
        Tb::Sep,
        Tb::Font(font_name),
        Tb::Stepper(size),
        Tb::Icon(Act::LineHeight, Icon::LineHeight, false, false, true),
        Tb::Sep,
        Tb::Color(Act::TextColor, false, f.color.is_some(), text_col),
        Tb::Color(Act::HighlightColor, true, f.highlight.is_some(), hi_col),
        Tb::Sep,
        Tb::Icon(Act::Bullet, Icon::BulletList, block.list == ListKind::Bullet, false, true),
        Tb::Icon(Act::Number, Icon::NumberList, block.list == ListKind::Number, false, true),
        Tb::Icon(Act::Task, Icon::Checklist, block.list == ListKind::Task, false, true),
        Tb::Sep,
        Tb::Icon(Act::IndentDec, Icon::IndentDec, false, false, true),
        Tb::Icon(Act::IndentInc, Icon::IndentInc, false, false, true),
    ];
    // The first row must stop short of the utility cluster; later rows may use
    // the full width of the window.
    let (slots, h) = tb_layout(&items, start - 22.0, w - 14.0);

    gfx.fill_rect(Rect::new(0.0, y, w, h), theme.chrome(0x66));
    gfx.line(0.0, y + h - 0.5, w, y + h - 0.5, theme.hairline, 1.0);

    for (it, slot) in items.iter().zip(slots.iter()) {
        let Some((sx, sy)) = *slot else {
            continue;
        };
        let mut bar = Bar {
            gfx,
            theme,
            hits,
            hover: app.hover,
            pressed: app.pressed,
            x: sx,
            y: y + sy,
            h: 30.0,
        };
        match it {
            Tb::Sep => bar.sep(),
            Tb::Icon(act, kind, active, mixed, enabled) => {
                bar.icon_state(*act, *kind, *active, *mixed, *enabled);
            }
            Tb::Color(act, hi, active, col) => bar.color(*act, *hi, *active, *col),
            Tb::Font(name) => bar.font(Act::FontPicker, name, 140.0),
            Tb::Stepper(sz) => bar.size_stepper(*sz, app.size_edit.as_ref(), app.now),
        }
    }

    let mut bar = Bar {
        gfx,
        theme,
        hits,
        hover: app.hover,
        pressed: app.pressed,
        x: start,
        y: y + 8.0,
        h: 30.0,
    };
    for (act, icon, active) in items_util {
        bar.icon(act, icon, active);
    }
    if app.tab().dirty {
        let sx = start + 3.0 * 34.0 + 26.0;
        bar.gfx.fill_circle(sx, y + 11.0, 2.4, theme.text_muted);
    }

    y + h
}

pub fn canvas_bg(app: &App, gfx: &mut Gfx, r: Rect) {
    gfx.fill_rect(r, app.theme.chrome(0x40));
}

pub fn page(app: &App, gfx: &mut Gfx, r: Rect) {
    let theme = &app.theme;
    gfx.fill_rect(r, theme.card.with_alpha(0xF4));
    gfx.line(r.x, r.y + 0.5, r.right(), r.y + 0.5, theme.hairline, 1.0);
}

pub fn status(app: &App, gfx: &mut Gfx, _hits: &mut Vec<Hit>, w: f32, y: f32) {
    let theme = &app.theme;
    let h = Metrics::STATUS_H;
    gfx.fill_rect(Rect::new(0.0, y, w, h), theme.chrome(0x88));
    gfx.line(0.0, y + 0.5, w, y + 0.5, theme.hairline, 1.0);

    let t = app.tab();
    let (ln, col) = t.doc.line_col(t.sel.caret);
    let left = format!("Ln {ln}, Col {col}");
    gfx.draw_text(
        &left,
        Rect::new(16.0, y + 7.0, 150.0, 16.0),
        "Segoe UI",
        11.5,
        false,
        false,
        theme.text_muted,
        0,
    );
    let words = t.doc.word_count();
    let chars = t.doc.char_count();
    let mid = format!("{words} words  \u{00B7}  {chars} characters");
    gfx.draw_text(
        &mid,
        Rect::new(110.0, y + 7.0, 280.0, 16.0),
        "Segoe UI",
        11.5,
        false,
        false,
        theme.text_faint,
        0,
    );
    let right = format!(
        "{}{}",
        if t.dirty { "\u{25CF} " } else { "" },
        format!("Edited {}", time_ago(t.last_edit, nrcore::now_unix()))
    );
    gfx.draw_text(
        &right,
        Rect::new(w - 250.0, y + 7.0, 234.0, 16.0),
        "Segoe UI",
        11.5,
        false,
        false,
        theme.text_faint,
        2,
    );
}
