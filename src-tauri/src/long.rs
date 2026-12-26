//! 长截图: the selected area is scrolled with the mouse wheel and captured screen by screen; each
//! new screen is laid under the last where the two overlap. A small bar under the area says what
//! is going on; clicking it or Esc ends early, and it ends by itself at the bottom. Our own bar
//! and frame are left out of the captures (WDA_EXCLUDEFROMCAPTURE).

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};
use windows::core::w;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, SIZE, WPARAM};
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::Graphics::GdiPlus as gp;
use windows::Win32::UI::HiDpi::{SetThreadDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2};
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;

use crate::stitch::{limit, Motion, Stitch};

type Capture = Result<(Vec<u8>, u32, u32, (u32, u32), &'static str), &'static str>;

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

use crate::snip::grab;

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
    let pane = stitch.pane.clone();
    let (rgba, w, h) = stitch.finish();
    Ok((rgba, w, h, (pane.start as u32, w.min(pane.end as u32)), note))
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
    let Ok(hwnd) = crate::bar::create(w!("CatHideLongBar"), w!("长截图"), Some(bar_proc),
        POINT { x: x - pad, y: y - pad }, SIZE { cx: bw + pad * 2, cy: bh + pad * 2 }) else {
        let _ = tx.send(0);
        return;
    };
    render_bar(hwnd);
    SetTimer(Some(hwnd), 1, 150, None);
    let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
    let _ = tx.send(hwnd.0 as isize);
    crate::snip::window_loop();
    BAR.with(|b| *b.borrow_mut() = None);
}

/// Test builds: shows the bar alone under `area` (nothing scrolls), saves what it drew once to
/// `TEST_OUT`, and closes after a moment.
pub const TEST_OUT: &str = "long-bar.png";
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
    crate::bar::paint(hwnd, bw, bh, pad, s, &mut None, dump.then_some(TEST_OUT), |g, r, dark| {
        let n = TAKEN.load(Ordering::Relaxed);
        let layout = gp::RectF { X: r.left as f32, Y: r.top as f32, Width: (r.right - r.left) as f32, Height: (r.bottom - r.top) as f32 };
        crate::bar::bar_text(g, &format!("长截图 · 已截 {n} 屏　点这里或按 Esc 结束"), layout, layout.Height * 0.36, if dark { 0xF5FFFFFF } else { 0xF01C1C1E }, true);
    });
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
        _ => crate::bar::default_proc(hwnd, msg, wp, lp),
    }
}
