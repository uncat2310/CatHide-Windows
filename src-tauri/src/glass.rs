//! The two glasses of the native windows, drawn on the CPU from what is behind them (a panel is a
//! few hundred thousand pixels):
//! - `acrylic`: every panel, bar and menu — Windows' Acrylic recipe;
//! - `liquid` (液态玻璃): glisse's segmented-control lens, clear and bending at the rim — the picker's.
//!
//! `over` puts either onto a picture.

use std::sync::atomic::{AtomicU8, Ordering};

#[cfg(windows)]
pub unsafe fn monitor_work_area(monitor: windows::Win32::Graphics::Gdi::HMONITOR) -> (windows::Win32::Foundation::RECT, f32) {
    use windows::Win32::Graphics::Gdi::{GetMonitorInfoW, MONITORINFO};
    let mut info = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
    let _ = GetMonitorInfoW(monitor, &mut info);
    let work = info.rcWork;
    let mut dpi = (96u32, 96u32);
    let _ = windows::Win32::UI::HiDpi::GetDpiForMonitor(monitor, windows::Win32::UI::HiDpi::MDT_EFFECTIVE_DPI, &mut dpi.0, &mut dpi.1);
    let s = dpi.0 as f32 / 96.0;
    (work, s)
}

/// 0 = follow Windows, 1 = light, 2 = dark (the app's own setting, sent from the page).
static THEME: AtomicU8 = AtomicU8::new(0);

pub fn set_theme(theme: &str) {
    THEME.store(
        match theme {
            "light" => 1,
            "dark" => 2,
            _ => 0,
        },
        Ordering::Relaxed,
    );
}

/// Dark glass (light icons) or light glass (dark icons), as the app.
pub fn dark() -> bool {
    match THEME.load(Ordering::Relaxed) {
        1 => false,
        2 => true,
        _ => !system_light(),
    }
}

fn system_light() -> bool {
    use windows::core::w;
    use windows::Win32::System::Registry::{RegGetValueW, HKEY_CURRENT_USER, RRF_RT_REG_DWORD};
    let mut v: u32 = 1;
    let mut size = 4u32;
    let ok = unsafe {
        RegGetValueW(HKEY_CURRENT_USER, w!("Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize"), w!("AppsUseLightTheme"), RRF_RT_REG_DWORD, None, Some(&mut v as *mut u32 as *mut _), Some(&mut size))
    };
    ok.is_err() || v != 0
}

/// Box blur (three passes ≈ Gaussian) of a BGRA buffer, in place.
fn blur(px: &mut [u8], w: usize, h: usize, r: usize) {
    if r == 0 || w == 0 || h == 0 {
        return;
    }
    let mut tmp = vec![0u8; px.len()];
    for _ in 0..3 {
        // Horizontal into tmp, vertical back.
        for y in 0..h {
            let row = y * w * 4;
            let mut sum = [0u32; 3];
            for k in 0..=r.min(w - 1) {
                for c in 0..3 {
                    sum[c] += px[row + k * 4 + c] as u32;
                }
            }
            let mut n = (r.min(w - 1) + 1) as u32;
            for x in 0..w {
                for c in 0..3 {
                    tmp[row + x * 4 + c] = (sum[c] / n) as u8;
                }
                let add = x + r + 1;
                if add < w {
                    for c in 0..3 {
                        sum[c] += px[row + add * 4 + c] as u32;
                    }
                    n += 1;
                }
                if x >= r {
                    let drop = x - r;
                    for c in 0..3 {
                        sum[c] -= px[row + drop * 4 + c] as u32;
                    }
                    n -= 1;
                }
            }
        }
        for x in 0..w {
            let mut sum = [0u32; 3];
            for k in 0..=r.min(h - 1) {
                for c in 0..3 {
                    sum[c] += tmp[(k * w + x) * 4 + c] as u32;
                }
            }
            let mut n = (r.min(h - 1) + 1) as u32;
            for y in 0..h {
                for c in 0..3 {
                    px[(y * w + x) * 4 + c] = (sum[c] / n) as u8;
                }
                let add = y + r + 1;
                if add < h {
                    for c in 0..3 {
                        sum[c] += tmp[(add * w + x) * 4 + c] as u32;
                    }
                    n += 1;
                }
                if y >= r {
                    let drop = y - r;
                    for c in 0..3 {
                        sum[c] -= tmp[(drop * w + x) * 4 + c] as u32;
                    }
                    n -= 1;
                }
            }
        }
    }
}

/// A BGRA picture at half size, each pixel the mean of a 2×2 block.
fn halve(px: &[u8], w: usize, h: usize) -> Vec<u8> {
    let (hw, hh) = (w.div_ceil(2), h.div_ceil(2));
    let mut out = vec![0u8; hw * hh * 4];
    for y in 0..hh {
        let (y0, y1) = (2 * y, (2 * y + 1).min(h - 1));
        for x in 0..hw {
            let (x0, x1) = (2 * x, (2 * x + 1).min(w - 1));
            for c in 0..4 {
                let sum = px[(y0 * w + x0) * 4 + c] as u32 + px[(y0 * w + x1) * 4 + c] as u32 + px[(y1 * w + x0) * 4 + c] as u32 + px[(y1 * w + x1) * 4 + c] as u32;
                out[(y * hw + x) * 4 + c] = ((sum + 2) / 4) as u8;
            }
        }
    }
    out
}

/// Signed distance to a rounded rectangle (negative inside) and its outward normal.
fn sd(px: f32, py: f32, w: f32, h: f32, r: f32) -> (f32, f32, f32) {
    let (cx, cy) = (w / 2.0, h / 2.0);
    let (qx, qy) = ((px - cx).abs() - (cx - r), (py - cy).abs() - (cy - r));
    let (ox, oy) = (qx.max(0.0), qy.max(0.0));
    let outside = (ox * ox + oy * oy).sqrt();
    let d = outside + qx.max(qy).min(0.0) - r;
    // Normal: toward the nearest edge.
    let (mut nx, mut ny) = if outside > 0.0 { (ox / outside, oy / outside) } else if qx > qy { (1.0, 0.0) } else { (0.0, 1.0) };
    if px < cx {
        nx = -nx;
    }
    if py < cy {
        ny = -ny;
    }
    (d, nx, ny)
}

/// The light at a glass's edge, shared by both kinds: a hairline rim, strongest toward the
/// top-left (where the light comes from) and faintly at the bottom-right. `d`: signed distance to
/// the edge (negative inside), (`nx`, `ny`): the outward normal there. 0–1.
fn rim(d: f32, nx: f32, ny: f32, scale: f32) -> f32 {
    let ln = nx * -0.5 + ny * -0.86;
    (1.0 - (-d / (1.1 * scale)).clamp(0.0, 1.0)) * (0.08 + 0.58 * ln.max(0.0).powi(2) + 0.2 * (-ln).max(0.0).powi(3))
}

/// How far around a panel `acrylic` looks (its blur reaches that far): callers grab what is behind
/// the panel with this much room on every side. Physical pixels at the screen's DPI `scale`.
pub fn reach(scale: f32) -> i32 {
    (2.0 * ACRYLIC_BLUR * scale).round() as i32
}

/// Acrylic's blur: a Gaussian of this standard deviation (DIPs), as Windows' own.
const ACRYLIC_BLUR: f32 = 30.0;

/// W3C blend helpers on 0–1 RGB.
fn lum(c: [f32; 3]) -> f32 {
    0.3 * c[0] + 0.59 * c[1] + 0.11 * c[2]
}
fn set_lum(c: [f32; 3], l: f32) -> [f32; 3] {
    let d = l - lum(c);
    let c = [c[0] + d, c[1] + d, c[2] + d];
    let l = lum(c);
    let (n, x) = (c[0].min(c[1]).min(c[2]), c[0].max(c[1]).max(c[2]));
    let mut out = c;
    if n < 0.0 {
        out = out.map(|v| l + (v - l) * l / (l - n).max(1e-6));
    }
    if x > 1.0 {
        out = out.map(|v| l + (v - l) * (1.0 - l) / (x - l).max(1e-6));
    }
    out
}

/// Acrylic — the material of every native panel (the screenshot toolbar and its labels, the
/// 长截图 / 录屏 bars, the glass menus), made with Windows' own recipe (WinUI's AcrylicBrush, which
/// the system's Acrylic windows also follow) from what is behind: a strong Gaussian blur; its
/// luminosity pulled toward the theme's (the colours stay, the brightness evens out); the tint;
/// a 2 % grain; a hairline stroke. The screenshot overlay shows a still picture, so this gives
/// what the system's Acrylic would over it.
///
/// `back`: the BGRA pixels of a bigger area (`bw`×`bh`) in which the panel's top-left sits at
/// (`ox`, `oy`) — `reach` on every side keeps the blur even at the edges. `scale`: the screen's
/// DPI scale. Returns the `w`×`h` panel (rounded `radius`) as premultiplied BGRA, coverage in alpha.
#[allow(clippy::too_many_arguments)]
pub fn acrylic(back: &[u8], bw: usize, bh: usize, ox: usize, oy: usize, w: usize, h: usize, radius: f32, scale: f32, dark: bool) -> Vec<u8> {
    // Blurred at a quarter of the size (a sixteenth of the work): the blur leaves nothing finer.
    let (half, hw, hh) = (halve(back, bw, bh), bw.div_ceil(2), bh.div_ceil(2));
    let (mut soft, sw, sh) = (halve(&half, hw, hh), hw.div_ceil(2), hh.div_ceil(2));
    drop(half);
    // Three box passes of radius r ≈ a Gaussian of σ² = r(r + 1).
    let sigma = ACRYLIC_BLUR * scale / 4.0;
    blur(&mut soft, sw, sh, ((sigma * sigma + 0.25).sqrt() - 0.5).round().max(1.0) as usize);
    let sample = |x: f32, y: f32| -> [f32; 3] {
        let (qx, qy) = ((x * 0.25 - 0.375).clamp(0.0, (sw - 1) as f32), (y * 0.25 - 0.375).clamp(0.0, (sh - 1) as f32));
        let (x0, y0) = (qx as usize, qy as usize);
        let (x1, y1) = ((x0 + 1).min(sw - 1), (y0 + 1).min(sh - 1));
        let (fx, fy) = (qx - x0 as f32, qy - y0 as f32);
        let at = |xx: usize, yy: usize, c: usize| soft[(yy * sw + xx) * 4 + c] as f32;
        // BGRA → RGB, 0–1.
        let mut out = [0.0; 3];
        for (k, c) in [2usize, 1, 0].into_iter().enumerate() {
            let top = at(x0, y0, c) + (at(x1, y0, c) - at(x0, y0, c)) * fx;
            let bottom = at(x0, y1, c) + (at(x1, y1, c) - at(x0, y1, c)) * fx;
            out[k] = (top + (bottom - top) * fy) / 255.0;
        }
        out
    };
    // Windows' default Acrylic (AcrylicBackgroundFillColorDefault): tint, its opacity, the
    // luminosity's opacity.
    let (tint, tint_a, lum_a): ([f32; 3], f32, f32) = if dark { ([0.173, 0.173, 0.173], 0.15, 0.96) } else { ([0.988, 0.988, 0.988], 0.0, 0.85) };
    let stroke: (f32, f32) = if dark { (1.0, 0.08) } else { (0.0, 0.1) };
    let mut out = vec![0u8; w * h * 4];
    for y in 0..h {
        for x in 0..w {
            let (px, py) = (x as f32 + 0.5, y as f32 + 0.5);
            let (d, _, _) = sd(px, py, w as f32, h as f32, radius);
            let cover = (0.5 - d).clamp(0.0, 1.0);
            if cover <= 0.0 {
                continue;
            }
            let b = sample(ox as f32 + px, oy as f32 + py);
            // Luminosity layer, then the tint in Color mode, each at its opacity.
            let l = set_lum(b, lum(tint));
            let c1 = [0, 1, 2].map(|k| b[k] + (l[k] - b[k]) * lum_a);
            let t = set_lum(tint, lum(c1));
            let mut c = [0, 1, 2].map(|k| c1[k] + (t[k] - c1[k]) * tint_a);
            // The grain: a fixed pattern (the same panel always looks the same), 2 %.
            let mut n = (x as u32).wrapping_mul(0x9E37_79B1) ^ (y as u32).wrapping_mul(0x85EB_CA77);
            n ^= n >> 15;
            n = n.wrapping_mul(0x2C1B_3C6D);
            n ^= n >> 12;
            let grain = (n & 0xFF) as f32 / 255.0;
            // The stroke along the edge.
            let edge = (1.0 - (-d / scale).clamp(0.0, 1.0)) * stroke.1;
            for v in &mut c {
                *v += (grain - *v) * 0.02;
                *v += (stroke.0 - *v) * edge;
            }
            let o = (y * w + x) * 4;
            for (k, v) in [c[2], c[1], c[0]].into_iter().enumerate() {
                out[o + k] = (v.clamp(0.0, 1.0) * 255.0 * cover) as u8;
            }
            out[o + 3] = (255.0 * cover) as u8;
        }
    }
    out
}

/// 液态玻璃 — the lens of glisse's segmented control (the app's), for the native picker: clear,
/// what is under it seen as it is (not enlarged, as glisse keeps the labels' size) and bent a
/// little inward along the rounded rim (glisse's SEGMENT_LENS), with glisse's faint shade on a
/// light page and the light on its rim — both coming in with its `lift` (0 at rest, 1 lifted).
/// `back` / `bw` / `bh` / `ox` / `oy` / `scale` as for `acrylic`; premultiplied BGRA out.
#[allow(clippy::too_many_arguments)]
pub fn liquid(back: &[u8], bw: usize, bh: usize, ox: usize, oy: usize, w: usize, h: usize, radius: f32, scale: f32, dark: bool, lift: f32) -> Vec<u8> {
    let bevel = (0.45 * radius).max(1.0);
    let refract = 2.0 * scale * lift;
    // Bilinear, so the bent labels stay smooth.
    let sample = |x: f32, y: f32| -> [f32; 3] {
        let x = x.clamp(0.0, bw as f32 - 1.001);
        let y = y.clamp(0.0, bh as f32 - 1.001);
        let (x0, y0) = (x.floor() as usize, y.floor() as usize);
        let (fx, fy) = (x - x0 as f32, y - y0 as f32);
        let at = |xx: usize, yy: usize, c: usize| back[(yy * bw + xx) * 4 + c] as f32;
        let mut out = [0f32; 3];
        for (c, o) in out.iter_mut().enumerate() {
            let top = at(x0, y0, c) * (1.0 - fx) + at(x0 + 1, y0, c) * fx;
            let bottom = at(x0, y0 + 1, c) * (1.0 - fx) + at(x0 + 1, y0 + 1, c) * fx;
            *o = top * (1.0 - fy) + bottom * fy;
        }
        out
    };
    // glisse's --lg-segment-lens: black at 3 % on a light page, nothing on a dark one.
    let shade = if dark { 0.0 } else { 0.03 * lift };
    let shine = if dark { 170.0 } else { 220.0 } * lift;
    let mut out = vec![0u8; w * h * 4];
    for y in 0..h {
        for x in 0..w {
            let (px, py) = (x as f32 + 0.5, y as f32 + 0.5);
            let (d, nx, ny) = sd(px, py, w as f32, h as f32, radius);
            let cover = (0.5 - d).clamp(0.0, 1.0);
            if cover <= 0.0 {
                continue;
            }
            let t = (-d / bevel).clamp(0.0, 1.0);
            let prof = (1.0 - t) * (1.0 - t);
            let mut c = sample(ox as f32 + px - nx * prof * refract, oy as f32 + py - ny * prof * refract);
            let light = rim(d, nx, ny, scale) * shine;
            for v in &mut c {
                *v = (*v * (1.0 - shade) + light).min(255.0);
            }
            let o = (y * w + x) * 4;
            out[o] = (c[0] * cover) as u8;
            out[o + 1] = (c[1] * cover) as u8;
            out[o + 2] = (c[2] * cover) as u8;
            out[o + 3] = (255.0 * cover) as u8;
        }
    }
    out
}

/// Puts a glass (premultiplied BGRA, `w`×`h`, from `acrylic` / `liquid`) over `dst` (BGRA,
/// `dw`×`dh`) with its top-left at (`x`, `y`); whatever falls outside `dst` is left out.
#[allow(clippy::too_many_arguments)]
pub fn over(dst: &mut [u8], dw: i32, dh: i32, glass: &[u8], x: i32, y: i32, w: i32, h: i32) {
    for gy in 0..h {
        let dy = y + gy;
        if dy < 0 || dy >= dh {
            continue;
        }
        for gx in 0..w {
            let dx = x + gx;
            if dx < 0 || dx >= dw {
                continue;
            }
            let s = ((gy * w + gx) * 4) as usize;
            let a = glass[s + 3] as u32;
            if a == 0 {
                continue;
            }
            let d = ((dy * dw + dx) * 4) as usize;
            for c in 0..3 {
                dst[d + c] = (glass[s + c] as u32 + dst[d + c] as u32 * (255 - a) / 255).min(255) as u8;
            }
        }
    }
}

/// A soft drop shadow's alpha at (x, y) around a rounded rectangle of `w`×`h`.
pub fn shadow_alpha(x: f32, y: f32, w: f32, h: f32, r: f32, spread: f32) -> u32 {
    let (cx, cy) = (w / 2.0, h / 2.0);
    let (qx, qy) = ((x - cx).abs() - (cx - r), (y - cy).abs() - (cy - r));
    let d = (qx.max(0.0).powi(2) + qy.max(0.0).powi(2)).sqrt() + qx.max(qy).min(0.0) - r;
    let t = (1.0 - d.max(0.0) / spread).clamp(0.0, 1.0);
    (t * t * 70.0) as u32
}

/// A layered window's pixels: the `w`×`h` glass panel (from `acrylic`) with a soft shadow in a
/// margin of `pad` around it. Premultiplied BGRA, (`w` + 2·`pad`) × (`h` + 2·`pad`).
pub unsafe fn panel(rect: windows::Win32::Foundation::RECT, pad: i32, radius: f32, scale: f32, dark: bool) -> Option<Vec<u8>> {
    use windows::Win32::Foundation::RECT;
    let RECT { left, top, right, bottom } = rect;
    let (w, h, m) = (right - left, bottom - top, reach(scale));
    let src = crate::snip::Surface::capture(RECT { left: left - m, top: top - m, right: right + m, bottom: bottom + m })?;
    let glass = acrylic(src.pixels(), (w + 2*m) as usize, (h + 2*m) as usize, m as usize, m as usize, w as usize, h as usize, radius, scale, dark);
    Some(with_shadow(&glass, w, h, pad, radius, scale))
}

fn with_shadow(glass: &[u8], w: i32, h: i32, pad: i32, radius: f32, scale: f32) -> Vec<u8> {
    let (ww, wh) = (w + pad * 2, h + pad * 2);
    let mut out = vec![0u8; (ww * wh * 4) as usize];
    for y in 0..wh {
        for x in 0..ww {
            let o = ((y * ww + x) * 4) as usize;
            let (gx, gy) = (x - pad, y - pad);
            let sh = shadow_alpha(gx as f32 + 0.5, gy as f32 + 0.5 - 2.0 * scale, w as f32, h as f32, radius, pad as f32);
            if gx >= 0 && gy >= 0 && gx < w && gy < h {
                let i = ((gy * w + gx) * 4) as usize;
                let a = glass[i + 3] as u32;
                if a > 0 {
                    // Glass over its shadow.
                    out[o..o + 3].copy_from_slice(&glass[i..i + 3]);
                    out[o + 3] = (a + sh * (255 - a) / 255).min(255) as u8;
                    continue;
                }
            }
            out[o + 3] = sh as u8;
        }
    }
    out
}

/// Premultiplied BGRA over a mid grey, as RGBA: a test picture of a layered window.
pub fn over_grey(px: &[u8]) -> Vec<u8> {
    px.chunks(4)
        .flat_map(|p| {
            let a = p[3] as u32;
            let over = |c: u8| (c as u32 + 128 * (255 - a) / 255).min(255) as u8;
            [over(p[2]), over(p[1]), over(p[0]), 255]
        })
        .collect()
}

#[cfg(test)]
mod tests {
    /// Renders a toolbar-sized panel over a busy background, light and dark, to look at.
    #[test]
    fn looks() {
        let (bw, bh) = (900usize, 220usize);
        let mut back = vec![0u8; bw * bh * 4];
        for y in 0..bh {
            for x in 0..bw {
                let i = (y * bw + x) * 4;
                // Stripes of colour and dark "text" bars.
                let text = (y / 14) % 3 == 1 && (x / 9) % 7 != 0;
                let (r, g, b) = if text { (30, 30, 34) } else { ((x * 255 / bw) as u8, 200, (255 - y * 255 / bh) as u8) };
                back[i..i + 4].copy_from_slice(&[b, g, r, 255]);
            }
        }
        for dark in [false, true] {
            let (w, h) = (700usize, 76usize);
            let (ox, oy) = (100usize, 72usize);
            let g = super::acrylic(&back, bw, bh, ox, oy, w, h, 38.0, 2.0, dark);
            let mut out = back.clone();
            super::over(&mut out, bw as i32, bh as i32, &g, ox as i32, oy as i32, w as i32, h as i32);
            assert_eq!(&out[..oy*bw*4], &back[..oy*bw*4]);
            assert_ne!(out, back);
            let mid = ((oy+h/2)*bw+ox+w/2)*4;
            assert_eq!(out[mid] < 128, dark);
        }
    }
}
