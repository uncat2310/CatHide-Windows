//! 贴图: a screenshot pinned on top of everything, where it was taken. Drag to move, wheel to
//! zoom, Ctrl+wheel for see-through, double-click or Esc to close, right-click for a menu
//! (copy, save, original size, close). Each pin is a layered window on a thread of its own.

use std::cell::RefCell;
use std::sync::Arc;
use windows::core::w;
use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, POINT, RECT, SIZE, WPARAM};
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::HiDpi::{SetThreadDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2};
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;

/// What the menu's 复制 / 保存 do with the picture (RGBA, width, height).
pub type Hand = Arc<dyn Fn(&[u8], u32, u32) + Send + Sync>;

struct Pin {
    /// The picture, RGBA.
    rgba: Arc<Vec<u8>>,
    w: i32,
    h: i32,
    zoom: f32,
    alpha: u8,
    copy: Hand,
    save: Hand,
}

thread_local! {
    static PIN: RefCell<Option<Pin>> = const { RefCell::new(None) };
}

const MENU_COPY: usize = 1;
const MENU_SAVE: usize = 2;
const MENU_ACTUAL: usize = 3;
const MENU_CLOSE: usize = 4;

/// Pins `rgba` (`w`×`h`) with its top-left at `at` (virtual-screen pixels).
pub fn show(rgba: Vec<u8>, w: u32, h: u32, at: (i32, i32), copy: Hand, save: Hand) {
    let Some(activity) = crate::GATE.start() else { return };
    std::thread::spawn(move || unsafe {
        let _guard = activity;
        SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let instance = GetModuleHandleW(None).unwrap_or_default();
        let class = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            style: CS_DBLCLKS,
            lpfnWndProc: Some(wndproc),
            hInstance: instance.into(),
            hCursor: LoadCursorW(None, IDC_SIZEALL).unwrap_or_default(),
            lpszClassName: w!("CatHidePin"),
            ..Default::default()
        };
        RegisterClassExW(&class);
        // A picture larger than the screen it lands on starts smaller; kept on that screen.
        let mut info = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
        let _ = GetMonitorInfoW(MonitorFromPoint(POINT { x: at.0 + 20, y: at.1 + 20 }, MONITOR_DEFAULTTONEAREST), &mut info);
        let work = info.rcWork;
        let (ww, wh) = ((work.right - work.left).max(1) as f32, (work.bottom - work.top).max(1) as f32);
        let zoom = (ww * 0.9 / w as f32).min(wh * 0.9 / h as f32).min(1.0);
        let (dw, dh) = ((w as f32 * zoom) as i32, (h as f32 * zoom) as i32);
        let x = at.0.clamp(work.left, (work.right - dw).max(work.left));
        let y = at.1.clamp(work.top, (work.bottom - dh).max(work.top));
        PIN.with(|p| *p.borrow_mut() = Some(Pin { rgba: Arc::new(rgba), w: w as i32, h: h as i32, zoom, alpha: 255, copy, save }));
        let Ok(hwnd) = CreateWindowExW(WS_EX_LAYERED | WS_EX_TOPMOST | WS_EX_TOOLWINDOW, w!("CatHidePin"), w!("猫猫藏藏贴图"), WS_POPUP, x, y, dw.max(8), dh.max(8), None, None, Some(instance.into()), None) else {
            return;
        };
        render(hwnd, None);
        let _ = ShowWindow(hwnd, SW_SHOW);
        let _ = SetForegroundWindow(hwnd);
        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
        PIN.with(|p| *p.borrow_mut() = None);
    });
}

/// Draws the picture at its zoom and see-through into the layered window. `anchor`: a screen
/// point that stays over the same spot of the picture (zooming around the pointer).
unsafe fn render(hwnd: HWND, anchor: Option<(POINT, f32)>) {
    PIN.with(|p| {
        let p = p.borrow();
        let Some(pin) = p.as_ref() else { return };
        let (dw, dh) = (((pin.w as f32 * pin.zoom).round() as i32).max(8), ((pin.h as f32 * pin.zoom).round() as i32).max(8));
        // Large multi-monitor pins can exceed the signed DIB byte range at high zoom.
        if dw.checked_mul(dh).and_then(|n| n.checked_mul(4)).is_none() { return; }
        let mut rect = RECT::default();
        let _ = GetWindowRect(hwnd, &mut rect);
        let mut pos = POINT { x: rect.left, y: rect.top };
        if let Some((a, before)) = anchor {
            // The point under the pointer stays put.
            let k = pin.zoom / before;
            pos = POINT { x: a.x - ((a.x - rect.left) as f32 * k).round() as i32, y: a.y - ((a.y - rect.top) as f32 * k).round() as i32 };
        }
        let screen = GetDC(None);
        let mem = CreateCompatibleDC(Some(screen));
        let info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER { biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32, biWidth: dw, biHeight: -dh, biPlanes: 1, biBitCount: 32, biCompression: BI_RGB.0, ..Default::default() },
            ..Default::default()
        };
        let mut bits: *mut core::ffi::c_void = std::ptr::null_mut();
        let Ok(bmp) = CreateDIBSection(Some(mem), &info, DIB_RGB_COLORS, &mut bits, None, 0) else {
            let _ = DeleteDC(mem);
            ReleaseDC(None, screen);
            return;
        };
        let old = SelectObject(mem, bmp.into());
        let out = std::slice::from_raw_parts_mut(bits as *mut u8, (dw * dh * 4) as usize);
        // Smooth enough scaling: each output pixel averages the source pixels it covers (or picks
        // the nearest when enlarging).
        let (sw, sh) = (pin.w as usize, pin.h as usize);
        for y in 0..dh as usize {
            let (y0, y1) = ((y as f32 / pin.zoom) as usize, (((y + 1) as f32 / pin.zoom).ceil() as usize).clamp(1, sh));
            let y0 = y0.min(sh - 1);
            for x in 0..dw as usize {
                let (x0, x1) = ((x as f32 / pin.zoom) as usize, (((x + 1) as f32 / pin.zoom).ceil() as usize).clamp(1, sw));
                let x0 = x0.min(sw - 1);
                let (mut r, mut g, mut b, mut n) = (0u32, 0u32, 0u32, 0u32);
                for sy in y0..y1.max(y0 + 1) {
                    for sx in x0..x1.max(x0 + 1) {
                        let i = (sy * sw + sx) * 4;
                        r += pin.rgba[i] as u32;
                        g += pin.rgba[i + 1] as u32;
                        b += pin.rgba[i + 2] as u32;
                        n += 1;
                    }
                }
                let o = (y * dw as usize + x) * 4;
                out[o] = (b / n) as u8;
                out[o + 1] = (g / n) as u8;
                out[o + 2] = (r / n) as u8;
                out[o + 3] = 255;
            }
        }
        // A thin accent edge, so the pin reads as a pin over a similar background.
        for x in 0..dw as usize {
            for y in [0usize, dh as usize - 1] {
                let o = (y * dw as usize + x) * 4;
                out[o..o + 4].copy_from_slice(&[255, 132, 10, 255]);
            }
        }
        for y in 0..dh as usize {
            for x in [0usize, dw as usize - 1] {
                let o = (y * dw as usize + x) * 4;
                out[o..o + 4].copy_from_slice(&[255, 132, 10, 255]);
            }
        }
        let size = SIZE { cx: dw, cy: dh };
        let src = POINT::default();
        let blend = BLENDFUNCTION { BlendOp: AC_SRC_OVER as u8, BlendFlags: 0, SourceConstantAlpha: pin.alpha, AlphaFormat: AC_SRC_ALPHA as u8 };
        let _ = UpdateLayeredWindow(hwnd, Some(screen), Some(&pos), Some(&size), Some(mem), Some(&src), COLORREF(0), Some(&blend), ULW_ALPHA);
        SelectObject(mem, old);
        let _ = DeleteObject(bmp.into());
        let _ = DeleteDC(mem);
        ReleaseDC(None, screen);
    });
}

fn with<R>(f: impl FnOnce(&mut Pin) -> R) -> Option<R> {
    PIN.with(|p| p.borrow_mut().as_mut().map(f))
}

/// The pin's menu (glass, as the screenshot toolbar).
pub fn entries() -> Vec<crate::menu::Entry> {
    use crate::menu::Entry::{Item, Separator};
    vec![
        Item { id: MENU_COPY, label: "复制".into(), key: "Ctrl+C".into() },
        Item { id: MENU_SAVE, label: "另存为…".into(), key: "Ctrl+S".into() },
        Item { id: MENU_ACTUAL, label: "原始大小".into(), key: "".into() },
        Separator,
        Item { id: MENU_CLOSE, label: "关闭".into(), key: "Esc".into() },
    ]
}

unsafe fn menu(hwnd: HWND, at: POINT) {
    if let Some(id) = crate::menu::pick(Some(hwnd), at, entries()) {
        command(hwnd, id);
    }
}

unsafe fn command(hwnd: HWND, id: usize) {
    match id {
        MENU_COPY => {
            if let Some((rgba, w, h, copy)) = with(|p| (p.rgba.clone(), p.w as u32, p.h as u32, p.copy.clone())) {
                copy(&rgba, w, h);
            }
        }
        MENU_SAVE => {
            if let Some((rgba, w, h, save)) = with(|p| (p.rgba.clone(), p.w as u32, p.h as u32, p.save.clone())) {
                save(&rgba, w, h);
            }
        }
        MENU_ACTUAL => {
            with(|p| p.zoom = 1.0);
            render(hwnd, None);
        }
        MENU_CLOSE => {
            let _ = DestroyWindow(hwnd);
        }
        _ => {}
    }
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        // The whole picture drags the window.
        WM_NCHITTEST => return LRESULT(HTCAPTION as isize),
        WM_NCLBUTTONDBLCLK => {
            let _ = DestroyWindow(hwnd);
            return LRESULT(0);
        }
        WM_NCRBUTTONUP => {
            let at = POINT { x: (lp.0 & 0xFFFF) as i16 as i32, y: ((lp.0 >> 16) & 0xFFFF) as i16 as i32 };
            menu(hwnd, at);
            return LRESULT(0);
        }
        WM_CONTEXTMENU | WM_NCRBUTTONDOWN => return LRESULT(0),
        WM_MOUSEWHEEL => {
            let delta = ((wp.0 >> 16) & 0xFFFF) as u16 as i16 as i32;
            let ctrl = GetKeyState(VK_CONTROL.0 as i32) < 0;
            let at = POINT { x: (lp.0 & 0xFFFF) as i16 as i32, y: ((lp.0 >> 16) & 0xFFFF) as i16 as i32 };
            if ctrl {
                with(|p| p.alpha = (p.alpha as i32 + delta / 120 * 25).clamp(60, 255) as u8);
                render(hwnd, None);
            } else {
                let before = with(|p| {
                    let before = p.zoom;
                    p.zoom = (p.zoom * if delta > 0 { 1.1 } else { 1.0 / 1.1 }).clamp(0.1, 6.0);
                    before
                });
                if let Some(before) = before {
                    render(hwnd, Some((at, before)));
                }
            }
            return LRESULT(0);
        }
        WM_KEYDOWN => {
            let ctrl = GetKeyState(VK_CONTROL.0 as i32) < 0;
            match VIRTUAL_KEY(wp.0 as u16) {
                VK_ESCAPE => {
                    let _ = DestroyWindow(hwnd);
                }
                VK_C if ctrl => command(hwnd, MENU_COPY),
                VK_S if ctrl => command(hwnd, MENU_SAVE),
                _ => {}
            }
            return LRESULT(0);
        }
        WM_DESTROY => {
            PostQuitMessage(0);
            return LRESULT(0);
        }
        _ => {}
    }
    DefWindowProcW(hwnd, msg, wp, lp)
}
