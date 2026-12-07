//! Snipaste-style screenshots, matching the Mac app: a global hotkey freezes the whole desktop,
//! the user drags a region (or clicks a window), marks it up (画笔 / 箭头 / 模糊 / 橡皮擦), then
//! copies, saves or sends it to the editor. Plain Win32 + GDI/GDI+ on its own thread, so it pops
//! up instantly and costs nothing while idle — no WebView is involved.

use std::cell::RefCell;
use std::sync::atomic::{AtomicBool, AtomicIsize, AtomicU32, Ordering};

use crate::elevate::{WM_HELPER_HOTKEY, WM_HELPER_QUIT, WM_HELPER_READY, WM_HELPER_REG, WM_HELPER_SET};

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
    /// 长截图: the selected area scrolled and stitched (the shot is just its first screen).
    Long,
    /// 录屏: the selected area recorded to a video (only `origin` and the size matter).
    Record,
}

/// A mark handed to the editor, in the captured image's pixels (top-left origin), so it stays
/// editable there.
#[derive(serde::Serialize, Clone)]
pub struct PixelMark {
    /// "pen", "arrow", "blur" or "eraser" (wipes what was drawn before it, like a real eraser).
    pub kind: &'static str,
    pub points: Vec<[f32; 2]>,
    /// Line width (or blur brush width) in pixels.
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
/// A translation job reported progress (see TRANS_INBOX).
const WM_APP_TRANS: u32 = WM_APP + 3;
/// A 原位翻译 job reported progress (see INPLACE_INBOX).
const WM_APP_INPLACE: u32 = WM_APP + 5;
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
    let t = THREAD.load(Ordering::Relaxed);
    if t == 0 {
        return false;
    }
    let before = DONE.load(Ordering::Relaxed);
    unsafe {
        let _ = PostThreadMessageW(t, WM_APP_HOTKEY2, WPARAM(mods as usize), LPARAM(vk as isize));
    }
    for _ in 0..100 {
        if DONE.load(Ordering::Relaxed) != before {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    HOTKEY2.load(Ordering::Relaxed)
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
    let t = THREAD.load(Ordering::Relaxed);
    if t == 0 {
        return;
    }
    let before = DONE.load(Ordering::Relaxed);
    unsafe {
        let _ = PostThreadMessageW(t, WM_APP_HELPER_OFF, WPARAM(0), LPARAM(0));
    }
    for _ in 0..100 {
        if DONE.load(Ordering::Relaxed) != before {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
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
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            if msg.message == WM_HELPER_HOTKEY {
                msg.message = WM_HOTKEY; // pressed while the helper holds the keys
            }
            if helper_message(&msg) {
                continue;
            }
            match msg.message {
                WM_HOTKEY if msg.wParam.0 == 2 => {
                    if SELECTION.get().is_some() {
                        std::thread::spawn(|| (SELECTION.get().unwrap())());
                    }
                }
                WM_APP_HOTKEY2 => {
                    KEYS[1].store(crate::elevate::pack(msg.wParam.0 as u32, msg.lParam.0 as u32), Ordering::Relaxed);
                    if register(2).is_some() {
                        DONE.fetch_add(1, Ordering::Relaxed);
                    }
                }
                WM_HOTKEY | WM_APP_SNIP => {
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
                _ => {}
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
    let t = THREAD.load(Ordering::Relaxed);
    if t == 0 {
        return false;
    }
    let before = DONE.load(Ordering::Relaxed);
    unsafe {
        let _ = PostThreadMessageW(t, WM_APP_HOTKEY, WPARAM(mods as usize), LPARAM(vk as isize));
    }
    // The thread is busy while the overlay is up; give it a moment otherwise.
    for _ in 0..100 {
        if DONE.load(Ordering::Relaxed) != before {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    HOTKEY.load(Ordering::Relaxed)
}

/// Opens the overlay as if the hotkey was pressed (tray menu).
/// Test builds only: the next overlay selects a rectangle in the middle by itself, saves a strip
/// around its toolbar to `TEST_OUT` (nothing else of the screen), and closes again.
static TEST_AUTO: AtomicBool = AtomicBool::new(false);
pub const TEST_OUT: &str = "E:/Projects/CatHide-Windows/.tools/shots/r2/snip-toolbar.png";
const TEST_TIMER: usize = 7;

pub fn test_auto() {
    TEST_AUTO.store(true, Ordering::Relaxed);
}

/// Test builds: like `test_auto`, but shows a finished 原位翻译 status (no text is read or sent)
/// and saves its language picker at rest, then while its bead is dragged (the lens).
static TEST_PICKER: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(0);
pub const TEST_PICKER_OUT: [&str; 2] = ["E:/Projects/CatHide-Windows/.tools/shots/r2/snip-picker-rest.png", "E:/Projects/CatHide-Windows/.tools/shots/r2/snip-picker-drag.png"];

pub fn test_picker() {
    TEST_PICKER.store(1, Ordering::Relaxed);
    TEST_AUTO.store(true, Ordering::Relaxed);
}

pub fn trigger() {
    let t = THREAD.load(Ordering::Relaxed);
    if t != 0 {
        unsafe {
            let _ = PostThreadMessageW(t, WM_APP_SNIP, WPARAM(0), LPARAM(0));
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Marks

/// Sizes in points (×DPI scale), as on the Mac.
const PEN_WIDTH: f32 = 3.0;
const ARROW_WIDTH: f32 = 3.0;
const BLUR_WIDTH: f32 = 30.0;
/// Gaussian blur strength (sigma) of the 模糊 brush.
const BLUR_SIGMA: f32 = 9.0;
const ERASER_RADIUS: f32 = 8.0;
/// Mark colour (#FF3B30) as ARGB.
const INK: u32 = 0xFFFF3B30;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Tool {
    Pen,
    Arrow,
    Blur,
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

#[derive(Clone)]
enum Mark {
    Pen(Vec<P>),
    Arrow(P, P),
    Blur(Vec<P>),
    /// Eraser path: wipes the pixels of earlier marks it passes over, back to the screenshot.
    Erase(Vec<P>),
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

/// Shaft end and head of an arrow (head points: tip, one side, notch, other side).
fn arrow_parts(a: P, b: P, width: f32) -> (P, [P; 4]) {
    let (dx, dy) = (b.x - a.x, b.y - a.y);
    let length = dx.hypot(dy).max(0.001);
    let (ux, uy) = (dx / length, dy / length);
    let head = length.min(width * 5.0);
    let half = head * 0.5;
    let base = P { x: b.x - ux * head * 0.85, y: b.y - uy * head * 0.85 };
    let back = P { x: b.x - ux * head, y: b.y - uy * head };
    (base, [b, P { x: back.x - uy * half, y: back.y + ux * half }, base, P { x: back.x + uy * half, y: back.y - ux * half }])
}

// ---------------------------------------------------------------------------------------------
// Surfaces

struct Surface {
    dc: HDC,
    bmp: HBITMAP,
    old: HGDIOBJ,
    bits: *mut u8,
    w: i32,
    h: i32,
}

impl Surface {
    unsafe fn new(w: i32, h: i32) -> Option<Surface> {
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
        let mut bits = std::ptr::null_mut();
        let Ok(bmp) = CreateDIBSection(Some(dc), &bmi, DIB_RGB_COLORS, &mut bits, None, 0) else {
            let _ = DeleteDC(dc);
            return None;
        };
        let old = SelectObject(dc, bmp.into());
        Some(Surface { dc, bmp, old, bits: bits as *mut u8, w, h })
    }

    unsafe fn pixels(&self) -> &[u8] {
        std::slice::from_raw_parts(self.bits, (self.w * self.h * 4) as usize)
    }

    unsafe fn pixels_mut(&mut self) -> &mut [u8] {
        std::slice::from_raw_parts_mut(self.bits, (self.w * self.h * 4) as usize)
    }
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

/// Gaussian blur of the whole frozen screen: worked out at half size with three box passes
/// (close to a Gaussian), then scaled back up smoothly.
unsafe fn blurred(src: &Surface, sigma: f32) -> Option<Surface> {
    let (hw, hh) = ((src.w / 2).max(1), (src.h / 2).max(1));
    let mut half = Surface::new(hw, hh)?;
    SetStretchBltMode(half.dc, HALFTONE);
    let _ = StretchBlt(half.dc, 0, 0, hw, hh, Some(src.dc), 0, 0, src.w, src.h, SRCCOPY);
    let _ = GdiFlush();
    let radius = ((sigma / 2.0).round() as usize).max(1);
    let (w, h) = (hw as usize, hh as usize);
    let px = half.pixels_mut();
    let mut line = vec![0u8; w.max(h) * 4];
    for _ in 0..3 {
        for y in 0..h {
            box_pass(&mut px[y * w * 4..(y + 1) * w * 4], 4, w, radius, &mut line);
        }
        let mut col = vec![0u8; h * 4];
        for x in 0..w {
            for y in 0..h {
                col[y * 4..y * 4 + 4].copy_from_slice(&px[(y * w + x) * 4..(y * w + x) * 4 + 4]);
            }
            box_pass(&mut col, 4, h, radius, &mut line);
            for y in 0..h {
                px[(y * w + x) * 4..(y * w + x) * 4 + 4].copy_from_slice(&col[y * 4..y * 4 + 4]);
            }
        }
    }
    let out = Surface::new(src.w, src.h)?;
    SetStretchBltMode(out.dc, HALFTONE);
    let _ = StretchBlt(out.dc, 0, 0, src.w, src.h, Some(half.dc), 0, 0, hw, hh, SRCCOPY);
    let _ = GdiFlush();
    Some(out)
}

/// One running-average box pass over `n` BGRA pixels (edges clamped).
fn box_pass(data: &mut [u8], stride: usize, n: usize, r: usize, tmp: &mut [u8]) {
    let tmp = &mut tmp[..n * stride];
    tmp.copy_from_slice(&data[..n * stride]);
    let at = |i: isize| (i.clamp(0, n as isize - 1) as usize) * stride;
    let width = (2 * r + 1) as u32;
    for c in 0..3 {
        let mut sum: u32 = (-(r as isize)..=r as isize).map(|i| tmp[at(i) + c] as u32).sum();
        for i in 0..n {
            data[i * stride + c] = (sum / width) as u8;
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

    unsafe fn on_image(img: *mut gp::GpBitmap) -> Gfx {
        let mut g = std::ptr::null_mut();
        gp::GdipGetImageGraphicsContext(img as *mut gp::GpImage, &mut g);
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
        // Softened corners, like the Mac's round line join.
        let mut pen = std::ptr::null_mut();
        gp::GdipCreatePen1(argb, 1.5, gp::UnitPixel, &mut pen);
        gp::GdipSetPenLineJoin(pen, gp::LineJoinRound);
        gp::GdipDrawPolygon(self.0, pen, v.as_ptr(), v.len() as i32);
        gp::GdipDeletePen(pen);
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

    unsafe fn rect_outline(&self, l: f32, t: f32, r: f32, b: f32, argb: u32, width: f32) {
        let mut pen = std::ptr::null_mut();
        gp::GdipCreatePen1(argb, width, gp::UnitPixel, &mut pen);
        gp::GdipDrawRectangle(self.0, pen, l, t, r - l, b - t);
        gp::GdipDeletePen(pen);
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

/// A pen that paints the blurred screen (a texture brush in overlay coordinates): overlapping
/// blur strokes just paint the same blur again, never cancel out.
struct BlurPen {
    bmp: *mut gp::GpBitmap,
    tex: *mut gp::GpTexture,
    pen: *mut gp::GpPen,
}

impl BlurPen {
    unsafe fn new(blur: &Surface, width: f32) -> BlurPen {
        const PIXEL_FORMAT_32BPP_RGB: i32 = 0x0002_2009;
        let mut bmp = std::ptr::null_mut();
        gp::GdipCreateBitmapFromScan0(blur.w, blur.h, blur.w * 4, PIXEL_FORMAT_32BPP_RGB, Some(blur.bits as *const u8), &mut bmp);
        let mut tex = std::ptr::null_mut();
        gp::GdipCreateTexture(bmp as *mut gp::GpImage, gp::WrapModeClamp, &mut tex);
        let mut pen = std::ptr::null_mut();
        gp::GdipCreatePen2(tex as *mut gp::GpBrush, width, gp::UnitPixel, &mut pen);
        round_caps(pen);
        BlurPen { bmp, tex, pen }
    }
}

impl Drop for BlurPen {
    fn drop(&mut self) {
        unsafe {
            gp::GdipDeletePen(self.pen);
            gp::GdipDeleteBrush(self.tex as *mut gp::GpBrush);
            gp::GdipDisposeImage(self.bmp as *mut gp::GpImage);
        }
    }
}

unsafe fn round_caps(pen: *mut gp::GpPen) {
    gp::GdipSetPenStartCap(pen, gp::LineCapRound);
    gp::GdipSetPenEndCap(pen, gp::LineCapRound);
    gp::GdipSetPenLineJoin(pen, gp::LineJoinRound);
}

unsafe fn stroke_path(g: &Gfx, pen: *mut gp::GpPen, pts: &[P]) {
    let mut v: Vec<gp::PointF> = pts.iter().map(|p| gp::PointF { X: p.x, Y: p.y }).collect();
    if v.len() == 1 {
        v.push(gp::PointF { X: v[0].X + 0.01, Y: v[0].Y });
    }
    if !v.is_empty() {
        gp::GdipDrawLines(g.0, pen, v.as_ptr(), v.len() as i32);
    }
}

/// Draws the marks onto `dc`, whose (0, 0) is overlay point (`ox`, `oy`), clipped to `clip`
/// (overlay coordinates). Blur below ink, as on the Mac. Eraser paths wipe the earlier marks
/// they cross back to the screenshot, pixel by pixel.
unsafe fn draw_marks(dc: HDC, ox: i32, oy: i32, clip: RECT, marks: &[Mark], blur: Option<&Surface>, scale: f32) {
    let local = RECT { left: clip.left - ox, top: clip.top - oy, right: clip.right - ox, bottom: clip.bottom - oy };
    let g = Gfx::new(dc);
    g.clip(local);
    g.translate(-(ox as f32), -(oy as f32));
    let blur_pen = blur.filter(|_| marks.iter().any(|m| matches!(m, Mark::Blur(_)))).map(|b| BlurPen::new(b, BLUR_WIDTH * scale));
    if !marks.iter().any(|m| matches!(m, Mark::Erase(_))) {
        // Nothing to wipe: draw straight onto the target.
        if let Some(bp) = &blur_pen {
            for m in marks {
                if let Mark::Blur(pts) = m {
                    stroke_path(&g, bp.pen, pts);
                }
            }
        }
        for m in marks {
            draw_ink(&g, m, scale);
        }
        return;
    }
    // With an eraser: blur and ink each go to a transparent layer the size of the clip, in
    // order, the eraser clearing both; then the layers are laid over the screenshot.
    let (w, h) = ((clip.right - clip.left).max(1), (clip.bottom - clip.top).max(1));
    const PIXEL_FORMAT_32BPP_PARGB: i32 = 0x000E_200B;
    let mut layers = [std::ptr::null_mut(), std::ptr::null_mut()];
    for l in layers.iter_mut() {
        gp::GdipCreateBitmapFromScan0(w, h, 0, PIXEL_FORMAT_32BPP_PARGB, None, l);
    }
    {
        let lg = layers.map(|l| {
            let lg = Gfx::on_image(l);
            gp::GdipGraphicsClear(lg.0, 0);
            lg.translate(-(clip.left as f32), -(clip.top as f32));
            lg
        });
        let mut eraser = std::ptr::null_mut();
        gp::GdipCreatePen1(0, ERASER_RADIUS * 2.0 * scale, gp::UnitPixel, &mut eraser);
        round_caps(eraser);
        for m in marks {
            match m {
                Mark::Blur(pts) => {
                    if let Some(bp) = &blur_pen {
                        stroke_path(&lg[0], bp.pen, pts);
                    }
                }
                Mark::Erase(pts) => {
                    for l in &lg {
                        gp::GdipSetCompositingMode(l.0, gp::CompositingModeSourceCopy);
                        stroke_path(l, eraser, pts);
                        gp::GdipSetCompositingMode(l.0, gp::CompositingModeSourceOver);
                    }
                }
                _ => draw_ink(&lg[1], m, scale),
            }
        }
        gp::GdipDeletePen(eraser);
    }
    gp::GdipSetPixelOffsetMode(g.0, gp::PixelOffsetModeNone);
    gp::GdipSetInterpolationMode(g.0, gp::InterpolationModeNearestNeighbor);
    for l in layers {
        gp::GdipDrawImageRectI(g.0, l as *mut gp::GpImage, clip.left, clip.top, w, h);
        gp::GdipDisposeImage(l as *mut gp::GpImage);
    }
}

unsafe fn draw_ink(g: &Gfx, m: &Mark, scale: f32) {
    match m {
        Mark::Pen(pts) => g.lines(pts, INK, PEN_WIDTH * scale),
        Mark::Arrow(a, b) => draw_arrow(g, *a, *b, INK, scale),
        Mark::Blur(_) | Mark::Erase(_) => {}
    }
}

unsafe fn draw_arrow(g: &Gfx, a: P, b: P, argb: u32, scale: f32) {
    let (base, head) = arrow_parts(a, b, ARROW_WIDTH * scale);
    g.lines(&[a, base], argb, ARROW_WIDTH * scale);
    g.polygon(&head, argb);
}

// ---------------------------------------------------------------------------------------------
// Toolbar

#[derive(Clone, Copy, PartialEq, Eq)]
enum Item {
    Tool(Tool),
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
/// 长截图, 录屏, 精修 — virtual-key codes, which for A–Z and 0–9 are the upper-case characters.
pub const KEY_DEFAULTS: [u16; 6] = [b'O' as u16, b'T' as u16, b'P' as u16, b'L' as u16, b'R' as u16, b'E' as u16];
const K_OCR: usize = 0;
const K_TRANSLATE: usize = 1;
const K_PIN: usize = 2;
const K_LONG: usize = 3;
const K_RECORD: usize = 4;
const K_EDIT: usize = 5;
static OVERLAY_KEYS: std::sync::Mutex<[u16; 6]> = std::sync::Mutex::new(KEY_DEFAULTS);

pub fn set_keys(keys: [u16; 6]) {
    *OVERLAY_KEYS.lock().unwrap() = keys;
}

fn keys() -> [u16; 6] {
    *OVERLAY_KEYS.lock().unwrap()
}

/// Which of the overlay's own keys a toolbar button has.
fn key_of(item: Item) -> Option<usize> {
    match item {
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
    let Some(k) = key_of(item) else { return tip.to_string() };
    let now = keys()[k] as u8 as char;
    if item == Item::Record && crate::record::active() {
        return format!("结束录屏 ({now})");
    }
    tip.replacen(&format!("({})", KEY_DEFAULTS[k] as u8 as char), &format!("({now})"), 1)
}

/// 画笔 箭头 模糊 橡皮擦 | 撤销 | 识别文字 翻译 贴图 长截图 录屏 保存 精修 | ✕ ✓ — None is a separator.
/// Icons are Segoe Fluent Icons / MDL2 code points.
const SLOTS: [Option<(Item, u16, &str)>; 17] = [
    Some((Item::Tool(Tool::Pen), 0xE70F, "画笔")),
    Some((Item::Tool(Tool::Arrow), 0xE8AD, "箭头：拖动画出，或点两下定起点和终点后右键确认")),
    Some((Item::Tool(Tool::Blur), 0xEB42, "模糊")),
    Some((Item::Tool(Tool::Eraser), 0xE75C, "橡皮擦")),
    None,
    Some((Item::Undo, 0xE7A7, "撤销 (Ctrl+Z)")),
    None,
    Some((Item::Ocr, 0xE8C1, "识别文字 (O)")),
    Some((Item::Translate, 0xF2B7, "翻译 (T)：译文直接替换原文")),
    Some((Item::Pin, 0xE718, "贴图 (P)：钉在屏幕上")),
    Some((Item::Long, 0xEC8F, "长截图 (L)：自动往下滚动拼接")),
    Some((Item::Record, 0xE714, "录屏 (R)：录下这块区域，点「完成」结束")),
    Some((Item::Save, 0xE74E, "保存 (Ctrl+S)")),
    Some((Item::Edit, 0xE9E9, "精修 (E)：送进猫猫藏藏继续打码")),
    None,
    Some((Item::Cancel, 0xE711, "取消 (Esc)")),
    Some((Item::Copy, 0xE8FB, "复制到剪贴板 (Enter 或双击)")),
];

// ---------------------------------------------------------------------------------------------
// 翻译: text in the selection, read by Windows OCR and translated (translate.rs), shown in a panel
// beside the selection.

enum TransState {
    Working(&'static str),
    /// The translation so far, while it streams in (the original is in `Trans::original`).
    Partial(String),
    Done(crate::translate::Translated),
    Failed(String),
}

#[derive(Clone, Copy, PartialEq)]
enum TransButton {
    CopyText,
    Retry,
    Close,
}

struct Trans {
    /// Only read the text (识别文字), no translation.
    ocr: bool,
    /// The recognised text, once known.
    original: String,
    state: TransState,
    /// The selection it was made for; moving or resizing the selection drops the panel.
    sel: RECT,
    /// Scrolled distance of a long result.
    scroll: i32,
    /// Laid out while painting, for clicks and the wheel.
    panel: Option<RECT>,
    buttons: Vec<(RECT, TransButton)>,
}

enum TransMsg {
    Recognized(String),
    /// Read and translated in one request: the text so far and its translation so far ("" while
    /// the text is still being read).
    Streaming(String, String),
    Partial(String),
    Done(Result<crate::translate::Translated, String>),
}

/// Messages from the worker thread (job number first), read on WM_APP_TRANS.
static TRANS_INBOX: std::sync::Mutex<Vec<(u32, TransMsg)>> = std::sync::Mutex::new(Vec::new());

// ---------------------------------------------------------------------------------------------
// 原位翻译 (T): each paragraph's translation painted over it inside the selection, in the colours
// around it (layout in inplace.rs); copied / saved pictures include it.

enum InPlaceStatus {
    Reading,
    Translating,
    Done { target: &'static str },
    Failed(String),
}

struct InPlaceShot {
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

static INPLACE_INBOX: std::sync::Mutex<Vec<(u32, InPlaceMsg)>> = std::sync::Mutex::new(Vec::new());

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
            // RGBA → the DIB's BGRA, top row first.
            let bgra: Vec<u8> = p.rgba.as_chunks::<4>().0.iter().flat_map(|c| [c[2], c[1], c[0], 255]).collect();
            let info = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER { biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32, biWidth: p.w, biHeight: -p.h, biPlanes: 1, biBitCount: 32, biCompression: BI_RGB.0, ..Default::default() },
                ..Default::default()
            };
            let _ = SetDIBitsToDevice(dc, ox + p.x, oy + p.y, p.w as u32, p.h as u32, 0, 0, 0, p.h as u32, bgra.as_ptr() as *const _, &info, DIB_RGB_COLORS);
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
            if b.patch.is_some() {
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
            let _ = TextOutW(dc, ox + f.line_x[k].round() as i32, y.round() as i32, &wide(line));
        }
        SelectObject(dc, old);
        let _ = DeleteObject(font.into());
    }
}

/// Puts text on the clipboard (owned by `hwnd`).
unsafe fn set_clipboard_text(hwnd: HWND, text: &str) {
    use windows::Win32::Foundation::HANDLE;
    use windows::Win32::System::DataExchange::{CloseClipboard, EmptyClipboard, OpenClipboard, SetClipboardData};
    use windows::Win32::System::Memory::{GlobalAlloc, GlobalLock, GlobalUnlock, GMEM_MOVEABLE};
    const CF_UNICODETEXT: u32 = 13;
    let wide: Vec<u16> = text.encode_utf16().chain([0]).collect();
    if OpenClipboard(Some(hwnd)).is_err() {
        return;
    }
    let _ = EmptyClipboard();
    if let Ok(h) = GlobalAlloc(GMEM_MOVEABLE, wide.len() * 2) {
        let p = GlobalLock(h) as *mut u16;
        if !p.is_null() {
            std::ptr::copy_nonoverlapping(wide.as_ptr(), p, wide.len());
            let _ = GlobalUnlock(h);
            let _ = SetClipboardData(CF_UNICODETEXT, Some(HANDLE(h.0)));
        }
    }
    let _ = CloseClipboard();
}

/// The paragraphs of a picture as 原位翻译 draws them: where, how big, the picture there with
/// the text taken out, and how the text looked (colours, bold, centred).
fn blocks_of(rgba: &[u8], w: u32, h: u32, paras: &[crate::translate::Paragraph]) -> Vec<crate::inplace::Block> {
    paras
        .iter()
        .map(|p| {
            let (bg, fg, busy) = crate::translate::colours_of(rgba, w, h, &p.rect, p.row_h);
            let look = crate::erase::look(rgba, w, h, &p.rect, &p.lines, p.row_h, bg, fg);
            let lines = if p.vertical { Vec::new() } else { p.lines.iter().map(|l| [l.x, l.y, l.w, l.h]).collect() };
            crate::inplace::Block { x: p.rect.x, y: p.rect.y, w: p.rect.w, h: p.rect.h, rows: p.rows, row_h: p.row_h, bg: look.bg, fg: look.fg, busy, lines, bold: look.bold, center: look.align == crate::erase::Align::Center, patch: look.patch }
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
    let mut bgra = rgba.to_vec();
    crate::swap_rb(&mut bgra);
    let lines = crate::detect::read_lines(&bgra, w, h, crate::translate::addon().as_deref());
    let paras = crate::translate::paragraphs_of(&lines);
    if paras.is_empty() {
        return Err("没有识别到文字".into());
    }
    let blocks = blocks_of(rgba, w, h, &paras);
    let texts: Vec<String> = paras.into_iter().map(|p| p.text).collect();
    let (translated, name, _) = crate::translate::translate_paragraphs(&texts, target, None, &|_| {})?;
    unsafe {
        let mut surface = Surface::new(w as i32, h as i32).ok_or("内存不足")?;
        surface.pixels_mut().copy_from_slice(&bgra);
        let face = face_for(name);
        let fits = fits_for(surface.dc, face, &blocks, &translated, w as f32);
        let shot = InPlaceShot { sel: RECT { left: 0, top: 0, right: w as i32, bottom: h as i32 }, status: InPlaceStatus::Done { target: name }, blocks, translated, fits };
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
    /// Drawing a pen or blur line.
    Drawing,
    /// Dragging out an arrow, or (if the mouse barely moves) the first of two clicks.
    Arrowing(P),
    /// Wiping marks away along a path.
    Erasing,
}

const LEFT: u8 = 1;
const TOP: u8 = 2;
const RIGHT: u8 = 4;
const BOTTOM: u8 = 8;

struct Overlay {
    w: i32,
    h: i32,
    /// The virtual screen's top-left: overlay (0, 0) on the screen.
    origin: POINT,
    src: Surface,
    dim: Surface,
    back: Surface,
    /// Blurred copy of the screen, made the first time the 模糊 brush is used.
    blur: Option<Surface>,
    /// Window frames (top first) then monitors, in overlay coordinates: click-to-pick targets.
    targets: Vec<RECT>,
    monitors: Vec<RECT>,
    /// The windows among the targets (overlay coordinates, top first), for 录屏 of one window.
    windows: Vec<(RECT, isize)>,
    scale: f32,
    font: HFONT,
    icons: HFONT,
    /// Translation panel text: the translation, and the smaller original / labels.
    body_font: HFONT,
    small_font: HFONT,
    hwnd: HWND,
    trans: Option<Trans>,
    /// Bumped for every translation, so a late answer for an old one is ignored.
    trans_job: u32,
    /// 原位翻译 of the selection, and its job number (as `trans_job`).
    inplace: Option<InPlaceShot>,
    inplace_job: u32,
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

    tool: Option<Tool>,
    marks: Vec<Mark>,
    /// Earlier states of `marks`, for 撤销 (also brings back what the eraser removed).
    history: Vec<Vec<Mark>>,
    /// The line being drawn right now.
    live: Option<Mark>,
    /// Arrow by clicks: first point set, waiting for the second.
    arrow_start: Option<P>,
    /// Arrow by clicks: both points set, waiting for a right click (or any other action).
    pending_arrow: Option<(P, P)>,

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
    OVERLAY.with(|o| o.borrow_mut().as_mut().map(f))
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

fn clamp_point(p: POINT, r: &RECT) -> POINT {
    POINT { x: p.x.clamp(r.left, (r.right - 1).max(r.left)), y: p.y.clamp(r.top, (r.bottom - 1).max(r.top)) }
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().collect()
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
    let _ = EnumDisplayMonitors(None, None, Some(collect_monitor), LPARAM(&mut monitors as *mut Vec<RECT> as isize));
    let src = Surface::new(w, h)?;
    let screen = GetDC(None);
    let _ = BitBlt(src.dc, 0, 0, w, h, Some(screen), origin.x, origin.y, SRCCOPY | CAPTUREBLT);
    ReleaseDC(None, screen);
    let mut dim = Surface::new(w, h)?;
    for (o, i) in dim.pixels_mut().iter_mut().zip(src.pixels()) {
        *o = ((*i as u32 * 148) >> 8) as u8; // black at 42 %
    }
    let back = Surface::new(w, h)?;

    let shift = |r: RECT| clip(RECT { left: r.left - origin.x, top: r.top - origin.y, right: r.right - origin.x, bottom: r.bottom - origin.y }, w, h);
    let monitors: Vec<RECT> = monitors.into_iter().map(shift).collect();
    let windows: Vec<(RECT, isize)> = targets.into_iter().map(|(r, h)| (shift(r), h)).filter(|(r, _)| r.right - r.left > 8 && r.bottom - r.top > 8).collect();
    let mut all: Vec<RECT> = windows.iter().map(|(r, _)| *r).collect();
    all.extend(monitors.iter().copied());
    // The desktop (Program Manager) is a "window" too, but recording it means the whole screen.
    let windows: Vec<(RECT, isize)> = windows.into_iter().filter(|(_, h)| !is_desktop(HWND(*h as *mut _))).collect();

    let mut cursor = POINT::default();
    let _ = GetCursorPos(&mut cursor);
    let mut dpi = (96u32, 96u32);
    let _ = GetDpiForMonitor(MonitorFromPoint(cursor, MONITOR_DEFAULTTONEAREST), MDT_EFFECTIVE_DPI, &mut dpi.0, &mut dpi.1);
    let scale = dpi.0 as f32 / 96.0;
    let font = CreateFontW(-(12.0 * scale).round() as i32, 0, 0, 0, 600, 0, 0, 0, DEFAULT_CHARSET, OUT_DEFAULT_PRECIS, CLIP_DEFAULT_PRECIS, CLEARTYPE_QUALITY, 0, w!("Microsoft YaHei UI"));
    let icons = icon_font(scale);
    let mouse = POINT { x: cursor.x - origin.x, y: cursor.y - origin.y };
    let hover = all.iter().find(|r| contains(r, mouse)).copied();

    OVERLAY.with(|o| {
        *o.borrow_mut() = Some(Overlay {
            w,
            h,
            origin,
            src,
            dim,
            back,
            blur: None,
            targets: all,
            monitors,
            windows,
            scale,
            font,
            icons,
            body_font: CreateFontW(-(14.0 * scale).round() as i32, 0, 0, 0, 400, 0, 0, 0, DEFAULT_CHARSET, OUT_DEFAULT_PRECIS, CLIP_DEFAULT_PRECIS, CLEARTYPE_QUALITY, 0, w!("Microsoft YaHei UI")),
            small_font: CreateFontW(-(12.0 * scale).round() as i32, 0, 0, 0, 400, 0, 0, 0, DEFAULT_CHARSET, OUT_DEFAULT_PRECIS, CLIP_DEFAULT_PRECIS, CLEARTYPE_QUALITY, 0, w!("Microsoft YaHei UI")),
            hwnd: HWND::default(),
            trans: None,
            trans_job: 0,
            inplace: None,
            inplace_job: 0,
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
            tool: None,
            marks: Vec::new(),
            history: Vec::new(),
            live: None,
            arrow_start: None,
            pending_arrow: None,
            toolbar: Vec::new(),
            toolbar_rect: None,
            hovered: None,
            pressed: None,
            tip: None,
            result: None,
            done: false,
        })
    });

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
                o.sel = Some(sel);
                if TEST_PICKER.load(Ordering::Relaxed) == 1 {
                    o.inplace = Some(InPlaceShot { sel, status: InPlaceStatus::Done { target: "简体中文" }, blocks: Vec::new(), translated: Vec::new(), fits: Vec::new() });
                } else {
                    o.hovered = Some(1);
                    o.tip = Some(1);
                }
            });
            let _ = InvalidateRect(Some(hwnd), None, false);
            SetTimer(Some(hwnd), TEST_TIMER, 900, None);
        }
        let mut msg = MSG::default();
        while !with(|o| o.done).unwrap_or(true) && GetMessageW(&mut msg, None, 0, 0).as_bool() {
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
        result = with(|o| o.result.zip(o.sel).map(|(a, r)| (a, o.output(a, r)))).flatten();
        let _ = DestroyWindow(hwnd);
    }
    OVERLAY.with(|o| {
        if let Some(o) = o.borrow_mut().take() {
            let _ = DeleteObject(o.font.into());
            let _ = DeleteObject(o.icons.into());
            let _ = DeleteObject(o.body_font.into());
            let _ = DeleteObject(o.small_font.into());
        }
    });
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

unsafe extern "system" fn collect_monitor(_: HMONITOR, _: HDC, r: *mut RECT, lp: LPARAM) -> BOOL {
    (&mut *(lp.0 as *mut Vec<RECT>)).push(*r);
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
    fn snap(&self, p: POINT) -> Option<RECT> {
        self.targets.iter().find(|r| contains(r, p)).copied()
    }

    fn monitor_of(&self, p: POINT) -> RECT {
        self.monitors.iter().find(|m| contains(m, p)).copied().unwrap_or(self.bounds())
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
        !self.history.is_empty() || self.pending_arrow.is_some() || self.arrow_start.is_some()
    }

    fn dragging_anything(&self) -> bool {
        !matches!(self.drag, Drag::None | Drag::Pending(_))
    }

    fn marking(&self) -> bool {
        matches!(self.drag, Drag::Drawing | Drag::Arrowing(_) | Drag::Erasing)
    }

    fn add_mark(&mut self, m: Mark) {
        self.history.push(self.marks.clone());
        self.marks.push(m);
    }

    fn reset_marks(&mut self) {
        self.history.clear();
        self.marks.clear();
        self.live = None;
        self.arrow_start = None;
        self.pending_arrow = None;
        self.tool = None;
    }

    fn commit_pending_arrow(&mut self) {
        if let Some((a, b)) = self.pending_arrow.take() {
            self.add_mark(Mark::Arrow(a, b));
        }
    }

    fn set_tool(&mut self, t: Option<Tool>) {
        self.commit_pending_arrow();
        self.arrow_start = None;
        self.tool = t;
    }

    fn toggle(&mut self, t: Tool) {
        self.set_tool(if self.tool == Some(t) { None } else { Some(t) });
    }

    fn undo(&mut self) {
        if self.pending_arrow.is_some() {
            self.pending_arrow = None;
        } else if self.arrow_start.is_some() {
            self.arrow_start = None;
        } else if let Some(previous) = self.history.pop() {
            self.marks = previous;
        }
    }

    /// Whether an eraser path passes over any mark (otherwise it is not worth an undo step).
    fn wipes_anything(&self, path: &[P]) -> bool {
        let s = self.scale;
        path.iter().any(|&p| {
            self.marks.iter().any(|m| {
                let near = |pts: &[P], half: f32| {
                    let reach = (ERASER_RADIUS + half) * s;
                    match pts {
                        [] => false,
                        [one] => p.dist(*one) <= reach,
                        _ => pts.windows(2).any(|w| dist_to_segment(p, w[0], w[1]) <= reach),
                    }
                };
                match m {
                    Mark::Pen(pts) => near(pts, PEN_WIDTH / 2.0),
                    Mark::Blur(pts) => near(pts, BLUR_WIDTH / 2.0),
                    Mark::Arrow(a, b) => near(&[*a, *b], ARROW_WIDTH * 2.5),
                    Mark::Erase(_) => false,
                }
            })
        })
    }

    fn ensure_blur(&mut self) {
        if self.blur.is_none() {
            self.blur = unsafe { blurred(&self.src, BLUR_SIGMA * self.scale) };
        }
    }

    fn finish(&mut self, action: Option<Action>) {
        if !self.done {
            self.result = action;
            self.done = true;
        }
    }

    /// Copy / save / 精修: takes what is highlighted when nothing is selected yet.
    fn perform(&mut self, action: Action) {
        if self.sel.is_none() {
            self.sel = self.hover;
        }
        self.commit_pending_arrow();
        if self.sel.is_some() {
            self.finish(Some(action));
        }
    }

    /// The selected pixels; marks burned in, except for 精修 where they travel as editable marks.
    unsafe fn output(&mut self, action: Action, r: RECT) -> Shot {
        let r = clip(r, self.w, self.h);
        let (w, h) = ((r.right - r.left).max(1), (r.bottom - r.top).max(1));
        let edit = action == Action::Edit;
        if !edit && self.marks.iter().any(|m| matches!(m, Mark::Blur(_))) {
            self.ensure_blur();
        }
        let Some(out) = Surface::new(w, h) else {
            return Shot { width: 0, height: 0, rgba: Vec::new(), marks: Vec::new(), origin: (0, 0), window: None };
        };
        let _ = BitBlt(out.dc, 0, 0, w, h, Some(self.src.dc), r.left, r.top, SRCCOPY);
        let here = self.inplace.as_ref().is_some_and(|ip| ip.sel == r);
        if here && self.inplace.as_ref().is_some_and(|ip| ip.blocks.iter().any(|b| b.busy)) {
            self.ensure_blur();
        }
        if let Some(ip) = self.inplace.as_ref().filter(|_| here) {
            draw_inplace(out.dc, 0, 0, ip, self.inplace_face, self.blur.as_ref(), (r.left, r.top));
        }
        if !edit {
            draw_marks(out.dc, r.left, r.top, r, &self.marks, self.blur.as_ref(), self.scale);
        }
        let _ = GdiFlush();
        let mut rgba = Vec::with_capacity((w * h * 4) as usize);
        for px in out.pixels().as_chunks::<4>().0 {
            rgba.extend_from_slice(&[px[2], px[1], px[0], 255]);
        }
        let s = self.scale;
        let local = |p: &P| [p.x - r.left as f32, p.y - r.top as f32];
        let marks = if edit {
            self.marks
                .iter()
                .map(|m| match m {
                    Mark::Pen(pts) => PixelMark { kind: "pen", points: pts.iter().map(local).collect(), width: PEN_WIDTH * s },
                    Mark::Arrow(a, b) => PixelMark { kind: "arrow", points: vec![local(a), local(b)], width: ARROW_WIDTH * s },
                    Mark::Blur(pts) => PixelMark { kind: "blur", points: pts.iter().map(local).collect(), width: BLUR_WIDTH * s },
                    Mark::Erase(pts) => PixelMark { kind: "eraser", points: pts.iter().map(local).collect(), width: ERASER_RADIUS * 2.0 * s },
                })
                .collect()
        } else {
            Vec::new()
        };
        let window = if action == Action::Record { self.windows.iter().find(|(wr, _)| *wr == r).map(|(_, h)| *h) } else { None };
        Shot { width: w as u32, height: h as u32, rgba, marks, origin: (self.origin.x + r.left, self.origin.y + r.top), window }
    }

    // ----- layout and painting

    /// Toolbar below the selection, right-aligned (above it, or inside, when there is no room).
    fn layout_toolbar(&mut self) {
        self.toolbar.clear();
        self.toolbar_rect = None;
        let Some(sel) = self.sel else { return };
        if self.dragging_anything() {
            return;
        }
        let (button, pad, gap, sep) = (self.px(30.0), self.px(5.0), self.px(2.0), self.px(11.0));
        // A capsule: a little more room at its round ends.
        let end = self.px(6.0);
        let width: i32 = SLOTS.iter().map(|s| if s.is_some() { button + gap } else { sep }).sum::<i32>() - gap + pad * 2 + end * 2;
        let height = button + pad * 2;
        let screen = self.monitor_of(POINT { x: (sel.left + sel.right) / 2, y: (sel.top + sel.bottom) / 2 });
        let mut x = sel.right - width;
        let mut y = sel.bottom + self.px(8.0);
        if y + height > screen.bottom - self.px(4.0) {
            y = sel.top - self.px(8.0) - height;
            if y < screen.top + self.px(4.0) {
                y = sel.bottom - self.px(8.0) - height;
                x -= self.px(8.0);
            }
        }
        x = x.clamp(screen.left + self.px(4.0), (screen.right - width - self.px(4.0)).max(screen.left));
        self.toolbar_rect = Some(RECT { left: x, top: y, right: x + width, bottom: y + height });
        let mut cx = x + pad + end;
        for (i, slot) in SLOTS.iter().enumerate() {
            let bw = if slot.is_some() { button } else { sep };
            self.toolbar.push((RECT { left: cx, top: y + pad, right: cx + bw, bottom: y + pad + button }, slot.map(|s| s.0), i));
            cx += if slot.is_some() { button + gap } else { sep };
        }
    }

    unsafe fn text_size(&self, dc: HDC, font: HFONT, text: &str) -> SIZE {
        let old = SelectObject(dc, font.into());
        let mut size = SIZE::default();
        let _ = GetTextExtentPoint32W(dc, &wide(text), &mut size);
        SelectObject(dc, old);
        size
    }

    unsafe fn paint(&mut self, target: HDC) {
        self.layout_toolbar();
        if self.marks.iter().chain(self.live.iter()).any(|m| matches!(m, Mark::Blur(_))) {
            self.ensure_blur();
        }
        let (w, h) = (self.w, self.h);
        let dc = self.back.dc;
        let _ = BitBlt(dc, 0, 0, w, h, Some(self.dim.dc), 0, 0, SRCCOPY);
        let shown = self.sel.or(self.hover);
        if let Some(r) = shown {
            let _ = BitBlt(dc, r.left, r.top, r.right - r.left, r.bottom - r.top, Some(self.src.dc), r.left, r.top, SRCCOPY);
        }
        if self.inplace.as_ref().is_some_and(|ip| Some(ip.sel) != self.sel) {
            self.inplace = None;
        }
        if let (Some(sel), false) = (self.sel, self.comparing) {
            if self.inplace.as_ref().is_some_and(|ip| ip.blocks.iter().any(|b| b.busy)) {
                self.ensure_blur();
            }
            if let Some(ip) = &self.inplace {
                draw_inplace(dc, sel.left, sel.top, ip, self.inplace_face, self.blur.as_ref(), (sel.left, sel.top));
            }
        }
        if let Some(sel) = self.sel {
            let mut all = self.marks.clone();
            all.extend(self.live.clone());
            draw_marks(dc, 0, 0, sel, &all, self.blur.as_ref(), self.scale);
        }

        // "1280 × 720" above the selection's top-left corner (inside it when there is no room).
        let label = shown.map(|r| format!("{} × {}", r.right - r.left, r.bottom - r.top));
        let label_rect = label.as_ref().zip(shown).map(|(text, r)| {
            let size = self.text_size(dc, self.font, text);
            let (lw, lh) = (size.cx + self.px(14.0), size.cy + self.px(6.0));
            let mut lr = RECT { left: r.left, top: r.top - lh - self.px(6.0), right: r.left + lw, bottom: r.top - self.px(6.0) };
            let inside = RECT { left: r.left + self.px(6.0), top: r.top + self.px(6.0), right: r.left + self.px(6.0) + lw, bottom: r.top + self.px(6.0) + lh };
            if lr.top < self.monitor_of(POINT { x: r.left, y: r.top }).top || self.toolbar_rect.is_some_and(|t| intersects(&t, &lr)) {
                lr = inside;
            }
            let dx = lr.left.clamp(self.px(4.0), (w - lw - self.px(4.0)).max(0)) - lr.left;
            RECT { left: lr.left + dx, top: lr.top, right: lr.right + dx, bottom: lr.bottom }
        });

        // Tooltip box under the hovered button (above it near the screen's bottom).
        let tip = self.tip.and_then(|i| SLOTS[i].map(|s| (i, tip_text(s.0, s.2)))).zip(self.toolbar_rect).map(|((i, text), bar)| {
            let size = self.text_size(dc, self.font, &text);
            let (tw, th) = (size.cx + self.px(16.0), size.cy + self.px(8.0));
            let slot = self.toolbar.iter().find(|t| t.2 == i).map(|t| t.0).unwrap_or(bar);
            let screen = self.monitor_of(POINT { x: bar.left, y: bar.top });
            let x = ((slot.left + slot.right) / 2 - tw / 2).clamp(screen.left + self.px(4.0), (screen.right - tw - self.px(4.0)).max(screen.left));
            let below = bar.bottom + self.px(6.0);
            let y = if below + th < screen.bottom { below } else { bar.top - self.px(6.0) - th };
            (text, RECT { left: x, top: y, right: x + tw, bottom: y + th })
        });

        // Glass panels (the size label, the toolbar, its tooltip): their shadow, then the blurred
        // screen behind them; their tint and rim come below.
        let sc = self.scale;
        // Capsules, as the app's bars.
        let capsule = |r: RECT| (r, (r.bottom - r.top) as f32 / 2.0);
        let panels: Vec<(RECT, f32)> = label_rect.map(capsule).into_iter().chain(self.toolbar_rect.map(capsule)).chain(tip.as_ref().map(|t| capsule(t.1))).collect();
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
                if let Some((a, b)) = self.pending_arrow {
                    draw_arrow(&g, a, b, faint, self.scale);
                } else if let Some(a) = self.arrow_start {
                    g.ellipse(a, 3.0 * self.scale, faint, None);
                    let p = P::of(self.mouse);
                    if p.dist(a) > 4.0 {
                        draw_arrow(&g, a, p, faint, self.scale);
                    }
                }
                gp::GdipResetClip(g.0);
            }
            if let Some(r) = shown {
                let o = 0.75 * self.scale;
                g.rect_outline(r.left as f32 - o, r.top as f32 - o, r.right as f32 + o, r.bottom as f32 + o, ACCENT, 1.5 * self.scale);
            }
            if let Some(r) = self.sel {
                if !matches!(self.drag, Drag::Selecting(_)) && !self.marking() {
                    let (cx, cy) = ((r.left + r.right) as f32 / 2.0, (r.top + r.bottom) as f32 / 2.0);
                    let (l, t, rr, b) = (r.left as f32, r.top as f32, r.right as f32, r.bottom as f32);
                    for (x, y) in [(l, t), (cx, t), (rr, t), (rr, cy), (rr, b), (cx, b), (l, b), (l, cy)] {
                        g.ellipse(P { x, y }, 4.0 * self.scale, 0xFFFFFFFF, Some((ACCENT, 1.2 * self.scale)));
                    }
                }
            }
            if self.toolbar_rect.is_some() {

                for (r, item, i) in &self.toolbar {
                    match item {
                        None => {
                            let x = (r.left + r.right) as f32 / 2.0;
                            g.lines(&[P { x, y: r.top as f32 + 8.0 * self.scale }, P { x, y: r.bottom as f32 - 8.0 * self.scale }], if self.dark { 0x29FFFFFF } else { 0x26000000 }, 1.0);
                        }
                        Some(item) => {
                            let selected = matches!(item, Item::Tool(t) if Some(*t) == self.tool);
                            let disabled = *item == Item::Undo && !self.can_undo();
                            let inset = RECT { left: r.left + 1, top: r.top + 1, right: r.right - 1, bottom: r.bottom - 1 };
                            if selected {
                                g.round_rect(inset, 7.0 * self.scale, ACCENT, None);
                            } else if !disabled && self.pressed == Some(*i) {
                                g.round_rect(inset, 7.0 * self.scale, if self.dark { 0x3DFFFFFF } else { 0x26000000 }, None);
                            } else if !disabled && self.hovered == Some(*i) {
                                g.round_rect(inset, 7.0 * self.scale, if self.dark { 0x21FFFFFF } else { 0x14000000 }, None);
                            }
                        }
                    }
                }
            }

        }

        // Text and icons (GDI, after GDI+ is done with the DC).
        SetBkMode(dc, TRANSPARENT);
        if let (Some(text), Some(mut lr)) = (label, label_rect) {
            let old = SelectObject(dc, self.font.into());
            SetTextColor(dc, if self.dark { rgb(255, 255, 255) } else { rgb(28, 28, 30) });
            DrawTextW(dc, &mut wide(&text), &mut lr, DT_CENTER | DT_VCENTER | DT_SINGLELINE);
            SelectObject(dc, old);
        }
        if self.toolbar_rect.is_some() {
            let old = SelectObject(dc, self.icons.into());
            for (r, item, i) in self.toolbar.clone() {
                let (Some(item), Some(slot)) = (item, SLOTS[i]) else { continue };
                let selected = matches!(item, Item::Tool(t) if Some(t) == self.tool);
                let d = self.dark;
                let color = if item == Item::Undo && !self.can_undo() {
                    if d { rgb(98, 98, 98) } else { rgb(170, 170, 174) }
                } else if selected {
                    rgb(255, 255, 255)
                } else if item == Item::Copy {
                    if d { rgb(69, 214, 120) } else { rgb(22, 150, 72) }
                } else if item == Item::Record && crate::record::active() {
                    if d { rgb(255, 108, 100) } else { rgb(222, 60, 52) }
                } else if d {
                    rgb(232, 232, 232)
                } else {
                    rgb(36, 36, 40)
                };
                SetTextColor(dc, color);
                let mut rc = r;
                // While recording, 录屏 is a red stop square that ends it.
                let glyph = if item == Item::Record && crate::record::active() { 0xE71A } else { slot.1 };
                DrawTextW(dc, &mut [glyph], &mut rc, DT_CENTER | DT_VCENTER | DT_SINGLELINE);
            }
            SelectObject(dc, old);
        }
        if let Some((text, mut tr)) = tip {
            let old = SelectObject(dc, self.font.into());
            SetTextColor(dc, if self.dark { rgb(240, 240, 240) } else { rgb(28, 28, 30) });
            DrawTextW(dc, &mut wide(&text), &mut tr, DT_CENTER | DT_VCENTER | DT_SINGLELINE);
            SelectObject(dc, old);
        }
        self.paint_translation(dc);
        self.paint_inplace_status(dc);
        let _ = BitBlt(target, 0, 0, w, h, Some(dc), 0, 0, SRCCOPY);
    }

    // ----- input

    fn toolbar_tapped(&mut self, item: Item) {
        match item {
            Item::Tool(t) => self.toggle(t),
            Item::Undo => self.undo(),
            Item::Save => self.perform(Action::Save),
            Item::Edit => self.perform(Action::Edit),
            Item::Cancel => self.finish(None),
            Item::Copy => self.perform(Action::Copy),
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

    /// 识别文字 / 翻译: reads the selection (marks burned in, so blurred text stays hidden) on a
    /// worker thread, then translates it if asked; the panel follows along through WM_APP_TRANS.
    #[allow(dead_code)]
    fn start_reading(&mut self, translate: bool) {
        let Some(sel) = self.sel else { return };
        self.commit_pending_arrow();
        self.tool = None;
        let shot = unsafe { self.output(Action::Copy, sel) };
        if shot.width == 0 {
            return;
        }
        self.trans_job += 1;
        let job = self.trans_job;
        self.trans = Some(Trans { ocr: !translate, original: String::new(), state: TransState::Working("正在识别文字…"), sel, scroll: 0, panel: None, buttons: Vec::new() });
        let hwnd = self.hwnd.0 as isize;
        std::thread::spawn(move || {
            let post = |m: TransMsg| {
                TRANS_INBOX.lock().unwrap().push((job, m));
                unsafe {
                    let _ = PostMessageW(Some(HWND(hwnd as *mut _)), WM_APP_TRANS, WPARAM(0), LPARAM(0));
                }
            };
            let mut bgra = shot.rgba;
            crate::swap_rb(&mut bgra);
            if translate {
                let progress = |original: &str, so_far: Option<&str>| post(TransMsg::Streaming(original.to_string(), so_far.unwrap_or("").to_string()));
                if let Some(r) = crate::translate::read_and_translate(&bgra, shot.width, shot.height, &progress) {
                    return post(TransMsg::Done(r));
                }
            }
            let read = crate::translate::read_picture(&bgra, shot.width, shot.height);
            drop(bgra);
            let (text, who) = match read {
                Ok(r) => r,
                Err(e) => return post(TransMsg::Done(Err(e))),
            };
            if text.trim().is_empty() {
                return post(TransMsg::Done(Err("选区里没有识别到文字".into())));
            }
            if !translate {
                let text = text.trim().to_string();
                return post(TransMsg::Done(Ok(crate::translate::Translated { original: text.clone(), text, target: "", provider: who })));
            }
            post(TransMsg::Recognized(text.trim().to_string()));
            post(TransMsg::Done(crate::translate::translate_streaming(&text, &|so_far| post(TransMsg::Partial(so_far.to_string())))));
        });
    }

    /// 原位翻译 (T): reads the selection's paragraphs and translates them on a worker thread;
    /// the translations appear over the originals as they come (WM_APP_INPLACE). T again: off.
    fn start_inplace(&mut self) {
        if self.inplace.is_some() {
            self.inplace = None;
            self.inplace_job += 1;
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
        let Some(sel) = self.sel else { return };
        self.commit_pending_arrow();
        self.tool = None;
        self.trans = None;
        let shot = unsafe { self.output(Action::Copy, sel) };
        if shot.width == 0 {
            return;
        }
        self.inplace_job += 1;
        let job = self.inplace_job;
        self.inplace_face = face_now(self.inplace_target);
        let target = self.inplace_target;
        self.inplace = Some(InPlaceShot { sel, status: InPlaceStatus::Reading, blocks: Vec::new(), translated: Vec::new(), fits: Vec::new() });
        let hwnd = self.hwnd.0 as isize;
        std::thread::spawn(move || {
            let post = |m: InPlaceMsg| {
                INPLACE_INBOX.lock().unwrap().push((job, m));
                unsafe {
                    let _ = PostMessageW(Some(HWND(hwnd as *mut _)), WM_APP_INPLACE, WPARAM(0), LPARAM(0));
                }
            };
            let (w, h) = (shot.width, shot.height);
            let mut bgra = shot.rgba.clone();
            crate::swap_rb(&mut bgra);
            let lines = crate::detect::read_lines(&bgra, w, h, crate::translate::addon().as_deref());
            let paras = crate::translate::paragraphs_of(&lines);
            if paras.is_empty() {
                return post(InPlaceMsg::Done(Err("选区里没有识别到文字".into())));
            }
            post(InPlaceMsg::Blocks(blocks_of(&shot.rgba, w, h, &paras)));
            let texts: Vec<String> = paras.into_iter().map(|p| p.text).collect();
            let r = crate::translate::translate_paragraphs(&texts, target, Some((&bgra, w, h)), &|so_far| post(InPlaceMsg::Partial(so_far.to_vec())));
            post(InPlaceMsg::Done(r.map(|(done, target, _)| (done, target))));
        });
    }

    fn take_inplace(&mut self) {
        let msgs = std::mem::take(&mut *INPLACE_INBOX.lock().unwrap());
        let mut changed = false;
        for (job, m) in msgs {
            let Some(ip) = self.inplace.as_mut().filter(|_| job == self.inplace_job) else { continue };
            match m {
                InPlaceMsg::Blocks(b) => {
                    ip.blocks = b;
                    ip.status = InPlaceStatus::Translating;
                }
                InPlaceMsg::Partial(t) => ip.translated = t,
                InPlaceMsg::Done(Ok((t, target))) => {
                    ip.translated = t;
                    ip.status = InPlaceStatus::Done { target };
                    self.inplace_face = face_for(target);
                }
                InPlaceMsg::Done(Err(e)) => ip.status = InPlaceStatus::Failed(e),
            }
            changed = true;
        }
        if changed {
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
        let px = self.back.pixels();
        let mut rgba = Vec::new();
        for y in y0..y1 {
            for x in x0..x1 {
                let i = ((y * self.w + x) * 4) as usize;
                rgba.extend_from_slice(&[px[i + 2], px[i + 1], px[i], 255]);
            }
        }
        if let Ok(png) = crate::encode_png((x1 - x0) as u32, (y1 - y0) as u32, &rgba) {
            let _ = std::fs::write(out, png);
        }
    }

    unsafe fn test_dump(&mut self) {
        let Some(bar) = self.toolbar_rect else { return };
        let Some(sel) = self.sel else { return };
        let m = self.px(30.0);
        let _ = sel;
        let (x0, y0) = ((bar.left - m).max(0), (bar.top - m).max(0));
        let (x1, y1) = ((bar.right + m).min(self.w), (bar.bottom + m).min(self.h));
        let _ = GdiFlush();
        let px = self.back.pixels();
        let mut rgba = Vec::new();
        for y in y0..y1 {
            for x in x0..x1 {
                let i = ((y * self.w + x) * 4) as usize;
                rgba.extend_from_slice(&[px[i + 2], px[i + 1], px[i], 255]);
            }
        }
        if let Ok(png) = crate::encode_png((x1 - x0) as u32, (y1 - y0) as u32, &rgba) {
            let _ = std::fs::write(TEST_OUT, png);
        }
    }

    /// Acrylic (glass::acrylic) at `r` on the back buffer, made from the frozen screen behind it.
    unsafe fn acrylic(&mut self, r: RECT, radius: f32) {
        let (w, h) = (r.right - r.left, r.bottom - r.top);
        if w < 4 || h < 4 {
            return;
        }
        let glass = match self.glass_cache.iter().find(|(c, _)| *c == r) {
            Some((_, g)) => g.clone(),
            None => {
                // The screen around the panel (room for the blur).
                let m = crate::glass::reach(self.scale);
                let (x0, y0) = ((r.left - m).max(0), (r.top - m).max(0));
                let (x1, y1) = ((r.right + m).min(self.w), (r.bottom + m).min(self.h));
                let back = crop(self.src.pixels(), self.w, x0, y0, x1, y1);
                let (bw, bh) = ((x1 - x0) as usize, (y1 - y0) as usize);
                let g = crate::glass::acrylic(&back, bw, bh, (r.left - x0) as usize, (r.top - y0) as usize, w as usize, h as usize, radius, self.scale, self.dark);
                if self.glass_cache.len() > 24 {
                    self.glass_cache.clear();
                }
                self.glass_cache.push((r, g.clone()));
                g
            }
        };
        let _ = GdiFlush();
        let (sw, sh) = (self.w, self.h);
        crate::glass::over(self.back.pixels_mut(), sw, sh, &glass, r.left, r.top, w, h);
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
            InPlaceStatus::Translating => format!("正在翻译 {done}/{total} 段…"),
            InPlaceStatus::Done { target } => format!("已译为{target} · 按住 \\ 看原文"),
            InPlaceStatus::Failed(e) => format!("翻译没有完成：{e}"),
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
        let (lw, lh) = (size.cx + self.px(18.0) + picker_w, (size.cy + self.px(8.0)).max(track_h + self.px(8.0)));
        let screen = self.monitor_of(POINT { x: sel.right, y: sel.top });
        let mut r = RECT { left: sel.right - lw, top: sel.top - lh - self.px(6.0), right: sel.right, bottom: sel.top - self.px(6.0) };
        if r.top < screen.top + self.px(4.0) {
            r = RECT { left: sel.right - lw - self.px(6.0), top: sel.top + self.px(6.0), right: sel.right - self.px(6.0), bottom: sel.top + self.px(6.0) + lh };
        }
        let dx = r.left.max(screen.left + self.px(4.0)) - r.left;
        r = RECT { left: r.left + dx, top: r.top, right: r.right + dx, bottom: r.bottom };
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
                g.round_rect(r, (r.bottom - r.top) as f32 / 2.0, 0xC8B3261E, None);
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
        DrawTextW(dc, &mut wide(&text), &mut text_rect, DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS);
        // Every label in full colour, as glisse's segmented control.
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

    fn take_translation(&mut self) {
        let msgs = std::mem::take(&mut *TRANS_INBOX.lock().unwrap());
        for (job, m) in msgs {
            let Some(t) = self.trans.as_mut().filter(|_| job == self.trans_job) else { continue };
            match m {
                TransMsg::Recognized(text) => {
                    t.original = text;
                    t.state = TransState::Working("正在翻译…");
                }
                // Keep the reader's place while more text arrives.
                TransMsg::Partial(so_far) => t.state = TransState::Partial(so_far),
                TransMsg::Streaming(original, so_far) => {
                    t.original = original;
                    t.state = TransState::Partial(so_far);
                }
                TransMsg::Done(r) => {
                    t.state = match r {
                        Ok(r) => TransState::Done(r),
                        Err(e) => TransState::Failed(e),
                    };
                    t.scroll = 0;
                }
            }
        }
    }

    /// A click on the translation panel (true when it was on the panel).
    fn trans_click(&mut self, p: POINT) -> bool {
        let Some(t) = &self.trans else { return false };
        let Some(panel) = t.panel else { return false };
        if !contains(&panel, p) {
            return false;
        }
        let hit = t.buttons.iter().find(|(r, _)| contains(r, p)).map(|b| b.1);
        match hit {
            Some(TransButton::Close) => self.trans = None,
            Some(TransButton::Retry) => {
                let ocr = self.trans.as_ref().is_some_and(|t| t.ocr);
                self.start_reading(!ocr);
            }
            Some(TransButton::CopyText) => {
                if let Some(TransState::Done(r)) = self.trans.as_ref().map(|t| &t.state) {
                    let text = r.text.clone();
                    unsafe { set_clipboard_text(self.hwnd, &text) };
                    self.finish(None);
                }
            }
            None => {}
        }
        true
    }

    fn trans_wheel(&mut self, delta: i32) -> bool {
        let p = self.mouse;
        let step = delta * self.px(40.0) / 120;
        let Some(t) = self.trans.as_mut() else { return false };
        if !t.panel.is_some_and(|r| contains(&r, p)) {
            return false;
        }
        t.scroll = (t.scroll - step).max(0);
        true
    }

    /// Lays out and draws the translation panel beside the selection.
    unsafe fn paint_translation(&mut self, dc: HDC) {
        if self.trans.as_ref().is_some_and(|t| Some(t.sel) != self.sel || self.dragging_anything()) {
            self.trans = None;
        }
        if self.trans.is_none() {
            return;
        }
        // The panel's frosted glass shows the blurred screen.
        self.ensure_blur();
        let Some(t) = &self.trans else { return };
        let sel = t.sel;
        let s = self.scale;
        let px = |v: f32| (v * s).round() as i32;
        let screen = self.monitor_of(POINT { x: (sel.left + sel.right) / 2, y: (sel.top + sel.bottom) / 2 });
        let width = px(360.0).max((sel.right - sel.left).min(px(520.0)));
        let pad = px(14.0);
        let inner = width - pad * 2;
        // Text blocks: (font, colour, text).
        let (head, blocks): (String, Vec<(HFONT, COLORREF, String)>) = match &t.state {
            TransState::Working(msg) => (msg.to_string(), Vec::new()),
            // Nothing translated yet: the text is still being read (one-request AI 翻译).
            TransState::Partial(so_far) if so_far.is_empty() => ("正在识别文字…".into(), vec![(self.small_font, rgb(178, 178, 182), t.original.clone())]),
            TransState::Partial(so_far) => ("正在翻译…".into(), vec![(self.small_font, rgb(178, 178, 182), t.original.clone()), (self.body_font, rgb(248, 248, 250), so_far.clone())]),
            TransState::Failed(e) => (if t.ocr { "识别没有完成" } else { "翻译没有完成" }.into(), vec![(self.body_font, rgb(255, 150, 140), e.clone())]),
            // 识别文字: just the text.
            TransState::Done(r) if t.ocr => ("识别出的文字".into(), vec![(self.body_font, rgb(248, 248, 250), r.text.clone())]),
            // Original on top (smaller, dimmer), the translation below it.
            TransState::Done(r) => (
                format!("翻译为{}", r.target),
                vec![(self.small_font, rgb(178, 178, 182), r.original.clone()), (self.body_font, rgb(248, 248, 250), r.text.clone())],
            ),
        };
        let measure = |font: HFONT, text: &str| -> i32 {
            let old = SelectObject(dc, font.into());
            let mut rc = RECT { left: 0, top: 0, right: inner, bottom: 0 };
            DrawTextW(dc, &mut wide(text), &mut rc, DT_CALCRECT | DT_WORDBREAK | DT_NOPREFIX | DT_EDITCONTROL);
            SelectObject(dc, old);
            rc.bottom
        };
        let head_h = px(20.0);
        let gap = px(12.0);
        let content: i32 = blocks.iter().map(|(f, _, t)| measure(*f, t)).sum::<i32>() + gap * (blocks.len() as i32 - 1).max(0);
        let buttons_h = if matches!(t.state, TransState::Working(_) | TransState::Partial(_)) { 0 } else { px(30.0) + gap };
        let max_h = ((screen.bottom - screen.top) as f32 * 0.7) as i32;
        let view_h = content.min(max_h - head_h - buttons_h - pad * 2 - gap).max(0);
        let height = pad * 2 + head_h + if blocks.is_empty() { 0 } else { gap + view_h } + buttons_h;
        // Right of the selection, else left, else inside its top-right corner.
        let margin = px(10.0);
        let mut x = sel.right + margin;
        if x + width > screen.right - px(4.0) {
            x = sel.left - margin - width;
            if x < screen.left + px(4.0) {
                x = (sel.right - width - margin).max(screen.left + px(4.0));
            }
        }
        let y = sel.top.clamp(screen.top + px(4.0), (screen.bottom - height - px(4.0)).max(screen.top));
        let panel = RECT { left: x, top: y, right: x + width, bottom: y + height };
        let scroll = t.scroll.min((content - view_h).max(0));

        let mut buttons = vec![(RECT { left: panel.right - pad - px(22.0), top: y + pad - px(2.0), right: panel.right - pad + px(2.0), bottom: y + pad + px(22.0) }, TransButton::Close)];
        let by = panel.bottom - pad - px(30.0);
        let labels: &[(TransButton, &str)] = match t.state {
            TransState::Done(_) if t.ocr => &[(TransButton::CopyText, "复制文字")],
            TransState::Done(_) => &[(TransButton::CopyText, "复制译文")],
            TransState::Failed(_) => &[(TransButton::Retry, "重试")],
            TransState::Working(_) | TransState::Partial(_) => &[],
        };
        let mut bx = panel.right - pad;
        let mut button_text = Vec::new();
        for (b, label) in labels.iter().rev() {
            let w = self.text_size(dc, self.font, label).cx + px(24.0);
            let r = RECT { left: bx - w, top: by, right: bx, bottom: by + px(30.0) };
            buttons.push((r, *b));
            button_text.push((r, *b, *label));
            bx -= w + px(8.0);
        }

        {
            let g = Gfx::new(dc);
            // Frosted glass, like the app's empty home screen: the blurred screenshot behind,
            // under a translucent dark tint, with a light hairline edge.
            let path = round_path(panel.left as f32, panel.top as f32, panel.right as f32, panel.bottom as f32, 14.0 * s);
            if let Some(blur) = &self.blur {
                const PIXEL_FORMAT_32BPP_RGB: i32 = 0x0002_2009;
                let mut bmp = std::ptr::null_mut();
                gp::GdipCreateBitmapFromScan0(blur.w, blur.h, blur.w * 4, PIXEL_FORMAT_32BPP_RGB, Some(blur.bits as *const u8), &mut bmp);
                let mut tex = std::ptr::null_mut();
                gp::GdipCreateTexture(bmp as *mut gp::GpImage, gp::WrapModeClamp, &mut tex);
                gp::GdipFillPath(g.0, tex as *mut gp::GpBrush, path);
                gp::GdipDeleteBrush(tex as *mut gp::GpBrush);
                gp::GdipDisposeImage(bmp as *mut gp::GpImage);
            }
            let mut tint = std::ptr::null_mut();
            gp::GdipCreateSolidFill(0xB01C1C20, &mut tint);
            gp::GdipFillPath(g.0, tint as *mut gp::GpBrush, path);
            gp::GdipDeleteBrush(tint as *mut gp::GpBrush);
            let mut edge = std::ptr::null_mut();
            gp::GdipCreatePen1(0x38FFFFFF, 1.0, gp::UnitPixel, &mut edge);
            gp::GdipDrawPath(g.0, edge, path);
            gp::GdipDeletePen(edge);
            gp::GdipDeletePath(path);
            for (r, b, _) in &button_text {
                let fill = if *b == TransButton::CopyText { ACCENT } else { 0x2EFFFFFF };
                g.round_rect(*r, 7.0 * s, fill, None);
            }
            if blocks.len() > 1 {
                // Hairline between translation and original (moves with the scroll).
                let ty = y + pad + head_h + gap + measure(blocks[0].0, &blocks[0].2) + gap / 2 - scroll;
                if ty > y + pad + head_h && ty < y + pad + head_h + gap + view_h {
                    g.lines(&[P { x: (x + pad) as f32, y: ty as f32 }, P { x: (panel.right - pad) as f32, y: ty as f32 }], 0x24FFFFFF, 1.0);
                }
            }
        }
        SetBkMode(dc, TRANSPARENT);
        let old = SelectObject(dc, self.font.into());
        SetTextColor(dc, rgb(150, 190, 255));
        let mut hr = RECT { left: x + pad, top: y + pad, right: panel.right - pad - px(28.0), bottom: y + pad + head_h };
        let provider = match &t.state {
            TransState::Done(r) => format!("   {}", r.provider),
            _ => String::new(),
        };
        DrawTextW(dc, &mut wide(&head), &mut hr, DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX);
        if !provider.is_empty() {
            let hw = self.text_size(dc, self.font, &head).cx;
            SelectObject(dc, self.small_font.into());
            SetTextColor(dc, rgb(130, 130, 130));
            let mut pr = RECT { left: x + pad + hw, top: hr.top, right: hr.right, bottom: hr.bottom };
            DrawTextW(dc, &mut wide(&provider), &mut pr, DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX | DT_END_ELLIPSIS);
        }
        // ✕
        SelectObject(dc, self.icons.into());
        SetTextColor(dc, rgb(200, 200, 200));
        let mut cr = buttons[0].0;
        DrawTextW(dc, &mut [0xE711u16], &mut cr, DT_CENTER | DT_VCENTER | DT_SINGLELINE);
        // Scrolling text, clipped to its view.
        if !blocks.is_empty() {
            let top = y + pad + head_h + gap;
            let saved = SaveDC(dc);
            IntersectClipRect(dc, x + pad, top, panel.right - pad, top + view_h);
            let mut ty = top - scroll;
            for (font, color, text) in &blocks {
                SelectObject(dc, (*font).into());
                SetTextColor(dc, *color);
                let h = measure(*font, text);
                let mut rc = RECT { left: x + pad, top: ty, right: x + pad + inner, bottom: ty + h };
                DrawTextW(dc, &mut wide(text), &mut rc, DT_WORDBREAK | DT_NOPREFIX | DT_EDITCONTROL);
                ty += h + gap;
            }
            let _ = RestoreDC(dc, saved);
        }
        SelectObject(dc, self.font.into());
        for (r, b, label) in &button_text {
            SetTextColor(dc, if *b == TransButton::CopyText { rgb(255, 255, 255) } else { rgb(230, 230, 230) });
            let mut rc = *r;
            DrawTextW(dc, &mut wide(label), &mut rc, DT_CENTER | DT_VCENTER | DT_SINGLELINE);
        }
        SelectObject(dc, old);
        if let Some(t) = self.trans.as_mut() {
            t.panel = Some(panel);
            t.buttons = buttons;
            t.scroll = scroll;
        }
    }

    fn mouse_down(&mut self, p: POINT, double: bool) {
        let p = clamp_point(p, &self.bounds());
        if self.trans_click(p) {
            return;
        }
        // The language picker: pressed, its bead becomes a lens that follows the pointer; the
        // language changes on release (mouse_up).
        if self.inplace.is_some() && self.inplace_track.is_some_and(|t| contains(&t, p)) {
            self.seg_drag = true;
            return;
        }
        self.tip = None;
        if let Some(i) = self.slot_at(p) {
            self.pressed = Some(i);
            return;
        }
        if let (Some(tool), Some(sel)) = (self.tool, self.sel) {
            if self.edges(&sel, p) == 0 {
                if !contains(&sel, p) {
                    return;
                }
                let q = P::of(p);
                match tool {
                    Tool::Pen => {
                        self.commit_pending_arrow();
                        self.live = Some(Mark::Pen(vec![q]));
                        self.drag = Drag::Drawing;
                    }
                    Tool::Blur => {
                        self.commit_pending_arrow();
                        self.live = Some(Mark::Blur(vec![q]));
                        self.drag = Drag::Drawing;
                    }
                    Tool::Eraser => {
                        self.commit_pending_arrow();
                        self.live = Some(Mark::Erase(vec![q]));
                        self.drag = Drag::Erasing;
                    }
                    Tool::Arrow => {
                        if let Some(a) = self.arrow_start.take() {
                            // Second click: the arrow waits for a right click to confirm.
                            if q.dist(a) > 4.0 {
                                self.pending_arrow = Some((a, q));
                            }
                            self.drag = Drag::None;
                        } else {
                            self.commit_pending_arrow();
                            self.drag = Drag::Arrowing(q);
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
        self.mouse = p;
        match self.drag {
            Drag::None => {
                if self.sel.is_none() {
                    self.hover = self.snap(p);
                }
                let h = self.slot_at(p);
                if h != self.hovered {
                    self.hovered = h;
                    self.tip = None;
                }
            }
            Drag::Drawing => {
                let Some(sel) = self.sel else { return };
                let q = P::of(clamp_point(p, &sel));
                if let Some(Mark::Pen(pts) | Mark::Blur(pts) | Mark::Erase(pts)) = &mut self.live {
                    pts.push(q);
                }
            }
            Drag::Arrowing(start) => {
                let Some(sel) = self.sel else { return };
                let q = P::of(clamp_point(p, &sel));
                self.live = (q.dist(start) > 4.0).then_some(Mark::Arrow(start, q));
            }
            Drag::Erasing => {
                let Some(sel) = self.sel else { return };
                let q = P::of(clamp_point(p, &sel));
                if let Some(Mark::Erase(pts)) = &mut self.live {
                    pts.push(q);
                }
            }
            Drag::Pending(start) => {
                if (p.x - start.x).abs().max((p.y - start.y).abs()) > 3 {
                    self.drag = Drag::Selecting(start);
                    self.reset_marks();
                    self.sel = Some(rect(start, p));
                }
            }
            Drag::Selecting(start) => self.sel = Some(rect(start, p)),
            Drag::Move { grab, orig } => {
                let (rw, rh) = (orig.right - orig.left, orig.bottom - orig.top);
                let x = (orig.left + p.x - grab.x).clamp(0, self.w - rw);
                let y = (orig.top + p.y - grab.y).clamp(0, self.h - rh);
                self.sel = Some(RECT { left: x, top: y, right: x + rw, bottom: y + rh });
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
                self.sel = Some(rect(POINT { x: r.left, y: r.top }, POINT { x: r.right, y: r.bottom }));
            }
        }
    }

    fn mouse_up(&mut self, p: POINT) {
        let p = clamp_point(p, &self.bounds());
        if std::mem::take(&mut self.seg_drag) {
            let picked = self.inplace_chips.iter().min_by_key(|(r, _)| ((r.left + r.right) / 2 - p.x).abs()).map(|c| c.1);
            if let Some(code) = picked.filter(|c| *c != self.inplace_current) {
                self.retarget_inplace(code);
            }
            return;
        }
        if let Some(i) = self.pressed.take() {
            if self.slot_at(p) == Some(i) {
                if let Some((item, _, _)) = SLOTS[i] {
                    if !(item == Item::Undo && !self.can_undo()) {
                        self.toolbar_tapped(item);
                    }
                }
            }
            return;
        }
        match self.drag {
            Drag::Erasing => {
                // Only a path that wiped something becomes an undo step.
                if let Some(Mark::Erase(pts)) = self.live.take() {
                    if self.wipes_anything(&pts) {
                        self.add_mark(Mark::Erase(pts));
                    }
                }
            }
            Drag::Drawing => {
                if let Some(m) = self.live.take() {
                    self.add_mark(m);
                }
            }
            Drag::Arrowing(start) => match self.live.take() {
                // Dragged: the arrow is done.
                Some(m @ Mark::Arrow(..)) => self.add_mark(m),
                // A click: wait for the second point.
                _ => self.arrow_start = Some(start),
            },
            Drag::Pending(_) => {
                // A click without dragging takes the window (or screen) under the pointer.
                if self.sel.is_none() {
                    self.sel = self.snap(p);
                }
            }
            _ => {}
        }
        self.drag = Drag::None;
        if let Some(s) = self.sel {
            if s.right - s.left < 2 || s.bottom - s.top < 2 {
                self.sel = None;
                self.hover = self.snap(p);
                self.reset_marks();
            }
        }
    }

    /// Right click confirms an arrow placed by clicks; otherwise it drops the tool, then the
    /// selection, or leaves when there is none (as in Snipaste).
    fn right_click(&mut self) {
        if self.pending_arrow.is_some() {
            self.commit_pending_arrow();
        } else if self.arrow_start.is_some() {
            self.arrow_start = None;
        } else if self.tool.is_some() {
            self.set_tool(None);
        } else if self.sel.is_some() {
            self.sel = None;
            self.hover = self.snap(self.mouse);
            self.drag = Drag::None;
            self.reset_marks();
        } else {
            self.finish(None);
        }
    }

    fn cursor(&self) -> PCWSTR {
        let p = self.mouse;
        if self.slot_at(p).is_some() || self.trans.as_ref().and_then(|t| t.panel).is_some_and(|r| contains(&r, p)) {
            return IDC_ARROW;
        }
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
        let ctrl = unsafe { GetKeyState(VK_CONTROL.0 as i32) } < 0;
        let shift = unsafe { GetKeyState(VK_SHIFT.0 as i32) } < 0;
        let key = VIRTUAL_KEY(vk);
        match key {
            VK_ESCAPE => return self.finish(None),
            VK_OEM_5 => {
                self.comparing = self.inplace.is_some();
                return;
            }
            VK_RETURN => return self.perform(Action::Copy),
            VK_LEFT | VK_RIGHT | VK_UP | VK_DOWN => {
                // Arrows nudge the selection; Shift moves 10 pt.
                let Some(r) = self.sel else { return };
                if !self.marks.is_empty() {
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
                self.sel = Some(RECT { left: x, top: y, right: x + rw, bottom: y + rh });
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
            self.sel = Some(self.monitor_of(self.mouse));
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
                Some(K_EDIT) => self.perform(Action::Edit),
                Some(K_OCR) => self.perform(Action::Text),
                Some(K_TRANSLATE) => self.start_inplace(),
                Some(K_PIN) => self.perform(Action::Pin),
                Some(K_LONG) => self.perform(Action::Long),
                Some(K_RECORD) => self.perform(Action::Record),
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
            with(|o| o.paint(dc));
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
        WM_MOUSEMOVE => {
            let before = with(|o| o.hovered).flatten();
            with(|o| o.mouse_move(point(lp)));
            let after = with(|o| o.hovered).flatten();
            if after != before {
                let _ = KillTimer(Some(hwnd), TIP_TIMER);
                if after.is_some() {
                    SetTimer(Some(hwnd), TIP_TIMER, 600, None);
                }
            }
            redraw();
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
            with(|o| o.tip = o.hovered);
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
            with(|o| o.key(vk));
            redraw();
        }
        WM_APP_TRANS => {
            with(|o| o.take_translation());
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
        WM_MOUSEWHEEL => {
            let delta = ((wp.0 >> 16) & 0xFFFF) as u16 as i16 as i32;
            if with(|o| o.trans_wheel(delta)).unwrap_or(false) {
                redraw();
            }
            return LRESULT(0);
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
