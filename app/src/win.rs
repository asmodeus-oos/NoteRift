//! Native window, DWM backdrop, input plumbing and the message loop.
//!
//! The window is a `WS_POPUP` with `WS_THICKFRAME` (for resizing and snap) that
//! returns 0 from `WM_NCCALCSIZE`; the client area is therefore the whole window
//! and every pixel is ours. It uses `WS_EX_NOREDIRECTIONBITMAP` plus a
//! premultiplied composition swapchain so transparent pixels reveal Mica.

use std::ffi::c_void;
use std::mem::size_of;
use std::os::windows::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::time::Instant;

use windows::core::PCWSTR;
use windows::Win32::Foundation::{
    HINSTANCE, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM,
};
use windows::Win32::Graphics::Dwm::{
    DwmSetWindowAttribute, DWM_SYSTEMBACKDROP_TYPE, DWM_WINDOW_CORNER_PREFERENCE,
    DWMSBT_MAINWINDOW, DWMWA_SYSTEMBACKDROP_TYPE, DWMWA_USE_IMMERSIVE_DARK_MODE,
    DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND,
};
use windows::Win32::Graphics::Gdi::{
    BeginPaint, EndPaint, GetMonitorInfoW, InvalidateRect, MonitorFromPoint, MonitorFromWindow,
    ScreenToClient, MONITORINFO, MONITOR_DEFAULTTONEAREST, PAINTSTRUCT,
};
use windows::Win32::System::DataExchange::{
    CloseClipboard, EmptyClipboard, GetClipboardData, IsClipboardFormatAvailable, OpenClipboard,
    SetClipboardData,
};
use windows::Win32::System::LibraryLoader::{GetModuleFileNameW, GetModuleHandleW};
use windows::Win32::System::Registry::{
    RegCloseKey, RegCreateKeyExW, RegOpenKeyExW, RegQueryValueExW, RegSetValueExW, HKEY,
    HKEY_CURRENT_USER, KEY_READ, KEY_WRITE, REG_OPTION_NON_VOLATILE, REG_SZ,
};
use windows::Win32::System::Memory::{
    GlobalAlloc, GlobalLock, GlobalSize, GlobalUnlock, GMEM_MOVEABLE,
};
use windows::Win32::UI::HiDpi::{
    GetDpiForSystem, GetDpiForWindow, SetProcessDpiAwarenessContext,
    DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
};
use windows::Win32::UI::Input::Ime::{
    ImmGetCompositionStringW, ImmGetContext, ImmReleaseContext, ImmSetCompositionWindow,
    COMPOSITIONFORM, CFS_POINT, GCS_COMPSTR, GCS_RESULTSTR,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetKeyState, ReleaseCapture, SetCapture, SetFocus, TrackMouseEvent, TME_LEAVE, TRACKMOUSEEVENT,
    VK_CONTROL, VK_SHIFT,
};
use windows::Win32::UI::Accessibility::{IRawElementProviderSimple, UiaDisconnectProvider};
use windows::Win32::UI::Shell::ShellExecuteW;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetClientRect, GetCursorPos,
    GetMessageW, GetWindowLongPtrW, GetWindowRect, IsIconic, IsZoomed, KillTimer,
    LoadCursorW, PostMessageW, PostQuitMessage, RegisterClassW, SendMessageW, SetCursor,
    SetForegroundWindow, SetTimer, SetWindowLongPtrW, SetWindowPos, SetWindowTextW, ShowWindow,
    TranslateMessage,
    ICON_BIG, ICON_SMALL, WM_GETOBJECT, WM_SETICON, HICON,
    CS_HREDRAW, CS_VREDRAW, CW_USEDEFAULT, GWLP_USERDATA, HCURSOR, HMENU, HTCAPTION, HTCLIENT,
    HTBOTTOM, HTBOTTOMLEFT, HTBOTTOMRIGHT, HTLEFT, HTRIGHT, HTTOP, HTTOPLEFT, HTTOPRIGHT,
    IDC_ARROW, IDC_HAND, IDC_IBEAM, MINMAXINFO, MSG, NCCALCSIZE_PARAMS, SWP_NOACTIVATE,
    SWP_NOMOVE, SWP_NOZORDER, SW_HIDE, SW_MAXIMIZE, SW_MINIMIZE, SW_RESTORE, SW_SHOW,
    SW_SHOWNORMAL, WA_INACTIVE, WINDOWPOS, WM_ACTIVATE, WM_CHAR, WM_CLOSE,
    WM_DESTROY, WM_DPICHANGED, WM_ENTERSIZEMOVE, WM_ERASEBKGND, WM_EXITSIZEMOVE,
    WM_GETMINMAXINFO, WM_KEYDOWN, WM_LBUTTONDBLCLK, WM_LBUTTONDOWN, WM_LBUTTONUP,
    WM_IME_CHAR, WM_IME_COMPOSITION, WM_IME_ENDCOMPOSITION, WM_IME_SETCONTEXT,
    WM_IME_STARTCOMPOSITION, WM_MOUSEMOVE, WM_MOUSEWHEEL, WM_NCCALCSIZE, WM_NCHITTEST, WM_PAINT,
    WM_RBUTTONDOWN, WM_SETCURSOR, WM_SETTINGCHANGE, WM_SIZE, WM_THEMECHANGED, WM_TIMER,
    WM_UNICHAR, WM_WINDOWPOSCHANGING,
    WNDCLASSW, WS_EX_APPWINDOW, WS_EX_NOREDIRECTIONBITMAP, WS_MAXIMIZEBOX, WS_MINIMIZEBOX,
    WS_POPUP, WS_SYSMENU, WS_THICKFRAME,
};

use crate::app::App;
use crate::gfx::Gfx;
use crate::uia;
use crate::ui::{Act, Cursor};

const CF_UNICODETEXT: u32 = 13;
const WM_MOUSELEAVE: u32 = 0x02A3;
const WINDOW_CLASS: &str = "NoteRiftWindow";
const TIMER_ID: usize = 1;
const TITLEBAR_DIP: f32 = 40.0;
const BUTTONS_DIP: f32 = 138.0;
const RESIZE_DIP: f32 = 7.0;

// ---------------------------------------------------------------------- window

pub struct Window {
    pub hwnd: HWND,
    pub app: App,
    gfx: Option<Gfx>,
    dpi: f32,
    high_surrogate: Option<u16>,
    tracking_mouse: bool,
    start: Instant,
    cur_arrow: HCURSOR,
    cur_ibeam: HCURSOR,
    cur_hand: HCURSOR,
    /// Last position the window legitimately sat at, used to undo the system
    /// parking it in the work-area corner.
    last_x: i32,
    last_y: i32,
    user_moving: bool,
    /// Provider returned from `WM_GETOBJECT`; disconnected on destroy.
    uia_provider: Option<IRawElementProviderSimple>,
}

impl Window {
    fn now(&self) -> f64 {
        self.start.elapsed().as_secs_f64()
    }

    fn client_px(&self) -> (u32, u32) {
        let mut r = RECT::default();
        unsafe {
            let _ = GetClientRect(self.hwnd, &mut r);
        }
        (
            (r.right - r.left).max(1) as u32,
            (r.bottom - r.top).max(1) as u32,
        )
    }

    fn ensure_gfx(&mut self) {
        if self.gfx.is_some() {
            return;
        }
        self.dpi = dpi_of(self.hwnd);
        let (w, h) = self.client_px();
        match Gfx::new(self.hwnd, self.dpi, w, h) {
            Ok(g) => self.gfx = Some(g),
            Err(e) => eprintln!("NoteRift: failed to create Direct2D surface: {e}"),
        }
    }

    fn resize(&mut self) {
        self.dpi = dpi_of(self.hwnd);
        let (w, h) = self.client_px();
        self.ensure_gfx();
        if let Some(g) = &mut self.gfx {
            g.resize(w, h, self.dpi);
        }
    }

    pub fn paint_now(&mut self) {
        self.ensure_gfx();
        let now = self.now();
        if let Some(g) = &mut self.gfx {
            g.begin();
            self.app.paint(g, now);
            g.end();
        }
    }

    fn invalidate(&self) {
        unsafe {
            let _ = InvalidateRect(self.hwnd, None, false);
        }
    }

    fn dip(&self, lparam: LPARAM) -> (f32, f32) {
        let scale = 96.0 / self.dpi.max(1.0);
        let x = (lparam.0 & 0xFFFF) as u16 as i16 as f32;
        let y = ((lparam.0 >> 16) & 0xFFFF) as u16 as i16 as f32;
        (x * scale, y * scale)
    }

    fn apply_cursor(&self) {
        let mut c = match self.app.cursor() {
            Cursor::IBeam => self.cur_ibeam,
            Cursor::Hand => self.cur_hand,
            Cursor::Arrow => self.cur_arrow,
        };
        if c.is_invalid() {
            c = unsafe { LoadCursorW(None, IDC_ARROW) }.unwrap_or_default();
        }
        if !c.is_invalid() {
            unsafe {
                SetCursor(c);
            }
        }
    }

    /// The two top-left corners the system parks stray windows at: the work
    /// area and the raw monitor.
    fn park_corners(&self) -> Option<(POINT, POINT)> {
        let mut mi = MONITORINFO {
            cbSize: size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        unsafe {
            let mon = MonitorFromWindow(self.hwnd, MONITOR_DEFAULTTONEAREST);
            if GetMonitorInfoW(mon, &mut mi).as_bool() {
                return Some((
                    POINT {
                        x: mi.rcWork.left,
                        y: mi.rcWork.top,
                    },
                    POINT {
                        x: mi.rcMonitor.left,
                        y: mi.rcMonitor.top,
                    },
                ));
            }
        }
        None
    }

    fn remember_place(&mut self) {
        unsafe {
            if IsZoomed(self.hwnd).as_bool() || IsIconic(self.hwnd).as_bool() {
                return;
            }
            let mut r = RECT::default();
            if GetWindowRect(self.hwnd, &mut r).is_ok() {
                self.last_x = r.left;
                self.last_y = r.top;
            }
        }
    }

    /// Windows occasionally parks a window in the top-left of the work area on
    /// its own — after the monitor sleeps, a display-mode change, or a bad DPI
    /// suggestion. A real drag runs inside the move loop (see
    /// `WM_ENTERSIZEMOVE`); anything else that teleports the window there from
    /// far away is put back where it was.
    fn steer_move(&mut self, lparam: LPARAM) {
        if self.user_moving {
            return;
        }
        let wp = lparam.0 as *mut WINDOWPOS;
        if wp.is_null() {
            return;
        }
        unsafe {
            if IsZoomed(self.hwnd).as_bool() || IsIconic(self.hwnd).as_bool() {
                return;
            }
            let pos = *wp;
            if pos.flags.0 & SWP_NOMOVE.0 != 0 {
                return;
            }
            let near = |o: POINT| (pos.x - o.x).abs() <= 2 && (pos.y - o.y).abs() <= 2;
            let at_origin = match self.park_corners() {
                Some((work, monitor)) => near(work) || near(monitor),
                None => false,
            };
            let jumped = (pos.x - self.last_x).abs() > 48 || (pos.y - self.last_y).abs() > 48;
            if at_origin && jumped {
                (*wp).x = self.last_x;
                (*wp).y = self.last_y;
            } else {
                self.last_x = pos.x;
                self.last_y = pos.y;
            }
        }
    }

    /// Put the IME composition window at the caret, in client coordinates.
    fn position_ime(&self) {
        let (x, y) = self.app.caret_point();
        let scale = self.dpi / 96.0;
        let form = COMPOSITIONFORM {
            dwStyle: CFS_POINT,
            ptCurrentPos: POINT {
                x: (x * scale) as i32,
                y: (y * scale) as i32,
            },
            rcArea: RECT::default(),
        };
        unsafe {
            let himc = ImmGetContext(self.hwnd);
            if himc.is_invalid() {
                return;
            }
            let _ = ImmSetCompositionWindow(himc, &form);
            let _ = ImmReleaseContext(self.hwnd, himc);
        }
    }

    fn handle(&mut self, msg: u32, wparam: WPARAM, lparam: LPARAM) -> Option<LRESULT> {
        let now = self.now();
        match msg {
            WM_WINDOWPOSCHANGING => {
                self.steer_move(lparam);
                None
            }
            WM_ENTERSIZEMOVE => {
                self.user_moving = true;
                None
            }
            WM_EXITSIZEMOVE => {
                self.user_moving = false;
                self.remember_place();
                None
            }
            WM_NCCALCSIZE => {
                if wparam.0 != 0 && unsafe { IsZoomed(self.hwnd).as_bool() } {
                    let params = lparam.0 as *mut NCCALCSIZE_PARAMS;
                    if !params.is_null() {
                        let mut mi = MONITORINFO {
                            cbSize: size_of::<MONITORINFO>() as u32,
                            ..Default::default()
                        };
                        let mon = unsafe { MonitorFromWindow(self.hwnd, MONITOR_DEFAULTTONEAREST) };
                        if unsafe { GetMonitorInfoW(mon, &mut mi).as_bool() } {
                            unsafe {
                                (*params).rgrc[0] = mi.rcWork;
                            }
                        }
                    }
                }
                Some(LRESULT(0))
            }
            WM_NCHITTEST => {
                let sx = (lparam.0 & 0xFFFF) as u16 as i16 as i32;
                let sy = ((lparam.0 >> 16) & 0xFFFF) as u16 as i16 as i32;
                let mut wr = RECT::default();
                unsafe {
                    let _ = GetWindowRect(self.hwnd, &mut wr);
                }
                let px = sx - wr.left;
                let py = sy - wr.top;
                let w = (wr.right - wr.left).max(1);
                let h = (wr.bottom - wr.top).max(1);
                let scale = self.dpi / 96.0;
                let edge = (RESIZE_DIP * scale).round() as i32;
                let maximized = unsafe { IsZoomed(self.hwnd).as_bool() };
                if !maximized {
                    let left = px < edge;
                    let right = px >= w - edge;
                    let top = py < edge;
                    let bottom = py >= h - edge;
                    if top && left {
                        return Some(LRESULT(HTTOPLEFT as isize));
                    }
                    if top && right {
                        return Some(LRESULT(HTTOPRIGHT as isize));
                    }
                    if bottom && left {
                        return Some(LRESULT(HTBOTTOMLEFT as isize));
                    }
                    if bottom && right {
                        return Some(LRESULT(HTBOTTOMRIGHT as isize));
                    }
                    if left {
                        return Some(LRESULT(HTLEFT as isize));
                    }
                    if right {
                        return Some(LRESULT(HTRIGHT as isize));
                    }
                    if top {
                        return Some(LRESULT(HTTOP as isize));
                    }
                    if bottom {
                        return Some(LRESULT(HTBOTTOM as isize));
                    }
                }
                let dip_x = px as f32 * 96.0 / self.dpi;
                let dip_y = py as f32 * 96.0 / self.dpi;
                let dip_w = w as f32 * 96.0 / self.dpi;
                if dip_y < TITLEBAR_DIP && dip_x < dip_w - BUTTONS_DIP {
                    Some(LRESULT(HTCAPTION as isize))
                } else {
                    Some(LRESULT(HTCLIENT as isize))
                }
            }
            WM_GETMINMAXINFO => {
                let mmi = lparam.0 as *mut MINMAXINFO;
                if !mmi.is_null() {
                    let s = self.dpi / 96.0;
                    unsafe {
                        (*mmi).ptMinTrackSize = POINT {
                            x: (700.0 * s) as i32,
                            y: (520.0 * s) as i32,
                        };
                    }
                }
                Some(LRESULT(0))
            }
            WM_SETCURSOR => {
                let hit = (lparam.0 as u32) & 0xFFFF;
                if hit == HTCLIENT {
                    self.apply_cursor();
                    Some(LRESULT(1))
                } else {
                    None
                }
            }
            WM_MOUSEMOVE => {
                let (x, y) = self.dip(lparam);
                self.app.mouse_move(x, y);
                if !self.tracking_mouse {
                    self.tracking_mouse = true;
                    let mut t = TRACKMOUSEEVENT {
                        cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                        dwFlags: TME_LEAVE,
                        hwndTrack: self.hwnd,
                        dwHoverTime: 0,
                    };
                    unsafe {
                        let _ = TrackMouseEvent(&mut t);
                    }
                }
                self.invalidate();
                Some(LRESULT(0))
            }
            WM_MOUSELEAVE => {
                self.tracking_mouse = false;
                self.app.mouse = (-1000.0, -1000.0);
                self.app.hover = Act::None;
                let i = self.app.active;
                if let Some(t) = self.app.tabs.get_mut(i) {
                    t.hover_task = None;
                }
                self.invalidate();
                Some(LRESULT(0))
            }
            WM_LBUTTONDOWN | WM_LBUTTONDBLCLK => {
                let (x, y) = self.dip(lparam);
                let shift = unsafe { GetKeyState(VK_SHIFT.0 as i32) < 0 };
                unsafe {
                    let _ = SetFocus(self.hwnd);
                    SetCapture(self.hwnd);
                }
                self.app.mouse_down(x, y, shift, now);
                self.invalidate();
                Some(LRESULT(0))
            }
            WM_LBUTTONUP => {
                unsafe {
                    ReleaseCapture();
                }
                self.app.mouse_up();
                self.invalidate();
                Some(LRESULT(0))
            }
            WM_RBUTTONDOWN => {
                let (x, y) = self.dip(lparam);
                unsafe {
                    let _ = SetFocus(self.hwnd);
                }
                self.app.right_down(x, y);
                self.invalidate();
                Some(LRESULT(0))
            }
            WM_MOUSEWHEEL => {
                let delta = ((wparam.0 >> 16) as u16 as i16) as f32 / 120.0;
                let mut p = POINT::default();
                unsafe {
                    let _ = GetCursorPos(&mut p);
                    let _ = ScreenToClient(self.hwnd, &mut p);
                }
                let scale = 96.0 / self.dpi.max(1.0);
                self.app.wheel(p.x as f32 * scale, p.y as f32 * scale, delta);
                self.invalidate();
                Some(LRESULT(0))
            }
            WM_KEYDOWN => {
                let vk = wparam.0 as u32;
                let ctrl = unsafe { GetKeyState(VK_CONTROL.0 as i32) < 0 };
                let shift = unsafe { GetKeyState(VK_SHIFT.0 as i32) < 0 };
                self.app.key(vk, ctrl, shift);
                self.invalidate();
                Some(LRESULT(0))
            }
            WM_CHAR => {
                let unit = wparam.0 as u16;
                if (0xD800..0xDC00).contains(&unit) {
                    self.high_surrogate = Some(unit);
                } else if (0xDC00..0xE000).contains(&unit) {
                    if let Some(hi) = self.high_surrogate.take() {
                        let cp = 0x10000
                            + (((hi as u32) - 0xD800) << 10)
                            + ((unit as u32) - 0xDC00);
                        if let Some(c) = char::from_u32(cp) {
                            self.app.char_in(c);
                        }
                    }
                } else {
                    self.high_surrogate = None;
                    if let Some(c) = char::from_u32(unit as u32) {
                        self.app.char_in(c);
                    }
                }
                self.invalidate();
                Some(LRESULT(0))
            }
            WM_UNICHAR => {
                let cp = wparam.0 as u32;
                if cp == 0xFFFF {
                    return Some(LRESULT(1));
                }
                if let Some(c) = char::from_u32(cp) {
                    self.app.char_in(c);
                }
                self.invalidate();
                Some(LRESULT(0))
            }
            WM_SIZE => {
                self.resize();
                self.app.maximized = unsafe { IsZoomed(self.hwnd).as_bool() };
                self.invalidate();
                Some(LRESULT(0))
            }
            WM_GETOBJECT => {
                // Hand UIA the provider built in `uia`: a Document element with
                // TextPattern plus one Button child per toolbar control.
                use windows::Win32::UI::Accessibility::UiaReturnRawElementProvider;
                const UIA_ROOT_OBJECT_ID: isize = -25;
                if lparam.0 == UIA_ROOT_OBJECT_ID {
                    if let Some(provider) = &self.uia_provider {
                        return Some(unsafe {
                            UiaReturnRawElementProvider(self.hwnd, wparam, lparam, provider)
                        });
                    }
                }
                None
            }
            uia::WM_UIA => {
                let index = wparam.0;
                match lparam.0 {
                    uia::UIA_INVOKE => self.app.uia_invoke(index),
                    uia::UIA_FOCUS_BUTTON => self.app.uia_focus(index),
                    uia::UIA_APPLY_SELECTION => self.app.apply_uia_selection(),
                    uia::UIA_FOCUS_DOCUMENT => self.app.focus = crate::app::Focus::Editor,
                    _ => {}
                }
                self.invalidate();
                Some(LRESULT(0))
            }
            WM_IME_STARTCOMPOSITION => {
                self.position_ime();
                Some(LRESULT(0))
            }
            WM_IME_COMPOSITION => {
                let flags = lparam.0 as u32;
                if flags & GCS_RESULTSTR.0 != 0 {
                    if let Some(s) = ime_string(self.hwnd, GCS_RESULTSTR) {
                        self.app.insert_text(&s);
                    }
                } else if flags & GCS_COMPSTR.0 != 0 {
                    // Keep the system composition window pinned to the caret
                    // while the string is being composed.
                    self.position_ime();
                }
                self.invalidate();
                Some(LRESULT(0))
            }
            WM_IME_ENDCOMPOSITION => {
                self.invalidate();
                Some(LRESULT(0))
            }
            WM_IME_CHAR => {
                // The committed string already arrived through
                // WM_IME_COMPOSITION/GCS_RESULTSTR; suppress the per-character
                // duplicate Windows would otherwise turn into WM_CHAR.
                Some(LRESULT(0))
            }
            WM_IME_SETCONTEXT => None,
            WM_DPICHANGED => {
                let dpi = (wparam.0 & 0xFFFF) as u32;
                if dpi > 0 {
                    self.dpi = dpi as f32;
                }
                let rect = lparam.0 as *const RECT;
                if !rect.is_null() {
                    unsafe {
                        let r = *rect;
                        let _ = SetWindowPos(
                            self.hwnd,
                            HWND::default(),
                            r.left,
                            r.top,
                            r.right - r.left,
                            r.bottom - r.top,
                            SWP_NOZORDER | SWP_NOACTIVATE,
                        );
                    }
                }
                self.remember_place();
                self.resize();
                self.invalidate();
                Some(LRESULT(0))
            }
            WM_ERASEBKGND => Some(LRESULT(1)),
            WM_PAINT => {
                let mut ps = PAINTSTRUCT::default();
                unsafe {
                    let _ = BeginPaint(self.hwnd, &mut ps);
                }
                self.paint_now();
                unsafe {
                    let _ = EndPaint(self.hwnd, &ps);
                }
                Some(LRESULT(0))
            }
            WM_TIMER => {
                self.app.tick(now);
                self.invalidate();
                Some(LRESULT(0))
            }
            WM_ACTIVATE => {
                if (wparam.0 & 0xFFFF) as u32 == WA_INACTIVE {
                    self.app.autosave();
                }
                self.invalidate();
                Some(LRESULT(0))
            }
            WM_SETTINGCHANGE | WM_THEMECHANGED => {
                self.invalidate();
                None
            }
            WM_CLOSE => {
                // Never destroy a window while any note could not be persisted.
                if let Err(e) = self.app.flush_all() {
                    self.app.toast(format!("Not closed: {e}"), now);
                    self.invalidate();
                    return Some(LRESULT(0));
                }
                unsafe {
                    let _ = DestroyWindow(self.hwnd);
                }
                Some(LRESULT(0))
            }
            WM_DESTROY => {
                if let Some(p) = &self.uia_provider {
                    unsafe {
                        let _ = UiaDisconnectProvider(p);
                    }
                }
                unsafe {
                    let _ = KillTimer(self.hwnd, TIMER_ID);
                    PostQuitMessage(0);
                }
                Some(LRESULT(0))
            }
            _ => None,
        }
    }
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut Window;
    if !ptr.is_null() {
        if let Some(r) = (*ptr).handle(msg, wparam, lparam) {
            return r;
        }
    }
    DefWindowProcW(hwnd, msg, wparam, lparam)
}

fn dpi_of(hwnd: HWND) -> f32 {
    let d = unsafe { GetDpiForWindow(hwnd) };
    if d == 0 {
        96.0
    } else {
        d as f32
    }
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(Some(0)).collect()
}

/// Read a composition string from the IME attached to the window.
fn ime_string(hwnd: HWND, which: windows::Win32::UI::Input::Ime::IME_COMPOSITION_STRING) -> Option<String> {
    unsafe {
        let himc = ImmGetContext(hwnd);
        if himc.is_invalid() {
            return None;
        }
        let bytes = ImmGetCompositionStringW(himc, which, None, 0);
        let mut out = None;
        if bytes > 0 && bytes % 2 == 0 {
            let mut buf = vec![0u16; bytes as usize / 2];
            let n = ImmGetCompositionStringW(
                himc,
                which,
                Some(buf.as_mut_ptr() as *mut c_void),
                bytes as u32,
            );
            if n > 0 {
                out = Some(String::from_utf16_lossy(&buf[..n as usize / 2]));
            }
        }
        let _ = ImmReleaseContext(hwnd, himc);
        out
    }
}

// --------------------------------------------------------------- DWM appearance

fn setup_backdrop(hwnd: HWND) -> bool {
    unsafe {
        let backdrop = DWMSBT_MAINWINDOW;
        let mica = DwmSetWindowAttribute(
            hwnd,
            DWMWA_SYSTEMBACKDROP_TYPE,
            &backdrop as *const DWM_SYSTEMBACKDROP_TYPE as *const c_void,
            size_of::<DWM_SYSTEMBACKDROP_TYPE>() as u32,
        )
        .is_ok();
        let corner = DWMWCP_ROUND;
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_WINDOW_CORNER_PREFERENCE,
            &corner as *const DWM_WINDOW_CORNER_PREFERENCE as *const c_void,
            size_of::<DWM_WINDOW_CORNER_PREFERENCE>() as u32,
        );
        mica
    }
}

pub fn set_dark(hwnd: HWND, dark: bool) {
    let v: i32 = if dark { 1 } else { 0 };
    unsafe {
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_USE_IMMERSIVE_DARK_MODE,
            &v as *const i32 as *const c_void,
            4,
        );
    }
}

// ---------------------------------------------------------------- window actions

pub fn minimize(hwnd: HWND) {
    unsafe {
        ShowWindow(hwnd, SW_MINIMIZE);
    }
}

pub fn toggle_max(hwnd: HWND) {
    unsafe {
        if IsZoomed(hwnd).as_bool() {
            ShowWindow(hwnd, SW_RESTORE);
        } else {
            ShowWindow(hwnd, SW_MAXIMIZE);
        }
    }
}

pub fn close_window(hwnd: HWND) {
    unsafe {
        let _ = PostMessageW(hwnd, WM_CLOSE, WPARAM(0), LPARAM(0));
    }
}

pub fn set_title(hwnd: HWND, title: &str) {
    let t = wide(title);
    unsafe {
        let _ = SetWindowTextW(hwnd, PCWSTR(t.as_ptr()));
    }
}

/// Delete a note through the shell so it lands in the Recycle Bin instead of
/// being destroyed. Returns an error when the shell refuses or the user
/// cancels, which the caller must not report as success.
pub fn recycle_file(path: &Path) -> Result<(), String> {
    use windows::Win32::UI::Shell::{
        SHFileOperationW, FOF_ALLOWUNDO, FOF_NOCONFIRMATION, FOF_SILENT, FO_DELETE,
        SHFILEOPSTRUCTW,
    };
    let mut from: Vec<u16> = path.as_os_str().encode_wide().collect();
    from.push(0);
    from.push(0);
    let mut op = SHFILEOPSTRUCTW {
        wFunc: FO_DELETE as u32,
        pFrom: PCWSTR(from.as_ptr()),
        fFlags: (FOF_ALLOWUNDO | FOF_NOCONFIRMATION | FOF_SILENT).0 as u16,
        ..Default::default()
    };
    let rc = unsafe { SHFileOperationW(&mut op) };
    if rc != 0 {
        return Err(format!("shell error {rc}"));
    }
    if op.fAnyOperationsAborted.as_bool() {
        return Err("the operation was cancelled".into());
    }
    Ok(())
}

// ------------------------------------------------------------------ clipboard

pub fn clipboard_get(hwnd: HWND) -> Option<String> {
    unsafe {
        if OpenClipboard(hwnd).is_err() {
            return None;
        }
        let mut out = None;
        if IsClipboardFormatAvailable(CF_UNICODETEXT).is_ok() {
            if let Ok(h) = GetClipboardData(CF_UNICODETEXT) {
                let hg = windows::Win32::Foundation::HGLOBAL(h.0);
                let p = GlobalLock(hg) as *const u16;
                if !p.is_null() {
                    // Never scan past the allocation: a clipboard owner may omit
                    // the terminating NUL or publish a block shorter than the
                    // first one. Without this bound the loop is an OOB read.
                    let cap = (GlobalSize(hg) / 2).min(8_000_000);
                    let mut len = 0usize;
                    while len < cap && *p.add(len) != 0 {
                        len += 1;
                    }
                    let slice = std::slice::from_raw_parts(p, len);
                    out = Some(String::from_utf16_lossy(slice));
                    let _ = GlobalUnlock(hg);
                }
            }
        }
        let _ = CloseClipboard();
        out
    }
}

/// Whether the clipboard currently offers text, without opening it.
pub fn clipboard_has_text() -> bool {
    unsafe { IsClipboardFormatAvailable(CF_UNICODETEXT).is_ok() }
}

pub fn clipboard_set(hwnd: HWND, text: &str) {
    let utf16: Vec<u16> = text.encode_utf16().chain(Some(0)).collect();
    let bytes = utf16.len() * 2;
    unsafe {
        let Ok(h) = GlobalAlloc(GMEM_MOVEABLE, bytes) else {
            return;
        };
        let p = GlobalLock(h) as *mut u8;
        if p.is_null() {
            return;
        }
        std::ptr::copy_nonoverlapping(utf16.as_ptr() as *const u8, p, bytes);
        let _ = GlobalUnlock(h);
        if OpenClipboard(hwnd).is_err() {
            return;
        }
        let _ = EmptyClipboard();
        let handle = windows::Win32::Foundation::HANDLE(h.0);
        let _ = SetClipboardData(CF_UNICODETEXT, handle);
        let _ = CloseClipboard();
    }
}

// --------------------------------------------------------------------- printing

pub fn shell_print(path: &Path) {
    let file: Vec<u16> = path.as_os_str().encode_wide().chain(Some(0)).collect();
    let print = wide("print");
    let open = wide("open");
    unsafe {
        let r = ShellExecuteW(
            HWND::default(),
            PCWSTR(print.as_ptr()),
            PCWSTR(file.as_ptr()),
            PCWSTR::null(),
            PCWSTR::null(),
            SW_SHOWNORMAL,
        );
        if r.0 as isize <= 32 {
            let _ = ShellExecuteW(
                HWND::default(),
                PCWSTR(open.as_ptr()),
                PCWSTR(file.as_ptr()),
                PCWSTR::null(),
                PCWSTR::null(),
                SW_SHOWNORMAL,
            );
        }
    }
}

/// Send a finished PDF to one specific printer through the shell.
pub fn print_to(path: &Path, printer: &str) {
    let file: Vec<u16> = path.as_os_str().encode_wide().chain(Some(0)).collect();
    let verb = wide("printto");
    let params = wide(&format!("\"{printer}\""));
    unsafe {
        ShellExecuteW(
            HWND::default(),
            PCWSTR(verb.as_ptr()),
            PCWSTR(file.as_ptr()),
            PCWSTR(params.as_ptr()),
            PCWSTR::null(),
            SW_HIDE,
        );
    }
}

/// Every printer the spooler knows about: local queues plus network links.
pub fn printers() -> Vec<String> {
    use windows::Win32::Graphics::Printing::{
        EnumPrintersW, PRINTER_ENUM_CONNECTIONS, PRINTER_ENUM_LOCAL, PRINTER_INFO_4W,
    };
    let flags = PRINTER_ENUM_LOCAL | PRINTER_ENUM_CONNECTIONS;
    let mut needed = 0u32;
    let mut returned = 0u32;
    unsafe {
        let _ = EnumPrintersW(flags, PCWSTR::null(), 4, None, &mut needed, &mut returned);
    }
    if needed == 0 {
        return Vec::new();
    }
    let mut buf = vec![0u8; needed as usize];
    unsafe {
        let _ = EnumPrintersW(
            flags,
            PCWSTR::null(),
            4,
            Some(&mut buf[..]),
            &mut needed,
            &mut returned,
        );
    }
    let mut out: Vec<String> = Vec::new();
    let arr = buf.as_ptr() as *const PRINTER_INFO_4W;
    for i in 0..returned as usize {
        unsafe {
            let info = &*arr.add(i);
            if !info.pPrinterName.is_null() {
                out.push(info.pPrinterName.to_st