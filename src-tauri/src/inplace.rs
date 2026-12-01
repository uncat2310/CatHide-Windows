//! 原位翻译 for the screenshot overlay: where each paragraph's translation goes and how big, the
//! same layout as the main window's (src/lib/inplace.ts), measured with the overlay's own fonts.

/// One paragraph of the picture, in its pixels.
#[derive(Clone)]
pub struct Block {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
    pub rows: usize,
    pub row_h: f32,
    pub bg: [u8; 3],
    pub fg: [u8; 3],
    /// Not one flat background colour: a frosted card instead of a solid one.
    pub busy: bool,
}

/// Where and how a translation is drawn.
#[derive(Clone)]
pub struct Fit {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
    pub size: f32,
    pub line_h: f32,
    pub lines: Vec<String>,
    /// From the card's top to the first line.
    pub top: f32,
    pub pad_x: f32,
}

const LINE: f32 = 1.22;
/// Punctuation that may not start a line.
const NO_START: &str = "，。、！？；：）」』”’》〉…,.!?;:)]}%";

fn is_cjk(c: char) -> bool {
    matches!(c as u32, 0x2E80..=0x9FFF | 0xAC00..=0xD7AF | 0xF900..=0xFAFF | 0xFF00..=0xFFEF)
}

/// CJK characters one by one, other runs of letters whole, spaces as one token.
fn tokens(text: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for c in text.chars() {
        let kind = if c.is_whitespace() { 0 } else if is_cjk(c) { 1 } else { 2 };
        match out.last_mut() {
            Some(t) if kind != 1 && t.chars().next().is_some_and(|p| (if p.is_whitespace() { 0 } else if is_cjk(p) { 1 } else { 2 }) == kind) => t.push(c),
            _ => out.push(c.to_string()),
        }
    }
    out
}

fn wrap(width: &dyn Fn(&str) -> f32, text: &str, max_w: f32, break_words: bool) -> Vec<String> {
    let mut lines = Vec::new();
    let mut line = String::new();
    for tok in tokens(text) {
        if tok.chars().all(char::is_whitespace) {
            if !line.is_empty() {
                line.push(' ');
            }
            continue;
        }
        let first = tok.chars().next().unwrap_or(' ');
        if line.trim().is_empty() || width(&format!("{line}{tok}")) <= max_w || NO_START.contains(first) {
            line.push_str(&tok);
        } else {
            lines.push(line.trim_end().to_string());
            line = tok;
        }
        while break_words && width(&line) > max_w && line.chars().count() > 1 && !line.contains(' ') {
            let chars: Vec<char> = line.chars().collect();
            let mut n = chars.len() - 1;
            while n > 1 && width(&chars[..n].iter().collect::<String>()) > max_w {
                n -= 1;
            }
            lines.push(chars[..n].iter().collect());
            line = chars[n..].iter().collect();
        }
    }
    if !line.trim().is_empty() {
        lines.push(line.trim_end().to_string());
    }
    lines
}

/// `measure(text, size)`: the width of `text` at font size `size` (pixels).
pub fn fit_block(b: &Block, text: &str, right: f32, measure: &dyn Fn(&str, f32) -> f32) -> Fit {
    let pad_x = (b.row_h * 0.3).max(2.0);
    let pad_y = (b.row_h * 0.1).max(1.0);
    let (bx, mut by, mut bw, mut bh) = (b.x - pad_x, b.y - pad_y, b.w + 2.0 * pad_x, b.h + 2.0 * pad_y);
    let room = b.w.max(right - b.x - pad_x);
    let max = (b.row_h * 0.8).min(bh / LINE).max(6.0);
    let min = (b.row_h * 0.55).max(7.0);
    let mut size = max;
    let mut lines;
    loop {
        let s = size;
        let width = |t: &str| measure(t, s);
        lines = wrap(&width, text, b.w, false);
        let widest = lines.iter().map(|l| width(l)).fold(0.0, f32::max);
        if lines.len() as f32 * size * LINE <= bh + 0.5 && widest <= b.w + 0.5 {
            break;
        }
        if size <= min {
            let sentence = (b.rows == 1 && b.w > b.row_h * 6.0).then(|| two_lines(b, text, measure)).flatten();
            if let Some((s, l)) = sentence {
                size = s;
                lines = l;
                let h = lines.len() as f32 * size * LINE + pad_y;
                if h > bh {
                    by -= (h - bh) / 2.0;
                    bh = h;
                }
            } else if b.rows == 1 {
                size = min.max((b.row_h * 0.7).min(max));
                let need = measure(text, size);
                if need > room {
                    size = (size * room / need).max(6.0);
                }
                lines = vec![text.to_string()];
                bw = bw.max(measure(text, size).min(room) + 2.0 * pad_x);
            } else {
                let s = size;
                let width = |t: &str| measure(t, s);
                let word = tokens(text).iter().map(|t| width(t)).fold(0.0, f32::max);
                let inner = room.min(b.w.max(word));
                lines = wrap(&width, text, inner, true);
                bw = bw.max(inner + 2.0 * pad_x);
            }
            break;
        }
        size = min.max(size * 0.94);
    }
    let line_h = size * LINE;
    let h = bh.max(lines.len() as f32 * line_h + pad_y);
    Fit { x: bx, y: by, w: bw, h, size, line_h, top: (h - lines.len() as f32 * line_h) / 2.0, lines, pad_x }
}

fn two_lines(b: &Block, text: &str, measure: &dyn Fn(&str, f32) -> f32) -> Option<(f32, Vec<String>)> {
    let mut size = b.row_h * 0.62;
    while size >= (b.row_h * 0.42).max(7.0) {
        let s = size;
        let width = |t: &str| measure(t, s);
        let lines = wrap(&width, text, b.w, false);
        let wide = lines.iter().map(|l| width(l)).fold(0.0, f32::max);
        if lines.len() <= 2 && wide <= b.w + 0.5 && lines.len() as f32 * size * LINE <= b.h * 1.7 {
            return Some((size, lines));
        }
        size *= 0.95;
    }
    None
}

/// How far right paragraph `i` may grow: to the next text beside it, a little past its own end,
/// never past the picture.
fn right_of(blocks: &[Block], i: usize, width: f32) -> f32 {
    let b = &blocks[i];
    let mut right = width.min(b.x + b.w + (b.w * 0.6).max(b.row_h * 4.0));
    for (j, o) in blocks.iter().enumerate() {
        if j == i || o.x < b.x + b.w * 0.5 {
            continue;
        }
        let overlap = (b.y + b.h).min(o.y + o.h) - b.y.max(o.y);
        if overlap > 0.3 * b.h.min(o.h) {
            right = right.min(o.x - b.row_h * 0.4);
        }
    }
    right
}

pub fn fit_all(blocks: &[Block], translated: &[Option<String>], width: f32, measure: &dyn Fn(&str, f32) -> f32) -> Vec<Option<Fit>> {
    let fits: Vec<Option<Fit>> = blocks
        .iter()
        .enumerate()
        .map(|(i, b)| translated.get(i).cloned().flatten().map(|t| fit_block(b, &t, right_of(blocks, i, width), measure)))
        .collect();
    // Text that was the same size in the picture is the same size translated.
    let sizes: Vec<Option<f32>> = fits.iter().map(|f| f.as_ref().map(|f| f.size)).collect();
    fits.into_iter()
        .enumerate()
        .map(|(i, f)| {
            let mut f = f?;
            let h = blocks[i].row_h;
            // No larger than the median of its group (a long sentence squeezed small doesn't drag
            // the others down).
            let mut group: Vec<f32> = sizes
                .iter()
                .enumerate()
                .filter_map(|(j, s)| s.filter(|_| (blocks[j].row_h - h).abs() <= 0.12 * blocks[j].row_h.max(h)))
                .collect();
            group.sort_by(f32::total_cmp);
            let cap = f.size.min(group.get(group.len().saturating_sub(1) / 2).copied().unwrap_or(f.size));
            if cap < f.size - 0.25 {
                f.size = cap;
                f.line_h = cap * LINE;
                f.top = (f.h - f.lines.len() as f32 * f.line_h) / 2.0;
            }
            Some(f)
        })
        .collect()
}
