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
        se