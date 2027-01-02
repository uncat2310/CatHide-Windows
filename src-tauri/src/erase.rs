//! 原位翻译: the original text taken out of the picture before its translation is written in its
//! place, and how the original looked (bold or not, left or centred), so the translation can
//! look the same.
//!
//! Erasing: the text's own pixels are found (those leaning from the background colour toward the
//! text colour, a little grown to take the anti-aliased edge too) and filled in from the
//! picture around them with a push-pull pyramid: a flat background comes back flat, a gradient
//! or a photo continues smoothly, and borders, bubbles and icons beside the text stay as they
//! were (a solid card used to cover them).

use crate::detect::Rect;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Align {
    Left,
    Center,
}

impl Align {
    pub fn name(self) -> &'static str {
        match self {
            Align::Left => "left",
            Align::Center => "center",
        }
    }
}

/// The picture at a paragraph with its text taken out: RGBA, `w`×`h`, top-left at (`x`, `y`).
#[derive(Clone)]
pub struct Patch {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
    pub rgba: Vec<u8>,
}

/// On uniform paper the exact ink bounds are enough to erase the row.
/// No bitmap needs to be allocated, encoded, sent to the UI or decoded.
#[derive(Clone, Copy, serde::Serialize)]
pub struct PaperRow {
    pub area: Rect,
    pub underline: Option<Rect>,
}

pub struct Look {
    /// The background right under the text and the text's colour, measured there (a white label
    /// on a blue button: blue and white, whatever is further around it).
    pub bg: [u8; 3],
    pub fg: [u8; 3],
    pub bold: bool,
    pub align: Align,
    pub patch: Option<Patch>,
    pub paper: Vec<PaperRow>,
}

fn dist(a: [f32; 3], b: [f32; 3]) -> f32 {
    ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2) + (a[2] - b[2]).powi(2)).sqrt()
}

/// The OCR rectangle often includes the descenders of the line above
/// and the top of the next row. Follow the ink band at its own midpoint.
/// A table border extends beyond the text. A link underline ends with it
/// and may have small interruptions below letters such as g, p and y.
fn paper_row(rgba: &[u8], iw: i32, ih: i32, r: &Rect, background: [u8; 3], foreground: [u8; 3]) -> Option<PaperRow> {
    if r.w < r.h || r.h < 12. || r.h > 1024. {
        return None;
    }
    let (x, y, w, h) = clamp_rect(r.x, r.y, r.w, r.h, iw, ih);
    if w < 12 || h < 10 {
        return None;
    }
    let pixels = rgba.as_chunks::<4>().0;
    let at = |a: i32, b: i32| pixels[(b * iw + a) as usize];
    let ink = |p: [u8; 4]| (0..3).any(|i| p[i].abs_diff(background[i]) > 10);
    let col = (h / 4).max(2);
    let mut counts = Vec::with_capacity(h as usize);
    for j in y..y + h {
        let offset = (j * iw + x) as usize;
        let n = pixels[offset..offset + w as usize].iter().filter(|&&p| ink(p)).count();
        counts.push(n as i32);
    }
    let marked = |j: i32| counts[j as usize] > 0;
    if !marked(h / 2) {
        return None;
    }
    let mut top = h / 2;
    let mut end = top + 1;
    while top > 0 && marked(top - 1) {
        top -= 1;
    }
    while end < h && marked(end) {
        end += 1;
    }
    // Include a detached underline, but not a neighbouring row.
    let long = |j: i32| counts[j as usize] * 4 >= w * 3;
    if let Some(a) = (end..(end + h / 9 + 1).min(h)).find(|&j| marked(j)) {
        if long(a) {
            end = a;
            while end < h && marked(end) {
                end += 1;
            }
        }
    }
    if end - top < h / 3 || top == 0 || end == h {
        return None;
    }
    let rule = ((h / 2).max(top + 1)..end).find(|&j| long(j));
    let mut underline = None;
    if let Some(a) = rule {
        let b = (a..end).find(|&j| !long(j)).unwrap_or(end);
        if w < 3 * h || b - a > (h / 8).max(2) || end - b > h / 5 || a - top < h / 3 {
            return None;
        }
        underline = Some(Rect { x: r.x, y: (y + a) as f32, w: r.w, h: (b - a) as f32 });
    }
    let (top, end) = (top + y, end + y);
    let full = |a: i32| (top..end).any(|b| ink(at(a, b)));
    let mut left = x;
    let mut right = x + w;
    while left > 0 && full(left) && full(left - 1) && x - left < col {
        left -= 1;
    }
    while right < iw && full(right - 1) && full(right) && right - x - w < col {
        right += 1;
    }
    if x - left >= col || right - x - w >= col {
        return None;
    }
    // A border or a vertical rule belongs to the page, not to the text.
    // Reject photos, gradients, adjacent icons and multi-colour content
    // instead of painting over them with a solid rectangle.
    let axis = [0, 1, 2].map(|i| foreground[i] as i32 - background[i] as i32);
    let channel = (0..3).max_by_key(|&i| axis[i].abs())?;
    let scale = axis[channel];
    if scale.abs() < 60 {
        return None;
    }
    let mut n = 0;
    for j in top - 1..=end {
        let offset = (j * iw + left) as usize;
        for p in &pixels[offset..offset + (right - left) as usize] {
            if p[3] != 255 {
                return None;
            }
            let d = p[channel] as i32 - background[channel] as i32;
            if (0..3).any(|i| {
                let diff = p[i] as i32 - background[i] as i32;
                (diff * scale - d * axis[i]).abs() > 22 * scale.abs()
            }) {
                return None;
            }
            if d.abs() <= 3 {
                if (0..3).any(|i| p[i].abs_diff(background[i]) > 4) {
                    return None;
                }
            } else {
                if j == top - 1 || j == end || d * scale < 0 || d.abs() > scale.abs() + 32 {
                    return None;
                }
                n += 1;
            }
        }
    }
    if n * 3 > 2 * (end - top) * (right - left) || n < h {
        return None;
    }
    let area = Rect { x: left as f32, y: top as f32, w: (right - left) as f32, h: (end - top) as f32 };
    Some(PaperRow { area, underline })
}

/// How a paragraph of `rgba` (`width`×`height`) looked, and the picture there without it.
/// `lines`: its rows (or columns) of text; `bg`, `fg`: the colours around it and of its text.
#[allow(clippy::too_many_arguments)]
pub fn look(rgba: &[u8], width: u32, height: u32, para: &Rect, lines: &[Rect], row_h: f32, bg: [u8; 3], fg: [u8; 3]) -> Look {
    let (iw, ih) = (width as i32, height as i32);
    let px = |x: i32, y: i32| -> [f32; 3] {
        let i = ((y.clamp(0, ih - 1) * iw + x.clamp(0, iw - 1)) * 4) as usize;
        [rgba[i] as f32, rgba[i + 1] as f32, rgba[i + 2] as f32]
    };
    let rh = row_h.max(4.0);
    // The colours right at the text (a button, a bubble), not those further around it: the most
    // common colour in its rows is the background (text pixels are the fewer), the text is what
    // differs most from it.
    let (bgf, fgf) = local_colours(&px, lines, rh).unwrap_or(([bg[0] as f32, bg[1] as f32, bg[2] as f32], [fg[0] as f32, fg[1] as f32, fg[2] as f32]));
    let to_u8 = |c: [f32; 3]| [c[0].round().clamp(0.0, 255.0) as u8, c[1].round().clamp(0.0, 255.0) as u8, c[2].round().clamp(0.0, 255.0) as u8];
    // What is drawn over (the translation's card, a little larger than the text), and around it
    // the picture the fill is made from.
    let (pad_x, pad_y) = ((rh * 0.35).max(2.0), (rh * 0.2).max(1.0));
    let out = clamp_rect(para.x - pad_x, para.y - pad_y, para.w + 2.0 * pad_x, para.h + 2.0 * pad_y, iw, ih);
    let ctx = (rh * 0.6).ceil() as i32;
    let work = clamp_rect((out.0 - ctx) as f32, (out.1 - ctx) as f32, (out.2 + 2 * ctx) as f32, (out.3 + 2 * ctx) as f32, iw, ih);
    let (wx, wy, ww, wh) = work;
    if ww < 2 || wh < 2 || out.2 < 1 || out.3 < 1 {
        return Look { bg: to_u8(bgf), fg: to_u8(fgf), bold: false, align: Align::Left, patch: None, paper: vec![] };
    }

    if !lines.is_empty() && lines.len() <= 64 {
        let (bg, fg) = (to_u8(bgf), to_u8(fgf));
        if let Some(paper) = lines.iter().map(|r| paper_row(rgba, iw, ih, r, bg, fg)).collect::<Option<Vec<_>>>() {
            let align = alignment(&px, para, lines, rh, bgf, iw);
            // Sample stroke weight on the ink itself, away from the underline.
            let mut runs = Vec::new();
            for row in &paper {
                let r = row.area;
                let end = row.underline.map_or(r.y + r.h, |u| u.y);
                for step in 1..10 {
                    let y = (r.y + (end - r.y) * step as f32 / 10.) as i32;
                    let mut run = 0;
                    for x in r.x as i32..=(r.x + r.w) as i32 {
                        if x < (r.x + r.w) as i32 && dist(px(x, y), fgf) < dist(bgf, fgf) * 0.4 {
                            run += 1;
                        } else if run > 0 {
                            if (run as f32) < rh * 0.5 {
                                runs.push(run);
                            }
                            run = 0;
                        }
                    }
                }
            }
            let median = runs.len() / 2;
            let bold = runs.len() > 12 && *runs.select_nth_unstable(median).1 as f32 >= (lines[0].h * 0.1).max(2.5);
            return Look { bg, fg, bold, align, patch: None, paper };
        }
    }

    // 1. The text's pixels: inside its rows (a little grown), leaning toward the text colour.
    let contrast = dist(bgf, fgf);
    let axis = [fgf[0] - bgf[0], fgf[1] - bgf[1], fgf[2] - bgf[2]];
    let len2 = (axis[0] * axis[0] + axis[1] * axis[1] + axis[2] * axis[2]).max(1.0);
    let mut ink = vec![false; (ww * wh) as usize];
    // The strokes' solid middles only (not their anti-aliased edges), for telling bold.
    let mut core = vec![false; (ww * wh) as usize];
    for l in lines {
        // OCR boxes can stop short of the first and last strokes: look a little beyond them.
        let (gx, gy) = (rh * 0.35, rh * 0.1);
        let x0 = ((l.x - gx).floor() as i32).max(wx);
        let y0 = ((l.y - gy).floor() as i32).max(wy);
        let x1 = ((l.x + l.w + gx).ceil() as i32).min(wx + ww);
        let y1 = ((l.y + l.h + gy).ceil() as i32).min(wy + wh);
        for y in y0..y1 {
            for x in x0..x1 {
                let p = px(x, y);
                let i = ((y - wy) * ww + (x - wx)) as usize;
                if contrast < 24.0 {
                    ink[i] = true;
                } else {
                    let t = ((p[0] - bgf[0]) * axis[0] + (p[1] - bgf[1]) * axis[1] + (p[2] - bgf[2]) * axis[2]) / len2;
                    ink[i] |= t > 0.2 || (dist(p, bgf) > 0.5 * contrast && dist(p, fgf) < dist(p, bgf));
                    core[i] = t > 0.6;
                }
            }
        }
    }

    // 2. Bold or not: the usual stroke thickness (the median run of text pixels across a row)
    //    against the row's height. Horizontal strokes (一) make long runs; the median ignores them.
    let mut runs: Vec<i32> = Vec::new();
    for y in 0..wh {
        let mut run = 0;
        for x in 0..=ww {
            if x < ww && core[(y * ww + x) as usize] {
                run += 1;
            } else if run > 0 {
                if (run as f32) < rh * 0.5 {
                    runs.push(run);
                }
                run = 0;
            }
        }
    }
    runs.sort_unstable();
    let stroke = runs.get(runs.len() / 2).copied().unwrap_or(0) as f32;
    // Against the rows' own height (row_h counts a row without descenders taller).
    let mut heights: Vec<f32> = lines.iter().map(|l| l.h).collect();
    heights.sort_by(f32::total_cmp);
    let box_h = heights.get(heights.len() / 2).copied().unwrap_or(rh).max(4.0);
    let bold = runs.len() > 12 && stroke >= (box_h * 0.1).max(2.5);

    // 3. Left or centred.
    let align = alignment(&px, para, lines, rh, bgf, iw);

    // 4. Grow the text a little (its anti-aliased edge) and fill it in from around it.
    let grow = ((rh * 0.08).round() as i32).max(1);
    // Expand each contiguous run once. Reuse the boldness scratch buffer.
    let mut mask = core;
    mask.fill(false);
    for y in 0..wh {
        let mut x = 0;
        while x < ww {
            if !ink[(y * ww + x) as usize] {
                x += 1;
                continue;
            }
            let start = (x - grow).max(0);
            while x < ww && ink[(y * ww + x) as usize] {
                x += 1;
            }
            let end = (x + grow).min(ww);
            for ny in (y - grow).max(0)..(y + grow + 1).min(wh) {
                mask[(ny * ww + start) as usize..(ny * ww + end) as usize].fill(true);
            }
        }
    }
    let mut colour: Vec<[f32; 3]> = Vec::with_capacity(ink.len());
    for y in 0..wh {
        for x in 0..ww {
            colour.push(px(wx + x, wy + y));
        }
    }
    // Exclude rule pixels from the fill as well as preserving their exact colour.
    // Otherwise a blue separator can leak into the repaired white space.
    let mut rules = ink;
    rules.fill(false);
    for l in lines {
        let bounds = clamp_rect(l.x - wx as f32, l.y - wy as f32, l.w, l.h, ww, wh);
        preserve_rules(&mut rules, &colour, ww, bounds, rh, bgf);
    }
    let known = mask.into_iter().zip(&rules).map(|(m, &rule)| if m || rule { 0.0 } else { 1.0 }).collect();
    let filled = push_pull(colour, known, ww as usize, wh as usize);

    let (ox, oy, ow, oh) = out;
    let mut patch = Vec::with_capacity((ow * oh * 4) as usize);
    for y in oy..oy + oh {
        for x in ox..ox + ow {
            let i = ((y - wy) * ww + (x - wx)) as usize;
            let c = if rules[i] { px(x, y) } else { filled[i] };
            patch.extend_from_slice(&[c[0].round().clamp(0.0, 255.0) as u8, c[1].round().clamp(0.0, 255.0) as u8, c[2].round().clamp(0.0, 255.0) as u8, 255]);
        }
    }
    Look {
        bg: to_u8(bgf),
        fg: to_u8(fgf),
        bold,
        align,
        paper: vec![],
        patch: Some(Patch { x: ox, y: oy, w: ow, h: oh, rgba: patch }),
    }
}

/// OCR padding and dilation can reach into a separator. Only preserve a continuous
/// line near the edge that extends beyond the text, so characters like 一 still erase.
fn preserve_rules(rules: &mut [bool], pixels: &[[f32; 3]], width: i32, (x, y, w, h): (i32, i32, i32, i32), rh: f32, bg: [f32; 3]) {
    let height = pixels.len() as i32 / width;
    let reach = (rh * 0.22).ceil().max(3.0) as i32;
    let mut protect = |offset: i32, step: i32, start: i32, len: i32, limit: i32| {
        if len < 4 { return; }
        let index = |pos| (offset + pos * step) as usize;
        let mid = start + len / 2;
        let c = pixels[index(mid)];
        if dist(c, bg) < 20.0 { return; }
        let same = |pos| dist(pixels[index(pos)], c) < 16.0;
        let mut left = mid;
        let mut right = mid + 1;
        while left > 0 && same(left - 1) { left -= 1; }
        while right < limit && same(right) { right += 1; }
        if left <= start + len / 10 && right >= start + len - len / 10
            && (start - left >= reach || right - start - len >= reach)
        {
            for pos in left..right { rules[index(pos)] = true; }
        }
    };
    for edge in [y, y + h] {
        for row in (edge - reach).max(0)..(edge + reach).min(height) {
            protect(row * width, 1, x, w, width);
        }
    }
    // The horizontal OCR padding is wider, especially on short labels.
    for edge in [x, x + w] {
        for col in (edge - 2 * reach).max(0)..(edge + 2 * reach).min(width) {
            protect(col, width, y, h, height);
        }
    }
}

/// The background (the most common colour, in bins of 16 levels, on a thin ring just outside
/// each row, where there is hardly any text) and the text colour (the average of what inside the
/// rows differs most from it); None when there is too little to tell or no text stands out.
fn local_colours(px: &dyn Fn(i32, i32) -> [f32; 3], lines: &[Rect], rh: f32) -> Option<([f32; 3], [f32; 3])> {
    let mut ring: Vec<[f32; 3]> = Vec::new();
    let mut inside: Vec<[f32; 3]> = Vec::new();
    for l in lines {
        // Close above and below (a button's padding there is small), further to the sides.
        let (ex, ey) = (rh * 0.3, (rh * 0.08).max(1.0));
        let (x0, y0) = ((l.x - ex) as i32, (l.y - ey) as i32);
        let (x1, y1) = ((l.x + l.w + ex) as i32, (l.y + l.h + ey) as i32);
        for x in x0..=x1 {
            ring.push(px(x, y0));
            ring.push(px(x, y1));
        }
        for y in y0..=y1 {
            ring.push(px(x0, y));
            ring.push(px(x1, y));
        }
        for y in (l.y as i32..(l.y + l.h) as i32).step_by(2) {
            for x in (l.x as i32..(l.x + l.w) as i32).step_by(2) {
                inside.push(px(x, y));
            }
        }
    }
    if ring.len() < 20 || inside.len() < 10 {
        return None;
    }
    fn dominant(samples: &[[f32; 3]]) -> Option<[f32; 3]> {
        let mut bins: std::collections::HashMap<(u8, u8, u8), (u32, [f32; 3])> = std::collections::HashMap::new();
        for p in samples {
            let e = bins.entry(((p[0] as u8) >> 4, (p[1] as u8) >> 4, (p[2] as u8) >> 4)).or_insert((0, [0.0; 3]));
            e.0 += 1;
            for c in 0..3 {
                e.1[c] += p[c];
            }
        }
        let (n, sum) = bins.into_values().max_by_key(|(n, _)| *n)?;
        if (n as usize) * 5 < samples.len() {
            return None;
        }
        Some(sum.map(|v| v / n as f32))
    }
    let mut bg = dominant(&ring)?;
    // A tight table cell may put both sample rows on the borders. In that case
    // the sampled colour is absent from the cell, so use the paper inside it.
    let min_paper = inside.len() / 10;
    if inside.iter().filter(|p| dist(**p, bg) < 24.0).take(min_paper).count() < min_paper {
        bg = dominant(&inside)?;
    }
    let far = inside.iter().map(|p| dist(*p, bg)).fold(0.0, f32::max);
    if far < 40.0 {
        return None;
    }
    let (mut fg, mut k) = ([0f32; 3], 0f32);
    for p in inside.iter().filter(|p| dist(**p, bg) > 0.7 * far) {
        for c in 0..3 {
            fg[c] += p[c];
        }
        k += 1.0;
    }
    Some((bg, [fg[0] / k, fg[1] / k, fg[2] / k]))
}

/// (x, y, w, h) in whole pixels, inside the picture.
fn clamp_rect(x: f32, y: f32, w: f32, h: f32, iw: i32, ih: i32) -> (i32, i32, i32, i32) {
    let x0 = (x.floor() as i32).clamp(0, iw);
    let y0 = (y.floor() as i32).clamp(0, ih);
    let x1 = ((x + w).ceil() as i32).clamp(0, iw);
    let y1 = ((y + h).ceil() as i32).clamp(0, ih);
    (x0, y0, (x1 - x0).max(0), (y1 - y0).max(0))
}

/// Centred: rows of a paragraph whose middles line up while their left edges don't; or a single
/// row with about as much plain background on its left as on its right before an edge (a
/// button, a centred title). A list item has a short way to its left edge and a long one right.
fn alignment(px: &dyn Fn(i32, i32) -> [f32; 3], para: &Rect, lines: &[Rect], rh: f32, bg: [f32; 3], iw: i32) -> Align {
    if lines.len() >= 2 {
        let spread = |v: &mut Vec<f32>| {
            v.sort_by(f32::total_cmp);
            v[v.len() - 1] - v[0]
        };
        let mut lefts: Vec<f32> = lines.iter().map(|l| l.x).collect();
        let mut mids: Vec<f32> = lines.iter().map(|l| l.x + l.w / 2.0).collect();
        return if spread(&mut lefts) > 0.8 * rh && spread(&mut mids) < 0.35 * rh { Align::Center } else { Align::Left };
    }
    // How far plain background reaches beside the row, at a few heights through it.
    let reach = |dir: i32| -> Option<f32> {
        let limit = (rh * 5.0) as i32;
        let mut far: Vec<f32> = Vec::new();
        for f in [0.3f32, 0.5, 0.7] {
            let y = (para.y + para.h * f) as i32;
            // A little outside the text's box (OCR boxes can be tight on the last stroke).
            let off = (rh * 0.15).ceil() as i32 + 1;
            let start = if dir < 0 { para.x as i32 - off } else { (para.x + para.w) as i32 + off };
            let mut d = 0;
            loop {
                let x = start + dir * d;
                if x < 0 || x >= iw || d > limit {
                    return None;
                }
                if dist(px(x, y), bg) > 26.0 {
                    break;
                }
                d += 1;
            }
            far.push(d as f32);
        }
        far.sort_by(f32::total_cmp);
        Some(far[1])
    };
    match (reach(-1), reach(1)) {
        (Some(l), Some(r)) if l.min(r) > 0.25 * rh && (l - r).abs() < (0.22 * (l + r)).max(0.35 * rh) => Align::Center,
        _ => Align::Left,
    }
}

/// Fills the pixels with `known` 0 from the others: averaged down a pyramid (each level from the
/// known pixels below it), then back up, each unknown pixel taking the smooth value from the
/// level above.
fn push_pull(colour: Vec<[f32; 3]>, known: Vec<f32>, w: usize, h: usize) -> Vec<[f32; 3]> {
    struct Level {
        w: usize,
        h: usize,
        c: Vec<[f32; 3]>,
        a: Vec<f32>,
    }
    let mut levels = vec![Level { w, h, c: colour, a: known }];
    while {
        let l = levels.last().unwrap();
        (l.w > 1 || l.h > 1) && l.a.iter().any(|&a| a < 1.0)
    } {
        let l = levels.last().unwrap();
        let (nw, nh) = (l.w.div_ceil(2), l.h.div_ceil(2));
        let mut c = vec![[0f32; 3]; nw * nh];
        let mut a = vec![0f32; nw * nh];
        for y in 0..nh {
            for x in 0..nw {
                let (mut s, mut n) = ([0f32; 3], 0f32);
                for (dx, dy) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
                    let (sx, sy) = (2 * x + dx, 2 * y + dy);
                    if sx < l.w && sy < l.h {
                        let i = sy * l.w + sx;
                        let k = l.a[i];
                        for ch in 0..3 {
                            s[ch] += l.c[i][ch] * k;
                        }
                        n += k;
                    }
                }
                let i = y * nw + x;
                if n > 0.0 {
                    c[i] = [s[0] / n, s[1] / n, s[2] / n];
                }
                a[i] = n.min(1.0);
            }
        }
        levels.push(Level { w: nw, h: nh, c, a });
    }
    for k in (0..levels.len() - 1).rev() {
        let (upper, lower) = levels.split_at_mut(k + 1);
        let (l, u) = (&mut upper[k], &lower[0]);
        for y in 0..l.h {
            for x in 0..l.w {
                let i = y * l.w + x;
                let a = l.a[i];
                if a >= 1.0 {
                    continue;
                }
                // Bilinear from the coarser level.
                let fx = ((x as f32 + 0.5) / 2.0 - 0.5).clamp(0.0, (u.w - 1) as f32);
                let fy = ((y as f32 + 0.5) / 2.0 - 0.5).clamp(0.0, (u.h - 1) as f32);
                let (x0, y0) = (fx.floor() as usize, fy.floor() as usize);
                let (x1, y1) = ((x0 + 1).min(u.w - 1), (y0 + 1).min(u.h - 1));
                let (tx, ty) = (fx - x0 as f32, fy - y0 as f32);
                let at = |xx: usize, yy: usize| u.c[yy * u.w + xx];
                let mut up = [0f32; 3];
                for (ch, v) in up.iter_mut().enumerate() {
                    let top = at(x0, y0)[ch] * (1.0 - tx) + at(x1, y0)[ch] * tx;
                    let bottom = at(x0, y1)[ch] * (1.0 - tx) + at(x1, y1)[ch] * tx;
                    *v = top * (1.0 - ty) + bottom * ty;
                }
                for ch in 0..3 {
                    l.c[i][ch] = l.c[i][ch] * a + up[ch] * (1.0 - a);
                }
                l.a[i] = 1.0;
            }
        }
    }
    levels.swap_remove(0).c
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn broken_underlines_leave_room_for_adjacent_rows_on_light_and_dark_paper() {
        for (bg, ink) in [([255; 3], [18; 3]), ([20; 3], [240; 3])] {
            let r = Rect { x: 10., y: 10., w: 180., h: 40. };
            let pix = picture(210, 64, |x, y| {
                if texty(x, y, (12, 17, 176, 22), 3)
                    || ((41..44).contains(&y) && (8..192).contains(&x) && !(60..75).contains(&x))
                    || y == 48
                {
                    ink
                } else {
                    bg
                }
            });
            let paper = paper_row(&pix, 210, 64, &r, bg, ink).unwrap();
            let rule = paper.underline.unwrap();
            assert_eq!((rule.y, rule.h), (41., 3.));
            assert!(paper.area.x <= 8. && paper.area.x + paper.area.w >= 192.);
            assert!(paper.area.y + paper.area.h <= 48.);
        }
    }

    /// A picture `w`×`h` from a colour function (RGBA).
    fn picture(w: u32, h: u32, f: impl Fn(u32, u32) -> [u8; 3]) -> Vec<u8> {
        let mut v = Vec::with_capacity((w * h * 4) as usize);
        for y in 0..h {
            for x in 0..w {
                let c = f(x, y);
                v.extend_from_slice(&[c[0], c[1], c[2], 255]);
            }
        }
        v
    }

    /// Strokes of "text": vertical bars `stroke` wide every 7 px inside the row.
    fn texty(x: u32, y: u32, row: (u32, u32, u32, u32), stroke: u32) -> bool {
        x >= row.0 && x < row.0 + row.2 && y >= row.1 && y < row.1 + row.3 && (x - row.0) % 7 < stroke
    }

    #[test]
    fn erases_text_on_a_gradient() {
        let (w, h) = (200u32, 60u32);
        let row = (40, 20, 100, 20);
        let bgc = |x: u32| [(60 + x / 2) as u8, 120, (200 - x / 2) as u8];
        let img = picture(w, h, |x, y| if texty(x, y, row, 2) { [10, 10, 10] } else { bgc(x) });
        let r = Rect { x: 40.0, y: 20.0, w: 100.0, h: 20.0 };
        let got = look(&img, w, h, &r, &[r], 20.0, bgc(90), [10, 10, 10]);
        let p = got.patch.unwrap();
        // Every pixel of the patch is close to the gradient behind it.
        let mut worst = 0f32;
        for y in 0..p.h {
            for x in 0..p.w {
                let i = ((y * p.w + x) * 4) as usize;
                let want = bgc((p.x + x) as u32);
                let got = [p.rgba[i] as f32, p.rgba[i + 1] as f32, p.rgba[i + 2] as f32];
                worst = worst.max(dist(got, [want[0] as f32, want[1] as f32, want[2] as f32]));
            }
        }
        assert!(worst < 12.0, "worst difference {worst}");
        assert!(!got.bold);
    }

    #[test]
    fn keeps_table_rules_next_to_expanded_ocr_boxes() {
        let (w, h) = (180, 80);
        let row = (32, 22, 106, 32);
        let r = Rect { x: 32.0, y: 22.0, w: 106.0, h: 32.0 };
        for (paper, ink, rule) in [
            ([255; 3], [19, 35, 63], [14, 137, 220]),
            ([28; 3], [240; 3], [200; 3]),
        ] {
            let border = |x, y| (17..20).contains(&y) || (56..58).contains(&y)
                || (28..30).contains(&x) || (141..143).contains(&x);
            let img = picture(w, h, |x, y| {
                if border(x, y) { rule } else if texty(x, y, row, 2) { ink } else { paper }
            });
            let cell = look(&img, w, h, &r, &[r], 40.0, paper, ink);
            assert_eq!(cell.bg, paper);
            assert_eq!(cell.fg, ink);
            let p = cell.patch.unwrap();
            for (i, pix) in p.rgba.as_chunks::<4>().0.iter().enumerate() {
                let x = (p.x + i as i32 % p.w) as u32;
                let y = (p.y + i as i32 / p.w) as u32;
                if border(x, y) {
                    assert_eq!(pix[..3], rule, "rule damaged at {x},{y}");
                } else {
                    assert_eq!(pix[..3], paper, "ink or border colour left at {x},{y}");
                }
            }
        }
    }

    #[test]
    fn tells_bold_and_centred() {
        let (w, h) = (240u32, 60u32);
        let row = (80, 20, 80, 20);
        // A button: plain background 80 px each side of the text, then an edge.
        let img = picture(w, h, |x, y| if texty(x, y, row, 4) { [255, 255, 255] } else if !(4..236).contains(&x) { [0, 0, 0] } else { [40, 90, 200] });
        let r = Rect { x: 80.0, y: 20.0, w: 80.0, h: 20.0 };
        let button = look(&img, w, h, &r, &[r], 20.0, [40, 90, 200], [255, 255, 255]);
        assert!(button.bold);
        assert_eq!(button.align, Align::Center);
        // A list item: an edge just left of it, nothing to its right.
        let img = picture(w, h, |x, y| if texty(x, y, row, 2) { [30, 30, 30] } else if x < 70 { [200, 200, 200] } else { [250, 250, 250] });
        let item = look(&img, w, h, &r, &[r], 20.0, [250, 250, 250], [30, 30, 30]);
        assert!(!item.bold);
        assert_eq!(item.align, Align::Left);
    }
}
