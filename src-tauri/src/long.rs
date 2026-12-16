//! 长截图: the selected area is scrolled with the mouse wheel and captured screen by screen; each
//! new screen is laid under the last where the two overlap. A small bar under the area says what
//! is going on; clicking it or Esc ends early, and it ends by itself at the bottom. Our own bar
//! and frame are left out of the captures (WDA_EXCLUDEFROMCAPTURE).

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};
use windows::core::w;
use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, POINT, RECT, SIZE, WPARAM};
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::Graphics::GdiPlus as gp;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::HiDpi::{SetThreadDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2};
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;

use crate::stitch::{limit, Motion, Stitch};

type Capture = Result<(Vec<u8>, u32, u32, &'static str), &'static str>;

static ACTIVE: AtomicBool = AtomicBool::new(false);
static STOP: AtomicBool = AtomicBool::new(false);
/// Screens taken so far (shown on the bar).
static TAKEN: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

/// Captures `area` (virtual-screen pixels) scrolling down; `done` gets the stitched RGBA picture.
pub fn capture(area: RECT, done: impl FnOnce(Capture) + Send + 'static) {
    let Some(activity) = crate::GATE.start() else { return };
    // Prevent overlapping capture sessions from sharing a stop flag.
    if ACTIVE.swap(true, Ordering::AcqRel) { return done(Err("已有长截图正在进行")); }
    STOP.store(false, Ordering::Relaxed);
    TAKEN.store(1, Ordering::Relaxed);
    let finished = Arc::new(AtomicBool::new(false));
    let ui_finished = finished.clone();
    // The bar (and frame) on a thread of their own, pumping messages.
    let bar = std::sync::mpsc::channel::<isize>();
    std::thread::spawn(move || unsafe { run_bar(area, bar.0, ui_finished) });
    let bar_hwnd = bar.1.recv_timeout(Duration::from_secs(2)).unwrap_or(0);
    std::thread::spawn(move || unsafe {
        let _guard = activity;
        SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let result = scroll_and_stitch(area);
        finished.store(true, Ordering::Relaxed);
        if bar_hwnd != 0 {
            let _ = PostMessageW(Some(HWND(bar_hwnd as *mut _)), WM_CLOSE, WPARAM(0), LPARAM(0));
        }
        done(result);
        ACTIVE.store(false, Ordering::Release);
    });
}

pub(crate) use crate::snip::grab;

fn stopped() -> bool {
    STOP.load(Ordering::Relaxed) || unsafe { GetAsyncKeyState(VK_ESCAPE.0 as i32) < 0 }
}

unsafe fn settle(area: RECT) -> Option<Vec<u32>> {
    let start = Instant::now();
    let mut next = grab(area);
    while !stopped() {
        std::thread::sleep(Duration::from_millis(55));
        let again = grab(area);
        if (again == next && start.elapsed() >= Duration::from_millis(105)) || start.elapsed() >= Duration::from_millis(1200) {
            return Some(again);
        }
        next = again;
    }
    None
}

unsafe fn scroll_and_stitch(area: RECT) -> Capture {
    let (w, h) = ((area.right - area.left) as usize, (area.bottom - area.top) as usize);
    if w < 32 || h < 48 { return Err("选区太小，请扩大滚动区域"); }
    if h > limit(w) { return Err("选区过大，请缩小宽度"); }
    let at = centre(area);
    // Pin the actual child (e.g. Chromium's content view, not its docked
    // DevTools sibling). Moving the physical pointer must never retarget a wheel.
    let child = WindowFromPoint(at);
    let root = GetAncestor(child, GA_ROOT);
    let mut bounds = RECT::default();
    if child.is_invalid() || root.is_invalid() || GetWindowRect(root, &mut bounds).is_err() {
        return Err("未找到滚动窗口");
    }
    let valid = || {
        let mut now = RECT::default();
        WindowFromPoint(at) == child && GetAncestor(child, GA_ROOT) == root
            && GetWindowRect(root, &mut now).is_ok() && now == bounds
    };
    std::thread::sleep(Duration::from_millis(160));
    if !valid() { return Err("选区已被遮挡或目标窗口已改变"); }
    let first = grab(area);
    if first.len() != w * h { return Err("未能读取屏幕"); }
    let mut stitch = Stitch::new(first, w)?;
    let mut recipient = child;
    let mut position = at;
    let mut probe = 0;
    let mut notches = (h / 420).clamp(1, 4);
    let note = loop {
        if stopped() { break ""; }
        if stitch.rows() >= limit(w) { break "已达到长截图尺寸上限，仅保留已截部分"; }
        if !valid() || WindowFromPoint(position) != child {
            break "选区已被遮挡或目标窗口已改变，已停止滚动";
        }
        if PostMessageW(Some(recipient), WM_MOUSEWHEEL, WPARAM(wheel_delta(notches)), LPARAM(wheel_position(position))).is_err() {
            break "目标窗口未接收滚动消息，仅保留已截部分";
        }
        let Some(frame) = settle(area) else { break "" };
        if !valid() { break "目标窗口已改变，已保留之前的内容"; }
        let mut motion = stitch.push(frame);
        if matches!(motion, Ok(Motion::Uncertain | Motion::Still)) {
            // Re-sample before another wheel event. Late rendering must not skip a viewport.
            for _ in 0..6 {
                if stopped() { break; }
                std::thread::sleep(Duration::from_millis(55));
            }
            let Some(retry) = settle(area) else { break "" };
            if !valid() { break "目标窗口已改变，已保留之前的内容"; }
            motion = stitch.push(retry);
        }
        match motion {
            Err(reason) => break reason,
            Ok(Motion::Uncertain) => break "无法确认重叠位置，已保留匹配成功的部分。可缩小选区，避开固定栏或动画再试。",
            Ok(Motion::Still) if stitch.rows() == h => {
                // Try the same point via the parent for applications handling wheel
                // messages there, then a second point on this same vertical line.
                if probe == 0 && child != root {
                    recipient = root;
                    probe = 1;
                } else if probe < 2 {
                    position.y = area.top + (area.bottom - area.top) * 2 / 3;
                    probe = 2;
                } else {
                    break "选区没有滚动，请框选可滚动的正文区域";
                }
            }
            Ok(Motion::Still) => break "",
            Ok(Motion::Moved(d)) => {
                if d * 2 > h { notches = (notches / 2).max(1); }
                TAKEN.fetch_add(1, Ordering::Relaxed);
            }
        }
    };
    let (rgba,w,h) = stitch.finish();
    Ok((rgba,w,h,note))
}

fn centre(area: RECT) -> POINT {
    POINT { x: area.left + (area.right - area.left) / 2, y: area.top + (area.bottom - area.top) / 2 }
}

fn wheel_position(at: POINT) -> isize {
    // WM_MOUSEWHEEL uses signed 16-bit screen coordinates, including negative monitors.
    (at.x as u16 as isize) | ((at.y as u16 as isize) << 16)
}

fn wheel_delta(notches: usize) -> usize {
    ((-120 * notches as i32) as u16 as usize) << 16
}

#[test]
fn selection_drives_wheel_even_on_negative_monitors() {
    let area = RECT { left: -1677, top: -811, right: -1220, bottom: -70 };
    let pt = centre(area);
    let l = wheel_position(pt);
    assert_eq!(l as i16, -1449);
    assert_eq!((l >> 16) as i16, -441);
    assert_eq!((wheel_delta(3) >> 16) as i16, -360);
}

// ---- the bar under the area ----
//
// Acrylic (glass::acrylic), made afresh a few times a second from whatever is
// behind it on the screen (it is left out of screen captures, so a capture shows what is behind).

struct Bar {
    finished: Arc<AtomicBool>,
    /// The glass panel's size and the shadow's room around it, in pixels.
    w: i32,
    h: i32,
    pad: i32,
    scale: f32,
}

thread_local! {
    static BAR: std::cell::RefCell<Option<Bar>> = const { std::cell::RefCell::new(None) };
}

unsafe fn run_bar(area: RECT, tx: std::sync::mpsc::Sender<isize>, finished: Arc<AtomicBool>) {
    SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    let instance = GetModuleHandleW(None).unwrap_or_default();
    let class = WNDCLASSEXW {
        cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
        lpfnWndProc: Some(bar_proc),
        hInstance: instance.into(),
        hCursor: LoadCursorW(None, IDC_HAND).unwrap_or_default(),
        lpszClassName: w!("CatHideLongBar"),
        ..Default::default()
    };
    RegisterClassExW(&class);
    let monitor = MonitorFromPoint(POINT { x: area.left, y: area.bottom }, MONITOR_DEFAULTTONEAREST);
    let (work, s) = crate::glass::monitor_work_area(monitor);
    let (bw, bh, pad) = ((330.0 * s) as i32, (38.0 * s) as i32, (12.0 * s) as i32);
    let mut x = (area.left + area.right) / 2 - bw / 2;
    let gap = (10.0 * s) as i32;
    // A short selection can otherwise put the wheel target on the bar itself.
    let mut y = if area.bottom + gap + bh <= work.bottom {
        area.bottom + gap
    } else if area.top - gap - bh >= work.top {
        area.top - gap - bh
    } else {
        area.bottom - bh - (18.0 * s) as i32
    };
    x = x.clamp(work.left, (work.right - bw).max(work.left));
    y = y.clamp(work.top, (work.bottom - bh).max(work.top));
    BAR.with(|b| *b.borrow_mut() = Some(Bar { finished, w: bw, h: bh, pad, scale: s }));
    let Ok(hwnd) = CreateWindowExW(
        WS_EX_LAYERED | WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
        w!("CatHideLongBar"),
        w!("长截图"),
        WS_POPUP,
        x - pad,
        y - pad,
        bw + pad * 2,
        bh + pad * 2,
        None,
        None,
        Some(instance.into()),
        None,
    ) else {
        let _ = tx.send(0);
        return;
    };
    // Not in our own captures (nor in the grab of what is behind it).
    let _ = SetWindowDisplayAffinity(hwnd, WDA_EXCLUDEFROMCAPTURE);
    render_bar(hwnd);
    SetTimer(Some(hwnd), 1, 150, None);
    let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
    let _ = tx.send(hwnd.0 as isize);
    let mut msg = MSG::default();
    while GetMessageW(&mut msg, None, 0, 0).as_bool() {
        let _ = TranslateMessage(&msg);
        DispatchMessageW(&msg);
    }
    BAR.with(|b| *b.borrow_mut() = None);
}

/// Test builds: shows the bar alone under `area` (nothing scrolls), saves what it drew once to
/// `TEST_OUT`, and closes after a moment.
pub const TEST_OUT: &str = "E:/Projects/CatHide-Windows/.tools/shots/r2/long-bar.png";
static TEST_DUMP: AtomicBool = AtomicBool::new(false);

pub fn test_bar(area: RECT) {
    TEST_DUMP.store(true, Ordering::Relaxed);
    TAKEN.store(3, Ordering::Relaxed);
    let (tx, rx) = std::sync::mpsc::channel::<isize>();
    std::thread::spawn(move || unsafe { run_bar(area, tx, Arc::new(AtomicBool::new(false))) });
    std::thread::spawn(move || {
        let Ok(h) = rx.recv_timeout(Duration::from_secs(2)) else { return };
        std::thread::sleep(Duration::from_millis(1500));
        unsafe {
            let _ = PostMessageW(Some(HWND(h as *mut _)), WM_CLOSE, WPARAM(0), LPARAM(0));
        }
    });
}

/// Makes the glass from what is behind the bar now, draws the shadow and the text, and hands it
/// to the window with per-pixel alpha.
unsafe fn render_bar(hwnd: HWND) {
    let Some((bw, bh, pad, s)) = BAR.with(|b| b.borrow().as_ref().map(|b| (b.w, b.h, b.pad, b.scale))) else { return };
    let dump = TEST_DUMP.swap(false, Ordering::Relaxed);
    let pixels = paint_glass_bar(hwnd, bw, bh, pad, s, &|g, r, dark| {
        let n = TAKEN.load(Ordering::Relaxed);
        let layout = gp::RectF { X: r.left as f32, Y: r.top as f32, Width: (r.right - r.left) as f32, Height: (r.bottom - r.top) as f32 };
        bar_text(g, &format!("长截图 · 已截 {n} 屏　点这里或按 Esc 结束"), layout, layout.Height * 0.36, if dark { 0xF5FFFFFF } else { 0xF01C1C1E }, true);
    });
    if let (true, Some(out)) = (dump, pixels) {
        if let Ok(png) = crate::encode_png((bw + pad * 2) as u32, (bh + pad * 2) as u32, &crate::glass::over_grey(&out)) {
            let _ = std::fs::write(TEST_OUT, png);
        }
    }
}

/// A glass bar window's picture: glass made from what is behind it now, with a soft shadow;
/// `draw` puts the content on it (GDI+ on the premultiplied pixels; the panel's rectangle and
/// whether the theme is dark). Hands it to the layered window and returns the pixels.
pub(crate) unsafe fn paint_glass_bar(hwnd: HWND, bw: i32, bh: i32, pad: i32, s: f32, draw: &dyn Fn(*mut gp::GpGraphics, RECT, bool)) -> Option<Vec<u8>> {
    let mut wr = RECT::default();
    let _ = GetWindowRect(hwnd, &mut wr);
    let (px, py) = (wr.left + pad, wr.top + pad);
    // What is behind, with room for the blur.
    let m = crate::glass::reach(s);
    let back_rect = RECT { left: px - m, top: py - m, right: px + bw + m, bottom: py + bh + m };
    let back: Vec<u8> = grab(back_rect).iter().flat_map(|p| p.to_le_bytes()).collect();
    let (gw, gh) = ((bw + m * 2) as usize, (bh + m * 2) as usize);
    if back.len() != gw * gh * 4 {
        return None;
    }
    let dark = crate::glass::dark();
    let radius = bh as f32 / 2.0;
    let glass = crate::glass::acrylic(&back, gw, gh, m as usize, m as usize, bw as usize, bh as usize, radius, s, dark);
    // The window: the glass with a soft shadow around it.
    let pixels = crate::glass::with_shadow(&glass, bw, bh, pad, radius, s);
    drop(glass);
    let (ww, wh) = (bw + pad * 2, bh + pad * 2);
    let screen = GetDC(None);
    let mem = CreateCompatibleDC(Some(screen));
    let info = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER { biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32, biWidth: ww, biHeight: -wh, biPlanes: 1, biBitCount: 32, biCompression: BI_RGB.0, ..Default::default() },
        ..Default::default()
    };
    let mut bits: *mut core::ffi::c_void = std::ptr::null_mut();
    let mut result = None;
    if let Ok(bmp) = CreateDIBSection(Some(mem), &info, DIB_RGB_COLORS, &mut bits, None, 0) {
        let old = SelectObject(mem, bmp.into());
        let out = std::slice::from_raw_parts_mut(bits as *mut u8, (ww * wh * 4) as usize);
        out.copy_from_slice(&pixels);
        let mut image = std::ptr::null_mut();
        if gp::GdipCreateBitmapFromScan0(ww, wh, ww * 4, 0x000E_200B, Some(bits as *mut u8), &mut image) == gp::Ok {
            let mut g = std::ptr::null_mut();
            gp::GdipGetImageGraphicsContext(image as *mut gp::GpImage, &mut g);
            gp::GdipSetTextRenderingHint(g, gp::TextRenderingHintAntiAliasGridFit);
            gp::GdipSetSmoothingMode(g, gp::SmoothingModeAntiAlias);
            draw(g, RECT { left: pad, top: pad, right: pad + bw, bottom: pad + bh }, dark);
            gp::GdipDeleteGraphics(g);
            gp::GdipDisposeImage(image as *mut gp::GpImage);
        }
        let size = SIZE { cx: ww, cy: wh };
        let src = POINT::default();
        let pos = POINT { x: wr.left, y: wr.top };
        let blend = BLENDFUNCTION { BlendOp: AC_SRC_OVER as u8, BlendFlags: 0, SourceConstantAlpha: 255, AlphaFormat: AC_SRC_ALPHA as u8 };
        let _ = UpdateLayeredWindow(hwnd, Some(screen), Some(&pos), Some(&size), Some(mem), Some(&src), COLORREF(0), Some(&blend), ULW_ALPHA);
        result = Some(out.to_vec());
        SelectObject(mem, old);
        let _ = DeleteObject(bmp.into());
    }
    let _ = DeleteDC(mem);
    ReleaseDC(None, screen);
    result
}

/// One line of text on a glass bar, centred (or left-aligned) and centred vertically.
pub(crate) unsafe fn bar_text(g: *mut gp::GpGraphics, text: &str, layout: gp::RectF, px: f32, argb: u32, centre: bool) {
    let mut family = std::ptr::null_mut();
    gp::GdipCreateFontFamilyFromName(windows::core::w!("Microsoft YaHei UI"), std::ptr::null_mut(), &mut family);
    let mut font = std::ptr::null_mut();
    gp::GdipCreateFont(family, px, 0, gp::UnitPixel, &mut font);
    let mut format = std::ptr::null_mut();
    gp::GdipCreateStringFormat(0x0000_1000, 0, &mut format); // no wrapping
    gp::GdipSetStringFormatAlign(format, if centre { gp::StringAlignmentCenter } else { gp::StringAlignmentNear });
    gp::GdipSetStringFormatLineAlign(format, gp::StringAlignmentCenter);
    gp::GdipSetStringFormatTrimming(format, gp::StringTrimmingEllipsisCharacter);
    let mut brush = std::ptr::null_mut();
    gp::GdipCreateSolidFill(argb, &mut brush);
    let text: Vec<u16> = text.encode_utf16().collect();
    gp::GdipDrawString(g, windows::core::PCWSTR(text.as_ptr()), text.len() as i32, font, &layout, format, brush as *mut gp::GpBrush);
    gp::GdipDeleteBrush(brush as *mut gp::GpBrush);
    gp::GdipDeleteStringFormat(format);
    gp::GdipDeleteFont(font);
    gp::GdipDeleteFontFamily(family);
}

/// A filled capsule (button) on a glass bar.
pub(crate) unsafe fn pill(g: *mut gp::GpGraphics, r: gp::RectF, argb: u32) {
    let d = r.Height;
    let mut path = std::ptr::null_mut();
    gp::GdipCreatePath(gp::FillModeAlternate, &mut path);
    gp::GdipAddPathArc(path, r.X, r.Y, d, d, 90.0, 180.0);
    gp::GdipAddPathArc(path, r.X + r.Width - d, r.Y, d, d, 270.0, 180.0);
    gp::GdipClosePathFigure(path);
    let mut brush = std::ptr::null_mut();
    gp::GdipCreateSolidFill(argb, &mut brush);
    gp::GdipFillPath(g, brush as *mut gp::GpBrush, path);
    gp::GdipDeleteBrush(brush as *mut gp::GpBrush);
    gp::GdipDeletePath(path);
}

unsafe extern "system" fn bar_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_TIMER => {
            // A slow first paint can miss the worker's handle timeout and WM_CLOSE.
            if BAR.with(|b| b.borrow().as_ref().is_some_and(|b| b.finished.load(Ordering::Relaxed))) {
                let _ = DestroyWindow(hwnd);
            } else {
                render_bar(hwnd);
            }
            return LRESULT(0);
        }
        WM_LBUTTONDOWN => {
            STOP.store(true, Ordering::Relaxed);
            return LRESULT(0);
        }
        WM_MOUSEACTIVATE => return LRESULT(MA_NOACTIVATE as isize),
        WM_CLOSE => {
            let _ = DestroyWindow(hwnd);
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
