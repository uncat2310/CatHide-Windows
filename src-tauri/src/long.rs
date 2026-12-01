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
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::HiDpi::{SetThreadDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2};
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;

/// Tallest result, in pixels.
const MAX_HEIGHT: usize = 30_000;

static STOP: AtomicBool = AtomicBool::new(false);
/// Screens taken so far (shown on the bar).
static TAKEN: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

/// Captures `area` (virtual-screen pixels) scrolling down; `done` gets the stitched RGBA picture.
pub fn capture(area: RECT, done: impl FnOnce(Vec<u8>, u32, u32) + Send + 'static) {
    STOP.store(false, Ordering::Relaxed);
    TAKEN.store(1, Ordering::Relaxed);
    let finished = Arc::new(AtomicBool::new(false));
    let ui_finished = finished.clone();
    // The bar (and frame) on a thread of their own, pumping messages.
    let bar = std::sync::mpsc::channel::<isize>();
    std::thread::spawn(move || unsafe { run_bar(area, bar.0, ui_finished) });
    let bar_hwnd = bar.1.recv_timeout(Duration::from_secs(2)).unwrap_or(0);
    std::thread::spawn(move || unsafe {
        SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let (rgba, w, h) = scroll_and_stitch(area);
        finished.store(true, Ordering::Relaxed);
        if bar_hwnd != 0 {
            let _ = PostMessageW(Some(HWND(bar_hwnd as *mut _)), WM_CLOSE, WPARAM(0), LPARAM(0));
        }
        if w > 0 {
            done(rgba, w, h);
        }
    });
}

unsafe fn grab(area: RECT) -> Vec<u32> {
    let (w, h) = (area.right - area.left, area.bottom - area.top);
    let screen = GetDC(None);
    let mem = CreateCompatibleDC(Some(screen));
    let info = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER { biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32, biWidth: w, biHeight: -h, biPlanes: 1, biBitCount: 32, biCompression: BI_RGB.0, ..Default::default() },
        ..Default::default()
    };
    let mut bits: *mut core::ffi::c_void = std::ptr::null_mut();
    let mut out = Vec::new();
    if let Ok(bmp) = CreateDIBSection(Some(mem), &info, DIB_RGB_COLORS, &mut bits, None, 0) {
        let old = SelectObject(mem, bmp.into());
        let _ = BitBlt(mem, 0, 0, w, h, Some(screen), area.left, area.top, SRCCOPY | CAPTUREBLT);
        let _ = GdiFlush();
        out = std::slice::from_raw_parts(bits as *const u32, (w * h) as usize).to_vec();
        SelectObject(mem, old);
        let _ = DeleteObject(bmp.into());
    }
    let _ = DeleteDC(mem);
    ReleaseDC(None, screen);
    out
}

/// Bins across a row (the scrollbar side left out).
const BINS: usize = 24;

/// Each row in short: the brightness of `BINS` stretches across it, and whether it has anything
/// on it (a plain row matches anywhere, so it says nothing about the shift).
struct Row {
    bins: [u32; BINS],
    busy: bool,
}

fn rows_of(px: &[u32], w: usize) -> Vec<Row> {
    // Leave out the edges: the scrollbar (right) moves as the page scrolls.
    let (x0, x1) = (w * 2 / 100, w - (w * 6 / 100).max(14).min(w / 3));
    let span = (x1 - x0).max(BINS);
    px.chunks(w)
        .map(|row| {
            let mut bins = [0u32; BINS];
            let (mut lo, mut hi) = (255u32, 0u32);
            for (i, &p) in row[x0..x1].iter().enumerate() {
                let l = ((p >> 16 & 255) * 77 + (p >> 8 & 255) * 150 + (p & 255) * 29) >> 8;
                bins[i * BINS / span] += l;
                lo = lo.min(l);
                hi = hi.max(l);
            }
            Row { bins, busy: hi - lo > 24 }
        })
        .collect()
}

/// Average brightness difference per pixel between two rows.
fn diff(a: &Row, b: &Row, per_bin: f32) -> f32 {
    a.bins.iter().zip(&b.bins).map(|(x, y)| x.abs_diff(*y)).sum::<u32>() as f32 / (per_bin * BINS as f32)
}

/// How far `next` moved up from `prev` (rows): the shift at which most of next's rows with
/// something on them look like prev's rows lower down (small rendering differences allowed).
/// `expected`: the last shift, preferred among equally good ones (lists of look-alike rows).
fn shift(prev: &[Row], next: &[Row], per_bin: f32, expected: Option<usize>) -> Option<usize> {
    let h = prev.len();
    let mut best: Option<(usize, f32)> = None;
    for dy in 1..h.saturating_sub(12) {
        let (mut hit, mut seen) = (0usize, 0usize);
        for k in 0..h - dy {
            if !next[k].busy {
                continue;
            }
            seen += 1;
            if diff(&next[k], &prev[k + dy], per_bin) < 3.0 {
                hit += 1;
            }
        }
        if seen < 8 || hit < 8 {
            continue;
        }
        let score = hit as f32 / seen as f32;
        if score < 0.55 {
            continue;
        }
        let better = match best {
            None => true,
            Some((b, s)) => score > s + 0.03 || ((score - s).abs() <= 0.03 && expected.is_some_and(|e| dy.abs_diff(e) < b.abs_diff(e))),
        };
        if better {
            best = Some((dy, score));
        }
    }
    best.map(|b| b.0)
}

/// Whether two screens show the same thing (nothing scrolled).
fn same(a: &[Row], b: &[Row], per_bin: f32) -> bool {
    let busy: Vec<usize> = (0..a.len()).filter(|&k| a[k].busy || b[k].busy).collect();
    if busy.is_empty() {
        return true;
    }
    busy.iter().filter(|&&k| diff(&a[k], &b[k], per_bin) < 3.0).count() * 100 >= busy.len() * 97
}

unsafe fn settle(area: RECT) -> Vec<u32> {
    // Wait for smooth scrolling to finish: two equal captures in a row.
    let start = Instant::now();
    let mut next = grab(area);
    loop {
        std::thread::sleep(Duration::from_millis(70));
        let again = grab(area);
        let settled = again == next;
        next = again;
        if settled || start.elapsed() > Duration::from_millis(1500) {
            return next;
        }
    }
}

unsafe fn scroll_and_stitch(area: RECT) -> (Vec<u8>, u32, u32) {
    let (w, h) = ((area.right - area.left) as usize, (area.bottom - area.top) as usize);
    if w < 32 || h < 48 {
        return (Vec::new(), 0, 0);
    }
    let x0 = w * 2 / 100;
    let x1 = w - (w * 6 / 100).max(14).min(w / 3);
    let per_bin = ((x1 - x0).max(BINS) / BINS) as f32;
    let mut back = POINT::default();
    let _ = GetCursorPos(&mut back);
    // The pointer near the left edge: less of the page lights up under it than in the middle.
    let at = POINT { x: area.left + (w as i32 / 12).clamp(6, 60), y: (area.top + area.bottom) / 2 };
    // Let the screenshot overlay go away first.
    let _ = SetCursorPos(at.x, at.y);
    std::thread::sleep(Duration::from_millis(160));
    let mut prev = grab(area);
    let first = prev.clone();
    if prev.len() != w * h {
        return (Vec::new(), 0, 0);
    }
    let mut prev_rows = rows_of(&prev, w);
    let mut result: Vec<u32> = prev.clone();
    // About a third of the area per step: plenty of overlap to match on.
    let notches = ((h as i32 / 3) / 100).clamp(1, 5);
    let (mut still, mut lost) = (0, 0);
    let mut expected: Option<usize> = None;
    while !STOP.load(Ordering::Relaxed) && result.len() / w < MAX_HEIGHT {
        if GetAsyncKeyState(VK_ESCAPE.0 as i32) as u16 & 0x8000 != 0 {
            break;
        }
        let _ = SetCursorPos(at.x, at.y);
        let wheel = INPUT {
            r#type: INPUT_MOUSE,
            Anonymous: INPUT_0 { mi: MOUSEINPUT { dwFlags: MOUSEEVENTF_WHEEL, mouseData: (-120i32 * notches) as u32, ..Default::default() } },
        };
        SendInput(&[wheel], std::mem::size_of::<INPUT>() as i32);
        let mut next = settle(area);
        if next.len() != w * h {
            break;
        }
        let mut next_rows = rows_of(&next, w);
        if same(&prev_rows, &next_rows, per_bin) {
            // Nothing moved: the bottom (a page still loading gets one more try).
            still += 1;
            if still >= 2 {
                break;
            }
            std::thread::sleep(Duration::from_millis(400));
            continue;
        }
        still = 0;
        let mut found = shift(&prev_rows, &next_rows, per_bin, expected);
        if found.is_none() {
            // Something was still changing (an image loading, an animation): look again.
            std::thread::sleep(Duration::from_millis(500));
            next = settle(area);
            next_rows = rows_of(&next, w);
            found = shift(&prev_rows, &next_rows, per_bin, expected);
        }
        let Some(dy) = found else {
            lost += 1;
            if lost >= 2 {
                break;
            }
            continue;
        };
        lost = 0;
        expected = Some(dy);
        result.extend_from_slice(&next[(h - dy) * w..]);
        TAKEN.fetch_add(1, Ordering::Relaxed);
        prev = next;
        prev_rows = next_rows;
    }
    let _ = SetCursorPos(back.x, back.y);
    // The page's scrollbar was in every screen: leave it out, as a phone does.
    let keep = scrollbar_edge(&first, &prev, w, h);
    let rows = result.len() / w;
    let mut rgba = Vec::with_capacity(rows * keep * 4);
    for row in result.chunks(w) {
        for &p in &row[..keep] {
            rgba.extend_from_slice(&[(p >> 16) as u8, (p >> 8) as u8, p as u8, 255]);
        }
    }
    (rgba, keep as u32, rows as u32)
}

/// Where a scrollbar on the right starts (or `w`): a narrow strip of columns that are mostly one
/// colour top to bottom (the track), in which something moved between the first and last screen
/// (the thumb).
fn scrollbar_edge(first: &[u32], last: &[u32], w: usize, h: usize) -> usize {
    let widest = (w * 4 / 100).clamp(8, 48);
    let track_like = |x: usize| {
        let mut counts: std::collections::HashMap<u32, usize> = std::collections::HashMap::new();
        for y in (0..h).step_by(2) {
            *counts.entry(first[y * w + x] & 0x00FF_FFFF).or_default() += 1;
        }
        counts.values().max().copied().unwrap_or(0) * 100 >= (h / 2).max(1) * 55
    };
    let mut cut = w;
    while cut > w - widest && track_like(cut - 1) {
        cut -= 1;
    }
    if cut == w {
        return w;
    }
    let moved = (cut..w).any(|x| {
        let changed = (0..h).filter(|&y| first[y * w + x] & 0x00FF_FFFF != last[y * w + x] & 0x00FF_FFFF).count();
        changed * 100 >= h * 3
    });
    if moved { cut } else { w }
}

// ---- the bar under the area ----
//
// Liquid glass like the app's bars (glass.rs), made afresh a few times a second from whatever is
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
    let mut info = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
    let _ = GetMonitorInfoW(monitor, &mut info);
    let work = info.rcWork;
    let mut dpi = (96u32, 96u32);
    let _ = windows::Win32::UI::HiDpi::GetDpiForMonitor(monitor, windows::Win32::UI::HiDpi::MDT_EFFECTIVE_DPI, &mut dpi.0, &mut dpi.1);
    let s = dpi.0 as f32 / 96.0;
    let (bw, bh, pad) = ((330.0 * s) as i32, (38.0 * s) as i32, (12.0 * s) as i32);
    let mut x = (area.left + area.right) / 2 - bw / 2;
    let mut y = area.bottom - bh - (18.0 * s) as i32;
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
    let mut wr = RECT::default();
    let _ = GetWindowRect(hwnd, &mut wr);
    let (px, py) = (wr.left + pad, wr.top + pad);
    // What is behind, with room for the blur and the bending rim.
    let m = (30.0 * s) as i32;
    let back_rect = RECT { left: px - m, top: py - m, right: px + bw + m, bottom: py + bh + m };
    let back: Vec<u8> = grab(back_rect).iter().flat_map(|p| p.to_le_bytes()).collect();
    let (gw, gh) = ((bw + m * 2) as usize, (bh + m * 2) as usize);
    if back.len() != gw * gh * 4 {
        return;
    }
    let dark = crate::glass::dark();
    let radius = bh as f32 / 2.0;
    let glass = crate::glass::panel(&back, gw, gh, m as usize, m as usize, bw as usize, bh as usize, radius, s, dark);
    // The window: the glass with a soft shadow around it.
    let (ww, wh) = (bw + pad * 2, bh + pad * 2);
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
        for y in 0..wh {
            for x in 0..ww {
                let o = ((y * ww + x) * 4) as usize;
                let (gx, gy) = (x - pad, y - pad);
                if gx >= 0 && gy >= 0 && gx < bw && gy < bh {
                    let i = ((gy * bw + gx) * 4) as usize;
                    if glass[i + 3] > 0 {
                        // Glass over its shadow.
                        let a = glass[i + 3] as u32;
                        let sh = shadow_alpha(gx as f32 + 0.5, gy as f32 + 0.5 - 2.0 * s, bw as f32, bh as f32, radius, pad as f32);
                        let under = sh * (255 - a) / 255;
                        out[o] = glass[i];
                        out[o + 1] = glass[i + 1];
                        out[o + 2] = glass[i + 2];
                        out[o + 3] = (a + under).min(255) as u8;
                        continue;
                    }
                }
                let sh = shadow_alpha(gx as f32 + 0.5, gy as f32 + 0.5 - 2.0 * s, bw as f32, bh as f32, radius, pad as f32);
                out[o..o + 4].copy_from_slice(&[0, 0, 0, sh as u8]);
            }
        }
        draw_bar_text(bits as *mut u8, ww, wh, RECT { left: pad, top: pad, right: pad + bw, bottom: pad + bh }, dark);
        if TEST_DUMP.swap(false, Ordering::Relaxed) {
            // Over a mid grey, as a picture to look at.
            let rgba: Vec<u8> = out
                .chunks(4)
                .flat_map(|p| {
                    let a = p[3] as u32;
                    let over = |c: u8| (c as u32 + 128 * (255 - a) / 255).min(255) as u8;
                    [over(p[2]), over(p[1]), over(p[0]), 255]
                })
                .collect();
            if let Ok(png) = crate::encode_png(ww as u32, wh as u32, &rgba) {
                let _ = std::fs::write(TEST_OUT, png);
            }
        }
        let size = SIZE { cx: ww, cy: wh };
        let src = POINT::default();
        let pos = POINT { x: wr.left, y: wr.top };
        let blend = BLENDFUNCTION { BlendOp: AC_SRC_OVER as u8, BlendFlags: 0, SourceConstantAlpha: 255, AlphaFormat: AC_SRC_ALPHA as u8 };
        let _ = UpdateLayeredWindow(hwnd, Some(screen), Some(&pos), Some(&size), Some(mem), Some(&src), COLORREF(0), Some(&blend), ULW_ALPHA);
        SelectObject(mem, old);
        let _ = DeleteObject(bmp.into());
    }
    let _ = DeleteDC(mem);
    ReleaseDC(None, screen);
}

/// A soft drop shadow's alpha at (x, y) around a rounded rectangle of `w`×`h`.
fn shadow_alpha(x: f32, y: f32, w: f32, h: f32, r: f32, spread: f32) -> u32 {
    let (cx, cy) = (w / 2.0, h / 2.0);
    let (qx, qy) = ((x - cx).abs() - (cx - r), (y - cy).abs() - (cy - r));
    let d = (qx.max(0.0).powi(2) + qy.max(0.0).powi(2)).sqrt() + qx.max(qy).min(0.0) - r;
    let t = (1.0 - d.max(0.0) / spread).clamp(0.0, 1.0);
    (t * t * 70.0) as u32
}

/// "长截图 · 已截 3 屏" and the hint, on the glass (GDI+ onto the premultiplied pixels).
unsafe fn draw_bar_text(bits: *mut u8, w: i32, h: i32, r: RECT, dark: bool) {
    use windows::Win32::Graphics::GdiPlus as gp;
    let mut bmp = std::ptr::null_mut();
    if gp::GdipCreateBitmapFromScan0(w, h, w * 4, 0x000E_200B, Some(bits), &mut bmp) != gp::Ok {
        return;
    }
    let mut g = std::ptr::null_mut();
    gp::GdipGetImageGraphicsContext(bmp as *mut gp::GpImage, &mut g);
    gp::GdipSetTextRenderingHint(g, gp::TextRenderingHintAntiAliasGridFit);
    let mut family = std::ptr::null_mut();
    let face: Vec<u16> = "Microsoft YaHei UI".encode_utf16().chain([0]).collect();
    gp::GdipCreateFontFamilyFromName(windows::core::PCWSTR(face.as_ptr()), std::ptr::null_mut(), &mut family);
    let bh = (r.bottom - r.top) as f32;
    let mut font = std::ptr::null_mut();
    gp::GdipCreateFont(family, bh * 0.36, 0, gp::UnitPixel, &mut font);
    let mut format = std::ptr::null_mut();
    gp::GdipCreateStringFormat(0, 0, &mut format);
    gp::GdipSetStringFormatAlign(format, gp::StringAlignmentCenter);
    gp::GdipSetStringFormatLineAlign(format, gp::StringAlignmentCenter);
    let mut brush = std::ptr::null_mut();
    gp::GdipCreateSolidFill(if dark { 0xF5FFFFFF } else { 0xF01C1C1E }, &mut brush);
    let n = TAKEN.load(Ordering::Relaxed);
    let text: Vec<u16> = format!("长截图 · 已截 {n} 屏　点这里或按 Esc 结束").encode_utf16().collect();
    let layout = gp::RectF { X: r.left as f32, Y: r.top as f32, Width: (r.right - r.left) as f32, Height: bh };
    gp::GdipDrawString(g, windows::core::PCWSTR(text.as_ptr()), text.len() as i32, font, &layout, format, brush as *mut gp::GpBrush);
    gp::GdipDeleteBrush(brush as *mut gp::GpBrush);
    gp::GdipDeleteStringFormat(format);
    gp::GdipDeleteFont(font);
    gp::GdipDeleteFontFamily(family);
    gp::GdipDeleteGraphics(g);
    gp::GdipDisposeImage(bmp as *mut gp::GpImage);
}

unsafe extern "system" fn bar_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_TIMER => {
            render_bar(hwnd);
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
            let _ = BAR.with(|b| b.borrow().as_ref().map(|b| b.finished.load(Ordering::Relaxed)));
            PostQuitMessage(0);
            return LRESULT(0);
        }
        _ => {}
    }
    DefWindowProcW(hwnd, msg, wp, lp)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A tall "page" of noisy rows with some plain bands; screens are windows into it.
    fn page(rows: usize, w: usize) -> Vec<u32> {
        let mut seed = 12345u32;
        let mut out = Vec::with_capacity(rows * w);
        for y in 0..rows {
            let plain = (y / 37) % 5 == 0;
            for _ in 0..w {
                seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
                out.push(if plain { 0xFFFFFF } else { seed >> 8 });
            }
        }
        out
    }

    fn screen(page: &[u32], w: usize, top: usize, h: usize, header: usize) -> Vec<u32> {
        let mut s = page[top * w..(top + h) * w].to_vec();
        // A header that stays put while the page scrolls under it.
        for (i, p) in s[..header * w].iter_mut().enumerate() {
            *p = 0x112233 + (i % w) as u32;
        }
        s
    }

    /// Small rendering differences (anti-aliasing): ±3 on each channel.
    fn noisy(mut s: Vec<u32>, seed: u32) -> Vec<u32> {
        let mut r = seed;
        for p in s.iter_mut() {
            r = r.wrapping_mul(1664525).wrapping_add(1013904223);
            let d = (r >> 29) as u32; // 0..7
            let c = |v: u32| (v as i32 + d as i32 - 3).clamp(0, 255) as u32;
            *p = c(*p >> 16 & 255) << 16 | c(*p >> 8 & 255) << 8 | c(*p & 255);
        }
        s
    }

    #[test]
    fn finds_the_scroll() {
        let (w, h) = (120, 500);
        let p = page(3000, w);
        let per_bin = ((w - w * 2 / 100 - (w * 6 / 100).max(14).min(w / 3)).max(BINS) / BINS) as f32;
        for (step, header) in [(150, 0), (300, 0), (120, 40), (37, 30)] {
            let a = screen(&p, w, 400, h, header);
            let b = noisy(screen(&p, w, 400 + step, h, header), step as u32);
            assert_eq!(shift(&rows_of(&a, w), &rows_of(&b, w), per_bin, None), Some(step), "step {step} header {header}");
        }
        // Not moved: the same, even with noise; unrelated: no shift.
        let a = screen(&p, w, 0, h, 0);
        assert!(same(&rows_of(&a, w), &rows_of(&noisy(a.clone(), 9), w), per_bin));
        let c = screen(&p, w, 2000, h, 0);
        assert!(!same(&rows_of(&a, w), &rows_of(&c, w), per_bin));
        assert_eq!(shift(&rows_of(&a, w), &rows_of(&c, w), per_bin, None), None);
    }

    #[test]
    fn finds_the_scrollbar() {
        let (w, h) = (300, 400);
        let p = page(2000, w);
        // A 10-pixel scrollbar: grey track, darker thumb that moves down.
        let with_bar = |top: usize, thumb: usize| {
            let mut s = screen(&p, w, top, h, 0);
            for y in 0..h {
                for x in w - 10..w {
                    s[y * w + x] = if (thumb..thumb + 60).contains(&y) { 0x606060 } else { 0xEEEEEE };
                }
            }
            s
        };
        assert_eq!(scrollbar_edge(&with_bar(0, 0), &with_bar(600, 200), w, h), w - 10);
        // No scrollbar: nothing cut.
        assert_eq!(scrollbar_edge(&screen(&p, w, 0, h, 0), &screen(&p, w, 600, h, 0), w, h), w);
    }
}
