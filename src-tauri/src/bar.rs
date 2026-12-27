//! Floating controls shared by long screenshots and recording.
use windows::core::PCWSTR;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, SIZE, WPARAM};
use windows::Win32::Graphics::GdiPlus as gp;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::*;

pub(crate) unsafe fn create(name: PCWSTR, title: PCWSTR, proc: WNDPROC, pos: POINT, size: SIZE) -> windows::core::Result<HWND> {
    let class = WNDCLASSEXW {
        cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
        lpfnWndProc: proc,
        hInstance: GetModuleHandleW(None)?.into(),
        hCursor: LoadCursorW(None, IDC_HAND).unwrap_or_default(),
        lpszClassName: name,
        ..Default::default()
    };
    RegisterClassExW(&class);
    let hwnd = CreateWindowExW(
        WS_EX_LAYERED | WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
        name, title, WS_POPUP, pos.x, pos.y, size.cx, size.cy, None, None, Some(class.hInstance), None,
    )?;
    let _ = SetWindowDisplayAffinity(hwnd, WDA_EXCLUDEFROMCAPTURE);
    Ok(hwnd)
}

pub(crate) unsafe fn default_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_MOUSEACTIVATE => LRESULT(MA_NOACTIVATE as isize),
        WM_CLOSE => { let _ = DestroyWindow(hwnd); LRESULT(0) }
        WM_DESTROY => { PostQuitMessage(0); LRESULT(0) }
        _ => DefWindowProcW(hwnd, msg, wp, lp),
    }
}

/// Only the blurred glass, never the unfiltered pixels from behind the bar.
pub(crate) struct Backdrop {
    rect: RECT,
    pad: i32,
    scale: f32,
    dark: bool,
    pixels: Vec<u8>,
}

/// Repainting a counter must not synchronously read the desktop on every tick.
/// A caller that needs a live backdrop (scroll capture) passes an empty cache.
pub(crate) unsafe fn paint(hwnd: HWND, (w, h): (i32, i32), pad: i32, scale: f32, cache: &mut Option<Backdrop>, dump: Option<&str>, draw: impl FnOnce(*mut gp::GpGraphics, RECT, bool)) {
    let mut wr = RECT::default();
    if GetWindowRect(hwnd, &mut wr).is_err() { return; }
    let (left, top) = (wr.left + pad, wr.top + pad);
    let rect = RECT { left, top, right: left + w, bottom: top + h };
    let dark = crate::glass::dark();
    let base = match cache {
        Some(bg) if bg.rect == rect && bg.pad == pad && bg.scale == scale && bg.dark == dark => bg,
        _ => {
            let Some(pixels) = crate::glass::panel(rect, pad, h as f32 / 2.0, scale, dark) else { return };
            cache.insert(Backdrop { rect, pad, scale, dark, pixels })
        }
    };
    let (ww, wh) = (w + 2 * pad, h + 2 * pad);
    let Some(mut surface) = crate::snip::Surface::new(ww, wh) else { return };
    surface.pixels_mut().copy_from_slice(&base.pixels);
    surface.draw(|g| draw(g, RECT { left: pad, top: pad, right: pad + w, bottom: pad + h }, dark));
    surface.present(hwnd, POINT { x: wr.left, y: wr.top }, 255);
    if let Some(path) = dump {
        if let Ok(png) = crate::encode_png(ww as u32, wh as u32, &crate::glass::over_grey(surface.pixels())) {
            crate::test_png(path, png);
        }
    }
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
