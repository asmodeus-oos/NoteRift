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
    MenuItem(usize),
    FontItem(usize),
    LineHeightItem(usize),
    SwatchText(usize),
    SwatchHighlight(usize),
    HexApplyText,
    HexApplyHighlight,
    ExportItem(usize),
    ConfirmDeleteYes,
    ConfirmDeleteNo,
    PrintConfirm,
    PrintClose,

    PrintPicker,
    PrintItem(usize),
    PrintCopiesDec,
    PrintCopiesInc,
    PrintRangeAll,
    PrintRangeCurrent,
    SaveAsDialog,
    // context menu
    Cut,
    Paste,
    PastePlain,
    SelectAll,
    Undo,
    Redo,
    InsertTask,
    SubMenuOpen,
    SubBullet,
    SubNumber,
    SubNone,
    SubIndentInc,
    SubIndentDec,
    // find bar
    FindNext,
    FindPrev,
    FindReplaceOne,
    FindReplaceAll,
    FindClose,
    // editor
    TaskToggle(usize),
    // focus / overlays
    FocusFindQuery,
    FocusFindReplace,
    FocusHex,
    FocusFontSearch,
    Dismiss,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Cursor {
    Arrow,
    IBeam,
    Hand,
}

#[derive(Clone, Debug)]
pub struct Hit {
    pub rect: Rect,
    pub act: Act,
    pub cursor: Cursor,
}

/// Single-line text field used by find, hex colour and font search inputs.
#[derive(Clone, Debug, Default)]
pub struct TextField {
    pub value: String,
    pub cursor: usize,
    pub placeholder: &'static str,
    pub max_chars: usize,
    /// Set when the field opens holding a value the user is expected to replace
    /// (the size box seeds itself with the current size): the first typed
    /// character clears the field, as if the text were selected.
    pub replace_on_type: bool,
}

impl TextField {
    pub fn new(placeholder: &'static str) -> Self {
        Self {
            value: String::new(),
            cursor: 0,
            placeholder,
            max_chars: 512,
            replace_on_type: false,
        }
    }
    pub fn set(&mut self, v: &str) {
        self.value = v.to_string();
        self.cursor = self.value.len();
    }
    pub fn clear(&mut self) {
        self.value.clear();
        self.cursor = 0;
    }
    pub fn insert(&mut self, c: char) {
        if self.max_chars > 0 && self.value.chars().count() >= self.max_chars {
            return;
        }
        if self.replace_on_type {
            self.clear();
            self.replace_on_type = false;
        }
        if !self.value.is_char_boundary(self.cursor) {
            self.cursor = self.value.len();
        }
        self.value.insert(self.cursor, c);
        self.cursor += c.len_utf8();
    }
    pub fn backspace(&mut self) -> bool {
        if self.cursor == 0 {
            return false;
        }
        let mut prev = self.cursor - 1;
        while prev > 0 && !self.value.is_char_boundary(prev) {
            prev -= 1;
        }
        self.value.replace_range(prev..self.cursor, "");
        self.cursor = prev;
        true
    }
    pub fn delete(&mut self) -> bool {
        if self.cursor >= self.value.len() {
            return false;
        }
        let mut next = self.cursor + 1;
        while next < self.value.len() && !self.value.is_char_boundary(next) {
            next += 1;
        }
        self.value.replace_range(self.cursor..next, "");
        true
    }
    pub fn left(&mut self) {
        let mut p = self.cursor.saturating_sub(1);
        while p > 0 && !self.value.is_char_boundary(p) {
            p -= 1;
        }
        self.cursor = p;
    }
    pub fn right(&mut self) {
        if self.cursor >= self.value.len() {
            return;
        }
        let mut n = self.cursor + 1;
        while n < self.value.len() && !self.value.is_char_boundary(n) {
            n += 1;
        }
        self.cursor = n;
    }
    pub fn home(&mut self) {
        self.cursor = 0;
    }
    pub fn end(&mut self) {
        self.cursor = self.value.len();
    }
    pub fn is_empty(&self) -> bool {
        self.value.is_empty()
    }
}

/// True if `c` may be typed into a hex colour field.
pub fn hex_input_char(c: char) -> bool {
    c.is_ascii_hexdigit() || c == '#'
}
