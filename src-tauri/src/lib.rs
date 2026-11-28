use std::path::{Path, PathBuf};
use tauri::ipc::{InvokeBody, Request, Response};
use tauri::{AppHandle, Emitter, Manager};

pub mod detect;
#[cfg(windows)]
pub mod paddle;
pub mod pdf;

const IMAGE_EXTENSIONS: [&str; 8] = ["png", "jpg", "jpeg", "webp", "gif", "bmp", "tif", "tiff"];

fn is_pdf(path: &Path) -> bool {
    path.extension().and_then(|e| e.to_str()).is_some_and(|e| e.eq_ignore_ascii_case("pdf"))
}

fn is_image(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .map(|e| IMAGE_EXTENSIONS.contains(&e.to_ascii_lowercase().as_str()))
        .unwrap_or(false)
}

/// Reads an image file chosen by the user (open dialog or drag-and-drop) and
/// returns the raw bytes; the WebView decodes them with createImageBitmap.
/// Only image extensions are accepted, so the page can't use this to read arbitrary files.
#[tauri::command]
fn read_image(path: String) -> Result<Response, String> {
    let p = Path::new(&path);
    if !is_image(p) {
        return Err(format!("不支持的文件格式：{}", p.display()));
    }
    std::fs::read(p)
        .map(Response::new)
        .map_err(|e| format!("读取 {} 失败：{e}", p.display()))
}

/// Expands dropped folders into the image and PDF files directly inside them, sorted by name.
#[tauri::command]
fn expand_image_paths(paths: Vec<String>) -> Vec<String> {
    let mut out = Vec::new();
    for raw in paths {
        let p = Path::new(&raw);
        if p.is_dir() {
            if let Ok(entries) = std::fs::read_dir(p) {
                let mut files: Vec<String> = entries
                    .filter_map(|e| e.ok())
                    .map(|e| e.path())
                    .filter(|f| f.is_file() && (is_image(f) || is_pdf(f)))
                    .filter_map(|f| f.to_str().map(String::from))
                    .collect();
                files.sort();
                out.extend(files);
            }
        } else if is_image(p) || is_pdf(p) {
            out.push(raw);
        }
    }
    out
}

fn percent_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' && i + 2 < b.len() {
            if let Ok(v) = u8::from_str_radix(&s[i + 1..i + 3], 16) {
                out.push(v);
                i += 3;
                continue;
            }
        }
        out.push(b[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Writes an exported image. The bytes arrive as the raw request body, the destination (chosen by
/// the user in a save dialog or folder picker) as a percent-encoded `x-path` header.
#[tauri::command]
fn write_file(request: Request) -> Result<(), String> {
    let raw = request
        .headers()
        .get("x-path")
        .and_then(|v| v.to_str().ok())
        .ok_or("缺少保存路径")?;
    let path = PathBuf::from(percent_decode(raw));
    if !is_image(&path) {
        return Err(format!("只能保存为图片文件：{}", path.display()));
    }
    let InvokeBody::Raw(bytes) = request.body() else {
        return Err("导出数据格式不对".into());
    };
    std::fs::write(&path, bytes).map_err(|e| format!("写入 {} 失败：{e}", path.display()))
}

/// `dir/base.ext`, or `dir/base-2.ext`, `-3`… when that name is taken (batch export never overwrites).
#[tauri::command]
fn unique_path(dir: String, base: String, ext: String) -> String {
    let dir = Path::new(&dir);
    let mut candidate = dir.join(format!("{base}.{ext}"));
    let mut n = 2;
    while candidate.exists() {
        candidate = dir.join(format!("{base}-{n}.{ext}"));
        n += 1;
    }
    candidate.to_string_lossy().into_owned()
}

/// Text and QR codes / barcodes in an image, for "自动识别". The page sends the pixels as the raw
/// body (RGBA, top row first) with `x-width` / `x-height` headers; nothing leaves this computer.
#[tauri::command]
async fn detect_image(app: AppHandle, request: Request<'_>) -> Result<detect::Detection, String> {
    let dim = |name: &str| -> Result<u32, String> {
        request.headers().get(name).and_then(|v| v.to_str().ok()).and_then(|v| v.parse().ok()).ok_or_else(|| format!("缺少 {name}"))
    };
    let (w, h) = (dim("x-width")?, dim("x-height")?);
    let InvokeBody::Raw(rgba) = request.body() else {
        return Err("图片数据格式不对".into());
    };
    if rgba.len() != (w as usize) * (h as usize) * 4 {
        return Err("图片尺寸和数据不符".into());
    }
    let mut bgra = rgba.clone();
    bgra.as_chunks_mut::<4>().0.iter_mut().for_each(|p| p.swap(0, 2));
    let enhanced = request.headers().get("x-enhanced").is_some_and(|v| v == "1").then(|| addon_dir(&app)).flatten();
    tauri::async_runtime::spawn_blocking(move || detect::detect(&bgra, w, h, enhanced.as_deref())).await.map_err(|e| e.to_string())
}

/// Where the 增强识别 add-on lives (in the app's local data folder).
fn addon_dir(app: &AppHandle) -> Option<PathBuf> {
    app.path().app_local_data_dir().ok().map(|d| d.join("ocr"))
}

#[derive(serde::Serialize)]
struct AddonStatus {
    installed: bool,
    /// Download size in bytes.
    size: u64,
}

#[tauri::command]
fn enhanced_ocr_status(app: AppHandle) -> AddonStatus {
    #[cfg(windows)]
    {
        let installed = addon_dir(&app).is_some_and(|d| paddle::installed(&d) && !d.join("remove-on-start").exists());
        AddonStatus { installed, size: paddle::total_size() }
    }
    #[cfg(not(windows))]
    {
        let _ = app;
        AddonStatus { installed: false, size: 0 }
    }
}

/// Download the add-on; "enhanced-progress" events carry [done, total] bytes.
#[tauri::command]
async fn enhanced_ocr_install(app: AppHandle) -> Result<(), String> {
    #[cfg(windows)]
    {
        let dir = addon_dir(&app).ok_or("找不到应用数据文件夹")?;
        let _ = std::fs::remove_file(dir.join("remove-on-start"));
        // A thread of its own: a pooled thread may already be a single-threaded COM apartment,
        // where waiting on WinRT's HttpClient never completes.
        let worker = std::thread::spawn(move || paddle::install(&dir, |done, total| drop(app.emit("enhanced-progress", [done, total]))));
        tauri::async_runtime::spawn_blocking(move || worker.join().unwrap_or_else(|_| Err("下载线程意外退出".into())))
            .await
            .map_err(|e| e.to_string())?
    }
    #[cfg(not(windows))]
    {
        let _ = app;
        Err("这个平台暂不支持增强识别".into())
    }
}

/// Delete the add-on; true when part of it can only go after a restart.
#[tauri::command]
fn enhanced_ocr_remove(app: AppHandle) -> Result<bool, String> {
    #[cfg(windows)]
    {
        paddle::remove(&addon_dir(&app).ok_or("找不到应用数据文件夹")?)
    }
    #[cfg(not(windows))]
    {
        let _ = app;
        Ok(false)
    }
}

/// Opens a PDF the user chose; `"PASSWORD"` as the error means it needs a (different) password.
#[tauri::command]
async fn pdf_open(path: String, password: Option<String>) -> Result<pdf::Opened, String> {
    if !is_pdf(Path::new(&path)) {
        return Err("不是 PDF 文件".into());
    }
    tauri::async_runtime::spawn_blocking(move || pdf::open(&path, password.as_deref())).await.map_err(|e| e.to_string())?
}

/// One page rendered to an image file of exactly `width` × `height` pixels.
#[tauri::command]
async fn pdf_render(id: u32, index: u32, width: u32, height: u32) -> Result<Response, String> {
    tauri::async_runtime::spawn_blocking(move || pdf::render(id, index, width, height))
        .await
        .map_err(|e| e.to_string())?
        .map(Response::new)
}

#[tauri::command]
fn pdf_close(id: u32) {
    pdf::close(id);
}

#[derive(serde::Deserialize)]
struct PdfPageHeader {
    len: usize,
    w: u32,
    h: u32,
    pt_w: f32,
    pt_h: f32,
}

/// Writes a PDF made of page images. Raw body: a little-endian u32 length, that many bytes of JSON
/// describing the pages, then their JPEGs back to back. Destination: percent-encoded `x-path` header.
#[tauri::command]
fn write_pdf(request: Request) -> Result<(), String> {
    let raw = request.headers().get("x-path").and_then(|v| v.to_str().ok()).ok_or("缺少保存路径")?;
    let path = PathBuf::from(percent_decode(raw));
    if !is_pdf(&path) {
        return Err(format!("只能保存为 PDF 文件：{}", path.display()));
    }
    let InvokeBody::Raw(bytes) = request.body() else {
        return Err("导出数据格式不对".into());
    };
    let bad = || "页面数据不完整".to_string();
    let meta_len = u32::from_le_bytes(bytes.get(..4).ok_or_else(bad)?.try_into().unwrap()) as usize;
    let pages: Vec<PdfPageHeader> = serde_json::from_slice(bytes.get(4..4 + meta_len).ok_or_else(bad)?).map_err(|e| e.to_string())?;
    let mut at = 4 + meta_len;
    let mut out = Vec::with_capacity(pages.len());
    for p in &pages {
        let jpeg = bytes.get(at..at + p.len).ok_or_else(bad)?;
        at += p.len;
        out.push(pdf::OutPage { jpeg, px_w: p.w, px_h: p.h, pt_w: p.pt_w, pt_h: p.pt_h });
    }
    std::fs::write(&path, pdf::write_image_pdf(&out)).map_err(|e| format!("写入 {} 失败：{e}", path.display()))
}

/// While the window is minimised, ask WebView2 to give back what memory it can (caches, GPU
/// resources); back to normal when it is shown again.
#[cfg(windows)]
fn set_low_memory(window: &tauri::WebviewWindow, low: bool) {
    use webview2_com::Microsoft::Web::WebView2::Win32::{ICoreWebView2_19, COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_LOW, COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_NORMAL};
    use windows::core::Interface;
    let _ = window.with_webview(move |wv| unsafe {
        if let Ok(core) = wv.controller().CoreWebView2() {
            if let Ok(core) = core.cast::<ICoreWebView2_19>() {
                let level = if low { COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_LOW } else { COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_NORMAL };
                let _ = core.SetMemoryUsageTargetLevel(level);
            }
        }
    });
}

/// Files passed on the command line, e.g. by Explorer's "Open with" or dropping files onto the exe.
#[tauri::command]
fn launch_paths() -> Vec<String> {
    std::env::args()
        .skip(1)
        .filter(|a| !a.starts_with('-'))
        .filter(|a| Path::new(a).exists())
        .collect()
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_clipboard_manager::init())
        .invoke_handler(tauri::generate_handler![read_image, expand_image_paths, launch_paths, write_file, unique_path, detect_image, pdf_open, pdf_render, pdf_close, write_pdf, enhanced_ocr_status, enhanced_ocr_install, enhanced_ocr_remove])
        .setup(|app| {
            #[cfg(windows)]
            if let Some(dir) = addon_dir(app.handle()) {
                paddle::remove_pending(&dir);
            }
            // On Windows the window starts hidden so WebView2's white page never flashes; the page
            // shows it after its first frame. Fallback in case the page never gets that far.
            #[cfg(windows)]
            if let Some(w) = app.get_webview_window("main") {
                let low = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
                let win = w.clone();
                w.on_window_event(move |e| {
                    if let tauri::WindowEvent::Resized(_) = e {
                        let minimised = win.is_minimized().unwrap_or(false);
                        if low.swap(minimised, std::sync::atomic::Ordering::Relaxed) != minimised {
                            set_low_memory(&win, minimised);
                        }
                    }
                });
            }
            if let Some(w) = app.get_webview_window("main") {
                std::thread::spawn(move || {
                    std::thread::sleep(std::time::Duration::from_secs(3));
                    if !w.is_visible().unwrap_or(true) {
                        let _ = w.show();
                    }
                });
            }
            Ok(())
        })
        .run(tauri::generate_context!())
        .expect("error while running CatHide");
}
