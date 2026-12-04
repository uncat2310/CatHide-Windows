use std::path::{Path, PathBuf};
use tauri::ipc::{InvokeBody, Request, Response};
use tauri::{AppHandle, Emitter, Manager};

pub mod detect;
mod erase;
#[cfg(windows)]
mod paddle;
mod pdf;
#[cfg(windows)]
mod elevate;
#[cfg(windows)]
mod glass;
#[cfg(windows)]
mod inplace;
#[cfg(windows)]
mod long;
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
mod update;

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

/// A number sent in a request header (the size of the pixels in the body, a job id).
fn header_u32(request: &Request<'_>, name: &str) -> Result<u32, String> {
    request.headers().get(name).and_then(|v| v.to_str().ok()).and_then(|v| v.parse().ok()).ok_or_else(|| format!("缺少 {name}"))
}

/// The picture a command was sent: an RGBA body with its size in x-width / x-height, checked.
fn rgba_of<'a>(request: &'a Request<'_>) -> Result<(&'a Vec<u8>, u32, u32), String> {
    let (w, h) = (header_u32(request, "x-width")?, header_u32(request, "x-height")?);
    let InvokeBody::Raw(rgba) = request.body() else { return Err("图片数据格式不对".into()) };
    if w == 0 || h == 0 || rgba.len() != (w as usize) * (h as usize) * 4 {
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

/// Writes one of the app's small settings files, only when its content changed (no needless
/// disk writes at every start or screenshot).
fn save_data(file: Option<PathBuf>, bytes: &[u8]) {
    let Some(f) = file else { return };
    if std::fs::read(&f).is_ok_and(|old| old == bytes) {
        return;
    }
    if let Some(d) = f.parent() {
        let _ = std::fs::create_dir_all(d);
    }
    let _ = std::fs::write(f, bytes);
}

/// Text and QR codes / barcodes in an image, for "自动识别". The page sends the pixels as the raw
/// body (RGBA, top row first) with `x-width` / `x-height` headers; nothing leaves this computer.
#[tauri::command]
async fn detect_image(app: AppHandle, request: Request<'_>) -> Result<detect::Detection, String> {
    let (rgba, w, h) = rgba_of(&request)?;
    let mut bgra = rgba.clone();
    swap_rb(&mut bgra);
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
        on_own_thread(move || paddle::install(&dir, |done, total| drop(app.emit("enhanced-progress", [done, total])))).await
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
    std::thread::spawn(move || {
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

/// Once the WebView has shut down, hand the pages the process no longer touches back to Windows,
/// so the resident tray process stays small.
#[cfg(windows)]
fn trim_memory_soon() {
    std::thread::spawn(|| {
        for secs in [2, 10] {
            std::thread::sleep(std::time::Duration::from_secs(secs));
            unsafe {
                let _ = windows::Win32::System::ProcessStatus::EmptyWorkingSet(windows::Win32::System::Threading::GetCurrentProcess());
            }
        }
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
static OPEN_SETTINGS: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

#[tauri::command]
fn take_open_settings() -> bool {
    OPEN_SETTINGS.swap(false, std::sync::atomic::Ordering::Relaxed)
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
    let entries = tray_entries();
    let app = app.clone();
    // Its own thread: the menu runs a message loop of its own until something is picked.
    std::thread::spawn(move || {
        let picked = unsafe {
            let _ = windows::Win32::UI::HiDpi::SetThreadDpiAwarenessContext(windows::Win32::UI::HiDpi::DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
            let mut at = windows::Win32::Foundation::POINT::default();
            let _ = windows::Win32::UI::WindowsAndMessaging::GetCursorPos(&mut at);
            menu::pick(None, at, entries)
        };
        OPEN_NOW.store(false, std::sync::atomic::Ordering::Relaxed);
        let Some(id) = picked else { return };
        let handle = app.clone();
        let _ = app.run_on_main_thread(move || match id {
            TRAY_UPDATE => {
                open_main(&handle);
                if let Some(w) = handle.get_webview_window("main") {
                    let _ = w.emit("show-update", ());
                }
            }
            TRAY_OPEN => open_main(&handle),
            TRAY_SHOT => snip::trigger(),
            TRAY_RECORDS => {
                let _ = open_record_dir(handle);
            }
            TRAY_QUIT => request_quit(&handle),
            TRAY_SETTINGS => {
                let ready = handle.get_webview_window("main").is_some();
                if !ready {
                    OPEN_SETTINGS.store(true, std::sync::atomic::Ordering::Relaxed);
                }
                open_main(&handle);
                if let Some(w) = handle.get_webview_window("main").filter(|_| ready) {
                    let _ = w.emit("show-settings", ());
                }
            }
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
    *UPDATE.lock().unwrap() = Some(r.clone());
    show_update_in_tray(app, &r.version);
    serde_json::to_value(r).ok()
}

/// 检查更新 (settings button).
#[tauri::command]
async fn update_check(app: AppHandle) -> Result<UpdateCheck, String> {
    #[cfg(windows)]
    {
        let r = on_own_thread(update::latest).await?;
        let mut p = Prefs::load(&app);
        p.last_check = now_secs();
        p.save(&app);
        Ok(UpdateCheck { current: update::current(), release: remember_release(&app, &r) })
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
async fn update_install(app: AppHandle) -> Result<(), String> {
    #[cfg(windows)]
    {
        let release = UPDATE.lock().unwrap().clone().ok_or("没有可用的新版本")?;
        let a = app.clone();
        on_own_thread(move || update::install(&release, |done, total| drop(a.emit("update-progress", [done, total])))).await?;
        // Back where the user was: with the window if it is open, else in the tray.
        let tray = app.get_webview_window("main").is_none();
        update::restart(tray)?;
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
    TranslateState { ai_ocr: c.ai_ocr, provider: c.provider, base_url: c.base_url, model: c.model, target: c.target, thinking: c.thinking, has_key: translate::load_key().is_some_and(|k| !k.is_empty()) }
}

#[tauri::command]
fn translate_config() -> Result<TranslateState, String> {
    #[cfg(windows)]
    return Ok(translate_state());
    #[cfg(not(windows))]
    Err("这个平台暂不支持翻译".into())
}

/// Saves the service settings; `key`: None keeps the saved key, "" deletes it.
#[tauri::command]
#[allow(clippy::too_many_arguments)]
fn set_translate_config(app: AppHandle, provider: String, base_url: String, model: String, target: String, thinking: bool, key: Option<String>) -> Result<TranslateState, String> {
    #[cfg(windows)]
    {
        let target = if ["zh", "en", "ja", "ko"].contains(&target.as_str()) { target } else { "zh".into() };
        let now = translate::config();
        let c = translate::Config { provider: if provider == "custom" { provider } else { "bilibili".into() }, base_url: base_url.trim().into(), model: model.trim().into(), target, thinking, ai_ocr: now.ai_ocr };
        if let Some(key) = key {
            translate::save_key(key.trim())?;
        }
        save_data(translate_file(&app), &serde_json::to_vec(&c).unwrap_or_default());
        translate::set_config(c);
        Ok(translate_state())
    }
    #[cfg(not(windows))]
    {
        let _ = (app, provider, base_url, model, target, thinking, key);
        Err("这个平台暂不支持翻译".into())
    }
}

/// AI 识别 on or off.
#[tauri::command]
fn set_ai_ocr(app: AppHandle, on: bool) -> Result<TranslateState, String> {
    #[cfg(windows)]
    {
        let c = translate::Config { ai_ocr: on, ..translate::config() };
        save_data(translate_file(&app), &serde_json::to_vec(&c).unwrap_or_default());
        translate::set_config(c);
        Ok(translate_state())
    }
    #[cfg(not(windows))]
    {
        let _ = (app, on);
        Err("这个平台暂不支持翻译".into())
    }
}

/// The models the custom service offers (with the saved key), for the settings' picker.
#[tauri::command]
async fn translate_models(base_url: String) -> Result<Vec<String>, String> {
    #[cfg(windows)]
    return on_own_thread(move || translate::models(&base_url)).await;
    #[cfg(not(windows))]
    {
        let _ = base_url;
        Err("这个平台暂不支持翻译".into())
    }
}

/// 测试: translates a fixed English sentence with the current settings.
#[tauri::command]
async fn translate_test() -> Result<String, String> {
    #[cfg(windows)]
    return on_own_thread(|| translate::translate("Hello! This is a translation test from CatHide.").map(|r| r.text)).await;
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
            let (text, who) = translate::read_picture(&bgra, w, h)?;
            if text.trim().is_empty() {
                return Err("图里没有识别到文字".to_string());
            }
            if only_text {
                let text = text.trim().to_string();
                return Ok(translate::Translated { original: text.clone(), text, target: "", provider: who });
            }
            // The page shows the translation as it streams in ("translate-partial").
            translate::translate_streaming(&text, &|so_far| drop(window.emit("translate-partial", serde_json::json!({ "original": text.trim(), "text": so_far }))))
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
            let mut bgra = rgba.clone();
            swap_rb(&mut bgra);
            let lines = detect::read_lines(&bgra, w, h, translate::addon().as_deref());
            let paras = translate::paragraphs_of(&lines);
            if paras.is_empty() {
                return Err("图里没有识别到文字".to_string());
            }
            let texts: Vec<String> = paras.iter().map(|p| p.text.clone()).collect();
            let blocks: Vec<serde_json::Value> = paras
                .iter()
                .map(|p| {
                    let (bg, fg, busy) = translate::colours_of(&rgba, w, h, &p.rect, p.row_h);
                    // The picture there with the text taken out, and how the text looked.
                    let look = erase::look(&rgba, w, h, &p.rect, &p.lines, p.row_h, bg, fg);
                    let patch = look.patch.as_ref().and_then(|pt| encode_png(pt.w as u32, pt.h as u32, &pt.rgba).ok().map(|png| serde_json::json!({ "x": pt.x, "y": pt.y, "w": pt.w, "h": pt.h, "png": translate::base64(&png) })));
                    let lines: Vec<[f32; 4]> = if p.vertical { Vec::new() } else { p.lines.iter().map(|l| [l.x, l.y, l.w, l.h]).collect() };
                    serde_json::json!({ "x": p.rect.x, "y": p.rect.y, "w": p.rect.w, "h": p.rect.h, "rows": p.rows, "rowH": p.row_h, "text": p.text, "bg": look.bg, "fg": look.fg, "busy": busy, "lines": lines, "bold": look.bold, "align": look.align.name(), "patch": patch })
                })
                .collect();
            let _ = window.emit("translate-overlay-partial", serde_json::json!({ "job": job, "blocks": blocks, "translated": vec![serde_json::Value::Null; texts.len()] }));
            let (done, target, provider) = translate::translate_paragraphs(&texts, Some(target.as_str()).filter(|t| !t.is_empty()), Some((&bgra, w, h)), &|so_far| drop(window.emit("translate-overlay-partial", serde_json::json!({ "job": job, "translated": so_far }))))?;
            Ok(serde_json::json!({ "blocks": blocks, "translated": done, "target": target, "provider": provider }))
        })
        .await
    }
    #[cfg(not(windows))]
    Err("这个平台暂不支持翻译".into())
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

/// 自动检查更新: once a day at most, a little after start, in the background.
#[cfg(windows)]
fn auto_check(app: &AppHandle) {
    let p = Prefs::load(app);
    if !p.auto_update || now_secs().saturating_sub(p.last_check) < 20 * 3600 {
        return;
    }
    let app = app.clone();
    std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_secs(8));
        let Ok(r) = update::latest() else { return };
        let mut p = Prefs::load(&app);
        p.last_check = now_secs();
        p.save(&app);
        if let Some(v) = remember_release(&app, &r) {
            if let Some(w) = app.get_webview_window("main") {
                let _ = w.emit("update-available", v);
            }
        }
    });
}

/// The last screenshot sent to the editor (PNG), until the page takes it.
static CAPTURE: std::sync::Mutex<Option<Vec<u8>>> = std::sync::Mutex::new(None);
/// Its quick marks (pen, arrow, mosaic in image pixels), JSON, taken with the picture.
static CAPTURE_MARKS: std::sync::Mutex<String> = std::sync::Mutex::new(String::new());

/// The waiting screenshot as PNG bytes; empty when there is none.
#[tauri::command]
fn take_capture() -> Response {
    Response::new(CAPTURE.lock().unwrap().take().unwrap_or_default())
}

/// The marks drawn on the waiting screenshot, as JSON ("[]" when none).
#[tauri::command]
fn take_capture_marks() -> String {
    let marks = std::mem::take(&mut *CAPTURE_MARKS.lock().unwrap());
    if marks.is_empty() { "[]".into() } else { marks }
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
            let Ok(png) = encode_png(shot.width, shot.height, &shot.rgba) else { return };
            *CAPTURE_MARKS.lock().unwrap() = serde_json::to_string(&shot.marks).unwrap_or_default();
            drop(shot);
            *CAPTURE.lock().unwrap() = Some(png);
            if let Some(w) = app.get_webview_window("main") {
                let _ = w.emit("capture-ready", ());
            }
            open_main(app);
        }
        snip::Action::Copy => {
            let _ = clipboard_image(shot.width, shot.height, &shot.rgba);
            snip::give_back_focus(previous);
        }
        snip::Action::Save => {
            save_shot(app, &shot.rgba, shot.width, shot.height);
            snip::give_back_focus(previous);
        }
        snip::Action::Text => ocr_popup(app, shot),
        snip::Action::Pin => {
            let save_app = app.clone();
            pin::show(
                shot.rgba,
                shot.width,
                shot.height,
                shot.origin,
                std::sync::Arc::new(|rgba: &[u8], w: u32, h: u32| drop(clipboard_image(w, h, rgba))),
                std::sync::Arc::new(move |rgba: &[u8], w: u32, h: u32| save_shot(&save_app, rgba, w, h)),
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
            long::capture(area, move |rgba, w, h| show_long(&app, rgba, w, h));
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
    let opts = record::Options { quality: p.rec_quality, system_audio: p.rec_system, mic: p.rec_mic, countdown: p.rec_countdown.min(10), cursor: p.rec_cursor != 2 };
    let window = window.map(|h| h.0 as isize);
    // Click rings are windows of their own, which a window recording does not see.
    let bar = record::BarOptions { follow: window, clicks: p.rec_cursor == 1 && window.is_none() };
    let dir = record_dir(app, &p);
    std::thread::spawn(move || {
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
                let mb = done.bytes as f64 / 1_048_576.0;
                let what = if copied { "已保存并复制，可直接粘贴发送" } else { "已保存" };
                let mut note = done.missing.map(|m| format!("，{m}没录上")).unwrap_or_default();
                if done.lowered {
                    note.push_str("，这台电脑没有显卡编码，按 1080p 30 帧录的");
                }
                record::bar_done(format!("{what}（{mb:.1} MB{note}）· 点这里查看"), Some(done.path));
            }
            Err(e) => record::bar_done(e, None),
        }
    });
}

/// Test instances only (CATHIDE_TEST_NO_KEY): records the main window (not the screen) for
/// `seconds` at `quality`, with the system sound when `sound`, into .tools\shots\r2, and says
/// how it went: seconds, bytes, picture size and the CPU time the process used meanwhile.
#[tauri::command]
async fn record_test(app: AppHandle, quality: u8, seconds: f64, sound: bool, resize: Option<bool>, inactive: Option<bool>, desktop: Option<bool>) -> Result<serde_json::Value, String> {
    test_only()?;
    #[cfg(windows)]
    {
        let hwnd = app.get_webview_window("main").and_then(|w| w.hwnd().ok()).map(|h| h.0 as isize).ok_or("没有主窗口")?;
        return on_own_thread(move || {
            let path = PathBuf::from(format!("E:/Projects/CatHide-Windows/.tools/shots/r2/rec-test-{quality}.mp4"));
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
            let opts = record::Options { quality, system_audio: sound, mic: false, countdown: 0, cursor: true };
            let done = record::record(record::Source::Window(windows::Win32::Foundation::HWND(hwnd as *mut _)), &path, opts)?;
            let used = cpu() - before;
            decoy.store(false, std::sync::atomic::Ordering::SeqCst);
            Ok(serde_json::json!({ "active": active, "steps": steps.join(" "), "seconds": done.seconds, "bytes": done.bytes, "width": done.size.0, "height": done.size.1, "fps": done.fps, "cpuMs": used, "path": done.path, "dropped": done.dropped, "lowered": done.lowered }))
        })
        .await;
    }
    #[allow(unreachable_code)]
    {
        let _ = (app, quality, seconds, sound, resize, inactive, desktop);
        Err("仅 Windows 版可用".into())
    }
}

/// Extra windows must start WebView2 with the main window's browser arguments: a second set of
/// arguments in the same process fails (0x8007139F).
fn browser_args(app: &AppHandle) -> Option<String> {
    app.config().app.windows.iter().find(|w| w.label == "main").and_then(|w| w.additional_browser_args.clone())
}

/// The last 长截图: RGBA, width, height, a quick preview PNG for its window (at most 1600 px
/// wide), and the full-size PNG once it is ready (encoded in the background, for 精修).
struct LongShot {
    rgba: Vec<u8>,
    w: u32,
    h: u32,
    preview: Vec<u8>,
    full: Option<Vec<u8>>,
}

static LONG: std::sync::Mutex<Option<LongShot>> = std::sync::Mutex::new(None);

/// The 长截图 window: made (hidden) while the page is still scrolling, so it shows at once.
#[cfg(windows)]
fn long_window(app: &AppHandle) -> Option<tauri::WebviewWindow> {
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

/// Averages `k`×`k` blocks: a smaller copy for the preview.
fn shrink(rgba: &[u8], w: u32, h: u32, k: u32) -> (Vec<u8>, u32, u32) {
    if k <= 1 {
        return (rgba.to_vec(), w, h);
    }
    let (ow, oh) = (w / k, h / k);
    let mut out = vec![0u8; (ow * oh * 4) as usize];
    for oy in 0..oh {
        for ox in 0..ow {
            let mut sum = [0u32; 4];
            for y in oy * k..oy * k + k {
                let row = (y * w * 4) as usize;
                for x in ox * k..ox * k + k {
                    let i = row + (x * 4) as usize;
                    for c in 0..4 {
                        sum[c] += rgba[i + c] as u32;
                    }
                }
            }
            let o = ((oy * ow + ox) * 4) as usize;
            for c in 0..4 {
                out[o + c] = (sum[c] / (k * k)) as u8;
            }
        }
    }
    (out, ow, oh)
}

/// Shows a new 长截图: a quick preview right away; the full-size PNG follows in the background.
#[cfg(windows)]
fn show_long(app: &AppHandle, rgba: Vec<u8>, w: u32, h: u32) {
    let k = w.div_ceil(1600).max(1);
    let (small, sw, sh) = shrink(&rgba, w, h, k);
    let preview = encode_png(sw, sh, &small).unwrap_or_default();
    drop(small);
    *LONG.lock().unwrap() = Some(LongShot { rgba, w, h, preview, full: None });
    if let Some(win) = long_window(app) {
        let _ = win.emit_to("long", "long-ready", ());
        let _ = win.unminimize();
        let _ = win.show();
        let _ = win.set_focus();
    }
    std::thread::spawn(|| {
        let (rgba, w, h) = {
            let guard = LONG.lock().unwrap();
            let Some(l) = guard.as_ref() else { return };
            (l.rgba.clone(), l.w, l.h)
        };
        let full = encode_png(w, h, &rgba).ok();
        if let Some(l) = LONG.lock().unwrap().as_mut().filter(|l| l.w == w && l.h == h) {
            l.full = full;
        }
    });
}

/// The 长截图's size and its preview PNG (x-width / x-height: the full size).
#[tauri::command]
fn long_image() -> Result<Response, String> {
    let guard = LONG.lock().unwrap();
    let l = guard.as_ref().ok_or("没有长截图")?;
    let mut body = Vec::with_capacity(8 + l.preview.len());
    body.extend_from_slice(&l.w.to_le_bytes());
    body.extend_from_slice(&l.h.to_le_bytes());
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
        std::thread::spawn(move || show_long(&app, rgba, w, h));
    }
    #[cfg(not(windows))]
    let _ = (app, rgba, w, h);
    Ok(())
}

#[tauri::command]
async fn long_action(app: AppHandle, window: tauri::WebviewWindow, action: String, ranges: Vec<(u32, u32)>) -> Result<(), String> {
    // The rows kept (trimmed at the ends, stretches cut out of the middle), joined in order.
    let (rgba, w, h, whole) = {
        let guard = LONG.lock().unwrap();
        let l = guard.as_ref().ok_or("没有长截图")?;
        let (rgba, w, h) = (&l.rgba, &l.w, &l.h);
        let ranges: Vec<(u32, u32)> = ranges.into_iter().map(|(a, b)| (a.min(*h), b.min(*h))).filter(|(a, b)| b > a).collect();
        if ranges.is_empty() {
            return Err("什么都没留下".into());
        }
        // Nothing changed: the full PNG, if it is ready, does for 精修.
        let whole = (ranges.len() == 1 && ranges[0] == (0, *h)).then(|| l.full.clone()).flatten();
        let row = (*w * 4) as usize;
        let mut out = Vec::with_capacity(ranges.iter().map(|(a, b)| (b - a) as usize * row).sum());
        for (a, b) in &ranges {
            out.extend_from_slice(&rgba[*a as usize * row..*b as usize * row]);
        }
        let rows = ranges.iter().map(|(a, b)| b - a).sum::<u32>();
        (out, *w, rows, whole)
    };
    #[cfg(windows)]
    match action.as_str() {
        "copy" => {
            clipboard_image(w, h, &rgba)?;
            let _ = window.close();
        }
        "save" => {
            std::thread::spawn(move || save_shot(&app, &rgba, w, h));
        }
        _ => {
            let png = match whole {
                Some(png) => png,
                None => encode_png(w, h, &rgba)?,
            };
            *CAPTURE_MARKS.lock().unwrap() = "[]".into();
            *CAPTURE.lock().unwrap() = Some(png);
            if let Some(win) = app.get_webview_window("main") {
                let _ = win.emit("capture-ready", ());
            }
            open_main(&app);
            let _ = window.close();
        }
    }
    #[cfg(not(windows))]
    let _ = (app, window, action, rgba, w, h, whole);
    Ok(())
}

/// 保存 (and the pin's 另存为): a PNG where the user picks, starting in the folder used last.
#[cfg(windows)]
fn save_shot(app: &AppHandle, rgba: &[u8], width: u32, height: u32) {
    use tauri_plugin_dialog::DialogExt;
    let mut dialog = app.dialog().file().set_title("保存截图").set_file_name(shot_name()).add_filter("PNG 图片", &["png"]);
    let last = shot_dir_file(app).and_then(|f| std::fs::read_to_string(f).ok()).map(PathBuf::from).filter(|d| d.is_dir());
    if let Some(dir) = last.or_else(|| app.path().desktop_dir().ok()) {
        dialog = dialog.set_directory(dir);
    }
    if let Some(path) = dialog.blocking_save_file().and_then(|p| p.into_path().ok()) {
        if let Some(dir) = path.parent() {
            save_data(shot_dir_file(app), dir.to_string_lossy().as_bytes());
        }
        if let Ok(png) = encode_png(width, height, rgba) {
            let _ = std::fs::write(path, png);
        }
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
fn clipboard_file(path: &Path, png: Option<&[u8]>) -> Result<(), String> {
    const CF_HDROP: u32 = 15;
    /// DROPFILES followed by the path list (wide, double-NUL terminated).
    #[repr(C)]
    struct DropFiles {
        p_files: u32,
        pt: [i32; 2],
        f_nc: i32,
        f_wide: i32,
    }
    let mut list: Vec<u16> = path.as_os_str().to_string_lossy().encode_utf16().collect();
    list.extend([0, 0]);
    let header = DropFiles { p_files: std::mem::size_of::<DropFiles>() as u32, pt: [0, 0], f_nc: 0, f_wide: 1 };
    let mut drop = unsafe { std::slice::from_raw_parts(&header as *const DropFiles as *const u8, std::mem::size_of::<DropFiles>()) }.to_vec();
    drop.extend(list.iter().flat_map(|c| c.to_le_bytes()));
    let mut items = vec![(Clip::Id(CF_HDROP), drop)];
    if let Some(png) = png {
        items.push((Clip::Named("PNG"), png.to_vec()));
    }
    set_clipboard(items)
}

/// A screenshot on the clipboard: "PNG" (browsers, Office, chat apps) plus a plain bitmap for
/// older programs such as Paint.
#[cfg(windows)]
fn clipboard_image(width: u32, height: u32, rgba: &[u8]) -> Result<(), String> {
    const CF_DIB: u32 = 8;
    let png = encode_png(width, height, rgba)?;
    let (w, h) = (width as usize, height as usize);
    let mut dib = Vec::with_capacity(40 + w * h * 4);
    for v in [40u32, width, height] {
        dib.extend(v.to_le_bytes());
    }
    dib.extend(1u16.to_le_bytes());
    dib.extend(32u16.to_le_bytes());
    dib.extend([0u8; 24]);
    // Bottom-up rows, BGRA.
    for y in (0..h).rev() {
        for px in rgba[y * w * 4..(y + 1) * w * 4].as_chunks::<4>().0 {
            dib.extend([px[2], px[1], px[0], 255]);
        }
    }
    set_clipboard(vec![(Clip::Named("PNG"), png), (Clip::Id(CF_DIB), dib)])
}

#[cfg(windows)]
enum Clip {
    Id(u32),
    Named(&'static str),
}

/// Replaces the clipboard with these formats.
#[cfg(windows)]
fn set_clipboard(items: Vec<(Clip, Vec<u8>)>) -> Result<(), String> {
    use windows::core::HSTRING;
    use windows::Win32::Foundation::HANDLE;
    use windows::Win32::System::DataExchange::{CloseClipboard, EmptyClipboard, OpenClipboard, RegisterClipboardFormatW, SetClipboardData};
    use windows::Win32::System::Memory::{GlobalAlloc, GlobalLock, GlobalUnlock, GMEM_MOVEABLE};
    unsafe fn global(bytes: &[u8]) -> Result<HANDLE, String> {
        let h = GlobalAlloc(GMEM_MOVEABLE, bytes.len()).map_err(|e| e.to_string())?;
        let p = GlobalLock(h) as *mut u8;
        if p.is_null() {
            return Err("剪贴板内存不足".into());
        }
        std::ptr::copy_nonoverlapping(bytes.as_ptr(), p, bytes.len());
        let _ = GlobalUnlock(h);
        Ok(HANDLE(h.0))
    }
    unsafe {
        OpenClipboard(None).map_err(|_| "剪贴板正被其他程序占用，请稍后再试".to_string())?;
        let result = (|| {
            EmptyClipboard().map_err(|e| e.to_string())?;
            for (format, bytes) in &items {
                let id = match format {
                    Clip::Id(id) => *id,
                    Clip::Named(name) => RegisterClipboardFormatW(&HSTRING::from(*name)),
                };
                if id != 0 {
                    SetClipboardData(id, Some(global(bytes)?)).map_err(|e| e.to_string())?;
                }
            }
            Ok(())
        })();
        let _ = CloseClipboard();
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
    /// When updates were last checked (Unix seconds).
    last_check: u64,
    /// 在管理员窗口里也能用快捷键: the elevated helper (elevate.rs) holds the hotkeys.
    admin_hotkeys: bool,
    /// The exe the helper's scheduled task starts (it must be this one).
    admin_exe: String,
    /// 录屏画质: 0 小文件, 1 标准, 2 清晰, 3 2K 60, 4 2K 120.
    rec_quality: u8,
    /// 录屏声音: what the speakers play, and / or the microphone.
    rec_system: bool,
    rec_mic: bool,
    /// Where recordings go; empty = Videos\猫猫藏藏.
    rec_dir: String,
    /// 倒计时 before a recording starts, in seconds (0 = none).
    rec_countdown: u32,
    /// The mouse in recordings: 0 pointer, 1 pointer and clicks, 2 none.
    rec_cursor: u8,
    /// The screenshot overlay's own keys (识别文字, 翻译, 贴图, 长截图, 录屏, 精修) as virtual-key
    /// codes; empty = the defaults O T P L R E.
    snip_keys: Vec<u16>,
}

impl Default for Prefs {
    fn default() -> Self {
        Prefs { tray: true, auto_update: false, last_check: 0, admin_hotkeys: false, admin_exe: String::new(), rec_quality: 1, rec_system: true, rec_mic: false, rec_dir: String::new(), rec_countdown: 0, rec_cursor: 0, snip_keys: Vec::new() }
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
        app.path().app_local_data_dir().ok().map(|d| d.join("prefs.json"))
    }

    fn load(app: &AppHandle) -> Prefs {
        Self::file(app).and_then(|f| std::fs::read(f).ok()).and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
    }

    fn save(&self, app: &AppHandle) {
        save_data(Self::file(app), &serde_json::to_vec(self).unwrap_or_default());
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
    fn snip_keys(&self) -> [u16; 6] {
        match <[u16; 6]>::try_from(self.snip_keys.as_slice()) {
            Ok(k) if valid_snip_keys(&k) => k,
            _ => snip::KEY_DEFAULTS,
        }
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
    /// 在管理员窗口里也能用快捷键.
    #[serde(rename = "adminHotkeys")]
    admin_hotkeys: bool,
    /// 录屏: 画质 0–2 and which sound.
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
    /// The screenshot overlay's keys (always six, A–Z / 0–9 codes).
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
    PrefsState { tray: p.tray, autostart, auto_update: p.auto_update, admin_hotkeys, rec_quality: p.rec_quality, rec_system: p.rec_system, rec_mic: p.rec_mic, rec_dir, rec_dir_custom: !p.rec_dir.is_empty(), rec_countdown: p.rec_countdown, rec_cursor: p.rec_cursor, snip_keys: snip_keys_of(p), version }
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
    match name.as_str() {
        "tray" => p.tray = on,
        "autoUpdate" => p.auto_update = on,
        #[cfg(windows)]
        "autostart" => autostart::set(on)?,
        _ => return Err("未知的设置".into()),
    }
    p.save(&app);
    p.apply(&app);
    Ok(prefs_state(&p))
}

/// 录屏 settings: 画质 (0–4), the sound (system / microphone, either, both or none), the
/// 倒计时 (seconds) and the mouse (0 pointer, 1 pointer and clicks, 2 none).
#[tauri::command]
fn set_record_prefs(app: AppHandle, quality: u8, system: bool, mic: bool, countdown: u32, cursor: u8) -> PrefsState {
    let mut p = Prefs::load(&app);
    p.rec_quality = quality.min(4);
    p.rec_system = system;
    p.rec_mic = mic;
    p.rec_countdown = countdown.min(10);
    p.rec_cursor = cursor.min(2);
    p.save(&app);
    prefs_state(&p)
}

/// Six different keys, each a letter or a digit.
fn valid_snip_keys(k: &[u16]) -> bool {
    k.len() == 6 && k.iter().all(|&v| (b'A' as u16..=b'Z' as u16).contains(&v) || (b'0' as u16..=b'9' as u16).contains(&v)) && k.iter().enumerate().all(|(i, v)| !k[..i].contains(v))
}

fn snip_keys_of(p: &Prefs) -> Vec<u16> {
    #[cfg(windows)]
    return p.snip_keys().to_vec();
    #[allow(unreachable_code)]
    {
        let _ = p;
        b"OTPLRE".iter().map(|&c| c as u16).collect()
    }
}

/// The screenshot overlay's own keys (识别文字, 翻译, 贴图, 长截图, 录屏, 精修): six different
/// letters or digits; the defaults are not stored.
#[tauri::command]
fn set_snip_keys(app: AppHandle, keys: Vec<u16>) -> Result<PrefsState, String> {
    if !valid_snip_keys(&keys) {
        return Err("每个功能要用不同的一个字母或数字键".into());
    }
    let mut p = Prefs::load(&app);
    p.snip_keys = if keys == b"OTPLRE".iter().map(|&c| c as u16).collect::<Vec<_>>() { Vec::new() } else { keys };
    p.save(&app);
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
        let tip = if key.vk != 0 && !ok { format!("猫猫藏藏（截图 / 录屏快捷键 {} 已被其他程序占用）", key.label) } else { "猫猫藏藏".into() };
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

/// Sets the hotkey. `save` false only pauses it (while the settings record a new one) or
/// restores the saved one (`vk` = None).
#[tauri::command]
fn set_snip_hotkey(app: AppHandle, mods: u32, vk: Option<u32>, label: String, save: bool) -> Option<HotkeyState> {
    #[cfg(windows)]
    {
        let key = match vk {
            Some(vk) => Hotkey { mods, vk, label },
            None => Hotkey::load(&app),
        };
        let ok = snip::set_hotkey(key.mods, key.vk);
        if save {
            key.save(&app);
        }
        show_hotkey(&app, &key, ok);
        return Some(HotkeyState { enabled: key.vk != 0, ok: key.vk == 0 || ok, label: key.label });
    }
    #[allow(unreachable_code)]
    {
        let _ = (app, mods, vk, label, save);
        None
    }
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
    #[cfg(windows)]
    {
        let key = match vk {
            Some(vk) => Hotkey { mods, vk, label },
            None => Hotkey::load_selection(&app),
        };
        let ok = snip::set_selection_hotkey(key.mods, key.vk);
        if save {
            key.save_selection(&app);
        }
        return Some(HotkeyState { enabled: key.vk != 0, ok: key.vk == 0 || ok, label: key.label });
    }
    #[allow(unreachable_code)]
    {
        let _ = (app, mods, vk, label, save);
        None
    }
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
}

/// The popup's content (it may still be loading when it is asked to show).
static POPUP_TEXT: std::sync::Mutex<Option<PopupShow>> = std::sync::Mutex::new(None);

/// The hotkey: the selected text into the popup beside the mouse pointer.
#[cfg(windows)]
fn selection_popup(app: &AppHandle) {
    let text = selection::selected_text().map(|t| t.trim().to_string()).unwrap_or_default();
    show_popup(app, PopupShow { mode: "translate", text, ..Default::default() }, true);
}

/// 识别文字 from the screenshot: the popup at once (reading…), then the text, editable.
#[cfg(windows)]
fn ocr_popup(app: &AppHandle, shot: snip::Shot) {
    show_popup(app, PopupShow { mode: "ocr", busy: true, ..Default::default() }, true);
    let app = app.clone();
    std::thread::spawn(move || {
        let mut bgra = shot.rgba;
        swap_rb(&mut bgra);
        let codes = detect::code_texts(&bgra, shot.width, shot.height);
        let show = match translate::read_picture(&bgra, shot.width, shot.height) {
            Ok((text, provider)) => PopupShow { mode: "ocr", text: text.trim().to_string(), provider, codes, busy: false },
            Err(e) => PopupShow { mode: "ocr", text: String::new(), provider: e, codes, busy: false },
        };
        show_popup(&app, show, false);
    });
}

/// Shows the popup with `show` (beside the pointer when `place_it`).
#[cfg(windows)]
fn show_popup(app: &AppHandle, show: PopupShow, place_it: bool) {
    use windows::Win32::Foundation::POINT;
    use windows::Win32::UI::WindowsAndMessaging::GetCursorPos;
    let mut at = POINT::default();
    unsafe {
        let _ = GetCursorPos(&mut at);
    }
    *POPUP_TEXT.lock().unwrap() = Some(show.clone());
    POPUP_SHOWN.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let w = match app.get_webview_window("popup") {
        Some(w) => w,
        None => {
            let mut builder = tauri::WebviewWindowBuilder::new(app, "popup", tauri::WebviewUrl::App("index.html".into()));
            if let Some(args) = browser_args(app) {
                builder = builder.additional_browser_args(&args);
            }
            // A see-through window: the page draws a rounded pane of the same liquid glass as the
            // screenshot toolbar (made live from the screen behind it, see popup_live), its shadow
            // in the margin around it. Windows' own corners are too small (8 px) and can't be changed.
            let built = builder
                .title("划词翻译")
                .inner_size(400.0 + 2.0 * POPUP_MARGIN, 220.0 + 2.0 * POPUP_MARGIN)
                .decorations(false)
                .resizable(false)
                .always_on_top(true)
                .skip_taskbar(true)
                .visible(false)
                .focused(true)
                .shadow(false)
                .transparent(true)
                .build();
            match built {
                Ok(w) => {
                    square_frame(&w);
                    // Moved (dragged by its header): the live glass looks again at once, and often.
                    w.on_window_event(|e| {
                        if let tauri::WindowEvent::Moved(_) = e {
                            popup_glass_refresh();
                        }
                    });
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
        // The glass from the screen behind it, before it shows (nothing of it in the picture).
        popup_snapshot(&w, true);
        popup_glass(&w);
        let _ = w.show();
        let _ = w.set_focus();
        popup_live(&w);
    }
    let _ = w.emit_to("popup", "popup-show", show);
}

/// Logical pixels around the popup's pane: room for its shadow.
const POPUP_MARGIN: f64 = 14.0;
/// The popup pane's corner radius (logical pixels).
const POPUP_RADIUS: f32 = 16.0;

/// The screen behind the popup's area: (area, BGRA).
#[cfg(windows)]
static POPUP_BACK: std::sync::Mutex<Option<(windows::Win32::Foundation::RECT, Vec<u8>)>> = std::sync::Mutex::new(None);
/// The popup page's light (1) / dark (2) as it last said (0: not yet; the app's setting then).
static POPUP_DARK: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(0);
/// The pane's latest glass for the page to draw: (width, height, RGBA).
static POPUP_FRAME: std::sync::Mutex<Option<(u32, u32, Vec<u8>)>> = std::sync::Mutex::new(None);
/// A live-glass loop is running for the popup.
static POPUP_LIVE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
/// The popup moved, changed size or theme: its live glass is made again now, not at its resting pace.
static POPUP_NUDGE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Takes the screen behind the popup (the popup itself left out of the picture while it is
/// visible, then put back as it was: other screenshots still show it). `tall`: as far down as the
/// popup can grow (before it shows, when its height isn't known yet); otherwise just its area.
/// Returns whether what is behind changed since the last time.
#[cfg(windows)]
fn popup_snapshot(w: &tauri::WebviewWindow, tall: bool) -> bool {
    use windows::Win32::UI::WindowsAndMessaging::{SetWindowDisplayAffinity, WDA_EXCLUDEFROMCAPTURE, WDA_NONE};
    let (Ok(pos), Ok(size), Ok(hwnd)) = (w.outer_position(), w.outer_size(), w.hwnd()) else { return false };
    let scale = w.scale_factor().unwrap_or(1.0);
    let ctx = (30.0 * scale) as i32;
    let height = if tall { (((560.0 + 2.0 * POPUP_MARGIN) * scale) as i32).max(size.height as i32) } else { size.height as i32 };
    let area = windows::Win32::Foundation::RECT { left: pos.x - ctx, top: pos.y - ctx, right: pos.x + size.width as i32 + ctx, bottom: pos.y + height + ctx };
    let hwnd = windows::Win32::Foundation::HWND(hwnd.0);
    let visible = w.is_visible().unwrap_or(false);
    let bytes: Vec<u8> = unsafe {
        if visible {
            let _ = SetWindowDisplayAffinity(hwnd, WDA_EXCLUDEFROMCAPTURE);
            // Until the compositor has left it out (a frame or two).
            std::thread::sleep(std::time::Duration::from_millis(40));
        }
        let px = long::grab(area);
        if visible {
            let _ = SetWindowDisplayAffinity(hwnd, WDA_NONE);
        }
        // BGRA words → bytes as they lie in memory (little-endian), in one copy.
        std::slice::from_raw_parts(px.as_ptr() as *const u8, px.len() * 4).to_vec()
    };
    let mut back = POPUP_BACK.lock().unwrap();
    if let Some((a, old)) = back.as_ref() {
        if *a == area && *old == bytes {
            return false;
        }
    }
    *back = Some((area, bytes));
    true
}

/// Makes the popup pane's glass for its current place and size from the snapshot, and tells the
/// page ("popup-glass"), which fetches it with `popup_glass_frame`.
#[cfg(windows)]
fn popup_glass(w: &tauri::WebviewWindow) {
    let (Ok(pos), Ok(size)) = (w.outer_position(), w.outer_size()) else { return };
    let scale = w.scale_factor().unwrap_or(1.0) as f32;
    let m = (POPUP_MARGIN as f32 * scale).round() as i32;
    let (pw, ph) = (size.width as i32 - 2 * m, size.height as i32 - 2 * m);
    if pw < 8 || ph < 8 {
        return;
    }
    let rgba = {
        let back = POPUP_BACK.lock().unwrap();
        let Some((area, px)) = back.as_ref() else { return };
        let (bw, bh) = ((area.right - area.left) as usize, (area.bottom - area.top) as usize);
        let (ox, oy) = (pos.x + m - area.left, pos.y + m - area.top);
        if ox < 0 || oy < 0 || ox + pw > bw as i32 || oy + ph > bh as i32 || px.len() != bw * bh * 4 {
            return;
        }
        let dark = match POPUP_DARK.load(std::sync::atomic::Ordering::Relaxed) {
            1 => false,
            2 => true,
            _ => glass::dark(),
        };
        let glass = glass::panel(px, bw, bh, ox as usize, oy as usize, pw as usize, ph as usize, POPUP_RADIUS * scale, scale, dark, 0.8);
        // Premultiplied BGRA → premultiplied RGBA → straight RGBA (what ImageData takes).
        glass
            .as_chunks::<4>()
            .0
            .iter()
            .flat_map(|p| {
                let a = p[3] as u32;
                let un = |c: u8| ((c as u32 * 255 + a / 2).checked_div(a).unwrap_or(0)).min(255) as u8;
                [un(p[2]), un(p[1]), un(p[0]), p[3]]
            })
            .collect::<Vec<u8>>()
    };
    *POPUP_FRAME.lock().unwrap() = Some((pw as u32, ph as u32, rgba));
    let _ = w.emit_to("popup", "popup-glass", ());
}

/// The popup's latest glass: width and height (u32, little-endian), then RGBA; empty if none yet.
#[tauri::command]
fn popup_glass_frame() -> tauri::ipc::Response {
    #[cfg(windows)]
    if let Some((w, h, px)) = POPUP_FRAME.lock().unwrap().as_ref() {
        let mut out = Vec::with_capacity(8 + px.len());
        out.extend_from_slice(&w.to_le_bytes());
        out.extend_from_slice(&h.to_le_bytes());
        out.extend_from_slice(px);
        return tauri::ipc::Response::new(out);
    }
    tauri::ipc::Response::new(Vec::new())
}

/// Live glass while the popup is up: what is behind it is looked at several times a second and the
/// glass made again whenever it changed (a page scrolling, a video, a window moving behind). Over
/// a still screen it only looks, less often the longer nothing changes; it stops once hidden.
#[cfg(windows)]
fn popup_live(w: &tauri::WebviewWindow) {
    use std::sync::atomic::Ordering::SeqCst;
    // Shown again while the loop runs at its resting pace: back to looking often.
    POPUP_NUDGE.store(true, SeqCst);
    if POPUP_LIVE.swap(true, SeqCst) {
        return;
    }
    let w = w.clone();
    std::thread::spawn(move || {
        let mut still = 0u32;
        // Looks in a row that found the screen behind changed by itself (a video, an animated
        // wallpaper): the frosted glass needn't follow that at full speed, so it slows down.
        let mut busy = 0u32;
        loop {
            let mut nudged = false;
            let pause = match (busy, still) {
                (41.., _) => 400,
                (9.., _) => 200,
                (_, 0..=15) => 70,
                (_, 16..=60) => 160,
                (_, 61..=200) => 320,
                _ => 500,
            };
            // In short slices, so a move cuts a long pause short.
            let mut waited = 0;
            while waited < pause {
                std::thread::sleep(std::time::Duration::from_millis(35));
                waited += 35;
                if POPUP_NUDGE.swap(false, SeqCst) {
                    (still, nudged) = (0, true);
                    break;
                }
            }
            if !w.is_visible().unwrap_or(false) {
                POPUP_LIVE.store(false, SeqCst);
                // Shown again just now (its own start saw this loop still running): carry on.
                if w.is_visible().unwrap_or(false) && !POPUP_LIVE.swap(true, SeqCst) {
                    continue;
                }
                // Hidden: the screen it took and its glass (a few MB) are not kept (the next
                // showing takes them again first).
                *POPUP_BACK.lock().unwrap() = None;
                *POPUP_FRAME.lock().unwrap() = None;
                return;
            }
            if w.is_minimized().unwrap_or(false) {
                continue;
            }
            let changed = popup_snapshot(&w, false);
            if changed || nudged {
                // Moved, resized or restyled: full speed again.
                busy = if nudged { 0 } else { busy + 1 };
                still = 0;
                popup_glass(&w);
            } else {
                still += 1;
                // A screen that changes on and off (an animated wallpaper) stays slowed down; one
                // that has stopped is back at full speed within a few looks.
                busy /= 2;
            }
        }
    });
}

/// New glass now (a change of size or theme): the live loop looks again and remakes it.
#[cfg(windows)]
fn popup_glass_refresh() {
    POPUP_NUDGE.store(true, std::sync::atomic::Ordering::SeqCst);
}

/// 贴到屏幕 from the main window: the picture (raw RGBA; headers x-width, x-height) pinned near
/// the pointer, shrunk to fit the screen when it is larger.
#[tauri::command]
fn pin_image(app: AppHandle, request: Request<'_>) -> Result<(), String> {
    let (rgba, w, h) = rgba_of(&request)?;
    #[cfg(windows)]
    {
        use windows::Win32::Foundation::POINT;
        use windows::Win32::UI::WindowsAndMessaging::GetCursorPos;
        let mut at = POINT::default();
        unsafe {
            let _ = GetCursorPos(&mut at);
        }
        pin::show(
            rgba.clone(),
            w,
            h,
            (at.x - (w as i32).min(600) / 2, at.y - (h as i32).min(400) / 2),
            std::sync::Arc::new(|rgba: &[u8], w: u32, h: u32| drop(clipboard_image(w, h, rgba))),
            std::sync::Arc::new(move |rgba: &[u8], w: u32, h: u32| save_shot(&app, rgba, w, h)),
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
            menu::test(Some(tray_entries()), "E:/Projects/CatHide-Windows/.tools/shots/r2/tray-menu.png");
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
        // The 划词 popup and the 长截图 window follow at once (the popup's glass made again).
        let _ = app.emit("ui-theme", theme);
        popup_glass_refresh();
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
    if window.label() != "popup" {
        refrost(&window);
    }
}

/// The popup's window: no corners of Windows' own (its page draws a larger rounded pane) and no
/// system border.
#[cfg(windows)]
fn square_frame(w: &tauri::WebviewWindow) {
    use windows::Win32::Graphics::Dwm::{DwmSetWindowAttribute, DWMWA_BORDER_COLOR, DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_DONOTROUND};
    if let Ok(hwnd) = w.hwnd() {
        let hwnd = windows::Win32::Foundation::HWND(hwnd.0);
        let pref = DWMWCP_DONOTROUND;
        // DWMWA_COLOR_NONE: no border.
        let none: u32 = 0xFFFF_FFFE;
        unsafe {
            let _ = DwmSetWindowAttribute(hwnd, DWMWA_WINDOW_CORNER_PREFERENCE, &pref as *const _ as *const _, std::mem::size_of_val(&pref) as u32);
            let _ = DwmSetWindowAttribute(hwnd, DWMWA_BORDER_COLOR, &none as *const _ as *const _, 4);
        }
    }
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
fn popup_resize(window: tauri::WebviewWindow, height: f64, dark: Option<bool>) {
    #[cfg(windows)]
    {
        // The page's own light / dark, for its glass.
        if let Some(d) = dark {
            POPUP_DARK.store(if d { 2 } else { 1 }, std::sync::atomic::Ordering::Relaxed);
        }
        // `height`: the pane's; the window has the shadow's margin around it.
        let _ = window.set_size(tauri::LogicalSize::new(400.0 + 2.0 * POPUP_MARGIN, height.clamp(120.0, 560.0) + 2.0 * POPUP_MARGIN));
        if let (Ok(pos), Ok(size)) = (window.outer_position(), window.outer_size()) {
            let (x, y) = place(pos.x + size.width as i32 / 5, pos.y, size.width as i32, size.height as i32);
            if (x, y) != (pos.x, pos.y) {
                let _ = window.set_position(tauri::PhysicalPosition::new(x, y));
            }
        }
        popup_glass_refresh();
    }
    #[cfg(not(windows))]
    let _ = (window, height, dark);
}

/// Counts the popup's showings: a hide only frees it if it was not shown again meanwhile.
static POPUP_SHOWN: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

#[tauri::command]
fn popup_hide(window: tauri::WebviewWindow) {
    let _ = window.hide();
    // Kept a few minutes for the next selection (it opens at once), then closed: its WebView
    // holds tens of MB that an idle tray app should give back.
    let shown = POPUP_SHOWN.load(std::sync::atomic::Ordering::Relaxed);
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
        .invoke_handler(tauri::generate_handler![read_image, expand_image_paths, launch_paths, write_file, unique_path, detect_image, pdf_open, pdf_render, pdf_close, write_pdf, enhanced_ocr_status, enhanced_ocr_install, enhanced_ocr_remove, take_capture, take_capture_marks, copy_compressed, report_work, quit_app, snip_hotkey, set_snip_hotkey, app_prefs, set_app_pref, set_admin_hotkeys, set_record_prefs, set_snip_keys, take_open_settings, pick_record_dir, reset_record_dir, open_record_dir, record_test, update_check, update_pending, update_install, open_release_page, translate_config, set_translate_config, translate_models, translate_test, translate_image, translate_overlay, set_ai_ocr, select_hotkey, set_select_hotkey, popup_text, popup_resize, popup_hide, popup_glass_frame, translate_text, open_link, pin_image, long_image, long_action, long_test_show, set_ui_theme, set_window_theme, native_glass_test, popup_test_show, inplace_preview_test])
        .setup(|app| {
            let _ = APP.set(app.handle().clone());
            #[cfg(windows)]
            if let Some(dir) = addon_dir(app.handle()) {
                paddle::remove_pending(&dir);
                // An add-on from before the Korean model was part of it gets it now, quietly.
                std::thread::spawn(move || paddle::complete(&dir));
            }
            build_tray(app)?;
            #[cfg(windows)]
            {
                let key = Hotkey::load(app.handle());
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
                snip::set_selection_hotkey(sel.mods, sel.vk);
                if Prefs::load(app.handle()).admin_ready() {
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
                translate::set_addon_dir(addon_dir(app.handle()));
            }
            #[cfg(windows)]
            if autostart::enabled() {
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
