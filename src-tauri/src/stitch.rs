//! Find scrolling content separately from the stationary toolbar and footer.
//! Inputs are top-down BI_RGB. Only the overlap search samples pixels, never the output.

const MIN_OVERLAP: usize = 12;
const MAX_ROWS: usize = 100_000;
const MAX_PIXELS: usize = 128 * 1024 * 1024;

pub fn limit(w: usize) -> usize {
    MAX_ROWS.min(MAX_PIXELS / w)
}

fn interior(w: usize) -> std::ops::Range<usize> {
    w * 2 / 100..w - (w * 6 / 100).max(14).min(w / 3)
}

// Sample up to 24 evenly spaced pixels. Ignore the reserved DIB byte.
fn keys(px: &[u32], w: usize) -> Vec<u64> {
    let range = interior(w);
    let step = range.len().div_ceil(24);
    px.chunks_exact(w)
        .map(|row| {
            row[range.clone()]
                .iter()
                .step_by(step)
                .fold(0u64, |key, p| key.rotate_left(7).wrapping_add(u64::from(p & 0xffffff)).wrapping_mul(0x9e3779b1))
        })
        .collect()
}

#[derive(Debug, PartialEq, Eq)]
pub enum Motion {
    Still,
    Moved(usize),
    Uncertain,
}

// Vote with rows distributed over the viewport. Featureless runs cannot vote.
// Do not guess a displacement when several periods give the same picture.
fn exact(prev: &[u64], next: &[u64], expected: Option<usize>) -> Motion {
    if prev == next {
        return Motion::Still;
    }
    let h = prev.len();
    let mut votes = vec![0u16; h];
    let overlap = MIN_OVERLAP.max(h / 8);
    for start in (0..h).step_by(h.div_ceil(32)) {
        let end = (start + h.div_ceil(32)).min(h);
        let Some(y) = (start..end).find(|&y| prev[y] != next[y] && y > 0 && next[y] != next[y - 1]) else { continue };
        for (d, v) in votes.iter_mut().enumerate().take((h - y).min(h - overlap + 1)).skip(1) {
            *v += u16::from(prev[y + d] == next[y]);
        }
    }
    let best = *votes.iter().max().unwrap_or(&0);
    if best < 2 {
        return Motion::Uncertain;
    }
    let mut winner = None;
    let mut ambiguous = false;
    for (d, &v) in votes.iter().enumerate().skip(1) {
        if v < 2 || v * 3 < best {
            continue;
        }
        let (mut hits, mut seen) = (0, 0);
        for y in 1..h - d {
            // Fixed headers and footers don't participate in the shifted overlap.
            if next[y] == prev[y] || next[y + d] == prev[y + d] {
                continue;
            }
            if next[y] == next[y - 1] && prev[y + d] == prev[y + d - 1] {
                continue;
            }
            seen += 1;
            hits += usize::from(next[y] == prev[y + d]);
        }
        if hits < 3 || hits * 100 < seen * 55 {
            continue;
        }
        if Some(d) == expected {
            return Motion::Moved(d);
        }
        ambiguous |= winner.is_some();
        winner = Some(d);
    }
    if ambiguous {
        Motion::Uncertain
    } else {
        winner.map_or(Motion::Uncertain, Motion::Moved)
    }
}

const BINS: usize = 24;
struct Row {
    bins: [u32; BINS],
    busy: bool,
}

fn rows_of(px: &[u32], w: usize) -> Vec<Row> {
    let range = interior(w);
    let span = range.len().max(BINS);
    px.chunks_exact(w)
        .map(|row| {
            let mut bins = [0u32; BINS];
            let (mut lo, mut hi) = (255u32, 0u32);
            for (i, &p) in row[range.clone()].iter().enumerate() {
                let l = ((p >> 16 & 255) * 77 + (p >> 8 & 255) * 150 + (p & 255) * 29) >> 8;
                bins[i * BINS / span] += l;
                lo = lo.min(l);
                hi = hi.max(l);
            }
            Row { bins, busy: hi - lo > 24 }
        })
        .collect()
}

// Fallback for subpixel text, animation and small rendering changes. Rank candidates
// by support as well as ratio so a few repeated rows do not beat a full overlap.
fn tolerant(a: &[u32], b: &[u32], w: usize, expected: Option<usize>) -> Motion {
    let (prev, next) = (rows_of(a, w), rows_of(b, w));
    let h = prev.len();
    let threshold = (interior(w).len() * 3) as u32;
    let close = |a: &Row, b: &Row| a.bins.iter().zip(&b.bins).map(|(x, y)| x.abs_diff(*y)).sum::<u32>() < threshold;
    let mut best = 0;
    let mut found = Motion::Uncertain;
    for d in 0..=h - MIN_OVERLAP.max(h / 8) {
        let (mut hits, mut seen) = (0, 0);
        for (x, y) in prev[d..].iter().zip(&next) {
            if !x.busy && !y.busy {
                continue;
            }
            seen += 1;
            hits += usize::from(close(x, y));
        }
        if d == 0 {
            if seen == 0 || hits * 100 >= seen * 97 {
                return Motion::Still;
            }
            continue;
        }
        if hits < 8 || hits * 100 < seen * 55 {
            continue;
        }
        let score = hits * 100 / seen;
        if score > best + 3 {
            best = score;
            found = Motion::Moved(d);
        } else if score.abs_diff(best) <= 3 {
            if Some(d) == expected {
                found = Motion::Moved(d);
            } else if !matches!(found, Motion::Moved(x) if Some(x) == expected) {
                found = Motion::Uncertain;
            }
        }
    }
    found
}

pub struct Stitch {
    width: usize,
    height: usize,
    last: Vec<u32>,
    hashes: Vec<u64>,
    pixels: Vec<u8>,
    step: Option<usize>,
}

impl Stitch {
    pub fn new(first: Vec<u32>, w: usize) -> Result<Self, &'static str> {
        if w < 32 || !first.len().is_multiple_of(w) {
            return Err("截图尺寸无效");
        }
        let h = first.len() / w;
        if h < 48 || h > limit(w) {
            return Err("选区高度超出范围");
        }
        let mut result = Self { width: w, height: h, hashes: keys(&first, w), last: Vec::new(), pixels: Vec::new(), step: None };
        result.replace_tail(0, &first)?;
        result.last = first;
        Ok(result)
    }

    fn replace_tail(&mut self, cut: usize, src: &[u32]) -> Result<(), &'static str> {
        let bytes = cut + src.len() * 4 - self.pixels.len();
        if self.pixels.capacity() - self.pixels.len() < bytes {
            let remaining = limit(self.width) * self.width * 4 - self.pixels.len();
            self.pixels.try_reserve_exact(bytes.max(16 << 20).min(remaining)).map_err(|_| "可用内存不足")?;
        }
        self.pixels.truncate(cut);
        for &p in src {
            self.pixels.extend_from_slice(&[(p >> 16) as u8, (p >> 8) as u8, p as u8, 255]);
        }
        Ok(())
    }

    pub fn rows(&self) -> usize {
        self.pixels.len() / (self.width * 4)
    }

    pub fn push(&mut self, next: Vec<u32>) -> Result<Motion, &'static str> {
        let (w, h) = (self.width, self.height);
        if next.len() != w * h {
            return Err("屏幕捕获中断");
        }
        let hashes = keys(&next, w);
        let motion = match exact(&self.hashes, &hashes, self.step) {
            Motion::Still if self.last != next => tolerant(&self.last, &next, w, self.step),
            Motion::Uncertain => tolerant(&self.last, &next, w, self.step),
            other => other,
        };
        let Motion::Moved(d) = motion else { return Ok(motion) };
        let take = d.min(limit(w) - self.rows());
        // Splice inside the overlap. Replacing the old tail also replaces any sticky footer.
        let mid = (h - d) / 2;
        let seam = (0..h - d).filter(|&i| hashes[i] == self.hashes[i + d]).min_by_key(|i| i.abs_diff(mid)).unwrap_or(mid);
        let cut = (self.rows() - h + seam + d) * w * 4;
        let end = h - (d - take);
        self.replace_tail(cut, &next[seam * w..end * w])?;
        self.step = Some(d);
        self.last = next;
        self.hashes = hashes;
        Ok(motion)
    }

    pub fn finish(mut self) -> (Vec<u8>, u32, u32) {
        let (w, h, rows) = (self.width, self.height, self.rows());
        let keep = if self.step.is_some() { scrollbar_edge(&self.pixels[..w * h * 4], &self.last, w, h) } else { w };
        if keep < w {
            for y in 0..rows {
                self.pixels.copy_within(y * w * 4..(y * w + keep) * 4, y * keep * 4);
            }
            self.pixels.truncate(rows * keep * 4);
        }
        (self.pixels, keep as u32, rows as u32)
    }
}

// Require an actual moving thumb with a common track colour. A white margin or
// a changing piece of text in the last column is not enough reason to crop it.
fn scrollbar_edge(first: &[u8], last: &[u32], w: usize, h: usize) -> usize {
    let mut cut = w;
    let mut count = 0;
    for x in (w - (w * 4 / 100).clamp(8, 48)..w).rev() {
        let pair = |y: usize| {
            let i = (y * w + x) * 4;
            let a = u32::from_le_bytes([first[i + 2], first[i + 1], first[i], 0]);
            (a, last[y * w + x] & 0xffffff)
        };
        let mut colors = std::collections::HashMap::new();
        for y in 0..h {
            let (a, b) = pair(y);
            *colors.entry(a).or_insert(0usize) += 1;
            *colors.entry(b).or_insert(0usize) += 1;
        }
        let (&track, &n) = colors.iter().max_by_key(|(_, n)| **n).unwrap();
        if n * 100 < h * 110 {
            break;
        }
        let (mut up, mut down, mut other) = (0usize, 0usize, 0usize);
        for y in 0..h {
            let (a, b) = pair(y);
            if a == b {
                continue;
            }
            if b == track {
                up += 1;
            } else if a == track {
                down += 1;
            } else {
                other += 1;
            }
        }
        if up >= 3 && down >= 3 && up.abs_diff(down) <= 2 && other <= 2 && colors.len() <= 12 {
            count += 1;
            cut = x;
        } else if count > 0 || up + down + other > 0 {
            break;
        }
    }
    if count >= 3 {
        cut
    } else {
        w
    }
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
            let d = r >> 29; // 0..7
            let c = |v: u32| (v as i32 + d as i32 - 3).clamp(0, 255) as u32;
            *p = c(*p >> 16 & 255) << 16 | c(*p >> 8 & 255) << 8 | c(*p & 255);
        }
        s
    }

    fn rgb(px: &[u32]) -> Vec<u8> {
        px.iter().flat_map(|&p| [(p >> 16) as u8, (p >> 8) as u8, p as u8, 255]).collect()
    }

    #[test]
    fn finds_the_scroll() {
        let (w, h) = (120, 500);
        let p = page(3000, w);
        for (step, header) in [(150, 0), (300, 0), (120, 40), (37, 30)] {
            let a = screen(&p, w, 400, h, header);
            let b = noisy(screen(&p, w, 400 + step, h, header), step as u32);
            assert_eq!(Stitch::new(a, w).unwrap().push(b), Ok(Motion::Moved(step)));
        }
        let a = screen(&p, w, 0, h, 0);
        let mut s = Stitch::new(a.clone(), w).unwrap();
        assert_eq!(s.push(noisy(a, 9)), Ok(Motion::Still));
        assert_eq!(s.push(screen(&p, w, 2000, h, 0)), Ok(Motion::Uncertain));
        assert!(s.push(vec![]).is_err());
        assert_eq!(s.rows(), h);
    }

    #[test]
    fn partial_last_step_and_sticky_bars_appear_exactly_once() {
        let (w, h) = (127, 501);
        let mut p = page(2632, w);
        let view = |y| {
            let mut v = screen(&p, w, y, h, 53);
            v[(h - 59) * w..].fill(0x123456);
            v
        };
        let mut stitch = Stitch::new(view(0), w).unwrap();
        let mut y = 0;
        for dy in [190, 180, 212, 155, 211, 237, 199, 135, 97, 160, 171, 105, 11, 1] {
            y += dy;
            assert_eq!(stitch.push(view(y)), Ok(Motion::Moved(dy)));
        }
        let first = view(0);
        p[..53 * w].copy_from_slice(&first[..53 * w]);
        p[(y + h - 59) * w..].fill(0x123456);
        let (pixels, width, height) = stitch.finish();
        assert_eq!((width, height), (w as u32, (y + h) as u32));
        assert!(pixels == rgb(&p[..(y + h) * w]));
    }

    #[test]
    fn sparse_lines_solid_bands_and_ambiguous_lists() {
        let (w, h) = (240, 360);
        for mode in 0..3 {
            let frame = |offset: usize| {
                (0..w * h)
                    .map(|i| {
                        let (x, y) = (i % w, i / w + offset);
                        match mode {
                            0 => ((y * 73 % 253) * 0x010101) as u32,
                            1 => {
                                if y % 77 < 2 {
                                    ((x * 31 + y * 51) % 251 * 0x010101) as u32
                                } else {
                                    0xffffff
                                }
                            }
                            _ => (((y % 37) * 51 + x * 29) % 251 * 0x010101) as u32,
                        }
                    })
                    .collect::<Vec<_>>()
            };
            let mut stitch = Stitch::new(frame(0), w).unwrap();
            let got = stitch.push(frame(80)).unwrap();
            if mode == 2 {
                assert_eq!(got, Motion::Uncertain);
                assert_eq!(stitch.rows(), h);
            } else {
                assert_eq!(got, Motion::Moved(80));
            }
        }
    }

    #[test]
    fn hundred_thousand_rows_match_original_including_last_partial_step() {
        let (w, h) = (73, 457);
        let p = page(101000, w);
        let mut s = Stitch::new(screen(&p, w, 0, h, 0), w).unwrap();
        while s.rows() < limit(w) {
            let y = s.rows() - h + 141;
            assert_eq!(s.push(screen(&p, w, y, h, 0)), Ok(Motion::Moved(141)));
        }
        let (pixels, width, height) = s.finish();
        assert_eq!((width, height), (73, 100000));
        assert!(pixels == rgb(&p[..w * 100000]));
        assert_eq!(limit(3840), 34952);
        assert!(limit(7680) * 7680 <= MAX_PIXELS);
    }

    #[test]
    fn changing_right_margin_is_not_a_scrollbar() {
        let (w, h) = (300, 400);
        let mut a = page(h, w);
        for row in a.chunks_exact_mut(w) {
            row[w - 12..].fill(0xffffff);
        }
        let mut b = a.clone();
        for y in 100..140 {
            b[y * w + w - 6..(y + 1) * w].fill(0x333333);
        }
        assert_eq!(scrollbar_edge(&rgb(&a), &b, w, h), w);
    }

    #[test]
    fn transient_blank_and_motionless_frames_never_append_or_lose_rows() {
        let (w, h) = (317, 360);
        let p = page(880, w);
        let mut s = Stitch::new(screen(&p, w, 0, h, 0), w).unwrap();
        assert_eq!(s.push(screen(&p, w, 0, h, 0)), Ok(Motion::Still));
        assert_eq!(s.push(vec![0x363636; w * h]), Ok(Motion::Uncertain));
        assert_eq!(s.rows(), h);
        assert_eq!(s.push(screen(&p, w, 150, h, 0)), Ok(Motion::Moved(150)));
        let (pixels, _, _) = s.finish();
        assert!(pixels == rgb(&p[..(h + 150) * w]));
    }

    #[test]
    fn tiny_or_incomplete_frames_are_rejected() {
        assert!(Stitch::new(vec![], 0).is_err());
        assert!(Stitch::new(vec![0; 32 * 47], 32).is_err());
        assert!(Stitch::new(vec![0; 32 * 50 - 1], 32).is_err());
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
        assert_eq!(scrollbar_edge(&rgb(&with_bar(0, 0)), &with_bar(600, 200), w, h), w - 10);
        // No scrollbar: nothing cut.
        assert_eq!(scrollbar_edge(&rgb(&screen(&p, w, 0, h, 0)), &screen(&p, w, 600, h, 0), w, h), w);
    }
}
