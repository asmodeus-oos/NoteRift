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
            self.ta