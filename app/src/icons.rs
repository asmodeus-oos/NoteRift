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
                        let _ = sink.EndFigure(D2D1_FIGURE_END_CLO