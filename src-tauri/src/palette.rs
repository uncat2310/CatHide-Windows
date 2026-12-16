//! Local palette extraction. Only sampled RGBA pixels cross IPC. The native
//! overlay reads the same bounded grid in place from its frozen BGRA surface.
use serde::Serialize;
use tauri::ipc::{InvokeBody, Request};

const LIMIT: usize = 65_536;
const COLORS: usize = 6;
type Rgb = [u8; 3];
type Lab = [f32; 3];

#[derive(Debug, Serialize)]
pub struct Swatch {
    pub rgb: Rgb,
    pub percent: f32,
}

fn oklab([r, g, b]: Rgb) -> Lab {
    static LINEAR: std::sync::LazyLock<[f32; 256]> = std::sync::LazyLock::new(|| {
        std::array::from_fn(|i| {
            let x = i as f32 / 255.;
            if x <= 0.04045 {
                x / 12.92
            } else {
                ((x + 0.055) / 1.055).powf(2.4)
            }
        })
    });
    let [r, g, b] = [r, g, b].map(|c| LINEAR[c as usize]);
    let l = (0.41222146 * r + 0.53633255 * g + 0.051445995 * b).cbrt();
    let m = (0.2119035 * r + 0.6806995 * g + 0.10739696 * b).cbrt();
    let s = (0.08830246 * r + 0.28171885 * g + 0.6299787 * b).cbrt();
    [
        0.21045426 * l + 0.7936178 * m - 0.004072047 * s,
        1.9779985 * l - 2.4285922 * m + 0.4505937 * s,
        0.025904037 * l + 0.78277177 * m - 0.80867577 * s,
    ]
}

fn distance(a: Lab, b: Lab) -> f32 {
    let [l, x, y] = std::array::from_fn(|i| a[i] - b[i]);
    l * l + x * x + y * y
}

fn nearest(p: Lab, centers: &[Lab]) -> (usize, f32) {
    centers
        .iter()
        .enumerate()
        .map(|(i, c)| (i, distance(*c, p)))
        .min_by(|a, b| a.1.total_cmp(&b.1))
        .unwrap()
}

fn extract(samples: impl Iterator<Item = (Rgb, u8)>) -> Vec<Swatch> {
    // Keep an actual source pixel in each 5-bit bin. Weight by coverage for transparent PNGs.
    let mut bins = vec![(0u32, [0; 3]); 1 << 15];
    let mut total = 0u32;
    for (rgb, alpha) in samples.take(LIMIT) {
        if alpha == 0 {
            continue;
        }
        let index = rgb.iter().fold(0usize, |n, c| (n << 5) | (c >> 3) as usize);
        let bin = &mut bins[index];
        if bin.0 == 0 {
            bin.1 = rgb;
        }
        bin.0 += alpha as u32;
        total += alpha as u32;
    }
    let points: Vec<_> = bins
        .into_iter()
        .filter(|b| b.0 > 0)
        .map(|(w, rgb)| (w as f32, rgb, oklab(rgb)))
        .collect();
    let Some(first) = points.iter().max_by(|a, b| a.0.total_cmp(&b.0)) else {
        return vec![];
    };
    let mut centers = vec![first.2];
    // Farthest-first with a sublinear weight keeps accents on white or black backgrounds.
    let mut distances = vec![f32::INFINITY; points.len()];
    while centers.len() < COLORS {
        let mut best = 0.;
        let mut next = None;
        for (&(weight, _, p), d) in points.iter().zip(&mut distances) {
            *d = d.min(distance(p, *centers.last().unwrap()));
            let score = *d * weight.sqrt();
            if *d > 0.0625f32.powi(2) && score > best {
                best = score;
                next = Some(p);
            }
        }
        let Some(p) = next else { break };
        centers.push(p);
    }
    for _ in 0..4 {
        let mut sums = [([0.; 3], 0.); COLORS];
        for &(weight, _, p) in &points {
            let (sum, n) = &mut sums[nearest(p, &centers).0];
            *n += weight;
            for (v, c) in sum.iter_mut().zip(p) {
                *v += weight * c;
            }
        }
        let old = std::mem::take(&mut centers);
        for (sum, n) in sums.into_iter().take(old.len()) {
            if n == 0. {
                continue;
            }
            let c = sum.map(|v| v / n);
            if centers.iter().all(|p| distance(*p, c) > 0.045f32.powi(2)) {
                centers.push(c);
            }
        }
        if old == centers {
            break;
        }
    }
    let mut rows = vec![(0., f32::INFINITY, [0; 3]); centers.len()];
    for &(weight, rgb, p) in &points {
        let (i, d) = nearest(p, &centers);
        let row = &mut rows[i];
        row.0 += weight;
        if d < row.1 {
            row.1 = d;
            row.2 = rgb;
        }
    }
    rows.sort_by(|a, b| b.0.total_cmp(&a.0));
    rows.into_iter()
        .filter(|r| r.0 > 0.)
        .map(|(weight, _, rgb)| Swatch {
            rgb,
            percent: (weight / total as f32) * 100.,
        })
        .collect()
}

// Keep in sync with sampleGrid in src/lib/palette.ts. A 256-wide grid on a
// 1024-wide image would otherwise see only one phase of a 4-pixel stripe.
#[cfg(windows)]
fn sample_axis(size: usize, budget: usize) -> usize {
    if size <= budget {
        return size;
    }
    for count in (1..=budget).rev() {
        let (mut a, mut b) = (size, count);
        while b != 0 {
            (a, b) = (b, a % b);
        }
        if a == 1 {
            return count;
        }
    }
    1
}

#[cfg(windows)]
pub fn region(w: usize, h: usize, pixel: impl Fn(usize, usize) -> Rgb) -> Vec<Swatch> {
    if w == 0 || h == 0 {
        return vec![];
    }
    let nx = sample_axis(
        w,
        ((LIMIT as f64 * w as f64 / h as f64).sqrt() as usize).clamp(1, LIMIT),
    );
    let ny = sample_axis(h, LIMIT / nx);
    extract((0..nx * ny).map(|i| {
        (
            pixel(
                (2 * (i % nx) + 1) * w / (2 * nx),
                (2 * (i / nx) + 1) * h / (2 * ny),
            ),
            255,
        )
    }))
}

#[tauri::command]
pub fn extract_colors(request: Request<'_>) -> Result<Vec<Swatch>, &'static str> {
    let InvokeBody::Raw(bytes) = request.body() else {
        return Err("需要像素数据");
    };
    if bytes.len() > 4 * LIMIT || bytes.len() % 4 != 0 {
        return Err("取色区域无效");
    }
    Ok(extract(
        bytes
            .as_chunks::<4>()
            .0
            .iter()
            .map(|c| ([c[0], c[1], c[2]], c[3])),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn flat_transparent_and_alpha() {
        assert!(extract([([10; 3], 0)].into_iter()).is_empty());
        let colors = extract([([92, 120, 178], 255), ([0; 3], 85), ([255; 3], 0)].into_iter());
        assert_eq!(colors.len(), 2);
        assert_eq!(colors[0].rgb, [92, 120, 178]);
        assert_eq!(colors[0].percent, 75.);
    }
    #[test]
    fn similar_grays_merge_and_small_accent_survives() {
        let colors = extract((0..1000).map(|i| {
            (
                if i < 10 {
                    [220, 23, 52]
                } else {
                    [240 + (i % 8) as u8; 3]
                },
                255,
            )
        }));
        assert_eq!(colors.len(), 2);
        assert_eq!(colors[1].rgb, [220, 23, 52]);
        assert_eq!(colors[1].percent, 1.);
    }
    #[test]
    #[cfg(windows)]
    fn repeating_patterns_do_not_collapse_to_one_color() {
        for size in [512, 768, 1024, 2048, 4096] {
            for stripe in [1, 2, 4, 8] {
                for axis in 0..3 {
                    let result = region(size, size, |x, y| {
                        let band = match axis {
                            0 => x / stripe,
                            1 => y / stripe,
                            _ => (x / stripe) ^ (y / stripe),
                        };
                        if band % 2 == 0 {
                            [255, 0, 0]
                        } else {
                            [0, 0, 255]
                        }
                    });
                    assert_eq!(result.len(), 2);
                    assert!(
                        (result[0].percent - 50.).abs() < 1.,
                        "{size} {stripe} {axis} {result:?}"
                    );
                }
            }
        }
    }
    #[test]
    #[cfg(windows)]
    fn bounds_and_tall_images() {
        for (w, h) in [(1, 1), (1, 128000), (128000, 1), (3840, 2160), (321, 60000)] {
            let count = std::cell::Cell::new(0);
            let colors = region(w, h, |x, y| {
                assert!(x < w && y < h);
                count.set(count.get() + 1);
                [10, 20, 30]
            });
            assert!(count.get() <= LIMIT);
            assert_eq!(colors.len(), 1);
            assert_eq!(colors[0].percent, 100.);
        }
    }
}
