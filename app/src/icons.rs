//! Icon set, drawn from the real Fluent System Icons geometry
//! (`*_20_regular`, MIT, see `fluent_paths.rs`) instead of hand-drawn
//! approximations. Each glyph is a filled path on a 20x20 grid, so it keeps the
//! exact silhouette and weight the Windows shell uses, stays crisp at any DPI,
//! and takes the ink colour of the surface it sits on.
//!
//! No images, no icon fonts, no OS widgets: Direct2D path geometry only.

use nrcore::color::Rgba;
use windows::Win32::Graphics::Direct2D::Common::*;
use windows::Win32::Graphics::Direct2D::*;

use crate::fluent_paths::{self, Cmd};
use crate::gfx::Gfx;
use crate::ui::Rect;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Icon {
    Bold,
    Italic,
    Underline,
    Strike,
    FontFamily,
    LineHeight,
    TextColor,
    Highlight,
    BulletList,
    NumberList,
    Checklist,
    Undo,
    Redo,
    Cut,
    Paste,
    SelectAll,
    IndentInc,
    IndentDec,
    Sun,
    Moon,
    Search,
    Printer,
    Save,
    Export,
    Copy,
    Trash,
    Plus,
    Close,
    Min,
    Max,
    Restore,
    ChevronDown,
    ChevronUp,
    ChevronLeft,
    ChevronRight,
    /// Document mark shown on a tab, as the explorer's tabs do.
    Page,
}

/// The Fluent glyph behind each semantic icon.
fn glyph(kind: Icon) -> &'static [Cmd] {
    use fluent_paths::*;
    match kind {
        Icon::Bold => BOLD,
        Icon::Italic => ITALIC,
        Icon::Underline => UNDERLINE,
        Icon::Strike => STRIKE,
        Icon::FontFamily => FONT_FAMILY,
        Icon::LineHeight => LINE_HEIGHT,
        Icon::TextColor => TEXT_COLOR,
        Icon::Highlight => HIGHLIGHT,
        Icon::BulletList => BULLET_LIST,
        Icon::NumberList => NUMBER_LIST,
        Icon::Checklist => CHECKLIST,
        Icon::Undo => UNDO,
        Icon::Redo => REDO,
        Icon::Cut => CUT,
        Icon::Paste => PASTE,
        Icon::SelectAll => SELECT_ALL,
        Icon::IndentInc => INDENT_INC,
        Icon::IndentDec => INDENT_DEC,
        Icon::Sun => SUN,
        Icon::Moon => MOON,
        Icon::Search => SEARCH,
        Icon::Printer => PRINTER,
        Icon::Save => SAVE,
        Icon::Export => EXPORT,
        Icon::Copy => COPY,
        Icon::Trash => TRASH,
        Icon::Plus => PLUS,
        Icon::Close => CLOSE,
        Icon::Min => MIN,
        Icon::Max => MAX,
        Icon::Restore => RESTORE,
        Icon::ChevronDown => CHEVRON_DOWN,
        Icon::ChevronUp => CHEVRON_UP,
        Icon::ChevronLeft => CHEVRON_LEFT,
        Icon::ChevronRight => CHEVRON_RIGHT,
        Icon::Page => PAGE,
    }
}

/// Fill (and optionally outline) one Fluent path into `r`, scaled from its
/// 20x20 grid and aligned to the rect's centre. Sub-paths are filled with
/// non-zero winding, which is what the original artwork expects: counters are
/// reversed contours and outlines overlap.
fn paint(
    g: &mut Gfx,
    cmds: &[Cmd],
    color: Rgba,
    ox: f32,
    oy: f32,
    s: f32,
    stroke: f32,
) {
    if cmds.is_empty() || color.3 == 0 {
        return;
    }
    let pt = |x: f32, y: f32| D2D_POINT_2F {
        x: ox + x * s,
        y: oy + y * s,
    };
    unsafe {
        let Ok(geo) = g.factory.CreatePathGeometry() else {
            return;
        };
        let Ok(sink) = geo.Open() else {
            return;
        };
        // The Fluent artwork is authored for non-zero winding: counters are
        // separate contours with the opposite direction, and outlines overlap.
        sink.SetFillMode(D2D1_FILL_MODE_WINDING);
        let mut open = false;
        for cmd in cmds {
            match *cmd {
                Cmd::Move(x, y) => {
                    if open {
                        let _ = sink.EndFigure(D2D1_FIGURE_END_OPEN);
                    }
                    sink.BeginFigure(pt(x, y), D2D1_FIGURE_BEGIN_FILLED);
                    open = true;
                }
                Cmd::Line(x, y) => sink.AddLine(pt(x, y)),
                Cmd::Cubic(x1, y1, x2, y2, x3, y3) => {
                    sink.AddBezier(&D2D1_BEZIER_SEGMENT {
                        point1: pt(x1, y1),
                        point2: pt(x2, y2),
                        point3: pt(x3, y3),
                    })
                }
                Cmd::Quad(x1, y1, x2, y2) => sink.AddQuadraticBezier(
                    &D2D1_QUADRATIC_BEZIER_SEGMENT {
                        point1: pt(x1, y1),
                        point2: pt(x2, y2),
                    },
                ),
                Cmd::Close => {
                    if open {
                        let _ = sink.EndFigure(D2D1_FIGURE_END_CLOSED);
                        open = false;
                    }
                    continue;
                }
            }
            if !open {
                // A stray drawing command after a closed figure: reopen it.
                sink.BeginFigure(pt(0.0, 0.0), D2D1_FIGURE_BEGIN_FILLED);
                open = true;
            }
        }
        if open {
            let _ = sink.EndFigure(D2D1_FIGURE_END_CLOSED);
        }
        let _ = sink.Close();
        let brush = g.brush(color);
        let _ = g.ctx.FillGeometry(&geo, &brush, None::<&ID2D1Brush>);
        if stroke > 0.0 {
            // A same-colour outline fattens the fill, which is how the Fluent
            // 20px artwork is brought up to a comfortable weight at 16-18px.
            let _ = g.ctx.DrawGeometry(&geo, &brush, stroke, None);
        }
    }
}

/// The formatting letterforms are set in type rather than drawn as Fluent
/// outlines: a real bold `B` carries the thick/thin modulation of the font, and
/// `I`/`U`/`S` stay legible at 16px where the Fluent outline glyphs close up
/// into solid shapes. The underline and strikethrough are drawn as rules so they
/// sit at the same weight as the letters.
fn letterform(g: &mut Gfx, kind: Icon, r: Rect, color: Rgba) {
    let size = r.w.min(r.h).min(20.0);
    let (ch, bold, italic) = match kind {
        Icon::Bold => ("B", true, false),
        Icon::Italic => ("I", false, true),
        Icon::Underline => ("U", false, false),
        _ => ("S", false, false),
    };
    // Sized past the icon box so the stems carry the same weight as the
    // flattened Fluent line work either side of them.
    let fs = size * 1.12;
    let (_, h) = g.measure_text(ch, "Segoe UI", fs, bold, italic);
    let (cx, cy) = r.center();
    let line = Rect::new(cx - size * 0.5, cy - h * 0.5, size, h);
    g.draw_text(ch, line, "Segoe UI", fs, bold, italic, color, 1);
    let baseline = line.y + h * 0.80;
    let half = fs * 0.30;
    let rule = (size * 0.10).max(1.2);
    match kind {
        Icon::Underline => g.line(cx - half, baseline + fs * 0.10, cx + half, baseline + fs * 0.10, color, rule),
        Icon::Strike => g.line(cx - half, baseline - fs * 0.26, cx + half, baseline - fs * 0.26, color, rule),
        _ => {}
    }
}

/// Share: three nodes joined by two arms, drawn as round-capped strokes with
/// ringed nodes (Feather's `share-2` geometry, on its 24px grid). The Fluent
/// set has no share glyph with this read at caption weight.
fn share_mark(g: &mut Gfx, r: Rect, color: Rgba) {
    let u = r.w.min(r.h).min(20.0) / 24.0;
    let (cx, cy) = r.center();
    let x = |v: f32| cx + (v - 12.0) * u;
    let y = |v: f32| cy + (v - 12.0) * u;
    let w = (2.0 * u).max(1.1);
    let node = 3.0 * u;
    g.ring(x(18.0), y(5.0), node, color, w);
    g.ring(x(6.0), y(12.0), node, color, w);
    g.ring(x(18.0), y(19.0), node, color, w);
    g.line_round(x(8.59), y(13.51), x(15.42), y(17.49), color, w);
    g.line_round(x(15.41), y(6.51), x(8.59), y(10.49), color, w);
}

pub fn icon(g: &mut Gfx, kind: Icon, r: Rect, color: Rgba) {
    let size = r.w.min(r.h).min(20.0);
    if size <= 0.0 || color.3 == 0 {
        return;
    }
    if matches!(
        kind,
        Icon::Bold | Icon::Italic | Icon::Underline | Icon::Strike
    ) {
        letterform(g, kind, r, color);
        return;
    }
    if kind == Icon::Export {
        share_mark(g, r, color);
        return;
    }
    let s = size / 20.0;
    let (cx, cy) = r.center();
    let ox = cx - size * 0.5;
    let oy = cy - size * 0.5;
    // The raw 20px Fluent strokes are drawn for a 20px box and read thin on an
    // 18px toolbar button, so the line is fattened to roughly two pixels.
    // The Fluent dismiss glyph is one self-crossing contour: outlining it (the
    // usual fattening) grows its cap slivers into stray hairs, so it is filled
    // at its authored weight instead.
    let weight = if kind == Icon::Close { 0.0 } else { size * 0.055 };
    // One tone for the whole set: the line work alone, in the theme's ink.
    paint(g, glyph(kind), color, ox, oy, s, weight);
}

fn dist(a: (f32, f32), b: (f32, f32)) -> f32 {
    ((a.0 - b.0).powi(2) + (a.1 - b.1).powi(2)).sqrt()
}

pub fn fill_polygon(g: &mut Gfx, pts: &[(f32, f32)], color: Rgba) {
    if pts.len() < 3 {
        return;
    }
    unsafe {
        let Ok(geo) = g.factory.CreatePathGeometry() else {
            return;
        };
        let Ok(sink) = geo.Open() else {
            return;
        };
        sink.BeginFigure(
            D2D_POINT_2F {
                x: pts[0].0,
                y: pts[0].1,
            },
            D2D1_FIGURE_BEGIN_FILLED,
        );
        for p in &pts[1..] {
            sink.AddLine(D2D_POINT_2F { x: p.0, y: p.1 });
        }
        sink.EndFigure(D2D1_FIGURE_END_CLOSED);
        let _ = sink.Close();
        let brush = g.brush(color);
        let _ = g.ctx.FillGeometry(&geo, &brush, None::<&ID2D1Brush>);
    }
}

/// dona.ai-style checkbox: rounded square, animated tick, filled when done.
pub fn task_box(g: &mut Gfx, r: Rect, checked: bool, progress: f32, accent: Rgba, line: Rgba, on_accent: Rgba) {
    let p = progress.clamp(0.0, 1.0);
    let radius = 4.0;
    if checked || p > 0.0 {
        let fill = if checked {
            accent
        } else {
            accent.with_alpha((accent.3 as f32 * p) as u8)
        };
        g.fill_rrect(r, radius, fill);
    }
    if !checked && p < 1.0 {
        // outline grows from hairline to accent while animating
        g.stroke_rrect(r.inset(0.5, 0.5), radius, line, 1.2);
    }
    if p > 0.0 {
        let cx = r.x + r.w * 0.5;
        let cy = r.y + r.h * 0.5;
        let u = r.w * 0.5;
        let p1 = (cx - u * 0.52, cy + u * 0.02);
        let p2 = (cx - u * 0.10, cy + u * 0.42);
        let p3 = (cx + u * 0.55, cy - u * 0.38);
        let len1 = dist(p1, p2);
        let len2 = dist(p2, p3);
        let total = len1 + len2;
        let mut remaining = total * p;
        let col = if checked { on_accent } else { accent };
        if remaining > 0.0 {
            let f = (remaining / len1).min(1.0);
            let mid = (p1.0 + (p2.0 - p1.0) * f, p1.1 + (p2.1 - p1.1) * f);
            g.line(p1.0, p1.1, mid.0, mid.1, col, 1.7);
            remaining -= len1;
            if remaining > 0.0 {
                let f2 = (remaining / len2).min(1.0);
                let end = (p2.0 + (p3.0 - p2.0) * f2, p2.1 + (p3.1 - p2.1) * f2);
                g.line(p2.0, p2.1, end.0, end.1, col, 1.7);
            }
        }
    }
}

pub fn chevron(g: &mut Gfx, cx: f32, cy: f32, dir: Icon, color: Rgba, size: f32) {
    icon(
        g,
        dir,
        Rect::new(cx - size * 0.5, cy - size * 0.5, size, size),
        color,
    );
}

/// Small "more" dots used on tab hover affordances.
pub fn dots(g: &mut Gfx, cx: f32, cy: f32, color: Rgba) {
    for i in -1..=1 {
        g.fill_circle(cx + i as f32 * 4.0, cy, 1.2, color);
    }
}

/// The NoteRift app mark: a folded page on a dark rounded badge.
/// Drawn from geometry so it stays crisp at every DPI.
pub fn logo(g: &mut Gfx, r: Rect) {
    let s = r.w.min(r.h);
    let badge = Rect::new(r.x, r.y, s, s);
    g.fill_rrect(badge, s * 0.26, Rgba::rgb(0x15, 0x16, 0x1A));
    let paper = Rgba(0xF7, 0xF3, 0xEA, 0xFF);
    let fold = Rgba(0xF2, 0x8C, 0x38, 0xFF);
    let px = badge.x + s * 0.24;
    let py = badge.y + s * 0.20;
    let pw = s * 0.52;
    let ph = s * 0.60;
    let cut = s * 0.20;
    // Page body, then the folded corner as two triangles.
    g.fill_rrect(
        Rect::new(px, py + cut * 0.5, pw - cut * 0.5, ph - cut * 0.5),
        s * 0.05,
        paper,
    );
    g.fill_rect(Rect::new(px, py, pw - cut, ph - cut), paper);
    fill_polygon(
        g,
        &[
            (px + pw - cut, py),
            (px + pw, py + cut),
            (px + pw - cut, py + cut),
        ],
        fold,
    );
}

/// Toolbar colour control: an `A` over a bar painted in the colour that would
/// be applied. The glyph and the bar share one centre line.
pub fn color_button(
    gfx: &mut Gfx,
    r: Rect,
    highlight: bool,
    glyph: Rgba,
    bar: Rgba,
    base: Rgba,
) {
    let cx = r.x + r.w * 0.5;
    if highlight {
        // Marker nib behind the letter.
        gfx.fill_rrect(
            Rect::new(cx - 6.5, r.y + 7.0, 13.0, 11.0),
            2.5,
            if bar.3 == 0 { base } else { bar },
        );
        gfx.draw_text(
            "A",
            Rect::new(cx - 10.0, r.y + 4.5, 20.0, 16.0),
            "Segoe UI",
            12.0,
            true,
            false,
            glyph,
            1,
        );
    } else {
        gfx.draw_text(
            "A",
            Rect::new(cx - 10.0, r.y + 4.0, 20.0, 17.0),
            "Segoe UI",
            13.0,
            true,
            false,
            glyph,
            1,
        );
    }
    let bw = 14.0;
    let bh = 3.4;
    let bar_r = Rect::new(cx - bw * 0.5, r.y + r.h - 10.0, bw, bh);
    if bar.3 < 255 {
        gfx.fill_rrect(bar_r, bh * 0.5, base);
    }
    gfx.fill_rrect(bar_r, bh * 0.5, bar);
    if bar.3 == 0 {
        gfx.stroke_rrect(bar_r, bh * 0.5, glyph.with_alpha(0x60), 1.0);
    }
}
