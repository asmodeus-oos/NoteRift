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
    