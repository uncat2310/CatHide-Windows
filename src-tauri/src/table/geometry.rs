//! Estimate both families of ruling lines independently. Opposite edges in a photo
//! need not be parallel. Resample each quadrilateral once, into a common flat grid.
use super::{Picture, MAX_CELLS, MAX_COLS};

#[derive(Clone, Copy, Debug)]
struct Rule {
    slope: f32,
    offset: f32,
}
impl Rule {
    fn at(self, t: f32) -> f32 {
        self.slope * t + self.offset
    }
}

fn family(n: usize, across: usize, tone: impl Fn(usize, usize) -> i32) -> Vec<Rule> {
    let step = across.div_ceil(100);
    let count = across.div_ceil(step);
    let mut samples = Vec::new();
    for j in (0..across).step_by(step) {
        let mut i = 1;
        while i + 1 < n {
            let bg = tone(i - 1, j);
            let col = tone(i, j);
            if (bg - col).abs() < 26 {
                i += 1;
                continue;
            }
            let mut k = i + 1;
            while k < n && k - i <= 7 && (tone(k, j) - col).abs() < 22 {
                k += 1;
            }
            if k < n && k - i <= 7 && (bg - col) * (tone(k, j) - col) > 600 {
                samples.push((j as i32, (i + k - 1) as i32 / 2));
                i = k;
            } else {
                i += 1;
            }
        }
    }
    // Textured photographs are not grids. Bound work before voting.
    if samples.len() < count || samples.len() > count * 120 {
        return vec![];
    }
    let half = across as i32 / 2;
    let pad = across / 2 + 4;
    let mut votes = vec![0u16; n + 2 * pad];
    let mut candidates = Vec::new();
    let levels = (across as i32 / 4).clamp(18, 480);
    for k in -levels..=levels {
        let slope = k as f32 * 0.72 / levels as f32;
        votes.fill(0);
        for &(y, x) in &samples {
            let bin = (x + pad as i32 - ((y - half) as f32 * slope).round() as i32) as usize;
            votes[bin] += 1;
        }
        for (i, b) in votes.windows(3).enumerate() {
            let weight = (b[0] + b[1] + b[2]) as usize;
            if weight * 100 >= count * 38 && b[1] >= b[0] && b[1] >= b[2] {
                candidates.push((
                    weight,
                    Rule {
                        slope,
                        offset: (i + 1) as f32 - pad as f32 - slope * half as f32,
                    },
                ));
            }
        }
    }
    candidates.sort_unstable_by_key(|p| std::cmp::Reverse(p.0));
    let mut found: Vec<Rule> = vec![];
    for (_, mut line) in candidates.into_iter().take(1800) {
        if found
            .iter()
            .any(|l| (l.at(half as f32) - line.at(half as f32)).abs() < 9.)
        {
            continue;
        }
        let (mut st, mut sx, mut stt, mut stx, mut total) = (0., 0., 0., 0., 0.);
        let mut last = -1;
        for &(t, x) in &samples {
            if t == last || (line.at(t as f32) - x as f32).abs() > 2.4 {
                continue;
            }
            last = t;
            let (t, x) = (t as f64, x as f64);
            st += t;
            sx += x;
            stt += t * t;
            stx += t * x;
            total += 1.;
        }
        if total < count as f64 * 0.38 {
            continue;
        }
        let slope = (total * stx - st * sx) / (total * stt - st * st);
        line = Rule {
            slope: slope as f32,
            offset: ((sx - slope * st) / total) as f32,
        };
        found.push(line);
        if found.len() > 300 {
            return vec![];
        }
    }
    found.sort_by(|a, b| a.at(half as f32).total_cmp(&b.at(half as f32)));
    found
}

fn cross(x: Rule, y: Rule) -> (f32, f32) {
    let u = (x.offset + x.slope * y.offset) / (1. - x.slope * y.slope);
    (u, y.at(u))
}

pub(super) struct Flat {
    pub pixels: Vec<u8>,
    pub xs: Vec<usize>,
    pub ys: Vec<usize>,
    pub width: usize,
    pub height: usize,
}

pub(super) fn flatten(p: &Picture) -> Option<Flat> {
    if p.w.max(p.h) > 4200 || p.w * p.h > 8_000_000 || p.w.min(p.h) < 70 {
        return None;
    }
    let xs = family(p.w, p.h, |x, y| p.tone(x, y));
    if !(3..=MAX_COLS + 1).contains(&xs.len()) {
        return None;
    }
    let ys = family(p.h, p.w, |y, x| p.tone(x, y));
    if ys.len() < 3 || (xs.len() - 1) * (ys.len() - 1) > MAX_CELLS {
        return None;
    }
    let coords: Vec<Vec<_>> = ys
        .iter()
        .map(|&y| xs.iter().map(|&x| cross(x, y)).collect())
        .collect();
    if coords.iter().flatten().any(|&(x, y)| {
        !x.is_finite()
            || !y.is_finite()
            || x < -4.
            || y < -4.
            || x > p.w as f32 + 4.
            || y > p.h as f32 + 4.
    }) {
        return None;
    }
    let axis = |rules: &[Rule], mid: f32| -> Option<Vec<usize>> {
        let mut v = vec![0];
        for pair in rules.windows(2) {
            let d = pair[1].at(mid) - pair[0].at(mid);
            if d < 12. {
                return None;
            }
            v.push(v.last()? + d.round() as usize);
        }
        Some(v)
    };
    let xs = axis(&xs, p.h as f32 / 2.)?;
    let ys = axis(&ys, p.w as f32 / 2.)?;
    let width = xs.last()? + 1;
    let height = ys.last()? + 1;
    if width * height > 10_000_000 {
        return None;
    }
    let mut pixels = vec![255u8; width * height * 4];
    for (j, yr) in ys.windows(2).enumerate() {
        for (i, xr) in xs.windows(2).enumerate() {
            let [a, b, c, d] = [
                coords[j][i],
                coords[j][i + 1],
                coords[j + 1][i],
                coords[j + 1][i + 1],
            ];
            if b.0 - a.0 < 8. || d.0 - c.0 < 8. || c.1 - a.1 < 8. || d.1 - b.1 < 8. {
                return None;
            }
            for y in yr[0]..=yr[1] {
                let v = (y - yr[0]) as f32 / (yr[1] - yr[0]) as f32;
                let lx = a.0 + (c.0 - a.0) * v;
                let ly = a.1 + (c.1 - a.1) * v;
                let dx = (b.0 + (d.0 - b.0) * v - lx) / (xr[1] - xr[0]) as f32;
                let dy = (b.1 + (d.1 - b.1) * v - ly) / (xr[1] - xr[0]) as f32;
                for x in xr[0]..=xr[1] {
                    let u = (x - xr[0]) as f32;
                    let xx = (lx + u * dx).clamp(0., (p.w - 2) as f32);
                    let yy = (ly + u * dy).clamp(0., (p.h - 2) as f32);
                    let (fx, fy) = (xx.fract(), yy.fract());
                    let k = (yy as usize * p.w + xx as usize) * 4;
                    let dst = (y * width + x) * 4;
                    for q in 0..3 {
                        let mix = |start: usize| {
                            p.pixels[start + q] as f32 * (1. - fx)
                                + p.pixels[start + 4 + q] as f32 * fx
                        };
                        pixels[dst + q] = (mix(k) * (1. - fy) + mix(k + 4 * p.w) * fy + 0.5) as u8;
                    }
                }
            }
        }
    }
    Some(Flat {
        pixels,
        xs,
        ys,
        width,
        height,
    })
}

// For pages bowed across the width, follow the upper rule and shift each
// column by the same displacement. Accept only a continuous, smooth baseline.
pub(super) fn straighten(p: &Picture, xs: &[usize]) -> Option<Flat> {
    if p.w * p.h > 8_000_000 || p.h < 60 || xs.len() < 3 {
        return None;
    }
    let a = xs[0];
    let b = *xs.last()?;
    let mut top: Vec<_> = (a..=b)
        .map(|x| {
            (3..p.h / 4)
                .find(|&y| {
                    let v = p.tone(x, y);
                    let r = p.tone(x, y - 3) - v;
                    let s = p.tone(x, y + 3) - v;
                    r * s > 1400 && r.abs().min(s.abs()) > 24
                })
                .unwrap_or(p.h)
        })
        .collect();
    let mut med = top.clone();
    med.sort_unstable();
    let mid = med[med.len() / 2];
    if mid >= p.h / 4 || med[med.len() * 9 / 10] - med[med.len() / 10] > p.h / 6 {
        return None;
    }
    let raw = top.clone();
    for (i, t) in top.iter_mut().enumerate() {
        let mut slice = raw[i.saturating_sub(6)..(i + 7).min(raw.len())].to_vec();
        slice.sort_unstable();
        *t = slice[slice.len() / 2];
        if t.abs_diff(mid) > p.h / 6 {
            return None;
        }
    }
    let mut pixels = p.pixels.to_vec();
    for (i, t) in top.into_iter().enumerate() {
        for y in 0..p.h {
            let v = (y + t).saturating_sub(mid).min(p.h - 1);
            let k = 4 * (v * p.w + a + i);
            let o = 4 * (y * p.w + a + i);
            pixels[o..o + 4].copy_from_slice(&p.pixels[k..k + 4]);
        }
    }
    let flat = Picture {
        pixels: &pixels,
        w: p.w,
        h: p.h,
    };
    let ys = super::rules(p.h, p.w, |y, x| flat.tone(x, y));
    if ys.len() < 3 {
        return None;
    }
    Some(Flat {
        pixels,
        xs: xs.to_vec(),
        ys,
        width: p.w,
        height: p.h,
    })
}
