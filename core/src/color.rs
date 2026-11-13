//! Monochrome-first color primitive used by the document model and the renderer.

use serde::{Deserialize, Deserializer, Serialize, Serializer};

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, Hash)]
pub struct Rgba(pub u8, pub u8, pub u8, pub u8);

impl Rgba {
    pub const fn rgb(r: u8, g: u8, b: u8) -> Self {
        Self(r, g, b, 255)
    }
    pub const fn rgba(r: u8, g: u8, b: u8, a: u8) -> Self {
        Self(r, g, b, a)
    }

    pub const TRANSPARENT: Rgba = Rgba(0, 0, 0, 0);
    pub const BLACK: Rgba = Rgba(0, 0, 0, 255);
    pub const WHITE: Rgba = Rgba(255, 255, 255, 255);

    pub fn parse_hex(s: &str) -> Option<Self> {
        let s = s.trim().trim_start_matches('#');
        // Validate before slicing: a document (or a paste) can contain any
        // string, and slicing by byte index panics on multi-byte input.
        if !s.chars().all(|c| c.is_ascii_hexdigit()) {
            return None;
        }
        let hex = |i: usize| u8::from_str_radix(&s[i..i + 2], 16).ok();
        let d = |i: usize| {
            let v = u8::from_str_radix(&s[i..i + 1], 16).ok()?;
            Some(v * 17)
        };
        match s.len() {
            3 => Some(Rgba(d(0)?, d(1)?, d(2)?, 255)),
            6 => Some(Rgba(hex(0)?, hex(2)?, hex(4)?, 255)),
            8 => Some(Rgba(hex(0)?, hex(2)?, hex(4)?, hex(6)?)),
            _ => None,
        }
    }

    pub fn hex(&self) -> String {
        if self.3 == 255 {
            format!("#{:02X}{:02X}{:02X}", self.0, self.1, self.2)
        } else {
            format!("#{:02X}{:02X}{:02X}{:02X}", self.0, self.1, self.2, self.3)
        }
    }

    pub fn with_alpha(&self, a: u8) -> Self {
        Rgba(self.0, self.1, self.2, a)
    }

    pub fn mul_alpha(&self, f: f32) -> Self {
        Rgba(self.0, self.1, self.2, ((self.3 as f32) * f.clamp(0.0, 1.0)) as u8)
    }

    /// Premultiplied components in 0..1 for Direct2D.
    pub fn pm(&self) -> [f32; 4] {
        let a = self.3 as f32 / 255.0;
        [
            (self.0 as f32 / 255.0) * a,
            (self.1 as f32 / 255.0) * a,
            (self.2 as f32 / 255.0) * a,
            a,
        ]
    }

    /// Straight components in 0..1 for PDF.
    pub fn sf(&self) -> [f32; 3] {
        [
            self.0 as f32 / 255.0,
            self.1 as f32 / 255.0,
            self.2 as f32 / 255.0,
        ]
    }

    pub fn mix(&self, other: Rgba, t: f32) -> Rgba {
        let t = t.clamp(0.0, 1.0);
        let l = |a: u8, b: u8| (a as f32 + (b as f32 - a as f32) * t) as u8;
        Rgba(l(self.0, other.0), l(self.1, other.1), l(self.2, other.2), l(self.3, other.3))
    }
}

impl Serialize for Rgba {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(&self.hex())
    }
}

impl<'de> Deserialize<'de> for Rgba {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let s = String::deserialize(d)?;
        Rgba::parse_hex(&s).ok_or_else(|| serde::de::Error::custom(format!("bad color {s}")))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hex_roundtrip() {
        let c = Rgba::rgb(232, 184, 75);
        assert_eq!(c.hex(), "#E8B84B");
        assert_eq!(Rgba::parse_hex("#e8b84b"), Some(c));
        assert_eq!(Rgba::parse_hex("E8B84B"), Some(c));
        assert_eq!(Rgba::parse_hex("#fff"), Some(Rgba::WHITE));
        assert_eq!(
            Rgba::parse_hex("#11223380"),
            Some(Rgba(0x11, 0x22, 0x33, 0x80))
        );
        assert!(Rgba::parse_hex("zz").is_none());
    }

    #[test]
    fn malformed_multibyte_input_does_not_panic() {
        // A hostile or corrupted document must never take the process down.
        assert_eq!(Rgba::parse_hex("\u{1F600}\u{1F600}"), None);
        assert_eq!(Rgba::parse_hex("h\u{e9}llo!"), None);
        assert_eq!(Rgba::parse_hex("#\u{00e9}\u{00e9}\u{00e9}"), None);
        assert_eq!(Rgba::parse_hex(""), None);
    }
}
