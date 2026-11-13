//! Design tokens. Two complete token sets (light / dark); switching swaps the
//! whole set so every surface re-skins in the same frame.

use crate::color::Rgba;

#[derive(Clone, Debug)]
pub struct Theme {
    pub dark: bool,
    /// Opaque tint behind [`Theme::chrome`]; kept as a token so the light/dark
    /// cross-fade can move the translucent chrome continuously.
    pub chrome_tint: Rgba,
    pub mica_tint: Rgba,
    pub window_bg: Rgba,
    pub card: Rgba,
    pub card_border: Rgba,
    pub raised: Rgba,
    pub raised_border: Rgba,
    pub sunken: Rgba,
    pub control_hover: Rgba,
    pub control_pressed: Rgba,
    pub control_active: Rgba,
    pub text: Rgba,
    pub text_muted: Rgba,
    pub text_faint: Rgba,
    pub text_on_accent: Rgba,
    pub hairline: Rgba,
    pub hairline_strong: Rgba,
    pub accent: Rgba,
    pub accent_soft: Rgba,
    pub accent_strong: Rgba,
    pub caret: Rgba,
    pub selection: Rgba,
    pub find_match: Rgba,
    pub find_current: Rgba,
    pub scrollbar: Rgba,
    pub scrollbar_hover: Rgba,
    pub shadow: Rgba,
    pub danger: Rgba,
    pub task_done: Rgba,
}

/// Chrome "accent": the interface is strictly monochrome, so this is just the
/// strongest neutral of the active set. Colour lives in the document only.
pub const ACCENT: Rgba = Rgba(0x1A, 0x1A, 0x1A, 0xFF);

impl Theme {
    pub fn light() -> Self {
        Theme {
            dark: false,
            chrome_tint: Rgba::rgb(0xF6, 0xF6, 0xF6),
            mica_tint: Rgba::rgba(0xFA, 0xFA, 0xFA, 0x8C),
            window_bg: Rgba::rgb(0xF3, 0xF3, 0xF3),
            card: Rgba::rgb(0xFF, 0xFF, 0xFF),
            card_border: Rgba::rgba(0, 0, 0, 0x12),
            raised: Rgba::rgba(0xFC, 0xFC, 0xFC, 0xFA),
            raised_border: Rgba::rgba(0, 0, 0, 0x1C),
            sunken: Rgba::rgba(0, 0, 0, 0x06),
            control_hover: Rgba::rgba(0, 0, 0, 0x08),
            control_pressed: Rgba::rgba(0, 0, 0, 0x12),
            control_active: Rgba::rgba(0, 0, 0, 0x0E),
            text: Rgba::rgb(0x1A, 0x1A, 0x1A),
            text_muted: Rgba::rgb(0x5E, 0x5E, 0x5E),
            // ≥4.5:1 against the light card and window backgrounds (WCAG AA
            // for the 11–11.5px status bar and menu shortcuts).
            text_faint: Rgba::rgb(0x6B, 0x6B, 0x6B),
            text_on_accent: Rgba::rgb(0xFF, 0xFF, 0xFF),
            hairline: Rgba::rgba(0, 0, 0, 0x12),
            hairline_strong: Rgba::rgba(0, 0, 0, 0x24),
            accent: ACCENT,
            accent_soft: Rgba::rgba(0, 0, 0, 0x3A),
            accent_strong: Rgba::rgb(0x38, 0x38, 0x38),
            caret: Rgba::rgb(0x1A, 0x1A, 0x1A),
            selection: Rgba::rgba(0x1A, 0x1A, 0x1A, 0x1E),
            find_match: Rgba::rgba(0x1A, 0x1A, 0x1A, 0x14),
            find_current: Rgba::rgba(0x1A, 0x1A, 0x1A, 0x30),
            scrollbar: Rgba::rgba(0, 0, 0, 0x2A),
            scrollbar_hover: Rgba::rgba(0, 0, 0, 0x4A),
            shadow: Rgba::rgba(0, 0, 0, 0x1E),
            danger: Rgba::rgb(0xC4, 0x2B, 0x1C),
            task_done: Rgba::rgb(0x8E, 0x8E, 0x8E),
        }
    }

    pub fn dark() -> Self {
        Theme {
            dark: true,
            chrome_tint: Rgba::rgb(0x1E, 0x1E, 0x1E),
            mica_tint: Rgba::rgba(0x1C, 0x1C, 0x1C, 0x9A),
            window_bg: Rgba::rgb(0x20, 0x20, 0x20),
            card: Rgba::rgb(0x26, 0x26, 0x26),
            card_border: Rgba::rgba(0xFF, 0xFF, 0xFF, 0x10),
            raised: Rgba::rgba(0x2E, 0x2E, 0x2E, 0xFA),
            raised_border: Rgba::rgba(0xFF, 0xFF, 0xFF, 0x1C),
            sunken: Rgba::rgba(0, 0, 0, 0x30),
            control_hover: Rgba::rgba(0xFF, 0xFF, 0xFF, 0x0C),
            control_pressed: Rgba::rgba(0xFF, 0xFF, 0xFF, 0x18),
            control_active: Rgba::rgba(0xFF, 0xFF, 0xFF, 0x14),
            text: Rgba::rgb(0xF0, 0xF0, 0xF0),
            text_muted: Rgba::rgb(0xA2, 0xA2, 0xA2),
            // ≥4.5:1 against the dark card and window backgrounds.
            text_faint: Rgba::rgb(0x9A, 0x9A, 0x9A),
            text_on_accent: Rgba::rgb(0x14, 0x14, 0x14),
            hairline: Rgba::rgba(0xFF, 0xFF, 0xFF, 0x12),
            hairline_strong: Rgba::rgba(0xFF, 0xFF, 0xFF, 0x26),
            accent: Rgba::rgb(0xF0, 0xF0, 0xF0),
            accent_soft: Rgba::rgba(0xFF, 0xFF, 0xFF, 0x44),
            accent_strong: Rgba::rgb(0xFF, 0xFF, 0xFF),
            caret: Rgba::rgb(0xF0, 0xF0, 0xF0),
            selection: Rgba::rgba(0xFF, 0xFF, 0xFF, 0x1E),
            find_match: Rgba::rgba(0xFF, 0xFF, 0xFF, 0x14),
            find_current: Rgba::rgba(0xFF, 0xFF, 0xFF, 0x36),
            scrollbar: Rgba::rgba(0xFF, 0xFF, 0xFF, 0x24),
            scrollbar_hover: Rgba::rgba(0xFF, 0xFF, 0xFF, 0x44),
            shadow: Rgba::rgba(0, 0, 0, 0x66),
            danger: Rgba::rgb(0xC4, 0x2B, 0x1C),
            task_done: Rgba::rgb(0x7A, 0x7A, 0x7A),
        }
    }

    pub fn toggle(&self) -> Self {
        if self.dark {
            Theme::light()
        } else {
            Theme::dark()
        }
    }

    /// One frame of the light/dark cross-fade: every token moved `t` of the way
    /// from `self` to `to`. `dark` follows the destination so shell bits that
    /// can only be on or off (sun/moon, DWM backdrop) switch once, up front.
    pub fn lerp(&self, to: &Theme, t: f32) -> Theme {
        let t = t.clamp(0.0, 1.0);
        let m = |a: Rgba, b: Rgba| a.mix(b, t);
        Theme {
            dark: to.dark,
            chrome_tint: m(self.chrome_tint, to.chrome_tint),
            mica_tint: m(self.mica_tint, to.mica_tint),
            window_bg: m(self.window_bg, to.window_bg),
            card: m(self.card, to.card),
            card_border: m(self.card_border, to.card_border),
            raised: m(self.raised, to.raised),
            raised_border: m(self.raised_border, to.raised_border),
            sunken: m(self.sunken, to.sunken),
            control_hover: m(self.control_hover, to.control_hover),
            control_pressed: m(self.control_pressed, to.control_pressed),
            control_active: m(self.control_active, to.control_active),
            text: m(self.text, to.text),
            text_muted: m(self.text_muted, to.text_muted),
            text_faint: m(self.text_faint, to.text_faint),
            text_on_accent: m(self.text_on_accent, to.text_on_accent),
            hairline: m(self.hairline, to.hairline),
            hairline_strong: m(self.hairline_strong, to.hairline_strong),
            accent: m(self.accent, to.accent),
            accent_soft: m(self.accent_soft, to.accent_soft),
            accent_strong: m(self.accent_strong, to.accent_strong),
            caret: m(self.caret, to.caret),
            selection: m(self.selection, to.selection),
            find_match: m(self.find_match, to.find_match),
            find_current: m(self.find_current, to.find_current),
            scrollbar: m(self.scrollbar, to.scrollbar),
            scrollbar_hover: m(self.scrollbar_hover, to.scrollbar_hover),
            shadow: m(self.shadow, to.shadow),
            danger: m(self.danger, to.danger),
            task_done: m(self.task_done, to.task_done),
        }
    }

    /// Translucent chrome fill used over the Mica backdrop.
    pub fn chrome(&self, alpha: u8) -> Rgba {
        Rgba(self.chrome_tint.0, self.chrome_tint.1, self.chrome_tint.2, alpha)
    }
}

/// Swatches offered by the text-colour picker: monochrome ramp + the warm accent.
pub const TEXT_SWATCHES: [Rgba; 12] = [
    Rgba(0x1A, 0x1A, 0x1C, 255),
    Rgba(0x3D, 0x3D, 0x44, 255),
    Rgba(0x5E, 0x5E, 0x66, 255),
    Rgba(0x8E, 0x8E, 0x96, 255),
    Rgba(0xB4, 0xB4, 0xBA, 255),
    Rgba(0xD6, 0xD6, 0xDA, 255),
    Rgba(0xFF, 0xFF, 0xFF, 255),
    Rgba(0xE8, 0xB8, 0x4B, 255),
    Rgba(0xC8, 0x96, 0x22, 255),
    Rgba(0x8A, 0x6A, 0x2A, 255),
    Rgba(0xC6, 0x2B, 0x2B, 255),
    Rgba(0x2B, 0x6C, 0xC6, 255),
];

/// Swatches offered by the highlight picker: warm tints first, then neutrals.
pub const HIGHLIGHT_SWATCHES: [Rgba; 12] = [
    Rgba(0xE8, 0xB8, 0x4B, 0x66),
    Rgba(0xF2, 0xD9, 0x8A, 0x70),
    Rgba(0xF6, 0xE7, 0xBC, 0x90),
    Rgba(0xE9, 0xD8, 0xC0, 0x80),
    Rgba(0xD9, 0xE3, 0xC8, 0x70),
    Rgba(0xCF, 0xDE, 0xE8, 0x70),
    Rgba(0xE3, 0xCF, 0xDE, 0x70),
    Rgba(0xE0, 0xE0, 0xE0, 0x70),
    Rgba(0x9E, 0x9E, 0x9E, 0x50),
    Rgba(0xE8, 0xB8, 0x4B, 0xA0),
    Rgba(0xC8, 0x96, 0x22, 0x88),
    Rgba(0xFF, 0xFF, 0xFF, 0x00),
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cross_fade_runs_between_the_two_palettes() {
        let (light, dark) = (Theme::light(), Theme::dark());
        assert_eq!(light.lerp(&dark, 0.0).window_bg, light.window_bg);
        assert_eq!(light.lerp(&dark, 1.0).window_bg, dark.window_bg);
        let mid = light.lerp(&dark, 0.5);
        assert_ne!(mid.window_bg, light.window_bg);
        assert_ne!(mid.window_bg, dark.window_bg);
        // The shell switches at once, translucency keeps its alpha.
        assert!(mid.dark);
        assert_eq!(mid.chrome(0x33).3, 0x33);
    }
}

pub struct Metrics;

impl Metrics {
    pub const TITLEBAR_H: f32 = 40.0;
    pub const TABSTRIP_H: f32 = 48.0;
    pub const TOOLBAR_H: f32 = 46.0;
    pub const STATUS_H: f32 = 28.0;
    pub const RADIUS: f32 = 8.0;
    pub const BTN: f32 = 30.0;
    pub const GAP: f32 = 4.0;
    pub const UI_TEXT: f32 = 13.0;
    pub const SMALL_TEXT: f32 = 11.5;
    pub const SCROLLBAR_W: f32 = 10.0;
    pub const CANVAS_PAD_X: f32 = 64.0;
    pub const CANVAS_PAD_TOP: f32 = 40.0;
    pub const INDENT_STEP: f32 = 22.0;
}
