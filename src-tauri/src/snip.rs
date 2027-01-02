//! Screenshot overlay: a global hotkey freezes the whole desktop,
//! the user drags a region (or clicks a window), marks it up (画笔 / 箭头 / 打码 / 橡皮擦), then
//! copies, saves or sends it to the editor. The two command bars use Windows Composition on
//! Windows 11. The independent capture surface is also the software fallback for older machines.

use std::cell::RefCell;
use std::sync::atomic::{AtomicBool, AtomicIsize, AtomicU32, Ordering};

use crate::elevate::{WM_HELPER_HOTKEY, WM_HELPER_QUIT, WM_HELPER_READY, WM_HELPER_REG, WM_HELPER_SET};

mod arrows;
mod colors;
mod composition;
mod line_bar;
mod masks;
use crate::ink::MaskEffect;
use masks::{draw_marks, MaskSources};
use arrows::{Arrow, Gesture};
mod displays;
use displays::{collect_monitor, Screen};
use windows::core::{w, BOOL, PCWSTR};
use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, POINT, RECT, SIZE, WPARAM};
use windows::Win32::Graphics::Dwm::{DwmGetWindowAttribute, DWMWA_CLOAKED, DWMWA_EXTENDED_FRAME_BOUNDS};
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::Graphics::GdiPlus as gp;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::GetCurrentThreadId;
use windows::Win32::UI::HiDpi::{GetDpiForMonitor, SetThreadDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, MDT_EFFECTIVE_DPI};
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;

/// What the user chose for the selected area.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Action {
    Copy,
    Save,
    Edit,
    /// 识别文字: the text in a popup, editable.
    Text,
    /// 贴图: the shot pinned on the screen where it was.
    Pin,
    /// 长截图: the selected area scrolled and stitched (only the bounds matter).
    Long,
    /// 录屏: the selected area recorded to a video (only `origin` and the size matter).
    Record,
}

/// A mark handed to the editor, in the captured image's pixels (top-left origin), so it stays
/// editable there.
#[derive(serde::Serialize, Clone)]
pub struct PixelMark {
    /// "pen", "arrow", "blur", "mosaic", "solid" or "eraser" (wipes what was drawn before it, like a real eraser).
    pub kind: &'static str,
    pub points: Vec<[f32; 2]>,
    /// Stroke diameter in output pixels, independent of display scaling.
    pub width: f32,
}

/// The chosen region, RGBA, top row first. For `Edit` the pixels are the clean capture and the
/// marks travel separately; otherwise the marks are already burned in and `marks` is empty.
pub struct Shot {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
    pub marks: Vec<PixelMark>,
    /// Where its top-left corner was on the screen (virtual-screen pixels).
    pub origin: (i32, i32),
    /// 录屏 only: the window picked with a click (the selection is exactly that window), so only
    /// that window is recorded, wherever it moves and whatever covers it.
    pub window: Option<isize>,
}

const WM_APP_SNIP: u32 = WM_APP + 1;
const WM_APP_HOTKEY: u32 = WM_APP + 2;
/// A 原位翻译 job reported progress.
const WM_APP_INPLACE: u32 = WM_APP + 5;
const WM_APP_MASK: u32 = WM_APP + 7;
/// Register / change the 划词翻译 hotkey (id 2) on the hotkey thread.
const WM_APP_HOTKEY2: u32 = WM_APP + 4;
/// Stop using the administrator hotkey helper (see elevate.rs) and hold the hotkeys here again.
const WM_APP_HELPER_OFF: u32 = WM_APP + 6;
static THREAD: AtomicU32 = AtomicU32::new(0);
/// The administrator hotkey helper's window while it holds the hotkeys (0: they are held here).
static HELPER: AtomicIsize = AtomicIsize::new(0);
/// The hotkeys as last set (`elevate::pack`), for handing them to the helper and back.
static KEYS: [AtomicU32; 2] = [AtomicU32::new(0), AtomicU32::new(0)];
/// Checks now and then that the helper is still there.
const HELPER_TIMER: usize = 99;
static HOTKEY: AtomicBool = AtomicBool::new(false);
static HOTKEY2: AtomicBool = AtomicBool::new(false);
/// What the 划词翻译 hotkey does (set once at start); run on a thread of its own.
static SELECTION: std::sync::OnceLock<Box<dyn Fn() + Send + Sync>> = std::sync::OnceLock::new();

/// Whether the 划词翻译 hotkey is registered.
pub fn selection_hotkey_registered() -> bool {
    HOTKEY2.load(Ordering::Relaxed)
}

/// Sets what the 划词翻译 hotkey does (once).
pub fn on_selection_hotkey(f: impl Fn() + Send + Sync + 'static) {
    let _ = SELECTION.set(Box::new(f));
}

/// Changes the 划词翻译 hotkey (`vk` 0 = none); true when Windows accepted it.
pub fn set_selection_hotkey(mods: u32, vk: u32) -> bool {
    change_hotkey(WM_APP_HOTKEY2, mods, vk) && selection_hotkey_registered()
}

fn change_hotkey(message: u32, mods: u32, vk: u32) -> bool {
    let t = THREAD.load(Ordering::Relaxed);
    if t == 0 {
        return false;
    }
    let before = DONE.load(Ordering::Relaxed);
    unsafe {
        if PostThreadMessageW(t, message, WPARAM(mods as usize), LPARAM(vk as isize)).is_err() {
            return false;
        }
    }
    for _ in 0..100 {
        if DONE.load(Ordering::Relaxed) != before {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    DONE.load(Ordering::Relaxed) != before
}

/// Bumped by the hotkey thread after each (re)registration, so `set_hotkey` can wait for it.
static DONE: AtomicU32 = AtomicU32::new(0);

/// Whether the current hotkey is registered (another program may own the combination).
pub fn hotkey_registered() -> bool {
    HOTKEY.load(Ordering::Relaxed)
}

/// Hotkey `id` (1 screenshot, 2 划词翻译) as `KEYS` has it, here or by the helper. Modifier
/// bits as RegisterHotKey takes them: 1 Alt, 2 Ctrl, 4 Shift, 8 Win. Returns whether it is
/// registered (false while the helper is still answering).
unsafe fn register(id: i32) -> Option<bool> {
    let packed = KEYS[id as usize - 1].load(Ordering::Relaxed);
    let helper = HELPER.load(Ordering::Relaxed);
    if helper != 0 {
        let h = HWND(helper as *mut _);
        if IsWindow(Some(h)).as_bool() && PostMessageW(Some(h), WM_HELPER_SET, WPARAM(id as usize), LPARAM(packed as isize)).is_ok() {
            return None; // it answers with WM_HELPER_REG
        }
        HELPER.store(0, Ordering::Relaxed);
        return Some(take_back());
    }
    let _ = UnregisterHotKey(None, id);
    let (mods, vk) = (packed >> 16, packed & 0xffff);
    let ok = vk != 0 && RegisterHotKey(None, id, HOT_KEY_MODIFIERS(mods) | MOD_NOREPEAT, vk).is_ok();
    status(id).store(ok, Ordering::Relaxed);
    Some(ok)
}

fn status(id: i32) -> &'static AtomicBool {
    if id == 2 { &HOTKEY2 } else { &HOTKEY }
}

/// The helper is gone or turned off: both hotkeys are held here again. Returns the screenshot one.
unsafe fn take_back() -> bool {
    let _ = register(2);
    register(1).unwrap_or(false)
}

/// Messages from the administrator hotkey helper, on the hotkey thread (also while the overlay
/// is up). True when `msg` was one.
unsafe fn helper_message(msg: &MSG) -> bool {
    match msg.message {
        WM_HELPER_READY => {
            let h = HWND(msg.lParam.0 as *mut _);
            if crate::elevate::same_exe(h) {
                // Let go of the hotkeys so the helper can take them.
                let _ = UnregisterHotKey(None, 1);
                let _ = UnregisterHotKey(None, 2);
                HELPER.store(h.0 as isize, Ordering::Relaxed);
                let _ = register(1);
                let _ = register(2);
            }
            true
        }
        WM_HELPER_REG => {
            if matches!(msg.wParam.0, 1 | 2) && HELPER.load(Ordering::Relaxed) != 0 {
                status(msg.wParam.0 as i32).store(msg.lParam.0 != 0, Ordering::Relaxed);
                DONE.fetch_add(1, Ordering::Relaxed);
            }
            true
        }
        WM_APP_HELPER_OFF => {
            let helper = HELPER.swap(0, Ordering::Relaxed);
            if helper != 0 {
                let _ = PostMessageW(Some(HWND(helper as *mut _)), WM_HELPER_QUIT, WPARAM(0), LPARAM(0));
                // Give it a moment to let go of the keys.
                std::thread::sleep(std::time::Duration::from_millis(150));
            }
            take_back();
            DONE.fetch_add(1, Ordering::Relaxed);
            true
        }
        WM_TIMER if msg.wParam.0 == HELPER_TIMER => {
            let helper = HELPER.load(Ordering::Relaxed);
            if helper != 0 && !IsWindow(Some(HWND(helper as *mut _))).as_bool() {
                HELPER.store(0, Ordering::Relaxed);
                take_back();
            }
            true
        }
        _ => false,
    }
}

/// Whether the administrator hotkey helper holds the hotkeys now.
pub fn helper_active() -> bool {
    HELPER.load(Ordering::Relaxed) != 0
}

/// Stops using the administrator hotkey helper.
pub fn helper_off() {
    change_hotkey(WM_APP_HELPER_OFF, 0, 0);
}

/// Starts the screenshot thread with the hotkey (`vk` 0 = none). `handler` runs on that thread
/// after each finished capture, with the window that was in front before it.
pub fn start(mods: u32, vk: u32, handler: impl Fn(Action, Shot, HWND) + Send + 'static) -> bool {
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || unsafe {
        SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let mut msg = MSG::default();
        let _ = PeekMessageW(&mut msg, None, 0, 0, PM_NOREMOVE); // create the message queue
        THREAD.store(GetCurrentThreadId(), Ordering::Relaxed);
        let mut token = 0usize;
        let input = gp::GdiplusStartupInput { GdiplusVersion: 1, ..Default::default() };
        let _ = gp::GdiplusStartup(&mut token, &input, std::ptr::null_mut());
        // Where the administrator hotkey helper finds this thread (see elevate.rs).
        if let Ok(instance) = GetModuleHandleW(None) {
            let class = WNDCLASSEXW { cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32, lpfnWndProc: Some(crate::elevate::plain_proc), hInstance: instance.into(), lpszClassName: crate::elevate::SINK_CLASS, ..Default::default() };
            RegisterClassExW(&class);
            if let Ok(sink) = CreateWindowExW(WINDOW_EX_STYLE(0), crate::elevate::SINK_CLASS, PCWSTR::null(), WINDOW_STYLE(0), 0, 0, 0, 0, Some(HWND_MESSAGE), None, Some(instance.into()), None) {
                // The helper runs as administrator; these come from it.
                for m in [WM_HELPER_READY, WM_HELPER_HOTKEY, WM_HELPER_REG] {
                    let _ = ChangeWindowMessageFilterEx(sink, m, MSGFLT_ALLOW, None);
                }
                SetTimer(Some(sink), HELPER_TIMER, 3000, None);
            }
        }
        KEYS[0].store(crate::elevate::pack(mods, vk), Ordering::Relaxed);
        let ok = register(1).unwrap_or(false);
        let _ = tx.send(ok);
        while GetMessageW(&mut msg, None, 0, 0).0 > 0 {
            if msg.message == WM_HELPER_HOTKEY {
                msg.message = WM_HOTKEY; // pressed while the helper holds the keys
            }
            if helper_message(&msg) {
                continue;
            }
            match msg.message {
                WM_HOTKEY if msg.wParam.0 == 2 => {
                    if SELECTION.get().is_some() {
                        let Some(activity) = crate::GATE.start() else { continue };
                        std::thread::spawn(move || { let _guard = activity; (SELECTION.get().unwrap())(); });
                    }
                }
                WM_APP_HOTKEY2 => {
                    KEYS[1].store(crate::elevate::pack(msg.wParam.0 as u32, msg.lParam.0 as u32), Ordering::Relaxed);
                    if register(2).is_some() {
                        DONE.fetch_add(1, Ordering::Relaxed);
                    }
                }
                WM_HOTKEY | WM_APP_SNIP => {
                    let Some(_guard) = crate::GATE.start() else { continue };
                    let previous = GetForegroundWindow();
                    match run_overlay() {
                        Some((action, shot)) => handler(action, shot, previous),
                        None => give_back_focus(previous),
                    }
                }
                WM_APP_HOTKEY => {
                    KEYS[0].store(crate::elevate::pack(msg.wParam.0 as u32, msg.lParam.0 as u32), Ordering::Relaxed);
                    if register(1).is_some() {
                        DONE.fetch_add(1, Ordering::Relaxed);
                    }
                }
                _ => { DispatchMessageW(&msg); }
            }
        }
    });
    rx.recv().unwrap_or(false)
}

/// The app that was in front before the capture gets focus back, so Ctrl+V works right away.
pub fn give_back_focus(previous: HWND) {
    if !previous.is_invalid() {
        unsafe {
            let _ = SetForegroundWindow(previous);
        }
    }
}

/// Changes the hotkey (`vk` 0 = none); true when Windows accepted it.
pub fn set_hotkey(mods: u32, vk: u32) -> bool {
    change_hotkey(WM_APP_HOTKEY, mods, vk) && hotkey_registered()
}

/// Opens the overlay as if the hotkey was pressed (tray menu).
/// Test builds only: the next overlay selects a rectangle in the middle by itself, saves a strip
/// around its toolbar to `TEST_OUT` (nothing else of the screen), and closes again.
static TEST_AUTO: AtomicBool = AtomicBool::new(false);
pub const TEST_OUT: &str = "snip-toolbar.png";
const TEST_TIMER: usize = 7;

pub fn test_auto() {
    TEST_AUTO.store(true, Ordering::Relaxed);
}

/// Test builds: like `test_auto`, but shows a finished 原位翻译 status (no text is read or sent)
/// and saves its language picker at rest, then while its bead is dragged (the lens).
static TEST_PICKER: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(0);
pub const TEST_PICKER_OUT: [&str; 2] = ["snip-picker-rest.png", "snip-picker-drag.png"];

pub fn test_picker() {
    TEST_PICKER.store(1, Ordering::Relaxed);
    TEST_AUTO.store(true, Ordering::Relaxed);
}

pub fn trigger() -> bool {
    let t = THREAD.load(Ordering::Relaxed);
    t != 0 && unsafe { PostThreadMessageW(t, WM_APP_SNIP, WPARAM(0), LPARAM(0)).is_ok() }
}

// ---------------------------------------------------------------------------------------------
// Marks

/// Blur strength of the translated text backgrounds, in points.
const BLUR_SIGMA: f32 = 9.0;
/// Mark colour (#FF3B30) as ARGB.
const INK: u32 = 0xFFFF3B30;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Tool {
    #[default]
    Pen,
    Arrow,
    Mask,
    Eraser,
}

#[derive(Clone, Copy, PartialEq, Debug)]
struct P {
    x: f32,
    y: f32,
}

impl P {
    fn of(p: POINT) -> P {
        P { x: p.x as f32, y: p.y as f32 }
    }
    fn dist(self, o: P) -> f32 {
        (self.x - o.x).hypot(self.y - o.y)
    }
}

enum Mark {
    Pen(Vec<P>, f32),
    Arrow(Arrow),
    Mask(Vec<P>, f32, MaskEffect),
    /// Eraser path: wipes the pixels of earlier marks it passes over, back to the screenshot.
    Erase(Vec<P>, f32),
}

fn dist_to_segment(p: P, a: P, b: P) -> f32 {
    let (dx, dy) = (b.x - a.x, b.y - a.y);
    let len2 = dx * dx + dy * dy;
    if len2 <= 0.0 {
        return p.dist(a);
    }
    let t = (((p.x - a.x) * dx + (p.y - a.y) * dy) / len2).clamp(0.0, 1.0);
    p.dist(P { x: a.x + t * dx, y: a.y + t * dy })
}

/// The endpoints of a fast drag may both miss a stroke even though the
/// segment crosses it. Test the swept paths, including a single click.
fn paths_touch(a: &[P], b: &[P], reach: f32) -> bool {
    let segments = |pts: &[P]| pts.len().saturating_sub(1).max(1);
    if a.is_empty() || b.is_empty() { return false; }
    let side = |a: P, b: P, p: P| (b.x - a.x) * (p.y - a.y) - (b.y - a.y) * (p.x - a.x);
    (0..segments(a)).any(|i| {
        let (p, q) = (a[i], a[(i + 1).min(a.len() - 1)]);
        let (x0, x1) = (p.x.min(q.x) - reach, p.x.max(q.x) + reach);
        let (y0, y1) = (p.y.min(q.y) - reach, p.y.max(q.y) + reach);
        (0..segments(b)).any(|j| {
            let (r, s) = (b[j], b[(j + 1).min(b.len() - 1)]);
            if r.x.min(s.x) > x1 || r.x.max(s.x) < x0 || r.y.min(s.y) > y1 || r.y.max(s.y) < y0 { return false; }
            (side(p, q, r) * side(p, q, s) < 0. && side(r, s, p) * side(r, s, q) < 0.)
                || dist_to_segment(p, r, s) <= reach || dist_to_segment(q, r, s) <= reach
                || dist_to_segment(r, p, q) <= reach || dist_to_segment(s, p, q) <= reach
        })
    })
}

// ---------------------------------------------------------------------------------------------
/// Pump an independent native tool window until WM_QUIT or an error.
pub(crate) unsafe fn window_loop() {
    let mut msg = MSG::default();
    while GetMessageW(&mut msg, None, 0, 0).0 > 0 {
        let _ = TranslateMessage(&msg);
        DispatchMessageW(&msg);
    }
}

// Surfaces

pub(crate) struct Surface {
    dc: HDC,
    bmp: HBITMAP,
    old: HGDIOBJ,
    bits: *mut u8,
    w: i32,
    h: i32,
}

impl Surface {
    pub(crate) unsafe fn new(w: i32, h: i32) -> Option<Surface> {
        if w <= 0 || h <= 0 { return None; }
        w.checked_mul(h)?.checked_mul(4)?;
        let bmi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: w,
                biHeight: -h,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let dc = CreateCompatibleDC(None);
        if dc.is_invalid() { return None; }
        let mut bits = std::ptr::null_mut();
        let Ok(bmp) = CreateDIBSection(Some(dc), &bmi, DIB_RGB_COLORS, &mut bits, None, 0) else {
            let _ = DeleteDC(dc);
            return None;
        };
        let old = SelectObject(dc, bmp.into());
        if old.is_invalid() || bits.is_null() {
            let _ = DeleteDC(dc);
            let _ = DeleteObject(bmp.into());
            return None;
        }
        Some(Surface { dc, bmp, old, bits: bits as *mut u8, w, h })
    }

    pub(crate) unsafe fn capture(area: RECT) -> Option<Surface> {
        let src = Self::new(area.right - area.left, area.bottom - area.top)?;
        let screen = GetDC(None);
        if screen.is_invalid() { return None; }
        let copied = BitBlt(src.dc, 0, 0, src.w, src.h, Some(screen), area.left, area.top, SRCCOPY | CAPTUREBLT);
        ReleaseDC(None, screen);
        copied.ok()?;
        GdiFlush().ok().ok()?;
        Some(src)
    }

    /// Composite a premultiplied BGRA surface without copying it out of the DIB.
    pub(crate) unsafe fn present(&self, hwnd: HWND, pos: POINT, alpha: u8) {
        let size = SIZE { cx: self.w, cy: self.h };
        let blend = BLENDFUNCTION { BlendOp: AC_SRC_OVER as u8, BlendFlags: 0, SourceConstantAlpha: alpha, AlphaFormat: AC_SRC_ALPHA as u8 };
        let _ = UpdateLayeredWindow(hwnd, None, Some(&pos), Some(&size), Some(self.dc), Some(&POINT::default()), COLORREF(0), Some(&blend), ULW_ALPHA);
    }

    pub(crate) unsafe fn draw(&mut self, draw: impl FnOnce(*mut gp::GpGraphics)) {
        let mut image = std::ptr::null_mut();
        if gp::GdipCreateBitmapFromScan0(self.w, self.h, self.w * 4, 0x000E_200B, Some(self.bits), &mut image) != gp::Ok { return; }
        let mut g = std::ptr::null_mut();
        if gp::GdipGetImageGraphicsContext(image as *mut gp::GpImage, &mut g) == gp::Ok {
            gp::GdipSetTextRenderingHint(g, gp::TextRenderingHintAntiAliasGridFit);
            gp::GdipSetSmoothingMode(g, gp::SmoothingModeAntiAlias);
            draw(g);
            gp::GdipDeleteGraphics(g);
        }
        gp::GdipDisposeImage(image as *mut gp::GpImage);
    }

    /// Only re-tint what was painted last frame, excluding the area about to be
    /// replaced with the selection. This saves one full virtual desktop bitmap.
    unsafe fn restore_background(&mut self, src: &Surface, dirty: RECT, shown: Option<RECT>) {
        let _ = GdiFlush();
        let Some(r) = shown.filter(|r| intersects(&dirty, r)) else {
            self.dim_from(src,dirty);
            return;
        };
        let top = dirty.top.max(r.top);
        let bottom = dirty.bottom.min(r.bottom);
        if top > dirty.top { self.dim_from(src, RECT { bottom: top, ..dirty }); }
        if bottom < dirty.bottom { self.dim_from(src, RECT { top: bottom, ..dirty }); }
        if dirty.left < r.left { self.dim_from(src, RECT { top, bottom, right: r.left, ..dirty }); }
        if dirty.right > r.right { self.dim_from(src, RECT { top, bottom, left: r.right, ..dirty }); }
    }

    /// Black at 42%.
    unsafe fn dim_from(&mut self, source: &Surface, rect: RECT) {
        let stride = self.w as usize * 4;
        let input = source.pixels();
        let output = self.pixels_mut();
        for y in rect.top..rect.bottom {
            let start = y as usize * stride + rect.left as usize * 4;
            let end = start + (rect.right - rect.left) as usize * 4;
            for (o, i) in output[start..end].iter_mut().zip(&input[start..end]) {
                *o = ((*i as u32 * 148) >> 8) as u8;
            }
        }
    }

    pub(crate) unsafe fn pixels(&self) -> &[u8] {
        std::slice::from_raw_parts(self.bits, (self.w * self.h * 4) as usize)
    }

    pub(crate) unsafe fn pixels_mut(&mut self) -> &mut [u8] {
        std::slice::from_raw_parts_mut(self.bits, (self.w * self.h * 4) as usize)
    }
}

/// Scrolling captures retain whole frames after the DIB is released.
pub(crate) unsafe fn grab(area: RECT) -> Vec<u32> {
    let Some(src) = Surface::capture(area) else { return Vec::new() };
    src.pixels().as_chunks::<4>().0.iter().copied().map(u32::from_le_bytes).collect()
}

impl Drop for Surface {
    fn drop(&mut self) {
        unsafe {
            SelectObject(self.dc, self.old);
            let _ = DeleteObject(self.bmp.into());
            let _ = DeleteDC(self.dc);
        }
    }
}

/// Approximate the editor's Gaussian at half resolution. GDI HALFTONE can
/// sample one corner of a 2x2 cell, leaving an obvious pattern in fine text.
unsafe fn blurred(src: &Surface, sigma: f32) -> Option<Surface> {
    let (sw, sh) = (src.w as usize, src.h as usize);
    let (w, h) = (sw.div_ceil(2), sh.div_ceil(2));
    let input = src.pixels().as_chunks::<4>().0;
    let mut half = vec![0u8; 4 * w * h];
    for (y, row) in half.chunks_exact_mut(w * 4).enumerate() {
        let a = 2 * y * sw;
        let b = (2 * y + 1).min(sh - 1) * sw;
        for (x, p) in row.as_chunks_mut::<4>().0.iter_mut().enumerate() {
            let l = 2 * x;
            let r = (l + 1).min(sw - 1);
            *p = average4(input[a+l], input[a+r], input[b+l], input[b+r]);
        }
    }
    // A box with radius r has variance r(r+1)/3. Mix adjacent
    // radii to approximate the requested sigma instead of rounding it up.
    let variance = (sigma * 0.5).powi(2);
    let lower = ((variance + 0.25).sqrt() - 0.5).max(0.) as usize;
    let extra = ((variance - (lower*(lower+1)) as f32) * 1.5 / (lower+1) as f32).round() as usize;
    let mut line = vec![0u8; w.max(h) * 4];
    let mut col = vec![0u8; h * 4];
    for pass in 0..3 {
        let radius = lower + usize::from(pass < extra);
        for row in half.chunks_exact_mut(w * 4) {
            box_pass(row, w, radius, &mut line);
        }
        for x in 0..w {
            for y in 0..h {
                col[y * 4..y * 4 + 4].copy_from_slice(&half[(y * w + x) * 4..(y * w + x) * 4 + 4]);
            }
            box_pass(&mut col, h, radius, &mut line);
            for y in 0..h {
                half[(y * w + x) * 4..(y * w + x) * 4 + 4].copy_from_slice(&col[y * 4..y * 4 + 4]);
            }
        }
    }
    // Linear upsampling with texel centres at (2x+1, 2y+1).
    let pixels = half.as_chunks::<4>().0;
    let mut out = Surface::new(src.w, src.h)?;
    let near = |x:usize, n:usize| if x&1 == 0 { (x/2).saturating_sub(1) } else { (x/2+1).min(n-1) };
    for (y,row) in out.pixels_mut().as_chunks_mut::<4>().0.chunks_exact_mut(sw).enumerate() {
        let a = y/2*w;
        let b = near(y,h)*w;
        for (x,p) in row.iter_mut().enumerate() {
            let l = x/2;
            let r = near(x,w);
            *p = std::array::from_fn(|i| {
                let sum = 9*u16::from(pixels[a+l][i]) + 3*u16::from(pixels[a+r][i])
                    + 3*u16::from(pixels[b+l][i]) + u16::from(pixels[b+r][i]);
                ((sum+8)/16) as u8
            });
        }
    }
    Some(out)
}

fn average4(a:[u8;4],b:[u8;4],c:[u8;4],d:[u8;4]) -> [u8;4] {
    std::array::from_fn(|i| {
        let sum = u16::from(a[i]) + u16::from(b[i]) + u16::from(c[i]) + u16::from(d[i]);
        ((sum+2)/4) as u8
    })
}

/// One running-average box pass over `n` BGRA pixels (edges clamped).
fn box_pass(data: &mut [u8], n: usize, r: usize, tmp: &mut [u8]) {
    let stride = 4;
    let tmp = &mut tmp[..n * stride];
    tmp.copy_from_slice(&data[..n * stride]);
    let at = |i: isize| (i.clamp(0, n as isize - 1) as usize) * stride;
    let width = (2 * r + 1) as u32;
    for c in 0..3 {
        let mut sum: u32 = (-(r as isize)..=r as isize).map(|i| tmp[at(i) + c] as u32).sum();
        for i in 0..n {
            data[i * stride + c] = ((sum + width / 2) / width) as u8;
            sum += tmp[at(i as isize + r as isize + 1) + c] as u32;
            sum -= tmp[at(i as isize - r as isize) + c] as u32;
        }
    }
}

// ---------------------------------------------------------------------------------------------
// GDI+ helpers

struct Gfx(*mut gp::GpGraphics);

impl Gfx {
    unsafe fn new(dc: HDC) -> Gfx {
        let mut g = std::ptr::null_mut();
        gp::GdipCreateFromHDC(dc, &mut g);
        Self::setup(g)
    }

    unsafe fn setup(g: *mut gp::GpGraphics) -> Gfx {
        gp::GdipSetSmoothingMode(g, gp::SmoothingModeAntiAlias);
        gp::GdipSetPixelOffsetMode(g, gp::PixelOffsetModeHalf);
        Gfx(g)
    }

    unsafe fn clip(&self, r: RECT) {
        gp::GdipSetClipRectI(self.0, r.left, r.top, r.right - r.left, r.bottom - r.top, gp::CombineModeReplace);
    }

    unsafe fn translate(&self, dx: f32, dy: f32) {
        gp::GdipTranslateWorldTransform(self.0, dx, dy, gp::MatrixOrderPrepend);
    }

    unsafe fn rect_outline(&self, l: f32, t: f32, r: f32, b: f32, argb: u32, width: f32) {
        let mut pen = std::ptr::null_mut();
        gp::GdipCreatePen1(argb, width, gp::UnitPixel, &mut pen);
        gp::GdipDrawRectangle(self.0, pen, l, t, r - l, b - t);
        gp::GdipDeletePen(pen);
    }
}

/// One set of icons and control metrics for composition and software rendering.
trait ToolShapes {
    const LAYERED_HOVER: bool;
    unsafe fn lines(&self, pts: &[P], argb: u32, width: f32);
    unsafe fn polygon(&self, pts: &[P], argb: u32);
    unsafe fn ellipse(&self, c: P, r: f32, fill: u32, stroke: Option<(u32, f32)>);
    unsafe fn round_rect(&self, r: RECT, radius: f32, fill: u32, stroke: Option<(u32, f32)>);
}

impl ToolShapes for Gfx {
    const LAYERED_HOVER: bool = false;

    unsafe fn lines(&self, pts: &[P], argb: u32, width: f32) {
        if pts.is_empty() {
            return;
        }
        let mut pen = std::ptr::null_mut();
        gp::GdipCreatePen1(argb, width, gp::UnitPixel, &mut pen);
        gp::GdipSetPenStartCap(pen, gp::LineCapRound);
        gp::GdipSetPenEndCap(pen, gp::LineCapRound);
        gp::GdipSetPenLineJoin(pen, gp::LineJoinRound);
        let mut v: Vec<gp::PointF> = pts.iter().map(|p| gp::PointF { X: p.x, Y: p.y }).collect();
        if v.len() == 1 {
            // A click leaves a dot.
            v.push(gp::PointF { X: v[0].X + 0.01, Y: v[0].Y });
        }
        gp::GdipDrawLines(self.0, pen, v.as_ptr(), v.len() as i32);
        gp::GdipDeletePen(pen);
    }

    unsafe fn polygon(&self, pts: &[P], argb: u32) {
        let mut brush = std::ptr::null_mut();
        gp::GdipCreateSolidFill(argb, &mut brush);
        let v: Vec<gp::PointF> = pts.iter().map(|p| gp::PointF { X: p.x, Y: p.y }).collect();
        gp::GdipFillPolygon(self.0, brush as *mut gp::GpBrush, v.as_ptr(), v.len() as i32, gp::FillModeAlternate);
        gp::GdipDeleteBrush(brush as *mut gp::GpBrush);
    }

    unsafe fn ellipse(&self, c: P, r: f32, fill: u32, stroke: Option<(u32, f32)>) {
        let mut brush = std::ptr::null_mut();
        gp::GdipCreateSolidFill(fill, &mut brush);
        gp::GdipFillEllipse(self.0, brush as *mut gp::GpBrush, c.x - r, c.y - r, r * 2.0, r * 2.0);
        gp::GdipDeleteBrush(brush as *mut gp::GpBrush);
        if let Some((argb, width)) = stroke {
            let mut pen = std::ptr::null_mut();
            gp::GdipCreatePen1(argb, width, gp::UnitPixel, &mut pen);
            gp::GdipDrawEllipse(self.0, pen, c.x - r, c.y - r, r * 2.0, r * 2.0);
            gp::GdipDeletePen(pen);
        }
    }

    unsafe fn round_rect(&self, r: RECT, radius: f32, fill: u32, stroke: Option<(u32, f32)>) {
        let path = round_path(r.left as f32, r.top as f32, r.right as f32, r.bottom as f32, radius);
        let mut brush = std::ptr::null_mut();
        gp::GdipCreateSolidFill(fill, &mut brush);
        gp::GdipFillPath(self.0, brush as *mut gp::GpBrush, path);
        gp::GdipDeleteBrush(brush as *mut gp::GpBrush);
        if let Some((argb, width)) = stroke {
            let mut pen = std::ptr::null_mut();
            gp::GdipCreatePen1(argb, width, gp::UnitPixel, &mut pen);
            gp::GdipDrawPath(self.0, pen, path);
            gp::GdipDeletePen(pen);
        }
        gp::GdipDeletePath(path);
    }
}

impl Gfx {
    /// The soft shadow a floating glass panel casts (drawn before its backdrop).
    unsafe fn glass_shadow(&self, r: RECT, radius: f32, scale: f32) {
        for (grow, dy, alpha) in [(6.0, 6.0, 0x10u32), (3.0, 3.0, 0x18), (1.0, 1.0, 0x22)] {
            let g = grow * scale;
            let rr = RECT { left: r.left - g as i32, top: r.top - g as i32 + (dy * scale) as i32, right: r.right + g as i32, bottom: r.bottom + g as i32 + (dy * scale) as i32 };
            self.round_rect(rr, radius + g, alpha << 24, None);
        }
    }

}

/// A rounded rectangle as a new GDI+ path (the caller deletes it).
pub(crate) unsafe fn round_path(l: f32, t: f32, r: f32, b: f32, radius: f32) -> *mut gp::GpPath {
    let d = (radius * 2.0).min(r - l).min(b - t).max(0.01);
    let mut path = std::ptr::null_mut();
    gp::GdipCreatePath(gp::FillModeAlternate, &mut path);
    gp::GdipAddPathArc(path, l, t, d, d, 180.0, 90.0);
    gp::GdipAddPathArc(path, r - d, t, d, d, 270.0, 90.0);
    gp::GdipAddPathArc(path, r - d, b - d, d, d, 0.0, 90.0);
    gp::GdipAddPathArc(path, l, b - d, d, d, 90.0, 90.0);
    gp::GdipClosePathFigure(path);
    path
}

impl Drop for Gfx {
    fn drop(&mut self) {
        unsafe {
            gp::GdipDeleteGraphics(self.0);
        }
    }
}

unsafe fn round_caps(pen: *mut gp::GpPen) {
    gp::GdipSetPenStartCap(pen, gp::LineCapRound);
    gp::GdipSetPenEndCap(pen, gp::LineCapRound);
    gp::GdipSetPenLineJoin(pen, gp::LineJoinRound);
}

unsafe fn stroke_path(g: &Gfx, pen: *mut gp::GpPen, pts: &[P]) -> bool {
    let mut v: Vec<gp::PointF> = pts.iter().map(|p| gp::PointF { X: p.x, Y: p.y }).collect();
    if v.len() == 1 {
        v.push(gp::PointF { X: v[0].X + 0.01, Y: v[0].Y });
    }
    !v.is_empty() && gp::GdipDrawLines(g.0, pen, v.as_ptr(), v.len() as i32) == gp::Ok
}

// ---------------------------------------------------------------------------------------------
// Toolbar

#[derive(Clone, Copy, PartialEq, Eq)]
enum Item {
    Tool(Tool),
    Mask,
    Palette,
    Undo,
    Save,
    Edit,
    Cancel,
    Copy,
    Ocr,
    Translate,
    Pin,
    Long,
    Record,
}

/// The overlay's own keys, one letter or digit each (设置 → 截图与划词): 识别文字, 翻译, 贴图,
/// 长截图, 录屏, 精修, 自动打码, 取色 — virtual-key codes, which for A–Z and 0–9 are the upper-case characters.
pub const KEY_DEFAULTS: [u16; 8] = [b'O' as u16, b'T' as u16, b'P' as u16, b'L' as u16, b'R' as u16, b'E' as u16, b'A' as u16, b'C' as u16];
const K_OCR: usize = 0;
const K_TRANSLATE: usize = 1;
const K_PIN: usize = 2;
const K_LONG: usize = 3;
const K_RECORD: usize = 4;
const K_EDIT: usize = 5;
const K_MASK: usize = 6;
const K_COLOR: usize = 7;
static OVERLAY_KEYS: std::sync::Mutex<[u16; 8]> = std::sync::Mutex::new(KEY_DEFAULTS);

pub fn set_keys(keys: [u16; 8]) {
    *OVERLAY_KEYS.lock().unwrap() = keys;
}

fn keys() -> [u16; 8] {
    *OVERLAY_KEYS.lock().unwrap()
}

/// Which of the overlay's own keys a toolbar button has.
fn key_of(item: Item) -> Option<usize> {
    match item {
        Item::Palette => Some(K_COLOR),
        Item::Mask => Some(K_MASK),
        Item::Ocr => Some(K_OCR),
        Item::Translate => Some(K_TRANSLATE),
        Item::Pin => Some(K_PIN),
        Item::Long => Some(K_LONG),
        Item::Record => Some(K_RECORD),
        Item::Edit => Some(K_EDIT),
        _ => None,
    }
}

/// A button's tooltip with the key chosen in 设置 in place of the default one.
fn tip_text(item: Item, tip: &str) -> String {
    if let Item::Tool(t) = item {
        let key = match t { Tool::Pen => 'B', Tool::Arrow => 'V', Tool::Mask => 'M', Tool::Eraser => 'X' };
        return if keys().contains(&(key as u16)) { tip.to_owned() } else { format!("{tip} ({key})") };
    }
    let Some(k) = key_of(item) else { return tip.to_string() };
    let code = keys()[k];
    let suffix = if code == 0 { String::new() } else { format!(" ({})", code as u8 as char) };
    if item == Item::Record && crate::record::active() {
        return format!("结束录屏{suffix}");
    }
    tip.replacen(&format!(" ({})", KEY_DEFAULTS[k] as u8 as char), &suffix, 1)
}

/// 画笔 箭头 模糊 橡皮擦 | 撤销 | 自动打码 识别文字 翻译 取色 贴图 长截图 录屏 保存 精修 | ✕ ✓ — None is a separator.
/// Icons are Segoe Fluent Icons / MDL2 code points.
const SLOTS: [Option<(Item, u16, &str)>; 19] = [
    Some((Item::Tool(Tool::Pen), 0xE70F, "画笔 · 滚轮调粗细")),
    Some((Item::Tool(Tool::Arrow), 0xE8AD, "箭头 · 滚轮调粗细 · Shift 切换弧度")),
    Some((Item::Tool(Tool::Mask), 0xEB42, "打码笔")),
    Some((Item::Tool(Tool::Eraser), 0xE75C, "橡皮擦")),
    None,
    Some((Item::Undo, 0xE7A7, "撤销 (Ctrl+Z)")),
    None,
    Some((Item::Mask, 0, "自动打码 (A) · Enter 复制")), // Custom vector, see paint_redact_icon.
    Some((Item::Ocr, 0xE8C1, "识别文字 (O)")),
    Some((Item::Translate, 0xF2B7, "原位翻译 (T)")),
    Some((Item::Palette, 0xE790, "取色 (C)")),
    Some((Item::Pin, 0xE718, "贴图 (P)")),
    Some((Item::Long, 0xEC8F, "长截图 (L)")),
    Some((Item::Record, 0xE714, "录屏 (R)")),
    Some((Item::Save, 0xE74E, "保存 (Ctrl+S)")),
    Some((Item::Edit, 0xE9E9, "精修 (E)")),
    None,
    Some((Item::Cancel, 0xE711, "取消 (Esc)")),
    Some((Item::Copy, 0xE8FB, "复制到剪贴板 (Enter 或双击)")),
];

// ---------------------------------------------------------------------------------------------
// 原位翻译 (T): each paragraph's translation painted over it inside the selection, in the colours
// around it (layout in inplace.rs); copied / saved pictures include it.

enum InPlaceStatus {
    Reading,
    Translating,
    Waiting,
    Done { target: &'static str },
    Failed(String),
}

impl InPlaceStatus {
    fn permits(&self, action: Action) -> bool {
        // A recording and a long capture use only the bounds, never the draft pixels.
        matches!(action, Action::Long | Action::Record) || matches!(self, Self::Done { .. })
    }

    fn retry(&self) -> bool {
        matches!(self, Self::Failed(_))
    }
}

struct InPlaceShot {
    // Each live request owns its channel. Closing the overlay discards late responses.
    inbox: Option<std::sync::mpsc::Receiver<InPlaceMsg>>,
    /// The selection it was made for; another selection drops it.
    sel: RECT,
    status: InPlaceStatus,
    blocks: Vec<crate::inplace::Block>,
    translated: Vec<Option<String>>,
    fits: Vec<Option<crate::inplace::Fit>>,
}

enum InPlaceMsg {
    Blocks(Vec<crate::inplace::Block>),
    Partial(Vec<Option<String>>),
    Done(Result<(Vec<Option<String>>, &'static str), String>),
}

/// The face to write a language in ("简体中文", "英语", "日语", "韩语").
fn face_for(target: &str) -> &'static str {
    match target {
        "英语" => "Segoe UI",
        "日语" => "Yu Gothic UI",
        "韩语" => "Malgun Gothic",
        _ => "Microsoft YaHei UI",
    }
}

/// The face for the language the translation is going into, before the answer says.
fn face_now(picked: Option<&str>) -> &'static str {
    match picked.unwrap_or("zh") {
        "en" => "Segoe UI",
        "ja" => "Yu Gothic UI",
        "ko" => "Malgun Gothic",
        _ => "Microsoft YaHei UI",
    }
}

unsafe fn face_font(size: f32, face: &str, bold: bool) -> HFONT {
    let name: Vec<u16> = face.encode_utf16().chain([0]).collect();
    CreateFontW(-(size.round().max(1.0) as i32), 0, 0, 0, if bold { 700 } else { 400 }, 0, 0, 0, DEFAULT_CHARSET, OUT_DEFAULT_PRECIS, CLIP_DEFAULT_PRECIS, CLEARTYPE_QUALITY, 0, PCWSTR(name.as_ptr()))
}

/// Paints the translations: all the backgrounds (the picture with the text erased, or a card),
/// then all the text (a background never hides a neighbour's words). (`ox`, `oy`): where the
/// picture's (0, 0) is on `dc`; `origin`: the selection's top-left on the screen copy, for
/// frosted cards cut from `blur`.
unsafe fn draw_inplace(dc: HDC, ox: i32, oy: i32, ip: &InPlaceShot, face: &str, blur: Option<&Surface>, origin: (i32, i32)) {
    let items: Vec<(&crate::inplace::Fit, &crate::inplace::Block)> = ip.fits.iter().zip(&ip.blocks).filter_map(|(f, b)| f.as_ref().map(|f| (f, b))).collect();
    if items.is_empty() {
        return;
    }
    let card = |f: &crate::inplace::Fit| RECT {
        left: ox + f.x.round() as i32,
        top: oy + f.y.round() as i32,
        right: ox + (f.x + f.w).round() as i32,
        bottom: oy + (f.y + f.h).round() as i32,
    };
    for (_, b) in &items {
        if let Some(p) = &b.patch {
            // Converted to the DIB channel order once when the block was built.
            let info = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER { biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32, biWidth: p.w, biHeight: -p.h, biPlanes: 1, biBitCount: 32, biCompression: BI_RGB.0, ..Default::default() },
                ..Default::default()
            };
            let _ = SetDIBitsToDevice(
                dc,
                ox + p.x,
                oy + p.y,
                p.w as u32,
                p.h as u32,
                0,
                0,
                0,
                p.h as u32,
                p.rgba.as_ptr() as *const _,
                &info,
                DIB_RGB_COLORS,
            );
        }
        if !b.paper.is_empty() {
            let brush = CreateSolidBrush(rgb(b.bg[0], b.bg[1], b.bg[2]));
            for row in &b.paper {
                let a = row.area;
                let r = RECT {
                    left: ox + a.x as i32,
                    top: oy + a.y as i32,
                    right: ox + (a.x + a.w) as i32,
                    bottom: oy + (a.y + a.h) as i32,
                };
                FillRect(dc, &r, brush);
            }
            let _ = DeleteObject(brush.into());
        }
    }
    if let Some(blur) = blur {
        for (f, b) in &items {
            if b.busy && b.patch.is_none() {
                let r = card(f);
                let _ = BitBlt(dc, r.left, r.top, r.right - r.left, r.bottom - r.top, Some(blur.dc), origin.0 + r.left - ox, origin.1 + r.top - oy, SRCCOPY);
            }
        }
    }
    {
        let g = Gfx::new(dc);
        for (f, b) in &items {
            if b.patch.is_some() || !b.paper.is_empty() {
                continue;
            }
            let [r0, g0, b0] = b.bg;
            let alpha: u32 = if b.busy { 0xB8 } else { 0xFF };
            let argb = alpha << 24 | (r0 as u32) << 16 | (g0 as u32) << 8 | b0 as u32;
            let radius = if b.busy { (f.h / 2.0).min(b.row_h * 0.18) } else { 2.0 };
            g.round_rect(card(f), radius, argb, None);
        }
    }
    SetBkMode(dc, TRANSPARENT);
    for (f, b) in &items {
        let font = face_font(f.size, face, b.bold);
        let old = SelectObject(dc, font.into());
        let mut tm = TEXTMETRICW::default();
        let _ = GetTextMetricsW(dc, &mut tm);
        SetTextColor(dc, rgb(b.fg[0], b.fg[1], b.fg[2]));
        for (k, line) in f.lines.iter().enumerate() {
            let y = oy as f32 + f.line_y[k] - tm.tmHeight as f32 / 2.0;
            let text = wide(line);
            let left = ox + f.line_x[k].round() as i32;
            let _ = TextOutW(dc, left, y.round() as i32, &text);
            if f.rows {
                if let Some(rule) = b.paper.get(k).and_then(|r| r.underline) {
                    let mut size = SIZE::default();
                    let _ = GetTextExtentPoint32W(dc, &text, &mut size);
                    let top = oy + rule.y as i32;
                    let brush = CreateSolidBrush(rgb(b.fg[0], b.fg[1], b.fg[2]));
                    FillRect(dc, &RECT { left, top, right: left + size.cx, bottom: top + rule.h as i32 }, brush);
                    let _ = DeleteObject(brush.into());
                }
            }
        }
        SelectObject(dc, old);
        let _ = DeleteObject(font.into());
    }
}

/// The paragraphs of a picture as 原位翻译 draws them: where, how big, the picture there with
/// the text taken out, and how the text looked (colours, bold, centred).
fn blocks_of(rgba: &[u8], w: u32, h: u32, paras: &[crate::translate::Paragraph]) -> Vec<crate::inplace::Block> {
    paras
        .iter()
        .map(|p| {
            let (bg, fg, busy) = crate::translate::colours_of(rgba, w, h, &p.rect, p.row_h);
            let mut look = crate::erase::look(rgba, w, h, &p.rect, &p.lines, p.row_h, bg, fg);
            if let Some(pt) = &mut look.patch {
                crate::swap_rb(&mut pt.rgba);
            }
            let busy = busy && look.paper.is_empty();
            let lines = if p.vertical { Vec::new() } else { p.lines.iter().map(|l| [l.x, l.y, l.w, l.h]).collect() };
            crate::inplace::Block {
                x: p.rect.x,
                y: p.rect.y,
                w: p.rect.w,
                h: p.rect.h,
                rows: p.rows,
                row_h: p.row_h,
                bg: look.bg,
                fg: look.fg,
                busy,
                lines,
                bold: look.bold,
                center: p.tab || look.align == crate::erase::Align::Center,
                patch: look.patch,
                paper: look.paper,
            }
        })
        .collect()
}

/// Lays out translations, measuring with `face` (regular and bold) on `dc`.
fn fits_for(dc: HDC, face: &str, blocks: &[crate::inplace::Block], translated: &[Option<String>], width: f32) -> Vec<Option<crate::inplace::Fit>> {
    // Width at 100 px, scaled: text width grows in step with the font size.
    let cache = RefCell::new(std::collections::HashMap::<(String, bool), f32>::new());
    let fonts = unsafe { [face_font(100.0, face, false), face_font(100.0, face, true)] };
    let measure = |t: &str, size: f32, bold: bool| -> f32 {
        let w100 = *cache.borrow_mut().entry((t.to_string(), bold)).or_insert_with(|| unsafe {
            let old = SelectObject(dc, fonts[bold as usize].into());
            let mut sz = SIZE::default();
            let _ = GetTextExtentPoint32W(dc, &wide(t), &mut sz);
            SelectObject(dc, old);
            sz.cx as f32
        });
        w100 * size / 100.0
    };
    let fits = crate::inplace::fit_all(blocks, translated, width, &measure);
    unsafe {
        for f in fonts {
            let _ = DeleteObject(f.into());
        }
    }
    fits
}

/// Test builds: 原位翻译 of a picture as the screenshot overlay would draw it (reading, erasing,
/// translating, laying out and painting with GDI), as a PNG. Nothing is shown.
pub fn inplace_preview(rgba: &[u8], w: u32, h: u32, target: Option<&str>) -> Result<Vec<u8>, String> {
    let mut blocks = Vec::new();
    let (translated, name, _) = crate::translate::translate_overlay_image(
        rgba.to_vec(),
        w,
        h,
        target,
        |pixels, paras| {
            blocks = blocks_of(pixels, w, h, paras);
            true
        },
        &|_| true,
    )?;
    unsafe {
        let mut surface = Surface::new(w as i32, h as i32).ok_or("内存不足")?;
        surface.pixels_mut().copy_from_slice(rgba);
        crate::swap_rb(surface.pixels_mut());
        let face = face_for(name);
        let fits = fits_for(surface.dc, face, &blocks, &translated, w as f32);
        let shot = InPlaceShot { inbox: None, sel: RECT { left: 0, top: 0, right: w as i32, bottom: h as i32 }, status: InPlaceStatus::Done { target: name }, blocks, translated, fits };
        draw_inplace(surface.dc, 0, 0, &shot, face, None, (0, 0));
        let _ = GdiFlush();
        let out: Vec<u8> = surface.pixels().as_chunks::<4>().0.iter().flat_map(|p| [p[2], p[1], p[0], 255]).collect();
        crate::encode_png(w, h, &out)
    }
}

// ---------------------------------------------------------------------------------------------
// Overlay state

#[derive(Clone, Copy)]
enum Drag {
    None,
    /// Mouse is down but has not moved far enough to count as a drag.
    Pending(POINT),
    Selecting(POINT),
    Move { grab: POINT, orig: RECT },
    Resize { edges: u8, orig: RECT },
    /// Drawing a pen or mask stroke.
    Drawing,
    /// Dragging out an arrow, or (if the mouse barely moves) the first of two clicks.
    Arrowing(Gesture),
    /// Wiping marks away along a path.
    Erasing,
}

const LEFT: u8 = 1;
const TOP: u8 = 2;
const RIGHT: u8 = 4;
const BOTTOM: u8 = 8;

/// A single undoable privacy layer. The eraser and the editor cannot reveal its pixels.
#[derive(Default)]
enum Privacy {
    #[default]
    Off,
    Reading(crate::quick::Scan),
    Blocked(&'static str),
    Covered { boxes: Vec<RECT>, after: usize, partial: bool },
}

impl Privacy {
    fn active(&self) -> bool { !matches!(self, Self::Off) }

    fn locked(&self) -> bool { matches!(self, Self::Reading(_) | Self::Blocked(_)) }

    fn permits(&self, action: Action) -> bool {
        // Long and Record start a fresh capture and cannot carry a frozen overlay's masks.
        !self.locked() && !(self.active() && matches!(action, Action::Long | Action::Record))
    }

    fn complete(found: Result<crate::quick::Matches, &'static str>, sel: RECT, after: usize) -> Self {
        let found = match found {
            Ok(found) => found,
            Err(reason) => return Self::Blocked(reason),
        };
        let mut boxes = Vec::with_capacity(found.boxes.len());
        for [l, t, r, b] in found.boxes {
            let rect = RECT {
                left: sel.left + l.clamp(0, sel.right - sel.left),
                top: sel.top + t.clamp(0, sel.bottom - sel.top),
                right: sel.left + r.clamp(0, sel.right - sel.left),
                bottom: sel.top + b.clamp(0, sel.bottom - sel.top),
            };
            if rect.left >= rect.right || rect.top >= rect.bottom {
                return Self::Blocked("识别位置异常");
            }
            boxes.push(rect);
        }
        if boxes.is_empty() {
            return Self::Blocked(if found.partial { "识别不完整，未打码" } else { "未发现敏感信息，未打码" });
        }
        Self::Covered { boxes, after, partial: found.partial }
    }

    fn label(&self) -> Option<String> {
        match self {
            Self::Off => None,
            Self::Reading(_) => Some("正在本机识别…  Ctrl+Z 取消".into()),
            Self::Blocked(reason) => Some(format!("{reason}  ·  Ctrl+Z 返回")),
            Self::Covered { boxes, partial, .. } => {
                let note = if *partial { "部分识别不可用，请核对" } else { "请核对" };
                Some(format!("已打码 {} 处，{note}  ·  Enter 复制", boxes.len()))
            }
        }
    }

    fn undo(&mut self, marks: usize) -> bool {
        if !self.active() || matches!(self, Self::Covered { after, .. } if marks > *after) {
            return false;
        }
        *self = Self::Off;
        true
    }

    /// Same opaque black pixels for the preview and every exported format (RGBA or BGRA).
    fn cover(&self, pixels: &mut [u8], stride: i32, ox: i32, oy: i32) {
        let Self::Covered { boxes, .. } = self else { return };
        for r in boxes {
            for y in r.top..r.bottom {
                let i = (((y - oy) * stride + r.left - ox) * 4) as usize;
                let len = ((r.right - r.left) * 4) as usize;
                pixels[i..i + len].as_chunks_mut::<4>().0.fill([0, 0, 0, 255]);
            }
        }
    }
}

struct Overlay {
    w: i32,
    h: i32,
    /// The virtual screen's top-left: overlay (0, 0) on the screen.
    origin: POINT,
    src: Surface,
    dirty: RECT,
    /// Committed ink in the selection only. Created for a drag, freed on mouse-up.
    drag_base: Option<(RECT, Surface)>,
    back: Surface,
    masks: MaskSources,
    /// Backgrounds of translated text on complex areas.
    blur: Option<Surface>,
    /// Window frames (top first) then monitors, in overlay coordinates: click-to-pick targets.
    targets: Vec<(RECT, Option<isize>)>,
    monitors: Vec<Screen>,
    /// Only a click records a window. A monitor or a dragged area may have identical bounds.
    clicked_window: Option<isize>,
    scale: f32,
    ink_scale: f32,
    font: HFONT,
    icons: HFONT,
    hwnd: HWND,
    inplace: Option<InPlaceShot>,
    /// The face its translations are written in.
    inplace_face: &'static str,
    /// Holding \ shows the original under the translations.
    comparing: bool,
    /// Dark glass with light icons, or light glass with dark ones (the app's theme).
    dark: bool,
    /// Glass panels made already (by their rectangle): the frozen screen behind them never changes.
    glass_cache: Vec<(RECT, Vec<u8>)>,
    /// The language picked on the status (None: Chinese, the default), and its buttons there.
    inplace_target: Option<&'static str>,
    inplace_chips: Vec<(RECT, &'static str)>,
    /// The language picker's track, the language shown on it, and whether its bead is being
    /// pressed or dragged (it lifts into a lens then; the language changes on release).
    inplace_track: Option<RECT>,
    inplace_current: &'static str,
    seg_drag: bool,
    /// The bead's springs, as glisse's segmented control: its slide along the track (pixels from
    /// the first slot; NaN until the picker is first drawn) and its lift into a lens (0–1), each
    /// with its speed; and when they last stepped.
    seg_x: (f32, f32),
    seg_lift: (f32, f32),
    seg_tick: Option<std::time::Instant>,
    hover: Option<RECT>,
    sel: Option<RECT>,
    drag: Drag,
    mouse: POINT,
    picker: colors::Picker,

    tool: Option<Tool>,
    marks: Vec<Mark>,
    privacy: Privacy,
    /// The line being drawn right now.
    live: Option<Mark>,
    /// Arrow by clicks: first point set, waiting for the second.
    arrow_start: Option<Gesture>,
    /// Arrow by clicks: both points set, waiting for a right click (or any other action).
    pending_arrow: Option<Arrow>,
    line_bar: line_bar::LineBar,
    bars: composition::Bars,

    /// Slot rectangles (item None = separator) with their index in SLOTS.
    toolbar: Vec<(RECT, Option<Item>, usize)>,
    toolbar_rect: Option<RECT>,
    hovered: Option<usize>,
    pressed: Option<usize>,
    tip: Option<usize>,

    result: Option<Action>,
    done: bool,
}

thread_local! {
    static OVERLAY: RefCell<Option<Overlay>> = const { RefCell::new(None) };
}

fn with<R>(f: impl FnOnce(&mut Overlay) -> R) -> Option<R> {
    // Showing or hiding a nonactivating owned window can synchronously notify the owner.
    OVERLAY.with(|o| o.try_borrow_mut().ok()?.as_mut().map(f))
}

fn inset_button(r: RECT) -> RECT {
    RECT { left: r.left + 1, top: r.top + 1, right: r.right - 1, bottom: r.bottom - 1 }
}

fn rgb(r: u8, g: u8, b: u8) -> COLORREF {
    COLORREF(r as u32 | (g as u32) << 8 | (b as u32) << 16)
}

/// The accent blue as ARGB.
const ACCENT: u32 = 0xFF0A84FF;
/// glisse's segmented-control springs (stiffness, damping): slide, then lift; at rest and while
/// the bead is held.
const SEG_REST: [f32; 4] = [1024.0, 58.9, 676.0, 47.8];
const SEG_HELD: [f32; 4] = [2500.0, 94.0, 576.0, 44.2];
/// How far glisse's segmented lens grows past its thumb when lifted, in points.
const SEG_GROW: (f32, f32) = (24.0, 16.0);
/// Frames of the bead's springs while they move.
const SEG_TIMER: usize = 3;

fn rect(a: POINT, b: POINT) -> RECT {
    RECT { left: a.x.min(b.x), top: a.y.min(b.y), right: a.x.max(b.x), bottom: a.y.max(b.y) }
}

fn contains(r: &RECT, p: POINT) -> bool {
    p.x >= r.left && p.x < r.right && p.y >= r.top && p.y < r.bottom
}

fn intersects(a: &RECT, b: &RECT) -> bool {
    a.left < b.right && b.left < a.right && a.top < b.bottom && b.top < a.bottom
}

fn clip(r: RECT, w: i32, h: i32) -> RECT {
    RECT { left: r.left.clamp(0, w), top: r.top.clamp(0, h), right: r.right.clamp(0, w), bottom: r.bottom.clamp(0, h) }
}

fn fit_axis(at: i32, start: i32, end: i32, size: i32, margin: i32) -> i32 {
    let last = (end - size).max(start);
    let pad = margin.min((last - start) / 2);
    at.clamp(start + pad, last - pad)
}

fn clamp_point(p: POINT, r: &RECT) -> POINT {
    POINT { x: p.x.clamp(r.left, (r.right - 1).max(r.left)), y: p.y.clamp(r.top, (r.bottom - 1).max(r.top)) }
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().collect()
}

impl Overlay {
    unsafe fn new(origin: POINT, cursor: POINT, src: Surface, back: Surface, mut monitors: Vec<Screen>, targets: Vec<(RECT, isize)>) -> Self {
        let (w, h) = (src.w, src.h);
        let shift = |r: RECT| clip(RECT { left: r.left - origin.x, top: r.top - origin.y, right: r.right - origin.x, bottom: r.bottom - origin.y }, w, h);
        for m in &mut monitors { m.rect = shift(m.rect); }
        let mut targets: Vec<_> = targets.into_iter()
            .map(|(r, h)| (shift(r), h))
            .filter(|(r, _)| r.right - r.left > 8 && r.bottom - r.top > 8)
            .map(|(r, h)| (r, (!is_desktop(HWND(h as *mut _))).then_some(h)))
            .collect();
        targets.extend(monitors.iter().map(|m| (m.rect, None)));

        let mouse = POINT { x: cursor.x - origin.x, y: cursor.y - origin.y };
        let hover = targets.iter().find(|(r, _)| contains(r, mouse)).map(|t| t.0);

        let mut overlay = Self {
            w,
            h,
            origin,
            src,
            dirty: RECT { left: 0, top: 0, right: w, bottom: h },
            drag_base: None,
            back,
            blur: None,
            masks: MaskSources::default(),
            targets,
            monitors,
            clicked_window: None,
            scale: 0.0,
            ink_scale: 0.0,
            font: HFONT::default(),
            icons: HFONT::default(),
            hwnd: HWND::default(),
            inplace: None,
            inplace_face: "Microsoft YaHei UI",
            comparing: false,
            dark: crate::glass::dark(),
            glass_cache: Vec::new(),
            inplace_target: None,
            inplace_chips: Vec::new(),
            inplace_track: None,
            inplace_current: "zh",
            seg_drag: false,
            seg_x: (f32::NAN, 0.0),
            seg_lift: (0.0, 0.0),
            seg_tick: None,
            hover,
            sel: None,
            drag: Drag::None,
            mouse,
            picker: colors::Picker::default(),
            tool: None,
            marks: Vec::new(),
            privacy: Privacy::Off,
            live: None,
            arrow_start: None,
            pending_arrow: None,
            line_bar: line_bar::LineBar::new(),
            bars: composition::Bars::default(),
            toolbar: Vec::new(),
            toolbar_rect: None,
            hovered: None,
            pressed: None,
            tip: None,
            result: None,
            done: false,
        };
        overlay.sync_scale();
        overlay
    }
}

unsafe fn run_overlay() -> Option<(Action, Shot)> {
    let origin = POINT { x: GetSystemMetrics(SM_XVIRTUALSCREEN), y: GetSystemMetrics(SM_YVIRTUALSCREEN) };
    let (w, h) = (GetSystemMetrics(SM_CXVIRTUALSCREEN), GetSystemMetrics(SM_CYVIRTUALSCREEN));
    if w <= 0 || h <= 0 {
        return None;
    }
    // Window bounds are read first, before our own overlay exists; then the desktop is frozen.
    let mut targets: Vec<(RECT, isize)> = Vec::new();
    let _ = EnumWindows(Some(collect_window), LPARAM(&mut targets as *mut Vec<(RECT, isize)> as isize));
    let mut monitors = Vec::new();
    let _ = EnumDisplayMonitors(None, None, Some(collect_monitor), LPARAM(&mut monitors as *mut Vec<Screen> as isize));
    let src = Surface::capture(RECT { left: origin.x, top: origin.y, right: origin.x + w, bottom: origin.y + h })?;
    let back = Surface::new(w, h)?;

    let mut cursor = POINT::default();
    let _ = GetCursorPos(&mut cursor);
    let overlay = Overlay::new(origin, cursor, src, back, monitors, targets);
    OVERLAY.with(|o| *o.borrow_mut() = Some(overlay));

    let instance = GetModuleHandleW(None).ok()?;
    static REGISTERED: AtomicBool = AtomicBool::new(false);
    if !REGISTERED.swap(true, Ordering::Relaxed) {
        let class = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            style: CS_DBLCLKS,
            lpfnWndProc: Some(wndproc),
            hInstance: instance.into(),
            lpszClassName: w!("CatHideSnip"),
            ..Default::default()
        };
        RegisterClassExW(&class);
    }
    let hwnd = CreateWindowExW(WS_EX_TOPMOST | WS_EX_TOOLWINDOW, w!("CatHideSnip"), w!("猫猫藏藏截图"), WS_POPUP, origin.x, origin.y, w, h, None, None, Some(instance.into()), None);
    let mut result = None;
    if let Ok(hwnd) = hwnd {
        with(|o| o.hwnd = hwnd);
        // No input method here: with a Chinese / Japanese IME on, letter keys would open its
        // candidate window instead of reaching the shortcuts (P, A, B, X, O, T, E…).
        let _ = windows::Win32::UI::Input::Ime::ImmAssociateContextEx(hwnd, windows::Win32::UI::Input::Ime::HIMC::default(), windows::Win32::UI::Input::Ime::IACE_CHILDREN);
        let _ = ShowWindow(hwnd, SW_SHOW);
        let _ = UpdateWindow(hwnd);
        let _ = SetForegroundWindow(hwnd);
        let _ = SetFocus(Some(hwnd));
        if TEST_AUTO.swap(false, Ordering::Relaxed) {
            with(|o| {
                let m = o.monitor_of(POINT { x: o.w / 2, y: o.h / 2 });
                let (cx, cy) = ((m.left + m.right) / 2, (m.top + m.bottom) / 2);
                let (hw, hh) = (o.px(360.0), o.px(180.0));
                let sel = RECT { left: cx - hw, top: cy - hh, right: cx + hw, bottom: cy + hh };
                o.set_area(Some(sel));
                if TEST_PICKER.load(Ordering::Relaxed) == 1 {
                    o.inplace = Some(InPlaceShot { inbox: None, sel, status: InPlaceStatus::Done { target: "简体中文" }, blocks: Vec::new(), translated: Vec::new(), fits: Vec::new() });
                } else {
                    o.hovered = Some(1);
                    o.tip = Some(1);
                }
            });
            let _ = InvalidateRect(Some(hwnd), None, false);
            SetTimer(Some(hwnd), TEST_TIMER, 900, None);
        } else {
            with(|o| o.bars.prepare(hwnd));
        }
        let mut msg = MSG::default();
        while !with(|o| o.done).unwrap_or(true) && GetMessageW(&mut msg, None, 0, 0).0 > 0 {
            if msg.message == WM_HELPER_HOTKEY {
                msg.message = WM_HOTKEY;
            }
            if helper_message(&msg) {
                continue;
            }
            if (msg.message == WM_HOTKEY && msg.wParam.0 != 2) || msg.message == WM_APP_SNIP {
                // The shortcut again while selecting cancels, as on the Mac.
                with(|o| o.finish(None));
                continue;
            }
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
        // Take the result before the window goes: destroying it sends focus messages.
        result = with(|o| o.result.zip(o.sel).and_then(|(a, r)| o.output(a, r).map(|shot| (a, shot)))).flatten();
        drop(with(|o| std::mem::take(&mut o.bars)));
        let _ = DestroyWindow(hwnd);
        with(|o| o.line_bar.save());
    }
    OVERLAY.with(|o| drop(o.borrow_mut().take()));
    result
}

/// Segoe Fluent Icons (Windows 11), or Segoe MDL2 Assets (Windows 10): same code points.
unsafe fn icon_font(scale: f32) -> HFONT {
    let size = -(16.0 * scale).round() as i32;
    let make = |face: PCWSTR| CreateFontW(size, 0, 0, 0, 400, 0, 0, 0, DEFAULT_CHARSET, OUT_DEFAULT_PRECIS, CLIP_DEFAULT_PRECIS, ANTIALIASED_QUALITY, 0, face);
    let font = make(w!("Segoe Fluent Icons"));
    let dc = CreateCompatibleDC(None);
    let old = SelectObject(dc, font.into());
    let mut face = [0u16; 64];
    let n = GetTextFaceW(dc, Some(&mut face)).max(0) as usize;
    SelectObject(dc, old);
    let _ = DeleteDC(dc);
    if String::from_utf16_lossy(&face[..n.min(64)]).starts_with("Segoe Fluent Icons") {
        font
    } else {
        let _ = DeleteObject(font.into());
        make(w!("Segoe MDL2 Assets"))
    }
}

/// The desktop behind all windows (Progman / WorkerW).
unsafe fn is_desktop(hwnd: HWND) -> bool {
    let mut class = [0u16; 32];
    let n = GetClassNameW(hwnd, &mut class) as usize;
    let name = String::from_utf16_lossy(&class[..n.min(32)]);
    name == "Progman" || name == "WorkerW"
}

unsafe extern "system" fn collect_window(hwnd: HWND, lp: LPARAM) -> BOOL {
    let out = &mut *(lp.0 as *mut Vec<(RECT, isize)>);
    if !IsWindowVisible(hwnd).as_bool() || IsIconic(hwnd).as_bool() {
        return true.into();
    }
    let mut cloaked = 0u32;
    if DwmGetWindowAttribute(hwnd, DWMWA_CLOAKED, &mut cloaked as *mut u32 as *mut _, 4).is_ok() && cloaked != 0 {
        return true.into();
    }
    if GetWindowLongW(hwnd, GWL_EXSTYLE) as u32 & WS_EX_TRANSPARENT.0 != 0 {
        return true.into();
    }
    let mut r = RECT::default();
    if DwmGetWindowAttribute(hwnd, DWMWA_EXTENDED_FRAME_BOUNDS, &mut r as *mut RECT as *mut _, std::mem::size_of::<RECT>() as u32).is_err() {
        let _ = GetWindowRect(hwnd, &mut r);
    }
    if r.right > r.left && r.bottom > r.top {
        out.push((r, hwnd.0 as isize));
    }
    true.into()
}

fn point(lp: LPARAM) -> POINT {
    POINT { x: (lp.0 & 0xffff) as i16 as i32, y: ((lp.0 >> 16) & 0xffff) as i16 as i32 }
}

impl Overlay {
    fn px(&self, v: f32) -> i32 {
        (v * self.scale).round() as i32
    }

    fn bounds(&self) -> RECT {
        RECT { left: 0, top: 0, right: self.w, bottom: self.h }
    }

    /// The topmost window under the point, or the whole screen.
    fn snap(&self, p: POINT) -> Option<(RECT, Option<isize>)> {
        self.targets.iter().find(|(r, _)| contains(r, p)).copied()
    }

    fn set_area(&mut self, area: Option<RECT>) {
        if self.sel != area {
            self.clicked_window = None;
            self.sel = area;
        }
    }

    /// Which edges of the selection the point is on (within 5 pt), for resizing.
    fn edges(&self, r: &RECT, p: POINT) -> u8 {
        let m = self.px(5.0);
        if p.x < r.left - m || p.x > r.right + m || p.y < r.top - m || p.y > r.bottom + m {
            return 0;
        }
        let mut e = 0;
        if (p.x - r.left).abs() <= m {
            e |= LEFT;
        }
        if (p.x - r.right).abs() <= m {
            e |= RIGHT;
        }
        if (p.y - r.top).abs() <= m {
            e |= TOP;
        }
        if (p.y - r.bottom).abs() <= m {
            e |= BOTTOM;
        }
        e
    }

    fn slot_at(&self, p: POINT) -> Option<usize> {
        self.toolbar.iter().find(|(r, item, _)| item.is_some() && contains(r, p)).map(|(_, _, i)| *i)
    }

    fn can_undo(&self) -> bool {
        self.privacy.active() || !self.marks.is_empty() || self.pending_arrow.is_some() || self.arrow_start.is_some()
    }

    fn dragging_anything(&self) -> bool {
        !matches!(self.drag, Drag::None | Drag::Pending(_))
    }

    fn marking(&self) -> bool {
        matches!(self.drag, Drag::Drawing | Drag::Arrowing(_) | Drag::Erasing)
    }

    fn reset_marks(&mut self) {
        self.drag_base = None;
        self.privacy = Privacy::Off;
        self.masks = MaskSources::default();
        self.marks.clear();
        self.live = None;
        self.arrow_start = None;
        self.pending_arrow = None;
        self.tool = None;
    }

    // A two-click placement can still be adjusted until it is committed.
    fn update_pending_arrow(&mut self, shape: Option<bool>) {
        let Some(sel) = self.sel else { return };
        let width = f32::from(Tool::Arrow.width(self.line_bar.style));
        if let Some(gesture) = &mut self.arrow_start {
            gesture.width = width;
            if let Some(curved) = shape { gesture.curved = curved; }
        }
        if let Some(arrow) = &mut self.pending_arrow {
            arrow.width = width;
            if let Some(curved) = shape {
                self.pending_arrow = Gesture::new(arrow.start, width, curved).mark(arrow.tip, sel);
            }
        }
    }

    fn wheel_ink(&mut self, delta: i32) -> bool {
        if !self.can_adjust_ink() || !self.line_bar.scroll(delta) { return false; }
        self.update_pending_arrow(None);
        true
    }

    fn commit_pending_arrow(&mut self) {
        if let Some(arrow) = self.pending_arrow.take() {
            self.marks.push(Mark::Arrow(arrow));
        }
    }

    fn set_tool(&mut self, t: Option<Tool>) {
        self.commit_pending_arrow();
        self.arrow_start = None;
        self.line_bar.hide();
        self.line_bar.tool = t.unwrap_or_default();
        self.tool = t;
    }

    fn toggle(&mut self, t: Tool) {
        self.set_tool(if self.tool == Some(t) { None } else { Some(t) });
    }

    fn undo(&mut self) {
        if self.marking() { return; }
        self.drag_base = None;
        if self.pending_arrow.is_some() {
            self.pending_arrow = None;
        } else if self.arrow_start.is_some() {
            self.arrow_start = None;
        } else if self.privacy.undo(self.marks.len()) {
            self.masks = MaskSources::default();
        } else {
            // Erasing also appends a stroke, so undo always removes just the last mark.
            self.marks.pop();
        }
    }

    /// Whether an eraser path passes over any mark (otherwise it is not worth an undo step).
    fn wipes_anything(&self, path: &[P], diameter: f32) -> bool {
        let radius = diameter / 2.;
        self.marks.iter().any(|m| match m {
            Mark::Pen(pts, width) | Mark::Mask(pts, width, _) => paths_touch(path, pts, radius + width / 2.0),
            Mark::Arrow(arrow) => {
                let (shaft, head, width) = arrow.parts();
                paths_touch(path, &shaft, radius + width / 2.0)
                    || path.first().is_some_and(|&p| Arrow::hit_head(p, &head))
                    || paths_touch(path, &[head[0], head[1], head[2], head[3], head[0]], radius)
            }
            Mark::Erase(..) => false,
        })
    }

    fn ensure_blur(&mut self) {
        if self.blur.is_none() {
            self.blur = unsafe { blurred(&self.src, BLUR_SIGMA * self.ink_scale) };
        }
    }

    fn finish(&mut self, action: Option<Action>) {
        if !self.done {
            self.result = action;
            self.done = true;
        }
    }

    fn permits(&self, action: Action) -> bool {
        self.privacy.permits(action) && self.inplace.as_ref().is_none_or(|ip| ip.status.permits(action))
    }

    /// Copy / save / 精修: takes what is highlighted when nothing is selected yet.
    fn perform(&mut self, action: Action) {
        if !self.permits(action) { return; }
        if self.sel.is_none() {
            self.set_area(self.hover);
        }
        self.commit_pending_arrow();
        if self.sel.is_some() {
            self.finish(Some(action));
        }
    }

    /// The selected pixels; marks burned in, except for 精修 where they travel as editable marks.
    unsafe fn output(&mut self, action: Action, r: RECT) -> Option<Shot> {
        if !self.permits(action) { return None; }
        let r = clip(r, self.w, self.h);
        let (w, h) = (r.right - r.left, r.bottom - r.top);
        if w <= 0 || h <= 0 { return None; }
        let edit = action == Action::Edit;
        let here = self.inplace.as_ref().is_some_and(|ip| ip.sel == r);
        let mut rgba = if matches!(action, Action::Long | Action::Record) {
            Vec::new()
        } else if !here && (edit || self.marks.is_empty()) {
            // No compositor needed: copy just the selected columns from the frozen DIB.
            rgba_region(self.src.pixels(), self.w, r)
        } else {
            if self.inplace.as_ref().is_some_and(|ip| here && ip.blocks.iter().any(|b| b.busy)) {
                self.ensure_blur();
                self.blur.as_ref()?;
            }
            let out = Surface::new(w, h)?;
            BitBlt(out.dc, 0, 0, w, h, Some(self.src.dc), r.left, r.top, SRCCOPY).ok()?;
            if let Some(ip) = self.inplace.as_ref().filter(|_| here) {
                draw_inplace(out.dc, 0, 0, ip, self.inplace_face, self.blur.as_ref(), (r.left, r.top));
            }
            if !edit {
                self.prepare_masks(r, false);
                if !draw_marks(out.dc, r.left, r.top, r, self.marks.iter(), &self.masks) { return None; }
            }
            GdiFlush().ok().ok()?;
            rgba_region(out.pixels(), w, RECT { left: 0, top: 0, right: w, bottom: h })
        };
        self.privacy.cover(&mut rgba, w, r.left, r.top);
        let local = |p: &P| [p.x - r.left as f32, p.y - r.top as f32];
        let marks = if edit {
            self.marks
                .iter()
                .map(|m| match m {
                    Mark::Pen(pts, width) => PixelMark { kind: "pen", points: pts.iter().map(local).collect(), width: *width },
                    Mark::Arrow(a) => PixelMark { kind: "arrow", points: a.points().map(local).collect(), width: a.width },
                    Mark::Mask(pts, width, style) => PixelMark { kind: style.kind(), points: pts.iter().map(local).collect(), width: *width },
                    Mark::Erase(pts, width) => PixelMark { kind: "eraser", points: pts.iter().map(local).collect(), width: *width },
                })
                .collect()
        } else {
            Vec::new()
        };
        let window = if action == Action::Record { self.clicked_window } else { None };
        Some(Shot { width: w as u32, height: h as u32, rgba, marks, origin: (self.origin.x + r.left, self.origin.y + r.top), window })
    }

    // ----- layout and painting

    /// Toolbar below the selection, right-aligned (above it, or inside, when there is no room).
    fn layout_toolbar(&mut self) {
        self.sync_scale();
        self.toolbar.clear();
        self.toolbar_rect = None;
        self.line_bar.rect = None;
        let Some(sel) = self.sel else { return };
        if self.dragging_anything() || !self.picker.rows.is_empty() {
            return;
        }
        let screen = self.ui_screen();
        let (button, pad, gap, sep) = (self.px(30.0), self.px(5.0), self.px(2.0), self.px(11.0));
        // A capsule: a little more room at its round ends.
        let end = self.px(6.0);
        // On a narrow portrait screen compact the slots without shrinking the icons.
        let count = SLOTS.iter().flatten().count() as i32;
        let fixed = (SLOTS.len() as i32 - count) * sep + (count - 1) * gap + 2 * (pad + end);
        let available = screen.right - screen.left - 2 * self.px(4.0);
        let slot_width = button.min(((available - fixed) / count).max(1));
        let width = fixed + count * slot_width;
        let height = button + pad * 2;
        let mut x = sel.right - width;
        let mut y = sel.bottom + self.px(8.0);
        if y + height > screen.bottom - self.px(4.0) {
            y = sel.top - self.px(8.0) - height;
            if y < screen.top + self.px(4.0) {
                y = sel.bottom - self.px(8.0) - height;
                x -= self.px(8.0);
            }
        }
        x = fit_axis(x, screen.left, screen.right, width, self.px(4.0));
        y = fit_axis(y, screen.top, screen.bottom, height, self.px(4.0));
        let bar = RECT { left: x, top: y, right: x + width, bottom: y + height };
        self.toolbar_rect = Some(bar);
        if self.can_adjust_ink() {
            self.line_bar.layout(self.tool.unwrap_or_default(), bar, sel, screen, self.scale);
        }
        let mut cx = x + pad + end;
        for (i, slot) in SLOTS.iter().enumerate() {
            let bw = if slot.is_some() { slot_width } else { sep };
            self.toolbar.push((RECT { left: cx, top: y + pad, right: cx + bw, bottom: y + pad + button }, slot.map(|s| s.0), i));
            cx += if slot.is_some() { slot_width + gap } else { sep };
        }
    }

    unsafe fn text_size(&self, dc: HDC, font: HFONT, text: &str) -> SIZE {
        let old = SelectObject(dc, font.into());
        let mut size = SIZE::default();
        let _ = GetTextExtentPoint32W(dc, &wide(text), &mut size);
        SelectObject(dc, old);
        size
    }

    unsafe fn prepare_drag_base(&mut self) {
        let drawing = match self.drag {
            Drag::Arrowing(_) => true,
            Drag::Drawing => matches!(self.live, Some(Mark::Pen(..)))
                || !self.marks.iter().any(|m| matches!(m, Mark::Pen(..) | Mark::Arrow(_))),
            Drag::Erasing => self.masks.can_restore(),
            _ => false,
        };
        let region = self.sel.filter(|r| drawing && !self.marks.is_empty()
            && !self.privacy.active() && self.inplace.is_none()
            && r.left >= 0 && r.top >= 0 && r.right <= self.w && r.bottom <= self.h);
        if self.drag_base.as_ref().map(|(r, _)| *r) == region { return; }
        self.drag_base = None;
        let Some(r) = region else { return };
        let Some(base) = Surface::new(r.right-r.left, r.bottom-r.top) else { return };
        if BitBlt(base.dc, 0, 0, base.w, base.h, Some(self.src.dc), r.left, r.top, SRCCOPY).is_ok()
            && draw_marks(base.dc, r.left, r.top, r, self.marks.iter(), &self.masks) {
            self.drag_base = Some((r, base));
        }
    }

    // Include handles, text, and shadows extending outside the selection. The
    // color palette and translation strip can move independently of all four.
    fn damage(&self, shown: Option<RECT>, panels: &[(RECT, f32)]) -> RECT {
        if self.inplace.is_some() || !self.picker.rows.is_empty() { return self.bounds(); }
        let Some(r) = shown.into_iter().chain(panels.iter().map(|p| p.0)).reduce(|a,b| RECT {
            left: a.left.min(b.left), top: a.top.min(b.top), right: a.right.max(b.right), bottom: a.bottom.max(b.bottom),
        }) else { return RECT::default() };
        let pad = self.px(14.) + 1;
        clip(RECT { left:r.left-pad, top:r.top-pad, right:r.right+pad, bottom:r.bottom+pad }, self.w, self.h)
    }

    // Match AutoRedactIcon in the editor on both Direct2D and GDI+.
    unsafe fn paint_redact_icon<G: ToolShapes>(&self, g: &G, r: RECT) {
        let color = self.icon_color(Item::Mask, false);
        let unit = self.scale * 0.75;
        let cx = (r.left + r.right) as f32 * 0.5;
        let cy = (r.top + r.bottom) as f32 * 0.5;
        let at = |x: f32, y: f32| P { x: cx + (x - 12.0) * unit, y: cy + (y - 12.0) * unit };
        for row in 0..3 {
            for column in 0..=row {
                let pos = at(2.0 + 7.0 * column as f32, 3.0 + 7.0 * row as f32);
                let left = pos.x.round() as i32;
                let top = pos.y.round() as i32;
                let side = (4.0 * unit).round() as i32;
                g.round_rect(RECT { left, top, right: left + side, bottom: top + side }, unit, color, None);
            }
        }
        g.polygon(&[
            at(18.0, 1.0), at(19.6, 5.4), at(24.0, 7.0), at(19.6, 8.6),
            at(18.0, 13.0), at(16.4, 8.6), at(12.0, 7.0), at(16.4, 5.4),
        ], color);
    }

    unsafe fn paint_buttons<G: ToolShapes>(&self, g: &G) {
        for (r, item, i) in &self.toolbar {
            match item {
                None => {
                    let x = (r.left + r.right) as f32 / 2.0;
                    g.lines(&[P { x, y: r.top as f32 + 8.0 * self.scale }, P { x, y: r.bottom as f32 - 8.0 * self.scale }], if self.dark { 0x29FFFFFF } else { 0x26000000 }, 1.0);
                }
                Some(item) => {
                    let selected = self.selected(*item);
                    let disabled = !self.enabled(*item);
                    let inset = inset_button(*r);
                    if selected {
                        g.round_rect(inset, 7.0 * self.scale, ACCENT, None);
                    } else if !disabled && self.pressed == Some(*i) {
                        g.round_rect(inset, 7.0 * self.scale, if self.dark { 0x3DFFFFFF } else { 0x26000000 }, None);
                    } else if !G::LAYERED_HOVER && !disabled && self.hovered == Some(*i) {
                        g.round_rect(inset, 7.0 * self.scale, if self.dark { 0x21FFFFFF } else { 0x14000000 }, None);
                    }
                    if *item == Item::Mask {
                        self.paint_redact_icon(g, *r);
                    }
                }
            }
        }
    }

    fn icon_color(&self, item: Item, stop: bool) -> u32 {
        if !self.enabled(item) {
            if self.dark { 0xFF626262 } else { 0xFFAAAAAE }
        } else if self.selected(item) {
            0xFFFFFFFF
        } else if item == Item::Copy {
            if self.dark { 0xFF45D678 } else { 0xFF169648 }
        } else if stop {
            if self.dark { 0xFFFF6C64 } else { 0xFFDE3C34 }
        } else if self.dark { 0xFFE8E8E8 } else { 0xFF242428 }
    }

    fn for_icons(&self, mut draw: impl FnMut(RECT, u16, u32)) {
        let recording = crate::record::active();
        for &(r, item, i) in &self.toolbar {
            let (Some(item), Some(slot)) = (item, SLOTS[i]) else { continue };
            if slot.1 == 0 { continue; }
            let stop = item == Item::Record && recording;
            draw(r, if stop { 0xE71A } else { slot.1 }, self.icon_color(item, stop));
        }
    }

    unsafe fn paint(&mut self, target: HDC) {
        self.layout_toolbar();
        if let Some(sel) = self.sel {
            if self.inplace.as_ref().is_some_and(|ip| ip.blocks.iter().any(|b| b.busy)) {
                self.ensure_blur();
            }
            self.prepare_masks(sel, true);
        }
        let (w, h) = (self.w, self.h);
        self.prepare_drag_base();
        let dc = self.back.dc;
        let shown = self.sel.or(self.hover);
        self.back.restore_background(&self.src, self.dirty, shown);
        if let Some((r, base)) = &self.drag_base {
            let _ = BitBlt(dc, r.left, r.top, base.w, base.h, Some(base.dc), 0, 0, SRCCOPY);
        } else if let Some(r) = shown {
            let _ = BitBlt(dc, r.left, r.top, r.right - r.left, r.bottom - r.top, Some(self.src.dc), r.left, r.top, SRCCOPY);
        }
        if self.inplace.as_ref().is_some_and(|ip| Some(ip.sel) != self.sel) {
            self.masks = MaskSources::default();
            self.inplace = None;
        }
        if let (Some(sel), false) = (self.sel, self.comparing) {
            if let Some(ip) = &self.inplace {
                draw_inplace(dc, sel.left, sel.top, ip, self.inplace_face, self.blur.as_ref(), (sel.left, sel.top));
            }
        }
        if let Some((sel, _)) = &self.drag_base {
            draw_marks(dc, 0, 0, *sel, self.live.iter(), &self.masks);
        } else if let Some(sel) = self.sel {
            draw_marks(dc, 0, 0, sel, self.marks.iter().chain(&self.live), &self.masks);
        }

        if matches!(self.privacy, Privacy::Covered { .. }) {
            let _ = GdiFlush();
            self.privacy.cover(self.back.pixels_mut(), w, 0, 0);
        }

        // "1280 × 720" above the selection's top-left corner (inside it when there is no room).
        let label = self.privacy.label().or_else(|| shown.map(|r| format!("{} × {}", r.right - r.left, r.bottom - r.top)));
        let label_rect = label.as_ref().zip(shown).map(|(text, r)| {
            let size = self.text_size(dc, self.font, text);
            let (lw, lh) = (size.cx + self.px(14.0), size.cy + self.px(6.0));
            let mut lr = RECT { left: r.left, top: r.top - lh - self.px(6.0), right: r.left + lw, bottom: r.top - self.px(6.0) };
            let inside = RECT { left: r.left + self.px(6.0), top: r.top + self.px(6.0), right: r.left + self.px(6.0) + lw, bottom: r.top + self.px(6.0) + lh };
            let screen = self.ui_screen();
            if lr.top < screen.top || self.toolbar_rect.is_some_and(|t| intersects(&t, &lr))
                || self.line_bar.rect.is_some_and(|t| intersects(&t, &lr)) {
                lr = inside;
            }
            let left = fit_axis(lr.left, screen.left, screen.right, lw, self.px(4.0));
            let top = fit_axis(lr.top, screen.top, screen.bottom, lh, self.px(4.0));
            RECT { left, top, right: left + lw, bottom: top + lh }
        });

        // Tooltip box under the hovered button (above it near the screen's bottom).
        let tip = self.tip.and_then(|i| SLOTS[i].map(|s| {
            let text = if self.privacy.locked() && !self.enabled(s.0) {
                "自动打码尚未完成，按 Ctrl+Z 返回".into()
            } else if self.privacy.active() && !self.enabled(s.0) {
                "此操作会读取原图，请先撤销自动打码".into()
            } else if matches!(self.privacy, Privacy::Covered { .. }) && s.0 == Item::Mask {
                "已自动打码，按 Ctrl+Z 撤销".into()
            } else {
                tip_text(s.0, s.2)
            };
            (i, text)
        })).and_then(|(i, text)| self.toolbar.iter().find(|t| t.2 == i).map(|t| (t.0, text)))
            .or_else(|| self.line_bar.tooltip()).zip(self.toolbar_rect).map(|((slot, text), bar)| {
            let size = self.text_size(dc, self.font, &text);
            let (tw, th) = (size.cx + self.px(16.0), size.cy + self.px(8.0));
            let screen = self.monitor_of(POINT { x: bar.left, y: bar.top });
            let x = fit_axis((slot.left + slot.right) / 2 - tw / 2, screen.left, screen.right, tw, self.px(4.0));
            let row = self.line_bar.rect.unwrap_or(bar);
            let below = bar.bottom.max(row.bottom) + self.px(6.0);
            let y = if below + th < screen.bottom { below } else { bar.top.min(row.top) - self.px(6.0) - th };
            (text, RECT { left: x, top: y, right: x + tw, bottom: y + th })
        });

        // Glass panels (the size label, the toolbar, its tooltip): their shadow, then the blurred
        // screen behind them; their tint and rim come below.
        let sc = self.scale;
        // Capsules, as the app's bars.
        let capsule = |r: RECT| (r, (r.bottom - r.top) as f32 / 2.0);
        let modern = self.sync_bars();
        let panels: Vec<(RECT, f32)> = [label_rect, self.toolbar_rect.filter(|_| !modern),
            self.line_bar.rect.filter(|_| !modern), tip.as_ref().map(|t| t.1)]
            .into_iter().flatten().map(capsule).collect();
        self.dirty = self.damage(shown, &panels);
        if !panels.is_empty() {
            {
                let g = Gfx::new(dc);
                for (r, rad) in &panels {
                    g.glass_shadow(*r, *rad, sc);
                }
            }
            for (r, rad) in &panels {
                self.acrylic(*r, *rad);
            }
        }

        {
            let g = Gfx::new(dc);
            // Arrow being placed by clicks: a dot at the start, then a faint preview to the pointer.
            if let Some(sel) = self.sel {
                g.clip(sel);
                let faint = (INK & 0x00FF_FFFF) | 0xB3 << 24;
                if let Some(arrow) = self.pending_arrow {
                    arrow.draw(&g, faint);
                } else if let Some(mut gesture) = self.arrow_start {
                    g.ellipse(gesture.start, 3.0 * self.scale, faint, None);
                    if let Some(arrow) = gesture.mark(P::of(clamp_point(self.mouse, &sel)), sel) {
                        arrow.draw(&g, faint);
                    }
                }
                gp::GdipResetClip(g.0);
            }
            if let Some(r) = shown {
                let o = 0.75 * self.scale;
                g.rect_outline(r.left as f32 - o, r.top as f32 - o, r.right as f32 + o, r.bottom as f32 + o, ACCENT, 1.5 * self.scale);
            }
            if let Some(r) = self.sel {
                if !matches!(self.drag, Drag::Selecting(_)) && !self.marking() && !self.privacy.active() {
                    let (cx, cy) = ((r.left + r.right) as f32 / 2.0, (r.top + r.bottom) as f32 / 2.0);
                    let (l, t, rr, b) = (r.left as f32, r.top as f32, r.right as f32, r.bottom as f32);
                    for (x, y) in [(l, t), (cx, t), (rr, t), (rr, cy), (rr, b), (cx, b), (l, b), (l, cy)] {
                        g.ellipse(P { x, y }, 4.0 * self.scale, 0xFFFFFFFF, Some((ACCENT, 1.2 * self.scale)));
                    }
                }
            }
            if !modern && self.toolbar_rect.is_some() {
                self.line_bar.paint(&g, self.dark, self.scale);
                self.paint_buttons(&g);
            }
        }

        // Text and icons (GDI, after GDI+ is done with the DC).
        SetBkMode(dc, TRANSPARENT);
        if !modern { self.line_bar.value_label(dc, self.font, self.dark); }
        if let (Some(text), Some(mut lr)) = (label, label_rect) {
            let old = SelectObject(dc, self.font.into());
            SetTextColor(dc, if self.dark { rgb(255, 255, 255) } else { rgb(28, 28, 30) });
            DrawTextW(dc, &mut wide(&text), &mut lr, DT_CENTER | DT_VCENTER | DT_SINGLELINE);
            SelectObject(dc, old);
        }
        if !modern && self.toolbar_rect.is_some() {
            let old = SelectObject(dc, self.icons.into());
            self.for_icons(|mut r, glyph, argb| {
                SetTextColor(dc, rgb((argb >> 16) as u8, (argb >> 8) as u8, argb as u8));
                DrawTextW(dc, &mut [glyph], &mut r, DT_CENTER | DT_VCENTER | DT_SINGLELINE);
            });
            SelectObject(dc, old);
        }
        if let Some((text, mut tr)) = tip {
            let old = SelectObject(dc, self.font.into());
            SetTextColor(dc, if self.dark { rgb(240, 240, 240) } else { rgb(28, 28, 30) });
            DrawTextW(dc, &mut wide(&text), &mut tr, DT_CENTER | DT_VCENTER | DT_SINGLELINE);
            SelectObject(dc, old);
        }
        self.paint_inplace_status(dc);
        if !self.picker.rows.is_empty() { self.draw_colors(dc); }
        let _ = BitBlt(target, 0, 0, w, h, Some(dc), 0, 0, SRCCOPY);
    }

    // ----- input

    fn selected(&self, item: Item) -> bool {
        matches!(item, Item::Tool(t) if Some(t) == self.tool) || (item == Item::Mask && self.privacy.active())
    }

    fn enabled(&self, item: Item) -> bool {
        match item {
            Item::Cancel => true,
            Item::Undo => self.can_undo(),
            Item::Mask => !matches!(self.privacy, Privacy::Reading(_)),
            Item::Record if crate::record::active() => true,
            Item::Copy => self.permits(Action::Copy),
            Item::Edit => self.permits(Action::Edit),
            Item::Pin => self.permits(Action::Pin),
            Item::Ocr => self.permits(Action::Text),
            Item::Save => self.permits(Action::Save),
            Item::Palette | Item::Record | Item::Long | Item::Translate => !self.privacy.active(),
            _ => !self.privacy.locked(),
        }
    }

    fn start_mask(&mut self) {
        let Some(sel) = self.sel else { return };
        if !matches!(self.drag, Drag::None) || self.seg_drag || self.pressed.is_some() { return; }
        if matches!(self.privacy, Privacy::Reading(_) | Privacy::Covered { .. }) { return; }
        self.set_tool(None);
        self.masks = MaskSources::default();
        self.inplace = None;
        self.comparing = false;
        self.tip = None;
        let (w, h) = (sel.right - sel.left, sel.bottom - sel.top);
        if w < 2 || h < 2 { return; }
        let bgra = unsafe { crop(self.src.pixels(), self.w, sel.left, sel.top, sel.right, sel.bottom) };
        unsafe { SetTimer(Some(self.hwnd), MASK_TIMER, 30_000, None); }
        let handle = self.hwnd.0 as isize;
        self.privacy = Privacy::Reading(crate::quick::start(bgra, w as u32, h as u32, move || unsafe {
            let _ = PostMessageW(Some(HWND(handle as *mut _)), WM_APP_MASK, WPARAM(0), LPARAM(0));
        }));
    }

    fn take_mask(&mut self) {
        let (Privacy::Reading(scan), Some(sel)) = (&self.privacy, self.sel) else { return };
        if let Ok(result) = scan.result.try_recv() {
            unsafe { let _ = KillTimer(Some(self.hwnd), MASK_TIMER); }
            self.privacy = Privacy::complete(result, sel, self.marks.len());
            self.masks = MaskSources::default();
        }
    }

    fn toolbar_tapped(&mut self, item: Item) {
        match item {
            Item::Tool(t) => self.toggle(t),
            Item::Undo => self.undo(),
            Item::Save => self.perform(Action::Save),
            Item::Edit => self.perform(Action::Edit),
            Item::Cancel => self.finish(None),
            Item::Copy => self.perform(Action::Copy),
            Item::Palette => self.pick_color(),
            Item::Mask => self.start_mask(),
            Item::Ocr => self.perform(Action::Text),
            Item::Translate => self.start_inplace(),
            Item::Pin => self.perform(Action::Pin),
            Item::Long => self.perform(Action::Long),
            Item::Record if crate::record::active() => {
                crate::record::stop();
                self.finish(None);
            }
            Item::Record => self.perform(Action::Record),
        }
    }

    /// 原位翻译 (T): reads the selection's paragraphs and translates them on a worker thread;
    /// the translations appear over the originals as they come (WM_APP_INPLACE). T again: off.
    fn start_inplace(&mut self) {
        if self.privacy.active() { return; }
        if self.inplace.is_some() {
            self.masks = MaskSources::default();
            self.inplace = None;
            return;
        }
        self.inplace_target = None;
        self.run_inplace();
    }

    /// Translates again into the language picked on the status.
    fn retarget_inplace(&mut self, code: &'static str) {
        self.inplace = None;
        self.inplace_target = Some(code);
        self.run_inplace();
    }

    fn run_inplace(&mut self) {
        unsafe { let _ = KillTimer(Some(self.hwnd), TRANSLATION_TIMER); }
        self.masks = MaskSources::default();
        let Some(sel) = self.sel else { return };
        self.commit_pending_arrow();
        self.tool = None;
        let Some(shot) = (unsafe { self.output(Action::Copy, sel) }) else { return };
        let (tx, inbox) = std::sync::mpsc::channel();
        self.inplace_face = face_now(self.inplace_target);
        let target = self.inplace_target;
        self.inplace = Some(InPlaceShot { inbox: Some(inbox), sel, status: InPlaceStatus::Reading, blocks: Vec::new(), translated: Vec::new(), fits: Vec::new() });
        let hwnd = self.hwnd.0 as isize;
        std::thread::spawn(move || {
            let post = |m: InPlaceMsg| -> bool {
                if tx.send(m).is_err() { return false; }
                unsafe {
                    PostMessageW(Some(HWND(hwnd as *mut _)), WM_APP_INPLACE, WPARAM(0), LPARAM(0)).is_ok()
                }
            };
            let (w, h) = (shot.width, shot.height);
            let r = crate::translate::translate_overlay_image(
                shot.rgba,
                w,
                h,
                target,
                |pixels, paras| post(InPlaceMsg::Blocks(blocks_of(pixels, w, h, paras))),
                &|so_far| post(InPlaceMsg::Partial(so_far.to_vec())),
            );
            post(InPlaceMsg::Done(r.map(|(done, target, _)| (done, target))));
        });
    }

    fn take_inplace(&mut self) {
        let Some(ip) = &mut self.inplace else { return };
        let Some(inbox) = &ip.inbox else { return };
        let mut changed = false;
        for m in inbox.try_iter() {
            match m {
                InPlaceMsg::Blocks(b) => {
                    ip.blocks = b;
                    ip.status = InPlaceStatus::Translating;
                    unsafe { SetTimer(Some(self.hwnd), TRANSLATION_TIMER, 5000, None); }
                }
                InPlaceMsg::Partial(t) => ip.translated = t,
                InPlaceMsg::Done(Ok((t, target))) => {
                    ip.translated = t;
                    ip.status = InPlaceStatus::Done { target };
                    self.inplace_face = face_for(target);
                }
                InPlaceMsg::Done(Err(e)) => {
                    ip.translated.clear();
                    ip.status = InPlaceStatus::Failed(e);
                }
            }
            changed = true;
        }
        if changed {
            if matches!(ip.status, InPlaceStatus::Done { .. } | InPlaceStatus::Failed(_)) {
                unsafe { let _ = KillTimer(Some(self.hwnd), TRANSLATION_TIMER); }
                ip.inbox = None;
            }
            self.masks = MaskSources::default();
            self.fit_inplace();
        }
    }

    /// Lays out the translations, measuring with the face they are drawn in.
    fn fit_inplace(&mut self) {
        let face = self.inplace_face;
        let dc = self.back.dc;
        let Some(ip) = self.inplace.as_mut() else { return };
        let width = (ip.sel.right - ip.sel.left) as f32;
        ip.fits = fits_for(dc, face, &ip.blocks, &ip.translated, width);
    }

    /// Test builds: the toolbar as last painted (a strip just around it, none of the selection),
    /// to `TEST_OUT`.
    /// Test builds: a strip around the 原位翻译 status and its language picker, to `out`.
    unsafe fn test_dump_picker(&mut self, out: &str) {
        let Some(t) = self.inplace_track else { return };
        let (x0, y0) = ((t.left - self.px(300.0)).max(0), (t.top - self.px(26.0)).max(0));
        let (x1, y1) = ((t.right + self.px(24.0)).min(self.w), (t.bottom + self.px(26.0)).min(self.h));
        let _ = GdiFlush();
        if x1 <= x0 || y1 <= y0 { return; }
        let rgba = rgba_region(self.back.pixels(), self.w, RECT { left: x0, top: y0, right: x1, bottom: y1 });
        if let Ok(png) = crate::encode_png((x1 - x0) as u32, (y1 - y0) as u32, &rgba) {
            crate::test_png(out, png);
        }
    }

    unsafe fn test_dump(&mut self) {
        let Some(bar) = self.toolbar_rect else { return };
        let m = self.px(30.0);
        let (x0, y0) = ((bar.left - m).max(0), (bar.top - m).max(0));
        let (x1, y1) = ((bar.right + m).min(self.w), (bar.bottom + m).min(self.h));
        let _ = GdiFlush();
        if x1 <= x0 || y1 <= y0 { return; }
        let rgba = rgba_region(self.back.pixels(), self.w, RECT { left: x0, top: y0, right: x1, bottom: y1 });
        if let Ok(png) = crate::encode_png((x1 - x0) as u32, (y1 - y0) as u32, &rgba) {
            crate::test_png(TEST_OUT, png);
        }
    }

    /// Acrylic (glass::acrylic) at `r` on the back buffer, made from the frozen screen behind it.
    unsafe fn acrylic(&mut self, r: RECT, radius: f32) {
        let (w, h) = (r.right - r.left, r.bottom - r.top);
        if w < 4 || h < 4 {
            return;
        }
        let index = match self.glass_cache.iter().position(|(c, _)| *c == r) {
            Some(i) => i,
            None => {
                // The screen around the panel (room for the blur).
                let m = crate::glass::reach(self.scale);
                let (x0, y0) = ((r.left - m).max(0), (r.top - m).max(0));
                let (x1, y1) = ((r.right + m).min(self.w), (r.bottom + m).min(self.h));
                if x1 <= x0 || y1 <= y0 { return; }
                let back = crop(self.src.pixels(), self.w, x0, y0, x1, y1);
                let (bw, bh) = ((x1 - x0) as usize, (y1 - y0) as usize);
                let g = crate::glass::acrylic(&back, bw, bh, (r.left - x0) as usize, (r.top - y0) as usize, w as usize, h as usize, radius, self.scale, self.dark);
                if self.glass_cache.len() > 24 {
                    self.glass_cache.clear();
                }
                self.glass_cache.push((r, g));
                self.glass_cache.len() - 1
            }
        };
        let _ = GdiFlush();
        let (sw, sh) = (self.w, self.h);
        crate::glass::over(self.back.pixels_mut(), sw, sh, &self.glass_cache[index].1, r.left, r.top, w, h);
    }

    /// The 原位翻译 status beside the selection's top-right corner; once done, buttons to translate
    /// into another language (中 英 日 韩).
    unsafe fn paint_inplace_status(&mut self, dc: HDC) {
        self.inplace_chips.clear();
        self.inplace_track = None;
        let (Some(ip), Some(sel)) = (self.inplace.as_ref(), self.sel) else {
            self.seg_x = (f32::NAN, 0.0);
            self.seg_lift = (0.0, 0.0);
            self.seg_tick = None;
            let _ = KillTimer(Some(self.hwnd), SEG_TIMER);
            return;
        };
        let total = ip.blocks.len();
        let done = ip.translated.iter().filter(|t| t.is_some()).count();
        let failed = matches!(ip.status, InPlaceStatus::Failed(_));
        let text = match &ip.status {
            InPlaceStatus::Reading => "正在识别文字…".to_string(),
            InPlaceStatus::Waiting if done == 0 => "等待服务响应…".to_string(),
            InPlaceStatus::Translating | InPlaceStatus::Waiting => format!("正在翻译 {done}/{total} 段…"),
            InPlaceStatus::Done { target } => format!("已译为{target} · 按住 \\ 看原文"),
            InPlaceStatus::Failed(e) => format!("点语言重试 · {e}"),
        };
        let current = match &ip.status {
            InPlaceStatus::Done { target } => match *target {
                "英语" => "en",
                "日语" => "ja",
                "韩语" => "ko",
                _ => "zh",
            },
            _ => self.inplace_target.unwrap_or("zh"),
        };
        const CHIPS: [(&str, &str); 4] = [("zh", "中"), ("en", "英"), ("ja", "日"), ("ko", "韩")];
        self.inplace_current = current;
        let size = self.text_size(dc, self.font, &text);
        // The language picker, as the app's: a recessed track of four, the current one a bead of
        // glass; the picker stays while it translates, so another language can be picked any time.
        let (seg, track_h) = (self.px(30.0), self.px(26.0));
        let track_w = CHIPS.len() as i32 * seg + self.px(4.0);
        let picker_w = track_w + self.px(8.0);
        let screen = self.ui_screen();
        let lw = (size.cx.min(self.px(346.0)) + self.px(18.0) + picker_w)
            .min((screen.right - screen.left - self.px(8.0)).max(picker_w));
        let lh = (size.cy + self.px(8.0)).max(track_h + self.px(8.0));
        let mut r = RECT { left: sel.right - lw, top: sel.top - lh - self.px(6.0), right: sel.right, bottom: sel.top - self.px(6.0) };
        if r.top < screen.top + self.px(4.0) {
            r = RECT { left: sel.right - lw - self.px(6.0), top: sel.top + self.px(6.0), right: sel.right - self.px(6.0), bottom: sel.top + self.px(6.0) + lh };
        }
        let left = fit_axis(r.left, screen.left, screen.right, lw, self.px(4.0));
        let top = fit_axis(r.top, screen.top, screen.bottom, lh, self.px(4.0));
        r = RECT { left, top, right: left + lw, bottom: top + lh };
        let track = RECT { left: r.right - self.px(4.0) - track_w, top: r.top + (lh - track_h) / 2, right: r.right - self.px(4.0), bottom: r.top + (lh - track_h) / 2 + track_h };
        let mut text_rect = RECT { left: r.left + self.px(4.0), right: track.left - self.px(4.0), ..r };
        for (k, (code, _)) in CHIPS.iter().enumerate() {
            let x = track.left + self.px(2.0) + k as i32 * seg;
            self.inplace_chips.push((RECT { left: x, top: track.top, right: x + seg, bottom: track.bottom }, code));
        }
        self.inplace_track = Some(track);
        let index = CHIPS.iter().position(|(c, _)| *c == current).unwrap_or(0) as i32;
        // The bead, as glisse's segmented control: a white thumb on the current language; held,
        // it follows the pointer and lifts into a lens, on springs (step_bead).
        let first = track.left + self.px(2.0);
        let to = if self.seg_drag { (self.mouse.x - seg / 2 - first).clamp(0, track.right - self.px(2.0) - seg - first) } else { index * seg } as f32;
        let moving = self.step_bead(to);
        if moving {
            SetTimer(Some(self.hwnd), SEG_TIMER, 15, None);
        } else {
            let _ = KillTimer(Some(self.hwnd), SEG_TIMER);
        }
        let lift = self.seg_lift.0.max(0.0);
        let bead_x = first + self.seg_x.0.round() as i32;
        let bead = RECT { left: bead_x, top: track.top + self.px(2.0), right: bead_x + seg, bottom: track.bottom - self.px(2.0) };
        {
            let g = Gfx::new(dc);
            g.glass_shadow(r, (r.bottom - r.top) as f32 / 2.0, self.scale);
        }
        self.acrylic(r, (r.bottom - r.top) as f32 / 2.0);
        {
            let g = Gfx::new(dc);
            if failed {
                g.round_rect(text_rect, (r.bottom - r.top) as f32 / 2.0, 0xF0AC251E, None);
                text_rect.left += self.px(6.0);
                text_rect.right -= self.px(6.0);
            }
            // glisse's track: iOS's fill on a light page, the glass alone on a dark one; its thumb
            // white (light) or a light veil (dark), fading as it lifts.
            if !self.dark {
                g.round_rect(track, (track.bottom - track.top) as f32 / 2.0, 0x1F767680, None);
            }
            let fade = (1.0 - lift).clamp(0.0, 1.0);
            if fade > 0.0 {
                let (rgb, alpha) = if self.dark { (0x00EBEBF5u32, 0.3) } else { (0x00FFFFFF, 1.0) };
                g.round_rect(bead, (bead.bottom - bead.top) as f32 / 2.0, rgb | (((alpha * fade * 255.0) as u32) << 24), None);
            }
        }
        SetBkMode(dc, TRANSPARENT);
        let old = SelectObject(dc, self.font.into());
        let strong = if self.dark || failed { rgb(255, 255, 255) } else { rgb(28, 28, 30) };
        SetTextColor(dc, strong);
        DrawTextW(dc, &mut wide(&text), &mut text_rect, DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS | DT_NOPREFIX);
        // Every label in full colour, as glisse's segmented control.
        if failed && !self.dark { SetTextColor(dc, rgb(28, 28, 30)); }
        for ((cr, _), (_, label)) in self.inplace_chips.clone().iter().zip(CHIPS) {
            let mut rc = *cr;
            DrawTextW(dc, &mut wide(label), &mut rc, DT_CENTER | DT_VCENTER | DT_SINGLELINE);
        }
        SelectObject(dc, old);
        // Lifted, the thumb is a lens grown by glisse's amount about its centre.
        if lift > 0.01 {
            let (w0, h0) = ((bead.right - bead.left) as f32, (bead.bottom - bead.top) as f32);
            let (lw2, lh2) = (w0 + SEG_GROW.0 * self.scale * lift, h0 + SEG_GROW.1 * self.scale * lift);
            let (cx, cy) = ((bead.left + bead.right) as f32 / 2.0, (bead.top + bead.bottom) as f32 / 2.0);
            let lens = RECT { left: (cx - lw2 / 2.0).round() as i32, top: (cy - lh2 / 2.0).round() as i32, right: (cx + lw2 / 2.0).round() as i32, bottom: (cy + lh2 / 2.0).round() as i32 };
            self.lens(dc, lens, lh2 / 2.0, lift.min(1.0));
        }
    }

    /// Steps the bead's springs toward slot offset `to` (lifted while held); true while they move.
    fn step_bead(&mut self, to: f32) -> bool {
        let now = std::time::Instant::now();
        let dt = self.seg_tick.map_or(0.0, |t| now.duration_since(t).as_secs_f32().min(0.05));
        self.seg_tick = Some(now);
        if self.seg_x.0.is_nan() {
            self.seg_x = (to, 0.0);
        }
        let k = if self.seg_drag { SEG_HELD } else { SEG_REST };
        let up = if self.seg_drag { 1.0 } else { 0.0 };
        let n = (dt * 480.0).ceil() as usize;
        for _ in 0..n {
            let h = dt / n as f32;
            for (s, goal, stiff, damp) in [(&mut self.seg_x, to, k[0], k[1]), (&mut self.seg_lift, up, k[2], k[3])] {
                s.1 += (-stiff * (s.0 - goal) - damp * s.1) * h;
                s.0 += s.1 * h;
            }
        }
        let still = (self.seg_x.0 - to).abs() < 0.3 && self.seg_x.1.abs() < 6.0 && (self.seg_lift.0 - up).abs() < 0.005 && self.seg_lift.1.abs() < 0.1;
        if still {
            self.seg_x = (to, 0.0);
            self.seg_lift = (up, 0.0);
            self.seg_tick = None;
        }
        !still
    }

    /// The picker's lifted lens at `r` (glass::liquid over what is drawn there), with glisse's
    /// shadow on a light page (0 7 11 at 11 %), both as far in as its `lift`.
    unsafe fn lens(&mut self, dc: HDC, r: RECT, radius: f32, lift: f32) {
        let (w, h) = (r.right - r.left, r.bottom - r.top);
        let m = self.px(8.0);
        let (x0, y0) = ((r.left - m).max(0), (r.top - m).max(0));
        let (x1, y1) = ((r.right + m).min(self.w), (r.bottom + m).min(self.h));
        if w < 4 || h < 4 || x1 <= x0 || y1 <= y0 {
            return;
        }
        let _ = GdiFlush();
        let back = crop(self.back.pixels(), self.w, x0, y0, x1, y1);
        let (bw, bh) = ((x1 - x0) as usize, (y1 - y0) as usize);
        let glass = crate::glass::liquid(&back, bw, bh, (r.left - x0) as usize, (r.top - y0) as usize, w as usize, h as usize, radius, self.scale, self.dark, lift);
        if !self.dark {
            let g = Gfx::new(dc);
            for (grow, alpha) in [(5.5f32, 0.035f32), (3.0, 0.04), (1.0, 0.035)] {
                let (gr, dy) = (grow * self.scale, 7.0 * self.scale * lift);
                let rr = RECT { left: r.left - gr as i32, top: r.top - gr as i32 + dy as i32, right: r.right + gr as i32, bottom: r.bottom + gr as i32 + dy as i32 };
                g.round_rect(rr, radius + gr, ((alpha * lift * 255.0) as u32) << 24, None);
            }
        }
        let _ = GdiFlush();
        let (sw, sh) = (self.w, self.h);
        crate::glass::over(self.back.pixels_mut(), sw, sh, &glass, r.left, r.top, w, h);
    }

    fn can_adjust_ink(&self) -> bool {
        self.tool.is_some() && self.sel.is_some()
            && !self.privacy.locked() && !self.dragging_anything() && self.picker.rows.is_empty()
    }

    fn mouse_down(&mut self, p: POINT, double: bool) {
        let p = clamp_point(p, &self.bounds());
        if !self.picker.rows.is_empty() { return; }
        // The language picker: pressed, its bead becomes a lens that follows the pointer; the
        // language changes on release (mouse_up).
        if self.inplace.is_some() && self.inplace_track.is_some_and(|t| contains(&t, p)) {
            self.seg_drag = true;
            return;
        }
        self.tip = None;
        if self.can_adjust_ink() && self.line_bar.down(p) { return; }
        if let Some(i) = self.slot_at(p) {
            self.pressed = SLOTS[i].filter(|slot| self.enabled(slot.0)).map(|_| i);
            return;
        }
        if self.privacy.locked() { return; }
        if let (Some(tool), Some(sel)) = (self.tool, self.sel) {
            if self.edges(&sel, p) == 0 {
                if !contains(&sel, p) {
                    return;
                }
                let q = P::of(p);
                match tool {
                    Tool::Pen => {
                        self.commit_pending_arrow();
                        self.live = Some(Mark::Pen(vec![q], self.line_bar.width() as f32));
                        self.drag = Drag::Drawing;
                    }
                    Tool::Mask => {
                        self.commit_pending_arrow();
                        self.live = Some(Mark::Mask(vec![q], self.line_bar.width() as f32, self.line_bar.style.effect));
                        self.drag = Drag::Drawing;
                    }
                    Tool::Eraser => {
                        self.commit_pending_arrow();
                        self.live = Some(Mark::Erase(vec![q], self.line_bar.width() as f32));
                        self.drag = Drag::Erasing;
                    }
                    Tool::Arrow => {
                        if let Some(mut gesture) = self.arrow_start.take() {
                            self.pending_arrow = gesture.mark(q, sel);
                            self.drag = Drag::None;
                        } else {
                            self.commit_pending_arrow();
                            let shift = unsafe { GetKeyState(VK_SHIFT.0 as i32) } < 0;
                            let ink = self.line_bar.style;
                            self.drag = Drag::Arrowing(Gesture::new(q, self.line_bar.width() as f32, ink.curved != shift));
                        }
                    }
                }
                return;
            }
        }
        if self.tool.is_none() && double && self.sel.is_some_and(|s| contains(&s, p)) {
            self.perform(Action::Copy);
            return;
        }
        if self.privacy.active() { return; }
        let edges = self.sel.map(|s| self.edges(&s, p)).unwrap_or(0);
        self.drag = match self.sel {
            Some(orig) if edges != 0 => Drag::Resize { edges, orig },
            Some(orig) if self.tool.is_none() && contains(&orig, p) => Drag::Move { grab: p, orig },
            _ if self.tool.is_none() || self.sel.is_none() => Drag::Pending(p),
            _ => Drag::None,
        };
    }

    fn mouse_move(&mut self, raw: POINT) {
        let p = clamp_point(raw, &self.bounds());
        let moved = self.mouse != p;
        self.mouse = p;
        if self.sel.is_none() && matches!(self.drag, Drag::None) { self.sync_scale(); }
        if !self.picker.rows.is_empty() {
            // Redundant mouse events must not undo an arrow-key selection.
            if moved {
                if let Some(i @ 3..) = self.color_hit(p) { self.picker.current = i - 3; }
            }
            return;
        }
        match self.drag {
            Drag::None => {
                if self.sel.is_none() {
                    self.hover = self.snap(p).map(|t| t.0);
                }
                let width = self.line_bar.width();
                self.line_bar.moved(p, self.scale);
                if self.line_bar.width() != width { self.update_pending_arrow(None); }
                let h = self.slot_at(p);
                if h != self.hovered {
                    self.hovered = h;
                    self.tip = None;
                }
            }
            Drag::Drawing => {
                let Some(sel) = self.sel else { return };
                let q = P::of(clamp_point(p, &sel));
                if let Some(Mark::Pen(pts, _) | Mark::Mask(pts, _, _)) = &mut self.live {
                    if pts.last() != Some(&q) { pts.push(q); }
                }
            }
            Drag::Arrowing(mut gesture) => {
                let Some(sel) = self.sel else { return };
                self.live = gesture.mark(P::of(clamp_point(p, &sel)), sel).map(Mark::Arrow);
                self.drag = Drag::Arrowing(gesture);
            }
            Drag::Erasing => {
                let Some(sel) = self.sel else { return };
                let q = P::of(clamp_point(p, &sel));
                if let Some(Mark::Erase(pts, _)) = &mut self.live {
                    if pts.last() != Some(&q) { pts.push(q); }
                }
            }
            Drag::Pending(start) => {
                if (p.x - start.x).abs().max((p.y - start.y).abs()) > 3 {
                    self.drag = Drag::Selecting(start);
                    self.reset_marks();
                    self.set_area(Some(self.drag_rect(start, p)));
                }
            }
            Drag::Selecting(start) => self.set_area(Some(self.drag_rect(start, p))),
            Drag::Move { grab, orig } => {
                let (rw, rh) = (orig.right - orig.left, orig.bottom - orig.top);
                let x = (orig.left + p.x - grab.x).clamp(0, self.w - rw);
                let y = (orig.top + p.y - grab.y).clamp(0, self.h - rh);
                self.set_area(Some(RECT { left: x, top: y, right: x + rw, bottom: y + rh }));
            }
            Drag::Resize { edges, orig } => {
                let mut r = orig;
                if edges & LEFT != 0 {
                    r.left = p.x;
                }
                if edges & RIGHT != 0 {
                    r.right = p.x;
                }
                if edges & TOP != 0 {
                    r.top = p.y;
                }
                if edges & BOTTOM != 0 {
                    r.bottom = p.y;
                }
                let mut next = self.drag_rect(POINT { x: r.left, y: r.top }, POINT { x: r.right, y: r.bottom });
                if edges & (LEFT | RIGHT) == 0 { next.right = orig.right; }
                if edges & (TOP | BOTTOM) == 0 { next.bottom = orig.bottom; }
                self.set_area(Some(next));
            }
        }
    }

    fn mouse_up(&mut self, p: POINT) {
        self.drag_base = None;
        if !self.picker.rows.is_empty() { self.color_click(p); return; }
        let p = clamp_point(p, &self.bounds());
        let shape = self.line_bar.clicked_curve(p);
        if self.line_bar.up(p, self.scale) {
            self.update_pending_arrow(shape);
            return;
        }
        if std::mem::take(&mut self.seg_drag) {
            let picked = self.inplace_chips.iter().min_by_key(|(r, _)| ((r.left + r.right) / 2 - p.x).abs()).map(|c| c.1);
            let retry = self.inplace.as_ref().is_some_and(|ip| ip.status.retry());
            if let Some(code) = picked.filter(|c| retry || *c != self.inplace_current) {
                self.retarget_inplace(code);
            }
            return;
        }
        if let Some(i) = self.pressed.take() {
            if self.slot_at(p) == Some(i) {
                if let Some((item, _, _)) = SLOTS[i] {
                    if self.enabled(item) {
                        self.toolbar_tapped(item);
                    }
                }
            }
            return;
        }
        // Windows may coalesce the last WM_MOUSEMOVE or send no move at all.
        // Finish geometry with the release coordinates, without synthesizing a tool stroke.
        if matches!(self.drag, Drag::Pending(_) | Drag::Selecting(_) | Drag::Move { .. } | Drag::Resize { .. } | Drag::Drawing | Drag::Arrowing(_) | Drag::Erasing) {
            self.mouse_move(p);
        }
        match self.drag {
            Drag::Erasing => {
                // Only a path that wiped something becomes an undo step.
                if let Some(Mark::Erase(pts, width)) = self.live.take() {
                    if self.wipes_anything(&pts, width) {
                        self.marks.push(Mark::Erase(pts, width));
                    }
                }
            }
            Drag::Drawing => {
                if let Some(m) = self.live.take() {
                    self.marks.push(m);
                }
            }
            Drag::Arrowing(start) => match self.live.take() {
                // Dragged: the arrow is done.
                Some(m @ Mark::Arrow(..)) => self.marks.push(m),
                // A click: wait for the second point.
                _ => self.arrow_start = Some(start),
            },
            Drag::Pending(_) => {
                // A click without dragging takes the window (or screen) under the pointer.
                if self.sel.is_none() {
                    if let Some((rect, window)) = self.snap(p) {
                        self.sel = Some(rect);
                        self.clicked_window = window;
                    }
                }
            }
            _ => {}
        }
        self.drag = Drag::None;
        if let Some(s) = self.sel {
            if s.right - s.left < 2 || s.bottom - s.top < 2 {
                self.set_area(None);
                self.hover = self.snap(p).map(|t| t.0);
                self.reset_marks();
            }
        }
        self.sync_scale();
    }

    /// Right click confirms an arrow placed by clicks; otherwise it drops the tool, then the
    /// selection, or leaves when there is none.
    fn right_click(&mut self) {
        if !self.picker.rows.is_empty() { self.picker = colors::Picker::default(); return; }
        if self.pending_arrow.is_some() {
            self.commit_pending_arrow();
        } else if self.arrow_start.is_some() {
            self.arrow_start = None;
        } else if self.tool.is_some() {
            self.set_tool(None);
        } else if self.sel.is_some() {
            self.set_area(None);
            self.hover = self.snap(self.mouse).map(|t| t.0);
            self.drag = Drag::None;
            self.reset_marks();
        } else {
            self.finish(None);
        }
    }

    fn cursor(&self) -> PCWSTR {
        if !self.picker.rows.is_empty() { return IDC_ARROW; }
        let p = self.mouse;
        if self.inplace_track.is_some_and(|r| contains(&r, p)) { return IDC_ARROW; }
        if let Some(cursor) = self.line_bar.cursor(p) { return cursor; }
        if self.toolbar_rect.is_some_and(|r| contains(&r, p)) {
            return IDC_ARROW;
        }
        if self.privacy.active() { return if self.tool.is_some() { IDC_CROSS } else { IDC_ARROW }; }
        match self.drag {
            Drag::Move { .. } => return IDC_SIZEALL,
            Drag::Resize { edges, .. } => return edge_cursor(edges),
            Drag::None => {}
            _ => return IDC_CROSS,
        }
        if let Some(r) = self.sel {
            let e = self.edges(&r, p);
            if e != 0 {
                return edge_cursor(e);
            }
            if contains(&r, p) {
                return if self.tool.is_some() { IDC_CROSS } else { IDC_SIZEALL };
            }
        }
        IDC_CROSS
    }

    fn key(&mut self, vk: u16) {
        if vk == 0 { return; }
        let ctrl = unsafe { GetKeyState(VK_CONTROL.0 as i32) } < 0;
        let shift = unsafe { GetKeyState(VK_SHIFT.0 as i32) } < 0;
        let key = VIRTUAL_KEY(vk);
        if !self.picker.rows.is_empty() {
            if ctrl && vk == b'C' as u16 { self.color_key(VK_RETURN); }
            else if !ctrl { self.color_key(key); }
            return;
        }
        if !ctrl && !shift && vk == keys()[K_COLOR] && unsafe { GetKeyState(VK_MENU.0 as i32) } >= 0 { self.pick_color(); return; }
        match key {
            VK_ESCAPE => return self.finish(None),
            VK_OEM_4 | VK_OEM_6 if !ctrl && self.can_adjust_ink() => {
                self.line_bar.step(if key == VK_OEM_4 { -1 } else { 1 });
                self.update_pending_arrow(None);
                return;
            }
            VK_OEM_5 => {
                self.comparing = self.inplace.is_some();
                return;
            }
            VK_RETURN => return self.perform(Action::Copy),
            VK_LEFT | VK_RIGHT | VK_UP | VK_DOWN => {
                // Arrows nudge the selection; Shift moves 10 pt.
                let Some(r) = self.sel else { return };
                if self.privacy.active() || !self.marks.is_empty() {
                    return;
                }
                let step = if shift { self.px(10.0) } else { 1 };
                let (dx, dy) = match key {
                    VK_LEFT => (-step, 0),
                    VK_RIGHT => (step, 0),
                    VK_UP => (0, -step),
                    _ => (0, step),
                };
                let (rw, rh) = (r.right - r.left, r.bottom - r.top);
                let x = (r.left + dx).clamp(0, self.w - rw);
                let y = (r.top + dy).clamp(0, self.h - rh);
                self.set_area(Some(RECT { left: x, top: y, right: x + rw, bottom: y + rh }));
                return;
            }
            _ => {}
        }
        let letter = (vk as u8).to_ascii_lowercase() as char;
        let k = keys();
        let record = !ctrl && vk == k[K_RECORD];
        // While recording (the overlay opened to show a screenshot in the video), 录屏's key ends it.
        if record && crate::record::active() {
            crate::record::stop();
            self.finish(None);
            return;
        }
        // 录屏 with nothing selected: the whole screen under the mouse.
        if record && self.sel.is_none() {
            self.set_area(Some(self.monitor_of(self.mouse)));
            self.finish(Some(Action::Record));
            return;
        }
        if ctrl {
            match letter {
                'c' => self.perform(Action::Copy),
                's' => self.perform(Action::Save),
                'z' => self.undo(),
                _ => {}
            }
        } else if self.sel.is_some() {
            match k.iter().position(|&x| x == vk) {
                Some(K_MASK) => self.start_mask(),
                Some(K_EDIT) => self.perform(Action::Edit),
                Some(K_OCR) => self.perform(Action::Text),
                Some(K_TRANSLATE) => self.start_inplace(),
                Some(K_PIN) => self.perform(Action::Pin),
                Some(K_LONG) => self.perform(Action::Long),
                Some(K_RECORD) => self.perform(Action::Record),
                // A user-assigned capture shortcut always wins over these tool defaults.
                None if !shift && (65..=90).contains(&vk) && !self.privacy.locked() && !self.dragging_anything() => match letter {
                    'b' => self.toggle(Tool::Pen),
                    'v' => self.toggle(Tool::Arrow),
                    'm' => self.toggle(Tool::Mask),
                    'x' => self.toggle(Tool::Eraser),
                    _ => {}
                },
                _ => {}
            }
        }
    }
}

fn edge_cursor(e: u8) -> PCWSTR {
    match e {
        e if e == LEFT | TOP || e == RIGHT | BOTTOM => IDC_SIZENWSE,
        e if e == RIGHT | TOP || e == LEFT | BOTTOM => IDC_SIZENESW,
        e if e & (LEFT | RIGHT) != 0 => IDC_SIZEWE,
        _ => IDC_SIZENS,
    }
}

const MASK_TIMER: usize = 9;
const TRANSLATION_TIMER: usize = 10;
const TIP_TIMER: usize = 1;

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    let redraw = || {
        let _ = InvalidateRect(Some(hwnd), None, false);
    };
    match msg {
        WM_ERASEBKGND => return LRESULT(1),
        WM_PAINT => {
            let mut ps = PAINTSTRUCT::default();
            let dc = BeginPaint(hwnd, &mut ps);
            with(|o| {
                let r = ps.rcPaint;
                let brush = o.brush_cursor();
                if r == o.bounds() || (!o.bars.visible() && o.color_lens().is_none() && brush.is_none()) {
                    o.paint(dc);
                } else {
                    let _ = BitBlt(dc, r.left, r.top, r.right-r.left, r.bottom-r.top, Some(o.back.dc), r.left, r.top, SRCCOPY);
                }
                if let Some(lens) = o.color_lens() { o.draw_lens(dc, lens); }
                if brush.is_some() { o.draw_brush_cursor(dc); }
            });
            let _ = EndPaint(hwnd, &ps);
            return LRESULT(0);
        }
        WM_SETCURSOR => {
            if let Some(c) = with(|o| o.cursor()) {
                if let Ok(cur) = LoadCursorW(None, c) {
                    SetCursor(Some(cur));
                }
            }
            return LRESULT(1);
        }
        WM_MOUSEWHEEL => {
            let delta = (wp.0 >> 16) as i16 as i32;
            if with(|o| o.wheel_ink(delta)) == Some(true) { redraw(); }
            return LRESULT(0);
        }
        WM_MOUSEMOVE => {
            let Some((before, after, changed)) = with(|o| {
                let (button, hover) = (o.hovered, o.hover);
                let line = (o.line_bar.hover, o.line_bar.style);
                let had_tip = o.tip.is_some() || o.line_bar.has_tip();
                let old_cursor = o.brush_cursor();
                let (old_lens, old_row, old_scale) = (o.color_lens(), o.picker.current, o.scale);
                o.mouse_move(point(lp));
                if let (Some(old),Some(new)) = (old_lens,o.color_lens()) {
                    if hover == o.hover {
                        let _ = InvalidateRect(Some(hwnd),Some(&old),false);
                        let _ = InvalidateRect(Some(hwnd),Some(&new),false);
                    }
                }
                // The pointer itself is drawn by Windows. While hovering a static selection,
                // rebuilding and copying the entire virtual desktop changes no pixels.
                let moved = button != o.hovered || line.0 != o.line_bar.hover;
                let changed = old_scale != o.scale || old_row != o.picker.current || hover != o.hover || o.dragging_anything()
                    || o.arrow_start.is_some() || o.seg_drag || line.1 != o.line_bar.style
                    || (moved && (had_tip || !o.update_bar_hover()));
                if !changed {
                    let new_cursor = o.brush_cursor();
                    if old_cursor != new_cursor {
                        for r in [old_cursor, new_cursor].into_iter().flatten() {
                            let _ = InvalidateRect(Some(hwnd), Some(&r), false);
                        }
                    }
                }
                ((button, line.0), (o.hovered, o.line_bar.hover), changed)
            }) else { return LRESULT(0) };
            if after != before {
                let _ = KillTimer(Some(hwnd), TIP_TIMER);
                if after.0.is_some() || after.1.is_some() {
                    SetTimer(Some(hwnd), TIP_TIMER, 600, None);
                }
            }
            if changed { redraw(); }
        }
        WM_TIMER if wp.0 == TRANSLATION_TIMER => {
            let _ = KillTimer(Some(hwnd), TRANSLATION_TIMER);
            with(|o| {
                if let Some(ip) = &mut o.inplace {
                    if matches!(ip.status, InPlaceStatus::Translating) {
                        ip.status = InPlaceStatus::Waiting;
                    }
                }
            });
            redraw();
            return LRESULT(0);
        }
        WM_TIMER if wp.0 == MASK_TIMER => {
            let _ = KillTimer(Some(hwnd), MASK_TIMER);
            with(|o| {
                if matches!(o.privacy, Privacy::Reading(_)) {
                    o.privacy = Privacy::Blocked("识别中断或超时");
                }
            });
            redraw();
            return LRESULT(0);
        }
        WM_TIMER if wp.0 == TEST_TIMER => {
            let _ = KillTimer(Some(hwnd), TEST_TIMER);
            match TEST_PICKER.load(Ordering::Relaxed) {
                // The picker at rest; then its bead pressed and dragged between 英 and 日.
                1 => {
                    with(|o| o.test_dump_picker(TEST_PICKER_OUT[0]));
                    TEST_PICKER.store(2, Ordering::Relaxed);
                    with(|o| {
                        if let (Some(a), Some(b)) = (o.inplace_chips.get(1), o.inplace_chips.get(2)) {
                            o.mouse = POINT { x: (a.0.left + a.0.right) / 2 + (b.0.left - a.0.left) * 2 / 5, y: (a.0.top + a.0.bottom) / 2 };
                        }
                        o.seg_drag = true;
                    });
                    let _ = InvalidateRect(Some(hwnd), None, false);
                    SetTimer(Some(hwnd), TEST_TIMER, 500, None);
                }
                2 => {
                    with(|o| o.test_dump_picker(TEST_PICKER_OUT[1]));
                    TEST_PICKER.store(0, Ordering::Relaxed);
                    with(|o| o.seg_drag = false);
                    with(|o| o.finish(None));
                }
                _ => {
                    with(|o| o.test_dump());
                    with(|o| o.finish(None));
                }
            }
            return LRESULT(0);
        }
        WM_TIMER if wp.0 == SEG_TIMER => {
            redraw();
            return LRESULT(0);
        }
        WM_TIMER if wp.0 == TIP_TIMER => {
            let _ = KillTimer(Some(hwnd), TIP_TIMER);
            with(|o| { o.tip = o.hovered; o.line_bar.show_tip(); });
            redraw();
        }
        WM_LBUTTONDOWN | WM_LBUTTONDBLCLK => {
            SetCapture(hwnd);
            with(|o| o.mouse_down(point(lp), msg == WM_LBUTTONDBLCLK));
            redraw();
        }
        WM_LBUTTONUP => {
            let _ = ReleaseCapture();
            with(|o| o.mouse_up(point(lp)));
            redraw();
        }
        WM_RBUTTONDOWN => {
            with(|o| o.right_click());
            redraw();
        }
        WM_KEYDOWN | WM_SYSKEYDOWN => {
            // A key an input method took first arrives as VK_PROCESSKEY: ask for the real one.
            let vk = if wp.0 as u16 == VK_PROCESSKEY.0 { windows::Win32::UI::Input::Ime::ImmGetVirtualKey(hwnd) as u16 } else { wp.0 as u16 };
            // Holding Enter while waiting for OCR must never confirm the eventual result.
            if lp.0 & (1 << 30) == 0 || vk == b'Z' as u16 || matches!(VIRTUAL_KEY(vk), VK_LEFT | VK_RIGHT | VK_UP | VK_DOWN | VK_OEM_4 | VK_OEM_6) {
                with(|o| o.key(vk));
            }
            redraw();
        }
        WM_APP_MASK => {
            with(|o| o.take_mask());
            redraw();
            return LRESULT(0);
        }
        WM_APP_INPLACE => {
            with(|o| o.take_inplace());
            redraw();
            return LRESULT(0);
        }
        WM_KEYUP if wp.0 as u16 == VK_OEM_5.0 => {
            with(|o| o.comparing = false);
            redraw();
        }
        WM_ACTIVATEAPP if wp.0 == 0 => {
            // Switched away (e.g. Alt+Tab): give up, the frozen picture is stale now.
            with(|o| o.finish(None));
        }
        _ => {}
    }
    DefWindowProcW(hwnd, msg, wp, lp)
}

/// The rows `y0..y1`, columns `x0..x1` of a BGRA picture `w` pixels wide.
fn crop(px: &[u8], w: i32, x0: i32, y0: i32, x1: i32, y1: i32) -> Vec<u8> {
    let bw = ((x1 - x0) * 4) as usize;
    let mut out = Vec::with_capacity(bw * (y1 - y0) as usize);
    for y in y0..y1 {
        let i = ((y * w + x0) * 4) as usize;
        out.extend_from_slice(&px[i..i + bw]);
    }
    out
}

/// Top-down BI_RGB has an unused fourth byte, not meaningful alpha.
fn rgba_region(px: &[u8], stride: i32, r: RECT) -> Vec<u8> {
    let mut out = crop(px, stride, r.left, r.top, r.right, r.bottom);
    for p in out.as_chunks_mut::<4>().0 {
        p.swap(0, 2);
        p[3] = 255;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn background_repair_never_touches_new_selection() {
        unsafe {
            let mut src = Surface::new(40, 24).unwrap();
            let mut out = Surface::new(40, 24).unwrap();
            src.pixels_mut().fill(255);
            let dirty = RECT { left: 3, top: 2, right: 30, bottom: 17 };
            for x in [-20, 0, 3, 7, 13, 20, 30, 37] {
                for y in [-3, 0, 2, 6, 13, 17, 20] {
                    let shown = RECT { left:x, top:y, right:x+16, bottom:y+11 };
                    out.pixels_mut().fill(71);
                    out.restore_background(&src, dirty, Some(shown));
                    for (i,p) in out.pixels().as_chunks::<4>().0.iter().enumerate() {
                        let q = POINT {x: i as i32 % 40, y:i as i32 / 40};
                        let expected = if contains(&dirty,q) && !contains(&shown,q) {147} else {71};
                        assert_eq!(*p, [expected;4]);
                    }
                }
            }
        }
    }

    #[test]
    fn a_translation_must_finish_before_exporting_pixels() {
        let failed = InPlaceStatus::Failed("超时".into());
        assert!(failed.retry());
        for state in [InPlaceStatus::Reading, InPlaceStatus::Translating, InPlaceStatus::Waiting, failed] {
            for act in [Action::Copy, Action::Save, Action::Pin, Action::Edit, Action::Text] {
                assert!(!state.permits(act));
            }
            assert!(state.permits(Action::Long) && state.permits(Action::Record));
        }
        let complete = InPlaceStatus::Done { target: "英语" };
        assert!(complete.permits(Action::Copy) && !complete.retry());
    }

    #[test]
    fn failed_and_empty_masks_never_return_a_clean_shot() {
        let sel = RECT { left: 1, top: 1, right: 5, bottom: 3 };
        for result in [
            Err("识别失败"),
            Ok(crate::quick::Matches { boxes: vec![], partial: false }),
            Ok(crate::quick::Matches { boxes: vec![[4, 0, 6, 1]], partial: true }),
        ] {
            let mut state = Privacy::complete(result, sel, 0);
            for act in [Action::Copy, Action::Edit, Action::Save, Action::Pin, Action::Text, Action::Long, Action::Record] {
                assert!(!state.permits(act));
            }
            assert!(state.undo(0));
            assert!(state.permits(Action::Copy));
        }
    }

    #[test]
    fn masks_clip_to_the_selection_and_undo_as_one_step() {
        let sel = RECT { left: 2, top: 1, right: 7, bottom: 4 };
        let found = crate::quick::Matches { boxes: vec![[-5, -2, 2, 1], [3, 2, 99, 99]], partial: false };
        let mut state = Privacy::complete(Ok(found), sel, 2);
        assert!(!state.permits(Action::Record));
        assert!(!state.permits(Action::Long));
        let mut preview = vec![127; 9 * 5 * 4];
        let mut output = vec![127; 5 * 3 * 4];
        state.cover(&mut preview, 9, 0, 0);
        state.cover(&mut output, 5, 2, 1);
        assert_eq!(crop(&preview, 9, 2, 1, 7, 4), output);
        let pixels = output.as_chunks::<4>().0;
        for (idx, px) in pixels.iter().enumerate() {
            let expected = if [0, 1, 13, 14].contains(&idx) { [0, 0, 0, 255] } else { [127; 4] };
            assert_eq!(*px, expected);
        }
        assert!(!state.undo(3));
        assert!(state.undo(2));
        assert!(!state.active());
    }

    #[test]
    fn narrow_display_does_not_invert_clamp_bounds() {
        assert_eq!(fit_axis(300, -480, 0, 540, 8), -480);
        assert_eq!(fit_axis(300, 0, 545, 540, 8), 3);
        assert_eq!(fit_axis(300, 0, 600, 540, 8), 52);
    }

    #[test]
    fn frozen_dib_crop_and_png_preserve_every_rgb_sample() {
        let (w, h) = (259, 257);
        let mut dib = unsafe { Surface::new(w, h).unwrap() };
        for (i, p) in unsafe { dib.pixels_mut() }.as_chunks_mut::<4>().0.iter_mut().enumerate() {
            let (x, y) = ((i % w as usize) as u8, (i / w as usize) as u8);
            *p = [x ^ y, y, x, x.wrapping_add(y)];
        }
        let r = RECT { left: 2, top: 1, right: w, bottom: h };
        let frozen = unsafe { Surface::new(w, h).unwrap() };
        unsafe {
            BitBlt(frozen.dc, 0, 0, w, h, Some(dib.dc), 0, 0, SRCCOPY).unwrap();
            assert!(GdiFlush().as_bool());
        }
        let rgba = rgba_region(unsafe { frozen.pixels() }, w, r);
        let png = crate::encode_png(257, 256, &rgba).unwrap();
        let decoded = image::load_from_memory(&png).unwrap().into_rgba8();
        assert_eq!(decoded.dimensions(), (257, 256));
        for (x, y, pixel) in decoded.enumerate_pixels() {
            let (x, y) = ((x + 2) as u8, (y + 1) as u8);
            assert_eq!(pixel.0, [x, y, x ^ y, 255]);
        }
    }
}
