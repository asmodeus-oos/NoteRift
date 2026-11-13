//! Shared UI primitives: rectangles, hit regions, actions and a tiny text field.

#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl Rect {
    pub const fn new(x: f32, y: f32, w: f32, h: f32) -> Self {
        Self { x, y, w, h }
    }
    pub fn right(&self) -> f32 {
        self.x + self.w
    }
    pub fn bottom(&self) -> f32 {
        self.y + self.h
    }
    pub fn center(&self) -> (f32, f32) {
        (self.x + self.w * 0.5, self.y + self.h * 0.5)
    }
    pub fn contains(&self, px: f32, py: f32) -> bool {
        px >= self.x && px < self.right() && py >= self.y && py < self.bottom()
    }
    pub fn inset(&self, dx: f32, dy: f32) -> Rect {
        Rect::new(self.x + dx, self.y + dy, (self.w - dx * 2.0).max(0.0), (self.h - dy * 2.0).max(0.0))
    }
    pub fn offset(&self, dx: f32, dy: f32) -> Rect {
        Rect::new(self.x + dx, self.y + dy, self.w, self.h)
    }
    pub fn at_size(&self, w: f32, h: f32) -> Rect {
        Rect::new(self.x, self.y, w, h)
    }
    pub fn intersect(&self, o: Rect) -> Rect {
        let x = self.x.max(o.x);
        let y = self.y.max(o.y);
        let r = self.right().min(o.right());
        let b = self.bottom().min(o.bottom());
        Rect::new(x, y, (r - x).max(0.0), (b - y).max(0.0))
    }
    pub fn is_empty(&self) -> bool {
        self.w <= 0.0 || self.h <= 0.0
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Act {
    None,
    // window buttons
    Min,
    Max,
    CloseWindow,
    // tabs
    Tab(usize),
    TabClose(usize),
    TabNew,
    // formatting
    Bold,
    Italic,
    Underline,
    Strike,
    FontPicker,
    FontSizeDec,
    FontSizeInc,
    FontSizeField,
    LineHeight,
    TextColor,
    HighlightColor,
    Bullet,
    Number,
    Task,
    IndentInc,
    IndentDec,
    ThemeToggle,
    Search,
    Print,
    Save,
    Export,
    Copy,
    Delete,
    // dropdown / popup items