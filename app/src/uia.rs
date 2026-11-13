//! UI Automation provider for the custom-drawn editor and toolbar.
//!
//! Windows sees one `WS_POPUP` window with no child controls, so without a
//! provider Narrator can only announce the caption. This module exposes:
//!
//! * the window as a `Document` element implementing `TextPattern`, so a screen
//!   reader can read the note, follow the caret and select ranges;
//! * every toolbar/tab button as a `Button` element implementing `Invoke` and
//!   fragment navigation.
//!
//! The provider never touches `App` directly: `App::uia_sync` publishes a cheap
//! snapshot (text, selection, buttons) whenever something changed, and the
//! provider reads it. `Invoke`/`Select` post `WM_UIA` back to the UI thread,
//! which is the only thread allowed to mutate the editor.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use windows::core::{ComObjectInterface, Error, IUnknown, Interface, BSTR, VARIANT};
use windows::Win32::Foundation::{BOOL, E_INVALIDARG, E_NOTIMPL, HWND, LPARAM, RECT, WPARAM};
use windows::Win32::System::Com::SAFEARRAY;
use windows::Win32::System::Ole::{SafeArrayCreateVector, SafeArrayPutElement};
use windows::Win32::System::Variant::{VT_I4, VT_R8, VT_UNKNOWN};
use windows::Win32::UI::Accessibility::{
    IInvokeProvider, IRawElementProviderFragment, IRawElementProviderFragmentRoot,
    IRawElementProviderSimple, ITextProvider, ITextRangeProvider, NavigateDirection,
    NavigateDirection_FirstChild, NavigateDirection_LastChild, NavigateDirection_NextSibling,
    NavigateDirection_Parent, NavigateDirection_PreviousSibling, ProviderOptions,
    ProviderOptions_ServerSideProvider, SupportedTextSelection, SupportedTextSelection_Single,
    TextPatternRangeEndpoint, TextPatternRangeEndpoint_Start, TextUnit, TextUnit_Character,
    TextUnit_Document, TextUnit_Line, TextUnit_Paragraph, TextUnit_Word, UiaPoint, UiaRect,
    UIA_AutomationIdPropertyId, UIA_ButtonControlTypeId, UIA_ClassNamePropertyId,
    UIA_ControlTypePropertyId, UIA_DocumentControlTypeId, UIA_FrameworkIdPropertyId,
    UIA_HasKeyboardFocusPropertyId, UIA_InvokePatternId, UIA_IsContentElementPropertyId,
    UIA_IsControlElementPropertyId, UIA_IsEnabledPropertyId, UIA_IsKeyboardFocusablePropertyId,
    UIA_LocalizedControlTypePropertyId, UIA_NamePropertyId, UIA_PATTERN_ID, UIA_PROPERTY_ID,
    UIA_TextPatternId, UIA_TEXTATTRIBUTE_ID, UiaHostProviderFromHwnd, IInvokeProvider_Impl,
    IRawElementProviderFragmentRoot_Impl, IRawElementProviderFragment_Impl,
    IRawElementProviderSimple_Impl, ITextProvider_Impl, ITextRangeProvider_Impl,
};
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::WindowsAndMessaging::{GetWindowRect, PostMessageW};

use crate::ui::Act;

/// Posted by the provider to run work on the UI thread.
pub const WM_UIA: u32 = 0x8000 + 7;

/// `WM_UIA` codes carried in `LPARAM`.
pub const UIA_INVOKE: isize = 1;
pub const UIA_FOCUS_BUTTON: isize = 2;
pub const UIA_APPLY_SELECTION: isize = 3;
pub const UIA_FOCUS_DOCUMENT: isize = 4;

#[derive(Clone, Debug)]
pub struct ButtonSnap {
    pub name: String,
    /// Stable identity of the control, independent of list position.
    pub key: usize,
    /// DIP rectangle relative to the window client area.
    pub rect: (f32, f32, f32, f32),
}

#[derive(Clone, Debug, Default)]
pub struct Snap {
    pub rev: u64,
    pub title: String,
    pub text: String,
    /// UTF-16 offsets into `text`.
    pub sel: (usize, usize),
    pub buttons: Vec<ButtonSnap>,
    pub focus_button: Option<usize>,
    pub text_focused: bool,
}

pub struct UiaModel {
    hwnd: HWND,
    snap: Mutex<Snap>,
    /// Selection requested by `ITextRangeProvider::Select`, in UTF-16 offsets.
    pending: Mutex<Option<(usize, usize)>>,
}

// UIA calls into an HWND provider on the thread that owns the window; the only
// cross-thread work here is PostMessageW. The model itself is a plain Mutex.
unsafe impl Send for UiaModel {}
unsafe impl Sync for UiaModel {}

impl UiaModel {
    pub fn new(hwnd: HWND) -> Arc<Self> {
        Arc::new(Self {
            hwnd,
            snap: Mutex::new(Snap::default()),
            pending: Mutex::new(None),
        })
    }

    /// Replace the snapshot when `rev` differs. Building it is expensive (plain
    /// text of the whole note), so callers pass a cheap revision and a closure.
    pub fn sync(&self, rev: u64, build: impl FnOnce() -> Snap) {
        let mut s = self.snap.lock().unwrap_or_else(|e| e.into_inner());
        if s.rev == rev && rev != 0 {
            return;
        }
        let mut next = build();
        next.rev = rev;
        *s = next;
    }

    pub fn snapshot(&self) -> Snap {
        self.snap.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }

    pub fn rev(&self) -> u64 {
        self.snap.lock().unwrap_or_else(|e| e.into_inner()).rev
    }

    pub fn set(&self, next: Snap) {
        *self.snap.lock().unwrap_or_else(|e| e.into_inner()) = next;
    }

    pub fn request_selection(&self, a: usize, b: usize) {
        *self.pending.lock().unwrap_or_else(|e| e.into_inner()) = Some((a.min(b), a.max(b)));
        self.post(UIA_APPLY_SELECTION, 0);
    }

    pub fn take_selection(&self) -> Option<(usize, usize)> {
        self.pending.lock().unwrap_or_else(|e| e.into_inner()).take()
    }

    pub fn post(&self, code: isize, index: usize) {
        unsafe {
            let _ = PostMessageW(self.hwnd, WM_UIA, WPARAM(index), LPARAM(code));
        }
    }
}

// ------------------------------------------------------------------ utf16 math

fn utf16_len(s: &str) -> usize {
    s.encode_utf16().count()
}

fn byte_of(s: &str, u: usize) -> usize {
    let mut n = 0usize;
    for (b, c) in s.char_indices() {
        if n >= u {
            return b;
        }
        n += c.len_utf16();
    }
    s.len()
}

fn slice16(s: &str, a: usize, b: usize) -> String {
    let ba = byte_of(s, a.min(b));
    let bb = byte_of(s, b);
    s.get(ba..bb).unwrap_or("").to_string()
}

fn next_char(s: &str, pos: usize) -> usize {
    let total = utf16_len(s);
    if pos >= total {
        return total;
    }
    let mut n = 0usize;
    for c in s.chars() {
        n += c.len_utf16();
        if n > pos {
            return n;
        }
    }
    total
}

fn prev_char(s: &str, pos: usize) -> usize {
    let mut n = 0usize;
    let mut last = 0usize;
    for c in s.chars() {
        if n >= pos {
            return last;
        }
        last = n;
        n += c.len_utf16();
    }
    last
}

fn line_start(s: &str, pos: usize) -> usize {
    let b = byte_of(s, pos);
    match s[..b].rfind('\n') {
        Some(i) => utf16_len(&s[..i + 1]),
        None => 0,
    }
}

fn line_end(s: &str, pos: usize) -> usize {
    let b = byte_of(s, pos);
    match s[b..].find('\n') {
        Some(i) => utf16_len(&s[..b + i]),
        None => utf16_len(s),
    }
}

/// Start of the word containing `pos`, or of the next word when between words.
fn word_start(s: &str, pos: usize) -> usize {
    let mut n = 0usize;
    let mut start = 0usize;
    let mut in_word = false;
    for c in s.chars() {
        if n >= pos {
            return if in_word { start } else { n };
        }
        if c.is_whitespace() {
            in_word = false;
        } else if !in_word {
            in_word = true;
            start = n;
        }
        n += c.len_utf16();
    }
    if in_word {
        start
    } else {
        n
    }
}

/// End of the word containing `pos`, or of the next word when between words.
fn word_end(s: &str, pos: usize) -> usize {
    let mut n = 0usize;
    let mut started = false;
    for c in s.chars() {
        if n >= pos {
            if c.is_whitespace() {
                if started {
                    return n;
                }
            } else {
                started = true;
            }
        }
        n += c.len_utf16();
    }
    n
}

// ------------------------------------------------------------------- safe arrays

unsafe fn unknown_array(items: &[IUnknown]) -> *mut SAFEARRAY {
    let arr = SafeArrayCreateVector(VT_UNKNOWN, 0, items.len() as u32);
    if arr.is_null() {
        return arr;
    }
    for (i, item) in items.iter().enumerate() {
        let idx = i as i32;
        // For VT_UNKNOWN elements the API expects the interface pointer itself,
        // not the address of the Rust wrapper that holds it.
        let _ = SafeArrayPutElement(arr, &idx, item.as_raw() as *const core::ffi::c_void);
    }
    arr
}

unsafe fn i4_array(items: &[i32]) -> *mut SAFEARRAY {
    let arr = SafeArrayCreateVector(VT_I4, 0, items.len() as u32);
    if arr.is_null() {
        return arr;
    }
    for (i, item) in items.iter().enumerate() {
        let idx = i as i32;
        let _ = SafeArrayPutElement(arr, &idx, item as *const i32 as *const core::ffi::c_void);
    }
    arr
}

unsafe fn f8_array(items: &[f64]) -> *mut SAFEARRAY {
    let arr = SafeArrayCreateVector(VT_R8, 0, items.len() as u32);
    if arr.is_null() {
        return arr;
    }
    for (i, item) in items.iter().enumerate() {
        let idx = i as i32;
        let _ = SafeArrayPutElement(arr, &idx, item as *const f64 as *const core::ffi::c_void);
    }
    arr
}

/// Interface pointer of the object currently implementing `self`, so a pattern
/// provider hands UIA the same COM identity.
fn self_unknown<I: ComObjectInterface<IUnknown>>(obj: &I) -> IUnknown {
    (*obj.as_interface_ref()).clone()
}

// --------------------------------------------------------------- document root

#[windows::core::implement(
    IRawElementProviderSimple,
    IRawElementProviderFragment,
    IRawElementProviderFragmentRoot,
    ITextProvider
)]
pub struct DocProvider {
    model: Arc<UiaModel>,
}

impl DocProvider {
    pub fn create(model: Arc<UiaModel>) -> IRawElementProviderSimple {
        DocProvider { model }.into()
    }
}

fn simple_of<I: ComObjectInterface<IUnknown>>(obj: &I) -> IRawElementProviderSimple {
    self_unknown(obj).cast().unwrap()
}

fn fragment_of<I: ComObjectInterface<IUnknown>>(obj: &I) -> IRawElementProviderFragment {
    self_unknown(obj).cast().unwrap()
}

fn root_of<I: ComObjectInterface<IUnknown>>(obj: &I) -> IRawElementProviderFragmentRoot {
    self_unknown(obj).cast().unwrap()
}

fn button_at(model: &Arc<UiaModel>, index: usize) -> Option<IRawElementProviderSimple> {
    if index >= model.snapshot().buttons.len() {
        return None;
    }
    Some(
        ButtonProvider::new(model.clone(), index).into(),
    )
}

fn range_of(
    model: &Arc<UiaModel>,
    doc: IRawElementProviderSimple,
    start: usize,
    end: usize,
) -> ITextRangeProvider {
    RangeProvider {
        model: model.clone(),
        doc,
        start: AtomicUsize::new(start),
        end: AtomicUsize::new(end),
    }
    .into()
}

impl IRawElementProviderSimple_Impl for DocProvider_Impl {
    fn ProviderOptions(&self) -> windows::core::Result<ProviderOptions> {
        Ok(ProviderOptions_ServerSideProvider)
    }

    fn GetPatternProvider(&self, patternid: UIA_PATTERN_ID) -> windows::core::Result<IUnknown> {
        if patternid == UIA_TextPatternId {
            Ok(self_unknown(self).cast().unwrap())
        } else {
            // Not supported: UIA treats the failure as "pattern absent".
            Err(Error::from_hresult(E_INVALIDARG))
        }
    }

    fn GetPropertyValue(&self, propertyid: UIA_PROPERTY_ID) -> windows::core::Result<VARIANT> {
        let snap = self.model.snapshot();
        let v = if propertyid == UIA_NamePropertyId {
            VARIANT::from(snap.title.as_str())
        } else if propertyid == UIA_ControlTypePropertyId {
            VARIANT::from(UIA_DocumentControlTypeId.0)
        } else if propertyid == UIA_LocalizedControlTypePropertyId {
            VARIANT::from("document")
        } else if propertyid == UIA_AutomationIdPropertyId {
            VARIANT::from("NoteRiftDocument")
        } else if propertyid == UIA_ClassNamePropertyId {
            VARIANT::from("NoteRiftWindow")
        } else if propertyid == UIA_FrameworkIdPropertyId {
            VARIANT::from("NoteRift")
        } else if propertyid == UIA_IsEnabledPropertyId
            || propertyid == UIA_IsControlElementPropertyId
            || propertyid == UIA_IsContentElementPropertyId
            || propertyid == UIA_IsKeyboardFocusablePropertyId
        {
            VARIANT::from(true)
        } else if propertyid == UIA_HasKeyboardFocusPropertyId {
            VARIANT::from(snap.text_focused)
        } else {
            VARIANT::default()
        };
        Ok(v)
    }

    fn HostRawElementProvider(&self) -> windows::core::Result<IRawElementProviderSimple> {
        // This is not a host provider, but UIA still asks for the host's own
        // provider; returning it keeps the HWND fragment available.
        unsafe { UiaHostProviderFromHwnd(self.model.hwnd) }
    }
}

impl IRawElementProviderFragment_Impl for DocProvider_Impl {
    fn Navigate(
        &self,
        direction: NavigateDirection,
    ) -> windows::core::Result<IRawElementProviderFragment> {
        let snap = self.model.snapshot();
        if direction == NavigateDirection_FirstChild || direction == NavigateDirection_LastChild {
            let index = if direction == NavigateDirection_FirstChild {
                0
            } else {
                snap.buttons.len().saturating_sub(1)
            };
            if let Some(s) = button_at(&self.model, index) {
                return Ok(s.cast().unwrap());
            }
        }
        Err(Error::from_hresult(E_INVALIDARG))
    }

    fn GetRuntimeId(&self) -> windows::core::Result<*mut SAFEARRAY> {
        Ok(unsafe { i4_array(&[3, 1]) })
    }

    fn BoundingRectangle(&self) -> windows::core::Result<UiaRect> {
        Ok(window_rect(self.model.hwnd))
    }

    fn GetEmbeddedFragmentRoots(&self) -> windows::core::Result<*mut SAFEARRAY> {
        Ok(unsafe { unknown_array(&[]) })
    }

    fn SetFocus(&self) -> windows::core::Result<()> {
        self.model.post(UIA_FOCUS_DOCUMENT, 0);
        Ok(())
    }

    fn FragmentRoot(&self) -> windows::core::Result<IRawElementProviderFragmentRoot> {
        Ok(root_of(self))
    }
}

impl IRawElementProviderFragmentRoot_Impl for DocProvider_Impl {
    fn ElementProviderFromPoint(
        &self,
        x: f64,
        y: f64,
    ) -> windows::core::Result<IRawElementProviderFragment> {
        let snap = self.model.snapshot();
        let scale = dpi_scale(self.model.hwnd);
        let (wx, wy) = window_origin(self.model.hwnd);
        for (i, b) in snap.buttons.iter().enumerate() {
            let (bx, by, bw, bh) = b.rect;
            let left = wx + bx as f64 * scale;
            let top = wy + by as f64 * scale;
            if x >= left && x < left + bw as f64 * scale && y >= top && y < top + bh as f64 * scale
            {
                if let Some(s) = button_at(&self.model, i) {
                    return Ok(s.cast().unwrap());
                }
            }
        }
        Ok(fragment_of(self))
    }

    fn GetFocus(&self) -> windows::core::Result<IRawElementProviderFragment> {
        let snap = self.model.snapshot();
        if let Some(i) = snap.focus_button {
            if let Some(s) = button_at(&self.model, i) {
                return Ok(s.cast().unwrap());
            }
        }
        Ok(fragment_of(self))
    }
}

impl ITextProvider_Impl for DocProvider_Impl {
    fn GetSelection(&self) -> windows::core::Result<*mut SAFEARRAY> {
        let snap = self.model.snapshot();
        let range = range_of(&self.model, simple_of(self), snap.sel.0, snap.sel.1);
        Ok(unsafe { unknown_array(&[range.cast::<IUnknown>().unwrap()]) })
    }

    fn GetVisibleRanges(&self) -> windows::core::Result<*mut SAFEARRAY> {
        let snap = self.model.snapshot();
        let len = utf16_len(&snap.text);
        let range = range_of(&self.model, simple_of(self), 0, len);
        Ok(unsafe { unknown_array(&[range.cast::<IUnknown>().unwrap()]) })
    }

    fn RangeFromChild(
        &self,
        _childelement: Option<&IRawElementProviderSimple>,
    ) -> windows::core::Result<ITextRangeProvider> {
        Err(Error::from_hresult(E_INVALIDARG))
    }

    fn RangeFromPoint(&self, _point: &UiaPoint) -> windows::core::Result<ITextRangeProvider> {
        let snap = self.model.snapshot();
        Ok(range_of(&self.model, simple_of(self), snap.sel.0, snap.sel.1))
    }

    fn DocumentRange(&self) -> windows::core::Result<ITextRangeProvider> {
        let snap = self.model.snapshot();
        let len = utf16_len(&snap.text);
        Ok(range_of(&self.model, simple_of(self), 0, len))
    }

    fn SupportedTextSelection(&self) -> windows::core::Result<SupportedTextSelection> {
        Ok(SupportedTextSelection_Single)
    }
}

// --------------------------------------------------------------------- buttons

#[windows::core::implement(IRawElementProviderSimple, IRawElementProviderFragment, IInvokeProvider)]
pub struct ButtonProvider {
    model: Arc<UiaModel>,
    index: usize,
    /// Captured when the element is created, so a toolbar that gains or loses
    /// buttons (Undo appearing after the first edit) cannot make a stale
    /// element invoke its neighbour.
    key: usize,
}

impl ButtonProvider {
    fn new(model: Arc<UiaModel>, index: usize) -> Self {
        let key = model
            .snapshot()
            .buttons
            .get(index)
            .map(|b| b.key)
            .unwrap_or(0);
        Self { model, index, key }
    }
}

impl ButtonProvider {
    fn doc(&self) -> IRawElementProviderSimple {
        DocProvider {
            model: self.model.clone(),
        }
        .into()
    }

    fn name(&self) -> String {
        self.model
            .snapshot()
            .buttons
            .get(self.index)
            .map(|b| b.name.clone())
            .unwrap_or_default()
    }
}

impl IRawElementProviderSimple_Impl for ButtonProvider_Impl {
    fn ProviderOptions(&self) -> windows::core::Result<ProviderOptions> {
        Ok(ProviderOptions_ServerSideProvider)
    }

    fn GetPatternProvider(&self, patternid: UIA_PATTERN_ID) -> windows::core::Result<IUnknown> {
        if patternid == UIA_InvokePatternId {
            Ok(self_unknown(self).cast().unwrap())
        } else {
            Err(Error::from_hresult(E_INVALIDARG))
        }
    }

    fn GetPropertyValue(&self, propertyid: UIA_PROPERTY_ID) -> windows::core::Result<VARIANT> {
        let snap = self.model.snapshot();
        let focused = snap.focus_button == Some(self.index);
        let v = if propertyid == UIA_NamePropertyId {
            VARIANT::from(self.name().as_str())
        } else if propertyid == UIA_ControlTypePropertyId {
            VARIANT::from(UIA_ButtonControlTypeId.0)
        } else if propertyid == UIA_LocalizedControlTypePropertyId {
            VARIANT::from("button")
        } else if propertyid == UIA_AutomationIdPropertyId {
            VARIANT::from(format!("NoteRiftButton{}", self.index).as_str())
        } else if propertyid == UIA_ClassNamePropertyId {
            VARIANT::from("NoteRiftButton")
        } else if propertyid == UIA_FrameworkIdPropertyId {
            VARIANT::from("NoteRift")
        } else if propertyid == UIA_IsEnabledPropertyId
            || propertyid == UIA_IsControlElementPropertyId
            || propertyid == UIA_IsContentElementPropertyId
            || propertyid == UIA_IsKeyboardFocusablePropertyId
        {
            VARIANT::from(true)
        } else if propertyid == UIA_HasKeyboardFocusPropertyId {
            VARIANT::from(focused)
        } else {
            VARIANT::default()
        };
        Ok(v)
    }

    fn HostRawElementProvider(&self) -> windows::core::Result<IRawElementProviderSimple> {
        unsafe { UiaHostProviderFromHwnd(self.model.hwnd) }
    }
}

impl IRawElementProviderFragment_Impl for ButtonProvider_Impl {
    fn Navigate(
        &self,
        direction: NavigateDirection,
    ) -> windows::core::Result<IRawElementProviderFragment> {
        let snap = self.model.snapshot();
        let neighbor = if direction == NavigateDirection_NextSibling {
            let next = self.index + 1;
            (next < snap.buttons.len()).then_some(next)
        } else if direction == NavigateDirection_PreviousSibling {
            self.index.checked_sub(1)
        } else {
            None
        };
        if let Some(i) = neighbor {
            let p: IRawElementProviderSimple =
                ButtonProvider::new(self.model.clone(), i).into();
            return Ok(p.cast().unwrap());
        }
        if direction == NavigateDirection_Parent {
            return Ok(self.doc().cast().unwrap());
        }
        Err(Error::from_hresult(E_INVALIDARG))
    }

    fn GetRuntimeId(&self) -> windows::core::Result<*mut SAFEARRAY> {
        Ok(unsafe { i4_array(&[3, 100 + self.index as i32]) })
    }

    fn BoundingRectangle(&self) -> windows::core::Result<UiaRect> {
        let snap = self.model.snapshot();
        let scale = dpi_scale(self.model.hwnd);
        let (wx, wy) = window_origin(self.model.hwnd);
        let (x, y, w, h) = snap
            .buttons
            .get(self.index)
            .map(|b| b.rect)
            .unwrap_or((0.0, 0.0, 0.0, 0.0));
        Ok(UiaRect {
            left: wx + x as f64 * scale,
            top: wy + y as f64 * scale,
            width: w as f64 * scale,
            height: h as f64 * scale,
        })
    }

    fn GetEmbeddedFragmentRoots(&self) -> windows::core::Result<*mut SAFEARRAY> {
        Ok(unsafe { unknown_array(&[]) })
    }

    fn SetFocus(&self) -> windows::core::Result<()> {
        self.model.post(UIA_FOCUS_BUTTON, self.key);
        Ok(())
    }

    fn FragmentRoot(&self) -> windows::core::Result<IRawElementProviderFragmentRoot> {
        let root: IRawElementProviderSimple = DocProvider {
            model: self.model.clone(),
        }
        .into();
        Ok(root.cast().unwrap())
    }
}

impl IInvokeProvider_Impl for ButtonProvider_Impl {
    fn Invoke(&self) -> windows::core::Result<()> {
        self.model.post(UIA_INVOKE, self.key);
        Ok(())
    }
}

// ---------------------------------------------------------------- act keys

/// Stable identifiers for the controls exposed to UI Automation. Indices shift
/// as the toolbar changes (an Undo button appears after the first edit), so
/// buttons post these keys instead of a position in a snapshot list.
pub fn act_key(act: Act) -> usize {
    match act {
        Act::TabNew => 10,
        Act::Bold => 11,
        Act::Italic => 12,
        Act::Underline => 13,
        Act::Strike => 14,
        Act::FontPicker => 15,
        Act::FontSizeDec => 16,
        Act::FontSizeInc => 17,
        Act::FontSizeField => 18,
        Act::LineHeight => 19,
        Act::TextColor => 20,
        Act::HighlightColor => 21,
        Act::Bullet => 22,
        Act::Number => 23,
        Act::Task => 24,
        Act::IndentInc => 25,
        Act::IndentDec => 26,
        Act::ThemeToggle => 27,
        Act::Search => 28,
        Act::Print => 29,
        Act::Save => 30,
        Act::SaveAsDialog => 31,
        Act::Export => 32,
        Act::Copy => 33,
        Act::Delete => 34,
        Act::Undo => 35,
        Act::Redo => 36,
        Act::Tab(i) => 1_000 + i,
        Act::TabClose(i) => 2_000 + i,
        _ => 0,
    }
}

pub fn act_from_key(key: usize) -> Option<Act> {
    Some(match key {
        10 => Act::TabNew,
        11 => Act::Bold,
        12 => Act::Italic,
        13 => Act::Underline,
        14 => Act::Strike,
        15 => Act::FontPicker,
        16 => Act::FontSizeDec,
        17 => Act::FontSizeInc,
        18 => Act::FontSizeField,
        19 => Act::LineHeight,
        20 => Act::TextColor,
        21 => Act::HighlightColor,
        22 => Act::Bullet,
        23 => Act::Number,
        24 => Act::Task,
        25 => Act::IndentInc,
        26 => Act::IndentDec,
        27 => Act::ThemeToggle,
        28 => Act::Search,
        29 => Act::Print,
        30 => Act::Save,
        31 => Act::SaveAsDialog,
        32 => Act::Export,
        33 => Act::Copy,
        34 => Act::Delete,
        35 => Act::Undo,
        36 => Act::Redo,
        k if (1_000..2_000).contains(&k) => Act::Tab(k - 1_000),
        k if (2_000..3_000).contains(&k) => Act::TabClose(k - 2_000),
        _ => return None,
    })
}

// ------------------------------------------------------------------- text range

#[windows::core::implement(ITextRangeProvider)]
pub struct RangeProvider {
    model: Arc<UiaModel>,
    doc: IRawElementProviderSimple,
    start: AtomicUsize,
    end: AtomicUsize,
}

impl RangeProvider {
    fn text(&self) -> String {
        self.model.snapshot().text
    }

    fn child(&self, start: usize, end: usize) -> ITextRangeProvider {
        RangeProvider {
            model: self.model.clone(),
            doc: self.doc.clone(),
            start: AtomicUsize::new(start),
            end: AtomicUsize::new(end),
        }
        .into()
    }

    fn set(&self, start: usize, end: usize) {
        let len = utf16_len(&self.text());
        self.start.store(start.min(len), Ordering::Relaxed);
        self.end.store(end.min(len), Ordering::Relaxed);
    }

    fn set_endpoint(&self, endpoint: TextPatternRangeEndpoint, value: usize) {
        if endpoint == TextPatternRangeEndpoint_Start {
            self.start.store(value, Ordering::Relaxed);
        } else {
            self.end.store(value, Ordering::Relaxed);
        }
    }
}

impl ITextRangeProvider_Impl for RangeProvider_Impl {
    fn Clone(&self) -> windows::core::Result<ITextRangeProvider> {
        Ok(self.child(
            self.start.load(Ordering::Relaxed),
            self.end.load(Ordering::Relaxed),
        ))
    }

    fn Compare(&self, range: Option<&ITextRangeProvider>) -> windows::core::Result<BOOL> {
        let Some(other) = range else {
            return Err(Error::from_hresult(E_INVALIDARG));
        };
        // The document is the only text provider in this window, so any range
        // handed back to Compare belongs to this implementation.
        let p = unsafe { windows::core::AsImpl::<RangeProvider>::as_impl_ptr(other) };
        let other = unsafe { p.as_ref() };
        let equal = (self.start.load(Ordering::Relaxed), self.end.load(Ordering::Relaxed))
            == (
                other.start.load(Ordering::Relaxed),
                other.end.load(Ordering::Relaxed),
            );
        Ok(BOOL(if equal { 1 } else { 0 }))
    }

    fn CompareEndpoints(
        &self,
        endpoint: TextPatternRangeEndpoint,
        targetrange: Option<&ITextRangeProvider>,
        targetendpoint: TextPatternRangeEndpoint,
    ) -> windows::core::Result<i32> {
        let Some(other) = targetrange else {
            return Err(Error::from_hresult(E_INVALIDARG));
        };
        let p = unsafe { windows::core::AsImpl::<RangeProvider>::as_impl_ptr(other) };
        let other = unsafe { p.as_ref() };
        let a = if endpoint == TextPatternRangeEndpoint_Start {
            self.start.load(Ordering::Relaxed)
        } else {
            self.end.load(Ordering::Relaxed)
        };
        let b = if targetendpoint == TextPatternRangeEndpoint_Start {
            other.start.load(Ordering::Relaxed)
        } else {
            other.end.load(Ordering::Relaxed)
        };
        Ok(match a.cmp(&b) {
            std::cmp::Ordering::Less => -1,
            std::cmp::Ordering::Equal => 0,
            std::cmp::Ordering::Greater => 1,
        })
    }

    fn ExpandToEnclosingUnit(&self, unit: TextUnit) -> windows::core::Result<()> {
        let text = self.text();
        let len = utf16_len(&text);
        let mut start = self.start.load(Ordering::Relaxed).min(len);
        let mut end = self.end.load(Ordering::Relaxed).min(len);
        if unit == TextUnit_Character {
            start = prev_char(&text, start);
            end = next_char(&text, end);
        } else if unit == TextUnit_Word {
            start = word_start(&text, start);
            end = word_end(&text, end.max(start));
        } else if unit == TextUnit_Line || unit == TextUnit_Paragraph {
            start = line_start(&text, start);
            end = line_end(&text, end);
        } else if unit == TextUnit_Document {
            start = 0;
            end = len;
        }
        self.set(start, end);
        Ok(())
    }

    fn FindAttribute(
        &self,
        _attributeid: UIA_TEXTATTRIBUTE_ID,
        _val: &VARIANT,
        _backward: BOOL,
    ) -> windows::core::Result<ITextRangeProvider> {
        Err(Error::from_hresult(E_NOTIMPL))
    }

    fn FindText(
        &self,
        text: &BSTR,
        backward: BOOL,
        ignorecase: BOOL,
    ) -> windows::core::Result<ITextRangeProvider> {
        let needle = text.to_string();
        if needle.is_empty() {
            return Err(Error::from_hresult(E_INVALIDARG));
        }
        let hay = self.text();
        let found = if ignorecase.as_bool() {
            hay.to_lowercase().find(&needle.to_lowercase())
        } else {
            hay.find(&needle)
        };
        let Some(byte) = found else {
            return Err(Error::from_hresult(E_INVALIDARG));
        };
        let start = utf16_len(&hay[..byte]);
        let end = start + utf16_len(&needle);
        let _ = backward;
        Ok(self.child(start, end))
    }

    fn GetAttributeValue(
        &self,
        _attributeid: UIA_TEXTATTRIBUTE_ID,
    ) -> windows::core::Result<VARIANT> {
        Ok(VARIANT::default())
    }

    fn GetBoundingRectangles(&self) -> windows::core::Result<*mut SAFEARRAY> {
        // Text geometry lives in DirectWrite layouts that UIA cannot see; an
        // empty array tells clients this range has no on-screen rectangles
        // instead of failing the whole read.
        Ok(unsafe { f8_array(&[]) })
    }

    fn GetEnclosingElement(&self) -> windows::core::Result<IRawElementProviderSimple> {
        Ok(self.doc.clone())
    }

    fn GetText(&self, maxlength: i32) -> windows::core::Result<BSTR> {
        let text = self.text();
        let start = self.start.load(Ordering::Relaxed);
        let end = self.end.load(Ordering::Relaxed);
        let mut s = slice16(&text, start, end);
        if maxlength > 0 {
            let units: Vec<u16> = s.encode_utf16().take(maxlength as usize).collect();
            s = String::from_utf16_lossy(&units);
        }
        Ok(BSTR::from(&s))
    }

    fn Move(&self, unit: TextUnit, count: i32) -> windows::core::Result<i32> {
        let text = self.text();
        let len = utf16_len(&text);
        if count == 0 {
            return Ok(0);
        }
        if unit == TextUnit_Document {
            self.set(0, len);
            return Ok(1);
        }
        let mut pos = self.start.load(Ordering::Relaxed).min(len);
        let forward = count > 0;
        let mut moved = 0i32;
        for _ in 0..count.unsigned_abs() {
            let next = step(&text, unit, pos, forward, len);
            if next == pos {
                break;
            }
            pos = next;
            moved += if forward { 1 } else { -1 };
        }
        self.set(pos, pos);
        Ok(moved)
    }

    fn MoveEndpointByUnit(
        &self,
        endpoint: TextPatternRangeEndpoint,
        unit: TextUnit,
        count: i32,
    ) -> windows::core::Result<i32> {
        let text = self.text();
        let len = utf16_len(&text);
        let mut pos = if endpoint == TextPatternRangeEndpoint_Start {
            self.start.load(Ordering::Relaxed)
        } else {
            self.end.load(Ordering::Relaxed)
        }
        .min(len);
        if unit == TextUnit_Document {
            pos = if count > 0 { len } else { 0 };
            self.set_endpoint(endpoint, pos);
            return Ok(1);
        }
        let forward = count > 0;
        let mut moved = 0i32;
        for _ in 0..count.unsigned_abs() {
            let next = step(&text, unit, pos, forward, len);
            if next == pos {
                break;
            }
            pos = next;
            moved += if forward { 1 } else { -1 };
        }
        self.set_endpoint(endpoint, pos);
        Ok(moved)
    }

    fn MoveEndpointByRange(
        &self,
        endpoint: TextPatternRangeEndpoint,
        targetrange: Option<&ITextRangeProvider>,
        targetendpoint: TextPatternRangeEndpoint,
    ) -> windows::core::Result<()> {
        let Some(other) = targetrange else {
            return Err(Error::from_hresult(E_INVALIDARG));
        };
        let p = unsafe { windows::core::AsImpl::<RangeProvider>::as_impl_ptr(other) };
        let other = unsafe { p.as_ref() };
        let v = if targetendpoint == TextPatternRangeEndpoint_Start {
            other.start.load(Ordering::Relaxed)
        } else {
            other.end.load(Ordering::Relaxed)
        };
        self.set_endpoint(endpoint, v);
        Ok(())
    }

    fn Select(&self) -> windows::core::Result<()> {
        self.model.request_selection(
            self.start.load(Ordering::Relaxed),
            self.end.load(Ordering::Relaxed),
        );
        Ok(())
    }

    fn AddToSelection(&self) -> windows::core::Result<()> {
        Ok(())
    }

    fn RemoveFromSelection(&self) -> windows::core::Result<()> {
        Ok(())
    }

    fn ScrollIntoView(&self, _aligntotop: BOOL) -> windows::core::Result<()> {
        self.model.request_selection(
            self.start.load(Ordering::Relaxed),
            self.end.load(Ordering::Relaxed),
        );
        Ok(())
    }

    fn GetChildren(&self) -> windows::core::Result<*mut SAFEARRAY> {
        Ok(unsafe { unknown_array(&[]) })
    }
}

fn step(text: &str, unit: TextUnit, pos: usize, forward: bool, len: usize) -> usize {
    if forward {
        if unit == TextUnit_Line || unit == TextUnit_Paragraph {
            let e = line_end(text, pos);
            if e >= len {
                len
            } else {
                e + 1
            }
        } else if unit == TextUnit_Word {
            word_end(text, pos)
        } else {
            next_char(text, pos)
        }
    } else if unit == TextUnit_Line || unit == TextUnit_Paragraph {
        let s = line_start(text, pos);
        s.saturating_sub(1).min(s)
    } else if unit == TextUnit_Word {
        word_start(text, pos.saturating_sub(1))
    } else {
        prev_char(text, pos)
    }
}

// ------------------------------------------------------------------- geometry

fn dpi_scale(hwnd: HWND) -> f64 {
    let dpi = unsafe { GetDpiForWindow(hwnd) };
    if dpi == 0 {
        1.0
    } else {
        dpi as f64 / 96.0
    }
}

fn window_rect(hwnd: HWND) -> UiaRect {
    let mut r = RECT::default();
    unsafe {
        let _ = GetWindowRect(hwnd, &mut r);
    }
    UiaRect {
        left: r.left as f64,
        top: r.top as f64,
        width: (r.right - r.left) as f64,
        height: (r.bottom - r.top) as f64,
    }
}

fn window_origin(hwnd: HWND) -> (f64, f64) {
    let mut r = RECT::default();
    unsafe {
        let _ = GetWindowRect(hwnd, &mut r);
    }
    (r.left as f64, r.top as f64)
}

// ------------------------------------------------------------------- act names

/// Human name for the chrome actions a screen reader can reach.
pub fn act_name(act: Act) -> Option<String> {
    Some(
        match act {
            Act::Tab(i) => return Some(format!("Note tab {}", i + 1)),
            Act::TabClose(i) => return Some(format!("Close note tab {}", i + 1)),
            Act::TabNew => "New note",
            Act::Bold => "Bold",
            Act::Italic => "Italic",
            Act::Underline => "Underline",
            Act::Strike => "Strikethrough",
            Act::FontPicker => "Font",
            Act::FontSizeDec => "Smaller text",
            Act::FontSizeInc => "Larger text",
            Act::FontSizeField => "Text size",
            Act::LineHeight => "Line spacing",
            Act::TextColor => "Text colour",
            Act::HighlightColor => "Highlight colour",
            Act::Bullet => "Bulleted list",
            Act::Number => "Numbered list",
            Act::Task => "Checklist",
            Act::IndentInc => "Increase indent",
            Act::IndentDec => "Decrease indent",
            Act::ThemeToggle => "Toggle theme",
            Act::Search => "Find",
            Act::Print => "Print",
            Act::Save => "Save",
            Act::SaveAsDialog => "Save as",
            Act::Export => "Share and export",
            Act::Copy => "Copy",
            Act::Delete => "Delete note",
            Act::Undo => "Undo",
            Act::Redo => "Redo",
            _ => return None,
        }
        .to_string(),
    )
}
