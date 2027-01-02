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
    /// Not one flat background colour: a frosted card instead of a solid one (only without a
    /// patch).
    pub busy: bool,
    /// Its rows, [x, y, w, h] (none for vertical text): the translation goes row for row there.
    pub lines: Vec<[f32; 4]>,
    /// The original was bold / centred: the translation is too.
    pub bold: bool,
    pub center: bool,
    pub paper: Vec<crate::erase::PaperRow>,
    /// The picture there with the text taken out, drawn instead of a card.
    pub patch: Option<crate::erase::Patch>,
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
    /// Each line on one of the original's rows (else evenly in the card).
    pub rows: bool,
    /// Where each line starts, and its middle.
    pub line_x: Vec<f32>,
    pub line_y: Vec<f32>,
}

/// `measure(text, size, bold)`: the width of `text` at font size `size` (pixels).
pub type Measure<'a> = &'a dyn Fn(&str, f32, bool) -> f32;

/// Where each line goes at the fit's size: on the original's rows, or evenly in the card; left,
/// or centred as the original was.
fn place(b: &Block, mut f: Fit, measure: Measure) -> Fit {
    let widths: Vec<f32> = f.lines.iter().map(|l| measure(l, f.size, b.bold)).collect();
    if f.rows && b.lines.len() >= f.lines.len() {
        f.line_x = (0..f.lines.len()).map(|k| if b.center { b.x + (b.w - widths[k]) / 2.0 } else { b.lines[k][0] }).collect();
        f.line_y = (0..f.lines.len()).map(|k| {
            if let Some(row) = b.paper.get(k) {
                if let Some(rule) = row.underline {
                    return rule.y - (rule.h * 0.55).max(1.) - f.size / 2.;
                }
                if !(b.center && b.rows == 1) { return row.area.y + row.area.h / 2.; }
            }
            b.lines[k][1] + b.lines[k][3] / 2.0
        }).collect();
    } else {
        let pad = (b.row_h * 0.3).max(2.0);
        let top = (f.h - f.lines.len() as f32 * f.line_h) / 2.0;
        f.line_x = (0..f.lines.len()).map(|k| if b.center { f.x + (f.w - widths[k]) / 2.0 } else { f.x + pad }).collect();
        f.line_y = (0..f.lines.len()).map(|k| f.y + top + (k as f32 + 0.5) * f.line_h).collect();
    }
    f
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

/// Prefer a system word boundary over a split in the middle of a Chinese
/// word. WinRT reports offsets in UTF-16, not Rust byte indices.
fn word_starts(text: &str) -> Vec<u32> {
    #[cfg(windows)]
    if text.chars().any(|c| matches!(c, '\u{4e00}'..='\u{9fff}')) {
        use windows::{Data::Text::WordsSegmenter, core::HSTRING};
        let segments =
            WordsSegmenter::CreateWithLanguage(&HSTRING::from("zh-Hans")).and_then(|s| s.GetTokens(&HSTRING::from(text)));
        if let Ok(list) = segments {
            return list.into_iter().filter_map(|word| word.SourceTextSegment().ok().map(|s| s.StartPosition)).collect();
        }
    }
    Vec::new()
}

/// Fit text in proportion to the original row widths, preferring a nearby
/// pause. Keep Latin words intact and closing punctuation on its line.
fn balanced(b: &Block, text: &str, size: f32, measure: Measure) -> Option<Vec<String>> {
    if !(2..=8).contains(&b.rows)
        || b.lines.len() != b.rows
        || text.len() > 2048
        || !(b.center || (!b.paper.is_empty() && b.paper.iter().all(|r| r.underline.is_some())))
    {
        return None;
    }
    let words = tokens(text);
    if words.len() < 2 * b.rows || words.len() > 512 {
        return None;
    }
    let mut rest = b.lines.iter().map(|r| r[2]).sum::<f32>();
    let mut result = Vec::with_capacity(b.rows);
    let starts = word_starts(text);
    let mut offset = 0;
    let offsets: Vec<_> = words
        .iter()
        .map(|w| {
            offset += w.encode_utf16().count() as u32;
            offset
        })
        .collect();
    let mut start = 0;
    let width = |s: &str| measure(s, size, b.bold);
    for (i, r) in b.lines.iter().enumerate() {
        let remaining = words[start..].concat();
        let total = width(remaining.trim());
        if total > rest + 1. {
            return None;
        }
        if i + 1 == b.rows {
            if remaining.trim().is_empty() || total > r[2] + 0.5 {
                return None;
            }
            result.push(remaining.trim().to_string());
            break;
        }
        let target = total * r[2] / rest;
        let mut prefix = String::new();
        let mut best = f32::INFINITY;
        let mut split = None;
        for j in start..=words.len() - (b.rows - i) {
            prefix.push_str(&words[j]);
            let next = words[j + 1].chars().next()?;
            let line = prefix.trim();
            if line.is_empty()
                || next.is_whitespace()
                || NO_START.contains(next)
                || line.ends_with(['（', '“', '‘', '《', '「', '【', '('])
            {
                continue;
            }
            let advance = width(line);
            if advance > r[2] + 0.5 {
                break;
            }
            if advance < target * 0.55 || total - advance > rest - r[2] + size * 0.4 {
                continue;
            }
            let pause = line.ends_with(['，', '。', '、', '！', '？', '：', '；', ',', ';', ':', '!', '?']);
            let bonus = if pause {
                2.75
            } else if starts.binary_search(&offsets[j]).is_ok() {
                1.25
            } else {
                0.
            };
            let score = (advance - target).abs() - size * bonus;
            if score < best {
                best = score;
                split = Some(j + 1);
            }
            if advance > target + size * 3. {
                break;
            }
        }
        let end = split?;
        result.push(words[start..end].concat().trim().to_string());
        start = end;
        rest -= r[2];
    }
    Some(result)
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

/// Where and how big `text` goes in the paragraph's place: row for row on the original's rows
/// where it fits (as src/lib/inplace.ts), else evenly in the box, growing right or down.
pub fn fit_block(b: &Block, text: &str, right: f32, measure: Measure) -> Fit {
    let text = text.trim();
    let pad_x = (b.row_h * 0.3).max(2.0);
    let pad_y = (b.row_h * 0.1).max(1.0);
    let (bx, mut by, mut bw, mut bh) = (b.x - pad_x, b.y - pad_y, b.w + 2.0 * pad_x, b.h + 2.0 * pad_y);
    let room = b.w.max(right - b.x - pad_x);
    let mut max = (b.row_h * 0.8).min(bh / LINE).max(6.0);
    for pair in b.lines.windows(2) {
        let step = pair[1][1] + pair[1][3] / 2. - pair[0][1] - pair[0][3] / 2.;
        if step > 0. {
            max = max.min((step / LINE).max(6.));
        }
    }
    for row in &b.paper {
        let cap = row.underline.map_or(row.area.h * 1.1, |r| (r.y - row.area.y) * 0.92);
        max = max.min(cap.max(6.));
    }
    let min = (max * 0.68).max(6.);
    if b.lines.len() == b.rows && b.rows > 0 {
        let max_w = if b.center { b.w } else { b.lines.iter().map(|r| b.x + b.w - r[0]).fold(f32::MAX, f32::min) + b.row_h * 0.15 };
        let mut size = max.min(b.row_h * 0.8);
        while size >= min {
            let s = size;
            let width = |t: &str| measure(t, s, b.bold);
            let lines = balanced(b, text, s, measure).unwrap_or_else(|| wrap(&width, text, max_w, false));
            let widest = lines.iter().map(|l| width(l)).fold(0.0, f32::max);
            if lines.len() <= b.lines.len() && widest <= max_w + 0.5 {
                let fit = Fit { x: bx, y: by, w: bw, h: bh, size, line_h: size * LINE, lines, rows: true, line_x: Vec::new(), line_y: Vec::new() };
                return place(b, fit, measure);
            }
            size *= 0.94;
        }
    }
    let mut size = max;
    let mut lines;
    loop {
        let s = size;
        let width = |t: &str| measure(t, s, b.bold);
        lines = wrap(&width, text, b.w, false);
        let widest = lines.iter().map(|l| width(l)).fold(0.0, f32::max);
        if lines.len() as f32 * size * LINE <= bh + 0.5 && widest <= b.w + 0.5 {
            break;
        }
        if size <= min {
            // One row that is longer translated: first on one line, using the room to its right.
            if b.rows == 1 {
                let mut s = max.min(b.row_h * 0.7);
                let mut one = None;
                while s >= min {
                    if measure(text, s, b.bold) <= room {
                        one = Some(s);
                        break;
                    }
                    s *= 0.95;
                }
                if let Some(s) = one {
                    size = s;
                    lines = vec![text.to_string()];
                    bw = bw.max(measure(text, s, b.bold) + 2.0 * pad_x);
                    break;
                }
            }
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
                let need = measure(text, size, b.bold);
                if need > room {
                    size = (size * room / need).max(6.0);
                }
                lines = vec![text.to_string()];
                bw = bw.max(measure(text, size, b.bold).min(room) + 2.0 * pad_x);
            } else {
                let s = size;
                let width = |t: &str| measure(t, s, b.bold);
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
    place(b, Fit { x: bx, y: by, w: bw, h, size, line_h, lines, rows: false, line_x: Vec::new(), line_y: Vec::new() }, measure)
}

fn two_lines(b: &Block, text: &str, measure: Measure) -> Option<(f32, Vec<String>)> {
    let mut size = b.row_h * 0.62;
    while size >= (b.row_h * 0.42).max(7.0) {
        let s = size;
        let width = |t: &str| measure(t, s, b.bold);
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

pub fn fit_all(blocks: &[Block], translated: &[Option<String>], width: f32, measure: Measure) -> Vec<Option<Fit>> {
    let rights: Vec<f32> = (0..blocks.len()).map(|i| right_of(blocks, i, width)).collect();
    let fits: Vec<Option<Fit>> = blocks
        .iter()
        .enumerate()
        .map(|(i, b)| translated.get(i).and_then(Option::as_deref).map(|t| fit_block(b, t, rights[i], measure)))
        .collect();
    // Text that was the same size in the picture is the same size translated (as evenSizes in
    // src/lib/inplace.ts): the median of its group, larger only where it still fits.
    let sizes: Vec<Option<f32>> = fits.iter().map(|f| f.as_ref().map(|f| f.size)).collect();
    fits.into_iter()
        .enumerate()
        .map(|(i, f)| {
            let f = f?;
            let b = &blocks[i];
            if b.rows > 1 || b.paper.iter().any(|r| r.underline.is_some()) {
                return Some(f);
            }
            let h = b.row_h;
            let mut group: Vec<f32> = sizes
                .iter()
                .enumerate()
                .filter_map(|(j, s)| s.filter(|_| blocks[j].bold == b.bold && (blocks[j].row_h - h).abs() <= 0.15 * blocks[j].row_h.max(h)))
                .collect();
            group.sort_by(f32::total_cmp);
            let median = group.get(group.len() / 2).copied().unwrap_or(f.size);
            if median < f.size - 0.25 {
                return Some(place(b, Fit { size: median, line_h: median * LINE, ..f }, measure));
            }
            // A one-row item may grow more (a short word's box is tight); a paragraph's rows stay within theirs.
            if median > f.size + 0.25 && f.rows && median <= b.row_h * if b.rows == 1 { 1.3 } else { 1.05 } {
                let limit = if b.center { b.x + b.w } else { (b.x + b.w).max(rights[i]) };
                let fits_there = f.lines.iter().enumerate().all(|(k, l)| {
                    let w = measure(l, median, b.bold);
                    if b.center { w <= b.w } else { f.line_x[k] + w <= limit }
                });
                if fits_there {
                    return Some(place(b, Fit { size: median, line_h: median * LINE, ..f }, measure));
                }
            }
            Some(f)
        })
        .collect()
}
