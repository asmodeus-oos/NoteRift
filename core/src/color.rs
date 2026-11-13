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
            8 => Some(Rgba(hex(0)