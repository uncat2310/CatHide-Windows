//! Match the same TypeScript rules as the editor without starting a hidden WebView.
//! Only the bundled code is executable. OCR content is passed as a string argument.
use crate::detect::Detection;
use rquickjs::{Context, Function, Runtime};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc};
use std::time::{Duration, Instant};

pub struct Matches {
    pub boxes: Vec<[i32; 4]>,
    pub partial: bool,
}

type Response = Result<Matches, &'static str>;

pub struct Scan {
    cancel: Arc<AtomicBool>,
    pub result: mpsc::Receiver<Response>,
}

impl Drop for Scan {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Relaxed);
    }
}

fn classify(data: &Detection, cancel: Arc<AtomicBool>) -> Response {
    const FAILED: &str = "本地打码规则执行失败";
    let rt = Runtime::new().map_err(|_| FAILED)?;
    rt.set_memory_limit(64 << 20);
    let start = Instant::now();
    rt.set_interrupt_handler(Some(Box::new(move || cancel.load(Ordering::Relaxed) || start.elapsed() > Duration::from_secs(5))));
    let ctx = Context::full(&rt).map_err(|_| FAILED)?;
    let input = serde_json::to_string(data).map_err(|_| FAILED)?;
    let output: String = ctx.with(|ctx| {
        let run: Function = ctx.eval(include_str!(concat!(env!("OUT_DIR"), "/rules.js")))?;
        run.call((input,))
    }).map_err(|_| FAILED)?;
    let boxes = serde_json::from_str(&output).map_err(|_| FAILED)?;
    let partial = data.enhanced_error.is_some() || (data.language.is_none() && data.lines.is_empty());
    Ok(Matches { boxes, partial })
}

pub fn start(bgra: Vec<u8>, w: u32, h: u32, notify: impl FnOnce() + Send + 'static) -> Scan {
    let (tx, result) = mpsc::channel();
    let cancel = Arc::new(AtomicBool::new(false));
    let scan = Scan { cancel: cancel.clone(), result };
    std::thread::spawn(move || {
        let response = std::panic::catch_unwind(|| {
            let data = crate::detect::local(&bgra, w, h);
            drop(bgra);
            if cancel.load(Ordering::Relaxed) { return Err("已取消"); }
            classify(&data, cancel)
        }).unwrap_or(Err("识别失败"));
        if tx.send(response).is_ok() { notify(); }
    });
    scan
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::detect::{Code, Line, Rect, Word};

    /// Real Windows OCR + local ONNX + bundled rules. All images are synthetic.
    /// Run with cargo test --release --lib local_ocr_benchmark -- --ignored --nocapture.
    #[test]
    #[ignore = "hardware benchmark using the installed OCR language packs"]
    fn local_ocr_benchmark() {
        let dir = std::env::var_os("CATHIDE_OCR_DIR").map(std::path::PathBuf::from)
            .or_else(|| std::env::var_os("LOCALAPPDATA").map(|p| std::path::PathBuf::from(p).join("com.local.cathide/ocr")))
            .expect("set CATHIDE_OCR_DIR to a verified local installation");
        assert!(dir.join("det.onnx").is_file(), "provide a local OCR model directory");
        crate::paddle::init(dir);
        assert!(crate::paddle::dir().is_some());
        let pictures = ["light", "dark", "kai", "small"].map(|name| {
            let file = format!("../tests/ocr/{name}.png");
            let mut img = image::open(file).unwrap().into_rgba8();
            assert_eq!(img.dimensions(), (760, 330));
            crate::swap_rb(&mut img);
            img.into_raw()
        });
        let mut times = Vec::new();
        let mut ocr = Vec::new();
        let mut masks = Vec::new();
        for pass in 0..3 {
            for (i, pixels) in pictures.iter().enumerate() {
                let start = Instant::now();
                let job = super::start(pixels.clone(), 760, 330, || {});
                let result = job.result.recv_timeout(Duration::from_secs(30)).unwrap().unwrap();
                times.push(start.elapsed().as_micros());
                assert!(!result.partial);
                assert!(result.boxes.len() >= if i == 0 { 6 } else { 5 });
                let start = Instant::now();
                let read = crate::detect::local(pixels, 760, 330);
                ocr.push(start.elapsed().as_micros());
                assert!(read.enhanced_error.is_none());
                assert_eq!(result.boxes, classify(&read, Arc::new(AtomicBool::new(false))).unwrap().boxes);
                if pass == 0 { masks.push(result.boxes); } else { assert_eq!(masks[i], result.boxes); }
            }
        }
        println!("mask rectangles {masks:?}");
        println!("quick microseconds {times:?}");
        println!("local microseconds {ocr:?}");
        let sample = &pictures[0];
        let start = Instant::now();
        let (text, codes) = std::thread::scope(|scope| {
            let qr = scope.spawn(|| crate::detect::code_texts(sample, 760, 330));
            let text = crate::detect::read_text(sample, 760, 330, crate::paddle::dir());
            (text, qr.join().unwrap())
        });
        println!("text and QR {:?}", start.elapsed());
        let digits: String = text.chars().filter(char::is_ascii_digit).collect();
        assert!(digits.contains("13800138000"));
        assert!(!codes.is_empty());
        let blank = vec![255; 760 * 330 * 4];
        let start = Instant::now();
        assert!(crate::detect::read_text(&blank, 760, 330, crate::paddle::dir()).is_empty());
        println!("blank {:?}", start.elapsed());
        let scan = super::start(blank, 760, 330, || {});
        assert!(scan.result.recv_timeout(Duration::from_secs(30)).unwrap().unwrap().boxes.is_empty());
    }

    #[test]
    fn embedded_rules_cover_codes_and_text_and_treat_ocr_as_data() {
        let rect = Rect { x: 24.5, y: 10.0, w: 140.0, h: 20.0 };
        let mut data = Detection {
            codes: vec![Code { kind: "qr", rect: Rect { y: 100.0, ..rect } }],
            lines: vec![Line { words: vec![Word { text: "13800138000".into(), rect, space_before: None, confidence: None }] }],
            language: None, enhanced_error: None,
        };
        let run = |data: &Detection| classify(data, Arc::new(AtomicBool::new(false))).unwrap().boxes;
        assert_eq!(run(&data), [[16, 6, 173, 34], [21, 97, 168, 123]]);
        data.lines[0].words[0].text = r#""); throw Error("bad"); //"#.into();
        assert_eq!(run(&data), [[21, 97, 168, 123]]);
    }
}
