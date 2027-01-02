use std::path::{Path, PathBuf};
use std::sync::Arc;
use tauri::ipc::{InvokeBody, Request, Response};
use tauri::{AppHandle, Emitter, Manager};

pub mod detect;
mod erase;
mod palette;
mod ink;
#[cfg(windows)]
mod paddle;
mod pdf;
#[cfg(windows)]
mod quick;
#[cfg(windows)]
mod elevate;
#[cfg(windows)]
mod glass;
#[cfg(windows)]
mod bar;
#[cfg(windows)]
mod inplace;
#[cfg(windows)]
mod long;
#[cfg(windows)]
mod stitch;
#[cfg(windows)]
mod menu;
#[cfg(windows)]
mod pin;
#[cfg(windows)]
mod record;
#[cfg(windows)]
mod selection;
#[cfg(windows)]
mod snip;
#[cfg(windows)]
mod translate;
#[cfg(windows)]
mod overlay_tiles;
#[cfg(windows)]
mod table;
#[cfg(windows)]
mod update;
#[cfg(windows)]
mod activity;
#[cfg(windows)]
use activity::GATE;

const IMAGE_EXTENSIONS: [&str; 9] = ["png", "jpg", "jpeg", "webp", "gif", "bmp", "tif", "tiff", "exr"];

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
/// OpenEXR, which no browser reads, comes back already converted to PNG.
#[tauri::command]
fn read_image(path: String) -> Result<Response, String> {
    let p = Path::new(&path);
    if !is_image(p) {
        return Err(format!("不支持的文件格式：{}", p.display()));
    }
    if p.extension().is_some_and(|e| e.eq_ignore_ascii_case("exr")) {
        return exr_to_png(p).map(Response::new);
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
            if let Some(v) = std::str::from_utf8(&b[i + 1..i + 3]).ok().and_then(|h| u8::from_str_radix(h, 16).ok()) {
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

/// Complete the new file beside the destination before replacing an existing export.
fn save_export(path: &Path, write: impl FnOnce(&mut std::fs::File) -> std::io::Result<()>) -> Result<(), String> {
    use std::{fs, io, sync::atomic::{AtomicU64, Ordering}};
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let message = |e| format!("写入 {} 失败：{e}", path.display());
    let (temp, mut file) = loop {
        let id = NEXT.fetch_add(1, Ordering::Relaxed);
        let tmp = path.with_file_name(format!(".cathide-{}-{id}.tmp", std::process::id()));
        match fs::File::create_new(&tmp) {
            Ok(f) => break (tmp, f),
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(message(e)),
        }
    };
    let result = write(&mut file);
    drop(file);
    result.and_then(|_| fs::rename(&temp, path)).map_err(|e| {
        let _ = fs::remove_file(temp);
        message(e)
    })
}

fn save_bytes(path: &Path, data: &[u8]) -> Result<(), String> {
    use std::io::Write;
    if data.is_empty() { return Err("没有可保存的内容".into()); }
    save_export(path, |file| file.write_all(data))
}

fn export_request<'a>(request: &'a Request<'_>) -> Result<(PathBuf, &'a [u8]), String> {
    let raw = request.headers().get("x-path").and_then(|v| v.to_str().ok()).ok_or("缺少保存路径")?;
    let path = PathBuf::from(percent_decode(raw));
    let InvokeBody::Raw(bytes) = request.body() else { return Err("导出数据格式不对".into()) };
    Ok((path, bytes))
}

#[tauri::command]
fn write_file(request: Request) -> Result<(), String> {
    let (path, bytes) = export_request(&request)?;
    if !is_image(&path) { return Err(format!("只能保存为图片文件：{}", path.display())); }
    save_bytes(&path, bytes)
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

/// A number sent in a request header (the size of the pixels in the body, a job id).
fn header_u32(request: &Request<'_>, name: &str) -> Result<u32, String> {
    request.headers().get(name).and_then(|v| v.to_str().ok()).and_then(|v| v.parse().ok()).ok_or_else(|| format!("缺少 {name}"))
}

/// The picture a command was sent: an RGBA body with its size in x-width / x-height, checked.
fn rgba_of<'a>(request: &'a Request<'_>) -> Result<(&'a Vec<u8>, u32, u32), String> {
    let (w, h) = (header_u32(request, "x-width")?, header_u32(request, "x-height")?);
    let InvokeBody::Raw(rgba) = request.body() else { return Err("图片数据格式不对".into()) };
    if w == 0 || h == 0 || (w as usize).checked_mul(h as usize).and_then(|n| n.checked_mul(4)) != Some(rgba.len()) {
        return Err("图片尺寸和数据不符".into());
    }
    Ok((rgba, w, h))
}

/// RGBA pixels to BGRA in place (Windows bitmaps, OCR and detection read BGRA).
pub(crate) fn swap_rb(px: &mut [u8]) {
    px.as_chunks_mut::<4>().0.iter_mut().for_each(|p| p.swap(0, 2));
}

/// Commands only test instances (started with CATHIDE_TEST_NO_KEY) may use.
fn test_only() -> Result<(), String> {
    if std::env::var_os("CATHIDE_TEST_NO_KEY").is_none() {
        return Err("只在测试时可用".into());
    }
    Ok(())
}

/// Keep UI test output in the test process's temporary directory.
#[cfg(windows)]
fn test_png(name: &str, png: Vec<u8>) {
    if test_only().is_ok() {
        let _ = std::fs::write(std::env::temp_dir().join(name), png);
    }
}

/// Writes one of the app's small settings files, only when its content changed (no needless
/// disk writes at every start or screenshot).
fn save_data(file: Option<PathBuf>, bytes: &[u8]) -> bool {
    let Some(f) = file else { return false };
    if std::fs::read(&f).is_ok_and(|old| old == bytes) {
        return true;
    }
    if let Some(d) = f.parent() {
        let _ = std::fs::create_dir_all(d);
    }
    // A failed write must leave the previous preferences usable.
    save_bytes(&f, bytes).is_ok()
}

/// Text and QR codes / barcodes in an image, for "自动识别". The page sends the pixels as the raw
/// body (RGBA, top row first) with `x-width` / `x-height` headers; nothing leaves this computer.
#[tauri::command]
async fn detect_image(request: Request<'_>) -> Result<detect::Detection, String> {
    let (rgba, w, h) = rgba_of(&request)?;
    let mut bgra = rgba.clone();
    swap_rb(&mut bgra);
    tauri::async_runtime::spawn_blocking(move || detect::local(&bgra, w, h)).await.map_err(|e| e.to_string())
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
    let (path, bytes) = export_request(&request)?;
    if !is_pdf(&path) { return Err(format!("只能保存为 PDF 文件：{}", path.display())); }
    let bad = || "页面数据不完整".to_string();
    let meta_len = u32::from_le_bytes(bytes.get(..4).ok_or_else(bad)?.try_into().unwrap()) as usize;
    let mut at = 4usize.checked_add(meta_len).ok_or_else(bad)?;
    let pages: Vec<PdfPageHeader> = serde_json::from_slice(bytes.get(4..at).ok_or_else(bad)?).map_err(|e| e.to_string())?;
    let mut out = Vec::with_capacity(pages.len());
    for p in &pages {
        let end = at.checked_add(p.len).ok_or_else(bad)?;
        let jpeg = bytes.get(at..end).ok_or_else(bad)?;
        at = end;
        out.push(pdf::OutPage { jpeg, px_w: p.w, px_h: p.h, pt_w: p.pt_w, pt_h: p.pt_h });
    }
    if out.is_empty() || at != bytes.len() { return Err(bad()); }
    save_export(&path, |file| pdf::write_image_pdf(file, &out))
}

#[cfg(test)]
mod export_tests {
    use super::*;
    use std::{fs, io::Write};

    #[test]
    fn incomplete_exports_do_not_replace_an_existing_file() {
        let dir = std::env::temp_dir().join(format!("cathide-export-{}-{:?}", std::process::id(), std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()));
        fs::create_dir(&dir).unwrap();
        let path = dir.join("示例.pdf");
        save_bytes(&path, b"old").unwrap();
        assert!(save_bytes(&path, b"").is_err());
        assert!(save_export(&path, |f| {
            f.write_all(b"partial")?;
            Err(std::io::Error::other("test write failed"))
        }).is_err());
        assert_eq!(fs::read(&path).unwrap(), b"old");
        save_bytes(&path, b"new").unwrap();
        assert_eq!(fs::read(&path).unwrap(), b"new");
        fs::remove_file(path).unwrap();
        fs::remove_dir(dir).unwrap();
    }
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
fn arg_paths() -> Vec<String> {
    std::env::args()
        .skip(1)
        .filter(|a| !a.starts_with('-'))
        .filter(|a| Path::new(a).exists())
        .collect()
}

/// Files waiting for the window: the launch arguments, then any a later launch hands over.
static PENDING: std::sync::Mutex<Vec<String>> = std::sync::Mutex::new(Vec::new());

/// The files to open, each handed out once (a window reopened from the tray starts empty).
#[tauri::command]
fn launch_paths() -> Vec<String> {
    std::mem::take(&mut *PENDING.lock().unwrap())
}

/// What the page has open, as it last reported: closing the window then only hides it (the
/// images and their edits stay, as on the Mac), and 退出 asks first when edits are unexported.
static HAS_IMAGES: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
static UNEXPORTED: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
/// The window was closed to the tray (hidden, not gone).
static HIDDEN_TO_TRAY: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

#[tauri::command]
fn report_work(images: bool, unexported: u32) {
    HAS_IMAGES.store(images, std::sync::atomic::Ordering::Relaxed);
    UNEXPORTED.store(unexported, std::sync::atomic::Ordering::Relaxed);
}

/// 退出 from the tray: straight away, or via the page's confirmation when edits are unexported.
fn request_quit(app: &AppHandle) {
    match app.get_webview_window("main") {
        Some(w) if UNEXPORTED.load(std::sync::atomic::Ordering::Relaxed) > 0 => {
            open_main(app);
            let _ = w.emit("quit-requested", ());
        }
        _ => app.exit(0),
    }
}

/// The page confirmed 退出.
#[tauri::command]
fn quit_app(app: AppHandle) {
    app.exit(0);
}

/// Hidden to the tray: the page frees its GPU memory and stops drawing until shown again
/// (App.tsx), and the WebView is told it is not visible.
#[cfg(windows)]
fn set_webview_visible(window: &tauri::WebviewWindow, visible: bool) {
    let _ = window.emit(if visible { "window-shown" } else { "window-hidden" }, ());
    let _ = window.with_webview(move |wv| unsafe {
        let _ = wv.controller().SetIsVisible(visible);
    });
}

/// Opens the main window, or brings it forward if it is already open (or hidden to the tray).
/// Closed with nothing open, the window and its WebView are gone; it is rebuilt from the config.
fn open_main(app: &AppHandle) {
    if let Some(w) = app.get_webview_window("main") {
        HIDDEN_TO_TRAY.store(false, std::sync::atomic::Ordering::Relaxed);
        #[cfg(windows)]
        if !w.is_visible().unwrap_or(true) {
            set_webview_visible(&w, true);
            set_low_memory(&w, false);
        }
        let _ = w.unminimize();
        let _ = w.show();
        let _ = w.set_focus();
        return;
    }
    // Building a WebView from an event handler can deadlock on Windows; build it off the main thread.
    let app = app.clone();
    #[cfg(windows)]
    let Some(activity) = GATE.start() else { return };
    std::thread::spawn(move || {
        #[cfg(windows)]
        let _guard = activity;
        let Some(conf) = app.config().app.windows.first().cloned() else { return };
        if let Ok(w) = tauri::WebviewWindowBuilder::from_config(&app, &conf).and_then(|b| b.build()) {
            watch_main(&w);
        }
    });
}

/// Window hooks: low-memory mode while minimised, a fallback show, and giving memory back once
/// the window (and its WebView) is gone.
fn watch_main(w: &tauri::WebviewWindow) {
    #[cfg(windows)]
    keep_frosted(w);
    #[cfg(windows)]
    {
        let low = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let win = w.clone();
        w.on_window_event(move |e| match e {
            tauri::WindowEvent::Resized(_) => {
                let minimised = win.is_minimized().unwrap_or(false);
                if low.swap(minimised, std::sync::atomic::Ordering::Relaxed) != minimised {
                    set_low_memory(&win, minimised);
                }
            }
            // With images open, closing only hides the window: everything stays for the next
            // screenshot or tray click. Without, the WebView goes and CatHide idles at ~1 MB.
            tauri::WindowEvent::CloseRequested { api, .. } if HAS_IMAGES.load(std::sync::atomic::Ordering::Relaxed) => {
                api.prevent_close();
                HIDDEN_TO_TRAY.store(true, std::sync::atomic::Ordering::Relaxed);
                let _ = win.hide();
                set_webview_visible(&win, false);
                set_low_memory(&win, true);
                trim_memory_soon();
            }
            tauri::WindowEvent::Destroyed => {
                HAS_IMAGES.store(false, std::sync::atomic::Ordering::Relaxed);
                UNEXPORTED.store(0, std::sync::atomic::Ordering::Relaxed);
                // Nothing on the Rust side is needed until the window comes back.
                pdf::close_all();
                paddle::unload();
                trim_memory_soon();
                if let Some(worker) = UPDATE_WORKER.get() { worker.unpark(); }
            }
            _ => {}
        });
    }
    // On Windows the window starts hidden so WebView2's white page never flashes; the page
    // shows it after its first frame. Fallback in case the page never gets that far.
    let w = w.clone();
    std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_secs(3));
        if !w.is_visible().unwrap_or(true) && !HIDDEN_TO_TRAY.load(std::sync::atomic::Ordering::Relaxed) {
            let _ = w.show();
        }
    });
}

#[cfg(windows)]
const CACHE_LIFETIME: std::time::Duration = std::time::Duration::from_secs(45);

/// Sleep until the first real expiry. Once both caches are empty the worker
/// exits, including in a tray process that stays up for days.
#[cfg(windows)]
fn watch_idle_caches() {
    use std::time::Instant;
    static LAST_USE: std::sync::Mutex<Option<Instant>> = std::sync::Mutex::new(None);
    let start = Instant::now();
    if LAST_USE.lock().unwrap().replace(start).is_some() { return; }
    std::thread::spawn(move || {
        let mut deadline = start + CACHE_LIFETIME;
        loop {
            std::thread::sleep(deadline.saturating_duration_since(Instant::now()));
            let scan = Instant::now();
            // The cache locks are taken by clients before they call us.
            // Do not hold LAST_USE while inspecting either cache.
            let next = [translate::expire_replies(), paddle::unload_idle()].into_iter().flatten().min();
            if let Some(next) = next {
                deadline = next;
                continue;
            }
            let mut last = LAST_USE.lock().unwrap();
            // A client may have filled a cache between its check and shutdown.
            if let Some(used) = last.filter(|&t| t >= scan) {
                deadline = used + CACHE_LIFETIME;
            } else {
                *last = None;
                return;
            }
        }
    });
}

/// Once the WebView has shut down, hand the pages the process no longer touches back to Windows,
/// so the resident tray process stays small.
#[cfg(windows)]
fn trim_memory_soon() {
    use std::sync::atomic::{AtomicBool, Ordering};
    static SCHEDULED: AtomicBool = AtomicBool::new(false);
    if SCHEDULED.swap(true, Ordering::Relaxed) { return; }
    std::thread::spawn(|| {
        for secs in [2, 10] {
            std::thread::sleep(std::time::Duration::from_secs(secs));
            if !GATE.idle() || HAS_IMAGES.load(Ordering::Relaxed) { continue; }
            unsafe {
                let _ = windows::Win32::System::ProcessStatus::EmptyWorkingSet(windows::Win32::System::Threading::GetCurrentProcess());
            }
        }
        SCHEDULED.store(false, Ordering::Relaxed);
    });
}

/// One resident copy per exe: a second launch signals the first to open its window, then exits.
/// Returns false when another copy is already running.
#[cfg(windows)]
fn claim_single_instance(app_for_signal: impl Fn(Vec<String>) + Send + 'static) -> bool {
    use windows::core::HSTRING;
    use windows::Win32::System::Threading::{CreateEventW, OpenEventW, SetEvent, WaitForSingleObject, EVENT_MODIFY_STATE, INFINITE};
    let exe = std::env::current_exe().map(|p| p.to_string_lossy().to_lowercase()).unwrap_or_default();
    let mut hash: u64 = 0xcbf29ce484222325;
    for b in exe.bytes() {
        hash = (hash ^ b as u64).wrapping_mul(0x100000001b3);
    }
    let name = HSTRING::from(format!("Local\\CatHide-open-{hash:016x}"));
    // The files a later launch wants opened, one path per line.
    let handover = std::env::temp_dir().join(format!("CatHide-open-{hash:016x}.txt"));
    unsafe {
        if let Ok(other) = OpenEventW(EVENT_MODIFY_STATE, false, &name) {
            let paths = arg_paths();
            if !paths.is_empty() {
                use std::io::Write;
                if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(&handover) {
                    let _ = f.write_all((paths.join("\n") + "\n").as_bytes());
                }
            }
            let _ = SetEvent(other);
            return false;
        }
        let _ = std::fs::remove_file(&handover);
        let Ok(event) = CreateEventW(None, false, false, &name) else { return true };
        let event = event.0 as usize;
        std::thread::spawn(move || loop {
            let h = windows::Win32::Foundation::HANDLE(event as *mut _);
            if WaitForSingleObject(h, INFINITE).0 != 0 {
                return;
            }
            let text = std::fs::read_to_string(&handover).unwrap_or_default();
            let _ = std::fs::remove_file(&handover);
            app_for_signal(text.lines().filter(|l| !l.is_empty()).map(String::from).collect());
        });
    }
    true
}

fn build_tray(app: &tauri::App) -> tauri::Result<()> {
    use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
    let mut tray = TrayIconBuilder::with_id("main").tooltip("猫猫藏藏").show_menu_on_left_click(false);
    // Elsewhere the system's own menu; on Windows the glass one (tray_menu), on a right click.
    #[cfg(not(windows))]
    {
        use tauri::menu::{Menu, MenuItem};
        let open = MenuItem::with_id(app, "open", "打开猫猫藏藏", true, None::<&str>)?;
        let quit = MenuItem::with_id(app, "quit", "退出猫猫藏藏", true, None::<&str>)?;
        tray = tray.menu(&Menu::with_items(app, &[&open, &quit])?);
    }
    if let Some(icon) = app.default_window_icon() {
        tray = tray.icon(icon.clone());
    }
    tray.on_menu_event(|app, e| match e.id.as_ref() {
        "open" => open_main(app),
        "quit" => request_quit(app),
        _ => {}
    })
    .on_tray_icon_event(|tray, e| match e {
        TrayIconEvent::Click { button: MouseButton::Left, button_state: MouseButtonState::Up, .. } => open_main(tray.app_handle()),
        #[cfg(windows)]
        TrayIconEvent::Click { button: MouseButton::Right, button_state: MouseButtonState::Up, .. } => tray_menu(tray.app_handle()),
        _ => {}
    })
    .build(app)?;
    Ok(())
}

const TRAY_UPDATE: usize = 1;
const TRAY_OPEN: usize = 2;
const TRAY_SHOT: usize = 3;
const TRAY_RECORDS: usize = 4;
const TRAY_QUIT: usize = 5;
const TRAY_SETTINGS: usize = 6;

/// 设置 was picked in the tray menu before the main window's page could hear it: the page asks
/// once it is up (take_open_settings).
static OPEN_SETTINGS: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(0);

#[tauri::command]
fn take_open_settings() -> u8 {
    OPEN_SETTINGS.swap(0, std::sync::atomic::Ordering::Relaxed)
}

#[cfg(windows)]
fn tray_entries() -> Vec<menu::Entry> {
    use menu::Entry::{Item, Separator};
    let mut entries = Vec::new();
    if let Some(r) = UPDATE.lock().unwrap().as_ref() {
        entries.push(Item { id: TRAY_UPDATE, label: format!("更新到 {}…", r.version).into(), key: "".into() });
        entries.push(Separator);
    }
    entries.push(Item { id: TRAY_OPEN, label: "打开猫猫藏藏".into(), key: "".into() });
    entries.push(Item { id: TRAY_SHOT, label: "截图 / 录屏".into(), key: SHOT_KEY.lock().unwrap().clone().into() });
    entries.push(Item { id: TRAY_RECORDS, label: "打开录屏文件夹".into(), key: "".into() });
    entries.push(Item { id: TRAY_SETTINGS, label: "设置".into(), key: "".into() });
    entries.push(Separator);
    entries.push(Item { id: TRAY_QUIT, label: "退出猫猫藏藏".into(), key: "".into() });
    entries
}

/// The tray's right-click menu, in the same glass as the pins' menu and the screenshot toolbar:
/// 更新到 vX… (when there is one), 打开猫猫藏藏, 截图 (with its hotkey), 打开录屏文件夹, 设置, 退出.
#[cfg(windows)]
fn tray_menu(app: &AppHandle) {
    static OPEN_NOW: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    if OPEN_NOW.swap(true, std::sync::atomic::Ordering::Relaxed) {
        return;
    }
    let Some(activity) = GATE.start() else { OPEN_NOW.store(false, std::sync::atomic::Ordering::Relaxed); return };
    let entries = tray_entries();
    let app = app.clone();
    // Its own thread: the menu runs a message loop of its own until something is picked.
    std::thread::spawn(move || {
        let _guard = activity;
        let picked = unsafe {
            let _ = windows::Win32::UI::HiDpi::SetThreadDpiAwarenessContext(windows::Win32::UI::HiDpi::DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
            menu::pick(None, cursor_position(), entries)
        };
        OPEN_NOW.store(false, std::sync::atomic::Ordering::Relaxed);
        let Some(id) = picked else { return };
        let handle = app.clone();
        let _ = app.run_on_main_thread(move || match id {
            TRAY_UPDATE | TRAY_SETTINGS => {
                // The tray may be the only window. Queue the action until the page listens.
                OPEN_SETTINGS.store(if id == TRAY_UPDATE { 2 } else { 1 }, std::sync::atomic::Ordering::Relaxed);
                open_main(&handle);
                if let Some(w) = handle.get_webview_window("main") {
                    let _ = w.emit("show-settings", ());
                }
            }
            TRAY_OPEN => open_main(&handle),
            TRAY_SHOT => { snip::trigger(); }
            TRAY_RECORDS => {
                let _ = open_record_dir(handle);
            }
            TRAY_QUIT => request_quit(&handle),
            _ => {}
        });
    });
}

/// The tooltip says when a newer release is known (the menu offers it, tray_menu).
#[cfg(windows)]
fn show_update_in_tray(app: &AppHandle, version: &str) {
    if let Some(tray) = app.tray_by_id("main") {
        let _ = tray.set_tooltip(Some(format!("猫猫藏藏 · 有新版本 {version}")));
    }
}

/// A newer release found by a check, until it is installed.
#[cfg(windows)]
static UPDATE: std::sync::Mutex<Option<update::Release>> = std::sync::Mutex::new(None);

#[derive(serde::Serialize)]
struct UpdateCheck {
    current: String,
    /// The latest release, when it is newer than this build.
    release: Option<serde_json::Value>,
}

/// Runs `f` on a thread of its own (WinRT's HttpClient never completes on a pooled STA thread).
async fn on_own_thread<T: Send + 'static>(f: impl FnOnce() -> Result<T, String> + Send + 'static) -> Result<T, String> {
    let worker = std::thread::spawn(f);
    tauri::async_runtime::spawn_blocking(move || worker.join().unwrap_or_else(|_| Err("后台线程意外退出".into())))
        .await
        .map_err(|e| e.to_string())?
}

#[cfg(windows)]
fn remember_release(app: &AppHandle, r: &update::Release) -> Option<serde_json::Value> {
    if !update::newer(&r.version, &update::current()) {
        *UPDATE.lock().unwrap() = None;
        return None;
    }
    let mut pending = UPDATE.lock().unwrap();
    if let Some(old) = pending.as_ref().filter(|old| old.matches(r)) {
        return serde_json::to_value(old).ok();
    }
    *pending = Some(r.clone());
    drop(pending);
    show_update_in_tray(app, &r.version);
    serde_json::to_value(r).ok()
}

/// 检查更新 (settings button).
#[tauri::command]
async fn update_check(app: AppHandle) -> Result<UpdateCheck, String> {
    #[cfg(windows)]
    {
        let r = on_own_thread(update::latest).await?;
        let release = {
            let mut stamp = CHECK_STAMP.lock().unwrap();
            note_check(&app, &mut stamp, update::CheckStamp::Regular(now_secs()));
            remember_release(&app, &r)
        };
        if let Some(worker) = UPDATE_WORKER.get() { worker.unpark(); }
        Ok(UpdateCheck { current: update::current(), release })
    }
    #[cfg(not(windows))]
    {
        let _ = app;
        Err("这个平台暂不支持检查更新".into())
    }
}

/// A newer release already found (by the automatic check), if any.
#[tauri::command]
fn update_pending() -> UpdateCheck {
    #[cfg(windows)]
    return UpdateCheck { current: update::current(), release: UPDATE.lock().unwrap().as_ref().and_then(|r| serde_json::to_value(r).ok()) };
    #[cfg(not(windows))]
    UpdateCheck { current: env!("CARGO_PKG_VERSION").into(), release: None }
}

/// 立即更新: download, verify, swap the exe and restart into it. "NO_WRITE" when the exe's folder
/// can't be written (the page then offers the download page instead).
#[tauri::command]
async fn update_install(app: AppHandle, confirmed: u32) -> Result<(), String> {
    #[cfg(windows)]
    {
        let release = UPDATE.lock().unwrap().clone().ok_or("没有可用的新版本")?;
        let a = app.clone();
        on_own_thread(move || install_release(&a, &release, Some(confirmed)).map_err(InstallError::message)).await?;
        app.exit(0);
        Ok(())
    }
    #[cfg(not(windows))]
    {
        let _ = app;
        Err("这个平台暂不支持自动更新".into())
    }
}

// ----- 翻译 (translate.rs): settings, a test, and the main window's 翻译 of the current image.

#[cfg(windows)]
fn translate_file(app: &AppHandle) -> Option<PathBuf> {
    if test_only().is_ok() { return Some(std::env::temp_dir().join("cathide-test-translate.json")); }
    app.path().app_local_data_dir().ok().map(|d| d.join("translate.json"))
}

#[cfg(windows)]
fn load_translate_config(app: &AppHandle) -> translate::Config {
    translate_file(app).and_then(|f| std::fs::read(f).ok()).and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
}

#[derive(serde::Serialize)]
struct TranslateState {
    #[serde(rename = "aiOcr")]
    ai_ocr: bool,
    #[serde(rename = "indexModel")]
    index_model: &'static str,
    provider: String,
    #[serde(rename = "baseUrl")]
    base_url: String,
    model: String,
    target: String,
    thinking: bool,
    /// An API key is saved (it is never sent back to the page).
    #[serde(rename = "hasKey")]
    has_key: bool,
}

#[cfg(windows)]
fn translate_state() -> TranslateState {
    let c = translate::config();
    let has_key = translate::load_key(&c.base_url).is_some_and(|k| !k.is_empty());
    TranslateState { ai_ocr: c.ai_ocr, index_model: c.index_model.code(), provider: c.provider, base_url: c.base_url, model: c.model, target: c.target, thinking: c.thinking, has_key }
}

#[tauri::command]
fn translate_config() -> Result<TranslateState, String> {
    #[cfg(windows)]
    return Ok(translate_state());
    #[cfg(not(windows))]
    Err("这个平台暂不支持翻译".into())
}

#[cfg(windows)]
fn store_translation(app: &AppHandle, c: translate::Config) -> TranslateState {
    save_data(translate_file(app), &serde_json::to_vec(&c).unwrap_or_default());
    translate::set_config(c);
    translate_state()
}

/// Saves the service settings; `key`: None keeps the saved key, "" deletes it.
#[tauri::command]
#[allow(clippy::too_many_arguments)]
fn set_translate_config(app: AppHandle, provider: String, base_url: String, model: String, index_model: Option<String>, target: String, thinking: bool, ai_ocr: bool, key: Option<String>) -> Result<TranslateState, String> {
    #[cfg(windows)]
    {
        let target = if ["zh", "en", "ja", "ko"].contains(&target.as_str()) { target } else { "zh".into() };
        let now = translate::config();
        let index_model = match index_model {
            Some(name) => serde_json::from_value(name.into()).map_err(|_| "请选择可用的哔哩哔哩模型")?,
            None => now.index_model,
        };
        let c = translate::Config { provider: if provider == "custom" { provider } else { "bilibili".into() }, base_url: base_url.trim().into(), model: model.trim().into(), index_model, target, thinking, ai_ocr };
        if c.provider == "custom" {
            translate::endpoint(&c.base_url, "chat/completions")?;
        }
        if c.base_url != now.base_url || key.is_some() {
            translate::migrate_key(&now.base_url)?;
        }
        if let Some(key) = key { translate::save_key(&c.base_url, key.trim())?; }
        Ok(store_translation(&app, c))
    }
    #[cfg(not(windows))]
    {
        let _ = (app, provider, base_url, model, index_model, target, thinking, ai_ocr, key);
        Err("这个平台暂不支持翻译".into())
    }
}

/// The models the custom service offers (with the saved key), for the settings' picker.
#[tauri::command]
async fn translate_models(base_url: String, key: Option<String>) -> Result<Vec<String>, String> {
    #[cfg(windows)]
    return on_own_thread(move || translate::models(&base_url, key)).await;
    #[cfg(not(windows))]
    {
        let _ = (base_url, key);
        Err("这个平台暂不支持翻译".into())
    }
}

/// Test an unsaved draft without changing the live service or credentials.
#[tauri::command]
async fn translate_test(draft: serde_json::Value, key: Option<String>, picture: Option<String>) -> Result<String, String> {
    #[cfg(windows)]
    return on_own_thread(move || {
        let cfg = serde_json::from_value(draft).map_err(|_| "请检查翻译设置")?;
        translate::probe(&cfg, key, picture)
    }).await;
    #[cfg(not(windows))]
    Err("这个平台暂不支持翻译".into())
}

/// 识别文字 / 翻译 in the main window: reads the text of the picture it is sent (RGBA,
/// x-width × x-height; the page sends the masked result, so hidden text stays hidden) with
/// Windows OCR, and translates it unless x-only-text is "1".
#[tauri::command]
async fn translate_image(window: tauri::WebviewWindow, request: Request<'_>) -> Result<serde_json::Value, String> {
    let only_text = request.headers().get("x-only-text").is_some_and(|v| v == "1");
    let (rgba, w, h) = rgba_of(&request)?;
    #[cfg(windows)]
    {
        let mut bgra = rgba.clone();
        swap_rb(&mut bgra);
        let r = on_own_thread(move || {
            if !only_text {
                // AI 识别 with one model: read and translated in one request, the text showing as it is read.
                let progress = |original: &str, so_far: Option<&str>| drop(window.emit("translate-partial", serde_json::json!({ "original": original, "text": so_far.unwrap_or("") })));
                if let Some(r) = translate::read_and_translate(&bgra, w, h, &progress) {
                    return r;
                }
            }
            let result = translate::read_picture(&bgra, w, h, only_text)?;
            let text = &result.text;
            if text.is_empty() && result.table.is_none() {
                return Err("图里没有识别到文字".to_string());
            }
            if only_text {
                return Ok(result);
            }
            // The page shows the translation as it streams in ("translate-partial").
            translate::translate_streaming(text, &|so_far| drop(window.emit("translate-partial", serde_json::json!({ "original": text.trim(), "text": so_far }))))
        })
        .await?;
        serde_json::to_value(r).map_err(|e| e.to_string())
    }
    #[cfg(not(windows))]
    Err("这个平台暂不支持翻译".into())
}

/// 原位翻译 for the main window: each paragraph of the picture with where it is, its translation
/// and the colours to paint it in (see `translate::colours_of`). Paragraphs arrive as they are
/// translated ("translate-overlay-partial", a list matching the paragraphs, null for not yet).
#[tauri::command]
async fn translate_overlay(window: tauri::WebviewWindow, request: Request<'_>) -> Result<serde_json::Value, String> {
    let dim = |name: &str| header_u32(&request, name);
    // Echoed in the events, so the page can tell this job's from an earlier one still running.
    let job = dim("x-job").unwrap_or(0);
    // The language picked on the result ("" = Chinese, the default).
    let target: String = request.headers().get("x-target").and_then(|v| v.to_str().ok()).unwrap_or("").to_string();
    let (rgba, w, h) = rgba_of(&request)?;
    #[cfg(windows)]
    {
        let rgba = rgba.clone();
        on_own_thread(move || {
            let mut blocks = Vec::new();
            let emit = |data: serde_json::Value| {
                window.emit_to(window.label(), "translate-overlay-partial", data).is_ok()
            };
            let (done, target, provider) = translate::translate_overlay_image(
                rgba,
                w,
                h,
                Some(target.as_str()).filter(|t| !t.is_empty()),
                |pixels, paras| {
                    blocks = paras.iter().map(|p| overlay_tiles::style(pixels, w, h, p, (0, 0))).collect();
                    emit(serde_json::json!({
                        "job": job, "blocks": blocks, "translated": vec![serde_json::Value::Null; paras.len()]
                    }))
                },
                &|so_far| emit(serde_json::json!({ "job": job, "translated": so_far })),
            )?;
            Ok(serde_json::json!({ "blocks": blocks, "translated": done, "target": target, "provider": provider }))
        })
        .await
    }
    #[cfg(not(windows))]
    Err("这个平台暂不支持翻译".into())
}

#[tauri::command]
async fn read_overlay_strip(request: Request<'_>) -> Result<serde_json::Value, String> {
    let origin = (header_u32(&request, "x-left")?, header_u32(&request, "x-top")?);
    let (rgba, w, h) = rgba_of(&request)?;
    #[cfg(windows)]
    {
        let pixels = rgba.clone();
        on_own_thread(move || overlay_tiles::read(pixels, w, h, origin)).await
    }
    #[cfg(not(windows))]
    { let _ = (origin, rgba, w, h); Err("仅支持 Windows".into()) }
}

#[tauri::command]
async fn plan_overlay(rows: Vec<([f32; 4], String, bool)>, target: Option<String>) -> Result<serde_json::Value, String> {
    #[cfg(windows)]
    return on_own_thread(move || overlay_tiles::plan(rows, target.as_deref())).await;
    #[cfg(not(windows))]
    { let _ = (rows, target); Err("仅支持 Windows".into()) }
}

#[tauri::command]
async fn translate_overlay_batch(
    window: tauri::WebviewWindow, texts: Vec<String>, target: String, images: Vec<String>,
    revision: u32, job: u32, batch: u32,
) -> Result<serde_json::Value, String> {
    #[cfg(windows)]
    return on_own_thread(move || {
        let cfg = translate::config();
        if translate::revision() != revision { return Err("翻译设置已变化，请重新翻译".into()); }
        let images = if cfg.provider == "custom" && cfg.ai_ocr {
            if images.is_empty() || images.iter().any(|url| !url.starts_with("data:image/png;base64,")) {
                return Err("识图分段不完整，请重试".into());
            }
            let parts = images.into_iter().map(|url| serde_json::json!({
                "type": "image_url", "image_url": { "url": url }
            })).collect();
            Some(serde_json::Value::Array(parts))
        } else { None };
        let (done, target, provider) = translate::translate_prepared(&cfg, &texts, Some(&target), images, &|so_far| {
            translate::revision() == revision && window.emit_to(window.label(), "translate-tile-partial",
                serde_json::json!({ "job": job, "batch": batch, "translated": so_far })).is_ok()
        })?;
        Ok(serde_json::json!({ "translated": done, "target": target, "provider": provider }))
    }).await;
    #[cfg(not(windows))]
    { let _ = (window, texts, target, images, revision, job, batch); Err("仅支持 Windows".into()) }
}

/// Opens the release page (or another page of this repository) in the browser.
#[tauri::command]
fn open_release_page(url: String) -> Result<(), String> {
    #[cfg(windows)]
    return update::open_page(&url);
    #[cfg(not(windows))]
    {
        let _ = url;
        Err("这个平台暂不支持".into())
    }
}

fn now_secs() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

// Native operations (including pinned images) can outlive the editor WebView.
#[cfg(windows)]
fn idle_windows(app: &AppHandle) -> bool {
    use std::sync::atomic::Ordering::Acquire;
    !record::active() && !HAS_IMAGES.load(Acquire)
        && UNEXPORTED.load(Acquire) == 0
        // A dismissed selection popup is cached invisibly for five minutes.
        // A visible/pinned popup and every editor or preview still protect work.
        && app.webview_windows().iter().all(|(label, w)| label == "popup" && !w.is_visible().unwrap_or(true))
        && PENDING.lock().unwrap().is_empty() && CAPTURES.lock().unwrap().is_empty()
        && LONG.lock().unwrap().is_none()
}

#[cfg(windows)]
enum InstallError {
    Busy(&'static str),
    Failed(String),
}

#[cfg(windows)]
impl InstallError {
    fn message(self) -> String {
        match self {
            Self::Busy(reason) => reason.into(),
            Self::Failed(reason) => reason,
        }
    }
}

#[cfg(windows)]
fn stage_update(app: &AppHandle, release: &update::Release, stage: update::Stage) {
    if release.set_stage(stage) {
        if let Some(w) = app.get_webview_window("main") {
            let _ = w.emit("update-background", release);
        }
    }
}

#[cfg(windows)]
fn background_enabled(app: &AppHandle, release: &update::Release) -> bool {
    let p = Prefs::load(app);
    p.auto_update && p.background_install &&
        UPDATE.lock().unwrap().as_ref().is_some_and(|latest| latest.matches(release))
}

#[cfg(windows)]
fn install_release(app: &AppHandle, release: &update::Release, confirmed: Option<u32>) -> Result<(), InstallError> {
    use InstallError::{Busy, Failed};
    let automatic = confirmed.is_none();
    let ready = || {
        if record::active() { return Err(Busy("请先结束录屏，再更新")); }
        if UNEXPORTED.load(std::sync::atomic::Ordering::Acquire) > confirmed.unwrap_or(0) {
            return Err(Busy("有新的修改尚未导出，请先保存后再更新"));
        }
        if !UPDATE.lock().unwrap().as_ref().is_some_and(|r| r.matches(release)) {
            return Err(Busy("版本已变化，请重新检查"));
        }
        if automatic && (!background_enabled(app, release) || !idle_windows(app)) {
            return Err(Busy("空闲后自动安装"));
        }
        Ok(app.get_webview_window("main").is_none())
    };
    // Prefetch in the background even while the settings window is open.
    // Do not keep hashing a staged file while the user is editing or recording.
    let staged = release.stage() == update::Stage::Ready;
    if !automatic || staged { ready()?; }
    if automatic && !background_enabled(app, release) { return Err(Busy("已暂停更新")); }
    if automatic && !staged { stage_update(app, release, update::Stage::Fetching { done: 0 }); }
    let package = update::prepare(release, |done, total| {
        if !automatic {
            let _ = app.emit("update-progress", [done, total]);
        } else {
            if !background_enabled(app, release) { return false; }
            if !staged { stage_update(app, release, update::Stage::Fetching { done }); }
        }
        true
    }).map_err(|reason| {
        if automatic {
            if !background_enabled(app, release) {
                stage_update(app, release, update::Stage::Available);
                return Busy("已暂停更新");
            }
            stage_update(app, release, update::Stage::Retry);
        }
        Failed(reason)
    })?;
    if automatic { stage_update(app, release, update::Stage::Ready); }
    // Reserve only during the swap. New work takes priority over the download.
    let reservation = GATE.reserve().ok_or(Busy("操作进行中，请稍后更新"))?;
    let tray = ready()?;
    package.install(tray).map_err(Failed)?;
    std::mem::forget(reservation);
    if snip::helper_active() { snip::helper_off(); }
    Ok(())
}

#[cfg(windows)]
static UPDATE_WORKER: std::sync::OnceLock<std::thread::Thread> = std::sync::OnceLock::new();

// Keep the polling timestamp separate so a network response never overwrites
// a simultaneous settings change. The old timestamp still works on migration.
#[cfg(windows)]
fn check_stamp(app: &AppHandle) -> Option<PathBuf> {
    Prefs::file(app).map(|p| p.with_extension("checked"))
}

#[cfg(windows)]
static CHECK_STAMP: std::sync::Mutex<Option<update::CheckStamp>> = std::sync::Mutex::new(None);

#[cfg(windows)]
fn note_check(app: &AppHandle, slot: &mut Option<update::CheckStamp>, stamp: update::CheckStamp) {
    *slot = Some(stamp);
    if let Ok(bytes) = serde_json::to_vec(&stamp) {
        save_data(check_stamp(app), &bytes);
    }
}

#[cfg(windows)]
fn auto_check(app: &AppHandle) {
    let app = app.clone();
    std::thread::spawn(move || {
        let _ = UPDATE_WORKER.set(std::thread::current());
        let mut wait = 8;
        let mut retry = update::Backoff::default();
        let mut resume = update::has_pending() || std::env::args().any(|arg| arg == update::AFTER_UPDATE);
        loop {
            update::sleep(wait, retry.waiting());
            let mut p = Prefs::load(&app);
            wait = 3600;
            if !p.auto_update { retry.reset(); continue; }
            let last = *CHECK_STAMP.lock().unwrap().get_or_insert_with(|| {
                check_stamp(&app).and_then(|f| std::fs::read(f).ok())
                    .and_then(|bytes| serde_json::from_slice(&bytes).ok())
                    .unwrap_or(update::CheckStamp::Regular(p.last_check))
            });
            let remaining = last.remaining(now_secs(), p.background_install, resume);
            if remaining == 0 {
                let result = update::latest();
                p = Prefs::load(&app);
                let mut stamp = CHECK_STAMP.lock().unwrap();
                // A manual check completed during the request. Keep its result and deadline.
                if !p.auto_update || *stamp != Some(last) {
                    retry.reset();
                    if p.auto_update { wait = 1; }
                    continue;
                }
                let Ok(r) = result else {
                    wait = retry.next_delay();
                    continue;
                };
                resume = false;
                retry.reset();
                let now = now_secs();
                let release = remember_release(&app, &r);
                let next = if release.is_none() && p.background_install {
                    last.no_update(now)
                } else {
                    update::CheckStamp::Regular(now)
                };
                note_check(&app, &mut stamp, next);
                drop(stamp);
                wait = wait.min(next.remaining(now, p.background_install, false));
                if let Some(v) = release {
                    if let Some(w) = app.get_webview_window("main") {
                        let _ = w.emit("update-available", v);
                    }
                }
            } else {
                wait = wait.min(remaining);
            }
            if !p.background_install { retry.reset(); continue; }
            let Some(r) = UPDATE.lock().unwrap().clone() else { continue };
            if r.stage() == update::Stage::Ready && (!GATE.idle() || !idle_windows(&app)) {
                retry.reset();
                wait = 15;
                continue;
            }
            match install_release(&app, &r, None) {
                Ok(()) => { app.exit(0); return; }
                Err(InstallError::Busy(_)) => { retry.reset(); wait = 5; }
                Err(InstallError::Failed(_)) => {
                    stage_update(&app, &r, update::Stage::Retry);
                    wait = retry.next_delay();
                }
            }
        }
    });
}

/// FIFO packets keep each screenshot and its editable redactions together, even on cold start.
static CAPTURES: std::sync::Mutex<std::collections::VecDeque<Vec<u8>>> = std::sync::Mutex::new(std::collections::VecDeque::new());

#[cfg(windows)]
fn capture_packet(mut png: Vec<u8>, marks: &[snip::PixelMark], scroll: bool) -> Result<Vec<u8>, String> {
    // Append the JSON and its little-endian length so the PNG need not be shifted.
    let offset = png.len();
    if scroll {
        serde_json::to_writer(&mut png, &serde_json::json!({"scroll": true, "marks": marks}))
    } else {
        serde_json::to_writer(&mut png, marks)
    }.map_err(|e| e.to_string())?;
    let len = u32::try_from(png.len() - offset).map_err(|_| "标注数据过大")?;
    png.extend_from_slice(&len.to_le_bytes());
    Ok(png)
}

#[cfg(windows)]
fn send_capture(app: &AppHandle, png: Vec<u8>, marks: &[snip::PixelMark], scroll: bool) -> Result<(), String> {
    let packet = capture_packet(png, marks, scroll)?;
    CAPTURES.lock().unwrap().push_back(packet);
    if let Some(w) = app.get_webview_window("main") {
        let _ = w.emit("capture-ready", ());
    }
    open_main(app);
    Ok(())
}

/// The home button uses the same native overlay as the tray and F1. It also
/// works when the user cleared F1 or another application owns the hotkey.
#[tauri::command]
fn start_capture(window: tauri::WebviewWindow) -> Result<(), String> {
    #[cfg(windows)]
    if window.label() == "main" && window.is_visible().unwrap_or(false) && snip::trigger() {
        return Ok(());
    }
    #[cfg(not(windows))]
    let _ = window;
    Err("无法启动截图".into())
}

#[tauri::command]
fn take_capture() -> Response {
    Response::new(CAPTURES.lock().unwrap().pop_front().unwrap_or_default())
}

/// Decodes the first RGB(A) layer of an OpenEXR file into an sRGB PNG, the way image editors
/// show EXR at exposure 0: linear light converted to sRGB, values above 1 clipped to white.
/// The float pixels exist only while converting; the 8-bit result is all that is kept.
fn exr_to_png(path: &Path) -> Result<Vec<u8>, String> {
    use exr::prelude::{read_first_rgba_layer_from_file, Vec2};
    struct Pixels {
        width: usize,
        rgba: Vec<u8>,
    }
    fn srgb(v: f32) -> u8 {
        let v = if v.is_finite() { v.clamp(0.0, 1.0) } else { 0.0 };
        let s = if v <= 0.003_130_8 { v * 12.92 } else { 1.055 * v.powf(1.0 / 2.4) - 0.055 };
        (s * 255.0 + 0.5) as u8
    }
    let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let image = read_first_rgba_layer_from_file(
        path,
        |size: Vec2<usize>, _| Pixels { width: size.width(), rgba: vec![0; size.width() * size.height() * 4] },
        |px: &mut Pixels, pos: Vec2<usize>, (r, g, b, a): (f32, f32, f32, f32)| {
            let i = (pos.y() * px.width + pos.x()) * 4;
            let alpha = if a.is_finite() { (a.clamp(0.0, 1.0) * 255.0 + 0.5) as u8 } else { 255 };
            px.rgba[i..i + 4].copy_from_slice(&[srgb(r), srgb(g), srgb(b), alpha]);
        },
    )
    .map_err(|e| format!("无法读取 EXR 图片 {name}：{e}"))?;
    let size = image.layer_data.size;
    let pixels = image.layer_data.channel_data.pixels;
    encode_png(size.width() as u32, size.height() as u32, &pixels.rgba)
}

pub(crate) fn encode_png(width: u32, height: u32, rgba: &[u8]) -> Result<Vec<u8>, String> {
    let mut out = Vec::new();
    let mut enc = png::Encoder::new(&mut out, width, height);
    enc.set_color(png::ColorType::Rgba);
    enc.set_depth(png::BitDepth::Eight);
    enc.set_compression(png::Compression::Fast);
    let mut writer = enc.write_header().map_err(|e| e.to_string())?;
    writer.write_image_data(rgba).map_err(|e| e.to_string())?;
    writer.finish().map_err(|e| e.to_string())?;
    Ok(out)
}

/// "截图 2026-11-30 14.05.09.png"
#[cfg(windows)]
fn shot_name() -> String {
    let t = unsafe { windows::Win32::System::SystemInformation::GetLocalTime() };
    format!("截图 {}-{:02}-{:02} {:02}.{:02}.{:02}.png", t.wYear, t.wMonth, t.wDay, t.wHour, t.wMinute, t.wSecond)
}

/// Where screenshots were last saved (the desktop until then).
fn shot_dir_file(app: &AppHandle) -> Option<PathBuf> {
    app.path().app_local_data_dir().ok().map(|d| d.join("screenshot-dir.txt"))
}

/// What happens after a region is picked; runs on the screenshot thread.
#[cfg(windows)]
fn handle_shot(app: &AppHandle, action: snip::Action, shot: snip::Shot, previous: windows::Win32::Foundation::HWND) {
    match action {
        snip::Action::Edit => {
            let result = encode_png(shot.width, shot.height, &shot.rgba)
                .and_then(|png| send_capture(app, png, &shot.marks, false));
            report_shot_error(app, "打开截图失败", result);
        }
        snip::Action::Copy => {
            report_shot_error(app, "复制截图失败", clipboard_image(shot.width, shot.height, &shot.rgba));
            snip::give_back_focus(previous);
        }
        snip::Action::Save => {
            save_shot(app, &shot.rgba, shot.width, shot.height);
            snip::give_back_focus(previous);
        }
        snip::Action::Text => ocr_popup(app, shot),
        snip::Action::Pin => {
            let save_app = app.clone();
            let copy_app = app.clone();
            pin::show(
                shot.rgba,
                shot.width,
                shot.height,
                shot.origin,
                Arc::new(move |rgba, w, h| report_shot_error(&copy_app, "复制贴图失败", clipboard_image(w, h, rgba))),
                Arc::new(move |rgba, w, h| save_shot(&save_app, rgba, w, h)),
            );
        }
        snip::Action::Long => {
            let area = windows::Win32::Foundation::RECT { left: shot.origin.0, top: shot.origin.1, right: shot.origin.0 + shot.width as i32, bottom: shot.origin.1 + shot.height as i32 };
            drop(shot);
            let app = app.clone();
            // The result opens in a window of its own to trim, then copy, save or 精修; made now,
            // hidden, so it is ready when the scrolling ends.
            let early = app.clone();
            std::thread::spawn(move || drop(long_window(&early)));
            long::capture(area, move |result| match result {
                Ok((rgba, w, h, pane, note)) => show_long(&app, rgba, w, h, pane, note),
                Err(e) => report_shot_error(&app, "长截图失败", Err(e.into())),
            });
        }
        snip::Action::Record => {
            let area = windows::Win32::Foundation::RECT { left: shot.origin.0, top: shot.origin.1, right: shot.origin.0 + shot.width as i32, bottom: shot.origin.1 + shot.height as i32 };
            // A window clicked in the overlay is recorded on its own (even when covered).
            let window = shot.window.map(|h| windows::Win32::Foundation::HWND(h as *mut _));
            drop(shot);
            start_recording(app, area, window);
        }
    }
    if app.get_webview_window("main").is_none() {
        trim_memory_soon();
    }
}

/// "录屏 2026-12-04 14.05.09.mp4"
#[cfg(windows)]
fn recording_name() -> String {
    shot_name().replacen("截图", "录屏", 1).replace(".png", ".mp4")
}

/// 录屏: records `area` (or `window` alone, wherever it goes) until 完成 (or R in the screenshot
/// overlay) into the chosen folder, then puts the file on the clipboard so it pastes straight
/// into a chat.
#[cfg(windows)]
fn start_recording(app: &AppHandle, area: windows::Win32::Foundation::RECT, window: Option<windows::Win32::Foundation::HWND>) {
    let p = Prefs::load(app);
    let opts = record::Options { quality: p.rec_quality, hevc: p.rec_hevc, system_audio: p.rec_system, mic: p.rec_mic, countdown: p.rec_countdown.min(10), cursor: p.rec_cursor != 2 };
    let window = window.map(|h| h.0 as isize);
    // Click rings are windows of their own, which a window recording does not see.
    let bar = record::BarOptions { follow: window, clicks: p.rec_cursor == 1 && window.is_none() };
    let dir = record_dir(app, &p);
    // Acquire before returning to the overlay, including the 120 ms start delay.
    let Some(activity) = GATE.start() else { return };
    std::thread::spawn(move || {
        let _guard = activity;
        // The overlay is gone from the screen before the first frame.
        std::thread::sleep(std::time::Duration::from_millis(120));
        let Some(dir) = dir else { return };
        record::show_bar(area, bar);
        // A chosen folder may be on a drive that is gone: say so rather than record for nothing.
        if let Err(e) = std::fs::create_dir_all(&dir) {
            record::bar_done(format!("保存位置不可用（{}：{e}），请在设置 →「录屏」里重新选择", dir.display()), None);
            return;
        }
        let path = dir.join(recording_name());
        let source = match window {
            Some(h) => record::Source::Window(windows::Win32::Foundation::HWND(h as *mut _)),
            None => record::Source::Area(area),
        };
        match record::record(source, &path, opts) {
            Ok(done) => {
                let copied = clipboard_file(&done.path, None).is_ok();
                let mb = done.bytes as f64 / 1_000_000.0;
                let what = if copied { "已保存并复制，可直接粘贴发送" } else { "已保存" };
                let mut note = done.missing.map(|m| format!("，{m}没录上")).unwrap_or_default();
                if opts.hevc && !done.hevc { note.push_str("，已改用 H.264"); }
                if done.lowered { note.push_str(&format!("，已降至 {} × {} · {} fps", done.size.0, done.size.1, done.fps)); }
                record::bar_done(format!("{what}（{mb:.1} MB{note}）· 点这里查看"), Some(done.path));
            }
            Err(e) => record::bar_done(e, None),
        }
    });
}

/// Test instances only (CATHIDE_TEST_NO_KEY): records one of our windows (the main one, or the one
/// labelled `window`; never the screen) for `seconds` at `quality`, with the system sound when
/// `sound`, into the temporary folder, and says how it went: seconds, bytes, picture size and the CPU
/// time the process used meanwhile.
#[tauri::command]
#[allow(clippy::too_many_arguments)]
async fn record_test(app: AppHandle, quality: u8, seconds: f64, sound: bool, resize: Option<bool>, inactive: Option<bool>, desktop: Option<bool>, window: Option<String>) -> Result<serde_json::Value, String> {
    test_only()?;
    #[cfg(windows)]
    {
        let hevc = Prefs::load(&app).rec_hevc;
        let label = window.unwrap_or_else(|| "main".into());
        let hwnd = app.get_webview_window(&label).and_then(|w| w.hwnd().ok()).map(|h| h.0 as isize).ok_or("没有这个窗口")?;
        return on_own_thread(move || {
            let path = std::env::temp_dir().join(format!("cathide-test-{}-{quality}.mp4", std::process::id()));
            let cpu = || unsafe {
                use windows::Win32::System::Threading::{GetCurrentProcess, GetProcessTimes};
                let (mut a, mut b, mut k, mut u) = Default::default();
                let _ = GetProcessTimes(GetCurrentProcess(), &mut a, &mut b, &mut k, &mut u);
                let t = |f: windows::Win32::Foundation::FILETIME| ((f.dwHighDateTime as u64) << 32 | f.dwLowDateTime as u64) as f64 / 10_000.0;
                t(k) + t(u)
            };
            // The test window may start minimized: shown (not activated) so there is a picture.
            unsafe {
                use windows::Win32::UI::WindowsAndMessaging::{IsIconic, ShowWindow, SW_SHOWNOACTIVATE};
                let h = windows::Win32::Foundation::HWND(hwnd as *mut _);
                if IsIconic(h).as_bool() {
                    let _ = ShowWindow(h, SW_SHOWNOACTIVATE);
                    std::thread::sleep(std::time::Duration::from_millis(400));
                }
            }
            // "inactive": a 1x1 window of ours, off screen, takes the foreground so the main
            // window is really deactivated while it is recorded (the frosted look when unfocused).
            let decoy = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(inactive.unwrap_or(false)));
            if decoy.load(std::sync::atomic::Ordering::SeqCst) {
                let live = decoy.clone();
                std::thread::spawn(move || unsafe {
                    use windows::core::w;
                    use windows::Win32::UI::WindowsAndMessaging::*;
                    let Ok(d) = CreateWindowExW(WS_EX_TOOLWINDOW, w!("STATIC"), w!(""), WS_POPUP | WS_VISIBLE, -300, -300, 1, 1, None, None, None, None) else { return };
                    let _ = SetForegroundWindow(d);
                    let mut msg = MSG::default();
                    while live.load(std::sync::atomic::Ordering::SeqCst) {
                        while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                            let _ = TranslateMessage(&msg);
                            DispatchMessageW(&msg);
                        }
                        std::thread::sleep(std::time::Duration::from_millis(20));
                    }
                    let _ = DestroyWindow(d);
                });
                std::thread::sleep(std::time::Duration::from_millis(600));
            }
            // "desktop": like the user clicking the desktop after using the window: the main
            // window is brought to the front, then the desktop (another process) takes the focus.
            let mut steps = Vec::new();
            if desktop.unwrap_or(false) {
                unsafe {
                    use windows::Win32::System::Threading::{AttachThreadInput, GetCurrentThreadId};
                    use windows::Win32::UI::WindowsAndMessaging::*;
                    let h = windows::Win32::Foundation::HWND(hwnd as *mut _);
                    let fg = GetForegroundWindow();
                    let them = GetWindowThreadProcessId(fg, None);
                    let me = GetCurrentThreadId();
                    let _ = AttachThreadInput(me, them, true);
                    let _ = SetForegroundWindow(h);
                    let _ = AttachThreadInput(me, them, false);
                    std::thread::sleep(std::time::Duration::from_millis(700));
                    steps.push(format!("front={}", GetForegroundWindow() == h));
                    let shell = GetShellWindow();
                    let _ = SetForegroundWindow(shell);
                    std::thread::sleep(std::time::Duration::from_millis(900));
                    steps.push(format!("desktop={}", GetForegroundWindow() == shell));
                }
            }
            let active = unsafe { windows::Win32::UI::WindowsAndMessaging::GetForegroundWindow().0 as isize == hwnd };
            let before = cpu();
            let resize = resize.unwrap_or(false);
            std::thread::spawn(move || unsafe {
                use windows::Win32::UI::WindowsAndMessaging::{GetWindowRect, SetWindowPos, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOZORDER};
                let h = windows::Win32::Foundation::HWND(hwnd as *mut _);
                let mut r = windows::Win32::Foundation::RECT::default();
                let _ = GetWindowRect(h, &mut r);
                let (w, hh) = (r.right - r.left, r.bottom - r.top);
                // Narrower halfway (the video keeps its size, with bars), back at the end.
                if resize {
                    std::thread::sleep(std::time::Duration::from_secs_f64(seconds / 2.0));
                    let _ = SetWindowPos(h, None, 0, 0, w * 6 / 10, hh, SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE);
                    std::thread::sleep(std::time::Duration::from_secs_f64(seconds / 2.0));
                } else {
                    std::thread::sleep(std::time::Duration::from_secs_f64(seconds));
                }
                record::stop();
                if resize {
                    std::thread::sleep(std::time::Duration::from_millis(300));
                    let _ = SetWindowPos(h, None, 0, 0, w, hh, SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE);
                }
            });
            let opts = record::Options { quality, hevc, system_audio: sound, mic: false, countdown: 0, cursor: true };
            let result = record::record(record::Source::Window(windows::Win32::Foundation::HWND(hwnd as *mut _)), &path, opts);
            let used = cpu() - before;
            decoy.store(false, std::sync::atomic::Ordering::SeqCst);
            let done = result?;
            Ok(serde_json::json!({ "active": active, "steps": steps.join(" "), "seconds": done.seconds, "bytes": done.bytes, "width": done.size.0, "height": done.size.1, "fps": done.fps, "cpuMs": used, "path": done.path, "dropped": done.dropped, "lowered": done.lowered, "hevc": done.hevc }))
        })
        .await;
    }
    #[allow(unreachable_code)]
    {
        let _ = (app, quality, seconds, sound, resize, inactive, desktop, window);
        Err("仅 Windows 版可用".into())
    }
}

/// Extra windows must start WebView2 with the main window's browser arguments: a second set of
/// arguments in the same process fails (0x8007139F).
fn browser_args(app: &AppHandle) -> Option<String> {
    app.config().app.windows.iter().find(|w| w.label == "main").and_then(|w| w.additional_browser_args.clone())
}

/// Keep one full-resolution source. The preview is also the original PNG when k == 1.
struct LongShot {
    id: u32,
    rgba: Arc<Vec<u8>>,
    w: u32,
    h: u32,
    preview: Vec<u8>,
    pane: (u32, u32),
    full_preview: bool,
    note: &'static str,
}

static LONG: std::sync::Mutex<Option<Arc<LongShot>>> = std::sync::Mutex::new(None);

impl LongShot {
    #[cfg(windows)]
    fn output_png(&self, rgba: &Arc<Vec<u8>>, w: u32, h: u32) -> Result<std::borrow::Cow<'_, [u8]>, String> {
        if self.full_preview && Arc::ptr_eq(rgba, &self.rgba) && (w, h) == (self.w, self.h) {
            Ok(std::borrow::Cow::Borrowed(&self.preview))
        } else {
            encode_png(w, h, rgba).map(std::borrow::Cow::Owned)
        }
    }

    fn crop(&self, ranges: &[(u32, u32)], (left, right): (u32, u32)) -> Result<(Arc<Vec<u8>>, u32), String> {
        if left >= right || right > self.w {
            return Err("长截图裁剪宽度无效".into());
        }
        let full_width = left == 0 && right == self.w;
        if full_width && ranges == [(0, self.h)] {
            return Ok((self.rgba.clone(), self.h));
        }
        let mut end = 0;
        let mut rows = 0;
        for &(a, b) in ranges {
            if a < end || a >= b || b > self.h { return Err("长截图裁剪范围无效".into()); }
            rows += b - a;
            end = b;
        }
        if rows == 0 { return Err("什么都没留下".into()); }
        let row = self.w as usize * 4;
        let mut out = Vec::new();
        let x0 = left as usize * 4;
        let x1 = right as usize * 4;
        out.try_reserve_exact(rows as usize * (x1 - x0)).map_err(|_| "裁剪长截图时可用内存不足")?;
        for &(a, b) in ranges {
            let strip = &self.rgba[a as usize * row..b as usize * row];
            if full_width {
                out.extend_from_slice(strip);
            } else {
                for line in strip.chunks_exact(row) {
                    out.extend_from_slice(&line[x0..x1]);
                }
            }
        }
        Ok((Arc::new(out), rows))
    }
}

/// The 长截图 window: made (hidden) while the page is still scrolling, so it shows at once.
#[cfg(windows)]
fn long_window(app: &AppHandle) -> Option<tauri::WebviewWindow> {
    // Prewarming and completion may otherwise try to create the same window concurrently.
    static CREATING: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _creating = CREATING.lock().unwrap();
    if let Some(win) = app.get_webview_window("long") {
        return Some(win);
    }
    let mut builder = tauri::WebviewWindowBuilder::new(app, "long", tauri::WebviewUrl::App("index.html".into()));
    if let Some(args) = browser_args(app) {
        builder = builder.additional_browser_args(&args);
    }
    // Frosted like the main window: Acrylic behind a see-through page, its own title bar.
    let win = builder
        .title("长截图")
        .inner_size(680.0, 860.0)
        .min_inner_size(460.0, 380.0)
        .center()
        .decorations(false)
        .transparent(true)
        .shadow(true)
        .effects(tauri::utils::config::WindowEffectsConfig { effects: vec![tauri::window::Effect::Acrylic], ..Default::default() })
        .visible(false)
        .build()
        .ok()?;
    #[cfg(windows)]
    keep_frosted(&win);
    // Closed: the picture (often hundreds of MB) is not needed any more.
    win.on_window_event(|e| {
        if let tauri::WindowEvent::Destroyed = e {
            *LONG.lock().unwrap() = None;
            trim_memory_soon();
        }
    });
    Some(win)
}

/// Bound each axis independently: a very tall image still needs full horizontal detail.
fn preview_steps(w: u32, h: u32) -> (u32, u32) {
    (w.div_ceil(1600).max(1), h.div_ceil(12000).max(1))
}
fn shrink(rgba: &[u8], w: u32, h: u32, (kx, ky): (u32, u32)) -> (Vec<u8>, u32, u32) {
    debug_assert!(kx > 1 || ky > 1);
    let (ow, oh) = (w.div_ceil(kx), h.div_ceil(ky));
    let mut out = vec![0u8; (ow * oh * 4) as usize];
    for oy in 0..oh {
        for ox in 0..ow {
            let mut sum = [0u32; 4];
            let x_end = ((ox + 1) * kx).min(w);
            let y_end = ((oy + 1) * ky).min(h);
            let count = (x_end - ox * kx) * (y_end - oy * ky);
            for y in oy * ky..y_end {
                let row = (y * w * 4) as usize;
                for x in ox * kx..x_end {
                    let i = row + (x * 4) as usize;
                    for c in 0..4 {
                        sum[c] += rgba[i + c] as u32;
                    }
                }
            }
            let o = ((oy * ow + ox) * 4) as usize;
            for c in 0..4 {
                out[o + c] = (sum[c] / count) as u8;
            }
        }
    }
    (out, ow, oh)
}

/// Only encode a second, full-size PNG if the user actually requests it.
#[cfg(windows)]
fn show_long(app: &AppHandle, rgba: Vec<u8>, w: u32, h: u32, pane: (u32, u32), note: &'static str) {
    static NEXT_ID: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(1);
    let steps = preview_steps(w, h);
    let full_preview = steps == (1, 1);
    let preview = if full_preview {
        encode_png(w, h, &rgba)
    } else {
        let (small, sw, sh) = shrink(&rgba, w, h, steps);
        encode_png(sw, sh, &small)
    };
    let preview = match preview {
        Ok(png) => png,
        Err(e) => return report_shot_error(app, "生成长截图失败", Err(e)),
    };
    if let Some(win) = long_window(app) {
        let id = NEXT_ID.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        *LONG.lock().unwrap() = Some(Arc::new(LongShot { id, rgba: Arc::new(rgba), w, h, preview, pane, note, full_preview }));
        let _ = win.emit_to("long", "long-ready", ());
        let _ = win.unminimize();
        let _ = win.show();
        let _ = win.set_focus();
    } else {
        report_shot_error(app, "打开长截图失败", Err("无法创建长截图窗口".into()));
    }
}

/// Little-endian width, height, snapshot ID, UTF-8 note length, left & right edges, then the note and preview PNG.
#[tauri::command]
fn long_image() -> Result<Response, String> {
    let l = LONG.lock().unwrap().clone().ok_or("没有长截图")?;
    let mut body = Vec::with_capacity(24 + l.note.len() + l.preview.len());
    body.extend_from_slice(&l.w.to_le_bytes());
    body.extend_from_slice(&l.h.to_le_bytes());
    body.extend_from_slice(&l.id.to_le_bytes());
    body.extend_from_slice(&(l.note.len() as u32).to_le_bytes());
    body.extend_from_slice(&l.pane.0.to_le_bytes());
    body.extend_from_slice(&l.pane.1.to_le_bytes());
    body.extend_from_slice(l.note.as_bytes());
    body.extend_from_slice(&l.preview);
    Ok(Response::new(body))
}

/// Test instances only (started with CATHIDE_TEST_NO_KEY): opens the 长截图 window with a
/// picture from the page, without scrolling anything on the screen.
#[tauri::command]
fn long_test_show(app: AppHandle, request: Request<'_>) -> Result<(), String> {
    test_only()?;
    let (rgba, w, h) = rgba_of(&request)?;
    #[cfg(windows)]
    {
        let rgba = rgba.clone();
        std::thread::spawn(move || show_long(&app, rgba, w, h, (0, w), ""));
    }
    #[cfg(not(windows))]
    let _ = (app, rgba, w, h);
    Ok(())
}

#[tauri::command]
async fn long_action(app: AppHandle, window: tauri::WebviewWindow, id: u32, action: String, ranges: Vec<(u32, u32)>, columns: (u32, u32)) -> Result<(), String> {
    let shot = LONG.lock().unwrap().clone().filter(|l| l.id == id).ok_or("长截图已更新，请重试")?;
    let (rgba, h) = shot.crop(&ranges, columns)?;
    let w = columns.1 - columns.0;
    #[cfg(windows)]
    match action.as_str() {
        "copy" => copy_png(w, h, &rgba, &shot.output_png(&rgba, w, h)?)?,
        "save" => {
            tauri::async_runtime::spawn_blocking(move || save_png(&app, || shot.output_png(&rgba, w, h)))
                .await.map_err(|e| e.to_string())?;
            return Ok(());
        }
        "edit" => send_capture(&app, shot.output_png(&rgba, w, h)?.into_owned(), &[], true)?,
        _ => return Err("不支持的长截图操作".into()),
    }
    #[cfg(not(windows))]
    let _ = (app, action, rgba, w, h);
    if LONG.lock().unwrap().as_ref().is_some_and(|l| l.id == id) {
        let _ = window.close();
    }
    Ok(())
}

#[cfg(windows)]
fn report_shot_error(app: &AppHandle, title: &str, result: Result<(), String>) {
    use tauri_plugin_dialog::{DialogExt, MessageDialogKind};
    if let Err(e) = result {
        app.dialog().message(e).title(title).kind(MessageDialogKind::Error).show(|_| {});
    }
}

/// 保存 (and the pin's 另存为): a PNG where the user picks, starting in the folder used last.
#[cfg(windows)]
fn save_shot(app: &AppHandle, rgba: &[u8], width: u32, height: u32) {
    save_png(app, || encode_png(width, height, rgba));
}

#[cfg(windows)]
fn save_png<T: AsRef<[u8]>>(app: &AppHandle, encode: impl FnOnce() -> Result<T, String>) {
    use tauri_plugin_dialog::DialogExt;
    let mut dialog = app.dialog().file().set_title("保存截图").set_file_name(shot_name()).add_filter("PNG 图片", &["png"]);
    let last = shot_dir_file(app).and_then(|f| std::fs::read_to_string(f).ok()).map(PathBuf::from).filter(|d| d.is_dir());
    if let Some(dir) = last.or_else(|| app.path().desktop_dir().ok()) {
        dialog = dialog.set_directory(dir);
    }
    if let Some(path) = dialog.blocking_save_file().and_then(|p| p.into_path().ok()) {
        let result = encode().and_then(|png| save_bytes(&path, png.as_ref()));
        if result.is_ok() {
            if let Some(dir) = path.parent() {
                save_data(shot_dir_file(app), dir.to_string_lossy().as_bytes());
            }
        }
        report_shot_error(app, "保存截图失败", result);
    }
}

/// Folder for the file 智能压缩 puts on the clipboard; replaced each time, removed on exit.
fn compressed_dir() -> PathBuf {
    std::env::temp_dir().join("CatHide-compressed")
}

/// 智能压缩 → 复制: writes the compressed file to a temporary folder and puts it on the
/// clipboard as a file (chat apps paste the small file itself), plus the PNG data for apps that
/// only take pictures. Body: the file; header x-name: its file name.
#[tauri::command]
fn copy_compressed(request: Request<'_>) -> Result<(), String> {
    let InvokeBody::Raw(bytes) = request.body() else { return Err("没有收到文件".into()) };
    let name = request
        .headers()
        .get("x-name")
        .and_then(|v| v.to_str().ok())
        .map(percent_decode)
        .filter(|n| !n.is_empty() && !n.starts_with('.') && !n.contains(['/', '\\', ':', '*', '?', '"', '<', '>', '|']))
        .ok_or("文件名无效")?;
    let dir = compressed_dir();
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let path = dir.join(&name);
    std::fs::write(&path, bytes).map_err(|e| format!("写入临时文件失败：{e}"))?;
    #[cfg(windows)]
    clipboard_file(&path, name.to_ascii_lowercase().ends_with(".png").then_some(bytes.as_slice()))?;
    Ok(())
}

#[cfg(windows)]
fn file_drop_bytes(path: &Path) -> Vec<u8> {
    use std::os::windows::ffi::OsStrExt;

    // DROPFILES is five 32-bit fields. pFiles = 20 bytes, fWide = TRUE.
    let mut bytes = Vec::from([0u8; 20]);
    bytes[0] = 20;
    bytes[16] = 1;
    bytes.extend(path.as_os_str().encode_wide().chain([0, 0]).flat_map(u16::to_le_bytes));
    bytes
}

#[cfg(windows)]
fn clipboard_file(path: &Path, png: Option<&[u8]>) -> Result<(), String> {
    const CF_HDROP: u32 = 15;
    let drop = file_drop_bytes(path);
    let file = Clip::Id(CF_HDROP, &drop);
    match png {
        Some(png) => set_clipboard(&[file, Clip::Named("PNG", png)]),
        None => set_clipboard(&[file]),
    }
}

/// A screenshot on the clipboard: "PNG" (browsers, Office, chat apps) plus a plain bitmap for
/// older programs such as Paint.
#[cfg(windows)]
fn clipboard_image(width: u32, height: u32, rgba: &[u8]) -> Result<(), String> {
    copy_png(width, height, rgba, &encode_png(width, height, rgba)?)
}

#[cfg(windows)]
fn copy_png(width: u32, height: u32, rgba: &[u8], png: &[u8]) -> Result<(), String> {
    set_clipboard(&[Clip::Named("PNG", png), Clip::Bitmap(width, height, rgba)])
}

#[cfg(windows)]
fn dib_size(width: u32, height: u32, bytes: usize) -> Result<usize, String> {
    if width == 0 || height == 0 || width > i32::MAX as u32 || height > i32::MAX as u32
        || u64::from(width) * u64::from(height) * 4 != bytes as u64 || bytes > isize::MAX as usize - 40 {
        return Err("图片尺寸和数据不符".into());
    }
    Ok(40 + bytes)
}

/// Write bottom-up BGRA directly into the destination allocation.
#[cfg(windows)]
fn clipboard_dib(width: u32, height: u32, rgba: &[u8], dib: &mut [u8]) {
    let (header, pixels) = dib.split_at_mut(40);
    header[..4].copy_from_slice(&40u32.to_le_bytes());
    header[4..8].copy_from_slice(&width.to_le_bytes());
    header[8..12].copy_from_slice(&height.to_le_bytes());
    header[12..16].copy_from_slice(&[1, 0, 32, 0]);
    header[16..].fill(0);
    let stride = width as usize * 4;
    for (src, dst) in rgba.chunks_exact(stride).rev().zip(pixels.chunks_exact_mut(stride)) {
        for (px, out) in src.as_chunks::<4>().0.iter().zip(dst.as_chunks_mut::<4>().0) {
            *out = [px[2], px[1], px[0], 255];
        }
    }
}

#[cfg(windows)]
#[derive(Clone, Copy)]
enum Clip<'a> {
    Id(u32, &'a [u8]),
    Named(&'static str, &'a [u8]),
    Bitmap(u32, u32, &'a [u8]),
}

#[cfg(windows)]
struct ClipboardBlock(windows::Win32::Foundation::HGLOBAL);

#[cfg(windows)]
impl Drop for ClipboardBlock {
    fn drop(&mut self) {
        unsafe { let _ = windows::Win32::Foundation::GlobalFree(Some(self.0)); }
    }
}

#[cfg(windows)]
impl Clip<'_> {
    fn prepare(self) -> Result<(u32, ClipboardBlock), String> {
        use windows::core::HSTRING;
        use windows::Win32::System::DataExchange::RegisterClipboardFormatW;
        use windows::Win32::System::Memory::{GlobalAlloc, GlobalLock, GlobalUnlock, GMEM_MOVEABLE, GMEM_ZEROINIT};

        const CF_DIB: u32 = 8;
        unsafe {
            let (id, size) = match self {
                Clip::Id(id, bytes) => (id, bytes.len()),
                Clip::Named(name, bytes) => (RegisterClipboardFormatW(&HSTRING::from(name)), bytes.len()),
                Clip::Bitmap(w, h, rgba) => (CF_DIB, dib_size(w, h, rgba.len())?),
            };
            if id == 0 { return Err("无法注册剪贴板格式".into()); }
            let block = ClipboardBlock(GlobalAlloc(GMEM_MOVEABLE | GMEM_ZEROINIT, size).map_err(|e| e.to_string())?);
            let p = GlobalLock(block.0) as *mut u8;
            if p.is_null() { return Err("剪贴板内存不足".into()); }
            // The initialized block stays locked until the entire format is ready.
            let dest = std::slice::from_raw_parts_mut(p, size);
            match self {
                Clip::Id(_, bytes) | Clip::Named(_, bytes) => dest.copy_from_slice(bytes),
                Clip::Bitmap(w, h, rgba) => clipboard_dib(w, h, rgba, dest),
            }
            let _ = GlobalUnlock(block.0);
            Ok((id, block))
        }
    }
}

/// Replaces the clipboard with these formats.
#[cfg(windows)]
fn set_clipboard(items: &[Clip<'_>]) -> Result<(), String> {
    write_clipboard(items, None)
}

/// A temporary selection copy must not overwrite anything copied since.
/// The sequence check and the write share the same exclusive clipboard lock.
#[cfg(windows)]
fn write_clipboard(items: &[Clip<'_>], expected: Option<u32>) -> Result<(), String> {
    use windows::Win32::Foundation::HANDLE;
    use windows::Win32::System::DataExchange::{CloseClipboard, EmptyClipboard, GetClipboardSequenceNumber, OpenClipboard, SetClipboardData};
    use windows::Win32::UI::WindowsAndMessaging::{CreateWindowExW, DestroyWindow, HWND_MESSAGE, WINDOW_EX_STYLE, WINDOW_STYLE};
    // Prepare every format before emptying the clipboard or blocking other applications.
    let prepared = items.iter().copied().map(Clip::prepare).collect::<Result<Vec<_>, _>>()?;
    unsafe {
        // The selection window has closed. Use a thread-local owner for EmptyClipboard.
        let owner = CreateWindowExW(WINDOW_EX_STYLE(0), windows::core::w!("STATIC"), None, WINDOW_STYLE(0),
            0, 0, 0, 0, Some(HWND_MESSAGE), None, None, None).map_err(|e| e.to_string())?;
        let result = (|| {
            for attempt in 0..6 {
                if OpenClipboard(Some(owner)).is_ok() { break; }
                if attempt == 5 { return Err("剪贴板正被其他程序占用，请稍后再试".into()); }
                std::thread::sleep(std::time::Duration::from_millis(15));
            }
            let result = (|| {
                if expected.is_some_and(|seq| seq != GetClipboardSequenceNumber()) {
                    return Err("剪贴板已更新".into());
                }
                EmptyClipboard().map_err(|e| e.to_string())?;
                for (id, block) in prepared {
                    SetClipboardData(id, Some(HANDLE(block.0.0))).map_err(|e| e.to_string())?;
                    std::mem::forget(block); // Ownership passed to Windows.
                }
                Ok(())
            })();
            let _ = CloseClipboard();
            result
        })();
        let _ = DestroyWindow(owner);
        result
    }
}

/// App-wide switches kept next to the app's other local data (the theme and shortcuts live in
/// the page's storage; these are needed before any page exists).
#[derive(serde::Serialize, serde::Deserialize, Clone)]
#[serde(default)]
struct Prefs {
    /// Icon in the notification area.
    tray: bool,
    /// 自动检查更新 (off unless the user turns it on).
    auto_update: bool,
    /// Separate consent: checking alone never restarts the application.
    background_install: bool,
    /// Legacy timestamp used until the first separate check stamp is written.
    last_check: u64,
    /// 在管理员窗口里也能用快捷键: the elevated helper (elevate.rs) holds the hotkeys.
    admin_hotkeys: bool,
    /// The exe the helper's scheduled task starts (it must be this one).
    admin_exe: String,
    /// Index into the recording preset table.
    rec_quality: u8,
    rec_hevc: bool,
    /// 录屏声音: what the speakers play, and / or the microphone.
    rec_system: bool,
    rec_mic: bool,
    /// Where recordings go; empty = Videos\猫猫藏藏.
    rec_dir: String,
    /// 倒计时 before a recording starts, in seconds (0 = none).
    rec_countdown: u32,
    /// The mouse in recordings: 0 pointer, 1 pointer and clicks, 2 none.
    rec_cursor: u8,
    /// Shared with the editor for OCR, translation, colors and automatic masking. Empty = OTPLREAC.
    snip_keys: Vec<u16>,
}

impl Default for Prefs {
    fn default() -> Self {
        Prefs { tray: true, auto_update: false, background_install: false, last_check: 0, admin_hotkeys: false, admin_exe: String::new(), rec_quality: 1, rec_hevc: false, rec_system: true, rec_mic: false, rec_dir: String::new(), rec_countdown: 0, rec_cursor: 0, snip_keys: Vec::new() }
    }
}

impl Prefs {
    /// The helper is turned on and its task starts this exe (moved elsewhere: ask again).
    #[cfg(windows)]
    fn admin_ready(&self) -> bool {
        self.admin_hotkeys && elevate::own_exe().is_some_and(|e| e == self.admin_exe)
    }
}

impl Prefs {
    fn file(app: &AppHandle) -> Option<PathBuf> {
        if test_only().is_ok() {
            return std::env::temp_dir().canonicalize().ok().map(|d| d.join("cathide-test-prefs.json"));
        }
        app.path().app_local_data_dir().ok().map(|d| d.join("prefs.json"))
    }

    fn load(app: &AppHandle) -> Prefs {
        Self::file(app).and_then(|f| std::fs::read(f).ok()).and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
    }

    fn save(&self, app: &AppHandle) -> bool {
        save_data(Self::file(app), &serde_json::to_vec(self).unwrap_or_default())
    }

    fn apply(&self, app: &AppHandle) {
        if let Some(tray) = app.tray_by_id("main") {
            let _ = tray.set_visible(self.tray);
        }
        #[cfg(windows)]
        snip::set_keys(self.snip_keys());
    }

    /// The overlay's keys: the saved ones when they make sense, else the defaults.
    #[cfg(windows)]
    fn snip_keys(&self) -> [u16; 8] {
        let mut k = snip::KEY_DEFAULTS;
        let n = self.snip_keys.len();
        if matches!(n, 6..=8) && unique_letters(&self.snip_keys) {
            k[..n].copy_from_slice(&self.snip_keys);
            // An old overlay-only mask key may collide with a fixed editor tool. Repair
            // just the conflicting slot. Older lists may already use A or C.
            for i in SHARED_KEYS {
                if editor_tool(k[i]) || (i >= n && k[..i].contains(&k[i])) {
                    k[i] = std::iter::once(snip::KEY_DEFAULTS[i])
                        .chain((b'A'..=b'Z').map(u16::from))
                        .find(|v| !k.contains(v) && !editor_tool(*v)).unwrap();
                }
            }
        }
        k
    }
}

/// Launch at sign-in: a value under HKCU\...\Run, starting CatHide in the tray (no window).
#[cfg(windows)]
mod autostart {
    use windows::core::{w, HSTRING, PCWSTR};
    use windows::Win32::System::Registry::{RegDeleteKeyValueW, RegGetValueW, RegSetKeyValueW, HKEY_CURRENT_USER, REG_SZ, RRF_RT_REG_SZ};
    const KEY: PCWSTR = w!("Software\\Microsoft\\Windows\\CurrentVersion\\Run");
    const NAME: PCWSTR = w!("CatHide");
    pub const ARG: &str = "--tray";

    pub fn enabled() -> bool {
        unsafe { RegGetValueW(HKEY_CURRENT_USER, KEY, NAME, RRF_RT_REG_SZ, None, None, None).is_ok() }
    }

    pub fn set(on: bool) -> Result<(), String> {
        unsafe {
            if on {
                let exe = std::env::current_exe().map_err(|e| e.to_string())?;
                let command = format!("\"{}\" {ARG}", exe.display());
                let wide: Vec<u16> = command.encode_utf16().chain([0]).collect();
                RegSetKeyValueW(HKEY_CURRENT_USER, KEY, NAME, REG_SZ.0, Some(wide.as_ptr() as *const _), (wide.len() * 2) as u32)
                    .ok()
                    .map_err(|e| e.message())
            } else {
                let e = RegDeleteKeyValueW(HKEY_CURRENT_USER, KEY, NAME);
                if e.is_ok() || !enabled() { Ok(()) } else { Err(HSTRING::from(e.to_hresult().message()).to_string()) }
            }
        }
    }
}

#[derive(serde::Serialize)]
struct PrefsState {
    tray: bool,
    autostart: bool,
    #[serde(rename = "autoUpdate")]
    auto_update: bool,
    #[serde(rename = "backgroundInstall")]
    background_install: bool,
    /// 在管理员窗口里也能用快捷键.
    #[serde(rename = "adminHotkeys")]
    admin_hotkeys: bool,
    #[cfg(windows)]
    #[serde(rename = "recProfiles")]
    rec_profiles: record::Profiles,
    #[serde(rename = "recHevc")]
    rec_hevc: bool,
    #[serde(rename = "recQuality")]
    rec_quality: u8,
    #[serde(rename = "recSystem")]
    rec_system: bool,
    #[serde(rename = "recMic")]
    rec_mic: bool,
    /// Where recordings are saved, and whether the user chose it (not the default).
    #[serde(rename = "recDir")]
    rec_dir: String,
    #[serde(rename = "recDirCustom")]
    rec_dir_custom: bool,
    #[serde(rename = "recCountdown")]
    rec_countdown: u32,
    #[serde(rename = "recCursor")]
    rec_cursor: u8,
    /// The screenshot overlay's seven function keys (A–Z / 0–9 codes).
    #[serde(rename = "snipKeys")]
    snip_keys: Vec<u16>,
    version: String,
}

fn prefs_state(p: &Prefs) -> PrefsState {
    #[cfg(windows)]
    let autostart = autostart::enabled();
    #[cfg(not(windows))]
    let autostart = false;
    #[cfg(windows)]
    let version = update::current();
    #[cfg(not(windows))]
    let version = env!("CARGO_PKG_VERSION").to_string();
    #[cfg(windows)]
    let admin_hotkeys = p.admin_ready();
    #[cfg(not(windows))]
    let admin_hotkeys = false;
    let rec_dir = APP.get().and_then(|app| record_dir(app, p)).map(|d| d.display().to_string()).unwrap_or_default();
    PrefsState {
        #[cfg(windows)]
        rec_profiles: record::profiles(p.rec_system || p.rec_mic),
        rec_hevc: p.rec_hevc,
        tray: p.tray, autostart, auto_update: p.auto_update, background_install: p.auto_update && p.background_install, admin_hotkeys, rec_quality: p.rec_quality, rec_system: p.rec_system, rec_mic: p.rec_mic, rec_dir, rec_dir_custom: !p.rec_dir.is_empty(), rec_countdown: p.rec_countdown, rec_cursor: p.rec_cursor, snip_keys: snip_keys_of(p), version }
}

/// Turns 在管理员窗口里也能用快捷键 on (asks for administrator rights once, to create the
/// helper's scheduled task) or off.
#[tauri::command]
async fn set_admin_hotkeys(app: AppHandle, on: bool) -> Result<PrefsState, String> {
    #[cfg(windows)]
    {
        let owner = app.get_webview_window("main").and_then(|w| w.hwnd().ok()).map(|h| h.0 as isize);
        let handle = app.clone();
        return on_own_thread(move || {
            let mut p = Prefs::load(&handle);
            if on {
                elevate::install(owner.map(|h| windows::Win32::Foundation::HWND(h as *mut _)))?;
                p.admin_hotkeys = true;
                p.admin_exe = elevate::own_exe().unwrap_or_default();
                p.save(&handle);
                elevate::launch();
                // The helper says it is ready within a second or two.
                for _ in 0..50 {
                    if snip::helper_active() {
                        break;
                    }
                    std::thread::sleep(std::time::Duration::from_millis(100));
                }
                if !snip::helper_active() {
                    return Err("已开启，但快捷键助手没有启动，重新打开猫猫藏藏后再试。".into());
                }
            } else {
                p.admin_hotkeys = false;
                p.save(&handle);
                snip::helper_off();
            }
            Ok(prefs_state(&p))
        })
        .await;
    }
    #[allow(unreachable_code)]
    {
        let _ = (app, on);
        Err("仅 Windows 版可用".into())
    }
}

#[tauri::command]
fn app_prefs(app: AppHandle) -> PrefsState {
    prefs_state(&Prefs::load(&app))
}

/// Changes one switch: "tray", "autostart" or "autoUpdate".
#[tauri::command]
fn set_app_pref(app: AppHandle, name: String, on: bool) -> Result<PrefsState, String> {
    let mut p = Prefs::load(&app);
    #[cfg(windows)]
    let auto_was_on = p.background_install && p.auto_update;
    match name.as_str() {
        "tray" => p.tray = on,
        "autoUpdate" => {
            p.auto_update = on;
            if !on { p.background_install = false; }
        }
        "backgroundInstall" => {
            p.background_install = on;
            if on { p.auto_update = true; }
        }
        #[cfg(windows)]
        "autostart" => autostart::set(on)?,
        _ => return Err("未知的设置".into()),
    }
    p.save(&app);
    p.apply(&app);
    #[cfg(windows)]
    if !auto_was_on && p.auto_update && p.background_install && UPDATE.lock().unwrap().is_none() {
        *CHECK_STAMP.lock().unwrap() = Some(update::CheckStamp::Regular(0));
    }
    #[cfg(windows)]
    if let Some(worker) = UPDATE_WORKER.get() { worker.unpark(); }
    Ok(prefs_state(&p))
}

/// Check encoders off the UI thread and only when the recording pane opens.
#[tauri::command]
async fn recording_support() -> Result<serde_json::Value, String> {
    #[cfg(windows)]
    {
        let (hevc, effective) = on_own_thread(record::encoder_support).await?;
        Ok(serde_json::json!({ "hevc": hevc, "effective": effective }))
    }
    #[cfg(not(windows))]
    { Err("当前系统不支持录屏。".into()) }
}

/// 录屏 settings: 画质, the sound (system / microphone, either, both or none), the
/// 倒计时 (seconds) and the mouse (0 pointer, 1 pointer and clicks, 2 none).
#[tauri::command]
fn set_record_prefs(app: AppHandle, quality: u8, system: bool, mic: bool, countdown: u32, cursor: u8, hevc: Option<bool>) -> Result<PrefsState, String> {
    let mut p = Prefs::load(&app);
    #[cfg(windows)]
    { p.rec_quality = record::quality_index(quality); }
    #[cfg(not(windows))]
    { p.rec_quality = quality; }
    if let Some(enabled) = hevc { p.rec_hevc = enabled; }
    p.rec_system = system;
    p.rec_mic = mic;
    p.rec_countdown = countdown.min(10);
    p.rec_cursor = cursor.min(2);
    if !p.save(&app) { return Err("录屏设置未保存，请检查磁盘空间和写入权限。".into()); }
    Ok(prefs_state(&p))
}

const SHARED_KEYS: [usize; 4] = [0, 1, 6, 7];

fn editor_tool(key: u16) -> bool {
    b"BRE".map(u16::from).contains(&key)
}

fn valid_snip_keys(k: &[u16]) -> bool {
    k.len() == 8 && unique_letters(k) && SHARED_KEYS.iter().all(|&i| !editor_tool(k[i]))
}

fn unique_letters(k: &[u16]) -> bool {
    // Zero means deliberately unbound. Only assigned letters/digits must be unique.
    k.iter().enumerate().all(|(i, &v)| {
        v == 0 || (matches!(v, 48..=57 | 65..=90) && !k[..i].contains(&v))
    })
}

fn snip_keys_of(p: &Prefs) -> Vec<u16> {
    #[cfg(windows)]
    return p.snip_keys().to_vec();
    #[allow(unreachable_code)]
    {
        let _ = p;
        b"OTPLREAC".iter().map(|&c| c as u16).collect()
    }
}

/// Eight overlay actions. A zero disables one key and an empty stored list restores all defaults.
#[tauri::command]
fn set_snip_keys(app: AppHandle, keys: Vec<u16>) -> Result<PrefsState, String> {
    if !valid_snip_keys(&keys) {
        return Err("每个功能要用不同的一个字母或数字键".into());
    }
    let mut p = Prefs::load(&app);
    p.snip_keys = if keys == b"OTPLREAC".iter().map(|&c| c as u16).collect::<Vec<_>>() { Vec::new() } else { keys };
    p.save(&app);
    if Prefs::load(&app).snip_keys != p.snip_keys {
        return Err("功能按键保存失败，请检查设置目录的写入权限".into());
    }
    p.apply(&app);
    Ok(prefs_state(&p))
}

/// Videos\猫猫藏藏 (the desktop when there is no Videos folder).
fn default_record_dir(app: &AppHandle) -> Option<PathBuf> {
    app.path().video_dir().or_else(|_| app.path().desktop_dir()).ok().map(|d| d.join("猫猫藏藏"))
}

/// Where recordings are saved: the folder chosen in 设置 → 录屏, or the default.
fn record_dir(app: &AppHandle, p: &Prefs) -> Option<PathBuf> {
    if p.rec_dir.is_empty() {
        default_record_dir(app)
    } else {
        Some(PathBuf::from(&p.rec_dir))
    }
}

/// 录屏 → 保存位置 → 更改…: picks a folder (the default again counts as no choice).
#[tauri::command]
async fn pick_record_dir(app: AppHandle) -> Result<PrefsState, String> {
    let handle = app.clone();
    on_own_thread(move || {
        use tauri_plugin_dialog::DialogExt;
        let mut p = Prefs::load(&handle);
        let mut dialog = handle.dialog().file().set_title("录屏保存位置");
        if let Some(dir) = record_dir(&handle, &p).filter(|d| d.is_dir()) {
            dialog = dialog.set_directory(dir);
        }
        if let Some(dir) = dialog.blocking_pick_folder().and_then(|d| d.into_path().ok()) {
            p.rec_dir = if Some(&dir) == default_record_dir(&handle).as_ref() { String::new() } else { dir.display().to_string() };
            p.save(&handle);
        }
        Ok(prefs_state(&p))
    })
    .await
}

/// 录屏 → 保存位置 back to Videos\猫猫藏藏.
#[tauri::command]
fn reset_record_dir(app: AppHandle) -> PrefsState {
    let mut p = Prefs::load(&app);
    p.rec_dir.clear();
    p.save(&app);
    prefs_state(&p)
}

/// 录屏 → 保存位置 → 打开: the folder in Explorer (made first if it isn't there yet).
#[tauri::command]
fn open_record_dir(app: AppHandle) -> Result<(), String> {
    let dir = record_dir(&app, &Prefs::load(&app)).ok_or("找不到保存位置")?;
    std::fs::create_dir_all(&dir).map_err(|e| format!("没法打开 {}：{e}", dir.display()))?;
    std::process::Command::new("explorer").arg(&dir).spawn().map_err(|e| e.to_string())?;
    Ok(())
}

/// The screenshot hotkey, saved next to the app's other local data. Default F1, like the Mac app.
#[derive(serde::Serialize, serde::Deserialize, Clone)]
struct Hotkey {
    /// RegisterHotKey modifier bits: 1 Alt, 2 Ctrl, 4 Shift, 8 Win.
    mods: u32,
    /// Windows virtual-key code; 0 = no hotkey.
    vk: u32,
    /// What the user sees, e.g. "Ctrl+Shift+A".
    label: String,
}

impl Hotkey {
    fn file(app: &AppHandle) -> Option<PathBuf> {
        if test_only().is_ok() { return Some(std::env::temp_dir().join("cathide-test-hotkey.json")); }
        app.path().app_local_data_dir().ok().map(|d| d.join("hotkey.json"))
    }

    fn load(app: &AppHandle) -> Hotkey {
        Self::file(app)
            .and_then(|f| std::fs::read(f).ok())
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or(Hotkey { mods: 0, vk: 0x70, label: "F1".into() })
    }

    /// The 划词翻译 hotkey: default Ctrl+Alt+D (Alt+D alone is the browsers' address bar).
    fn selection_file(app: &AppHandle) -> Option<PathBuf> {
        if test_only().is_ok() { return Some(std::env::temp_dir().join("cathide-test-selection-hotkey.json")); }
        app.path().app_local_data_dir().ok().map(|d| d.join("selection-hotkey.json"))
    }

    fn load_selection(app: &AppHandle) -> Hotkey {
        Self::selection_file(app)
            .and_then(|f| std::fs::read(f).ok())
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or(Hotkey { mods: 3, vk: 0x44, label: "Ctrl+Alt+D".into() })
    }

    fn save_selection(&self, app: &AppHandle) {
        save_data(Self::selection_file(app), &serde_json::to_vec(self).unwrap_or_default());
    }

    fn save(&self, app: &AppHandle) {
        save_data(Self::file(app), &serde_json::to_vec(self).unwrap_or_default());
    }
}

#[derive(serde::Serialize)]
struct HotkeyState {
    label: String,
    enabled: bool,
    /// Registered with Windows (false: another program owns this combination).
    ok: bool,
}

/// The screenshot hotkey as the tray menu shows it beside 截图 (empty when there is none).
static SHOT_KEY: std::sync::Mutex<String> = std::sync::Mutex::new(String::new());

/// Tray menu label and tooltip for the current hotkey.
#[cfg(windows)]
fn show_hotkey(app: &AppHandle, key: &Hotkey, ok: bool) {
    *SHOT_KEY.lock().unwrap() = if key.vk != 0 && ok { key.label.clone() } else { String::new() };
    if let Some(tray) = app.tray_by_id("main") {
        let tip = if key.vk != 0 && !ok { format!("猫猫藏藏 · 快捷键 {} 不可用", key.label) } else { "猫猫藏藏".into() };
        let _ = tray.set_tooltip(Some(tip));
    }
}

#[tauri::command]
fn snip_hotkey(app: AppHandle) -> Option<HotkeyState> {
    #[cfg(windows)]
    {
        let key = Hotkey::load(&app);
        return Some(HotkeyState { enabled: key.vk != 0, ok: key.vk == 0 || snip::hotkey_registered(), label: key.label });
    }
    #[allow(unreachable_code)]
    {
        let _ = app;
        None
    }
}

fn change_shortcut(app: AppHandle, mods: u32, vk: Option<u32>, label: String, save: bool, selection: bool) -> Option<HotkeyState> {
    #[cfg(windows)]
    {
        let key = match vk {
            Some(vk) => Hotkey { mods, vk, label },
            None if selection => Hotkey::load_selection(&app),
            None => Hotkey::load(&app),
        };
        let ok = if selection {
            snip::set_selection_hotkey(key.mods, key.vk)
        } else {
            snip::set_hotkey(key.mods, key.vk)
        };
        if save {
            if selection {
                key.save_selection(&app);
            } else {
                key.save(&app);
            }
        }
        if !selection {
            show_hotkey(&app, &key, ok);
        }
        Some(HotkeyState { enabled: key.vk != 0, ok: key.vk == 0 || ok, label: key.label })
    }
    #[cfg(not(windows))]
    {
        let _ = (app, mods, vk, label, save, selection);
        None
    }
}

/// Sets the hotkey. `save` false only pauses it (while the settings record a new one) or
/// restores the saved one (`vk` = None).
#[tauri::command]
fn set_snip_hotkey(app: AppHandle, mods: u32, vk: Option<u32>, label: String, save: bool) -> Option<HotkeyState> {
    change_shortcut(app, mods, vk, label, save, false)
}

/// The 划词翻译 hotkey, as `snip_hotkey`.
#[tauri::command]
fn select_hotkey(app: AppHandle) -> Option<HotkeyState> {
    #[cfg(windows)]
    {
        let key = Hotkey::load_selection(&app);
        return Some(HotkeyState { enabled: key.vk != 0, ok: key.vk == 0 || snip::selection_hotkey_registered(), label: key.label });
    }
    #[allow(unreachable_code)]
    {
        let _ = app;
        None
    }
}

/// Sets the 划词翻译 hotkey, as `set_snip_hotkey`.
#[tauri::command]
fn set_select_hotkey(app: AppHandle, mods: u32, vk: Option<u32>, label: String, save: bool) -> Option<HotkeyState> {
    change_shortcut(app, mods, vk, label, save, true)
}

// ---- 划词翻译: the popup beside the mouse ----

/// What the popup shows: "translate" (划词翻译) or "ocr" (识别文字 from a screenshot, editable,
/// with what QR codes in it say).
#[derive(serde::Serialize, Clone, Default)]
struct PopupShow {
    mode: &'static str,
    text: String,
    /// Still reading the picture.
    busy: bool,
    provider: String,
    codes: Vec<String>,
    table: Option<Vec<Vec<String>>>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    review: Vec<table::Review>,
}

/// The popup's content (it may still be loading when it is asked to show).
static POPUP_TEXT: std::sync::Mutex<Option<PopupShow>> = std::sync::Mutex::new(None);

/// The hotkey: the selected text into the popup beside the mouse pointer.
#[cfg(windows)]
fn selection_popup(app: &AppHandle) {
    use windows::Win32::UI::WindowsAndMessaging::GetForegroundWindow;
    let source = unsafe { GetForegroundWindow() };
    if source.is_invalid() { return; }
    let text = selection::selected_text(source).map(|t| t.trim().to_string()).unwrap_or_default();
    if unsafe { GetForegroundWindow() } != source { return; }
    show_popup(app, PopupShow { mode: "translate", text, ..Default::default() }, true);
}

/// 识别文字 from the screenshot: the popup at once (reading…), then the text, editable.
#[cfg(windows)]
fn ocr_popup(app: &AppHandle, shot: snip::Shot) {
    show_popup(app, PopupShow { mode: "ocr", busy: true, ..Default::default() }, true);
    let shown = POPUP_SHOWN.load(std::sync::atomic::Ordering::Relaxed);
    let app = app.clone();
    std::thread::spawn(move || {
        let mut bgra = shot.rgba;
        swap_rb(&mut bgra);
        let (text, codes) = std::thread::scope(|scope| {
            let codes = scope.spawn(|| detect::code_texts(&bgra, shot.width, shot.height));
            let text = translate::read_picture(&bgra, shot.width, shot.height, true);
            (text, codes.join().unwrap_or_default())
        });
        if POPUP_SHOWN.load(std::sync::atomic::Ordering::Relaxed) != shown { return; }
        let show = match text {
            Ok(r) => PopupShow { mode: "ocr", text: r.text, provider: r.provider, table: r.table, review: r.review, codes, busy: false },
            Err(e) => PopupShow { mode: "ocr", provider: e, codes, ..Default::default() },
        };
        show_popup(&app, show, false);
    });
}

#[cfg(windows)]
fn cursor_position() -> windows::Win32::Foundation::POINT {
    use windows::Win32::Foundation::POINT;
    use windows::Win32::UI::WindowsAndMessaging::GetCursorPos;
    let mut at = POINT::default();
    unsafe {
        let _ = GetCursorPos(&mut at);
    }
    at
}

/// Shows the popup with `show` (beside the pointer when `place_it`).
#[cfg(windows)]
fn show_popup(app: &AppHandle, show: PopupShow, place_it: bool) {
    let at = cursor_position();
    *POPUP_TEXT.lock().unwrap() = Some(show.clone());
    POPUP_SHOWN.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let w = match app.get_webview_window("popup") {
        Some(w) => w,
        None => {
            let mut builder = tauri::WebviewWindowBuilder::new(app, "popup", tauri::WebviewUrl::App("index.html".into()));
            if let Some(args) = browser_args(app) {
                builder = builder.additional_browser_args(&args);
            }
            // Acrylic like the main window (a see-through page over it), with Windows' own
            // rounded corners and shadow; frosted even while another window has the focus.
            // Resizable only so Windows draws the Acrylic: fixed_size keeps its edges still.
            let built = builder
                .title("划词翻译")
                .inner_size(POPUP_WIDTH, 220.0)
                .decorations(false)
                .resizable(true)
                .always_on_top(true)
                .skip_taskbar(true)
                .visible(false)
                .focused(true)
                .shadow(true)
                .transparent(true)
                .effects(tauri::utils::config::WindowEffectsConfig { effects: vec![tauri::window::Effect::Acrylic], ..Default::default() })
                .build();
            match built {
                Ok(w) => {
                    keep_frosted(&w);
                    fixed_size(&w);
                    round_corners(&w);
                    w
                }
                Err(_) => return,
            }
        }
    };
    if place_it {
        let scale = w.scale_factor().unwrap_or(1.0);
        let size = w.outer_size().unwrap_or(tauri::PhysicalSize::new((400.0 * scale) as u32, (220.0 * scale) as u32));
        let (x, y) = place(at.x, at.y + (14.0 * scale) as i32, size.width as i32, size.height as i32);
        let _ = w.set_position(tauri::PhysicalPosition::new(x, y));
        let _ = w.show();
        let _ = w.set_focus();
    }
    let _ = w.emit_to("popup", "popup-show", show);
}

/// The popup's width (logical pixels).
const POPUP_WIDTH: f64 = 400.0;

/// 贴到屏幕 from the main window: the picture (raw RGBA; headers x-width, x-height) pinned near
/// the pointer, shrunk to fit the screen when it is larger.
#[tauri::command]
fn pin_image(app: AppHandle, request: Request<'_>) -> Result<(), String> {
    let (rgba, w, h) = rgba_of(&request)?;
    #[cfg(windows)]
    {
        let at = cursor_position();
        let copy_app = app.clone();
        pin::show(
            rgba.clone(),
            w,
            h,
            (at.x - (w as i32).min(600) / 2, at.y - (h as i32).min(400) / 2),
            Arc::new(move |rgba, w, h| report_shot_error(&copy_app, "复制贴图失败", clipboard_image(w, h, rgba))),
            Arc::new(move |rgba, w, h| save_shot(&app, rgba, w, h)),
        );
        Ok(())
    }
    #[cfg(not(windows))]
    {
        let _ = (app, rgba);
        Err("这个平台暂不支持".into())
    }
}

/// Test instances only (CATHIDE_TEST_NO_KEY): opens the screenshot overlay, which selects a
/// rectangle by itself, saves its toolbar strip and closes; or shows the long-capture bar alone.
#[tauri::command]
fn native_glass_test(what: String) -> Result<(), String> {
    test_only()?;
    #[cfg(windows)]
    {
        if what == "snip" {
            snip::test_auto();
            snip::trigger();
        } else if what == "menu" {
            menu::test(None, menu::TEST_OUT);
        } else if what == "tray" {
            menu::test(Some(tray_entries()), "tray-menu.png");
        } else if what == "record" {
            use windows::Win32::UI::WindowsAndMessaging::{GetSystemMetrics, SM_CXSCREEN, SM_CYSCREEN};
            let (w, h) = unsafe { (GetSystemMetrics(SM_CXSCREEN), GetSystemMetrics(SM_CYSCREEN)) };
            record::test_bar(windows::Win32::Foundation::RECT { left: w / 4, top: h / 4, right: w * 3 / 4, bottom: h * 3 / 4 });
        } else if what == "picker" {
            snip::test_picker();
            snip::trigger();
        } else {
            use windows::Win32::UI::WindowsAndMessaging::{GetSystemMetrics, SM_CXSCREEN, SM_CYSCREEN};
            let (w, h) = unsafe { (GetSystemMetrics(SM_CXSCREEN), GetSystemMetrics(SM_CYSCREEN)) };
            long::test_bar(windows::Win32::Foundation::RECT { left: w / 4, top: h / 4, right: w * 3 / 4, bottom: h * 3 / 4 });
        }
    }
    let _ = what;
    Ok(())
}

/// Test instances only (CATHIDE_TEST_NO_KEY): 原位翻译 of a picture (RGBA body, x-width,
/// x-height) as the screenshot overlay draws it, returned as a PNG; nothing is shown.
#[tauri::command]
async fn inplace_preview_test(request: Request<'_>) -> Result<Response, String> {
    test_only()?;
    let (rgba, w, h) = rgba_of(&request)?;
    #[cfg(windows)]
    {
        let rgba = rgba.clone();
        on_own_thread(move || snip::inplace_preview(&rgba, w, h, None)).await.map(Response::new)
    }
    #[cfg(not(windows))]
    Err("这个平台暂不支持".into())
}

/// Test instances only (CATHIDE_TEST_NO_KEY): the real 划词翻译 popup with `text`, as the hotkey
/// would show it (without reading anything from other programs).
#[tauri::command]
fn popup_test_show(app: AppHandle, text: String) -> Result<(), String> {
    test_only()?;
    #[cfg(windows)]
    std::thread::spawn(move || show_popup(&app, PopupShow { mode: "translate", text, ..Default::default() }, true));
    #[cfg(not(windows))]
    let _ = (app, text);
    Ok(())
}

/// The app's light / dark setting ("light", "dark" or "system"), for the native windows' glass.
#[tauri::command]
fn set_ui_theme(app: AppHandle, theme: String) {
    #[cfg(windows)]
    {
        let theme = if theme == "light" || theme == "dark" { theme.as_str() } else { "system" };
        glass::set_theme(theme);
        // The 划词 popup and the 长截图 window follow at once.
        let _ = app.emit("ui-theme", theme);
        // Remembered for starts in the tray, before any page has said (written only when it changes).
        save_data(app.path().app_local_data_dir().ok().map(|d| d.join("theme.txt")), theme.as_bytes());
    }
    #[cfg(not(windows))]
    let _ = (app, theme);
}

/// Opens a link from a QR code in the browser (only web addresses).
#[tauri::command]
fn open_link(url: String) -> Result<(), String> {
    let u = url.trim();
    if !(u.starts_with("https://") || u.starts_with("http://")) {
        return Err("只能打开网址".into());
    }
    #[cfg(windows)]
    return update::open_url(u);
    #[cfg(not(windows))]
    Err("这个平台暂不支持".into())
}

/// Windows turns a window's Acrylic into a flat colour while another window has the focus. Our
/// windows draw their own title bar, so the frame can always say "active" (WM_NCACTIVATE with
/// TRUE): the frosted glass stays when the user clicks elsewhere.
#[cfg(windows)]
fn keep_frosted(w: &tauri::WebviewWindow) {
    use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
    use windows::Win32::UI::Shell::{DefSubclassProc, SetWindowSubclass};
    use windows::Win32::UI::WindowsAndMessaging::WM_NCACTIVATE;
    unsafe extern "system" fn proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM, _id: usize, _data: usize) -> LRESULT {
        if msg == WM_NCACTIVATE {
            return DefSubclassProc(hwnd, msg, WPARAM(1), lp);
        }
        DefSubclassProc(hwnd, msg, wp, lp)
    }
    // Test-only switch for comparing against the plain inactive look.
    if std::env::var_os("CATHIDE_TEST_NO_KEEP_FROST").is_some() {
        return;
    }
    // SetWindowSubclass only works on the thread that owns the window (the event loop): a window
    // rebuilt from the tray is set up from another thread, so this goes through the main thread.
    if let Ok(hwnd) = w.hwnd() {
        let hwnd = hwnd.0 as isize;
        let _ = w.run_on_main_thread(move || unsafe {
            let h = HWND(hwnd as *mut _);
            let _ = SetWindowSubclass(h, Some(proc), 0x4B46_524F, 0);
        });
        // A window shown without ever being activated would stay in the inactive look.
        mark_active(w);
    }
}

/// A window that keeps its sizing frame (Windows draws Acrylic only on a window that has one) but
/// can't be resized by its edges: they are part of the page (hit-testing says client area there)
/// and a press on one starts nothing. The 划词 popup sizes itself to what it shows.
#[cfg(windows)]
fn fixed_size(w: &tauri::WebviewWindow) {
    use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
    use windows::Win32::UI::Shell::{DefSubclassProc, SetWindowSubclass};
    use windows::Win32::UI::WindowsAndMessaging::{HTBOTTOMRIGHT, HTCLIENT, HTLEFT, WM_NCHITTEST, WM_NCLBUTTONDBLCLK, WM_NCLBUTTONDOWN};
    unsafe extern "system" fn proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM, _id: usize, _data: usize) -> LRESULT {
        let edge = |ht: usize| (HTLEFT as usize..=HTBOTTOMRIGHT as usize).contains(&ht);
        if (msg == WM_NCLBUTTONDOWN || msg == WM_NCLBUTTONDBLCLK) && edge(wp.0) {
            return LRESULT(0);
        }
        let r = DefSubclassProc(hwnd, msg, wp, lp);
        if msg == WM_NCHITTEST && edge(r.0 as usize) {
            return LRESULT(HTCLIENT as isize);
        }
        r
    }
    if let Ok(hwnd) = w.hwnd() {
        let hwnd = hwnd.0 as isize;
        let _ = w.run_on_main_thread(move || unsafe {
            let _ = SetWindowSubclass(HWND(hwnd as *mut _), Some(proc), 0x4649_5845, 0);
        });
    }
}

/// Windows 11's rounded corners, asked for: a window without a caption doesn't always get them,
/// and then its Acrylic, its edge and its shadow end in square corners with a ragged shadow.
#[cfg(windows)]
fn round_corners(w: &tauri::WebviewWindow) {
    use windows::Win32::Foundation::HWND;
    use windows::Win32::Graphics::Dwm::{DwmSetWindowAttribute, DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND};
    if let Ok(hwnd) = w.hwnd() {
        let hwnd = hwnd.0 as isize;
        let _ = w.run_on_main_thread(move || unsafe {
            let round = DWMWCP_ROUND.0;
            // Fails before Windows 11 (square corners there anyway): nothing to do.
            let _ = DwmSetWindowAttribute(HWND(hwnd as *mut _), DWMWA_WINDOW_CORNER_PREFERENCE, &round as *const i32 as *const _, std::mem::size_of::<i32>() as u32);
        });
    }
}

/// The frame said "active" again, through our subclass (keep_frosted). Needed after anything that
/// calls DefWindowProc with WM_NCACTIVATE directly: Tauri's set_theme does, to redraw the title
/// bar, and leaves the frame inactive (flat Acrylic) when the window isn't the active one.
#[cfg(windows)]
fn mark_active(w: &tauri::WebviewWindow) {
    use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
    use windows::Win32::UI::WindowsAndMessaging::{SendMessageW, WM_NCACTIVATE};
    if let Ok(hwnd) = w.hwnd() {
        let hwnd = hwnd.0 as isize;
        let _ = w.run_on_main_thread(move || unsafe {
            SendMessageW(HWND(hwnd as *mut _), WM_NCACTIVATE, Some(WPARAM(1)), Some(LPARAM(0)));
        });
    }
}

/// After the window's light / dark changed, DWM sometimes drops its Acrylic for a flat colour
/// (even while the window is the active one) until the backdrop is set again: so it is, when the
/// window has one, and the frame said "active" (see mark_active).
#[cfg(windows)]
fn refrost(w: &tauri::WebviewWindow) {
    use windows::Win32::Foundation::HWND;
    use windows::Win32::Graphics::Dwm::{DwmGetWindowAttribute, DwmSetWindowAttribute, DWMSBT_NONE, DWMSBT_TRANSIENTWINDOW, DWMWA_SYSTEMBACKDROP_TYPE};
    if let Ok(hwnd) = w.hwnd() {
        let hwnd = hwnd.0 as isize;
        let _ = w.run_on_main_thread(move || unsafe {
            let h = HWND(hwnd as *mut _);
            let mut kind = 0i32;
            let size = std::mem::size_of::<i32>() as u32;
            // Fails where Windows has no backdrop types (before Windows 11 22H2): nothing to do.
            if DwmGetWindowAttribute(h, DWMWA_SYSTEMBACKDROP_TYPE, &mut kind as *mut i32 as *mut _, size).is_ok() && kind == DWMSBT_TRANSIENTWINDOW.0 {
                // Off and on again: setting the same kind alone doesn't always bring it back.
                let none = DWMSBT_NONE.0;
                let _ = DwmSetWindowAttribute(h, DWMWA_SYSTEMBACKDROP_TYPE, &none as *const i32 as *const _, size);
                let _ = DwmSetWindowAttribute(h, DWMWA_SYSTEMBACKDROP_TYPE, &kind as *const i32 as *const _, size);
            }
        });
        mark_active(w);
    }
}

/// The window's own light / dark (Acrylic follows it), set from the page: then the frosted look
/// put back (see mark_active).
#[tauri::command]
fn set_window_theme(window: tauri::WebviewWindow, theme: Option<String>) {
    let t = match theme.as_deref() {
        Some("light") => Some(tauri::Theme::Light),
        Some("dark") => Some(tauri::Theme::Dark),
        _ => None,
    };
    let _ = window.set_theme(t);
    #[cfg(windows)]
    refrost(&window);
}

/// Where a `w`×`h` window at (`x`, `y`) fits on that monitor's work area: flipped above the
/// pointer when there is no room below, pushed in from the edges.
#[cfg(windows)]
fn place(x: i32, y: i32, w: i32, h: i32) -> (i32, i32) {
    use windows::Win32::Foundation::POINT;
    use windows::Win32::Graphics::Gdi::{GetMonitorInfoW, MonitorFromPoint, MONITORINFO, MONITOR_DEFAULTTONEAREST};
    let mut info = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
    let area = unsafe {
        let m = MonitorFromPoint(POINT { x, y }, MONITOR_DEFAULTTONEAREST);
        if GetMonitorInfoW(m, &mut info).as_bool() { info.rcWork } else { return (x, y) }
    };
    let mut nx = x - w / 5;
    let mut ny = y;
    if ny + h > area.bottom {
        ny = (y - h - 28).max(area.top);
    }
    nx = nx.clamp(area.left, (area.right - w).max(area.left));
    ny = ny.clamp(area.top, (area.bottom - h).max(area.top));
    (nx, ny)
}

/// The popup page asks what to translate when it has just loaded.
#[tauri::command]
fn popup_text() -> Option<PopupShow> {
    POPUP_TEXT.lock().unwrap().clone()
}

/// The popup fits its content: `height` in CSS pixels; kept on screen.
#[tauri::command]
fn popup_resize(window: tauri::WebviewWindow, height: f64, columns: Option<u32>) {
    #[cfg(windows)]
    {
        let width = (columns.unwrap_or_default().min(6) as f64 * 98.0 + 36.0).max(POPUP_WIDTH);
        let width = window.current_monitor().ok().flatten().map_or(width, |m| {
            width.min(m.size().width as f64 / m.scale_factor() - 20.0)
        });
        let _ = window.set_size(tauri::LogicalSize::new(width.max(320.0), height.clamp(120.0, 560.0)));
        if let (Ok(pos), Ok(size)) = (window.outer_position(), window.outer_size()) {
            let (x, y) = place(pos.x + size.width as i32 / 5, pos.y, size.width as i32, size.height as i32);
            if (x, y) != (pos.x, pos.y) {
                let _ = window.set_position(tauri::PhysicalPosition::new(x, y));
            }
        }
    }
    #[cfg(not(windows))]
    let _ = (window, height, columns);
}

/// Counts the popup's showings: a hide only frees it if it was not shown again meanwhile.
static POPUP_SHOWN: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

#[tauri::command]
fn popup_hide(window: tauri::WebviewWindow) {
    let _ = window.hide();
    // Kept a few minutes for the next selection (it opens at once), then closed: its WebView
    // holds tens of MB that an idle tray app should give back.
    let shown = POPUP_SHOWN.fetch_add(1, std::sync::atomic::Ordering::Relaxed).wrapping_add(1);
    std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_secs(300));
        if POPUP_SHOWN.load(std::sync::atomic::Ordering::Relaxed) == shown && !window.is_visible().unwrap_or(true) {
            let _ = window.destroy();
            #[cfg(windows)]
            trim_memory_soon();
        }
    });
}

/// Translates text typed or selected (划词翻译), streaming "translate-text-partial" {job, text}
/// to the window that asked.
#[tauri::command]
async fn translate_text(window: tauri::WebviewWindow, text: String, job: u32, target: Option<String>) -> Result<serde_json::Value, String> {
    #[cfg(windows)]
    {
        let r = on_own_thread(move || translate::translate_streaming_to(&text, target.as_deref(), &|so_far| drop(window.emit_to(window.label(), "translate-text-partial", serde_json::json!({ "job": job, "text": so_far }))))).await?;
        serde_json::to_value(r).map_err(|e| e.to_string())
    }
    #[cfg(not(windows))]
    {
        let _ = (window, text, job, target);
        Err("这个平台暂不支持翻译".into())
    }
}

/// WebView2 runs with its component updater off (see tauri.windows.conf.json), so the optional
/// Edge components it fetched before (ad-block lists, speech models) and its local metrics files
/// are dead weight: remove them before the WebView starts. Caches that make start-up fast stay.
#[cfg(windows)]
fn clean_webview_folder() {
    let Some(local) = std::env::var_os("LOCALAPPDATA") else { return };
    if test_only().is_ok() { return; }
    let dir = PathBuf::from(local).join("com.local.cathide").join("EBWebView");
    for sub in ["Subresource Filter", "Speech Recognition", "component_crx_cache", "BrowserMetrics", "Crashpad\\reports"] {
        let _ = std::fs::remove_dir_all(dir.join(sub));
    }
}

/// Set once in setup, for the single-instance signal that arrives on its own thread.
static APP: std::sync::OnceLock<AppHandle> = std::sync::OnceLock::new();

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    #[cfg(windows)]
    if std::env::args().any(|a| a == elevate::ARG) {
        elevate::helper_main();
        return;
    }
    // Restarted by an update: let the old process finish exiting before claiming the instance.
    #[cfg(windows)]
    update::finish_update();
    #[cfg(windows)]
    if !claim_single_instance(|paths| {
        let Some(app) = APP.get() else { return };
        // An open window takes the files straight away; a closed one picks them up when it loads.
        match app.get_webview_window("main") {
            Some(w) if !paths.is_empty() => {
                let _ = w.emit("open-paths", paths);
            }
            _ => PENDING.lock().unwrap().extend(paths),
        }
        open_main(app);
    }) {
        return;
    }
    *PENDING.lock().unwrap() = arg_paths();
    #[cfg(windows)]
    clean_webview_folder();
    // 智能压缩 → 复制 leaves a file there; normally removed on exit, but not when the app was
    // ended by force (Task Manager, a crash). Only the one running instance gets this far.
    let _ = std::fs::remove_dir_all(compressed_dir());
    let app = tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_clipboard_manager::init())
        .invoke_handler(tauri::generate_handler![ink::get_ink, ink::set_ink, palette::extract_colors, table::copy_table, table::save_table, read_image, expand_image_paths, launch_paths, write_file, unique_path, detect_image, pdf_open, pdf_render, pdf_close, write_pdf, start_capture, take_capture, copy_compressed, report_work, quit_app, snip_hotkey, set_snip_hotkey, app_prefs, set_app_pref, set_admin_hotkeys, set_record_prefs, recording_support, set_snip_keys, take_open_settings, pick_record_dir, reset_record_dir, open_record_dir, record_test, update_check, update_pending, update_install, open_release_page, translate_config, set_translate_config, translate_models, translate_test, translate_image, translate_overlay, read_overlay_strip, plan_overlay, translate_overlay_batch, select_hotkey, set_select_hotkey, popup_text, popup_resize, popup_hide, translate_text, open_link, pin_image, long_image, long_action, long_test_show, set_ui_theme, set_window_theme, native_glass_test, popup_test_show, inplace_preview_test])
        .setup(|app| {
            let _ = APP.set(app.handle().clone());
            #[cfg(windows)]
            if let Ok(dir) = app.path().app_local_data_dir() {
                paddle::init(dir.join("ocr"));
            }
            build_tray(app)?;
            #[cfg(windows)]
            {
                let mut key = Hotkey::load(app.handle());
                if test_only().is_ok() { key.vk = 0; }
                let handle = app.handle().clone();
                let ok = snip::start(key.mods, key.vk, move |action, shot, previous| handle_shot(&handle, action, shot, previous));
                show_hotkey(app.handle(), &key, ok);
                if let Some(t) = app.path().app_local_data_dir().ok().and_then(|d| std::fs::read_to_string(d.join("theme.txt")).ok()) {
                    glass::set_theme(t.trim());
                }
                // 划词翻译 on the same hotkey thread.
                let handle = app.handle().clone();
                snip::on_selection_hotkey(move || selection_popup(&handle));
                let sel = Hotkey::load_selection(app.handle());
                snip::set_selection_hotkey(sel.mods, if test_only().is_ok() { 0 } else { sel.vk });
                if test_only().is_err() && Prefs::load(app.handle()).admin_ready() {
                    // It takes the hotkeys over when it is up.
                    std::thread::spawn(elevate::launch);
                }
            }
            Prefs::load(app.handle()).apply(app.handle());
            #[cfg(windows)]
            auto_check(app.handle());
            #[cfg(windows)]
            {
                translate::set_config(load_translate_config(app.handle()));
            }
            #[cfg(windows)]
            if test_only().is_err() && autostart::enabled() {
                // Keep the entry pointing at this exe, wherever it has been moved.
                let _ = autostart::set(true);
            }
            if let Some(w) = app.get_webview_window("main") {
                #[cfg(windows)]
                let at_sign_in = std::env::args().any(|a| a == autostart::ARG);
                #[cfg(not(windows))]
                let at_sign_in = false;
                if at_sign_in {
                    // Started at sign-in: stay in the background until asked.
                    let _ = w.destroy();
                    trim_memory_soon();
                } else {
                    watch_main(&w);
                }
            }
            Ok(())
        })
        .build(tauri::generate_context!())
        .expect("error while running CatHide");
    // Closing the last window keeps CatHide in the tray; only 退出 (or a real exit code) ends it.
    app.run(|_, e| match e {
        tauri::RunEvent::ExitRequested { code: None, api, .. } => api.prevent_exit(),
        tauri::RunEvent::Exit => {
            let _ = std::fs::remove_dir_all(compressed_dir());
            // A recording still going is finished properly, so the file plays.
            #[cfg(windows)]
            if record::active() {
                record::stop();
                for _ in 0..50 {
                    if !record::active() {
                        break;
                    }
                    std::thread::sleep(std::time::Duration::from_millis(100));
                }
            }
        }
        _ => {}
    });
}

#[cfg(all(test, windows))]
mod screenshot_tests {
    #[test]
    fn recording_prefs_keep_old_choices_and_round_trip_both_codecs() {
        for (i, expected) in [(720,30),(1080,30),(1080,60),(1440,60),(1440,120)].into_iter().enumerate() {
            let old: Prefs = serde_json::from_value(serde_json::json!({"rec_quality": i, "rec_system": false})).unwrap();
            assert!(!old.rec_hevc && !old.rec_system);
            let (height, fps, ..) = record::profiles(false)[old.rec_quality as usize];
            assert_eq!((height, fps), expected);
        }
        for i in 0..record::profiles(false).len() {
            for rec_hevc in [false, true] {
                let p = Prefs { rec_quality: i as u8, rec_hevc, ..Default::default() };
                let stored: Prefs = serde_json::from_slice(&serde_json::to_vec(&p).unwrap()).unwrap();
                assert_eq!((stored.rec_quality, stored.rec_hevc), (i as u8, rec_hevc));
            }
        }
    }

    #[test]
    fn checking_only_never_grants_background_install() {
        let p: super::Prefs = serde_json::from_str(r#"{"auto_update":true}"#).unwrap();
        assert!(p.auto_update);
        assert!(!p.background_install);
        assert!(!super::Prefs::default().background_install);
    }

    #[test]
    fn preserves_previous_six_shortcuts_even_when_a_is_taken() {
        let p = super::Prefs { snip_keys: b"ATPLRE".iter().copied().map(u16::from).collect(), ..Default::default() };
        let keys = p.snip_keys();
        assert_eq!(&keys[..6], p.snip_keys);
        assert!(super::valid_snip_keys(&keys));
        assert_eq!(keys[7], u16::from(b'C'));
        assert_eq!(super::Prefs::default().snip_keys(), super::snip::KEY_DEFAULTS);
    }

    use super::*;

    #[test]
    fn unassigned_capture_keys_survive_restart_without_disabling_clicks() {
        let keys = vec![0, 0, 80, 76, 0, 69, 65, 0];
        let p = Prefs { snip_keys: keys.clone(), ..Default::default() };
        let stored: Prefs = serde_json::from_slice(&serde_json::to_vec(&p).unwrap()).unwrap();
        assert!(valid_snip_keys(&keys));
        assert_eq!(stored.snip_keys().as_slice(), keys);
        assert!(valid_snip_keys(&[0; 8]));
        assert!(!valid_snip_keys(&[65, 65, 0, 0, 0, 0, 0, 0]));
        assert!(!valid_snip_keys(&[127, 0, 0, 0, 0, 0, 0, 0]));
    }

    #[test]
    fn shared_mask_key_preserves_working_bindings_and_repairs_editor_collisions() {
        let prefs = |codes: &[u8]| Prefs { snip_keys: codes.iter().copied().map(u16::from).collect(), ..Default::default() };
        let old = prefs(b"OTPLREB");
        assert!(!valid_snip_keys(&old.snip_keys));
        assert_eq!(old.snip_keys(), snip::KEY_DEFAULTS);
        let custom = prefs(b"OTPLRE7");
        assert!(valid_snip_keys(&custom.snip_keys()));
        assert_eq!(&custom.snip_keys()[..7], custom.snip_keys);
        let taken = prefs(b"CTPLREA");
        assert_eq!(&taken.snip_keys()[..7], taken.snip_keys);
        assert!(valid_snip_keys(&taken.snip_keys()));
        let occupied = prefs(b"OTPLRAB");
        assert_eq!(&occupied.snip_keys()[..6], &occupied.snip_keys[..6]);
        assert!(valid_snip_keys(&occupied.snip_keys()));
    }

    #[test]
    fn preview_includes_partial_edge_blocks() {
        let mut rgba = [0; 36];
        rgba[32..].copy_from_slice(&[1, 33, 250, 255]);
        assert_eq!(preview_steps(97, 100000), (1, 9));
        assert_eq!(preview_steps(3840, 1080), (3, 1));
        let (preview, w, h) = shrink(&rgba, 3, 3, (2, 2));
        assert_eq!((w, h), (2, 2));
        assert_eq!(&preview[12..], &rgba[32..]);
    }

    #[test]
    fn screenshot_png_and_clipboard_bitmap_preserve_all_channels() {
        let (w, h) = (257u32, 89u32);
        let rgba: Vec<u8> = (0..w*h).flat_map(|i| [i as u8, (i * 47) as u8, (i >> 3) as u8, 255]).collect();
        let png = encode_png(w, h, &rgba).unwrap();
        let decoded = image::load_from_memory(&png).unwrap().into_rgba8();
        assert_eq!(decoded.dimensions(), (w, h));
        assert_eq!(*decoded.as_raw(), rgba);
        let mut dib = vec![0x5a; dib_size(w, h, rgba.len()).unwrap()];
        clipboard_dib(w, h, &rgba, &mut dib);
        assert_eq!(dib.len(), 40 + rgba.len());
        assert_eq!(&dib[16..40], &[0; 24]);
        for (saved, source) in dib[40..].chunks_exact(w as usize * 4).rev().zip(rgba.chunks_exact(w as usize * 4)) {
            let mut row = saved.to_vec();
            swap_rb(&mut row);
            assert_eq!(row, source);
        }
    }

    #[test]
    fn native_clipboard_blocks_preserve_text_files_png_html_and_bitmap() {
        use windows::Win32::System::Memory::{GlobalLock, GlobalSize, GlobalUnlock};

        fn read(item: Clip<'_>, len: usize) -> (u32, Vec<u8>) {
            let (id, block) = item.prepare().unwrap();
            unsafe {
                assert!(GlobalSize(block.0) >= len);
                let p = GlobalLock(block.0).cast::<u8>();
                assert!(!p.is_null());
                let data = std::slice::from_raw_parts(p, len).to_vec();
                let _ = GlobalUnlock(block.0);
                (id, data)
            }
        }

        let path = r"E:\临时\猫🐾.png";
        let drop = file_drop_bytes(Path::new(path));
        let mut expected = vec![20, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1, 0, 0, 0];
        expected.extend(format!("{path}\0\0").encode_utf16().flat_map(u16::to_le_bytes));
        assert_eq!(read(Clip::Id(15, &drop), drop.len()), (15, expected));
        let text: Vec<_> = "票价\t0\r\n\0".encode_utf16().flat_map(u16::to_le_bytes).collect();
        assert_eq!(read(Clip::Id(13, &text), text.len()), (13, text));
        let html = "<table><tr><td>票价</td></tr></table>\0".as_bytes();
        let (html_id, copy) = read(Clip::Named("HTML Format", html), html.len());
        assert_eq!(copy, html);
        let rgba = [1, 2, 3, 255, 4, 5, 6, 255];
        let png = encode_png(2, 1, &rgba).unwrap();
        let (png_id, copy) = read(Clip::Named("PNG", &png), png.len());
        assert_eq!(copy, png);
        assert_ne!(html_id, png_id);
        let (id, dib) = read(Clip::Bitmap(2, 1, &rgba), 48);
        assert_eq!(id, 8);
        assert_eq!(&dib[40..], &[3, 2, 1, 255, 6, 5, 4, 255]);
        assert!(Clip::Bitmap(2, 2, &rgba).prepare().is_err());
    }

    #[test]
    fn clipboard_bitmap_is_bottom_up_bgra() {
        let rgba = [1, 2, 3, 255, 4, 5, 6, 255, 7, 8, 9, 255, 10, 11, 12, 255];
        let mut dib = vec![0; dib_size(2, 2, rgba.len()).unwrap()];
        clipboard_dib(2, 2, &rgba, &mut dib);
        assert_eq!(&dib[..16], &[40, 0, 0, 0, 2, 0, 0, 0, 2, 0, 0, 0, 1, 0, 32, 0]);
        assert_eq!(&dib[40..], &[9, 8, 7, 255, 12, 11, 10, 255, 3, 2, 1, 255, 6, 5, 4, 255]);
    }

    #[test]
    fn bitmap_rejects_incomplete_and_overflowing_buffers() {
        for (w, h, bytes) in [(0, 40, 0), (10, 0, 0), (10, 12, 479), (2, 3, 28),
                             (u32::MAX, u32::MAX, 4), (i32::MAX as u32, i32::MAX as u32, usize::MAX)] {
            assert!(dib_size(w, h, bytes).is_err());
        }
    }

    #[test]
    fn copied_long_png_only_reuses_the_unmodified_full_size_preview() {
        let rgba = Arc::new((0..60).collect::<Vec<u8>>());
        let preview = encode_png(3, 5, &rgba).unwrap();
        let mut shot = LongShot { id: 1, rgba, w: 3, h: 5, preview, pane: (0, 3), full_preview: true, note: "" };
        let (full, _) = shot.crop(&[(0, 5)], (0, 3)).unwrap();
        assert!(matches!(shot.output_png(&full, 3, 5).unwrap(), std::borrow::Cow::Borrowed(_)));
        let (cut, h) = shot.crop(&[(0, 1), (2, 4)], (1, 3)).unwrap();
        let png = shot.output_png(&cut, 2, h).unwrap();
        let image = image::load_from_memory(&png).unwrap().into_rgba8();
        assert_eq!(image.dimensions(), (2, 3));
        assert_eq!(image.as_raw(), cut.as_ref());
        shot.full_preview = false;
        shot.preview.clear();
        let png = shot.output_png(&full, 3, 5).unwrap();
        assert_eq!(image::load_from_memory(&png).unwrap().into_rgba8().as_raw(), full.as_ref());
    }

    #[test]
    fn editor_packet_keeps_png_and_redaction_together() {
        let png = encode_png(1, 1, &[20, 30, 40, 255]).unwrap();
        let mark = snip::PixelMark { kind: "blur", points: vec![[1.0, 2.0]], width: 15.0 };
        let packet = capture_packet(png.clone(), &[mark], false).unwrap();
        let end = packet.len() - 4;
        let start = end - u32::from_le_bytes(packet[end..].try_into().unwrap()) as usize;
        assert_eq!(packet[..start], png);
        let marks: serde_json::Value = serde_json::from_slice(&packet[start..end]).unwrap();
        assert_eq!(marks[0]["kind"], "blur");
        assert_eq!(marks[0]["points"][0][1], 2.0);
        let long = capture_packet(png.clone(), &[], true).unwrap();
        let meta: serde_json::Value = serde_json::from_slice(&long[png.len()..long.len()-4]).unwrap();
        assert_eq!(meta, serde_json::json!({"scroll":true, "marks":[] }));
    }

    #[test]
    fn long_shot_keeps_exact_rows_and_shares_the_uncut_source() {
        let shot = LongShot { id: 1, rgba: Arc::new((0..60).collect()), w: 3, h: 5, preview: vec![], pane: (0, 3), full_preview: false, note: "" };
        let (all, h) = shot.crop(&[(0, 5)], (0, 3)).unwrap();
        assert_eq!(h, 5);
        assert!(Arc::ptr_eq(&shot.rgba, &all));
        let (cut, h) = shot.crop(&[(1, 2), (3, 5)], (0, 3)).unwrap();
        assert_eq!(h, 3);
        assert_eq!(*cut, [all[12..24].to_vec(), all[36..60].to_vec()].concat());
        let (stripe, h) = shot.crop(&[(0, 5)], (1, 2)).unwrap();
        assert_eq!(h, 5);
        assert!(!Arc::ptr_eq(&stripe, &all));
        assert_eq!(*stripe, (0..5).flat_map(|y| (12*y+4)..(12*y+8)).collect::<Vec<u8>>());
        let (cut, h) = shot.crop(&[(1, 2), (3, 5)], (1, 3)).unwrap();
        assert_eq!(h, 3);
        assert_eq!(*cut, [&all[16..24], &all[40..48], &all[52..60]].concat());
        for columns in [(0, 0), (2, 1), (1, 4), (0, u32::MAX)] {
            assert!(shot.crop(&[(0, 5)], columns).is_err());
        }
        for invalid in [vec![], vec![(0, 6)], vec![(1, 1)], vec![(0, 3), (2, 5)]] {
            assert!(shot.crop(&invalid, (0, 3)).is_err());
        }
    }
}
