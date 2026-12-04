//! A right-click menu in the same liquid glass as the screenshot toolbar and the long-capture
//! bar (glass.rs), for the native windows (the pins). Shown with `pick`, which returns once an
//! item is chosen or the menu is dismissed (Esc, a click elsewhere), like TrackPopupMenu.

use std::cell::RefCell;
use windows::core::w;
use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, POINT, RECT, SIZE, WPARAM};
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::Graphics::GdiPlus as gp;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;

/// Not in the windows crate's WindowsAndMessaging module (it lives with the common controls).
const WM_MOUSELEAVE: u32 = 0x02A3;

pub enum Entry {
    Item { id: usize, label: std::borrow::Cow<'static, str>, key: std::borrow::Cow<'static, str> },
    Separator,
}

/// Sizes at 100 % (scaled by the screen's DPI).
const WIDTH: f32 = 210.0;
const ROW: f32 = 34.0;
const SEP: f32 = 9.0;
const INSET: f32 = 6.0;
const RADIUS: f32 = 14.0;
const SHADOW: f32 = 14.0;

struct Menu {
    entries: Vec<Entry>,
    /// Each entry's top and bottom inside the panel.
    rows: Vec<(f32, f32)>,
    hover: Option<usize>,
    picked: Option<usize>,
    done: bool,
    /// The glass with its shadow, made once from what was behind the menu when it opened.
    base: Vec<u8>,
    w: i32,
    h: i32,
    pad: i32,
    scale: f32,
    dark: bool,
    /// Fading in.
    alpha: u8,
}

thread_local! {
    static MENU: RefCell<Option<Menu>> = const { RefCell::new(None) };
}

/// Test builds: the next menu saves what it drew (with the second item under the pointer) and
/// closes by itself.
static TEST_DUMP: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
pub const TEST_OUT: &str = "E:/Projects/CatHide-Windows/.tools/shots/r2/pin-menu.png";
static TEST_FILE: std::sync::Mutex<&'static str> = std::sync::Mutex::new(TEST_OUT);

/// Shows the menu with its top-left at `at` (screen pixels; moved to stay on the screen) and
/// waits: the chosen item's id, or None.
pub unsafe fn pick(owner: Option<HWND>, at: POINT, entries: Vec<Entry>) -> Option<usize> {
    let instance = GetModuleHandleW(None).unwrap_or_default();
    let class = WNDCLASSEXW {
        cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
        lpfnWndProc: Some(proc),
        hInstance: instance.into(),
        hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
        lpszClassName: w!("CatHideGlassMenu"),
        ..Default::default()
    };
    RegisterClassExW(&class);
    let monitor = MonitorFromPoint(at, MONITOR_DEFAULTTONEAREST);
    let mut info = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
    let _ = GetMonitorInfoW(monitor, &mut info);
    let work = info.rcWork;
    let mut dpi = (96u32, 96u32);
    let _ = windows::Win32::UI::HiDpi::GetDpiForMonitor(monitor, windows::Win32::UI::HiDpi::MDT_EFFECTIVE_DPI, &mut dpi.0, &mut dpi.1);
    let s = dpi.0 as f32 / 96.0;
    let mut rows = Vec::with_capacity(entries.len());
    let mut y = INSET * s;
    for e in &entries {
        let h = if matches!(e, Entry::Separator) { SEP } else { ROW } * s;
        rows.push((y, y + h));
        y += h;
    }
    let (w, h, pad) = ((WIDTH * s) as i32, (y + INSET * s) as i32, (SHADOW * s) as i32);
    // On the screen: flipped to the left / above the pointer when there is no room.
    let mut x = if at.x + w > work.right { at.x - w } else { at.x };
    let mut top = if at.y + h > work.bottom { at.y - h } else { at.y };
    x = x.clamp(work.left, (work.right - w).max(work.left));
    top = top.clamp(work.top, (work.bottom - h).max(work.top));
    // The glass, from what is behind it now (with room for the blur and the bending rim).
    let m = (30.0 * s) as i32;
    let back: Vec<u8> = crate::long::grab(RECT { left: x - m, top: top - m, right: x + w + m, bottom: top + h + m }).iter().flat_map(|p| p.to_le_bytes()).collect();
    let (gw, gh) = ((w + m * 2) as usize, (h + m * 2) as usize);
    if back.len() != gw * gh * 4 {
        return None;
    }
    let dark = crate::glass::dark();
    let glass = crate::glass::panel(&back, gw, gh, m as usize, m as usize, w as usize, h as usize, RADIUS * s, s, dark, 0.5);
    let base = crate::glass::with_shadow(&glass, w, h, pad, RADIUS * s, s);
    let test = TEST_DUMP.swap(false, std::sync::atomic::Ordering::Relaxed);
    let hover = test.then_some(1);
    MENU.with(|c| *c.borrow_mut() = Some(Menu { entries, rows, hover, picked: None, done: false, base, w, h, pad, scale: s, dark, alpha: if test { 255 } else { 0 } }));
    let Ok(hwnd) = CreateWindowExW(WS_EX_LAYERED | WS_EX_TOPMOST | WS_EX_TOOLWINDOW, w!("CatHideGlassMenu"), w!("菜单"), WS_POPUP, x - pad, top - pad, w + pad * 2, h + pad * 2, owner, None, Some(instance.into()), None) else {
        MENU.with(|c| *c.borrow_mut() = None);
        return None;
    };
    render(hwnd, test);
    let _ = ShowWindow(hwnd, SW_SHOW);
    let _ = SetForegroundWindow(hwnd);
    let _ = SetTimer(Some(hwnd), 1, 15, None);
    if test {
        let _ = SetTimer(Some(hwnd), 2, 1500, None);
    }
    // Its own message loop until it is done (a quit on the way is passed on).
    let mut msg = MSG::default();
    while !MENU.with(|c| c.borrow().as_ref().is_none_or(|m| m.done)) {
        if !GetMessageW(&mut msg, None, 0, 0).as_bool() {
            PostQuitMessage(msg.wParam.0 as i32);
            break;
        }
        let _ = TranslateMessage(&msg);
        DispatchMessageW(&msg);
    }
    let picked = MENU.with(|c| c.borrow_mut().take().and_then(|m| m.picked));
    let _ = DestroyWindow(hwnd);
    picked
}

/// The glass, the hovered row and the text, into the layered window.
unsafe fn render(hwnd: HWND, dump: bool) {
    MENU.with(|c| {
        let c = c.borrow();
        let Some(m) = c.as_ref() else { return };
        let (ww, wh) = (m.w + m.pad * 2, m.h + m.pad * 2);
        let screen = GetDC(None);
        let mem = CreateCompatibleDC(Some(screen));
        let info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER { biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32, biWidth: ww, biHeight: -wh, biPlanes: 1, biBitCount: 32, biCompression: BI_RGB.0, ..Default::default() },
            ..Default::default()
        };
        let mut bits: *mut core::ffi::c_void = std::ptr::null_mut();
        if let Ok(bmp) = CreateDIBSection(Some(mem), &info, DIB_RGB_COLORS, &mut bits, None, 0) {
            let old = SelectObject(mem, bmp.into());
            let out = std::slice::from_raw_parts_mut(bits as *mut u8, (ww * wh * 4) as usize);
            out.copy_from_slice(&m.base);
            draw(m, bits as *mut u8, ww, wh);
            if dump {
                if let Ok(png) = crate::encode_png(ww as u32, wh as u32, &crate::glass::over_grey(out)) {
                    let _ = std::fs::write(*TEST_FILE.lock().unwrap(), png);
                }
            }
            let mut wr = RECT::default();
            let _ = GetWindowRect(hwnd, &mut wr);
            let (size, src, pos) = (SIZE { cx: ww, cy: wh }, POINT::default(), POINT { x: wr.left, y: wr.top });
            let blend = BLENDFUNCTION { BlendOp: AC_SRC_OVER as u8, BlendFlags: 0, SourceConstantAlpha: m.alpha, AlphaFormat: AC_SRC_ALPHA as u8 };
            let _ = UpdateLayeredWindow(hwnd, Some(screen), Some(&pos), Some(&size), Some(mem), Some(&src), COLORREF(0), Some(&blend), ULW_ALPHA);
            SelectObject(mem, old);
            let _ = DeleteObject(bmp.into());
        }
        let _ = DeleteDC(mem);
        ReleaseDC(None, screen);
    });
}

/// The hovered row's highlight, the labels and their shortcuts (GDI+ onto premultiplied pixels).
unsafe fn draw(m: &Menu, bits: *mut u8, w: i32, h: i32) {
    let mut bmp = std::ptr::null_mut();
    if gp::GdipCreateBitmapFromScan0(w, h, w * 4, 0x000E_200B, Some(bits), &mut bmp) != gp::Ok {
        return;
    }
    let mut g = std::ptr::null_mut();
    gp::GdipGetImageGraphicsContext(bmp as *mut gp::GpImage, &mut g);
    gp::GdipSetSmoothingMode(g, gp::SmoothingModeAntiAlias);
    gp::GdipSetTextRenderingHint(g, gp::TextRenderingHintAntiAliasGridFit);
    let (s, left, right) = (m.scale, m.pad as f32 + INSET * m.scale, (m.pad + m.w) as f32 - INSET * m.scale);
    let top = m.pad as f32;
    let fill = |l: f32, t: f32, r: f32, b: f32, radius: f32, argb: u32| {
        let path = crate::snip::round_path(l, t, r, b, radius);
        let mut brush = std::ptr::null_mut();
        gp::GdipCreateSolidFill(argb, &mut brush);
        gp::GdipFillPath(g, brush as *mut gp::GpBrush, path);
        gp::GdipDeleteBrush(brush as *mut gp::GpBrush);
        gp::GdipDeletePath(path);
    };
    let mut family = std::ptr::null_mut();
    let face: Vec<u16> = "Microsoft YaHei UI".encode_utf16().chain([0]).collect();
    gp::GdipCreateFontFamilyFromName(windows::core::PCWSTR(face.as_ptr()), std::ptr::null_mut(), &mut family);
    let mut font = std::ptr::null_mut();
    gp::GdipCreateFont(family, 13.5 * s, 0, gp::UnitPixel, &mut font);
    let mut small = std::ptr::null_mut();
    gp::GdipCreateFont(family, 12.0 * s, 0, gp::UnitPixel, &mut small);
    let (mut near, mut far) = (std::ptr::null_mut(), std::ptr::null_mut());
    gp::GdipCreateStringFormat(0, 0, &mut near);
    gp::GdipSetStringFormatLineAlign(near, gp::StringAlignmentCenter);
    gp::GdipCreateStringFormat(0, 0, &mut far);
    gp::GdipSetStringFormatAlign(far, gp::StringAlignmentFar);
    gp::GdipSetStringFormatLineAlign(far, gp::StringAlignmentCenter);
    let (mut ink, mut dim) = (std::ptr::null_mut(), std::ptr::null_mut());
    gp::GdipCreateSolidFill(if m.dark { 0xF5FF_FFFF } else { 0xF01C_1C1E }, &mut ink);
    gp::GdipCreateSolidFill(if m.dark { 0x8CFF_FFFF } else { 0x8A1C_1C1E }, &mut dim);
    for (i, (e, &(t, b))) in m.entries.iter().zip(&m.rows).enumerate() {
        let (t, b) = (top + t, top + b);
        match e {
            Entry::Separator => {
                let y = ((t + b) / 2.0).round();
                fill(left + 8.0 * s, y - 0.5 * s, right - 8.0 * s, y + 0.5 * s, 0.0, if m.dark { 0x24FF_FFFF } else { 0x1E00_0000 });
            }
            Entry::Item { label, key, .. } => {
                if m.hover == Some(i) {
                    fill(left, t + 1.0 * s, right, b - 1.0 * s, 8.0 * s, if m.dark { 0x26FF_FFFF } else { 0x1A00_0000 });
                }
                let text = |str: &str, f: *mut gp::GpFont, fmt: *mut gp::GpStringFormat, brush: *mut gp::GpSolidFill| {
                    let t16: Vec<u16> = str.encode_utf16().collect();
                    let layout = gp::RectF { X: left + 12.0 * s, Y: t, Width: right - left - 24.0 * s, Height: b - t };
                    gp::GdipDrawString(g, windows::core::PCWSTR(t16.as_ptr()), t16.len() as i32, f, &layout, fmt, brush as *mut gp::GpBrush);
                };
                text(label.as_ref(), font, near, ink);
                if !key.is_empty() {
                    text(key.as_ref(), small, far, dim);
                }
            }
        }
    }
    gp::GdipDeleteBrush(ink as *mut gp::GpBrush);
    gp::GdipDeleteBrush(dim as *mut gp::GpBrush);
    gp::GdipDeleteStringFormat(near);
    gp::GdipDeleteStringFormat(far);
    gp::GdipDeleteFont(font);
    gp::GdipDeleteFont(small);
    gp::GdipDeleteFontFamily(family);
    gp::GdipDeleteGraphics(g);
    gp::GdipDisposeImage(bmp as *mut gp::GpImage);
}

/// The item under a point of the window, if any.
fn item_at(m: &Menu, x: i32, y: i32) -> Option<usize> {
    let (px, py) = ((x - m.pad) as f32, (y - m.pad) as f32);
    if px < 0.0 || px >= m.w as f32 {
        return None;
    }
    m.rows.iter().position(|&(t, b)| py >= t && py < b).filter(|&i| matches!(m.entries[i], Entry::Item { .. }))
}

/// Moves the highlight to the next item up or down (keyboard).
fn step(m: &mut Menu, down: bool) {
    let n = m.entries.len();
    let mut i = m.hover.unwrap_or(if down { n - 1 } else { 0 });
    for _ in 0..n {
        i = if down { (i + 1) % n } else { (i + n - 1) % n };
        if matches!(m.entries[i], Entry::Item { .. }) {
            m.hover = Some(i);
            return;
        }
    }
}

fn finish(pick: bool) {
    MENU.with(|c| {
        if let Some(m) = c.borrow_mut().as_mut() {
            if pick {
                m.picked = m.hover.and_then(|i| match m.entries[i] {
                    Entry::Item { id, .. } => Some(id),
                    Entry::Separator => None,
                });
            }
            m.done = true;
        }
    });
}

unsafe extern "system" fn proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    let point = || ((lp.0 & 0xFFFF) as i16 as i32, ((lp.0 >> 16) & 0xFFFF) as i16 as i32);
    match msg {
        WM_MOUSEMOVE => {
            let (x, y) = point();
            let changed = MENU.with(|c| {
                c.borrow_mut().as_mut().is_some_and(|m| {
                    let now = item_at(m, x, y);
                    std::mem::replace(&mut m.hover, now) != now
                })
            });
            let mut track = TRACKMOUSEEVENT { cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: hwnd, dwHoverTime: 0 };
            let _ = TrackMouseEvent(&mut track);
            if changed {
                render(hwnd, false);
            }
            return LRESULT(0);
        }
        WM_MOUSELEAVE => {
            MENU.with(|c| c.borrow_mut().as_mut().map(|m| m.hover = None));
            render(hwnd, false);
            return LRESULT(0);
        }
        WM_LBUTTONUP | WM_RBUTTONUP => {
            let (x, y) = point();
            let on_item = MENU.with(|c| c.borrow().as_ref().and_then(|m| item_at(m, x, y))).is_some();
            if on_item {
                finish(true);
            }
            return LRESULT(0);
        }
        WM_KEYDOWN => {
            match VIRTUAL_KEY(wp.0 as u16) {
                VK_ESCAPE => finish(false),
                VK_RETURN | VK_SPACE => finish(true),
                k @ (VK_UP | VK_DOWN) => {
                    MENU.with(|c| c.borrow_mut().as_mut().map(|m| step(m, k == VK_DOWN)));
                    render(hwnd, false);
                }
                _ => {}
            }
            return LRESULT(0);
        }
        // A click anywhere else (another window, the pin itself) closes it.
        WM_ACTIVATE if (wp.0 & 0xFFFF) as u32 == WA_INACTIVE => {
            finish(false);
            return LRESULT(0);
        }
        WM_TIMER if wp.0 == 1 => {
            let more = MENU.with(|c| {
                c.borrow_mut().as_mut().is_some_and(|m| {
                    m.alpha = m.alpha.saturating_add(64);
                    m.alpha < 255
                })
            });
            render(hwnd, false);
            if !more {
                let _ = KillTimer(Some(hwnd), 1);
            }
            return LRESULT(0);
        }
        WM_TIMER if wp.0 == 2 => {
            finish(false);
            return LRESULT(0);
        }
        WM_MOUSEACTIVATE => return LRESULT(MA_ACTIVATE as isize),
        _ => {}
    }
    DefWindowProcW(hwnd, msg, wp, lp)
}

/// Test builds: `entries` (the pin's menu when None) in the middle of the screen, saved to `out`
/// and closed by itself.
pub fn test(entries: Option<Vec<Entry>>, out: &'static str) {
    *TEST_FILE.lock().unwrap() = out;
    TEST_DUMP.store(true, std::sync::atomic::Ordering::Relaxed);
    std::thread::spawn(|| unsafe {
        let _ = windows::Win32::UI::HiDpi::SetThreadDpiAwarenessContext(windows::Win32::UI::HiDpi::DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let (w, h) = (GetSystemMetrics(SM_CXSCREEN), GetSystemMetrics(SM_CYSCREEN));
        pick(None, POINT { x: w / 2, y: h / 2 - 100 }, entries.unwrap_or_else(crate::pin::entries));
    });
}
