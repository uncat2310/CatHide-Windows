//! The screenshot stays in Rust. A hidden local WebView runs the same TypeScript rules
//! as the editor, receives only OCR output, and returns only boxes. No broadcast events.
use crate::detect::Detection;
use std::sync::{mpsc, Mutex};
use tauri::WebviewWindow;

pub struct Matches {
    pub boxes: Vec<[i32; 4]>,
    pub partial: bool,
}
type Response = Result<Matches, &'static str>;

struct Job {
    label: String,
    input: Option<mpsc::Receiver<Detection>>,
    output: mpsc::Sender<Response>,
}

static JOB: Mutex<Option<Job>> = Mutex::new(None);

#[tauri::command]
pub async fn quick_read(window: WebviewWindow) -> Result<Detection, ()> {
    let input = JOB.lock().unwrap().as_mut().filter(|j| j.label == window.label())
        .and_then(|j| j.input.take()).ok_or(())?;
    tauri::async_runtime::spawn_blocking(move || input.recv().map_err(|_| ())).await.map_err(|_| ())?
}

#[tauri::command]
pub fn quick_result(window: WebviewWindow, boxes: Option<Vec<[i32; 4]>>, partial: bool) {
    let mut job = JOB.lock().unwrap();
    if job.as_ref().is_some_and(|j| j.label == window.label() && j.input.is_none()) {
        if let Some(job) = job.take() {
            let _ = job.output.send(boxes.map(|boxes| Matches { boxes, partial }).ok_or("识别失败"));
        }
    }
}

#[cfg(windows)]
pub struct Scan {
    label: String,
    pub result: mpsc::Receiver<Response>,
}

#[cfg(windows)]
impl Drop for Scan {
    fn drop(&mut self) {
        clear(&self.label);
    }
}

#[cfg(windows)]
fn clear(label: &str) {
    let mut job = JOB.lock().unwrap();
    if job.as_ref().is_some_and(|j| j.label == label) {
        *job = None;
    }
}

#[cfg(windows)]
pub fn start(bgra: Vec<u8>, w: u32, h: u32, notify: impl FnOnce() + Send + 'static) -> Scan {
    use std::sync::atomic::{AtomicU64, Ordering};
    static NEXT: AtomicU64 = AtomicU64::new(1);
    let label = format!("quick-mask-{}", NEXT.fetch_add(1, Ordering::Relaxed));
    let (send, input) = mpsc::channel();
    let (output, receive) = mpsc::channel();
    let (tx, result) = mpsc::channel();
    *JOB.lock().unwrap() = Some(Job { label: label.clone(), input: Some(input), output });
    let scan = Scan { label: label.clone(), result };

    std::thread::spawn(move || {
        let _ = send.send(crate::detect::local(&bgra, w, h));
    });
    std::thread::spawn(move || {
        let worker = crate::APP.get().and_then(|app| {
            let mut builder = tauri::WebviewWindowBuilder::new(app, &label, tauri::WebviewUrl::App("index.html".into()));
            if let Some(args) = crate::browser_args(app) {
                builder = builder.additional_browser_args(&args);
            }
            builder.visible(false).focused(false).skip_taskbar(true).disable_drag_drop_handler().build().ok()
        });
        let response = match worker {
            Some(win) => {
                let result = receive.recv_timeout(std::time::Duration::from_secs(30)).unwrap_or(Err("识别中断或超时"));
                let _ = win.destroy();
                result
            }
            None => Err("本地识别未启动"),
        };
        clear(&label);
        if tx.send(response).is_ok() { notify(); }
    });
    scan
}
