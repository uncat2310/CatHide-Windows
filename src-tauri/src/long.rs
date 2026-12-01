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

/// Captures `area` (virtual-screen pixels) scrolling down; `done` gets the stitched RGBA picture.
pub fn capture(area: RECT, done: impl FnOnce(Vec<u8>, u32, u32) + Send + 'static) {
    STOP.store(false, Ordering::Relaxed);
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

fn row_hashes(px: &[u32], w: usize) -> Vec<(u64, bool)> {
    px.chunks(w)
        .map(|row| {
            let mut h: u64 = 0xcbf29ce484222325;
            for &p in row {
                h = (h ^ (p & 0x00FF_FFFF) as u64).wrapping_mul(0x100000001b3);
            }
            // A row of one colour matches anywhere: it says nothing about the shift.
            let plain = row.iter().all(|&p| (p & 0x00FF_FFFF) == (row[0] & 0x00FF_FFFF));
            (h, plain)
        })
        .collect()
}

/// How far `next` moved up from `prev` (rows), when they overlap: the shift at which most of
/// next's informative top rows equal prev's rows lower down.
fn shift(prev: &[(u64, bool)], next: &[(u64, bool)]) -> Option<usize> {
    let h = prev.len();
    let mut best: Option<(usize, f32)> = None;
    for dy in 1..h.saturating_sub(8) {
        let (mut hit, mut seen) = (0usize, 0usize);
        for k in 0..h - dy {
            if next[k].1 {
                continue;
            }
            seen += 1;
            if next[k].0 == prev[k + dy].0 {
                hit += 1;
            }
        }
        if seen >= 6 && hit >= 6 {
            let score = hit as f32 / seen as f32;
            if score >= 0.6 && best.is_none_or(|b| score > b.1 + 0.02) {
                best = Some((dy, score));
            }
        }
    }
    best.map(|b| b.0)
}

unsafe fn scroll_and_stitch(area: RECT) -> (Vec<u8>, u32, u32) {
    let (w, h) = ((area.right - area.left) as usize, (area.bottom - area.top) as usize);
    if w < 16 || h < 32 {
        return (Vec::new(), 0, 0);
    }
    let mut back = POINT::default();
    let _ = GetCursorPos(&mut back);
    let centre = POINT { x: (area.left + area.right) / 2, y: (area.top + area.bottom) / 2 };
    // Let the screenshot overlay go away first.
    std::thread::sleep(Duration::from_millis(250));
    let mut prev = grab(area);
    if prev.len() != w * h {
        return (Vec::new(), 0, 0);
    }
    let mut result: Vec<u32> = prev.clone();
    let notches = if h > 700 { 3 } else if h > 360 { 2 } else { 1 };
    let mut still = 0;
    while !STOP.load(Ordering::Relaxed) && result.len() / w < MAX_HEIGHT {
        if GetAsyncKeyState(VK_ESCAPE.0 as i32) as u16 & 0x8000 != 0 {
            break;
        }
        let _ = SetCursorPos(centre.x, centre.y);
        let wheel = INPUT {
            r#type: INPUT_MOUSE,
            Anonymous: INPUT_0 { mi: MOUSEINPUT { dwFlags: MOUSEEVENTF_WHEEL, mouseData: (-120i32 * notches) as u32, ..Default::default() } },
        };
        SendInput(&[wheel], std::mem::size_of::<INPUT>() as i32);
        // Wait for the page to settle (smooth scrolling): two equal captures in a row.
        let start = Instant::now();
        let mut next = grab(area);
        loop {
            std::thread::sleep(Duration::from_millis(90));
            let again = grab(area);
            let settled = again == next;
            next = again;
            if settled || start.elapsed() > Duration::from_millis(1200) {
                break;
            }
        }
        if next.len() != w * h {
            break;
        }
        if next == prev {
            // Nothing moved: the bottom (or the area doesn't scroll).
            still += 1;
            if still >= 2 {
                break;
            }
            continue;
        }
        still = 0;
        let Some(dy) = shift(&row_hashes(&prev, w), &row_hashes(&next, w)) else { break };
        result.extend_from_slice(&next[(h - dy) * w..]);
        prev = next;
    }
    let _ = SetCursorPos(back.x, back.y);
    let rows = result.len() / w;
    let mut rgba = Vec::with_capacity(result.len() * 4);
    for p in result {
        rgba.extend_from_slice(&[(p >> 16) as u8, (p >> 8) as u8, p as u8, 255]);
    }
    (rgba, w as u32, rows as u32)
}

// ---- the bar under the area ----

struct Bar {
    finished: Arc<AtomicBool>,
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
    BAR.with(|b| *b.borrow_mut() = Some(Bar { finished }));
    let monitor = MonitorFromPoint(POINT { x: area.left, y: area.bottom }, MONITOR_DEFAULTTONEAREST);
    let mut info = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
    let _ = GetMonitorInfoW(monitor, &mut info);
    let work = info.rcWork;
    let mut dpi = (96u32, 96u32);
    let _ = windows::Win32::UI::HiDpi::GetDpiForMonitor(monitor, windows::Win32::UI::HiDpi::MDT_EFFECTIVE_DPI, &mut dpi.0, &mut dpi.1);
    let s = dpi.0 as f32 / 96.0;
    let (bw, bh) = ((360.0 * s) as i32, (34.0 * s) as i32);
    let mut x = (area.left + area.right) / 2 - bw / 2;
    let mut y = area.bottom + (8.0 * s) as i32;
    if y + bh > work.bottom {
        y = area.bottom - bh - (8.0 * s) as i32;
    }
    x = x.clamp(work.left, (work.right - bw).max(work.left));
    y = y.clamp(work.top, (work.bottom - bh).max(work.top));
    let Ok(hwnd) = CreateWindowExW(WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE, w!("CatHideLongBar"), w!("长截图"), WS_POPUP, x, y, bw, bh, None, None, Some(instance.into()), None) else {
        let _ = tx.send(0);
        return;
    };
    // Not in our own captures.
    let _ = SetWindowDisplayAffinity(hwnd, WDA_EXCLUDEFROMCAPTURE);
    let rgn = CreateRoundRectRgn(0, 0, bw + 1, bh + 1, (10.0 * s) as i32, (10.0 * s) as i32);
    let _ = SetWindowRgn(hwnd, Some(rgn), true);
    let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
    let _ = tx.send(hwnd.0 as isize);
    let mut msg = MSG::default();
    while GetMessageW(&mut msg, None, 0, 0).as_bool() {
        let _ = TranslateMessage(&msg);
        DispatchMessageW(&msg);
    }
    BAR.with(|b| *b.borrow_mut() = None);
}

unsafe extern "system" fn bar_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_PAINT => {
            let mut ps = PAINTSTRUCT::default();
            let dc = BeginPaint(hwnd, &mut ps);
            let mut r = RECT::default();
            let _ = GetClientRect(hwnd, &mut r);
            let brush = CreateSolidBrush(COLORREF(0x00212121));
            FillRect(dc, &r, brush);
            let _ = DeleteObject(brush.into());
            SetBkMode(dc, TRANSPARENT);
            SetTextColor(dc, COLORREF(0x00F0F0F0));
            let font = CreateFontW(-(r.bottom as f32 * 0.42) as i32, 0, 0, 0, 500, 0, 0, 0, DEFAULT_CHARSET, OUT_DEFAULT_PRECIS, CLIP_DEFAULT_PRECIS, CLEARTYPE_QUALITY, 0, w!("Microsoft YaHei UI"));
            let old = SelectObject(dc, font.into());
            let mut text: Vec<u16> = "长截图：正在自动滚动…  点这里或按 Esc 结束".encode_utf16().collect();
            DrawTextW(dc, &mut text, &mut r, DT_CENTER | DT_VCENTER | DT_SINGLELINE);
            SelectObject(dc, old);
            let _ = DeleteObject(font.into());
            let _ = EndPaint(hwnd, &ps);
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
    let _ = SIZE::default();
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

    #[test]
    fn finds_the_scroll() {
        let (w, h) = (120, 500);
        let p = page(3000, w);
        for (step, header) in [(150, 0), (300, 0), (120, 40), (37, 30)] {
            let a = screen(&p, w, 400, h, header);
            let b = screen(&p, w, 400 + step, h, header);
            assert_eq!(shift(&row_hashes(&a, w), &row_hashes(&b, w)), Some(step), "step {step} header {header}");
        }
        // Not moved / unrelated: no shift.
        let a = screen(&p, w, 0, h, 0);
        let c = screen(&p, w, 2000, h, 0);
        assert_eq!(shift(&row_hashes(&a, w), &row_hashes(&c, w)), None);
    }
}
