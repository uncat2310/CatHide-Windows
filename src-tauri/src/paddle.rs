//! 增强识别: PaddleOCR PP-OCRv6 (det + rec, ONNX) for handwriting and hard text, run on this
//! computer through ONNX Runtime. The hash-verified release components are bundled for offline use.
//! Pre- and post-processing follow RapidOCR's defaults (DB detection, CTC recognition).

use crate::detect::{Line, Rect, Word};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

static DIR: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();
static READY: std::sync::OnceLock<bool> = std::sync::OnceLock::new();

pub fn init(folder: PathBuf) {
    let _ = DIR.set(folder);
    // Prepare in the background. Only the first reader waits if it races setup.
    std::thread::spawn(dir);
}

pub fn dir() -> Option<&'static Path> {
    let path = DIR.get()?.as_path();
    READY.get_or_init(|| prepare_files(path).is_ok()).then_some(path)
}

/// Both opt-in OCR tests run against the same local model set, in either order.
#[cfg(test)]
pub(crate) fn test_models() -> &'static Path {
    let folder = std::env::var_os("CATHIDE_OCR_DIR")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("LOCALAPPDATA").map(|p| PathBuf::from(p).join("com.local.cathide/ocr")))
        .expect("Set CATHIDE_OCR_DIR to the local OCR installation");
    assert!(folder.join("det.onnx").is_file(), "Set CATHIDE_OCR_DIR to the folder containing det.onnx");
    init(folder);
    dir().expect("Could not prepare the local OCR models")
}

const PACKED: [&[u8]; 4] = [
    include_bytes!("../ocr-assets/onnxruntime.dll.deflate"),
    include_bytes!("../ocr-assets/det.onnx.deflate"),
    include_bytes!("../ocr-assets/rec.onnx.deflate"),
    include_bytes!("../ocr-assets/ko.onnx.deflate"),
];

/// Check existing installations once per launch. Repair via a verified sibling file so a
/// crash or full disk cannot expose a partially extracted runtime to the next reader.
pub fn prepare_files(dir: &Path) -> std::io::Result<()> {
    use sha2::{Digest, Sha256};
    use std::io::{Error, Read};
    let manifest: [[&str; 3]; 4] = serde_json::from_str(include_str!("../ocr.json"))?;
    std::fs::create_dir_all(dir)?;
    let valid = |file: &Path, expected: &str| -> bool {
        let Ok(mut f) = std::fs::File::open(file) else { return false };
        let mut hash = Sha256::new();
        std::io::copy(&mut f, &mut hash).is_ok() && format!("{:x}", hash.finalize()) == expected
    };
    for ([name, _, sha], packed) in manifest.into_iter().zip(PACKED) {
        let path = dir.join(name);
        if valid(&path, sha) { continue; }
        let mut data = Vec::new();
        flate2::read::DeflateDecoder::new(packed).take(32 << 20).read_to_end(&mut data)?;
        if format!("{:x}", Sha256::digest(&data)) != sha {
            return Err(Error::other("识别组件校验失败"));
        }
        write_component(&path, &data)?;
    }
    for (name, bytes) in [
        ("QuickJS.txt", include_bytes!("../ocr-licenses/QuickJS.txt").as_slice()),
        ("rquickjs.txt", include_bytes!("../ocr-licenses/rquickjs.txt").as_slice()),
        ("NOTICE.txt", include_bytes!("../ocr-licenses/NOTICE.txt").as_slice()),
        ("Apache-2.0.txt", include_bytes!("../ocr-licenses/Apache-2.0.txt").as_slice()),
        ("LICENSE-onnxruntime.txt", include_bytes!("../ocr-licenses/LICENSE-onnxruntime.txt").as_slice()),
        ("ThirdPartyNotices-onnxruntime.txt", include_bytes!("../ocr-licenses/ThirdPartyNotices-onnxruntime.txt").as_slice()),
    ] {
        let path = dir.join(name);
        if std::fs::read(&path).as_deref().ok() != Some(bytes) {
            write_component(&path, bytes)?;
        }
    }
    Ok(())
}

fn write_component(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    use std::io::Write;
    let stamp = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_nanos();
    let part = path.with_added_extension(format!("{}-{stamp}.part", std::process::id()));
    let mut f = std::fs::File::create_new(&part)?;
    let result = f.write_all(bytes).and_then(|_| f.sync_all());
    drop(f);
    let result = result.and_then(|_| std::fs::rename(&part, path));
    if result.is_err() { let _ = std::fs::remove_file(part); }
    result
}

fn korean_installed(dir: &Path) -> bool {
    dir.join("ko.onnx").is_file()
}

// Engine

struct Engine {
    det: ort::session::Session,
    last_detection: Option<Detection>,
    rec: ort::session::Session,
    /// CTC classes: blank, the model's characters, space.
    chars: Vec<String>,
    /// The Korean recognizer and its classes, when installed.
    ko: Option<(ort::session::Session, Vec<String>)>,
    last_use: std::time::Instant,
}

static ENGINE: Mutex<Option<Engine>> = Mutex::new(None);
/// The ONNX Runtime environment: the DLL can only be loaded once per process.
static RUNTIME: Mutex<Option<ort::environment::Environment>> = Mutex::new(None);

fn load(dir: &Path) -> Result<Engine, String> {
    // Both sessions are needed on first use. Share the runtime, but let ORT
    // prepare their graphs concurrently without keeping a warm-up worker.
    let read = || reader(dir.join("rec.onnx"));
    let (det, (rec, chars)) = std::thread::scope(|scope| {
        let job = if std::thread::available_parallelism().is_ok_and(|n| n.get() >= 4) {
            std::thread::Builder::new().spawn_scoped(scope, read).ok()
        } else {
            None
        };
        let det = session(dir.join("det.onnx")).map_err(|e| format!("加载检测模型失败：{e}"))?;
        let rec = match job {
            Some(worker) => worker.join().map_err(|_| "加载识别模型失败")??,
            None => read()?,
        };
        Ok::<_, String>((det, rec))
    })?;
    Ok(Engine { det, last_detection: None, rec, chars, ko: None, last_use: std::time::Instant::now() })
}

fn session(path: PathBuf) -> Result<ort::session::Session, String> {
    let env = {
        let mut rt = RUNTIME.lock().unwrap();
        if rt.is_none() {
            let builder = ort::init_from(path.with_file_name("onnxruntime.dll")).map_err(|e| format!("无法加载识别运行库：{e}"))?;
            *rt = Some(builder.with_name("cathide").with_telemetry(false).build().map_err(|e| e.to_string())?);
        }
        rt.clone().unwrap()
    };
    // No memory arena and no memory pattern: what a reading needs is handed back when it is done,
    // instead of the process keeping its peak (hundreds of MB after one large picture).
    let build = || -> ort::Result<ort::session::Session> {
        let b = ort::session::Session::builder(&env)?;
        let b = b.with_execution_providers([ort::ep::CPU::default().with_arena_allocator(false).build()])?;
        let mut b = b.with_memory_pattern(false)?;
        // A few threads, not one per core: on CPUs with slow efficiency cores (Intel Core Ultra and
        // other hybrids) a run spread over every core waits for the slowest; measured on a Core
        // Ultra 5 338H, 4–6 threads read twice as fast as the default.
        // Do not compete with the editor or Windows OCR by spinning between model kernels.
        b = b.with_intra_threads(threads())?.with_intra_op_spinning(false)?;
        b.commit_from_file(path)
    };
    build().map_err(|e| e.to_string())
}

fn reader(path: PathBuf) -> Result<(ort::session::Session, Vec<String>), String> {
    let rec = session(path).map_err(|e| format!("加载识别模型失败：{e}"))?;
    let keys = rec.metadata().ok().and_then(|m| m.custom("character")).ok_or("识别模型缺少字符表")?;
    let mut chars = vec![String::new()];
    chars.extend(keys.lines().map(String::from));
    chars.push(" ".into());
    Ok((rec, chars))
}

/// Threads for one model run: half the logical processors, 2 to 6.
fn threads() -> usize {
    std::thread::available_parallelism().map_or(4, |n| n.get() / 2).clamp(2, 6)
}

/// Drop the loaded models (when unused for a while).
pub fn unload() {
    // Closing the editor should not block its UI thread on an unrelated screenshot.
    if let Ok(mut slot) = ENGINE.try_lock() {
        let old = slot.take();
        drop(slot);
        drop(old);
    }
}

/// Check the last use under the engine lock. A long inference or new request must
/// not race a separate timer's decision to unload and stall the next frame.
fn prepare<'a>(dir: &Path, bgra: &'a [u8], width: u32, height: u32) -> Result<(std::sync::MutexGuard<'static, Option<Engine>>, Image<'a>), String> {
    let img = Image::from_bgra(bgra, width as usize, height as usize)?;
    let mut guard = ENGINE.lock().unwrap();
    if guard.is_none() {
        *guard = Some(load(dir)?);
    }
    guard.as_mut().unwrap().last_use = std::time::Instant::now();
    crate::watch_idle_caches();
    Ok((guard, img))
}

pub(crate) fn unload_idle() -> Option<std::time::Instant> {
    // Only the cleanup thread waits for an in-flight inference.
    let mut slot = ENGINE.lock().ok()?;
    let deadline = slot.as_ref()?.last_use + crate::CACHE_LIFETIME;
    if deadline > std::time::Instant::now() { return Some(deadline); }
    let old = slot.take();
    drop(slot);
    drop(old);
    None
}

#[derive(PartialEq, Eq, Clone, Copy)]
struct ImageKey(usize, usize, [u8; 32]);

struct Detection {
    key: ImageKey,
    boxes: Vec<TextBox>,
    rows: Option<Vec<Line>>,
}

impl ImageKey {
    fn from_image(img: &Image) -> Option<Self> {
        use sha2::{Digest, Sha256};
        // Skip hashing long pages: the detector downsamples them anyway.
        (img.px.len() <= 24 << 20).then(|| Self(img.w, img.h, Sha256::digest(img.px).into()))
    }
}

impl Engine {
    /// The detector and reader share a single fingerprint. A change to
    /// dimensions or any pixel drops both geometry and recognized rows.
    fn locate(&mut self, img: &Image) -> Result<Vec<TextBox>, String> {
        let key = ImageKey::from_image(img);
        if let (Some(id), Some(last)) = (&key, &self.last_detection) {
            if &last.key == id {
                return Ok(last.boxes.clone());
            }
        }
        self.last_detection = None;
        let boxes = detect(&mut self.det, img).map_err(|e| format!("文字检测失败：{e}"))?;
        if boxes.len() <= 4096 {
            self.last_detection = key.map(|key| Detection { key, boxes: boxes.clone(), rows: None });
        }
        Ok(boxes)
    }
}

/// Text lines in a BGRA image (top row first), in image pixels.
pub fn recognize(dir: &Path, bgra: &[u8], width: u32, height: u32) -> Result<Vec<Line>, String> {
    let (mut guard, img) = prepare(dir, bgra, width, height)?;
    let engine = guard.as_mut().unwrap();
    let boxes = engine.locate(&img)?;
    read_detected(engine, &img, &boxes)
}

fn read_detected(engine: &mut Engine, img: &Image, boxes: &[TextBox]) -> Result<Vec<Line>, String> {
    let read = read_boxes(&mut engine.rec, &engine.chars, img, boxes).map_err(|e| format!("文字识别失败：{e}"))?;
    Ok(read.into_iter().flatten().filter(|(_, score)| *score >= TEXT_SCORE).map(|(l, _)| l).collect())
}

/// Where text is (detection only), as upright rectangles: for finding the rows to read, so a row
/// the main model can't read at all (Korean) still gets read by the model that can.
pub struct RowScan {
    pub rects: Vec<Rect>,
    pub original: Vec<TextBox>,
    pub cached: Option<Vec<Line>>,
    key: Option<ImageKey>,
}

impl RowScan {
    /// Only whole-row OCR is reusable here. Never reuse it as table-cell
    /// or privacy detection. Bound it to one small in-memory result and let
    /// the normal idle unload release it together with the model.
    pub fn remember(&self, lines: &[Line]) {
        let Some(key) = self.key else { return };
        if lines.is_empty() || lines.len() > 512 || lines.iter().map(|l| l.words.len()).sum::<usize>() > 4096 {
            return;
        }
        let Ok(mut guard) = ENGINE.lock() else { return };
        if let Some(last) = guard.as_mut().and_then(|e| e.last_detection.as_mut()) {
            if last.key == key {
                last.rows = Some(lines.to_vec());
            }
        }
    }
}

pub fn detect_rects(dir: &Path, bgra: &[u8], width: u32, height: u32) -> Result<RowScan, String> {
    let (mut guard, img) = prepare(dir, bgra, width, height)?;
    let engine = guard.as_mut().unwrap();
    let boxes = engine.locate(&img)?;
    let key = engine.last_detection.as_ref().map(|d| d.key);
    if let Some(rows) = engine.last_detection.as_ref().and_then(|d| d.rows.as_ref()) {
        return Ok(RowScan { rects: Vec::new(), original: Vec::new(), cached: Some(rows.clone()), key });
    }
    let rects = boxes
        .iter()
        .map(|b| {
            let corner = |cx: f32, cy: f32| (b.o.0 + cx * b.ax.0 + cy * b.ay.0, b.o.1 + cx * b.ax.1 + cy * b.ay.1);
            let pts = [corner(0.0, 0.0), corner(b.len_x, 0.0), corner(0.0, b.len_y), corner(b.len_x, b.len_y)];
            let (x0, y0) = pts.iter().fold((f32::MAX, f32::MAX), |a, p| (a.0.min(p.0), a.1.min(p.1)));
            let (x1, y1) = pts.iter().fold((f32::MIN, f32::MIN), |a, p| (a.0.max(p.0), a.1.max(p.1)));
            Rect { x: x0, y: y0, w: x1 - x0, h: y1 - y0 }
        })
        .collect();
    Ok(RowScan { rects, original: boxes, cached: None, key })
}

/// Row recognition sometimes fails on vertical or fragmented text. Keep the original
/// oriented boxes for the retry instead of running the identical detector twice.
pub fn retry_boxes(dir: &Path, bgra: &[u8], width: u32, height: u32, boxes: &[TextBox]) -> Result<Vec<Line>, String> {
    if boxes.is_empty() { return Ok(Vec::new()); }
    let (mut guard, img) = prepare(dir, bgra, width, height)?;
    read_detected(guard.as_mut().unwrap(), &img, boxes)
}

/// Reads the given upright rectangles, each as one line (no detection): used to read a whole
/// row again after detection split it into overlapping pieces.
pub fn recognize_rects(dir: &Path, bgra: &[u8], width: u32, height: u32, rects: &[Rect]) -> Result<Vec<Line>, String> {
    let mut out = read_rects(dir, bgra, width, height, rects, false)?;
    // Rows the main model isn't sure of: the Korean model reads them too, and wins where it reads
    // Hangul with more confidence (the main model doesn't know Hangul at all).
    let unsure: Vec<usize> = (0..rects.len()).filter(|&i| out[i].as_ref().is_none_or(|(_, s)| *s < 0.93)).collect();
    if !unsure.is_empty() && korean_installed(dir) {
        let picked: Vec<Rect> = unsure.iter().map(|&i| rects[i]).collect();
        if let Ok(ko) = read_rects(dir, bgra, width, height, &picked, true) {
            for (k, read) in ko.into_iter().enumerate() {
                let Some((line, score)) = read else { continue };
                let text: String = line.words.iter().map(|w| w.text.as_str()).collect();
                let hangul = text.chars().filter(|&c| matches!(c as u32, 0xAC00..=0xD7AF)).count();
                let letters = text.chars().filter(|c| c.is_alphanumeric()).count().max(1);
                let i = unsure[k];
                let better = out[i].as_ref().is_none_or(|(_, s)| score > *s);
                if hangul * 10 >= letters * 4 && score >= TEXT_SCORE && better {
                    out[i] = Some((line, score));
                }
            }
        }
    }
    Ok(out.into_iter().flatten().filter(|(_, score)| *score >= TEXT_SCORE).map(|(l, _)| l).collect())
}

/// Whether the Korean recognizer is there to be used.
pub fn reads_korean(dir: &Path) -> bool {
    korean_installed(dir)
}

/// Each rectangle read as one line with the main (or `korean`) model: None where nothing was
/// read, otherwise the line and its confidence. Korean when not installed: an error.
fn read_rects(dir: &Path, bgra: &[u8], width: u32, height: u32, rects: &[Rect], korean: bool) -> Result<Vec<Option<(Line, f32)>>, String> {
    let (mut guard, img) = prepare(dir, bgra, width, height)?;
    let engine = guard.as_mut().unwrap();
    let (w, h) = (width as f32, height as f32);
    let boxes: Vec<TextBox> = rects
        .iter()
        .map(|r| {
            // Rows are unions of detection boxes, which already leave room around the text.
            let (px, py) = (0.0, 0.0);
            let (x0, y0) = ((r.x - px).max(0.0), (r.y - py).max(0.0));
            let (x1, y1) = ((r.x + r.w + px).min(w), (r.y + r.h + py).min(h));
            TextBox { o: (x0, y0), ax: (1.0, 0.0), ay: (0.0, 1.0), len_x: (x1 - x0).max(1.0), len_y: (y1 - y0).max(1.0) }
        })
        .collect();
    let (rec, chars) = if korean {
        if engine.ko.is_none() {
            engine.ko = Some(reader(dir.join("ko.onnx"))?);
        }
        let (s, c) = engine.ko.as_mut().unwrap();
        (s, c.as_slice())
    } else {
        (&mut engine.rec, engine.chars.as_slice())
    };
    read_boxes(rec, chars, &img, &boxes).map_err(|e| format!("文字识别失败：{e}"))
}

// ---------------------------------------------------------------------------------------------
// A borrowed BGRA view avoids an entire conversion for every detection and recognition pass.
struct Image<'a> {
    w: usize,
    h: usize,
    px: &'a [u8],
}

impl<'a> Image<'a> {
    fn from_bgra(px: &'a [u8], w: usize, h: usize) -> Result<Self, String> {
        if w == 0 || h == 0 || w.checked_mul(h).and_then(|n| n.checked_mul(4)) != Some(px.len()) {
            return Err("识别图片尺寸无效".into());
        }
        Ok(Image { w, h, px })
    }

    /// Bilinear sample at (x, y) in pixel-centre coordinates, clamped at the edges.
    fn sample(&self, x: f32, y: f32) -> [f32; 3] {
        let x = x.clamp(0.0, (self.w - 1) as f32);
        let y = y.clamp(0.0, (self.h - 1) as f32);
        let (x0, y0) = (x.floor() as usize, y.floor() as usize);
        let (x1, y1) = ((x0 + 1).min(self.w - 1), (y0 + 1).min(self.h - 1));
        let (fx, fy) = (x - x0 as f32, y - y0 as f32);
        let at = |xx: usize, yy: usize, c: usize| self.px[(yy * self.w + xx) * 4 + c] as f32;
        let mut out = [0.0; 3];
        for (c, o) in out.iter_mut().enumerate() {
            let top = at(x0, y0, c) * (1.0 - fx) + at(x1, y0, c) * fx;
            let bottom = at(x0, y1, c) * (1.0 - fx) + at(x1, y1, c) * fx;
            *o = top * (1.0 - fy) + bottom * fy;
        }
        out
    }
}

/// Planar, normalised (v / 255 - 0.5) / 0.5 tensor data of a w × h resample of `img` where
/// `src(u, v)` gives the source point for target pixel (u, v); rows are `stride` wide.
fn fill(out: &mut [f32], stride: usize, rows: usize, w: usize, h: usize, src: impl Fn(f32, f32) -> (f32, f32), img: &Image) {
    let plane = stride * rows;
    for v in 0..h {
        for u in 0..w {
            let (sx, sy) = src(u as f32, v as f32);
            let p = img.sample(sx, sy);
            for c in 0..3 {
                out[c * plane + v * stride + u] = p[c] / 127.5 - 1.0;
            }
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Detection (DB)

/// A text box: origin corner, unit axes along and across the text (in image pixels) and the
/// box size along them.
#[derive(Clone, Copy)]
pub(crate) struct TextBox {
    o: (f32, f32),
    ax: (f32, f32),
    ay: (f32, f32),
    len_x: f32,
    len_y: f32,
}

const LIMIT_MIN_SIDE: f32 = 736.0;
const MAX_UPSCALE: f32 = 2.0;
const MAX_SIDE: f32 = 2000.0;
const THRESH: f32 = 0.3;
const BOX_THRESH: f32 = 0.5;
const UNCLIP: f32 = 1.6;

/// Separable coordinates, with exactly the same centre sampling and interpolation as Image::sample.
fn resize_detection(img: &Image, data: &mut [f32], dw: usize, dh: usize, kx: f32, ky: f32) {
    let axis = |i: usize, scale: f32, n: usize| {
        let v = ((i as f32 + 0.5) * scale - 0.5).clamp(0.0, (n - 1) as f32);
        let a = v as usize;
        (a, (a + 1).min(n - 1), v - a as f32)
    };
    let columns: Vec<_> = (0..dw).map(|x| axis(x, kx, img.w)).collect();
    let px = img.px.as_chunks::<4>().0;
    let (blue, rest) = data.split_at_mut(dw * dh);
    let (green, red) = rest.split_at_mut(dw * dh);
    for y in 0..dh {
        let (a, b, fy) = axis(y, ky, img.h);
        let top = &px[a * img.w..(a + 1) * img.w];
        let bottom = &px[b * img.w..(b + 1) * img.w];
        for (x, &(l, r, fx)) in columns.iter().enumerate() {
            let (tl, tr, bl, br) = (top[l], top[r], bottom[l], bottom[r]);
            let value = |c: usize| {
                let u = tl[c] as f32 * (1.0 - fx) + tr[c] as f32 * fx;
                let v = bl[c] as f32 * (1.0 - fx) + br[c] as f32 * fx;
                (u * (1.0 - fy) + v * fy) / 127.5 - 1.0
            };
            let i = y * dw + x;
            blue[i] = value(0);
            green[i] = value(1);
            red[i] = value(2);
        }
    }
}

fn detect(det: &mut ort::session::Session, img: &Image) -> ort::Result<Vec<TextBox>> {
    let (w, h) = (img.w as f32, img.h as f32);
    // RapidOCR: shrink to at most 2000 px, then grow the short side towards 736 — but at most
    // twice and not past 2000 px: a 150 px high strip grown to 736 is 5× as wide too, 24× the
    // pixels to look at, for text already big enough to find.
    let mut ratio = (MAX_SIDE / w.max(h)).min(1.0);
    if w.min(h) * ratio < LIMIT_MIN_SIDE {
        ratio = (LIMIT_MIN_SIDE / w.min(h)).min(MAX_UPSCALE).min(MAX_SIDE / w.max(h)).max(ratio);
    }
    let dw = (((w * ratio) / 32.0).round() as usize).max(1) * 32;
    let dh = (((h * ratio) / 32.0).round() as usize).max(1) * 32;
    let mut data = vec![0f32; 3 * dw * dh];
    let (kx, ky) = (w / dw as f32, h / dh as f32);
    resize_detection(img, &mut data, dw, dh, kx, ky);
    let input = ort::value::Tensor::from_array(([1usize, 3, dh, dw], data))?;
    let outputs = det.run(ort::inputs![input])?;
    let (_, prob) = outputs[0].try_extract_tensor::<f32>()?;

    // Binary map, dilated with a 2×2 kernel (as RapidOCR's use_dilation).
    let mut mask = vec![false; dw * dh];
    for y in 0..dh {
        for x in 0..dw {
            let on = |xx: usize, yy: usize| prob[yy * dw + xx] > THRESH;
            mask[y * dw + x] = on(x, y) || (x > 0 && on(x - 1, y)) || (y > 0 && on(x, y - 1)) || (x > 0 && y > 0 && on(x - 1, y - 1));
        }
    }

    let mut boxes = Vec::new();
    for points in components(&mut mask, dw, dh) {
        let Some(r) = min_area_rect(&points) else { continue };
        if r.len_x.min(r.len_y) < 3.0 {
            continue;
        }
        if mean_inside(prob, dw, dh, &r) < BOX_THRESH {
            continue;
        }
        let d = r.len_x * r.len_y * UNCLIP / (2.0 * (r.len_x + r.len_y));
        let grown = TextBox {
            o: (r.o.0 - d * r.ax.0 - d * r.ay.0, r.o.1 - d * r.ax.1 - d * r.ay.1),
            len_x: r.len_x + 2.0 * d,
            len_y: r.len_y + 2.0 * d,
            ..r
        };
        if grown.len_x.min(grown.len_y) < 5.0 {
            continue;
        }
        // Back to image pixels (the det map is a uniform resample: kx, ky per pixel).
        let s = |p: (f32, f32)| (p.0 * kx, p.1 * ky);
        let o = s(grown.o);
        let ex = s((grown.o.0 + grown.ax.0 * grown.len_x, grown.o.1 + grown.ax.1 * grown.len_x));
        let ey = s((grown.o.0 + grown.ay.0 * grown.len_y, grown.o.1 + grown.ay.1 * grown.len_y));
        let (lx, ly) = (dist(o, ex), dist(o, ey));
        if lx < 1.0 || ly < 1.0 {
            continue;
        }
        boxes.push(TextBox { o, ax: ((ex.0 - o.0) / lx, (ex.1 - o.1) / lx), ay: ((ey.0 - o.0) / ly, (ey.1 - o.1) / ly), len_x: lx, len_y: ly });
    }
    Ok(boxes)
}

fn dist(a: (f32, f32), b: (f32, f32)) -> f32 {
    (a.0 - b.0).hypot(a.1 - b.1)
}

/// 8-connected regions of the mask; each as its outline points (left and right end of every run).
fn components(mask: &mut [bool], w: usize, h: usize) -> Vec<Vec<(f32, f32)>> {
    let mut out = Vec::new();
    let mut stack = Vec::new();
    for start in 0..w * h {
        if !mask[start] {
            continue;
        }
        // Per-row min / max x of this region.
        let mut rows: std::collections::BTreeMap<usize, (usize, usize)> = Default::default();
        mask[start] = false;
        stack.push(start);
        while let Some(i) = stack.pop() {
            let (x, y) = (i % w, i / w);
            let e = rows.entry(y).or_insert((x, x));
            e.0 = e.0.min(x);
            e.1 = e.1.max(x);
            for dy in -1i32..=1 {
                for dx in -1i32..=1 {
                    let (nx, ny) = (x as i32 + dx, y as i32 + dy);
                    if nx < 0 || ny < 0 || nx >= w as i32 || ny >= h as i32 {
                        continue;
                    }
                    let j = ny as usize * w + nx as usize;
                    if mask[j] {
                        mask[j] = false;
                        stack.push(j);
                    }
                }
            }
        }
        if out.len() >= 1000 {
            break;
        }
        // Pixel squares' corners, so a one-pixel-high run still has an area.
        let mut pts = Vec::with_capacity(rows.len() * 4);
        for (y, (x0, x1)) in rows {
            let (y, x0, x1) = (y as f32, x0 as f32, x1 as f32 + 1.0);
            pts.extend([(x0, y), (x1, y), (x0, y + 1.0), (x1, y + 1.0)]);
        }
        out.push(pts);
    }
    out
}

/// Smallest rotated rectangle around the points (rotating calipers over the convex hull),
/// with its x axis along the longer side when the box is roughly horizontal.
fn min_area_rect(points: &[(f32, f32)]) -> Option<TextBox> {
    let hull = convex_hull(points);
    if hull.len() < 3 {
        return None;
    }
    let mut best: Option<(f32, TextBox)> = None;
    for i in 0..hull.len() {
        let (a, b) = (hull[i], hull[(i + 1) % hull.len()]);
        let len = dist(a, b);
        if len < 1e-6 {
            continue;
        }
        let ux = ((b.0 - a.0) / len, (b.1 - a.1) / len);
        let uy = (-ux.1, ux.0);
        let (mut u0, mut u1, mut v0, mut v1) = (f32::MAX, f32::MIN, f32::MAX, f32::MIN);
        for p in &hull {
            let u = p.0 * ux.0 + p.1 * ux.1;
            let v = p.0 * uy.0 + p.1 * uy.1;
            u0 = u0.min(u);
            u1 = u1.max(u);
            v0 = v0.min(v);
            v1 = v1.max(v);
        }
        let area = (u1 - u0) * (v1 - v0);
        if best.as_ref().is_none_or(|(a, _)| area < *a) {
            let o = (u0 * ux.0 + v0 * uy.0, u0 * ux.1 + v0 * uy.1);
            best = Some((area, TextBox { o, ax: ux, ay: uy, len_x: u1 - u0, len_y: v1 - v0 }));
        }
    }
    best.map(|(_, r)| upright(r))
}

/// Same rectangle, described from its top-left corner with x pointing right (or down the
/// page for a tall box), so text reads along +x.
fn upright(r: TextBox) -> TextBox {
    let corners = [
        r.o,
        (r.o.0 + r.ax.0 * r.len_x, r.o.1 + r.ax.1 * r.len_x),
        (r.o.0 + r.ax.0 * r.len_x + r.ay.0 * r.len_y, r.o.1 + r.ax.1 * r.len_x + r.ay.1 * r.len_y),
        (r.o.0 + r.ay.0 * r.len_y, r.o.1 + r.ay.1 * r.len_y),
    ];
    // Top-left: smallest x + y; its neighbours decide which side runs "right".
    let tl = (0..4).min_by(|&a, &b| (corners[a].0 + corners[a].1).total_cmp(&(corners[b].0 + corners[b].1))).unwrap();
    let n1 = corners[(tl + 1) % 4];
    let n2 = corners[(tl + 3) % 4];
    let c = corners[tl];
    // The neighbour further right (larger x - y) is the end of the top edge.
    let (right, down) = if n1.0 - n1.1 > n2.0 - n2.1 { (n1, n2) } else { (n2, n1) };
    let (lx, ly) = (dist(c, right), dist(c, down));
    TextBox { o: c, ax: ((right.0 - c.0) / lx, (right.1 - c.1) / lx), ay: ((down.0 - c.0) / ly, (down.1 - c.1) / ly), len_x: lx, len_y: ly }
}

fn convex_hull(points: &[(f32, f32)]) -> Vec<(f32, f32)> {
    let mut p: Vec<(f32, f32)> = points.to_vec();
    p.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.total_cmp(&b.1)));
    p.dedup();
    if p.len() < 3 {
        return p;
    }
    let cross = |o: (f32, f32), a: (f32, f32), b: (f32, f32)| (a.0 - o.0) * (b.1 - o.1) - (a.1 - o.1) * (b.0 - o.0);
    let mut hull: Vec<(f32, f32)> = Vec::with_capacity(p.len() * 2);
    for pass in 0..2 {
        let start = hull.len();
        let iter: Box<dyn Iterator<Item = &(f32, f32)>> = if pass == 0 { Box::new(p.iter()) } else { Box::new(p.iter().rev()) };
        for &q in iter {
            while hull.len() >= start + 2 && cross(hull[hull.len() - 2], hull[hull.len() - 1], q) <= 0.0 {
                hull.pop();
            }
            hull.push(q);
        }
        hull.pop();
    }
    hull
}

/// Mean probability inside the rotated box ("fast" box score).
fn mean_inside(prob: &[f32], w: usize, h: usize, r: &TextBox) -> f32 {
    let xs = [r.o.0, r.o.0 + r.ax.0 * r.len_x, r.o.0 + r.ay.0 * r.len_y, r.o.0 + r.ax.0 * r.len_x + r.ay.0 * r.len_y];
    let ys = [r.o.1, r.o.1 + r.ax.1 * r.len_x, r.o.1 + r.ay.1 * r.len_y, r.o.1 + r.ax.1 * r.len_x + r.ay.1 * r.len_y];
    let x0 = xs.iter().cloned().fold(f32::MAX, f32::min).floor().max(0.0) as usize;
    let x1 = (xs.iter().cloned().fold(f32::MIN, f32::max).ceil() as usize).min(w - 1);
    let y0 = ys.iter().cloned().fold(f32::MAX, f32::min).floor().max(0.0) as usize;
    let y1 = (ys.iter().cloned().fold(f32::MIN, f32::max).ceil() as usize).min(h - 1);
    let (mut sum, mut n) = (0.0f32, 0u32);
    for y in y0..=y1 {
        for x in x0..=x1 {
            let (px, py) = (x as f32 + 0.5 - r.o.0, y as f32 + 0.5 - r.o.1);
            let u = px * r.ax.0 + py * r.ax.1;
            let v = px * r.ay.0 + py * r.ay.1;
            if u >= 0.0 && u <= r.len_x && v >= 0.0 && v <= r.len_y {
                sum += prob[y * w + x];
                n += 1;
            }
        }
    }
    if n == 0 { 0.0 } else { sum / n as f32 }
}

// ---------------------------------------------------------------------------------------------
// Recognition (CTC)

const REC_H: usize = 48;
const REC_MIN_W: usize = 320;
const BATCH: usize = 6;
const TEXT_SCORE: f32 = 0.5;

/// A line as the recogniser sees it: tall boxes (vertical text) are turned to read left to right.
fn reading_frame(b: &TextBox) -> TextBox {
    if b.len_y / b.len_x >= 1.5 {
        // Rotate 90° counter-clockwise (like np.rot90): new x runs down the old box from its
        // top-right corner, new y runs back along the old x.
        TextBox {
            o: (b.o.0 + b.ax.0 * b.len_x, b.o.1 + b.ax.1 * b.len_x),
            ax: b.ay,
            ay: (-b.ax.0, -b.ax.1),
            len_x: b.len_y,
            len_y: b.len_x,
        }
    } else {
        *b
    }
}

// The recognizer returns one full alphabet of scores for each step of
// every padded line. Bound the combined input width before allocating.
const BATCH_WIDTH: usize = 6144;
const CORE_WIDTH: usize = 3072;
const CONTEXT: usize = 160;

fn recognition_batch(frames: &[TextBox], order: &[usize]) -> (usize, usize) {
    let (mut count, mut width) = (0, REC_MIN_W);
    for &i in order.iter().take(BATCH) {
        let f = frames[i];
        let next = width.max((REC_H as f32 * (f.len_x / f.len_y)) as usize);
        // Keep a lone heading from more than doubling every shorter row.
        if count > 0 && ((count + 1) * next > BATCH_WIDTH || next > width * 2) { break; }
        width = next;
        count += 1;
    }
    // For a very wide word line, align the windows to the same feature grid.
    if width > BATCH_WIDTH { width = width.next_multiple_of(32); }
    (count, width)
}

// Test a whole group against the current score before locating a winner.
// Strict comparisons keep the first index on ties, including CTC blanks.
fn best_class(row: &[f32]) -> (usize, f32) {
    let (groups, tail) = row.as_chunks::<16>();
    let mut best = (0, f32::MIN);
    for (k, group) in groups.iter().enumerate() {
        let mut higher = false;
        for &score in group { higher |= score > best.1; }
        if higher {
            for (i, &score) in group.iter().enumerate() {
                if score > best.1 { best = (k * 16 + i, score); }
            }
        }
    }
    for (i, &score) in tail.iter().enumerate() {
        if score > best.1 { best = (groups.len() * 16 + i, score); }
    }
    best
}

// (input start, input width, owned steps in input pixels). Extend a
// narrow last window into the preceding context to meet the model minimum.
fn recognition_windows(width: usize) -> impl Iterator<Item = (usize, usize, std::ops::Range<usize>)> {
    let core = if width > BATCH_WIDTH { CORE_WIDTH } else { width };
    (0..width).step_by(core).map(move |start| {
        let end = (start + core).min(width);
        let offset = start.saturating_sub(CONTEXT).min(width - REC_MIN_W);
        (offset, (end + CONTEXT).min(width) - offset, start - offset..end - offset)
    })
}

/// Each window includes neighboring glyphs, but contributes only its own
/// steps. Decode once across the whole row, including runs crossing a cut.
fn classify_rows(rec: &mut ort::session::Session, img: &Image, frames: &[TextBox],
                 batch: &[usize], width: usize, widths: &[usize]) -> ort::Result<Vec<Vec<(usize, f32)>>> {
    let mut winners = vec![Vec::new(); batch.len()];
    for (offset, stride, keep) in recognition_windows(width) {
        let plane = 3 * REC_H * stride;
        let mut data = vec![0f32; batch.len() * plane];
        for (k, &i) in batch.iter().enumerate() {
            let f = frames[i];
            let (kx, ky) = (f.len_x / widths[k] as f32, f.len_y / REC_H as f32);
            let cols = widths[k].saturating_sub(offset).min(stride);
            fill(&mut data[k * plane..(k + 1) * plane], stride, REC_H, cols, REC_H, |u, v| {
                let (cx, cy) = ((u + offset as f32 + 0.5) * kx, (v + 0.5) * ky);
                (f.o.0 + cx * f.ax.0 + cy * f.ay.0 - 0.5, f.o.1 + cx * f.ax.1 + cy * f.ay.1 - 0.5)
            }, img);
        }
        let input = ort::value::Tensor::from_array(([batch.len(), 3, REC_H, stride], data))?;
        let outputs = rec.run(ort::inputs![input])?;
        let (shape, probs) = outputs[0].try_extract_tensor::<f32>()?;
        let (steps, classes) = (shape[1] as usize, shape[2] as usize);
        let first = keep.start * steps / stride;
        let last = keep.end * steps / stride;
        for (k, line) in winners.iter_mut().enumerate() {
            let scores = &probs[(k * steps + first) * classes..(k * steps + last) * classes];
            line.extend(scores.chunks_exact(classes).map(best_class));
        }
    }
    Ok(winners)
}

/// Each box read as one line, in the order given: the line and its confidence, None where
/// nothing was read.
fn read_boxes(rec: &mut ort::session::Session, chars: &[String], img: &Image, boxes: &[TextBox]) -> ort::Result<Vec<Option<(Line, f32)>>> {
    let frames: Vec<TextBox> = boxes.iter().map(reading_frame).collect();
    let mut order: Vec<usize> = (0..frames.len()).collect();
    order.sort_by(|&a, &b| (frames[a].len_x / frames[a].len_y).total_cmp(&(frames[b].len_x / frames[b].len_y)));
    let mut lines: Vec<Option<(Line, f32)>> = (0..frames.len()).map(|_| None).collect();
    let mut pending = order.as_slice();
    while !pending.is_empty() {
        let (count, width) = recognition_batch(&frames, pending);
        let (batch, rest) = pending.split_at(count);
        pending = rest;
        let widths: Vec<_> = batch.iter().map(|&i| {
            let f = frames[i];
            ((REC_H as f32 * f.len_x / f.len_y).ceil() as usize).clamp(1, width)
        }).collect();
        let predictions = classify_rows(rec, img, &frames, batch, width, &widths)?;
        for (k, &i) in batch.iter().enumerate() {
            let f = frames[i];
            let steps = predictions[k].len();
            let mut picked = Vec::new();
            let mut prev = 0;
            for (t, &(best, p)) in predictions[k].iter().enumerate() {
                if best != 0 && best != prev {
                    picked.push((t, best, p));
                }
                prev = best;
            }
            if picked.is_empty() {
                continue;
            }
            let score = picked.iter().map(|p| p.2).sum::<f32>() / picked.len() as f32;
            // Each step covers width / steps input pixels; map to the box's x axis.
            let step_px = width as f32 / steps as f32 * (f.len_x / widths[k] as f32);
            let mut words = Vec::new();
            // Spaces are characters of their own here: note them for the next character (text
            // for 识别文字 / 翻译 keeps them), but give them no box.
            let mut space = false;
            for (j, &(t, class, prob)) in picked.iter().enumerate() {
                let text = chars.get(class).cloned().unwrap_or_default();
                if text.trim().is_empty() {
                    space = true;
                    continue;
                }
                let space_before = Some(std::mem::take(&mut space) && !words.is_empty());
                // Halfway to the neighbours, but no further than a character's width: a wide gap
                // stays a gap (items apart on one line are told apart by it).
                let reach = 2.5;
                let start = if j == 0 { (t as f32 - 0.5).max(0.0) } else { ((picked[j - 1].0 + t) as f32 / 2.0 + 0.5).max(t as f32 - reach) };
                let end = picked.get(j + 1).map(|n| ((t + n.0) as f32 / 2.0 + 0.5).min(t as f32 + reach + 1.0)).unwrap_or(t as f32 + 1.5);
                let (x0, x1) = ((start * step_px).max(0.0), (end * step_px).min(f.len_x));
                let corner = |cx: f32, cy: f32| (f.o.0 + cx * f.ax.0 + cy * f.ay.0, f.o.1 + cx * f.ax.1 + cy * f.ay.1);
                let pts = [corner(x0, 0.0), corner(x1, 0.0), corner(x0, f.len_y), corner(x1, f.len_y)];
                let (mut l, mut t0, mut r, mut b) = (f32::MAX, f32::MAX, f32::MIN, f32::MIN);
                for p in pts {
                    l = l.min(p.0);
                    t0 = t0.min(p.1);
                    r = r.max(p.0);
                    b = b.max(p.1);
                }
                words.push(Word { text, rect: Rect { x: l, y: t0, w: r - l, h: b - t0 }, space_before, confidence: Some((prob * 100.0).round() as u8) });
            }
            if !words.is_empty() {
                lines[i] = Some((Line { words }, score));
            }
        }
    }
    Ok(lines)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recognition_preserves_normal_batches_and_bounds_extreme_aspect_ratios() {
        let frame = |len_x| TextBox { len_x, len_y: 48.0, o: (0., 0.), ax: (1., 0.), ay: (0., 1.) };
        let mut boxes = [frame(130.); 6];
        let order = [0, 1, 2, 3, 4, 5];
        assert_eq!(recognition_batch(&boxes, &order), (6, REC_MIN_W));
        boxes[5] = frame(600.);
        assert_eq!(recognition_batch(&boxes, &order), (6, 600));
        boxes[5] = frame(960.);
        assert_eq!(recognition_batch(&boxes, &order), (5, REC_MIN_W));
        assert_eq!(recognition_batch(&[frame(1360.); 6], &order), (4, 1360));
        boxes[5] = frame(2720.);
        assert_eq!(recognition_batch(&boxes, &order), (5, REC_MIN_W));
        assert_eq!(recognition_batch(&boxes, &order[5..]), (1, 2720));
        boxes[5] = frame(96_000.);
        assert_eq!(recognition_batch(&boxes, &order[5..]), (1, 96_000));
    }

    #[test]
    fn recognition_windows_cover_every_step_once_including_a_narrow_tail() {
        for width in [320, 601, 6144, 6176, 9280, 12_096, 96_000] {
            let mut covered = 0;
            for (offset, input, keep) in recognition_windows(width) {
                assert!((REC_MIN_W..=BATCH_WIDTH).contains(&input));
                assert_eq!(covered, offset + keep.start);
                assert!(keep.end <= input && offset + input <= width);
                if width > BATCH_WIDTH {
                    assert_eq!((input % 32, offset % 32, keep.len() % 32), (0, 0, 0));
                }
                covered += keep.len();
            }
            assert_eq!(width, covered);
        }
    }

    #[test]
    fn class_selection_matches_serial_indices_scores_and_ties() {
        for size in [1, 15, 16, 17, 32, 33, 11947, 18710] {
            let mut scores: Vec<f32> = (0..size).map(|i| ((i * 73 + 5) % 139) as f32).collect();
            for i in [0, size / 2, size - 1] {
                scores[i] = 200.;
                let expected = scores.iter().enumerate().fold((0, f32::MIN), |acc, (j, &v)| if v > acc.1 { (j, v) } else { acc });
                assert_eq!(best_class(&scores), expected);
                scores[i] = f32::NAN;
            }
            scores.fill(1.);
            assert_eq!(best_class(&scores), (0, 1.));
            if size > 16 {
                scores[15] = 2.;
                scores[16] = 2.;
                assert_eq!(best_class(&scores), (15, 2.));
            }
        }
    }

    #[test]
    fn detection_identity_includes_shape_and_every_pixel() {
        let mut px = [255; 4 * 40 * 20];
        let key = |buf: &[u8], w, h| ImageKey::from_image(&Image::from_bgra(buf, w, h).unwrap()).unwrap();
        let first = key(&px, 40, 20);
        assert!(first == key(&px, 40, 20));
        assert!(first != key(&px, 20, 40));
        px[4 * 40 * 20 - 4] = 13;
        assert!(first != key(&px, 40, 20));
    }

    #[test]
    fn detector_sampling_matches_reference_including_edges() {
        for (w, h, dw, dh) in [(1, 1, 32, 32), (23, 17, 64, 32), (197, 243, 96, 128)] {
            let raw: Vec<_> = (0..4 * w * h).map(|n| (n * 83 + n / 113) as u8).collect();
            let img = Image::from_bgra(&raw, w, h).unwrap();
            assert_eq!(raw.as_ptr(), img.px.as_ptr());
            let (kx, ky) = (w as f32 / dw as f32, h as f32 / dh as f32);
            let mut reference = vec![0.0; dw * dh * 3];
            let mut actual = reference.clone();
            fill(&mut reference, dw, dh, dw, dh, |u, v| ((u + 0.5) * kx - 0.5, (v + 0.5) * ky - 0.5), &img);
            resize_detection(&img, &mut actual, dw, dh, kx, ky);
            assert!(reference == actual);
        }
        assert!(Image::from_bgra(&[], 0, 0).is_err());
        assert!(Image::from_bgra(&[0; 3], 1, 1).is_err());
    }

    #[test]
    fn offline_setup_reuses_valid_files_and_repairs_same_size_corruption() {
        use std::io::Write;
        let dir = std::env::temp_dir().join(format!("cathide-ocr-fixture-{}-{:?}", std::process::id(), std::thread::current().id()));
        std::fs::create_dir(&dir).unwrap();
        prepare_files(&dir).unwrap();
        let runtime = dir.join("onnxruntime.dll");
        let before = runtime.metadata().unwrap().modified().unwrap();
        let model = dir.join("det.onnx");
        let bytes = std::fs::read(&model).unwrap();
        std::fs::OpenOptions::new().write(true).open(&model).unwrap().write_all(&[bytes[0] ^ 1]).unwrap();
        prepare_files(&dir).unwrap();
        assert_eq!(runtime.metadata().unwrap().modified().unwrap(), before);
        assert!(std::fs::read(&model).unwrap() == bytes);
        std::fs::remove_dir_all(dir).unwrap();
    }
}
