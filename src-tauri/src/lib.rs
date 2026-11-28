use std::path::{Path, PathBuf};
use tauri::ipc::{InvokeBody, Request, Response};
use tauri::Manager;

pub mod detect;

const IMAGE_EXTENSIONS: [&str; 8] = ["png", "jpg", "jpeg", "webp", "gif", "bmp", "tif", "tiff"];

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

/// Expands dropped folders into the image files directly inside them, sorted by name.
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
                    .filter(|f| f.is_file() && is_image(f))
                    .filter_map(|f| f.to_str().map(String::from))
                    .collect();
                files.sort();
                out.extend(files);
            }
        } else if is_image(p) {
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
async fn detect_image(request: Request<'_>) -> Result<detect::Detection, String> {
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
    bgra.chunks_exact_mut(4).for_each(|p| p.swap(0, 2));
    tauri::async_runtime::spawn_blocking(move || detect::detect(&bgra, w, h)).await.map_err(|e| e.to_string())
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
        .invoke_handler(tauri::generate_handler![read_image, expand_image_paths, launch_paths, write_file, unique_path, detect_image])
        .setup(|app| {
            // On Windows the window starts hidden so WebView2's white page never flashes; the page
            // shows it after its first frame. Fallback in case the page never gets that far.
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
