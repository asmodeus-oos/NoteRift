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
            || propertyid == UIA_IsContentEleme