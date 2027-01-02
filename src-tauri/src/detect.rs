//! Finds text (Windows' built-in OCR) and QR codes / barcodes in an image, for "自动识别".
//! Everything runs on this computer; the page decides which of the results are sensitive.

use serde::Serialize;

#[derive(Serialize, Clone, Copy, Default)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

#[derive(Serialize, Clone)]
pub struct Word {
    pub text: String,
    pub rect: Rect,
    /// Whether a space comes before this word, when the reader knows (PaddleOCR reads single
    /// characters and the spaces between them); None for Windows OCR's whole words.
    #[serde(skip)]
    pub space_before: Option<bool>,
    /// Per-character PaddleOCR confidence, in percent. Not sent to the UI.
    #[serde(skip)]
    pub confidence: Option<u8>,
}

#[derive(Serialize, Clone)]
pub struct Line {
    pub words: Vec<Word>,
}

#[derive(Serialize)]
pub struct Code {
    pub kind: &'static str,
    pub rect: Rect,
}

#[derive(Serialize)]
pub struct Detection {
    pub lines: Vec<Line>,
    pub codes: Vec<Code>,
    /// OCR language used ("zh-Hans-CN"…), or None when no OCR engine is available.
    pub language: Option<String>,
    /// 增强识别 was asked for but failed (the Windows OCR results are still there).
    pub enhanced_error: Option<String>,
}

/// Windows OCR and barcode detection run alongside the local neural reader.
pub fn local(bgra: &[u8], width: u32, height: u32) -> Detection {
    #[cfg(windows)]
    {
        std::thread::scope(|scope| {
            let extra = scope.spawn(|| {
                let dir = crate::paddle::dir().ok_or_else(|| "本地组件不可用，请检查磁盘空间和写入权限后重启".to_string())?;
                crate::paddle::recognize(dir, bgra, width, height)
            });
            let mut result = detect(bgra, width, height, None);
            match extra.join().unwrap_or_else(|_| Err("本地增强识别出错".to_string())) {
                Ok(lines) => result.lines.extend(lines),
                Err(e) => result.enhanced_error = Some(e),
            }
            result
        })
    }
    #[cfg(not(windows))]
    detect(bgra, width, height, None)
}

/// `bgra`: top row first, 4 bytes per pixel. `enhanced`: the 增强识别 add-on folder, to also
/// read the image with PaddleOCR (handwriting); its lines are added to Windows OCR's.
pub fn detect(bgra: &[u8], width: u32, height: u32, enhanced: Option<&std::path::Path>) -> Detection {
    let (mut lines, language) = ocr::recognize(bgra, width, height);
    let mut enhanced_error = None;
    #[cfg(windows)]
    if let Some(dir) = enhanced {
        match crate::paddle::recognize(dir, bgra, width, height) {
            Ok(more) => lines.extend(more),
            Err(e) => enhanced_error = Some(e),
        }
    }
    #[cfg(not(windows))]
    let _ = enhanced;
    Detection { lines, codes: codes(bgra, width, height), language, enhanced_error }
}

/// Just the text, lines in reading order, for 识别文字 / 翻译. With the 增强识别 add-on
/// (`enhanced`), PaddleOCR reads it (Chinese, Japanese, English); otherwise Windows OCR does.
/// Lines in Korean or Japanese that Windows OCR has a language pack for replace the lines the
/// main reader got wrong there.
#[cfg(windows)]
pub fn read_text(bgra: &[u8], width: u32, height: u32, enhanced: Option<&std::path::Path>) -> String {
    crate::translate::text_of(&read_lines(bgra, width, height, enhanced))
}

/// The lines of text in the picture, roughly in reading order (see `read_text`).
#[cfg(windows)]
pub fn read_lines(bgra: &[u8], width: u32, height: u32, enhanced: Option<&std::path::Path>) -> Vec<Line> {
    // PaddleOCR's detection may split one row into overlapping pieces: find the rows, then read
    // each row again whole, so words and the spaces between them come out right.
    let read_by_paddle = enhanced
        .and_then(|dir| {
            // Rows from where text was detected (not from what was read: a row the main model
            // can't read at all still gets read by the Korean model), each read whole.
            let mut scan = crate::paddle::detect_rects(dir, bgra, width, height).ok()?;
            if scan.cached.is_some() {
                return scan.cached;
            }
            let found = std::mem::take(&mut scan.rects);
            if found.is_empty() { return None; }
            // Vertical text (tall boxes) is read column by column; the rest row by row.
            let (tall, flat): (Vec<Rect>, Vec<Rect>) = found.into_iter().partition(|r| r.h >= 1.5 * r.w);
            let boxes: Vec<Line> = flat.into_iter().map(|rect| Line { words: vec![Word { text: "·".into(), rect, space_before: None, confidence: None }] }).collect();
            let mut rows = crate::translate::row_rects(&boxes);
            rows.extend(tall);
            let again = crate::paddle::recognize_rects(dir, bgra, width, height, &rows).ok();
            let lines = again
                .filter(|l| !l.is_empty())
                .or_else(|| crate::paddle::retry_boxes(dir, bgra, width, height, &scan.original).ok())?;
            scan.remember(&lines);
            Some(lines)
        })
        .filter(|l| !l.is_empty());
    let paddle = read_by_paddle.is_some();
    let mut lines = read_by_paddle.unwrap_or_else(|| ocr::recognize(bgra, width, height).0);
    // Scripts the main reader can't do: Korean always, Japanese when Windows OCR read it.
    // A reader for one language reads everything as that language: other text comes out as
    // gibberish with a few of its letters in it. Only lines mostly in its script replace the main
    // reader's (Japanese mixes kana with kanji, so less of it is kana).
    // (Korean is read by PaddleOCR's own Korean model when that is installed: much better.)
    let paddle_korean = paddle && enhanced.is_some_and(crate::paddle::reads_korean);
    // (language, its letters, the percentage of them that makes a line that language)
    type Script = (&'static str, fn(char) -> bool, usize);
    let mut extra: Vec<Script> = Vec::new();
    if !paddle_korean {
        extra.push(("ko", |c| matches!(c as u32, 0xAC00..=0xD7AF | 0x1100..=0x11FF | 0x3130..=0x318F), 60));
    }
    if !paddle {
        extra.push(("ja", |c| matches!(c as u32, 0x3040..=0x30FF), 25));
    }
    for (lang, script, percent) in extra {
        let Some(found) = ocr::recognize_in(lang, bgra, width, height) else { continue };
        for line in found {
            let text: String = line.words.iter().map(|w| w.text.as_str()).collect();
            let ours = text.chars().filter(|&c| script(c)).count();
            let letters = text.chars().filter(|c| c.is_alphanumeric()).count().max(1);
            if ours < 2 || ours * 100 < letters * percent {
                continue;
            }
            let r = line_rect(&line);
            // Drop what the main reader made of the same spot.
            lines.retain(|l| {
                let o = line_rect(l);
                let overlap_y = (r.y + r.h).min(o.y + o.h) - r.y.max(o.y);
                let overlap_x = (r.x + r.w).min(o.x + o.w) - r.x.max(o.x);
                !(overlap_y > 0.5 * r.h.min(o.h) && overlap_x > 0.0)
            });
            lines.push(line);
        }
    }
    for line in &mut lines {
        strip_badge(line, bgra, width, height);
    }
    // A pairwise "close enough in y" comparator is not transitive on tilted text.
    // Sort by height first, then order each band relative to a fixed first line.
    lines.sort_by(|a, b| line_rect(a).y.total_cmp(&line_rect(b).y));
    let mut start = 0;
    while start < lines.len() {
        let seed = line_rect(&lines[start]);
        let mut end = start + 1;
        while end < lines.len() {
            let next = line_rect(&lines[end]);
            if next.y - seed.y >= 0.5 * seed.h.min(next.h) { break; }
            end += 1;
        }
        lines[start..end].sort_by(|a, b| line_rect(a).x.total_cmp(&line_rect(b).x));
        start = end;
    }
    lines
}

/// An OCR engine can attach the status dot of a live label to its first
/// word. Require rim, gap, dot, gap, rim on *both* axes so a genuine initial
/// O (or a zero in a number) is preserved. Inspect only a small leading box.
#[cfg(windows)]
fn strip_badge(line: &mut Line, pixels: &[u8], width: u32, height: u32) {
    if line.words.first().is_none_or(|w| w.text.is_empty()) {
        return;
    }
    let mut chars = line.words.iter().flat_map(|w| w.text.chars());
    if !matches!(chars.next(), Some('O' | '0' | '◉' | '◎')) || !chars.find(|c| !c.is_whitespace()).is_some_and(char::is_alphabetic)
    {
        return;
    }
    let r = line_rect(line);
    if r.h < 12. || r.w <= r.h || r.h > 512. {
        return;
    }
    let x0 = (r.x - r.h * 0.35).max(0.).floor() as usize;
    let y0 = r.y.max(0.).floor() as usize;
    let x1 = ((r.x + r.h * 1.6).ceil() as usize).min(width as usize);
    let y1 = ((r.y + r.h).ceil() as usize).min(height as usize);
    if x1 <= x0 || y1 <= y0 {
        return;
    }
    let at = |x: usize, y: usize| (y * width as usize + x) * 4;
    let bg = at(x0, y0);
    let ink = |x, y| (0usize..3).any(|c| pixels[at(x, y) + c].abs_diff(pixels[bg + c]) > 60);
    let occupied = |&x: &usize| (y0..y1).any(|y| ink(x, y));
    let Some(left) = (x0..x1).find(occupied) else { return };
    let Some(end) = (left..x1).find(|x| !occupied(x)) else { return };
    let Some(next) = (end..x1).find(occupied) else { return };
    if end - left < (y1 - y0) / 2 || end - left > y1 - y0 || next - end > (y1 - y0) / 2 {
        return;
    }
    let cx = (left + end) / 2;
    let Some(top) = (y0..y1).find(|&y| ink(cx, y)) else { return };
    let bottom = (top..y1).rfind(|&y| ink(cx, y)).unwrap_or(top);
    if (bottom + 1 - top).abs_diff(end - left) > ((y1 - y0) / 10).max(2) {
        return;
    }
    let cy = (top + bottom) / 2;
    let dotted = |a: usize, b: usize, marked: &dyn Fn(usize) -> bool| {
        let (mid, rad) = ((a + b) / 2, (b - a) / 8);
        (mid - rad..=mid + rad).all(marked) && (a..b).filter(|&i| marked(i) && (i == a || !marked(i - 1))).count() == 3
    };
    if !dotted(left, end, &|x| ink(x, cy)) || !dotted(top, bottom + 1, &|y| ink(cx, y)) {
        return;
    }
    let front = &mut line.words[0];
    front.text.remove(0);
    front.text = front.text.trim_start().to_owned();
    if front.text.is_empty() {
        line.words.remove(0);
    }
    if let Some(first) = line.words.first_mut() {
        let x = ((end + next) / 2) as f32;
        first.rect.w = (first.rect.x + first.rect.w - x).max(1.);
        first.rect.x = x;
        first.space_before = Some(false);
    }
}

#[test]
#[cfg(windows)]
fn dotted_badge_is_distinct_from_the_letter_o() {
    for dotted in [false, true] {
        let mut line = Line {
            words: vec![Word {
                text: "OLIVE".to_string(),
                rect: Rect { x: 4., y: 0., w: 90., h: 36. },
                space_before: None,
                confidence: None,
            }],
        };
        let mut data = vec![255; 100 * 36 * 4];
        for y in 0..36_i32 {
            for x in 0..100_i32 {
                let d = (x - 18).pow(2) + (y - 18).pow(2);
                if (144..=196).contains(&d) || (dotted && d <= 49) || (x == 38 && y == 18) {
                    data[(y * 100 + x) as usize * 4] = 0;
                }
            }
        }
        strip_badge(&mut line, &data, 100, 36);
        assert_eq!(line.words[0].text, if dotted { "LIVE" } else { "OLIVE" });
        assert_eq!(line.words[0].rect.x > 32., dotted);
    }
}

#[cfg(windows)]
fn line_rect(l: &Line) -> Rect {
    let (mut x0, mut y0, mut x1, mut y1) = (f32::MAX, f32::MAX, f32::MIN, f32::MIN);
    for w in &l.words {
        x0 = x0.min(w.rect.x);
        y0 = y0.min(w.rect.y);
        x1 = x1.max(w.rect.x + w.rect.w);
        y1 = y1.max(w.rect.y + w.rect.h);
    }
    Rect { x: x0, y: y0, w: (x1 - x0).max(0.0), h: (y1 - y0).max(0.0) }
}

fn luminance(bgra: &[u8]) -> Vec<u8> {
    bgra
        .as_chunks::<4>()
        .0
        .iter()
        .map(|p| ((p[2] as u32 * 77 + p[1] as u32 * 150 + p[0] as u32 * 29) >> 8) as u8)
        .collect()
}

fn codes(bgra: &[u8], width: u32, height: u32) -> Vec<Code> {
    let luma = luminance(bgra);
    let mut out = decoded(luma.clone(), width, height);
    // QR codes that don't decode (blurred, cut off, stylised): their finder patterns still show.
    for rect in located_qr(luma, width, height) {
        if !out.iter().any(|c| overlap(&c.rect, &rect) > 0.3) {
            out.push(Code { kind: "qr", rect: clamp(rect, width, height) });
        }
    }
    out
}

/// What the QR codes / barcodes in the picture say (for 识别文字: a link to open).
pub fn code_texts(bgra: &[u8], width: u32, height: u32) -> Vec<String> {
    let luma = luminance(bgra);
    let Ok(found) = rxing::helpers::detect_multiple_in_luma(luma, width, height) else { return Vec::new() };
    let mut out: Vec<String> = found.iter().map(|r| r.getText().trim().to_string()).filter(|t| !t.is_empty()).collect();
    out.dedup();
    out
}

fn overlap(a: &Rect, b: &Rect) -> f32 {
    let ix = ((a.x + a.w).min(b.x + b.w) - a.x.max(b.x)).max(0.0);
    let iy = ((a.y + a.h).min(b.y + b.h) - a.y.max(b.y)).max(0.0);
    ix * iy / (a.w * a.h).min(b.w * b.h).max(1.0)
}

fn located_qr(luma: Vec<u8>, width: u32, height: u32) -> Vec<Rect> {
    use rxing::common::{DetectorRXingResult, HybridBinarizer};
    let bitmap = rxing::BinaryBitmap::new(HybridBinarizer::new(rxing::Luma8LuminanceSource::new(luma, width, height)));
    let hints = rxing::DecodeHints { TryHarder: Some(true), ..Default::default() };
    let Ok(found) = rxing::multi::qrcode::detector::MultiDetector::new(bitmap.get_black_matrix()).detectMulti(&hints) else {
        return Vec::new();
    };
    found
        .iter()
        .filter_map(|d| {
            // Points: bottom-left, top-left, top-right finder centres (+ alignment pattern).
            let p = d.getPoints();
            if p.len() < 3 {
                return None;
            }
            let dim = d.getBits().getWidth() as f32;
            let module = ((p[2].x - p[1].x).hypot(p[2].y - p[1].y) / (dim - 7.0).max(1.0)).max(1.0);
            let pad = module * 5.0; // finder centre to the edge is 3.5 modules, plus some margin
            let xs = p[..3].iter().map(|q| q.x);
            let ys = p[..3].iter().map(|q| q.y);
            let (x0, x1) = (xs.clone().fold(f32::MAX, f32::min), xs.fold(f32::MIN, f32::max));
            let (y0, y1) = (ys.clone().fold(f32::MAX, f32::min), ys.fold(f32::MIN, f32::max));
            Some(Rect { x: x0 - pad, y: y0 - pad, w: x1 - x0 + 2.0 * pad, h: y1 - y0 + 2.0 * pad })
        })
        .collect()
}

fn decoded(luma: Vec<u8>, width: u32, height: u32) -> Vec<Code> {
    let Ok(found) = rxing::helpers::detect_multiple_in_luma(luma, width, height) else {
        return Vec::new();
    };
    found
        .iter()
        .filter_map(|r| {
            let pts = r.getPoints();
            if pts.is_empty() {
                return None;
            }
            let (mut x0, mut y0, mut x1, mut y1) = (f32::MAX, f32::MAX, f32::MIN, f32::MIN);
            for p in pts {
                x0 = x0.min(p.x);
                y0 = y0.min(p.y);
                x1 = x1.max(p.x);
                y1 = y1.max(p.y);
            }
            let two_d = matches!(
                r.getBarcodeFormat(),
                rxing::BarcodeFormat::QR_CODE | rxing::BarcodeFormat::MICRO_QR_CODE | rxing::BarcodeFormat::RECTANGULAR_MICRO_QR_CODE
                    | rxing::BarcodeFormat::DATA_MATRIX | rxing::BarcodeFormat::AZTEC | rxing::BarcodeFormat::PDF_417
                    | rxing::BarcodeFormat::MAXICODE
            );
            let (w, h) = (x1 - x0, y1 - y0);
            let rect = if two_d {
                // QR points are the finder-pattern centres: grow out to the code's edges.
                let pad = w.max(h) * 0.16 + 4.0;
                Rect { x: x0 - pad, y: y0 - pad, w: w + 2.0 * pad, h: h + 2.0 * pad }
            } else {
                // 1D codes report the two ends of one scan line: give the bars a typical height.
                let bar = (w * 0.32).max(24.0);
                Rect { x: x0 - 6.0, y: (y0 + y1) / 2.0 - bar / 2.0, w: w + 12.0, h: bar.max(h) }
            };
            Some(Code { kind: if two_d { "qr" } else { "barcode" }, rect: clamp(rect, width, height) })
        })
        .collect()
}

fn clamp(r: Rect, width: u32, height: u32) -> Rect {
    let x0 = r.x.max(0.0);
    let y0 = r.y.max(0.0);
    let x1 = (r.x + r.w).min(width as f32);
    let y1 = (r.y + r.h).min(height as f32);
    Rect { x: x0, y: y0, w: (x1 - x0).max(0.0), h: (y1 - y0).max(0.0) }
}

#[cfg(windows)]
pub(crate) mod ocr {
    use super::{Line, Rect, Word};
    use windows::Globalization::Language;
    use windows::Graphics::Imaging::{BitmapPixelFormat, SoftwareBitmap};
    use windows::Media::Ocr::OcrEngine;
    use windows::Storage::Streams::DataWriter;
    use windows::Win32::System::WinRT::{RoInitialize, RO_INIT_MULTITHREADED};

    /// Chinese when its OCR pack is installed (it also reads Latin letters and digits), otherwise
    /// the user's own languages.
    fn engine() -> windows::core::Result<OcrEngine> {
        let langs = OcrEngine::AvailableRecognizerLanguages()?;
        for i in 0..langs.Size()? {
            let l: Language = langs.GetAt(i)?;
            if l.LanguageTag()?.to_string().starts_with("zh") {
                return OcrEngine::TryCreateFromLanguage(&l);
            }
        }
        OcrEngine::TryCreateFromUserProfileLanguages()
    }

    pub fn recognize(bgra: &[u8], width: u32, height: u32) -> (Vec<Line>, Option<String>) {
        unsafe {
            let _ = RoInitialize(RO_INIT_MULTITHREADED);
        }
        engine().and_then(|e| run(&e, bgra, width, height)).unwrap_or_default()
    }

    /// With the OCR language pack for `lang` ("ja", "ko"…), if Windows has one installed.
    pub fn recognize_in(lang: &str, bgra: &[u8], width: u32, height: u32) -> Option<Vec<Line>> {
        unsafe {
            let _ = RoInitialize(RO_INIT_MULTITHREADED);
        }
        let langs = OcrEngine::AvailableRecognizerLanguages().ok()?;
        let l = (0..langs.Size().ok()?).filter_map(|i| langs.GetAt(i).ok()).find(|l| l.LanguageTag().is_ok_and(|t| t.to_string().starts_with(lang)))?;
        let engine = OcrEngine::TryCreateFromLanguage(&l).ok()?;
        run(&engine, bgra, width, height).ok().map(|r| r.0)
    }

    fn run(engine: &OcrEngine, bgra: &[u8], width: u32, height: u32) -> windows::core::Result<(Vec<Line>, Option<String>)> {
        let language = engine.RecognizerLanguage()?.LanguageTag()?.to_string();
        // The engine takes at most MaxImageDimension (2600 today) per side: read big images in
        // overlapping tiles; the page drops the duplicates from the overlaps.
        let max = OcrEngine::MaxImageDimension()?.max(1000);
        let overlap = 240.min(max / 4);
        let step = max - overlap;
        let starts = |len: u32| -> Vec<u32> {
            if len <= max {
                return vec![0];
            }
            let mut v: Vec<u32> = (0..).map(|k| k * step).take_while(|&s| s + max < len).collect();
            v.push(len - max);
            v
        };
        let mut lines = Vec::new();
        for &ty in &starts(height) {
            for &tx in &starts(width) {
                let tw = max.min(width);
                let th = max.min(height);
                let mut tile = Vec::with_capacity((tw * th * 4) as usize);
                for row in ty..ty + th {
                    let a = ((row * width + tx) * 4) as usize;
                    tile.extend_from_slice(&bgra[a..a + (tw * 4) as usize]);
                }
                let writer = DataWriter::new()?;
                writer.WriteBytes(&tile)?;
                let bitmap = SoftwareBitmap::CreateCopyFromBuffer(&writer.DetachBuffer()?, BitmapPixelFormat::Bgra8, tw as i32, th as i32)?;
                let result = engine.RecognizeAsync(&bitmap)?.join()?;
                let found = result.Lines()?;
                for i in 0..found.Size()? {
                    let words = found.GetAt(i)?.Words()?;
                    let mut out = Vec::new();
                    for j in 0..words.Size()? {
                        let w = words.GetAt(j)?;
                        let r = w.BoundingRect()?;
                        out.push(Word {
                            text: w.Text()?.to_string(),
                            rect: Rect { x: r.X + tx as f32, y: r.Y + ty as f32, w: r.Width, h: r.Height },
                            space_before: None, confidence: None,
                        });
                    }
                    if !out.is_empty() {
                        lines.push(Line { words: out });
                    }
                }
            }
        }
        Ok((lines, Some(language)))
    }
}

#[cfg(not(windows))]
mod ocr {
    pub fn recognize(_: &[u8], _: u32, _: u32) -> (Vec<super::Line>, Option<String>) {
        (Vec::new(), None)
    }
}
