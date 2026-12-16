//! Check mixed identifiers against the actual ink in their own column.
//! Never infer an identifier from its neighbours' values or a fixed code format.
use super::{Cells, Picture};
use std::collections::HashMap;

#[derive(serde::Serialize, Clone, Debug)]
pub struct Review {
    row: usize,
    pub(super) col: usize,
    original: String,
    uncertain: bool,
}

#[derive(Clone, Copy)]
struct Glyph {
    height: usize,
    width: usize,
    mask: [u16; 12],
    stem: bool,
}

impl Glyph {
    // The mask captures stroke layout. Retain the aspect ratio separately so
    // stretching narrow marks to the same size doesn't erase width evidence.
    fn distance(self, other: Self) -> usize {
        let pixels: u32 = self
            .mask
            .iter()
            .zip(other.mask)
            .map(|(a, b)| (a ^ b).count_ones())
            .sum();
        pixels as usize + self.width.abs_diff(other.width) * 4
    }
}

fn pair(c: u8) -> Option<u8> {
    Some(match c {
        b'I' => b'1',
        b'1' => b'I',
        b'O' => b'0',
        b'0' => b'O',
        b'S' => b'5',
        b'5' => b'S',
        b'B' => b'8',
        b'8' => b'B',
        b'Z' => b'2',
        b'2' => b'Z',
        _ => return None,
    })
}

pub(super) fn code(s: &str) -> bool {
    (3..=48).contains(&s.len())
        && s.bytes().any(|b| b.is_ascii_digit())
        && s.bytes().any(|b| b.is_ascii_uppercase())
        && s.bytes()
            .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || matches!(b, b'-' | b'_'))
        && s.bytes().any(|b| pair(b).is_some())
}

// Only use isolated, single-line glyphs. No guessing where touching letters split.
fn segment(p: &Picture, x: &[usize], y: &[usize], count: usize) -> Option<Vec<Glyph>> {
    let (x0, x1, y0, y1) = (
        x[0] + 3,
        x[1].saturating_sub(2),
        y[0] + 3,
        y[1].saturating_sub(2),
    );
    if x1 <= x0 + count || y1 <= y0 + 7 || (x1 - x0) * (y1 - y0) > 150_000 {
        return None;
    }
    let mut corners = [
        p.tone(x0, y0),
        p.tone(x1 - 1, y0),
        p.tone(x1 - 1, y1 - 1),
        p.tone(x0, y1 - 1),
    ];
    corners.sort_unstable();
    let bg = corners[1];
    let ink = |x, y| (p.tone(x, y) - bg).abs() >= 78;
    let mut out = Vec::with_capacity(count);
    let mut left = x0;
    while left < x1 {
        let occupied = |x| (y0..y1).any(|y| ink(x, y));
        if !occupied(left) {
            left += 1;
            continue;
        }
        if out.len() >= count {
            return None;
        }
        let mut right = left + 1;
        while right < x1 && occupied(right) {
            right += 1;
        }
        let row = |y: &usize| (left..right).any(|x| ink(x, *y));
        let top = (y0..y1).find(row)?;
        let bottom = (top..y1).rfind(row)? + 1;
        let (width, height) = (right - left, bottom - top);
        let mut mask = [0u16; 12];
        for (j, bits) in mask.iter_mut().enumerate() {
            for i in 0..12 {
                if ink(
                    left + (2 * i + 1) * width / 24,
                    top + (2 * j + 1) * height / 24,
                ) {
                    *bits |= 1 << i;
                }
            }
        }
        let stem = width * 4 <= height && (left..right).all(|u| (top..bottom).all(|v| ink(u, v)));
        out.push(Glyph {
            width,
            height,
            mask,
            stem,
        });
        left = right + 1;
    }
    (out.len() == count).then_some(out)
}

type Samples = HashMap<(u8, usize), Vec<(usize, Glyph)>>;

fn nearest(samples: &Samples, c: u8, row: usize, g: Glyph) -> Option<(usize, usize)> {
    let refs = samples.get(&(c, g.height))?;
    let mut best = usize::MAX;
    let mut close = 0;
    for &(r, s) in refs {
        if r == row {
            continue;
        }
        let d = g.distance(s);
        best = best.min(d);
        if d <= 8 {
            close += 1;
        }
    }
    (best < usize::MAX).then_some((best, close))
}

pub(super) fn review(
    p: &Picture,
    xs: &[usize],
    ys: &[usize],
    cells: &mut Cells,
    scores: Option<&[Vec<u8>]>,
) -> Vec<Review> {
    let mut review = Vec::new();
    if cells.len() + 1 != ys.len() || cells[0].len() + 1 != xs.len() {
        return review;
    }
    for (col, x) in xs.windows(2).enumerate() {
        let mut samples = Samples::new();
        let mut words = Vec::new();
        // An apparent capital I may instead be a lower-case L. In a column
        // containing lower-case identifiers keep ambiguous stems for review.
        let mixed_case = cells.iter().any(|r| {
            r[col].bytes().any(|b| b.is_ascii_lowercase())
                && r[col].bytes().any(|b| b.is_ascii_digit())
        });
        for (row, y) in ys.windows(2).enumerate() {
            let s = &cells[row][col];
            if !code(s) {
                continue;
            }
            let conf = scores.map(|all| all[row * (xs.len() - 1) + col].as_slice());
            if conf.is_some_and(|c| c.len() != s.len()) {
                continue;
            }
            let Some(shapes) = segment(p, x, y, s.len()) else {
                continue;
            };
            for (i, (c, &g)) in s.bytes().zip(&shapes).enumerate() {
                if pair(c).is_none() || g.height < 9 || conf.is_some_and(|v| v[i] < 85) {
                    continue;
                }
                if c == b'1' && g.stem {
                    continue;
                }
                let refs = samples.entry((c, g.height)).or_default();
                if refs.len() < 24 {
                    refs.push((row, g));
                }
            }
            words.push((row, shapes, conf));
        }
        for (row, shapes, conf) in words {
            let s = &cells[row][col];
            let mut corrected = s.as_bytes().to_vec();
            let mut uncertain = false;
            for (i, (c, g)) in s.bytes().zip(shapes).enumerate() {
                let Some(alt) = pair(c) else { continue };
                let weak = conf.is_some_and(|v| v[i] < 80);
                if g.height < 9 {
                    uncertain |= weak;
                    continue;
                }
                let own = nearest(&samples, c, row, g);
                let other = nearest(&samples, alt, row, g);
                // A plain vertical stroke can only replace a 1 when this column
                // supplies both an I and a visibly distinct reference digit 1.
                let stem = c == b'1'
                    && g.stem
                    && !mixed_case
                    && samples
                        .get(&(b'I', g.height))
                        .is_some_and(|v| v.iter().any(|(r, k)| *r != row && k.stem));
                if let (Some((same, _)), Some((diff, hits))) = (own, other) {
                    let clear = diff <= 8 && same >= diff + 17;
                    // A high-scoring prediction still needs review if several
                    // other rows have digit 1 with a different outline.
                    let digits = samples
                        .get(&(b'1', g.height))
                        .is_some_and(|v| v.iter().filter(|(r, _)| *r != row).take(2).count() == 2);
                    let round = matches!(c, b'0' | b'O')
                        && g.height >= 11
                        && samples.get(&(alt, g.height)).is_some_and(|v| {
                            v.iter().any(|(r, k)| {
                                *r != row && k.width.abs_diff(g.width) <= 1 && g.distance(*k) <= 9
                            })
                        })
                        && samples.get(&(c, g.height)).is_some_and(|v| {
                            v.iter().filter(|(r, _)| *r != row).count() >= 2
                                && v.iter().filter(|(r, _)| *r != row).all(|(_, k)| {
                                    if c == b'0' {
                                        g.width >= k.width + 2
                                    } else {
                                        k.width >= g.width + 2
                                    }
                                })
                        });
                    let supported = stem && (weak || conf.is_none() || digits)
                        || weak && hits >= 2 && !matches!(c, b'1' | b'I') && diff <= 4
                        || round && (weak || hits >= 2);
                    if clear && supported {
                        corrected[i] = alt;
                        continue;
                    }
                    uncertain |= clear;
                }
                uncertain |= weak && own.is_none_or(|(d, _)| d > 6);
            }
            if uncertain || corrected != s.as_bytes() {
                review.push(Review {
                    row,
                    col,
                    original: s.clone(),
                    uncertain,
                });
                cells[row][col] = String::from_utf8(corrected).expect("ASCII identifier");
            }
        }
    }
    review
}
