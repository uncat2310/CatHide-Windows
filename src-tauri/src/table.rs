//! Local table layout for the two OCR panels. Never used by translation or privacy detection.
mod geometry;
mod glyph;
use crate::detect::{Line, Rect};
pub use glyph::Review;
use std::path::Path;

pub type Cells = Vec<Vec<String>>;
const MAX_CELLS: usize = 12_000;
const MAX_COLS: usize = 80;

// A rule is a thin, continuous local contrast peak. Sampling across the perpendicular
// axis bounds the work on large screenshots. Coalesce both edges of thick lines.
fn rules(n: usize, across: usize, pixel: impl Fn(usize, usize) -> i32) -> Vec<usize> {
    let stride = (across / 160).max(1);
    let count = across.div_ceil(stride);
    let mut peaks = Vec::new();
    let mut start = None;
    for i in 0..n {
        let mut hits = 0;
        for (k, j) in (0..across).step_by(stride).enumerate() {
            let c = pixel(i, j);
            let a = if i >= 3 {
                pixel(i - 3, j) - c
            } else {
                pixel(i + 3, j) - c
            };
            let b = if i + 3 < n { pixel(i + 3, j) - c } else { a };
            if (a.min(b) >= 14) || (a.max(b) <= -14) {
                hits += 1;
            }
            if (hits + count - k - 1) * 10 < count * 6 {
                break;
            }
        }
        if hits * 10 >= count * 6 {
            start.get_or_insert(i);
        } else if let Some(s) = start.take() {
            peaks.push((s + i - 1) / 2);
        }
    }
    if let Some(s) = start {
        peaks.push((s + n - 1) / 2);
    }
    if peaks.len() < 2 || peaks.windows(2).any(|v| v[1] - v[0] < 10) {
        return vec![];
    }
    // A tightly cropped screenshot may omit the outer border.
    if peaks[0] > (peaks[1] - peaks[0]) * 2 / 3 {
        peaks.insert(0, 0);
    }
    let end = peaks.len() - 1;
    if n - 1 - peaks[end] > (peaks[end] - peaks[end - 1]) * 2 / 3 {
        peaks.push(n - 1);
    }
    peaks
}

struct Picture<'a> {
    pixels: &'a [u8],
    w: usize,
    h: usize,
}
impl<'a> Picture<'a> {
    fn from_bgra(pixels: &'a [u8], width: u32, height: u32) -> Option<Self> {
        let (w, h) = (width as usize, height as usize);
        if w < 28 || h < 24 || w.checked_mul(h)?.checked_mul(4)? != pixels.len() { return None; }
        Some(Self { pixels, w, h })
    }

    fn columns(&self) -> Vec<usize> {
        rules(self.w, self.h, |x, y| self.tone(x, y))
    }

    fn rows(&self) -> Vec<usize> {
        let mut ys = rules(self.h, self.w, |y, x| self.tone(x, y));
        header_edges(self, &mut ys);
        ys
    }

    fn tone(&self, x: usize, y: usize) -> i32 {
        let p = (y * self.w + x) * 4;
        (self.pixels[p] as i32 + 2 * self.pixels[p + 1] as i32 + self.pixels[p + 2] as i32) / 4
    }
}
// Horizontal ruling but no vertical borders: find gutters which stay clear
// through successive body rows. A different background in the header is OK.
fn gutters(p: &Picture, ys: &[usize]) -> Option<Vec<usize>> {
    if ys.len() < 4 || p.w * p.h > 8_000_000 {
        return None;
    }
    let mut ink = vec![0u32; p.w];
    for y in ys.windows(2) {
        for v in y[0] + 2..y[1] - 1 {
            let mut sample: [i32; 15] = std::array::from_fn(|i| p.tone((i * 2 + 1) * p.w / 30, v));
            sample.sort_unstable();
            let bg = sample[7];
            for (x, n) in ink.iter_mut().enumerate() {
                *n += u32::from((p.tone(x, v) - bg).abs() >= 45);
            }
        }
    }
    let mut xs = vec![0];
    let mut i = 0;
    while i < p.w {
        if ink[i] > 4 {
            i += 1;
            continue;
        }
        let a = i;
        while i < p.w && ink[i] <= 4 {
            i += 1;
        }
        if i - a >= 7 && a >= 10 && i + 10 < p.w {
            xs.push((i + a) / 2);
        }
    }
    xs.push(p.w - 1);
    (xs.len() >= 3 && xs.len() <= MAX_COLS + 1 && xs.windows(2).all(|w| w[1] - w[0] >= 12))
        .then_some(xs)
}

// A filled header has a step in luminance instead of a thin line. Look for
// the two edges of the fill before the first body row, allowing a page margin.
fn header_edges(p: &Picture, ys: &mut Vec<usize>) {
    if ys.len() < 3 {
        return;
    }
    let first = usize::from(ys[0] == 0);
    let limit = ys[first].saturating_sub(8);
    let mut edges: Vec<(usize, usize)> = Vec::new();
    for y in 2..limit {
        let hits = (0..32)
            .filter(|k| {
                let x = (k * 2 + 1) * p.w / 64;
                (p.tone(x, y - 2) - p.tone(x, y + 2)).abs() >= 55
            })
            .count();
        if hits >= 23 {
            if let Some(last) = edges.last_mut().filter(|last| y <= last.1 + 1) {
                last.1 = y;
            } else {
                edges.push((y, y));
            }
        }
    }
    let mut steps = edges
        .into_iter()
        .filter(|(a, b)| b - a >= 2)
        .map(|(a, b)| (a + b).div_ceil(2));
    let Some(a) = steps.next() else { return };
    let b = steps.next();
    if steps.next().is_some() {
        return;
    }
    if let Some(b) = b {
        if b - a >= 12 {
            ys.splice(0..first, [a, b]);
        }
    } else if a >= 12 {
        ys.splice(0..first, [0, a]);
    }
}

fn ruled(bgra: &[u8], w: u32, h: u32, dir: &Path) -> Option<(Cells, Vec<Review>)> {
    let p = Picture::from_bgra(bgra, w, h)?;
    let xs = p.columns();
    let mut ys = p.rows();
    let flat = if (3..=MAX_COLS + 1).contains(&xs.len()) {
        if ys.len() >= 3 {
            return grid(&p, &xs, &ys, dir, 2);
        }
        geometry::straighten(&p, &xs).or_else(|| geometry::flatten(&p))?
    } else {
        if ys.len() >= 4 {
            if ys[0] > (ys[1] - ys[0]) * 2 / 3 {
                ys.insert(0, 0);
            }
            if p.h - ys.last()? > (ys.last()? - ys[ys.len() - 2]) * 2 / 3 {
                ys.push(p.h - 1);
            }
            if let Some(cols) = gutters(&p, &ys) {
                if let Some(t) = grid(&p, &cols, &ys, dir, 0) {
                    return Some(t);
                }
            }
        }
        geometry::flatten(&p)?
    };
    let rectified = Picture {
        pixels: &flat.pixels,
        w: flat.width,
        h: flat.height,
    };
    grid(&rectified, &flat.xs, &flat.ys, dir, 4)
}

fn grid(
    p: &Picture,
    xs: &[usize],
    ys: &[usize],
    dir: &Path,
    inset: usize,
) -> Option<(Cells, Vec<Review>)> {
    if (xs.len() - 1) * (ys.len() - 1) > MAX_CELLS {
        return None;
    }
    let mut regions = Vec::new();
    let mut dest = Vec::new();
    let mut covered = vec![0; xs.len() - 1];
    for (j, y) in ys.windows(2).enumerate() {
        let mut i = 0;
        while i < xs.len() - 1 {
            if j < covered[i] {
                i += 1;
                continue;
            }
            let mut next = i + 1;
            // An absent vertical separator indicates a spanning title. Keep its
            // value in the first cell and the remaining positions empty.
            while inset > 0 && next < xs.len() - 1 {
                let x = xs[next];
                let rule = (y[0] + 3..y[1] - 2)
                    .filter(|&v| {
                        let a = p.tone(x - 4, v);
                        let b = p.tone(x + 4, v);
                        (x - 1..=x + 1).any(|u| {
                            let c = p.tone(u, v);
                            (a - c) * (b - c) > 144
                        })
                    })
                    .count();
                if rule * 3 >= y[1] - y[0] - 5 {
                    break;
                }
                next += 1;
            }
            let x = [xs[i], xs[next]];
            // A vertical span has no horizontal rule between its rows.
            // Inspect short strips at both ends, away from centred text.
            let mut end = j + 1;
            if inset == 2 && x[1] - x[0] >= 30 {
                while end + 1 < ys.len() {
                    let k = ys[end];
                    let has_edge = [x[0] + 4, x[1] - 10].into_iter().any(|u| {
                        (k - 2..=k + 2).any(|v| {
                            (u..u + 6)
                                .filter(|&s| {
                                    let a = p.tone(s, k - 4);
                                    let b = p.tone(s, k + 4);
                                    let c = p.tone(s, v);
                                    (a - b).abs() > 40 || (a - c) * (b - c) > 144
                                })
                                .count()
                                >= 4
                        })
                    });
                    if has_edge {
                        break;
                    }
                    end += 1;
                }
                covered[i..next].fill(end);
            }
            let y = [y[0], ys[end]];
            let edges = (
                x[0] + inset,
                x[1] + 1 - inset,
                if y[0] == 0 && inset == 0 {
                    0
                } else {
                    y[0] + inset.max(2)
                },
                if y[1] + 1 == p.h && inset == 0 {
                    p.h
                } else {
                    y[1] + 1 - inset.max(2)
                },
            );
            let (x0, x1, y0, y1) = edges;
            let x0 = if inset == 0 && x0 == 0 { 1 } else { x0 };
            if x0 >= x1 || y0 >= y1 {
                return None;
            }
            let mut bg = [
                p.tone(x0, y0),
                p.tone(x1 - 1, y0),
                p.tone(x0, y1 - 1),
                p.tone(x1 - 1, y1 - 1),
            ];
            bg.sort_unstable();
            let mut bands: Vec<(usize, usize, usize, usize)> = vec![];
            for v in y0..y1 {
                let ink = |u: &usize| (p.tone(*u, v) - bg[1]).abs() >= 40;
                let Some(left) = (x0..x1).find(ink) else {
                    continue;
                };
                let right = (left..x1).rfind(ink)? + 1;
                if let Some(b) = bands.last_mut().filter(|b| v <= b.3 + 4) {
                    b.0 = b.0.min(left);
                    b.1 = b.1.max(right);
                    b.3 = v + 1;
                } else {
                    bands.push((left, right, v, v + 1));
                }
            }
            for (left, right, top, bottom) in bands {
                if bottom - top < 3 || right - left < 2 {
                    continue;
                }
                let pad = ((bottom - top) / 4).max(2);
                let l = left.saturating_sub(pad).max(x0);
                let t = top.saturating_sub(pad).max(y0);
                let width = (right + pad).min(x1) - l;
                let height = (bottom + pad).min(y1) - t;
                if width > height * 60 || height > width * 3 {
                    return None;
                }
                if regions.len() >= MAX_CELLS {
                    return None;
                }
                regions.push(Rect {
                    x: l as f32,
                    y: t as f32,
                    w: width as f32,
                    h: height as f32,
                });
                dest.push((j, i));
            }
            i = next;
        }
    }
    if regions.len() < 3 {
        return None;
    }
    let lines =
        crate::paddle::recognize_rects(dir, p.pixels, p.w as u32, p.h as u32, &regions).ok()?;
    if lines.len() * 4 < regions.len() * 3 {
        return None;
    }
    let mut cells = vec![vec![String::new(); xs.len() - 1]; ys.len() - 1];
    let mut scores = vec![Vec::new(); cells.len() * (xs.len() - 1)];
    let mut boxes = regions.iter().zip(dest);
    for line in lines {
        let r = line.words.first()?.rect;
        let (x, y) = (r.x + r.w / 2., r.y + r.h / 2.);
        let (_, (j, i)) =
            boxes.find(|(r, _)| x >= r.x && x <= r.x + r.w && y >= r.y && y <= r.y + r.h)?;
        let cell = &mut cells[j][i];
        if !cell.is_empty() {
            cell.push(' ');
        }
        for word in line.words {
            if word.space_before == Some(true) && !cell.is_empty() {
                cell.push(' ');
            }
            if let Some(conf) = word.confidence {
                scores[j * (xs.len() - 1) + i].push(conf);
            }
            cell.push_str(&word.text);
        }
    }
    let mut review = glyph::review(p, xs, ys, &mut cells, Some(&scores));
    if inset == 0 {
        // Gutters between a coloured header and the page can look like columns.
        let first = (0..cells[0].len()).find(|&c| cells.iter().any(|row| !row[c].is_empty()))?;
        let last =
            (first..cells[0].len()).rfind(|&c| cells.iter().any(|row| !row[c].is_empty()))?;
        for item in &mut review {
            item.col -= first;
        }
        for row in &mut cells {
            row.truncate(last + 1);
            row.drain(..first);
        }
    }
    plausible(&cells).then_some((cells, review))
}

fn plausible(cells: &Cells) -> bool {
    let mut used = vec![false; cells[0].len()];
    let mut populated = 0;
    for row in cells {
        let mut filled = 0;
        for (c, t) in row.iter().enumerate() {
            if !t.trim().is_empty() {
                used[c] = true;
                filled += 1;
            }
        }
        populated += usize::from(filled >= 2);
    }
    populated >= 2 && used.iter().filter(|&&b| b).count() >= 2
}

// Borderless tables need repeatable gaps AND aligned text in consecutive rows.
// A gap present on just one line of prose is not enough to create a column.
fn aligned(lines: &[Line]) -> Option<Cells> {
    let mut pieces = crate::translate::row_items(lines);
    if !(4..=MAX_CELLS).contains(&pieces.len()) {
        return None;
    }
    let middle = |r: Rect| r.y + r.h / 2.;
    pieces.sort_by(|a, b| middle(a.0).total_cmp(&middle(b.0)));
    let mut rows: Vec<Vec<(Rect, String)>> = vec![];
    for (r, s) in pieces {
        if rows.last().is_none_or(|row| {
            let first = row[0].0;
            (middle(first) - middle(r)).abs() > 0.48 * r.h.max(first.h)
        }) {
            rows.push(Vec::new());
        }
        rows.last_mut()?.push((r, s));
    }
    for row in &mut rows {
        row.sort_by(|a, b| a.0.x.total_cmp(&b.0.x));
    }
    let start = rows.iter().position(|r| r.len() >= 2)?;
    let end = rows.iter().rposition(|r| r.len() >= 2)?;
    let rows = &rows[start..=end];
    if rows.len() < 2 || rows.iter().filter(|r| r.len() > 1).count() * 3 < rows.len() * 2 {
        return None;
    }
    let mut counts = vec![0; MAX_COLS + 1];
    for r in rows {
        if r.len() <= MAX_COLS {
            counts[r.len()] += 1;
        }
    }
    let common = (2..=MAX_COLS).max_by_key(|&n| counts[n])?;
    let consistent = counts[common] * 2 >= rows.len();
    let mut spans: Vec<_> = rows
        .iter()
        .filter(|r| !consistent || r.len() >= common)
        .flatten()
        .map(|(r, _)| (r.x, r.x + r.w, r.h))
        .collect();
    spans.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut edge = spans.first()?.1;
    let mut cuts = Vec::new();
    for (left, right, height) in spans {
        if left - edge > height * 0.50 {
            cuts.push((edge + left) * 0.5);
        }
        edge = edge.max(right);
    }
    let width = cuts.len() + 1;
    if !(2..=MAX_COLS).contains(&width) || rows.len() * width > MAX_CELLS {
        return None;
    }
    let mut cells = vec![vec![String::new(); width]; rows.len()];
    let mut anchors = vec![vec![]; width];
    for (i, row) in rows.iter().enumerate() {
        for (r, s) in row {
            let j = cuts.partition_point(|&cut| cut < r.x);
            if j < cuts.len() && r.x + r.w > cuts[j] + r.h * 0.35 {
                let split = s.match_indices(' ').min_by_key(|(k, _)| {
                    let x = r.x + r.w * s[..*k].chars().count() as f32 / s.chars().count() as f32;
                    (x - cuts[j]).abs() as usize
                });
                if let Some((k, _)) = split {
                    cells[i][j] = s[..k].to_owned();
                    cells[i][j + 1] = s[k + 1..].to_owned();
                    continue;
                }
            }
            let cell = &mut cells[i][j];
            if !cell.is_empty() {
                cell.push(' ');
            } else {
                anchors[j].push(*r);
            }
            cell.push_str(s);
        }
    }
    for (i, column) in anchors.into_iter().enumerate() {
        if column.len() == 1
            && i == width - 1
            && width >= 3
            && !cells[0][i].is_empty()
            && rows.len() >= 4
        {
            continue;
        }
        let first = *column.first()?;
        let aligned = column
            .iter()
            .filter(|r| {
                [0., 0.5, 1.]
                    .into_iter()
                    .any(|k| (first.x - r.x + k * (first.w - r.w)).abs() < 0.65 * r.h.max(first.h))
            })
            .count();
        if aligned < 2 || aligned * 2 < column.len() {
            return None;
        }
    }
    plausible(&cells).then_some(cells)
}

pub fn plain(cells: &Cells) -> String {
    cells
        .iter()
        .map(|row| row.join("\t"))
        .collect::<Vec<_>>()
        .join("\n")
}

pub fn read(
    bgra: &[u8],
    w: u32,
    h: u32,
    dir: Option<&Path>,
) -> (String, Option<Cells>, Vec<Review>) {
    if let Some((cells, review)) = dir.and_then(|d| ruled(bgra, w, h, d)) {
        let text = plain(&cells);
        return (text, Some(cells), review);
    }
    let lines = crate::detect::read_lines(bgra, w, h, dir);
    let table = aligned(&lines);
    let text = match &table {
        Some(cells) if cells.iter().flatten().filter(|v| !v.is_empty()).count() == lines.len() => {
            plain(cells)
        }
        _ => crate::translate::text_of(&lines),
    };
    (text, table, Vec::new())
}

/// Vision providers return strings without boxes. Require grid lines in the
/// original pixels to independently confirm the row and column count.
pub fn review_vision(bgra: &[u8], w: u32, h: u32, cells: &mut Cells) -> Vec<Review> {
    let Some(p) = Picture::from_bgra(bgra, w, h) else { return Vec::new() };
    if w as u64 * h as u64 > 16_000_000 || !cells.iter().flatten().any(|v| glyph::code(v)) {
        return Vec::new();
    }
    let xs = p.columns();
    if xs.len() != cells[0].len() + 1 {
        return Vec::new();
    }
    glyph::review(&p, &xs, &p.rows(), cells, None)
}

/// A plain transcript stays editable text. Only a complete rectangular matrix
/// can take the table path. Truncated JSON must not leak into a user's clipboard.
pub fn parse_vision(text: String) -> Result<(String, Option<Cells>), String> {
    let t = text.trim();
    if t.is_empty() {
        return Err("AI 未返回内容".into());
    }
    if !t
        .strip_prefix('[')
        .is_some_and(|s| s.trim_start().starts_with('['))
    {
        return Ok((text, None));
    }
    let mut cells: Cells = serde_json::from_str(t).map_err(|_| "AI 返回的表格不完整")?;
    for value in cells.iter_mut().flatten() {
        if value.contains(['\n', '\r', '\t']) {
            *value = value.split_whitespace().collect::<Vec<_>>().join(" ");
        }
    }
    check(&cells)?;
    if !cells.iter().flatten().any(|s| !s.trim().is_empty()) {
        return Err("AI 返回了空表格".into());
    }
    Ok((plain(&cells), Some(cells)))
}

fn check(cells: &Cells) -> Result<(), String> {
    let cols = cells.first().map_or(0, Vec::len);
    if !(1..=MAX_COLS).contains(&cols)
        || cells.len() > MAX_CELLS / cols
        || cells.iter().any(|r| r.len() != cols)
    {
        return Err("表格行列不完整或过大，请缩小选区再试".into());
    }
    if cells
        .iter()
        .flatten()
        .any(|s| s.encode_utf16().count() > 32767 || s.contains(['\0', '\t', '\n', '\r']))
    {
        return Err("单元格过长或含制表符、换行，请先修改".into());
    }
    Ok(())
}

// Only ordinary decimal numbers are numeric. Never let Office guess a formula,
// a date, or a floating-point approximation of an identifier.
fn number(s: &str) -> Option<f64> {
    let digits = s.strip_prefix('-').unwrap_or(s);
    let (whole, frac) = digits.split_once('.').unwrap_or((digits, ""));
    if whole.is_empty()
        || whole.len() + frac.len() > 15
        || (whole.len() > 1 && whole.starts_with('0'))
        || digits.ends_with('.')
        || !whole
            .bytes()
            .chain(frac.bytes())
            .all(|v| v.is_ascii_digit())
    {
        return None;
    }
    s.parse().ok()
}

fn clipboard(cells: &Cells) -> (Vec<u8>, Vec<u8>) {
    use std::fmt::Write;
    let mut text = String::new();
    let mut html = String::from("<table>");
    for (ri, row) in cells.iter().enumerate() {
        if ri > 0 {
            text.push_str("\r\n");
        }
        html.push_str("<tr>");
        for (ci, s) in row.iter().enumerate() {
            if ci > 0 {
                text.push('\t');
            }
            if number(s).is_some() {
                html.push_str("<td>");
            } else {
                html.push_str(r#"<td style='mso-number-format:"\@";white-space:pre' x:str>"#);
                if s.trim_start().starts_with(['=', '+', '-', '@']) {
                    text.push('\'');
                }
            }
            text.push_str(s);
            html.push_str(
                &s.replace('&', "&amp;")
                    .replace('<', "&lt;")
                    .replace('>', "&gt;"),
            );
            html.push_str("</td>");
        }
        html.push_str("</tr>");
    }
    html.push_str("</table>");
    let start = r#"<html xmlns:x="urn:schemas-microsoft-com:office:excel"><head><meta charset="utf-8"></head><body><!--StartFragment-->"#;
    let end = "<!--EndFragment--></body></html>";
    let header = |a: usize, b: usize, c: usize, d: usize| {
        format!("Version:1.0\r\nStartHTML:{a:010}\r\nEndHTML:{b:010}\r\nStartFragment:{c:010}\r\nEndFragment:{d:010}\r\n")
    };
    let a = header(0, 0, 0, 0).len();
    let c = a + start.len();
    let d = c + html.len();
    let mut payload = header(a, d + end.len(), c, d);
    write!(payload, "{start}{html}{end}\0").unwrap();
    (
        payload.into_bytes(),
        text.encode_utf16()
            .chain([0])
            .flat_map(u16::to_le_bytes)
            .collect(),
    )
}

fn workbook(cells: &Cells) -> Result<Vec<u8>, rust_xlsxwriter::XlsxError> {
    let mut book = rust_xlsxwriter::Workbook::new();
    let sheet = book.add_worksheet();
    sheet.set_name("识别表格")?;
    let mut widths = vec![10usize; cells[0].len()];
    for (r, row) in cells.iter().enumerate() {
        for (c, s) in row.iter().enumerate() {
            widths[c] = widths[c].max(
                s.chars()
                    .map(|ch| if ch.is_ascii() { 1 } else { 2 })
                    .sum::<usize>()
                    + 3,
            );
            if let Some(n) = number(s) {
                sheet.write_number(r as u32, c as u16, n)?;
            } else {
                sheet.write_string(r as u32, c as u16, s)?;
            }
        }
    }
    for (i, w) in widths.iter().enumerate() {
        sheet.set_column_width(i as u16, (*w).min(72) as f64)?;
    }
    book.save_to_buffer()
}

#[tauri::command]
pub async fn copy_table(cells: Cells) -> Result<(), String> {
    check(&cells)?;
    crate::on_own_thread(move || {
        let (html, plain) = clipboard(&cells);
        crate::set_clipboard(vec![
            (crate::Clip::Named("HTML Format"), html),
            (crate::Clip::Id(13), plain),
        ])
    })
    .await
}

#[tauri::command]
pub async fn save_table(app: tauri::AppHandle, cells: Cells) -> Result<bool, String> {
    use tauri_plugin_dialog::DialogExt;
    check(&cells)?;
    crate::on_own_thread(move || {
        let Some(path) = app
            .dialog()
            .file()
            .set_title("导出 Excel 表格")
            .set_file_name("识别表格.xlsx")
            .add_filter("Excel 工作簿", &["xlsx"])
            .blocking_save_file()
            .and_then(|p| p.into_path().ok())
        else {
            return Ok(false);
        };
        if !path
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("xlsx"))
        {
            return Err("请使用 .xlsx 文件扩展名".into());
        }
        let data = workbook(&cells).map_err(|e| e.to_string())?;
        crate::save_bytes(&path, &data)?;
        Ok(true)
    })
    .await
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn truncated_table_input_is_not_indexed() {
        assert!(Picture::from_bgra(&[0; 99], 60, 40).is_none());
        assert!(Picture::from_bgra(&[], u32::MAX, u32::MAX).is_none());
        assert!(Picture::from_bgra(&[255; 28 * 24 * 4], 28, 24).is_some());
        let mut cells = vec![vec!["0123".into()]];
        assert!(review_vision(&[], 60, 40, &mut cells).is_empty());
    }

    fn cell(x: f32, y: f32, text: &str) -> Line {
        Line {
            words: vec![crate::detect::Word {
                text: text.into(),
                rect: Rect {
                    x,
                    y,
                    w: 32.,
                    h: 15.,
                },
                space_before: None,
                confidence: None,
            }],
        }
    }

    #[test]
    fn vision_preserves_text_ids_and_blanks_and_rejects_invalid_grids() {
        let s = "原文\n[1] 第二段";
        assert_eq!(parse_vision(s.into()).unwrap(), (s.to_string(), None));
        let (text, t) = parse_vision(r#"[ ["0012",""],["两行\n备注","=A1"] ]"#.into()).unwrap();
        assert_eq!(text, "0012\t\n两行 备注\t=A1");
        assert_eq!(t.unwrap()[0][0], "0012");
        for s in [
            "",
            "[[]]",
            "[[1]]",
            r#"[[""]]"#,
            r#"[["x"],["x","y"]]"#,
            r#"[["x"]"#,
        ] {
            assert!(parse_vision(s.into()).is_err());
        }
    }

    #[test]
    fn a_stem_needs_two_reference_shapes_in_the_same_column() {
        let mut img = image::open("../tests/ocr-table/identifiers.png")
            .unwrap()
            .into_rgba8();
        crate::swap_rb(&mut img);
        let mut cases: std::collections::BTreeMap<String, Option<Cells>> =
            serde_json::from_str(include_str!("../../tests/ocr-table/expected.json")).unwrap();
        let truth = cases.remove("identifiers.png").unwrap().unwrap();
        let review = |cells: &mut Cells| review_vision(&img, img.width(), img.height(), cells);
        let mut cells = truth.clone();
        assert!(review(&mut cells).is_empty());
        assert_eq!(cells, truth);
        cells[2][2] = "S5-110".into();
        let changes = review(&mut cells);
        assert_eq!(changes.len(), 1);
        assert_eq!(cells, truth);
        assert!(plain(&cells).contains("S5-1I0"));
        cells[2][2] = "S5-110".into();
        cells[5][2].clear();
        review(&mut cells);
        assert_eq!(cells[2][2], "S5-110");
        cells.pop();
        assert!(review(&mut cells).is_empty());
    }

    #[test]
    fn leave_ordinary_values_alone() {
        for s in [
            "00110",
            "001234567890123456",
            "100.00",
            "2026-01-10",
            "-1.0",
            "0.1%",
            "Plain1",
            "IPhone",
            "=A1",
            "A 1",
            "中国1",
            "I1",
        ] {
            assert!(!glyph::code(s), "{s}");
        }
        assert!(glyph::code("S5-110"));
    }

    #[test]
    fn gaps_keep_blank_slots_and_reject_prose() {
        let mut lines = Vec::new();
        for i in 0..4 {
            let y = i as f32 * 35.;
            lines.push(cell(5., y, "姓名"));
            if i != 2 {
                lines.push(cell(100., y, "年龄"));
            }
            lines.push(cell(220., y, "工资"));
        }
        let sheet = aligned(&lines).unwrap();
        assert_eq!(sheet[2], ["姓名", "", "工资"]);
        assert!(aligned(&[cell(5., 0., "第一段"), cell(5., 35., "第二段")]).is_none());
        assert!(aligned(&lines[..3]).is_none());
    }

    #[test]
    fn spreadsheet_types_and_utf8_clipboard_offsets() {
        let data: Cells = vec![
            vec!["姓名".into(), "0012".into(), "=1+2".into()],
            vec!["A&B <C>".into(), "".into(), "5.23".into()],
        ];
        assert!(check(&data).is_ok());
        assert!(check(&vec![]).is_err());
        assert!(check(&vec![vec!["tab\t".into()]]).is_err());
        assert!(check(&vec![vec!["a".into()], vec![]]).is_err());
        for text in [
            "0012",
            "123456789012345678",
            "=1+2",
            "3-6",
            "1e12",
            "NaN",
            "+86",
            "01.03",
        ] {
            assert!(number(text).is_none());
        }
        assert_eq!(number("-13.80"), Some(-13.80));
        let (html, tsv) = clipboard(&data);
        let html = String::from_utf8(html).unwrap();
        let off = |name: &str| {
            html.lines()
                .find_map(|l| l.strip_prefix(name))
                .unwrap()
                .parse::<usize>()
                .unwrap()
        };
        let fragment = &html[off("StartFragment:")..off("EndFragment:")];
        assert!(fragment.starts_with("<table>") && fragment.ends_with("</table>"));
        assert!(fragment.contains("A&amp;B &lt;C&gt;"));
        let text = String::from_utf16(
            &tsv.as_chunks::<2>()
                .0
                .iter()
                .map(|p| u16::from_le_bytes([p[0], p[1]]))
                .collect::<Vec<_>>(),
        )
        .unwrap();
        assert_eq!(text, "姓名\t0012\t'=1+2\r\nA&B <C>\t\t5.23\0");
        let xlsx = workbook(&data).unwrap();
        assert!(xlsx.starts_with(b"PK\x03\x04"));
    }

    #[test]
    #[ignore = "uses the installed PaddleOCR models"]
    fn read_fixtures() {
        let dir = crate::paddle::test_models();
        let fixtures = Path::new("../tests/ocr-table");
        let cases: std::collections::BTreeMap<String, Option<Cells>> =
            serde_json::from_str(include_str!("../../tests/ocr-table/expected.json")).unwrap();
        assert!(!cases.is_empty());
        for (name, expected) in cases {
            let mut img = image::open(fixtures.join(&name)).unwrap().into_rgba8();
            crate::swap_rb(&mut img);
            let before = std::time::Instant::now();
            let (text, cells, _) = read(&img, img.width(), img.height(), Some(dir));
            println!("{name} {:?}", before.elapsed());
            assert!(!text.is_empty());
            assert_eq!(cells, expected, "{name}");
        }
    }
}
