//! Liquid glass for the native windows (the screenshot toolbar, the long-capture bar), the same
//! recipe as the app's own bars (shaders.ts FS_GLASS): what is behind, lightly blurred and a little
//! more saturated, bent inward along the rounded rim; a tint for the theme; a hairline of light
//! toward the top-left. Computed on the CPU for a panel's few hundred thousand pixels.

use std::sync::atomic::{AtomicU8, Ordering};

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

/// A glass panel `w`×`h` (rounded `radius`) made from `back`: the BGRA pixels of a bigger area
/// (`bw`×`bh`) in which the panel's top-left sits at (`ox`, `oy`). Returns premultiplied BGRA with
/// the panel's coverage in alpha (0 outside the rounded corners). `scale`: the screen's DPI scale.
/// `frost` (0–1): how much text the panel carries. Bars of icons (low) show what is behind sharp and
/// barely tinted, as the Mac's glass; text panels (high) take a slight blur and may veil a little
/// more where the screen behind would make the words hard to read.
#[allow(clippy::too_many_arguments)]
pub fn panel(back: &[u8], bw: usize, bh: usize, ox: usize, oy: usize, w: usize, h: usize, radius: f32, scale: f32, dark: bool, frost: f32) -> Vec<u8> {
    let frost = frost.clamp(0.0, 1.0);
    // Bars of icons barely at all; text panels (the 划词 / OCR popup) frosted, as the home screen.
    let r = (frost * frost * 12.0 * scale).round() as usize;
    // A heavy blur is made at half size (a quarter of the work, and the popup's live glass remakes
    // it whenever the screen behind changes); what the blur leaves can't tell the difference.
    let half = r >= 6;
    let (mut soft, sw, sh) = if half { (halve(back, bw, bh), bw.div_ceil(2), bh.div_ceil(2)) } else { (back.to_vec(), bw, bh) };
    blur(&mut soft, sw, sh, if half { r / 2 } else { r });
    let tint: [f32; 3] = if dark { [30.0, 30.0, 32.0] } else { [250.0, 250.0, 252.0] };
    // As clear as reading allows: over a bright screen light glass is nearly clear, over a dark one
    // it veils just enough for dark icons and text to read; dark glass the other way round. One
    // amount for the whole panel, from how bright the screen under it is.
    // The blurred screen at a point of `back` (bilinear from the half-size one).
    let sample = |x: f32, y: f32| -> [f32; 3] {
        if !half {
            let xi = (x.round() as isize).clamp(0, bw as isize - 1) as usize;
            let yi = (y.round() as isize).clamp(0, bh as isize - 1) as usize;
            let i = (yi * bw + xi) * 4;
            return [soft[i] as f32, soft[i + 1] as f32, soft[i + 2] as f32];
        }
        let (hx, hy) = ((x * 0.5 - 0.25).clamp(0.0, (sw - 1) as f32), (y * 0.5 - 0.25).clamp(0.0, (sh - 1) as f32));
        let (x0, y0) = (hx as usize, hy as usize);
        let (x1, y1) = ((x0 + 1).min(sw - 1), (y0 + 1).min(sh - 1));
        let (fx, fy) = (hx - x0 as f32, hy - y0 as f32);
        let at = |xx: usize, yy: usize, c: usize| soft[(yy * sw + xx) * 4 + c] as f32;
        let mut out = [0.0; 3];
        for (c, o) in out.iter_mut().enumerate() {
            let top = at(x0, y0, c) + (at(x1, y0, c) - at(x0, y0, c)) * fx;
            let bottom = at(x0, y1, c) + (at(x1, y1, c) - at(x0, y1, c)) * fx;
            *o = top + (bottom - top) * fy;
        }
        out
    };
    let mean = {
        let (mut sum, mut n) = (0f64, 0f64);
        for y in (oy..oy + h).step_by(3) {
            for x in (ox..ox + w).step_by(3) {
                if x < bw && y < bh {
                    let c = sample(x as f32, y as f32);
                    sum += (0.114 * c[0] + 0.587 * c[1] + 0.299 * c[2]) as f64;
                    n += 1.0;
                }
            }
        }
        if n > 0.0 { (sum / n) as f32 } else { 128.0 }
    };
    let amount = if dark {
        ((mean - 75.0) / (mean - 30.0).max(1.0)).clamp(0.14 + 0.42 * frost * frost, 0.5 + 0.3 * frost)
    } else {
        ((205.0 - mean) / (251.0 - mean).max(1.0)).clamp(0.08 + 0.38 * frost * frost, 0.48 + 0.3 * frost)
    };
    let bevel = (14.0 * scale).min(radius.max(1.0));
    let refract = 20.0 * scale;
    let (lx, ly) = (-0.5f32, -0.86f32);
    let mut out = vec![0u8; w * h * 4];
    for y in 0..h {
        for x in 0..w {
            let (px, py) = (x as f32 + 0.5, y as f32 + 0.5);
            let (d, nx, ny) = sd(px, py, w as f32, h as f32, radius);
            let cover = (0.5 - d).clamp(0.0, 1.0);
            if cover <= 0.0 {
                continue;
            }
            // Bent inward near the rim, as a thick curved edge does.
            let t = (-d / bevel).clamp(0.0, 1.0);
            let prof = (1.0 - t) * (1.0 - t);
            let (sx, sy) = (ox as f32 + px - nx * prof * refract, oy as f32 + py - ny * prof * refract);
            let mut c = sample(sx, sy);
            // A little more colour, then the tint.
            let l = 0.114 * c[0] + 0.587 * c[1] + 0.299 * c[2];
            for k in 0..3 {
                c[k] = (l + (c[k] - l) * 1.25).clamp(0.0, 255.0);
                c[k] = c[k] * (1.0 - amount) + tint[k] * amount;
            }
            // Light: a soft glow along the bend, a hairline rim strongest toward the top-left.
            let ln = nx * lx + ny * ly;
            let glow = prof.powi(2) * if dark { 18.0 } else { 26.0 };
            let rim = (1.0 - (-d / (1.1 * scale)).clamp(0.0, 1.0)) * (0.06 + 0.55 * ln.max(0.0).powi(2) + 0.15 * (-ln).max(0.0).powi(3)) * if dark { 150.0 } else { 230.0 };
            for v in &mut c {
                *v = (*v + glow + rim).min(255.0);
            }
            if !dark {
                // A faint shade inside the lower rim, and a hairline at the very edge: the curve
                // and the outline that keep light glass visible over a white screen.
                let shade = 1.0 - 0.07 * prof.powi(2) * (-ln).max(0.0);
                let edge = 1.0 - 0.1 * (1.0 - (-d / (0.9 * scale)).clamp(0.0, 1.0));
                for v in &mut c {
                    *v *= shade * edge;
                }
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

/// A clear magnifying lens `w`×`h` (rounded `radius`) over `back` (`bw`×`bh`, the lens's top-left
/// at `ox`, `oy`): what is under it enlarged `zoom` times about its centre and bent inward at the
/// rim, barely tinted, with the same light at the edge as `panel` — the segmented control's lens
/// while it is pressed or dragged. Premultiplied BGRA with the lens's coverage in alpha.
#[allow(clippy::too_many_arguments)]
pub fn lens(back: &[u8], bw: usize, bh: usize, ox: usize, oy: usize, w: usize, h: usize, radius: f32, scale: f32, dark: bool, zoom: f32) -> Vec<u8> {
    let bevel = (0.45 * radius).max(1.0);
    let refract = 5.0 * scale;
    let (lx, ly) = (-0.5f32, -0.86f32);
    let (cx, cy) = (ox as f32 + w as f32 / 2.0, oy as f32 + h as f32 / 2.0);
    // Bilinear, so the enlarged labels stay smooth.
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
            let sx = cx + (px - w as f32 / 2.0) / zoom - nx * prof * refract;
            let sy = cy + (py - h as f32 / 2.0) / zoom - ny * prof * refract;
            let mut c = sample(sx, sy);
            let tint = if dark { 0.08 } else { 0.12 };
            for v in &mut c {
                *v = *v * (1.0 - tint) + 255.0 * tint;
            }
            let ln = nx * lx + ny * ly;
            let glow = prof.powi(2) * if dark { 26.0 } else { 34.0 };
            let rim = (1.0 - (-d / (1.1 * scale)).clamp(0.0, 1.0)) * (0.1 + 0.6 * ln.max(0.0).powi(2) + 0.25 * (-ln).max(0.0).powi(3)) * if dark { 170.0 } else { 220.0 };
            for v in &mut c {
                *v = (*v + glow + rim).min(255.0);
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

/// A soft drop shadow's alpha at (x, y) around a rounded rectangle of `w`×`h`.
pub fn shadow_alpha(x: f32, y: f32, w: f32, h: f32, r: f32, spread: f32) -> u32 {
    let (cx, cy) = (w / 2.0, h / 2.0);
    let (qx, qy) = ((x - cx).abs() - (cx - r), (y - cy).abs() - (cy - r));
    let d = (qx.max(0.0).powi(2) + qy.max(0.0).powi(2)).sqrt() + qx.max(qy).min(0.0) - r;
    let t = (1.0 - d.max(0.0) / spread).clamp(0.0, 1.0);
    (t * t * 70.0) as u32
}

/// A layered window's pixels: the `w`×`h` glass panel (from `panel`) with a soft shadow in a
/// margin of `pad` around it. Premultiplied BGRA, (`w` + 2·`pad`) × (`h` + 2·`pad`).
pub fn with_shadow(glass: &[u8], w: i32, h: i32, pad: i32, radius: f32, scale: f32) -> Vec<u8> {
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
            let g = super::panel(&back, bw, bh, ox, oy, w, h, 38.0, 2.0, dark, 0.15);
            let mut out = back.clone();
            for y in 0..h {
                for x in 0..w {
                    let s = (y * w + x) * 4;
                    let a = g[s + 3] as u32;
                    let d = ((y + oy) * bw + x + ox) * 4;
                    for c in 0..3 {
                        out[d + c] = (g[s + c] as u32 + out[d + c] as u32 * (255 - a) / 255) as u8;
                    }
                }
            }
            let rgba: Vec<u8> = out.chunks(4).flat_map(|p| [p[2], p[1], p[0], 255]).collect();
            let png = crate::encode_png(bw as u32, bh as u32, &rgba).unwrap();
            std::fs::write(format!("E:/Projects/CatHide-Windows/.tools/shots/r2/glass-native-{}.png", if dark { "dark" } else { "light" }), png).unwrap();
        }
    }
}
