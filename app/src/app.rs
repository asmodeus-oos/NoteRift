//! Application state: tabs, editing actions, selection, find/replace, files.
//!
//! Drawing lives in `chrome`, `popups` and `editor`; this module owns the model
//! and the hit-test list produced by the last frame.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use nrcore::color::Rgba;
use nrcore::doc::{Block, Doc, Fmt, LineHeight, ListKind, Para, Pos, Sel, Span};
use nrcore::theme::{Metrics, Theme};
use windows::Win32::Foundation::HWND;

use crate::chrome;
use crate::editor;
use crate::editor::{caret_rect, caret_scroll, pos_from_point, EditorView};
use crate::gfx::Gfx;
use crate::popups::{self, Popup};
use crate::ui::{Act, Cursor, Hit, Rect, TextField};
use crate::uia;
use crate::win;

pub const VK_BACK: u32 = 0x08;
pub const VK_TAB: u32 = 0x09;
pub const VK_RETURN: u32 = 0x0D;
pub const VK_ESCAPE: u32 = 0x1B;
pub const VK_PRIOR: u32 = 0x21;
pub const VK_NEXT: u32 = 0x22;
pub const VK_END: u32 = 0x23;
pub const VK_HOME: u32 = 0x24;
pub const VK_LEFT: u32 = 0x25;
pub const VK_UP: u32 = 0x26;
pub const VK_RIGHT: u32 = 0x27;
pub const VK_DOWN: u32 = 0x28;
pub const VK_DELETE: u32 = 0x2E;
pub const VK_SPACE: u32 = 0x20;

#[derive(Clone, Copy, PartialEq, Eq)]
enum EditKind {
    Type,
    Format,
    Other,
}

/// Tri-state used by the toolbar for a flag that may only cover part of the
/// selection.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FlagState {
    Off,
    Mixed,
    On,
}

/// Which part of the window owns the keyboard. `Chrome` lets a keyboard-only
/// user reach every toolbar button, tab and caption button.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[derive(Default)]
pub enum Focus {
    #[default]
    Editor,
    Chrome,
}

#[derive(Clone, Debug)]
pub struct FindState {
    pub open: bool,
    pub query: TextField,
    pub replace: TextField,
    pub matches: Vec<(Pos, Pos)>,
    pub current: usize,
    /// `None` = editor focus, `Some(false)` = query, `Some(true)` = replace.
    pub focus: Option<bool>,
}

impl Default for FindState {
    fn default() -> Self {
        Self {
            open: false,
            query: TextField::new("Find in note"),
            replace: TextField::new("Replace with"),
            matches: Vec::new(),
            current: 0,
            focus: None,
        }
    }
}

pub struct Tab {
    pub doc: Doc,
    pub path: PathBuf,
    /// Where a not-yet-saved note is being kept safe between autosaves.
    pub recovery: Option<PathBuf>,
    pub dirty: bool,
    pub sel: Sel,
    pub scroll: f32,
    pub target_scroll: f32,
    pub last_edit: i64,
    pub view: EditorView,
    pub find: FindState,
    /// Animated checkbox state: paragraph -> (animation start, checked at start).
    pub checks: HashMap<usize, (f64, bool)>,
    pub hover_task: Option<usize>,
    /// (document, selection, estimated bytes) snapshots.
    pub undo: Vec<(Doc, Sel, usize)>,
    pub redo: Vec<(Doc, Sel, usize)>,
    pub pending: Option<Fmt>,
    pub typing_since: f64,
    pub flash: f64,
    pub click: (f64, f32, f32, u32),
    pub follow_caret: bool,
    /// Opened from a plain-text or Markdown file: saving writes the text back
    /// verbatim instead of converting the document to Markdown.
    pub text_mode: bool,
}

/// Undo history limits. A count cap alone lets a handful of large notes pin
/// gigabytes, so history is also bounded by retained bytes.
/// Notes restored into tabs at launch. Anything older is reachable with Ctrl+O.
const MAX_NOTES: usize = 200;
const UNDO_MAX_ENTRIES: usize = 200;
const UNDO_MAX_BYTES: usize = 96 * 1024 * 1024;

fn push_snapshot(stack: &mut Vec<(Doc, Sel, usize)>, doc: Doc, sel: Sel) {
    stack.push((doc, sel, 0));
    let mut total = 0usize;
    for s in stack.iter_mut() {
        if s.2 == 0 {
            s.2 = s.0.memory_bytes();
        }
        total += s.2;
    }
    while stack.len() > 1 && (stack.len() > UNDO_MAX_ENTRIES || total > UNDO_MAX_BYTES) {
        let (_, _, bytes) = stack.remove(0);
        total = total.saturating_sub(bytes);
    }
}

impl Tab {
    pub fn new(doc: Doc) -> Self {
        Self {
            doc,
            path: PathBuf::new(),
            recovery: None,
            dirty: false,
            sel: Sel::collapsed(Pos::new(0, 0)),
            scroll: 0.0,
            target_scroll: 0.0,
            last_edit: nrcore::now_unix(),
            view: EditorView::default(),
            find: FindState::default(),
            checks: HashMap::new(),
            hover_task: None,
            undo: Vec::new(),
            redo: Vec::new(),
            pending: None,
            typing_since: 0.0,
            flash: 0.0,
            click: (0.0, 0.0, 0.0, 0),
            follow_caret: false,
            text_mode: false,
        }
    }

    pub fn title(&self) -> String {
        let t = self.doc.title.trim();
        if t.is_empty() {
            "Untitled note".to_string()
        } else {
            t.to_string()
        }
    }
}

pub struct App {
    pub hwnd: HWND,
    pub tabs: Vec<Tab>,
    pub active: usize,
    pub theme: Theme,
    /// True when the DWM accepted the Mica backdrop; false -> solid fallback.
    pub mica: bool,
    pub fonts: Vec<String>,
    pub fonts_loaded: bool,
    pub popup: Option<Popup>,
    pub hits: Vec<Hit>,
    pub hover: Act,
    pub pressed: Option<Act>,
    pub now: f64,
    pub dragging: bool,
    pub drag_mode: u8,
    pub scroll_area: Rect,
    pub scrollbar_handle: Rect,
    pub scrollbar_drag: bool,
    pub view_h: f32,
    /// Keyboard ownership and the chrome control that currently has focus.
    pub focus: Focus,
    pub focus_act: Option<Act>,
    /// The size box is open for typing in the toolbar itself: the digits are
    /// entered where the value is shown, with no popup in the way.
    pub size_edit: Option<TextField>,
    /// Message collected while loading notes, shown once on the first frame.
    pub boot_notice: String,

    last_window_title: String,
    pub toast: Option<(String, f64)>,
    pub last_autosave: f64,
    pub notes_dir: PathBuf,
    pub maximized: bool,
    pub win_w: f32,
    pub win_h: f32,
    pub mouse: (f32, f32),
    pub canvas_rect: Rect,
    /// Snapshot published to the UI Automation provider.
    pub uia: Arc<uia::UiaModel>,
    /// Hover/press animation progress for the caption buttons [Min, Max, Close].
    pub caption_anim: [f32; 3],
    /// Light/dark cross-fade: `theme` is what is on screen, `theme_to` the set
    /// being faded to, `theme_from` where the fade started.
    theme_to: Theme,
    theme_from: Theme,
    theme_anim: f32,
    last_paint_time: f64,
}

// --------------------------------------------------------------------- helpers

pub fn documents_dir() -> PathBuf {
    let home = std::env::var("USERPROFILE").unwrap_or_else(|_| ".".to_string());
    let dir = PathBuf::from(home).join("Documents").join("NoteRift");
    // Carry documents over from the pre-rebrand folder once.
    if !dir.exists() {
        let legacy = documents_dir_legacy();
        if legacy.exists() {
            if std::fs::rename(&legacy, &dir).is_err() {
                let _ = std::fs::create_dir_all(&dir);
                if let Ok(entries) = std::fs::read_dir(&legacy) {
                    for e in entries.flatten() {
                        let to = dir.join(e.file_name());
                        let _ = std::fs::copy(e.path(), to);
                    }
                }
            }
        }
    }
    dir
}

fn documents_dir_legacy() -> PathBuf {
    let home = std::env::var("USERPROFILE").unwrap_or_else(|_| ".".to_string());
    PathBuf::from(home).join("Documents").join("MicaNotes")
}

pub fn sanitize_name(title: &str) -> String {
    let mut out = String::new();
    for c in title.chars() {
        if c.is_alphanumeric() || c == ' ' || c == '-' || c == '_' {
            out.push(c);
        } else if c == '\'' || c == '\u{2019}' {
            // drop apostrophes
        } else {
            out.push(' ');
        }
    }
    let out = out.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut trimmed: String = out.chars().take(60).collect();
    trimmed = trimmed.trim().to_string();
    if trimmed.is_empty() {
        "Untitled note".into()
    } else {
        trimmed
    }
}

/// Lower-case extension of a path, or an empty string.
pub fn file_ext(path: &Path) -> String {
    path.extension()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .to_ascii_lowercase()
}

/// Import a text file as a document: one paragraph per line, no styling.
fn doc_from_text(font: &str, text: &str) -> Doc {
    let text = text.trim_start_matches('\u{feff}');
    let normalized = text.replace("\r\n", "\n").replace('\r', "\n");
    let mut d = Doc::new(font, 15.5);
    if !normalized.is_empty() {
        d.insert_text(Pos::new(0, 0), &normalized);
    }
    d
}

/// Point size used as the base for the toolbar stepper and size field.
///
/// A selection is measured at its *start*: the caret is the moving end of the
/// selection, and `fmt_at` at that byte belongs to the following run, so using
/// it would step from the neighbouring text and appear to stop working.
fn edit_size(doc: &Doc, sel: Sel, pending: Option<&Fmt>) -> f32 {
    if sel.is_collapsed() {
        pending
            .and_then(|f| f.size)
            .or_else(|| doc.fmt_at(sel.caret).size)
            .unwrap_or(doc.default_size)
    } else {
        doc.fmt_at(sel.start())
            .size
            .unwrap_or(doc.default_size)
    }
}

/// A point size as the toolbar and the size box show it: whole points carry no
/// decimal, fractional ones keep a single place.
pub fn fmt_pt(size: f32) -> String {
    if (size - size.round()).abs() < 0.05 {
        format!("{size:.0}")
    } else {
        format!("{size:.1}")
    }
}

/// Serialise a document in the format implied by the destination extension.
pub fn doc_bytes(path: &Path, doc: &Doc) -> Vec<u8> {
    match file_ext(path).as_str() {
        "md" | "markdown" => nrcore::md::to_markdown(doc).into_bytes(),
        "txt" | "text" | "log" => doc.plain_text().into_bytes(),
        _ => doc.to_json().into_bytes(),
    }
}

/// Bytes to persist for a tab. Text-mode notes keep their Markdown or plain
/// text byte-for-byte; rich notes are converted to the chosen format.
fn save_bytes(path: &Path, doc: &Doc, text_mode: bool) -> Vec<u8> {
    let ext = file_ext(path);
    if text_mode && matches!(ext.as_str(), "md" | "markdown" | "txt" | "text" | "log") {
        doc.plain_text().into_bytes()
    } else {
        doc_bytes(path, doc)
    }
}

/// Write a file so that a crash, a full disk or an antivirus lock can never
/// leave a half-written note behind: the bytes land in a temporary sibling and
/// only replace the destination once they are safely on disk.
pub fn write_atomic(path: &Path, bytes: &[u8]) -> Result<(), String> {
    use std::io::Write;
    let mut tmp = path.to_path_buf();
    tmp.set_extension("noterift.tmp");
    let written = (|| -> std::io::Result<()> {
        let mut f = std::fs::File::create(&tmp)?;
        f.write_all(bytes)?;
        f.sync_all()?;
        Ok(())
    })();
    if let Err(e) = written {
        let _ = std::fs::remove_file(&tmp);
        return Err(e.to_string());
    }
    if let Err(e) = std::fs::rename(&tmp, path) {
        let _ = std::fs::remove_file(&tmp);
        return Err(e.to_string());
    }
    Ok(())
}

pub fn unique_path(dir: &Path, base: &str, ext: &str) -> PathBuf {
    let mut p = dir.join(format!("{base}.{ext}"));
    let mut n = 2;
    while p.exists() {
        p = dir.join(format!("{base} {n}.{ext}"));
        n += 1;
    }
    p
}

/// Case-insensitive, non-overlapping byte ranges of `q` inside `text`.
pub fn find_in(text: &str, q: &str) -> Vec<(usize, usize)> {
    if q.is_empty() || text.is_empty() {
        return Vec::new();
    }
    let hay = text.to_lowercase();
    let needle = q.to_lowercase();
    if hay.len() == text.len() && needle.len() == q.len() {
        hay.match_indices(needle.as_str())
            .map(|(i, m)| (i, i + m.len()))
            .collect()
    } else {
        text.match_indices(q)
            .map(|(i, m)| (i, i + m.len()))
            .collect()
    }
}

pub fn time_ago(then: i64, now: i64) -> String {
    let d = (now - then).max(0);
    if d < 10 {
        "just now".into()
    } else if d < 60 {
        format!("{d}s ago")
    } else if d < 3600 {
        format!("{}m ago", d / 60)
    } else if d < 86_400 {
        format!("{}h ago", d / 3600)
    } else {
        format!("{}d ago", d / 86_400)
    }
}

fn plain() -> Fmt {
    Fmt::default()
}

fn fmt_bold() -> Fmt {
    Fmt {
        bold: true,
        ..Default::default()
    }
}

fn para_block(list: ListKind, indent: u8) -> Block {
    Block {
        list,
        indent,
        ..Default::default()
    }
}

/// A paragraph built from a list of (text, formatting) pieces.
fn rich(parts: &[(&str, Fmt)]) -> Para {
    let mut text = String::new();
    let mut spans = Vec::new();
    for (s, f) in parts {
        let start = text.len();
        text.push_str(s);
        spans.push(Span {
            start,
            end: text.len(),
            fmt: f.clone(),
        });
    }
    let mut p = Para::new("");
    if !text.is_empty() {
        p.text.insert(0, &text);
    }
    p.spans = spans;
    p
}

fn welcome_doc(muted: Rgba) -> Doc {
    let mut d = Doc::new("Segoe UI Variable Text", 15.5);
    let now = nrcore::now_unix();
    d.title = "Welcome to NoteRift".into();
    d.created_at = now;
    d.updated_at = now;
    let heading = Fmt {
        bold: true,
        size: Some(34.0),
        font: Some("Segoe UI Variable Display".into()),
        ..Default::default()
    };
    let section = Fmt {
        bold: true,
        size: Some(19.0),
        ..Default::default()
    };
    let hi = Fmt {
        highlight: Some(Rgba::rgba(0x1A, 0x1A, 0x1C, 0x2A)),
        ..Default::default()
    };

    let mut paras: Vec<Para> = Vec::new();
    paras.push(rich(&[("NoteRift", heading)]));
    paras.push(rich(&[
        ("Native Windows 11 rich text ", plain()),
        ("\u{00B7}", Fmt { color: Some(muted), ..Default::default() }),
        (" Direct2D + DirectWrite ", plain()),
        ("\u{00B7}", Fmt { color: Some(muted), ..Default::default() }),
        (" zero web technology", plain()),
    ]));
    let mut s = Para::new("");
    s.spans.clear();
    paras.push(s);

    paras.push(rich(&[("Everything here is drawn by hand.", section.clone())]));
    paras.push(Para::new(
        "Chrome, tabs, toolbar, swatches, menus, scrollbar and this caret are Direct2D geometry. Text is shaped and hit-tested by DirectWrite, one layout per paragraph, so mixed formatting stays on a single line.",
    ));

    let mut h = Para::new("A checklist that feels alive");
    h.spans = vec![Span { start: 0, end: h.text.len(), fmt: section.clone() }];
    paras.push(h);

    let mut b1 = Para::new("Mica material through a composition swapchain");
    b1.block = para_block(ListKind::Bullet, 0);
    paras.push(b1);
    let mut b2 = Para::new("Piece-table document model, snapshots for undo");
    b2.block = para_block(ListKind::Bullet, 0);
    paras.push(b2);
    let mut b3 = Para::new("Vector PDF, CommonMark and lossless JSON export");
    b3.block = para_block(ListKind::Bullet, 0);
    paras.push(b3);

    let mut n1 = Para::new("Select some text and toggle a format");
    n1.block = para_block(ListKind::Number, 0);
    paras.push(n1);
    let mut n2 = Para::new("Double-click a word, triple-click a paragraph");
    n2.block = para_block(ListKind::Number, 0);
    paras.push(n2);
    let mut n3 = Para::new("Right-click anywhere for the context menu");
    n3.block = para_block(ListKind::Number, 0);
    paras.push(n3);

    let mut t1 = Para::new("Toggle this checkbox");
    t1.block = para_block(ListKind::Task, 0);
    paras.push(t1);
    let mut t2 = Para::new("The tick animates and the line strikes through");
    t2.block = para_block(ListKind::Task, 0);
    t2.block.checked = true;
    paras.push(t2);
    let mut t3 = Para::new("Indent with Tab and Shift+Tab");
    t3.block = para_block(ListKind::Task, 1);
    paras.push(t3);

    let mut r = Para::new("");
    r.spans = vec![
        Span { start: 0, end: 4, fmt: fmt_bold() },
        Span { start: 4, end: 6, fmt: plain() },
        Span { start: 6, end: 12, fmt: Fmt { italic: true, ..Default::default() } },
        Span { start: 12, end: 14, fmt: plain() },
        Span { start: 14, end: 23, fmt: Fmt { underline: true, ..Default::default() } },
        Span { start: 23, end: 28, fmt: plain() },
        Span { start: 28, end: 42, fmt: Fmt { strike: true, ..Default::default() } },
        Span { start: 42, end: 57, fmt: plain() },
    ];
    let rich_text = "Bold, italic, underline, strikethrough in one line.";
    r.text.insert(0, rich_text);
    r.spans.retain(|sp| sp.end <= rich_text.len());
    paras.push(r);

    let mut hl = Para::new("A highlight on a single line, coloured like the text itself.");
    hl.spans = vec![Span { start: 0, end: hl.text.len(), fmt: hi }];
    paras.push(hl);

    let mut lh = Para::new("This paragraph is set to 1.5 line height. Tall lines make long notes breathe; the status bar keeps count of words and characters.");
    lh.block.line_height = LineHeight::P15;
    paras.push(lh);

    paras.push(Para::new(""));
    d.paras = paras;
    d
}

// ------------------------------------------------------------------------- app

impl App {
    pub fn new(hwnd: HWND, mica: bool) -> Self {
        let notes_dir = documents_dir();
        let _ = std::fs::create_dir_all(&notes_dir);
        let theme = match std::fs::read_to_string(notes_dir.join(".theme")) {
            Ok(s) if s.trim() == "dark" => Theme::dark(),
            Ok(s) if s.trim() == "light" => Theme::light(),
            _ => Theme::light(),
        };
        let mut app = Self {
            hwnd,
            tabs: Vec::new(),
            active: 0,
            theme: theme.clone(),
            mica,
            fonts: Vec::new(),
            fonts_loaded: false,
            popup: None,
            hits: Vec::new(),
            hover: Act::None,
            pressed: None,
            now: 0.0,
            dragging: false,
            drag_mode: 1,
            scroll_area: Rect::default(),
            scrollbar_handle: Rect::default(),
            scrollbar_drag: false,
            view_h: 400.0,
            focus: Focus::Editor,
            focus_act: None,
            size_edit: None,
            boot_notice: String::new(),
            last_window_title: String::new(),
            toast: None,
            last_autosave: 0.0,
            notes_dir,
            maximized: false,
            win_w: 1100.0,
            win_h: 760.0,
            mouse: (0.0, 0.0),
            canvas_rect: Rect::default(),
            uia: uia::UiaModel::new(hwnd),
            caption_anim: [0.0; 3],
            theme_from: theme.clone(),
            theme_to: theme.clone(),
            theme_anim: 1.0,
            last_paint_time: 0.0,
        };
        app.load_notes();
        app
    }

    fn load_notes(&mut self) {
        let mut entries: Vec<(PathBuf, std::time::SystemTime)> = Vec::new();
        if let Ok(rd) = std::fs::read_dir(&self.notes_dir) {
            for e in rd.flatten() {
                let p = e.path();
                let ext = p.extension().and_then(|s| s.to_str());
                if ext == Some(nrcore::FILE_EXT) || ext == Some(nrcore::LEGACY_FILE_EXT) {
                    let t = e
                        .metadata()
                        .and_then(|m| m.modified())
                        .unwrap_or(std::time::SystemTime::UNIX_EPOCH);
                    entries.push((p, t));
                }
            }
        }
        entries.sort_by(|a, b| b.1.cmp(&a.1));
        let mut skipped: Vec<String> = Vec::new();
        let total = entries.len();
        for (p, _) in entries.into_iter().take(MAX_NOTES) {
            let name = p
                .file_name()
                .map(|s| s.to_string_lossy().to_string())
                .unwrap_or_default();
            let size = std::fs::metadata(&p).map(|m| m.len()).unwrap_or(0);
            if size > nrcore::json::MAX_FILE_BYTES as u64 {
                skipped.push(format!("{name}: file too large"));
                continue;
            }
            match std::fs::read_to_string(&p)
                .map_err(|e| e.to_string())
                .and_then(|s| Doc::from_json(&s))
            {
                Ok(doc) => {
                    let mut t = Tab::new(doc);
                    t.path = p;
                    t.dirty = false;
                    self.tabs.push(t);
                }
                Err(e) => skipped.push(format!("{name}: {e}")),
            }
        }
        if total > MAX_NOTES {
            skipped.push(format!(
                "{} older note(s) not loaded — use Ctrl+O",
                total - MAX_NOTES
            ));
        }
        if !skipped.is_empty() {
            // Never fail silently: the user needs to know a note could not be
            // opened, and where it is.
            self.boot_notice = format!(
                "Could not open {} note(s) — {}",
                skipped.len(),
                skipped.first().cloned().unwrap_or_default()
            );
        }
        if self.tabs.is_empty() {
            self.tabs.push(Tab::new(welcome_doc(self.theme.text_muted)));
        }
        self.active = 0;
    }

    pub fn tab(&self) -> &Tab {
        &self.tabs[self.active.min(self.tabs.len().saturating_sub(1))]
    }

    pub fn tab_mut(&mut self) -> &mut Tab {
        let i = self.active.min(self.tabs.len().saturating_sub(1));
        &mut self.tabs[i]
    }

    pub fn toast(&mut self, msg: impl Into<String>, now: f64) {
        self.toast = Some((msg.into(), now));
    }

    pub fn filtered_fonts(&self) -> Vec<String> {
        let q = match &self.popup {
            Some(Popup::Font { search, .. }) => search.value.to_lowercase(),
            _ => String::new(),
        };
        if q.is_empty() {
            self.fonts.clone()
        } else {
            self.fonts
                .iter()
                .filter(|f| f.to_lowercase().contains(&q))
                .cloned()
                .collect()
        }
    }

    pub fn cursor(&self) -> Cursor {
        if self.dragging {
            return Cursor::IBeam;
        }
        let (x, y) = self.mouse;
        if let Some(h) = self.hit(x, y) {
            return h.cursor;
        }
        Cursor::Arrow
    }

    pub fn hit(&self, x: f32, y: f32) -> Option<Hit> {
        for h in self.hits.iter().rev() {
            if h.rect.contains(x, y) {
                return Some(h.clone());
            }
        }
        None
    }

    pub fn hit_act(&self, act: Act) -> Option<Rect> {
        self.hits.iter().rev().find(|h| h.act == act).map(|h| h.rect)
    }
}

// ----------------------------------------------------------------------- paint

impl App {
    pub fn paint(&mut self, gfx: &mut Gfx, now: f64) {
        let dt = if self.last_paint_time > 0.0 {
            (now - self.last_paint_time).clamp(0.0, 0.1) as f32
        } else {
            1.0 / 60.0
        };
        self.last_paint_time = now;
        self.now = now;
        // Animate caption button hover/press states.
        let cap_targets = [
            (self.hover == Act::Min || self.pressed == Some(Act::Min)) as i32 as f32,
            (self.hover == Act::Max || self.pressed == Some(Act::Max)) as i32 as f32,
            (self.hover == Act::CloseWindow || self.pressed == Some(Act::CloseWindow)) as i32 as f32,
        ];
        for i in 0..3 {
            let t = cap_targets[i];
            let speed = if t > self.caption_anim[i] { 14.0 } else { 10.0 };
            let step = 1.0 - (-speed * dt).exp();
            self.caption_anim[i] += (t - self.caption_anim[i]) * step;
            self.caption_anim[i] = self.caption_anim[i].clamp(0.0, 1.0);
        }
        // Cross-fade the light/dark switch over a fixed beat so every surface
        // moves together; smoothstep keeps the ends soft.
        if self.theme_anim < 1.0 {
            self.theme_anim = (self.theme_anim + dt / 0.28).min(1.0);
            let t = self.theme_anim;
            self.theme = self.theme_from.lerp(&self.theme_to, t * t * (3.0 - 2.0 * t));
        }
        if !self.fonts_loaded {
            self.fonts = gfx.system_families();
            self.fonts_loaded = true;
        }
        // Keep the caption (and therefore the UIA name Narrator announces) in
        // sync with the note that is actually in front.
        let title = format!("{} - NoteRift", self.tab().title());
        if title != self.last_window_title {
            self.last_window_title = title.clone();
            win::set_title(self.hwnd, &title);
        }
        if !self.boot_notice.is_empty() {
            let msg = std::mem::take(&mut self.boot_notice);
            self.toast(msg, now);
        }
        self.win_w = gfx.width;
        self.win_h = gfx.height;
        let w = gfx.width;
        let h = gfx.height;
        let mut hits: Vec<Hit> = Vec::with_capacity(128);

        let base = Rect::new(0.0, 0.0, w, h);
        let bg = if self.mica {
            self.theme.chrome(0xEE)
        } else {
            self.theme.window_bg
        };
        gfx.fill_rrect(base, 10.0, bg);

        let y = chrome::titlebar(self, gfx, &mut hits, w);
        let y = chrome::tabstrip(self, gfx, &mut hits, w, y);
        let y = chrome::toolbar(self, gfx, &mut hits, w, y);
        let status_y = h - Metrics::STATUS_H;
        let canvas = Rect::new(0.0, y, w, (status_y - y).max(0.0));
        self.canvas_rect = canvas;
        chrome::canvas_bg(self, gfx, canvas);
        self.paint_canvas(gfx, canvas, now, &mut hits);
        chrome::status(self, gfx, &mut hits, w, status_y);
        popups::find_bar(self, gfx, &mut hits, now);
        popups::paint(self, gfx, &mut hits, now);
        // Keyboard focus ring for the custom chrome (F6 navigation).
        if self.focus == Focus::Chrome && self.popup.is_none() {
            if let Some(act) = self.focus_act {
                if let Some(r) = hits.iter().rev().find(|h| h.act == act).map(|h| h.rect) {
                    let c = self.theme.accent_soft;
                    gfx.stroke_rrect(r.inset(1.0, 1.0), 7.0, c, 2.0);
                }
            }
        }
        self.paint_toast(gfx, now);
        self.hits = hits;
        self.uia_sync();
    }

    fn paint_canvas(&mut self, gfx: &mut Gfx, area: Rect, now: f64, hits: &mut Vec<Hit>) {
        let w = gfx.width;
        // The writing surface spans the whole canvas; only the scrollbar gutter
        // is reserved on the right, and the text padding is uniform.
        let page = Rect::new(0.0, area.y, w, area.h);
        chrome::page(self, gfx, page);
        let pad = 20.0;
        let view_rect = Rect::new(
            pad,
            page.y + pad,
            (page.w - pad * 2.0 - 16.0).max(80.0),
            (page.h - pad - 12.0).max(40.0),
        );
        self.view_h = view_rect.h;
        let theme = self.theme.clone();
        let i = self.active;
        let scroll;
        {
            let tab = &mut self.tabs[i];
            tab.view.update(
                gfx,
                &tab.doc,
                &theme,
                view_rect.x,
                view_rect.w,
                view_rect.y,
                gfx.epoch,
            );
            let max = (tab.view.content_h - view_rect.h).max(0.0);
            if tab.follow_caret {
                tab.target_scroll = caret_scroll(&tab.view, tab.sel.caret, tab.target_scroll, view_rect.h);
                tab.follow_caret = false;
            }
            tab.target_scroll = tab.target_scroll.clamp(0.0, max);
            tab.scroll += (tab.target_scroll - tab.scroll) * 0.35;
            if (tab.target_scroll - tab.scroll).abs() < 0.5 {
                tab.scroll = tab.target_scroll;
            }
            scroll = tab.scroll;
        }

        gfx.clip(view_rect);
        hits.push(Hit {
            rect: view_rect,
            act: Act::None,
            cursor: Cursor::IBeam,
        });
        {
            let tab = &self.tabs[i];
            if tab.doc.paras.len() == 1 && tab.doc.paras[0].byte_len() == 0 {
                gfx.draw_text(
                    "Start writing\u{2026}",
                    Rect::new(view_rect.x, view_rect.y + 4.0, 320.0, 30.0),
                    &tab.doc.default_font,
                    tab.doc.default_size,
                    false,
                    false,
                    theme.text_faint,
                    0,
                );
            }
            let blink = ((now - tab.flash) % 1.06) < 0.55;
            editor::draw_text(gfx, tab, &theme, view_rect, scroll, hits, now, blink);
        }
        gfx.unclip();

        // Custom scrollbar. The track is invisible until the content overflows.
        let track = Rect::new(area.right() - 16.0, area.y + 12.0, 8.0, (area.h - 24.0).max(20.0));
        self.scroll_area = track;
        let (content_h, viewport_h) = {
            let t = &self.tabs[i];
            (t.view.content_h, view_rect.h)
        };
        if content_h > viewport_h + 2.0 {
            let frac = (viewport_h / content_h).clamp(0.06, 1.0);
            let handle_h = (track.h * frac).max(30.0);
            let max = (content_h - viewport_h).max(1.0);
            let tf = (scroll / max).clamp(0.0, 1.0);
            let handle = Rect::new(
                track.x,
                track.y + (track.h - handle_h) * tf,
                track.w,
                handle_h,
            );
            self.scrollbar_handle = handle;
            let hot = handle.inset(-4.0, -2.0).contains(self.mouse.0, self.mouse.1)
                || self.scrollbar_drag;
            gfx.fill_rrect(
                handle,
                4.0,
                if hot {
                    theme.scrollbar_hover
                } else {
                    theme.scrollbar
                },
            );
            hits.push(Hit {
                rect: track,
                act: Act::None,
                cursor: Cursor::Arrow,
            });
        } else {
            self.scrollbar_handle = Rect::default();
        }
    }

    fn paint_toast(&mut self, gfx: &mut Gfx, now: f64) {
        let Some((msg, t0)) = self.toast.clone() else {
            return;
        };
        let age = (now - t0).max(0.0);
        if age > 3.0 {
            return;
        }
        let alpha = (((3.0 - age) * 4.0).clamp(0.0, 1.0)) as f32;
        let theme = self.theme.clone();
        let (tw, _) = gfx.measure_text(&msg, "Segoe UI", 12.5, false, false);
        let w = (tw + 40.0).min(gfx.width - 60.0);
        let x = (gfx.width - w) * 0.5;
        let y = gfx.height - Metrics::STATUS_H - 52.0;
        let r = Rect::new(x, y, w, 34.0);
        gfx.fill_rrect(r.offset(0.0, 2.0), 9.0, theme.shadow.mul_alpha(alpha * 0.5));
        gfx.fill_rrect(r, 9.0, theme.raised.with_alpha((theme.raised.3 as f32 * alpha) as u8));
        gfx.stroke_rrect(r, 9.0, theme.raised_border.with_alpha((theme.raised_border.3 as f32 * alpha) as u8), 1.0);
        gfx.draw_text(
            &msg,
            Rect::new(r.x + 16.0, r.y + 8.0, r.w - 32.0, 20.0),
            "Segoe UI",
            12.5,
            false,
            false,
            theme.text.with_alpha((theme.text.3 as f32 * alpha) as u8),
            1,
        );
    }

    pub fn tick(&mut self, now: f64) {
        self.now = now;
        if let Some((_, t)) = &self.toast {
            if now - t > 3.2 {
                self.toast = None;
            }
        }
        if now - self.last_autosave > 5.0 {
            self.last_autosave = now;
            self.autosave();
        }
    }

    /// Persist every dirty tab. A note that has never been saved gets a
    /// recovery file in the notes folder, so autosave and window close can
    /// never throw text away just because the user never picked a folder.
    pub fn flush_all(&mut self) -> Result<(), String> {
        let mut first_err: Option<String> = None;
        for i in 0..self.tabs.len() {
            if let Err(e) = self.flush_tab(i) {
                if first_err.is_none() {
                    first_err = Some(format!("{}: {e}", self.tabs[i].title()));
                }
            }
        }
        match first_err {
            Some(e) => Err(e),
            None => Ok(()),
        }
    }

    pub fn flush_tab(&mut self, i: usize) -> Result<(), String> {
        if i >= self.tabs.len() || !self.tabs[i].dirty {
            return Ok(());
        }
        // A brand-new note has no user-chosen location yet. Keep it in a
        // recovery file (one per tab, reused between autosaves) without
        // pretending it has been saved, so the first explicit Save still asks
        // where it should live.
        if self.tabs[i].path.as_os_str().is_empty() {
            let target = match &self.tabs[i].recovery {
                Some(p) => p.clone(),
                None => {
                    let base = sanitize_name(&self.tabs[i].doc.title);
                    let p = unique_path(
                        &self.notes_dir,
                        &format!("{base} (recovered)"),
                        nrcore::FILE_EXT,
                    );
                    self.tabs[i].recovery = Some(p.clone());
                    p
                }
            };
            let json = self.tabs[i].doc.to_json();
            return write_atomic(&target, json.as_bytes());
        }
        let target = self.tabs[i].path.clone();
        // Same writer an explicit save uses: a note opened from a .txt or .md
        // must be flushed back as text, never replaced by a JSON document.
        let bytes = save_bytes(&target, &self.tabs[i].doc, self.tabs[i].text_mode);
        write_atomic(&target, &bytes)?;
        self.tabs[i].dirty = false;
        Ok(())
    }

    /// Drop the safety copy once the text lives somewhere durable. Otherwise
    /// the recovery file is restored as a second tab on the next launch.
    fn discard_recovery(&mut self, i: usize) {
        if let Some(p) = self.tabs.get_mut(i).and_then(|t| t.recovery.take()) {
            let _ = std::fs::remove_file(p);
        }
    }

    pub fn autosave(&mut self) {
        if let Err(e) = self.flush_all() {
            self.toast(format!("Autosave failed: {e}"), self.now);
        }
    }
}

// --------------------------------------------------------------- interaction

impl App {
    fn begin_edit(&mut self, kind: EditKind, now: f64) {
        let i = self.active;
        let t = &mut self.tabs[i];
        let coalesce =
            kind == EditKind::Type && t.typing_since > 0.0 && now - t.typing_since < 1.2;
        if !coalesce {
            let snap = t.doc.clone();
            let sel = t.sel;
            push_snapshot(&mut t.undo, snap, sel);
            t.redo.clear();
        }
        t.typing_since = if kind == EditKind::Type { now } else { 0.0 };
    }

    fn mark_edit(&mut self, now: f64) {
        let i = self.active;
        let t = &mut self.tabs[i];
        t.dirty = true;
        t.last_edit = nrcore::now_unix();
        t.flash = now;
        t.follow_caret = true;
    }

    pub fn mouse_down(&mut self, x: f32, y: f32, shift: bool, now: f64) {
        self.mouse = (x, y);
        self.now = now;
        // Clicking anywhere but the size box itself applies what was typed, the
        // way leaving a field does.
        if self.size_edit.is_some() {
            let on_box = self
                .hit(x, y)
                .map(|h| h.act == Act::FontSizeField)
                .unwrap_or(false);
            if !on_box {
                self.commit_size_edit();
            }
        }
        self.focus = Focus::Editor;
        self.focus_act = None;
        // A popup is modal for pointer input: clicking the scrollbar gutter
        // must dismiss it, not scroll the document behind it.
        if self.popup.is_none()
            && self.scroll_area.contains(x, y)
            && !self.scrollbar_handle.is_empty()
        {
            let track = self.scroll_area;
            let frac = ((y - track.y - self.scrollbar_handle.h * 0.5)
                / (track.h - self.scrollbar_handle.h).max(1.0))
            .clamp(0.0, 1.0);
            let i = self.active;
            let max = (self.tabs[i].view.content_h - self.view_h).max(0.0);
            self.tabs[i].target_scroll = frac * max;
            self.tabs[i].scroll = frac * max;
            self.scrollbar_drag = true;
            return;
        }
        let Some(h) = self.hit(x, y) else {
            return;
        };
        match h.act {
            Act::None => {
                if h.cursor == Cursor::IBeam {
                    self.editor_click(x, y, shift, now);
                }
            }
            Act::Dismiss => {
                self.popup = None;
                self.hover = Act::None;
            }
            act => {
                self.pressed = Some(act);
                self.activate(act, x, y);
            }
        }
    }

    pub fn mouse_up(&mut self) {
        self.dragging = false;
        self.scrollbar_drag = false;
        self.pressed = None;
    }

    pub fn right_down(&mut self, x: f32, y: f32) {
        self.mouse = (x, y);
        let i = self.active;
        let pos = {
            let t = &self.tabs[i];
            pos_from_point(&t.view, &t.doc, x, y + t.scroll)
        };
        let t = &mut self.tabs[i];
        if pos < t.sel.start() || pos > t.sel.end() {
            t.sel = Sel::collapsed(t.doc.clamp_pos(pos));
        }
        t.flash = self.now;
        self.popup = Some(Popup::Context {
            at: (x, y),
            sub: false,
            sel: 0,
        });
    }

    pub fn mouse_move(&mut self, x: f32, y: f32) {
        self.mouse = (x, y);
        self.hover = self.hit(x, y).map(|h| h.act).unwrap_or(Act::None);
        let i = self.active;
        let mut hover_task = None;
        for h in self.hits.iter().rev() {
            if let Act::TaskToggle(pi) = h.act {
                if h.rect.contains(x, y) {
                    hover_task = Some(pi);
                }
                break;
            }
        }
        self.tabs[i].hover_task = hover_task;
        if self.scrollbar_drag {
            let track = self.scroll_area;
            let frac = ((y - track.y - self.scrollbar_handle.h * 0.5)
                / (track.h - self.scrollbar_handle.h).max(1.0))
            .clamp(0.0, 1.0);
            let max = (self.tabs[i].view.content_h - self.view_h).max(0.0);
            self.tabs[i].target_scroll = frac * max;
            self.tabs[i].scroll = frac * max;
        }
        if self.dragging {
            let t = &mut self.tabs[i];
            let pos = pos_from_point(&t.view, &t.doc, x, y + t.scroll);
            match self.drag_mode {
                3 => {
                    let pi = pos.para.min(t.doc.paras.len() - 1);
                    if pos < t.sel.anchor {
                        t.sel.caret = Pos::new(pi, 0);
                    } else {
                        t.sel.caret = Pos::new(pi, t.doc.paras[pi].text.len());
                    }
                }
                2 => {
                    let (a, b) = t.doc.word_range_at(pos);
                    t.sel.caret = if pos < t.sel.anchor { a } else { b };
                }
                _ => {
                    t.sel.caret = t.doc.clamp_pos(pos);
                }
            }
            t.flash = self.now;
        }
    }

    fn editor_click(&mut self, x: f32, y: f32, shift: bool, now: f64) {
        let i = self.active;
        let pos = {
            let t = &self.tabs[i];
            pos_from_point(&t.view, &t.doc, x, y + t.scroll)
        };
        let last = self.tabs[i].click;
        let count = if now - last.0 < 0.5 && (x - last.1).abs() < 5.0 && (y - last.2).abs() < 5.0
        {
            (last.3 % 3) + 1
        } else {
            1
        };
        let t = &mut self.tabs[i];
        t.find.focus = None;
        t.click = (now, x, y, count);
        t.flash = now;
        t.typing_since = 0.0;
        t.pending = None;
        match count {
            2 => {
                let (a, b) = t.doc.word_range_at(pos);
                t.sel = Sel { anchor: a, caret: b };
                self.drag_mode = 2;
            }
            3 => {
                let pi = pos.para.min(t.doc.paras.len() - 1);
                let len = t.doc.paras[pi].text.len();
                t.sel = Sel {
                    anchor: Pos::new(pi, 0),
                    caret: Pos::new(pi, len),
                };
                self.drag_mode = 3;
            }
            _ => {
                let pos = t.doc.clamp_pos(pos);
                if shift {
                    t.sel.caret = pos;
                } else {
                    t.sel = Sel::collapsed(pos);
                }
                self.drag_mode = 1;
            }
        }
        self.dragging = true;
    }

    pub fn wheel(&mut self, x: f32, y: f32, delta: f32) {
        if let Some(Popup::Font { scroll, .. }) = &mut self.popup {
            *scroll = (*scroll - delta * 0.55).max(0.0);
            return;
        }
        if !self.canvas_rect.contains(x, y) {
            return;
        }
        let i = self.active;
        let t = &mut self.tabs[i];
        let max = (t.view.content_h - self.view_h).max(0.0);
        t.target_scroll = (t.target_scroll - delta * 70.0).clamp(0.0, max);
    }

    // ------------------------------------------------------------------ find

    pub fn refresh_find(&mut self) {
        let i = self.active;
        let t = &mut self.tabs[i];
        t.find.matches.clear();
        // Edits call this unconditionally, but a closed find bar has no visible
        // results: scanning a large note on every keystroke would be pure waste.
        if !t.find.open {
            t.find.current = 0;
            return;
        }
        let q = t.find.query.value.clone();
        if !q.is_empty() {
            for (pi, p) in t.doc.paras.iter().enumerate() {
                let s = p.str();
                for (a, b) in find_in(&s, &q) {
                    t.find.matches.push((Pos::new(pi, a), Pos::new(pi, b)));
                }
            }
        }
        if t.find.current >= t.find.matches.len() {
            t.find.current = 0;
        }
    }

    /// Move the selection to the current match so the result the user is
    /// looking at is both highlighted distinctly and scrolled into view.
    pub fn reveal_find_match(&mut self) {
        let i = self.active;
        let t = &mut self.tabs[i];
        let Some((a, b)) = t.find.matches.get(t.find.current).copied() else {
            return;
        };
        if t.sel.anchor == a && t.sel.caret == b {
            return;
        }
        t.sel = Sel { anchor: a, caret: b };
        t.follow_caret = true;
        t.flash = self.now;
    }

    pub fn find_jump(&mut self, dir: i32) {
        let i = self.active;
        let t = &mut self.tabs[i];
        if t.find.matches.is_empty() {
            return;
        }
        let n = t.find.matches.len();
        t.find.current = if dir >= 0 {
            (t.find.current + 1) % n
        } else {
            (t.find.current + n - 1) % n
        };
        let (a, b) = t.find.matches[t.find.current];
        t.sel = Sel { anchor: a, caret: b };
        t.follow_caret = true;
        t.flash = self.now;
    }

    pub fn replace_one(&mut self) {
        let i = self.active;
        let pair = self.tabs[i].find.matches.get(self.tabs[i].find.current).copied();
        let Some((a, b)) = pair else {
            return;
        };
        let rep = self.tabs[i].find.replace.value.clone();
        self.begin_edit(EditKind::Other, self.now);
        {
            let t = &mut self.tabs[i];
            let fmt = t.doc.typing_fmt(a);
            t.doc.delete_range(a, b);
            let pos = t.doc.insert_typed(a, &rep, &fmt);
            t.sel = Sel::collapsed(pos);
        }
        self.mark_edit(self.now);
        self.refresh_find();
    }

    pub fn replace_all(&mut self) {
        let i = self.active;
        let matches = self.tabs[i].find.matches.clone();
        if matches.is_empty() {
            return;
        }
        let rep = self.tabs[i].find.replace.value.clone();
        self.begin_edit(EditKind::Other, self.now);
        {
            let t = &mut self.tabs[i];
            for (a, b) in matches.iter().rev() {
                let fmt = t.doc.typing_fmt(*a);
                t.doc.delete_range(*a, *b);
                t.doc.insert_typed(*a, &rep, &fmt);
            }
            t.sel = Sel::collapsed(Pos::new(0, 0));
        }
        self.mark_edit(self.now);
        self.refresh_find();
        self.toast(format!("Replaced {} matches", matches.len()), self.now);
    }

    // -------------------------------------------------------------- clipboard

    pub fn copy_plain(&mut self) {
        let i = self.active;
        let t = &self.tabs[i];
        let collapsed = t.sel.is_collapsed();
        // A bare Ctrl+C is a line copy, not "dump the whole note": the old
        // fallback silently put megabytes on the clipboard.
        let s = if collapsed {
            let pi = t.sel.caret.para.min(t.doc.paras.len().saturating_sub(1));
            t.doc.paras.get(pi).map(|p| p.str()).unwrap_or_default()
        } else {
            t.doc.selection_text(t.sel)
        };
        if s.is_empty() {
            self.toast("Nothing to copy", self.now);
            return;
        }
        win::clipboard_set(self.hwnd, &s);
        if collapsed {
            self.toast("Copied line", self.now);
        } else {
            self.toast(format!("Copied {} characters", s.chars().count()), self.now);
        }
    }

    pub fn cut(&mut self) {
        let i = self.active;
        if self.tabs[i].sel.is_collapsed() {
            self.toast("Nothing selected", self.now);
            return;
        }
        self.copy_plain();
        self.begin_edit(EditKind::Other, self.now);
        let t = &mut self.tabs[i];
        let p = t.doc.delete_selection(t.sel);
        t.sel = Sel::collapsed(p);
        self.mark_edit(self.now);
        self.refresh_find();
    }

    pub fn paste(&mut self, plain: bool) {
        let _ = plain;
        if let Some(s) = win::clipboard_get(self.hwnd) {
            if !s.is_empty() {
                self.insert_text(&s);
            }
        }
    }

    pub fn select_all(&mut self) {
        let i = self.active;
        let t = &mut self.tabs[i];
        let end = t.doc.end_pos();
        t.sel = Sel {
            anchor: Pos::new(0, 0),
            caret: end,
        };
    }

    // -------------------------------------------------------------------- uia

    /// Caret position in DIPs, relative to the client area. Used to place the
    /// IME composition window and the accessibility caret.
    pub fn caret_point(&self) -> (f32, f32) {
        let t = self.tab();
        let r = caret_rect(&t.view, t.sel.caret, t.scroll);
        (r.x, r.bottom())
    }

    fn pos_at_utf16(&self, u: usize) -> Pos {
        let doc = &self.tab().doc;
        let mut left = u;
        for (pi, p) in doc.paras.iter().enumerate() {
            let text = p.text.to_string();
            let mut units = 0usize;
            let mut bytes = 0usize;
            for ch in text.chars() {
                if units >= left {
                    return Pos::new(pi, bytes);
                }
                units += ch.len_utf16();
                bytes += ch.len_utf8();
            }
            if left <= units {
                return Pos::new(pi, bytes);
            }
            left -= units + 1; // the paragraph break
        }
        doc.end_pos()
    }

    /// A range selected by a screen reader through `ITextRangeProvider::Select`.
    pub fn apply_uia_selection(&mut self) {
        let Some((a, b)) = self.uia.take_selection() else {
            return;
        };
        let anchor = self.pos_at_utf16(a);
        let caret = self.pos_at_utf16(b);
        let now = self.now;
        let t = self.tab_mut();
        t.sel = Sel { anchor, caret };
        t.follow_caret = true;
        t.flash = now;
    }

    pub fn uia_invoke(&mut self, key: usize) {
        if let Some(a) = uia::act_from_key(key) {
            self.activate(a, 0.0, 0.0);
        }
    }

    pub fn uia_focus(&mut self, key: usize) {
        if let Some(a) = uia::act_from_key(key) {
            self.focus = Focus::Chrome;
            self.focus_act = Some(a);
            self.popup = None;
        }
    }

    /// Publish a snapshot for the UI Automation provider. Cheap when no client
    /// is listening; the note text is only walked when something changed.
    fn uia_sync(&mut self) {
        use std::hash::{Hash, Hasher};
        if !unsafe { windows::Win32::UI::Accessibility::UiaClientsAreListening().as_bool() } {
            return;
        }
        let cells = self.focusable_acts();
        let (caret, sel_start, sel_end, version, title, focused) = {
            let t = self.tab();
            (
                self.utf16_of(t.sel.caret),
                self.utf16_of(t.sel.start()),
                self.utf16_of(t.sel.end()),
                t.doc.version,
                t.title(),
                self.focus == Focus::Editor,
            )
        };
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        (version, caret, sel_start, sel_end, &title, self.active, focused, cells.len()).hash(&mut hasher);
        let rev = hasher.finish();

        let mut buttons = Vec::new();
        let mut focus_button = None;
        for a in cells {
            let Some(name) = uia::act_name(a) else { continue };
            let Some(r) = self.hit_act(a) else { continue };
            if self.focus_act == Some(a) && self.focus == Focus::Chrome {
                focus_button = Some(buttons.len());
            }
            buttons.push(uia::ButtonSnap {
                name,
                key: uia::act_key(a),
                rect: (r.x, r.y, r.w, r.h),
            });
        }
        let snap = if self.uia.rev() == rev {
            None
        } else {
            Some(uia::Snap {
                rev,
                title: format!("{title} - NoteRift"),
                text: self.tab().doc.plain_text(),
                sel: (sel_start, sel_end),
                buttons,
                focus_button,
                text_focused: focused,
            })
        };
        if let Some(s) = snap {
            self.uia.set(s);
        }
    }

    fn utf16_of(&self, pos: Pos) -> usize {
        let doc = &self.tab().doc;
        let mut n = 0usize;
        for (pi, p) in doc.paras.iter().enumerate() {
            if pi >= pos.para {
                break;
            }
            n += p.text.to_string().encode_utf16().count() + 1;
        }
        if let Some(p) = doc.paras.get(pos.para) {
            let text = p.text.to_string();
            let end = pos.off.min(text.len());
            n += text.get(..end).map(|s| s.encode_utf16().count()).unwrap_or(0);
        }
        n
    }

    // ------------------------------------------------------------------ files

    pub fn new_tab(&mut self) {
        let font = self.tab().doc.default_font.clone();
        let mut d = Doc::new(&font, 15.5);
        let now = nrcore::now_unix();
        d.created_at = now;
        d.updated_at = now;
        let t = Tab::new(d);
        self.tabs.push(t);
        self.active = self.tabs.len() - 1;
        self.popup = None;
    }

    pub fn open_note(&mut self) {
        let Some(path) = win::open_dialog(self.hwnd, "Open note") else {
            return;
        };
        self.open_path(path);
    }

    /// Open any supported file: `.noterift`/`.micanote` as the lossless JSON
    /// document, everything else (`*.md`, `*.txt`, …) as plain text. Also the
    /// entry point for files handed over by the shell (file associations).
    pub fn open_path(&mut self, path: PathBuf) {
        if let Some(i) = self.tabs.iter().position(|t| t.path == path) {
            self.active = i;
            return;
        }
        let size = std::fs::metadata(&path).map(|m| m.len()).unwrap_or(0);
        if size > nrcore::json::MAX_FILE_BYTES as u64 {
            self.toast("That file is too large to open", self.now);
            return;
        }
        let text = match std::fs::read_to_string(&path) {
            Ok(t) => t,
            Err(e) => {
                self.toast(format!("Could not open file: {e}"), self.now);
                return;
            }
        };
        let ext = file_ext(&path);
        let res = if ext == nrcore::FILE_EXT || ext == nrcore::LEGACY_FILE_EXT || ext == "json" {
            Doc::from_json(&text)
        } else {
            Ok(doc_from_text(&self.tab().doc.default_font, &text))
        };
        match res {
            Ok(doc) => {
                let mut t = Tab::new(doc);
                t.text_mode = ext != nrcore::FILE_EXT
                    && ext != nrcore::LEGACY_FILE_EXT
                    && ext != "json";
                t.path = path;
                t.dirty = false;
                self.tabs.push(t);
                self.active = self.tabs.len() - 1;
            }
            Err(e) => self.toast(format!("Could not open note: {e}"), self.now),
        }
    }

    pub fn close_tab(&mut self, i: usize) {
        if i >= self.tabs.len() {
            return;
        }
        if let Err(e) = self.flush_tab(i) {
            self.toast(format!("Could not save before closing: {e}"), self.now);
            return;
        }
        self.tabs.remove(i);
        if self.tabs.is_empty() {
            let font = "Segoe UI Variable Text".to_string();
            self.tabs.push(Tab::new(Doc::new(&font, 15.5)));
        }
        if self.active > i || self.active >= self.tabs.len() {
            self.active = self.active.saturating_sub(1);
        }
        self.active = self.active.min(self.tabs.len() - 1);
        self.popup = None;
    }

    pub fn delete_note(&mut self) {
        let i = self.active;
        if i >= self.tabs.len() {
            return;
        }
        if self.tabs[i].dirty {
            self.popup = None;
            self.toast("Save your changes before deleting this note", self.now);
            return;
        }
        let path = self.tabs[i].path.clone();
        if !path.as_os_str().is_empty() {
            // Recoverable deletion: the file goes to the Recycle Bin, and a
            // failed shell operation must not be reported as success.
            if let Err(e) = win::recycle_file(&path) {
                self.popup = None;
                self.toast(format!("Could not delete note: {e}"), self.now);
                return;
            }
        }
        self.discard_recovery(i);
        self.tabs.remove(i);
        if self.tabs.is_empty() {
            let font = "Segoe UI Variable Text".to_string();
            self.tabs.push(Tab::new(Doc::new(&font, 15.5)));
        }
        self.active = self.active.min(self.tabs.len() - 1);
        self.popup = None;
        self.toast("Note deleted", self.now);
    }

    /// Save in place. A note that has never been saved goes through Save As, so
    /// the first save always lets the user pick the folder.
    pub fn save_tab(&mut self, i: usize, quiet: bool) -> Result<(), String> {
        if i >= self.tabs.len() {
            return Ok(());
        }
        if self.tabs[i].path.as_os_str().is_empty() {
            // A quiet save (autosave, tab close) must never open a dialog: the
            // note has no location yet, so it waits for an explicit Save.
            if quiet {
                return Ok(());
            }
            return self.save_as(i);
        }
        let path = self.tabs[i].path.clone();
        // The file name decides the format: `.md` writes CommonMark, `.txt`
        // writes plain text, everything else the lossless JSON document. A note
        // opened from a text file is written back verbatim.
        let bytes = save_bytes(&path, &self.tabs[i].doc, self.tabs[i].text_mode);
        write_atomic(&path, &bytes)?;
        let t = &mut self.tabs[i];
        t.path = path.clone();
        t.dirty = false;
        if !quiet {
            let name = path
                .file_name()
                .map(|s| s.to_string_lossy().to_string())
                .unwrap_or_default();
            self.toast(format!("Saved {name}"), self.now);
        }
        self.discard_recovery(i);
        Ok(())
    }

    /// Ask for a location, then remember it: later saves overwrite the file.
    pub fn save_as(&mut self, i: usize) -> Result<(), String> {
        if i >= self.tabs.len() {
            return Ok(());
        }
        let ext = {
            let e = file_ext(&self.tabs[i].path);
            if e.is_empty() {
                nrcore::FILE_EXT.to_string()
            } else {
                e
            }
        };
        let suggested = format!(
            "{}.{}",
            sanitize_name(&self.tabs[i].doc.title),
            ext
        );
        let filters = [
            ("NoteRift note", nrcore::FILE_EXT),
            ("Markdown", "md"),
            ("Plain text", "txt"),
        ];
        let Some(path) = win::save_dialog_filters(self.hwnd, "Save note", &suggested, &filters)
        else {
            return Ok(());
        };
        let text_mode = self.tabs[i].text_mode
            && matches!(file_ext(&path).as_str(), "md" | "markdown" | "txt" | "text" | "log");
        let bytes = save_bytes(&path, &self.tabs[i].doc, text_mode);
        // Only remember the location once the write actually succeeded.
        write_atomic(&path, &bytes)?;
        let t = &mut self.tabs[i];
        t.path = path.clone();
        t.dirty = false;
        let name = path
            .file_name()
            .map(|s| s.to_string_lossy().to_string())
            .unwrap_or_default();
        self.toast(format!("Saved {name}"), self.now);
        self.discard_recovery(i);
        Ok(())
    }

    pub fn export(&mut self, kind: usize) {
        let i = self.active;
        let base = sanitize_name(&self.tabs[i].doc.title);
        let doc = self.tabs[i].doc.clone();
        let (ext, label) = match kind {
            0 => ("pdf", "PDF document"),
            1 => ("md", "Markdown"),
            2 => ("txt", "Plain text"),
            _ => ("json", "JSON note"),
        };
        let Some(path) = win::save_dialog(
            self.hwnd,
            "Save a copy",
            &format!("{base}.{ext}"),
            label,
        ) else {
            self.popup = None;
            return;
        };
        let mut note = String::new();
        let bytes: Result<Vec<u8>, String> = match kind {
            0 => nrcore::pdf::export_pdf_report(&doc)
                .map(|(b, substituted)| {
                    if !substituted.is_empty() {
                        note = format!(" \u{00B7} font substituted: {}", substituted.join(", "));
                    }
                    b
                })
                .map_err(|e| format!("PDF failed: {e}")),
            1 => Ok(nrcore::md::to_markdown(&doc).into_bytes()),
            2 => Ok(doc.plain_text().into_bytes()),
            _ => Ok(doc.to_json().into_bytes()),
        };
        let msg = match bytes.and_then(|b| write_atomic(&path, &b)) {
            Ok(_) => format!(
                "Exported {}{note}",
                path.file_name().unwrap_or_default().to_string_lossy()
            ),
            Err(e) => format!("Export failed: {e}"),
        };
        self.toast(msg, self.now);
        self.popup = None;
    }

    pub fn print_now(&mut self) {
        let (printer, copies, current_only) = match &self.popup {
            Some(Popup::Print(st)) => (st.printer().to_string(), st.copies.max(1), st.current_only),
            _ => (String::new(), 1, false),
        };
        let i = self.active;
        let base = sanitize_name(&self.tabs[i].doc.title);
        let path = self.notes_dir.join(format!("{base}.print.pdf"));
        let _ = std::fs::create_dir_all(&self.notes_dir);
        let mut msg = String::new();
        let mut font_note = String::new();
        let doc = if current_only {
            // Only the paragraph under the caret, as a one-paragraph document.
            let mut one = self.tabs[i].doc.clone();
            if !one.paras.is_empty() {
                let pi = self.tabs[i].sel.caret.para.min(one.paras.len() - 1);
                one.paras = vec![one.paras[pi].clone()];
            }
            one
        } else {
            self.tabs[i].doc.clone()
        };
        match nrcore::pdf::export_pdf_report(&doc) {
            Ok((bytes, substituted)) => {
                if !substituted.is_empty() {
                    font_note = format!(" \u{00B7} font substituted: {}", substituted.join(", "));
                }
                match write_atomic(&path, &bytes) {
                    Ok(_) => {
                        if printer.is_empty() {
                            win::shell_print(&path);
                        } else {
                            for _ in 0..copies {
                                win::print_to(&path, &printer);
                            }
                        }
                        msg = if copies > 1 && !printer.is_empty() {
                            format!("{copies} copies \u{2192} {printer}")
                        } else if printer.is_empty() {
                            "Sent to printer".to_string()
                        } else {
                            format!("Sent to {printer}")
                        };
                    }
                    Err(e) => msg = format!("Print failed: {e}"),
                }
            }
            Err(e) => msg = format!("PDF failed: {e}"),
        }
        if !font_note.is_empty() && !msg.starts_with("Print failed") && !msg.starts_with("PDF failed") {
            msg.push_str(&font_note);
        }
        self.popup = None;
        self.toast(msg, self.now);
    }

    // ------------------------------------------------------------------- undo

    pub fn undo(&mut self) {
        let i = self.active;
        let t = &mut self.tabs[i];
        if let Some((doc, sel, _)) = t.undo.pop() {
            push_snapshot(&mut t.redo, t.doc.clone(), t.sel);
            t.doc = doc;
            t.sel = sel;
            t.dirty = true;
            t.follow_caret = true;
            t.typing_since = 0.0;
            t.pending = None;
            t.flash = self.now;
        }
        // Find matches are byte offsets into the old document; without this the
        // next Replace All would rewrite text at positions that no longer exist.
        self.refresh_find();
    }

    pub fn redo(&mut self) {
        let i = self.active;
        let t = &mut self.tabs[i];
        if let Some((doc, sel, _)) = t.redo.pop() {
            push_snapshot(&mut t.undo, t.doc.clone(), t.sel);
            t.doc = doc;
            t.sel = sel;
            t.dirty = true;
            t.follow_caret = true;
            t.typing_since = 0.0;
            t.pending = None;
            t.flash = self.now;
        }
        self.refresh_find();
    }

    // ---------------------------------------------------------------- editing

    pub fn insert_text(&mut self, s: &str) {
        if s.is_empty() {
            return;
        }
        self.begin_edit(EditKind::Type, self.now);
        let i = self.active;
        let t = &mut self.tabs[i];
        let mut at = t.sel.caret;
        if !t.sel.is_collapsed() {
            at = t.doc.delete_range(t.sel.start(), t.sel.end());
        }
        let fmt = t
            .pending
            .clone()
            .unwrap_or_else(|| t.doc.typing_fmt(at));
        eprintln!("INSERT {s:?} fmt_size={:?} pending={:?}", fmt.size, t.pending.as_ref().map(|f| f.size));
        let pos = t.doc.insert_typed(at, s, &fmt);
        t.sel = Sel::collapsed(pos);
        self.mark_edit(self.now);
        self.refresh_find();
    }

    pub fn backspace(&mut self) {
        let i = self.active;
        let t = &mut self.tabs[i];
        if !t.sel.is_collapsed() {
            self.begin_edit(EditKind::Type, self.now);
            let t = &mut self.tabs[i];
            let p = t.doc.delete_selection(t.sel);
            t.sel = Sel::collapsed(p);
        } else {
            if t.sel.caret == Pos::new(0, 0) {
                return;
            }
            self.begin_edit(EditKind::Type, self.now);
            let t = &mut self.tabs[i];
            let prev = t.doc.prev_char(t.sel.caret);
            t.doc.delete_range(prev, t.sel.caret);
            t.sel = Sel::collapsed(prev);
        }
        self.mark_edit(self.now);
        self.refresh_find();
    }

    pub fn delete_forward(&mut self) {
        let i = self.active;
        let t = &mut self.tabs[i];
        if !t.sel.is_collapsed() {
            self.begin_edit(EditKind::Type, self.now);
            let t = &mut self.tabs[i];
            let p = t.doc.delete_selection(t.sel);
            t.sel = Sel::collapsed(p);
        } else {
            let next = t.doc.next_char(t.sel.caret);
            if next == t.sel.caret {
                return;
            }
            self.begin_edit(EditKind::Type, self.now);
            let t = &mut self.tabs[i];
            t.doc.delete_range(t.sel.caret, next);
        }
        self.mark_edit(self.now);
        self.refresh_find();
    }

    pub fn set_caret(&mut self, p: Pos, extend: bool) {
        let i = self.active;
        let t = &mut self.tabs[i];
        let p = t.doc.clamp_pos(p);
        if extend {
            t.sel.caret = p;
        } else {
            t.sel = Sel::collapsed(p);
            t.pending = None;
        }
        t.typing_since = 0.0;
        t.flash = self.now;
        t.follow_caret = true;
    }
}

// -------------------------------------------------------------------- actions

impl App {
    pub fn eff_fmt(&self) -> Fmt {
        let t = self.tab();
        // `pending` describes what the next typed character will look like, so
        // it only applies to a collapsed caret. With a selection, the toolbar
        // must report the formatting that is actually in the document.
        if t.sel.is_collapsed() {
            if let Some(p) = &t.pending {
                return p.clone();
            }
            t.doc.fmt_at(t.sel.caret)
        } else {
            t.doc.fmt_at(t.sel.start())
        }
    }

    /// Point size shown in the toolbar and used as the base for +/- steps.
    ///
    /// For a selection this is the size of its *first* character. Reading the
    /// caret instead is wrong: the caret sits at the selection end, which
    /// belongs to the following run, so a second click would step from the
    /// neighbouring text and appear to do nothing.
    pub fn size_here(&self) -> f32 {
        let t = self.tab();
        edit_size(&t.doc, t.sel, t.pending.as_ref())
    }

    /// On / Off / Mixed for a formatting flag over the current selection, so
    /// the toolbar can show an indeterminate state instead of the caret's.
    pub fn flag_state(&self, get: fn(&Fmt) -> bool) -> FlagState {
        let t = self.tab();
        if t.sel.is_collapsed() {
            return if get(&self.eff_fmt()) {
                FlagState::On
            } else {
                FlagState::Off
            };
        }
        let (a, b) = (t.sel.start(), t.sel.end());
        if t.doc.range_all(a, b, get) {
            FlagState::On
        } else if t.doc.range_has(a, b, get) {
            FlagState::Mixed
        } else {
            FlagState::Off
        }
    }

    pub fn toggle_flag(&mut self, get: fn(&Fmt) -> bool, set: fn(&mut Fmt, bool)) {
        let t = self.tab();
        let on = if t.sel.is_collapsed() {
            get(&t
                .pending
                .clone()
                .unwrap_or_else(|| t.doc.fmt_at(t.sel.caret)))
        } else {
            t.doc.range_all(t.sel.start(), t.sel.end(), get)
        };
        if self.tabs[self.active].sel.is_collapsed() {
            let i = self.active;
            let t = &mut self.tabs[i];
            let mut f = t
                .pending
                .clone()
                .unwrap_or_else(|| t.doc.fmt_at(t.sel.caret));
            set(&mut f, !on);
            t.pending = Some(f);
            t.flash = self.now;
        } else {
            self.begin_edit(EditKind::Format, self.now);
            let i = self.active;
            let t = &mut self.tabs[i];
            let (a, b) = (t.sel.start(), t.sel.end());
            t.doc.apply_fmt(a, b, &mut |f| set(f, !on));
            self.mark_edit(self.now);
        }
    }

    fn set_font(&mut self, fam: &str) {
        let i = self.active;
        if self.tabs[i].sel.is_collapsed() {
            let t = &mut self.tabs[i];
            let mut f = t
                .pending
                .clone()
                .unwrap_or_else(|| t.doc.fmt_at(t.sel.caret));
            f.font = Some(fam.to_string());
            t.pending = Some(f);
            t.flash = self.now;
        } else {
            self.begin_edit(EditKind::Format, self.now);
            let t = &mut self.tabs[i];
            let (a, b) = (t.sel.start(), t.sel.end());
            t.doc.set_all_font(a, b, Some(fam.to_string()), None);
            self.mark_edit(self.now);
        }
        self.popup = None;
    }

    /// Step the point size by one, clamped to the range the UI advertises.
    fn nudge_size(&mut self, delta: f32) {
        let size = (self.size_here() + delta).clamp(7.0, 108.0);
        self.apply_size(size);
    }

    /// Put the size box in typing mode, seeded with the size at the caret. The
    /// seed is replaced by the first typed digit, as if it were selected.
    fn begin_size_edit(&mut self) {
        if self.size_edit.is_some() {
            return;
        }
        let size = self.size_here();
        let mut tf = TextField::new("7\u{2013}108");
        tf.set(&fmt_pt(size));
        tf.replace_on_type = true;
        self.size_edit = Some(tf);
        self.popup = None;
        self.focus = Focus::Chrome;
        self.focus_act = Some(Act::FontSizeField);
    }

    /// Close the size box, applying whatever was typed. Bad input restores the
    /// value that was there before instead of leaving a stray number behind.
    fn commit_size_edit(&mut self) {
        let Some(tf) = self.size_edit.take() else {
            return;
        };
        // The caret belongs back in the note once the size is in.
        self.focus = Focus::Editor;
        self.focus_act = None;
        let cleaned = tf
            .value
            .trim()
            .trim_end_matches(['p', 't', 'P', 'T'])
            .trim();
        match cleaned.parse::<f32>() {
            Ok(size) if (7.0..=108.0).contains(&size) => self.apply_size(size),
            _ => self.toast("Enter a size between 7 and 108 pt", self.now),
        }
    }

    /// Keys that belong to the open size box while it has the keyboard.
    fn size_key(&mut self, vk: u32, shift: bool) {
        match vk {
            VK_ESCAPE => {
                self.size_edit = None;
                self.focus = Focus::Editor;
                self.focus_act = None;
            }
            VK_RETURN => self.commit_size_edit(),
            VK_TAB => {
                self.commit_size_edit();
                self.chrome_key(vk, shift);
            }
            VK_BACK => {
                if let Some(tf) = &mut self.size_edit {
                    tf.replace_on_type = false;
                    tf.backspace();
                }
            }
            VK_DELETE => {
                if let Some(tf) = &mut self.size_edit {
                    tf.replace_on_type = false;
                    tf.delete();
                }
            }
            VK_LEFT => {
                if let Some(tf) = &mut self.size_edit {
                    tf.replace_on_type = false;
                    tf.left();
                }
            }
            VK_RIGHT => {
                if let Some(tf) = &mut self.size_edit {
                    tf.replace_on_type = false;
                    tf.right();
                }
            }
            // Up and down step a point at a time, as the arrow buttons do, and
            // leave the box open for more typing.
            VK_UP | VK_DOWN => {
                let delta = if vk == VK_UP { 1.0 } else { -1.0 };
                let size = (self.size_here() + delta).clamp(7.0, 108.0);
                self.apply_size(size);
                let mut tf = TextField::new("7\u{2013}108");
                tf.set(&fmt_pt(size));
                self.size_edit = Some(tf);
            }
            _ => {}
        }
    }

    /// Digits typed into the size box. `pt` is accepted, so typing "18pt" or
    /// "18p" works the same as "18".
    fn size_char(&mut self, c: char) {
        if !(c.is_ascii_digit() || c == '.') {
            return;
        }
        if let Some(tf) = &mut self.size_edit {
            if tf.value.len() >= 6 {
                return;
            }
            if c == '.' && tf.value.contains('.') {
                return;
            }
            tf.insert(c);
        }
    }

    /// Apply an exact point size to the selection, or set it for the next
    /// typed character when the caret is collapsed.
    fn apply_size(&mut self, size: f32) {
        let size = size.clamp(7.0, 108.0);
        let i = self.active;
        if self.tabs[i].sel.is_collapsed() {
            let t = &mut self.tabs[i];
            let mut f = t
                .pending
                .clone()
                .unwrap_or_else(|| t.doc.fmt_at(t.sel.caret));
            f.size = Some(size);
            t.pending = Some(f);
            t.flash = self.now;
        } else {
            self.begin_edit(EditKind::Format, self.now);
            let t = &mut self.tabs[i];
            let (a, b) = (t.sel.start(), t.sel.end());
            t.doc.set_all_font(a, b, None, Some(size));
            t.pending = None;
            self.mark_edit(self.now);
        }
    }

    fn apply_color(&mut self, c: Rgba, highlight: bool) {
        let i = self.active;
        if self.tabs[i].sel.is_collapsed() {
            let t = &mut self.tabs[i];
            let mut f = t
                .pending
                .clone()
                .unwrap_or_else(|| t.doc.fmt_at(t.sel.caret));
            if highlight {
                f.highlight = Some(c);
            } else {
                f.color = Some(c);
            }
            t.pending = Some(f);
            t.flash = self.now;
        } else {
            self.begin_edit(EditKind::Format, self.now);
            let t = &mut self.tabs[i];
            let (a, b) = (t.sel.start(), t.sel.end());
            t.doc.apply_fmt(a, b, &mut |f| {
                if highlight {
                    f.highlight = Some(c);
                } else {
                    f.color = Some(c);
                }
            });
            self.mark_edit(self.now);
        }
        self.popup = None;
    }

    fn toggle_list(&mut self, kind: ListKind) {
        let i = self.active;
        let t = &self.tabs[i];
        let (a, b) = (t.sel.start(), t.sel.end());
        let cur = t.doc.block_at(a).list;
        let new = if cur == kind { ListKind::None } else { kind };
        self.begin_edit(EditKind::Format, self.now);
        let t = &mut self.tabs[i];
        t.doc.apply_block(a, b, &mut |blk| {
            blk.list = new;
            if new == ListKind::Task && cur == ListKind::None {
                blk.checked = false;
            }
            if new == ListKind::None {
                blk.checked = false;
            }
        });
        self.mark_edit(self.now);
        self.popup = None;
    }

    fn indent(&mut self, delta: i32) {
        let i = self.active;
        let (a, b) = {
            let t = &self.tabs[i];
            (t.sel.start(), t.sel.end())
        };
        self.begin_edit(EditKind::Format, self.now);
        let t = &mut self.tabs[i];
        t.doc.apply_block(a, b, &mut |blk| {
            blk.indent = (blk.indent as i32 + delta).clamp(0, 9) as u8;
        });
        self.mark_edit(self.now);
    }

    fn set_line_height(&mut self, lh: LineHeight) {
        let i = self.active;
        let (a, b) = {
            let t = &self.tabs[i];
            (t.sel.start(), t.sel.end())
        };
        self.begin_edit(EditKind::Format, self.now);
        let t = &mut self.tabs[i];
        t.doc.apply_block(a, b, &mut |blk| blk.line_height = lh);
        self.mark_edit(self.now);
        self.popup = None;
    }

    fn insert_task(&mut self) {
        let i = self.active;
        let pi = self.tabs[i].sel.caret.para;
        self.begin_edit(EditKind::Other, self.now);
        let t = &mut self.tabs[i];
        let pos = t.doc.insert_task_para_after(pi);
        t.sel = Sel::collapsed(pos);
        t.checks.insert(pos.para, (self.now, false));
        self.mark_edit(self.now);
        self.popup = None;
    }

    fn toggle_theme(&mut self) {
        // Whatever is on screen right now becomes the start of the fade, so a
        // second click mid-fade reverses smoothly instead of snapping.
        self.theme_from = self.theme.clone();
        self.theme_to = self.theme_to.toggle();
        self.theme_anim = 0.0;
        win::set_dark(self.hwnd, self.theme_to.dark);
        let _ = std::fs::write(
            self.notes_dir.join(".theme"),
            if self.theme_to.dark { "dark" } else { "light" },
        );
        self.toast(
            if self.theme_to.dark {
                "Dark theme"
            } else {
                "Light theme"
            },
            self.now,
        );
    }

    /// Whether a right-click menu row applies to the current selection and
    /// document. Disabled rows are drawn faint and swallow clicks.
    pub fn ctx_enabled(&self, i: usize) -> bool {
        let t = self.tab();
        let sel = t.sel;
        let empty_line = t
            .doc
            .paras
            .get(sel.caret.para)
            .map(|p| p.text.to_string().is_empty())
            .unwrap_or(true);
        match i {
            0 => !sel.is_collapsed(),
            1 => !sel.is_collapsed() || !empty_line,
            2 | 3 => win::clipboard_has_text(),
            4 => !t.undo.is_empty(),
            5 => !t.redo.is_empty(),
            _ => true,
        }
    }

    /// Nested “Bullets & Numbering” rows. Rows that would do nothing are
    /// disabled instead of silently closing the menu.
    pub fn ctx_sub_enabled(&self, i: usize) -> bool {
        let t = self.tab();
        let b = t.doc.block_at(t.sel.caret);
        match i {
            0 => b.list != ListKind::Bullet,
            1 => b.list != ListKind::Number,
            2 => b.list != ListKind::None,
            4 => b.indent > 0,
            _ => true,
        }
    }

    pub fn activate(&mut self, act: Act, x: f32, y: f32) {
        match act {
            Act::None => {}
            Act::Min => win::minimize(self.hwnd),
            Act::Max => win::toggle_max(self.hwnd),
            Act::CloseWindow => win::close_window(self.hwnd),
            Act::Tab(i) => {
                if i < self.tabs.len() {
                    self.active = i;
                    self.popup = None;
                }
            }
            Act::TabClose(i) => self.close_tab(i),
            Act::TabNew => self.new_tab(),
            Act::Bold => self.toggle_flag(|f| f.bold, |f, v| f.bold = v),
            Act::Italic => self.toggle_flag(|f| f.italic, |f, v| f.italic = v),
            Act::Underline => self.toggle_flag(|f| f.underline, |f, v| f.underline = v),
            Act::Strike => self.toggle_flag(|f| f.strike, |f, v| f.strike = v),
            Act::FontPicker => {
                self.popup = Some(Popup::Font {
                    search: TextField::new("Search fonts"),
                    scroll: 0.0,
                });
            }
            Act::LineHeight => self.popup = Some(Popup::LineHeight),
            Act::TextColor => {
                let c = self.eff_fmt().color.unwrap_or(self.theme.text);
                let mut tf = TextField::new("#RRGGBB");
                tf.set(&c.hex());
                self.popup = Some(Popup::TextColor(tf));
            }
            Act::HighlightColor => {
                let c = self
                    .eff_fmt()
                    .highlight
                    .unwrap_or(Rgba::rgba(0xE8, 0xB8, 0x4B, 0x60));
                let mut tf = TextField::new("#RRGGBBAA");
                tf.set(&c.hex());
                self.popup = Some(Popup::Highlight(tf));
            }
            Act::Bullet => self.toggle_list(ListKind::Bullet),
            Act::Number => self.toggle_list(ListKind::Number),
            Act::Task => self.toggle_list(ListKind::Task),
            Act::IndentInc => self.indent(1),
            Act::IndentDec => self.indent(-1),
            Act::ThemeToggle => self.toggle_theme(),
            Act::Search => {
                let i = self.active;
                let open = self.tabs[i].find.open;
                self.tabs[i].find.open = !open;
                self.tabs[i].find.focus = if open { None } else { Some(false) };
                if !open {
                    self.focus = Focus::Editor;
                    self.refresh_find();
                }
            }
            Act::Print => self.popup = Some(Popup::Print(popups::PrintState::new())),
            Act::Save => {
                let i = self.active;
                let _ = self.save_tab(i, false);
            }
            Act::SaveAsDialog => {
                let i = self.active;
                let _ = self.save_as(i);
            }
            Act::FontSizeDec => self.nudge_size(-1.0),
            Act::FontSizeInc => self.nudge_size(1.0),
            Act::FontSizeField => self.begin_size_edit(),
            Act::Export => self.popup = Some(Popup::Export),
            Act::Copy => self.copy_plain(),
            Act::Delete => {
                if self.tab().dirty {
                    self.toast("Save your changes before deleting this note", self.now);
                } else {
                    self.popup = Some(Popup::ConfirmDelete);
                }
            }
            Act::MenuItem(i) => {
                if !self.ctx_enabled(i) {
                    return;
                }
                if let Some(a) = popups::ctx_item_action(i) {
                    if a != Act::SubMenuOpen {
                        self.popup = None;
                    }
                    self.activate(a, x, y);
                }
            }
            Act::FontItem(i) => {
                if let Some(f) = self.filtered_fonts().get(i).cloned() {
                    self.set_font(&f);
                }
            }
            Act::LineHeightItem(i) => {
                if let Some(lh) = LineHeight::ALL.get(i) {
                    self.set_line_height(*lh);
                }
            }
            Act::SwatchText(i) => {
                if let Some(c) = nrcore::theme::TEXT_SWATCHES.get(i) {
                    self.apply_color(*c, false);
                }
            }
            Act::SwatchHighlight(i) => {
                if let Some(c) = nrcore::theme::HIGHLIGHT_SWATCHES.get(i) {
                    self.apply_color(*c, true);
                }
            }
            Act::HexApplyText => {
                let v = match &self.popup {
                    Some(Popup::TextColor(tf)) => tf.value.clone(),
                    _ => String::new(),
                };
                if let Some(c) = Rgba::parse_hex(&v) {
                    self.apply_color(c, false);
                }
            }
            Act::HexApplyHighlight => {
                let v = match &self.popup {
                    Some(Popup::Highlight(tf)) => tf.value.clone(),
                    _ => String::new(),
                };
                if let Some(c) = Rgba::parse_hex(&v) {
                    self.apply_color(c, true);
                }
            }
            Act::ExportItem(i) => self.export(i),
            Act::ConfirmDeleteYes => self.delete_note(),
            Act::ConfirmDeleteNo => self.popup = None,
            Act::PrintConfirm => self.print_now(),
            Act::PrintClose => self.popup = None,
            Act::PrintPicker => {
                if let Some(Popup::Print(st)) = &mut self.popup {
                    st.picker = !st.picker;
                }
            }
            Act::PrintItem(i) => {
                if let Some(Popup::Print(st)) = &mut self.popup {
                    if i < st.printers.len() {
                        st.selected = i;
                    }
                    st.picker = false;
                }
            }
            Act::PrintCopiesDec => {
                if let Some(Popup::Print(st)) = &mut self.popup {
                    st.copies = st.copies.saturating_sub(1).max(1);
                }
            }
            Act::PrintCopiesInc => {
                if let Some(Popup::Print(st)) = &mut self.popup {
                    st.copies = (st.copies + 1).min(99);
                }
            }
            Act::PrintRangeAll => {
                if let Some(Popup::Print(st)) = &mut self.popup {
                    st.current_only = false;
                }
            }
            Act::PrintRangeCurrent => {
                if let Some(Popup::Print(st)) = &mut self.popup {
                    st.current_only = true;
                }
            }
            Act::Cut => self.cut(),
            Act::Paste => self.paste(false),
            Act::PastePlain => self.paste(true),
            Act::SelectAll => self.select_all(),
            Act::Undo => self.undo(),
            Act::Redo => self.redo(),
            Act::InsertTask => self.insert_task(),
            Act::SubMenuOpen => {
                if let Some(Popup::Context { sub, .. }) = &mut self.popup {
                    *sub = true;
                }
            }
            Act::SubBullet => self.toggle_list(ListKind::Bullet),
            Act::SubNumber => self.toggle_list(ListKind::Number),
            Act::SubNone => self.toggle_list(ListKind::None),
            Act::SubIndentInc => self.indent(1),
            Act::SubIndentDec => self.indent(-1),
            Act::FindNext => {
                self.find_jump(1);
                let i = self.active;
                self.tabs[i].find.focus = None;
            }
            Act::FindPrev => {
                self.find_jump(-1);
                let i = self.active;
                self.tabs[i].find.focus = None;
            }
            Act::FindReplaceOne => self.replace_one(),
            Act::FindReplaceAll => self.replace_all(),
            Act::FindClose => {
                let i = self.active;
                self.tabs[i].find.open = false;
                self.tabs[i].find.focus = None;
            }
            Act::TaskToggle(pi) => {
                let i = self.active;
                if pi < self.tabs[i].doc.paras.len() {
                    self.begin_edit(EditKind::Other, self.now);
                    let t = &mut self.tabs[i];
                    t.doc.toggle_task(pi);
                    let now_checked = t.doc.paras[pi].block.checked;
                    t.checks.insert(pi, (self.now, now_checked));
                    self.mark_edit(self.now);
                }
            }
            Act::FocusFindQuery => {
                let i = self.active;
                self.tabs[i].find.open = true;
                self.tabs[i].find.focus = Some(false);
                self.focus = Focus::Editor;
                self.refresh_find();
            }
            Act::FocusFindReplace => {
                let i = self.active;
                self.tabs[i].find.open = true;
                self.tabs[i].find.focus = Some(true);
                self.focus = Focus::Editor;
                self.refresh_find();
            }
            Act::FocusHex | Act::FocusFontSearch => {}
            Act::Dismiss => self.popup = None,
        }
    }
}

// ------------------------------------------------------------------- keyboard

impl App {
    fn popup_key(&mut self, vk: u32) -> bool {
        if matches!(&self.popup, Some(Popup::Context { .. })) {
            match vk {
                VK_ESCAPE => self.popup = None,
                VK_DOWN | VK_UP => {
                    if let Some(Popup::Context { sel, .. }) = &mut self.popup {
                        let n = popups::CTX_ITEMS.len();
                        *sel = if vk == VK_DOWN {
                            (*sel + 1) % n
                        } else {
                            (*sel + n - 1) % n
                        };
                    }
                }
                VK_RIGHT => {
                    if let Some(Popup::Context { sel, sub, .. }) = &mut self.popup {
                        if *sel == popups::CTX_SUB_INDEX {
                            *sub = true;
                        }
                    }
                }
                VK_LEFT => {
                    if let Some(Popup::Context { sub, .. }) = &mut self.popup {
                        *sub = false;
                    }
                }
                VK_RETURN => {
                    let action = match &self.popup {
                        Some(Popup::Context { sel, sub, .. }) => {
                            if *sub {
                                match *sel {
                                    popups::CTX_SUB_INDEX => popups::sub_item_action(0),
                                    _ => popups::ctx_item_action(*sel),
                                }
                            } else {
                                popups::ctx_item_action(*sel)
                            }
                        }
                        _ => None,
                    };
                    if let Some(a) = action {
                        self.popup = None;
                        self.activate(a, 0.0, 0.0);
                    }
                }
                _ => {}
            }
            return true;
        }
        if matches!(&self.popup, Some(Popup::ConfirmDelete)) {
            match vk {
                VK_ESCAPE => self.popup = None,
                VK_RETURN => self.delete_note(),
                _ => {}
            }
            return true;
        }
        if matches!(&self.popup, Some(Popup::Print(_))) {
            match vk {
                VK_ESCAPE => self.popup = None,
                VK_RETURN => self.print_now(),
                _ => {}
            }
            return true;
        }
        if matches!(&self.popup, Some(Popup::LineHeight) | Some(Popup::Export)) {
            if vk == VK_ESCAPE {
                self.popup = None;
            }
            return true;
        }
        if matches!(
            &self.popup,
            Some(Popup::TextColor(_)) | Some(Popup::Highlight(_))
        ) {
            match vk {
                VK_ESCAPE => self.popup = None,
                VK_RETURN => {
                    let hi = matches!(&self.popup, Some(Popup::Highlight(_)));
                    let v = match &self.popup {
                        Some(Popup::TextColor(tf)) | Some(Popup::Highlight(tf)) => tf.value.clone(),
                        _ => String::new(),
                    };
                    if let Some(c) = Rgba::parse_hex(&v) {
                        self.apply_color(c, hi);
                    }
                }
                VK_BACK => {
                    if let Some(Popup::TextColor(tf)) | Some(Popup::Highlight(tf)) = &mut self.popup {
                        tf.backspace();
                    }
                }
                VK_LEFT => {
                    if let Some(Popup::TextColor(tf)) | Some(Popup::Highlight(tf)) = &mut self.popup {
                        tf.left();
                    }
                }
                VK_RIGHT => {
                    if let Some(Popup::TextColor(tf)) | Some(Popup::Highlight(tf)) = &mut self.popup {
                        tf.right();
                    }
                }
                _ => {}
            }
            return true;
        }
        if matches!(&self.popup, Some(Popup::Font { .. })) {
            match vk {
                VK_ESCAPE => self.popup = None,
                VK_RETURN => {
                    if let Some(f) = self.filtered_fonts().first().cloned() {
                        self.set_font(&f);
                    }
                }
                VK_DOWN => {
                    if let Some(Popup::Font { scroll, .. }) = &mut self.popup {
                        *scroll += 34.0;
                    }
                }
                VK_UP => {
                    if let Some(Popup::Font { scroll, .. }) = &mut self.popup {
                        *scroll = (*scroll - 34.0).max(0.0);
                    }
                }
                VK_BACK => {
                    if let Some(Popup::Font { search, .. }) = &mut self.popup {
                        search.backspace();
                    }
                }
                VK_LEFT => {
                    if let Some(Popup::Font { search, .. }) = &mut self.popup {
                        search.left();
                    }
                }
                VK_RIGHT => {
                    if let Some(Popup::Font { search, .. }) = &mut self.popup {
                        search.right();
                    }
                }
                _ => {}
            }
            return true;
        }
        false
    }

    fn field_key(&mut self, vk: u32) {
        let i = self.active;
        let is_rep = self.tabs[i].find.focus == Some(true);
        let mut jump = false;
        let mut refresh = false;
        {
            let t = &mut self.tabs[i];
            let f = if is_rep {
                &mut t.find.replace
            } else {
                &mut t.find.query
            };
            match vk {
                VK_ESCAPE => {
                    t.find.open = false;
                    t.find.focus = None;
                }
                VK_RETURN => {
                    t.find.focus = None;
                    jump = true;
                }
                VK_TAB => {
                    t.find.focus = Some(!is_rep);
                }
                VK_BACK => {
                    f.backspace();
                    refresh = true;
                }
                VK_DELETE => {
                    f.delete();
                    refresh = true;
                }
                VK_LEFT => f.left(),
                VK_RIGHT => f.right(),
                VK_HOME => f.home(),
                VK_END => f.end(),
                _ => {}
            }
        }
        if refresh && !is_rep {
            self.refresh_find();
            self.reveal_find_match();
        }
        if jump {
            self.find_jump(1);
        }
    }

    /// Actions that can take keyboard focus, in paint order. Used by the
    /// chrome focus model (F6) so every button is reachable without a mouse.
    /// Actions reachable with F6, in reading order: tabs, then the toolbar,
    /// then the status bar. Window caption buttons are excluded — F6 is for
    /// content, and landing on Minimize first was a bug.
    pub fn focusable_acts(&self) -> Vec<Act> {
        let mut cells: Vec<(f32, f32, Act)> = Vec::new();
        for h in &self.hits {
            if matches!(
                h.act,
                Act::None
                    | Act::Dismiss
                    | Act::Min
                    | Act::Max
                    | Act::CloseWindow
                    | Act::FocusFindQuery
                    | Act::FocusFindReplace
                    | Act::FocusHex
                    | Act::FocusFontSearch
            ) {
                continue;
            }
            if h.rect.w >= self.win_w - 1.0 && h.rect.h >= self.win_h - 1.0 {
                continue;
            }
            if cells.iter().any(|c| c.2 == h.act) {
                continue;
            }
            cells.push((h.rect.y, h.rect.x, h.act));
        }
        cells.sort_by(|a, b| {
            a.0.partial_cmp(&b.0)
                .unwrap_or(std::cmp::Ordering::Equal)
                .then(a.1.partial_cmp(&b.1).unwrap_or(std::cmp::Ordering::Equal))
        });
        cells.into_iter().map(|c| c.2).collect()
    }

    fn open_context_at_caret(&mut self) {
        let i = self.active;
        let r = caret_rect(&self.tabs[i].view, self.tabs[i].sel.caret, self.tabs[i].scroll);
        self.popup = Some(Popup::Context {
            at: (r.x + 4.0, r.bottom()),
            sub: false,
            sel: 0,
        });
    }

    /// Keyboard navigation of the toolbar/tabs/caption while `Focus::Chrome`
    /// owns the keyboard. Returns whether the key was consumed.
    fn chrome_key(&mut self, vk: u32, shift: bool) -> bool {
        const VK_F6: u32 = 0x75;
        let acts = self.focusable_acts();
        if acts.is_empty() {
            self.focus = Focus::Editor;
            return true;
        }
        let cur = self
            .focus_act
            .and_then(|a| acts.iter().position(|x| *x == a));
        match vk {
            VK_ESCAPE | VK_F6 => {
                self.focus = Focus::Editor;
                self.focus_act = None;
            }
            VK_TAB | VK_RIGHT | VK_DOWN => {
                if shift && matches!(vk, VK_TAB) {
                    let prev = match cur {
                        Some(i) => (i + acts.len() - 1) % acts.len(),
                        None => acts.len() - 1,
                    };
                    self.focus_act = Some(acts[prev]);
                } else {
                    let next = match cur {
                        Some(i) => (i + 1) % acts.len(),
                        None => 0,
                    };
                    self.focus_act = Some(acts[next]);
                }
            }
            VK_LEFT | VK_UP => {
                let prev = match cur {
                    Some(i) => (i + acts.len() - 1) % acts.len(),
                    None => acts.len() - 1,
                };
                self.focus_act = Some(acts[prev]);
            }
            VK_RETURN | VK_SPACE => {
                if let Some(a) = self.focus_act.or_else(|| acts.first().copied()) {
                    self.focus_act = Some(a);
                    self.activate(a, 0.0, 0.0);
                }
            }
            _ => {}
        }
        true
    }

    pub fn key(&mut self, vk: u32, ctrl: bool, shift: bool) {
        if self.popup.is_some() && self.popup_key(vk) {
            return;
        }
        // The size box owns plain keys while it is open; Ctrl shortcuts still
        // apply the typed value first and then run as usual.
        if self.size_edit.is_some() {
            if !ctrl {
                self.size_key(vk, shift);
                return;
            }
            self.commit_size_edit();
        }
        if self.tab().find.open && self.tab().find.focus.is_some() {
            self.focus = Focus::Editor;
            self.field_key(vk);
            return;
        }
        // Chrome focus owns plain keys, but Ctrl shortcuts stay global so
        // Ctrl+S / Ctrl+F still work from the toolbar.
        if self.focus == Focus::Chrome && !ctrl {
            self.chrome_key(vk, shift);
            return;
        }
        if ctrl {
            match vk {
                0x41 => self.select_all(),
                0x42 => self.toggle_flag(|f| f.bold, |f, v| f.bold = v),
                0x43 => self.copy_plain(),
                0x45 => self.popup = Some(Popup::Export),
                0x46 => {
                    let i = self.active;
                    self.tabs[i].find.open = true;
                    self.tabs[i].find.focus = Some(false);
                    self.focus = Focus::Editor;
                    self.refresh_find();
                }
                0x49 => self.toggle_flag(|f| f.italic, |f, v| f.italic = v),
                0x4E => self.new_tab(),
                0x4F => self.open_note(),
                0x50 => self.popup = Some(Popup::Print(popups::PrintState::new())),
                0x53 => {
                    let i = self.active;
                    if shift {
                        let _ = self.save_as(i);
                    } else {
                        let _ = self.save_tab(i, false);
                    }
                }
                0x55 => self.toggle_flag(|f| f.underline, |f, v| f.underline = v),
                0x56 => self.paste(shift),
                0x57 => self.close_tab(self.active),
                0x58 => self.cut(),
                0x59 => self.redo(),
                0x5A => {
                    if shift {
                        self.redo();
                    } else {
                        self.undo();
                    }
                }
                _ => {}
            }
            return;
        }

        let i = self.active;
        match vk {
            VK_ESCAPE => {
                let t = &mut self.tabs[i];
                if t.find.open {
                    t.find.open = false;
                    t.find.focus = None;
                }
            }
            VK_BACK => self.backspace(),
            VK_DELETE => self.delete_forward(),
            // Text keys are owned here; `char_in` deliberately ignores the
            // control characters WM_CHAR repeats (\r, \t) so one keypress can
            // never insert two newlines or indent twice.
            VK_RETURN => self.insert_text("\n"),
            VK_TAB => {
                if shift {
                    self.indent(-1);
                } else {
                    self.indent(1);
                }
            }
            0x75 => {
                // F6: move keyboard focus to the chrome, resuming at the control
                // that had it last time.
                let cells = self.focusable_acts();
                let keep = self.focus_act.filter(|a| cells.contains(a));
                self.focus = Focus::Chrome;
                self.focus_act = keep.or_else(|| cells.first().copied());
            }
            0x79 if shift => {
                // Shift+F10: open the context menu at the caret.
                self.open_context_at_caret();
            }
            VK_LEFT => {
                let t = &self.tabs[i];
                let target = if shift {
                    t.doc.prev_char(t.sel.caret)
                } else if !t.sel.is_collapsed() {
                    t.sel.start()
                } else {
                    t.doc.prev_char(t.sel.caret)
                };
                self.set_caret(target, shift);
            }
            VK_RIGHT => {
                let t = &self.tabs[i];
                let target = if shift {
                    t.doc.next_char(t.sel.caret)
                } else if !t.sel.is_collapsed() {
                    t.sel.end()
                } else {
                    t.doc.next_char(t.sel.caret)
                };
                self.set_caret(target, shift);
            }
            VK_UP => {
                let t = &self.tabs[i];
                let r = caret_rect(&t.view, t.sel.caret, 0.0);
                let target = pos_from_point(&t.view, &t.doc, r.x, (r.y - 2.0).max(0.0));
                self.set_caret(target, shift);
            }
            VK_DOWN => {
                let t = &self.tabs[i];
                let r = caret_rect(&t.view, t.sel.caret, 0.0);
                let target = pos_from_point(&t.view, &t.doc, r.x, r.y + r.h + 2.0);
                self.set_caret(target, shift);
            }
            VK_HOME => {
                let t = &self.tabs[i];
                let target = if ctrl {
                    Pos::new(0, 0)
                } else {
                    t.doc.home_pos(t.sel.caret)
                };
                self.set_caret(target, shift);
            }
            VK_END => {
                let t = &self.tabs[i];
                let target = if ctrl {
                    t.doc.end_pos()
                } else {
                    t.doc.end_of_para(t.sel.caret)
                };
                self.set_caret(target, shift);
            }
            VK_PRIOR | VK_NEXT => {
                let t = &mut self.tabs[i];
                let max = (t.view.content_h - self.view_h).max(0.0);
                let d = self.view_h * 0.9;
                t.target_scroll = if vk == VK_PRIOR {
                    (t.target_scroll - d).clamp(0.0, max)
                } else {
                    (t.target_scroll + d).clamp(0.0, max)
                };
            }
            _ => {}
        }
    }

    pub fn char_in(&mut self, c: char) {
        if self.popup.is_some() {
            self.popup_char(c);
            return;
        }
        if self.size_edit.is_some() {
            self.size_char(c);
            return;
        }
        if let Some(is_rep) = self.tab().find.focus {
            if c == '\r' || c == '\n' {
                let i = self.active;
                self.tabs[i].find.focus = None;
                self.find_jump(1);
                return;
            }
            if c == '\t' {
                let i = self.active;
                self.tabs[i].find.focus = Some(!is_rep);
                return;
            }
            if c.is_control() {
                return;
            }
            let i = self.active;
            {
                let t = &mut self.tabs[i];
                let f = if is_rep {
                    &mut t.find.replace
                } else {
                    &mut t.find.query
                };
                f.insert(c);
            }
            if !is_rep {
                self.refresh_find();
                self.reveal_find_match();
            }
            return;
        }
        // Text input belongs to the editor, not to a focused toolbar button.
        if self.focus == Focus::Chrome {
            return;
        }
        // Newlines and tabs are inserted by `key`; a WM_CHAR for the same
        // keypress must not repeat them.
        if c == '\r' || c == '\n' || c == '\t' {
            return;
        } else if !c.is_control() {
            let mut buf = [0u8; 4];
            self.insert_text(c.encode_utf8(&mut buf));
        }
    }

    fn popup_char(&mut self, c: char) {
        match &mut self.popup {
            Some(Popup::Font { search, .. }) => {
                if !c.is_control() {
                    search.insert(c);
                }
            }
            Some(Popup::TextColor(tf)) | Some(Popup::Highlight(tf)) => {
                if crate::ui::hex_input_char(c) {
                    tf.insert(c);
                }
            }
            _ => {}
        }
    }
}




#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn autosave_writes_text_files_back_as_text() {
        let mut d = Doc::new("Segoe UI", 15.0);
        d.insert_text(Pos::new(0, 0), "plain words");
        let mut t = Tab::new(d);
        t.path = PathBuf::from("note.txt");
        t.text_mode = true;
        assert_eq!(
            save_bytes(&t.path, &t.doc, t.text_mode),
            b"plain words".to_vec(),
            "a flushed note keeps the text file's format"
        );
    }

    #[test]
    fn extension_picks_the_writer() {
        let mut d = Doc::new("Segoe UI", 15.0);
        d.insert_text(Pos::new(0, 0), "hello");
        assert_eq!(save_bytes(Path::new("a.txt"), &d, false), b"hello".to_vec());
        assert_eq!(
            String::from_utf8(save_bytes(Path::new("a.md"), &d, false)).unwrap(),
            "hello\n"
        );
        assert_eq!(
            save_bytes(Path::new("a.md"), &d, true),
            b"hello".to_vec(),
            "a note opened from Markdown is written back verbatim"
        );
        let json = String::from_utf8(save_bytes(Path::new("a.noterift"), &d, false)).unwrap();
        assert!(json.starts_with('{') && json.contains("\"noterift\""));
    }

    #[test]
    fn size_steps_from_the_selection_not_the_run_after_it() {
        let mut d = Doc::new("Segoe UI", 15.0);
        d.insert_text(Pos::new(0, 0), "Beta line two");
        d.set_all_font(Pos::new(0, 0), Pos::new(0, 4), None, Some(24.0));

        let sel = Sel {
            anchor: Pos::new(0, 0),
            caret: Pos::new(0, 4),
        };
        assert_eq!(edit_size(&d, sel, None), 24.0);

        // The caret at the end of the selection belongs to the run that
        // follows, which is exactly why stepping must not read it.
        let caret = Sel::collapsed(Pos::new(0, 4));
        assert_eq!(edit_size(&d, caret, None), 15.0);
        let pending = Fmt {
            size: Some(30.0),
            ..Fmt::default()
        };
        assert_eq!(edit_size(&d, caret, Some(&pending)), 30.0);
    }

    #[test]
    fn size_applies_across_word_line_and_paragraphs() {
        let mut d = Doc::new("Segoe UI", 15.0);
        d.insert_text(Pos::new(0, 0), "one\ntwo\nthree");
        d.set_all_font(Pos::new(0, 1), Pos::new(2, 2), None, Some(22.0));
        assert_eq!(d.paras[0].spans.last().unwrap().fmt.size, Some(22.0));
        assert_eq!(d.paras[1].spans[0].fmt.size, Some(22.0));
        assert_eq!(d.paras[2].spans[0].fmt.size, Some(22.0));
    }

    #[test]
    fn text_import_normalises_newlines() {
        let d = doc_from_text("Segoe UI", "# T\r\n- one\n- two\n");
        assert_eq!(d.plain_text(), "# T\n- one\n- two\n");
        assert_eq!(file_ext(Path::new("A.MD")), "md");
    }
}
