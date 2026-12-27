//! 录屏: the selected area recorded to an MP4 small enough to send in a chat. Only parts of
//! Windows are used, so nothing is added to the download:
//! - Windows.Graphics.Capture hands over the screen as GPU textures (our own bar and frame are
//!   left out with WDA_EXCLUDEFROMCAPTURE);
//! - D3D11 normally crops, scales and converts to NV12. On affected adapters, window
//!   recording uses two shader passes, with a software fallback before capture;
//! - Media Foundation's sink writer encodes H.264 or hardware HEVC
//!   and AAC into the MP4;
//! - WASAPI records what the speakers play (loopback) and / or the microphone; both are mixed.
//!
//! Frames are written at a fixed rate (the last picture again when nothing changed: almost free
//! for the encoder), so every player handles the file; a still screen costs next to nothing.

mod compat;
mod window;

use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicIsize, AtomicU64, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::time::{Duration, Instant};

use windows::core::{w, Interface, HSTRING, PCWSTR};
use windows::Foundation::TimeSpan;
use windows::Graphics::Capture::{Direct3D11CaptureFramePool, GraphicsCaptureAccess, GraphicsCaptureAccessKind, GraphicsCaptureItem};
use windows::Graphics::DirectX::Direct3D11::IDirect3DDevice;
use windows::Graphics::SizeInt32;
use windows::Graphics::DirectX::DirectXPixelFormat;
use windows::Win32::Foundation::{CloseHandle, COLORREF, HANDLE, HMODULE, HWND, LPARAM, LRESULT, POINT, RECT, SIZE, WPARAM};
use windows::Win32::Graphics::Dwm::{DwmGetWindowAttribute, DWMWA_EXTENDED_FRAME_BOUNDS};
use windows::Win32::Graphics::Direct3D::D3D_DRIVER_TYPE_UNKNOWN;
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_FORMAT_NV12, DXGI_RATIONAL, DXGI_SAMPLE_DESC};
use windows::Win32::Graphics::Dxgi::{CreateDXGIFactory1, IDXGIAdapter1, IDXGIDevice, IDXGIFactory1};
use windows::Win32::Graphics::Gdi::{CreateSolidBrush, EnumDisplaySettingsW, GetMonitorInfoW, MonitorFromPoint, MonitorFromWindow, DEVMODEW, ENUM_CURRENT_SETTINGS, HMONITOR, MONITORINFO, MONITORINFOEXW, MONITOR_DEFAULTTONEAREST};
use windows::Win32::Graphics::GdiPlus as gp;
use windows::Win32::Media::Audio::*;
use windows::Win32::Media::MediaFoundation::*;
use windows::Win32::System::Com::{CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize, CLSCTX_ALL, COINIT_MULTITHREADED};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::{GetCurrentThread, GetCurrentThreadId, SetThreadPriority, THREAD_PRIORITY_ABOVE_NORMAL, THREAD_PRIORITY_NORMAL, CreateWaitableTimerExW, SetWaitableTimer, WaitForSingleObject, CREATE_WAITABLE_TIMER_HIGH_RESOLUTION, INFINITE, TIMER_ALL_ACCESS};
use windows::Win32::System::WinRT::Direct3D11::{CreateDirect3D11DeviceFromDXGIDevice, IDirect3DDxgiInterfaceAccess};
use windows::Win32::System::WinRT::Graphics::Capture::IGraphicsCaptureItemInterop;
use windows::Win32::UI::HiDpi::{GetDpiForMonitor, SetThreadDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, MDT_EFFECTIVE_DPI};
use windows::Win32::UI::WindowsAndMessaging::*;

/// 画质 (index = the setting) and 声音.
#[derive(Clone, Copy)]
pub struct Options {
    pub quality: u8,
    pub hevc: bool,
    pub system_audio: bool,
    pub mic: bool,
    /// 倒计时: seconds before the recording starts (0 = at once).
    pub countdown: u32,
    /// The mouse pointer in the video.
    pub cursor: bool,
}

#[derive(Clone, Copy)]
pub enum Source {
    /// Virtual-screen pixels; recorded on the monitor holding most of it.
    Area(RECT),
    /// One window, wherever it goes and whatever covers it; the recording ends when it is
    /// closed. A resized window is fitted into the first size (black bars).
    Window(HWND),
}

pub struct Finished {
    pub path: PathBuf,
    pub seconds: f64,
    pub bytes: u64,
    pub size: (u32, u32),
    pub fps: u32,
    /// Sound that was asked for but could not be recorded ("麦克风" when Windows' privacy
    /// settings keep desktop apps from it, for instance).
    pub missing: Option<&'static str>,
    /// The requested quality exceeded the software encoder limit.
    pub lowered: bool,
    /// Actual video codec, including fallback if the hardware rejects the format.
    pub hevc: bool,
    /// Frames left out because the computer fell behind.
    pub dropped: u64,
}

/// The largest picture (long side × short side), frames per second and the bitrate at that size;
/// smaller areas get a smaller share of it.
struct Preset {
    long: u32,
    short: u32,
    fps: u32,
    bps: u32,
}

/// The first five indices are stored by older versions. Append new combinations only.
const PRESETS: [Preset; 9] = [
    Preset { long: 1280, short: 720, fps: 30, bps: 1_000_000 },
    Preset { long: 1920, short: 1080, fps: 30, bps: 2_500_000 },
    Preset { long: 1920, short: 1080, fps: 60, bps: 5_000_000 },
    Preset { long: 2560, short: 1440, fps: 60, bps: 8_000_000 },
    Preset { long: 2560, short: 1440, fps: 120, bps: 12_000_000 },
    Preset { long: 1280, short: 720, fps: 60, bps: 2_000_000 },
    Preset { long: 1280, short: 720, fps: 120, bps: 3_000_000 },
    Preset { long: 1920, short: 1080, fps: 120, bps: 7_500_000 },
    Preset { long: 2560, short: 1440, fps: 30, bps: 4_000_000 },
];

const AAC_BYTES_PER_SEC: u32 = 16_000;
pub type Profiles = [(u32, u32, u32, u32); PRESETS.len()];

pub fn quality_index(id: u8) -> u8 {
    if (id as usize) < PRESETS.len() { id } else { 1 }
}

fn effective_quality(id: u8, software: bool) -> u8 {
    let id = quality_index(id);
    let p = &PRESETS[id as usize];
    // Software encoding is capped at 1080p / 30. Do not upscale 720p for the fallback.
    if software && (p.short > 1080 || p.fps > 30) { u8::from(p.short >= 1080) } else { id }
}

fn codec_bitrate(bps: u32, hevc: bool) -> u32 {
    if hevc { bps * 68 / 100 } else { bps }
}

/// Short side, fps, MB/min with H.264, MB/min with HEVC. Both audio sources mix to one track.
pub fn profiles(with_audio: bool) -> Profiles {
    let audio = if with_audio { AAC_BYTES_PER_SEC } else { 0 };
    PRESETS.each_ref().map(|p| {
        let mb = |hevc| ((codec_bitrate(p.bps, hevc) / 8 + audio) * 60 + 500_000) / 1_000_000;
        (p.short, p.fps, mb(false), mb(true))
    })
}

/// The monitor's refresh rate in Hz (None when Windows doesn't say).
unsafe fn refresh_rate(monitor: HMONITOR) -> Option<u32> {
    let mut info = MONITORINFOEXW::default();
    info.monitorInfo.cbSize = std::mem::size_of::<MONITORINFOEXW>() as u32;
    if !GetMonitorInfoW(monitor, &mut info as *mut MONITORINFOEXW as *mut MONITORINFO).as_bool() {
        return None;
    }
    let mut mode = DEVMODEW { dmSize: std::mem::size_of::<DEVMODEW>() as u16, ..Default::default() };
    if !EnumDisplaySettingsW(PCWSTR(info.szDevice.as_ptr()), ENUM_CURRENT_SETTINGS, &mut mode).as_bool() {
        return None;
    }
    Some(mode.dmDisplayFrequency).filter(|&hz| hz >= 24)
}

/// Use each frame in order when the clocks match. WGC can deliver two
/// presents together, followed by an empty tick. At lower recording rates
/// select frames by source timestamp before doing any GPU work.
fn capture_rate(hz: Option<u32>, target: u32) -> (u32, bool) {
    let refresh = hz.unwrap_or(120);
    let fps = if refresh + 2 < target { refresh } else { target };
    (fps, refresh <= fps + 2)
}

/// WGC still captures the entire source when an area is selected. Allow a
/// short scheduling stall before the conversion callback runs. Limit extra
/// BGRA pixels to 64 MiB, independently of the scaled encoder queue.
fn capture_buffers(width: i32, height: i32, fps: u32) -> i32 {
    let bytes = width.max(1) as u64 * height.max(1) as u64 * 4;
    let extra = (64 * 1024 * 1024 / bytes).min(fps.div_ceil(30) as u64);
    2 + extra as i32
}

/// The capture timestamps are in units of 100 ns. Keep the fractional
/// remainder between frames instead of rounding every new deadline.
fn sample_due(next: &mut Option<i64>, time: Option<i64>, fps: u32) -> bool {
    const SECOND: i64 = 10_000_000;
    let Some(t) = time else { *next = None; return true };
    let tick = t.saturating_mul(fps as i64);
    let due = next.unwrap_or(tick);
    // Allow 2 ms of source jitter, less than one refresh even at 360 Hz.
    // A fraction of the *output* period would accept the third refresh
    // instead of the fourth when recording 120 Hz at 30 fps.
    if tick.saturating_add(20_000 * fps as i64) < due { return false; }
    let base = if tick.saturating_sub(due) >= SECOND { tick } else { due };
    *next = Some(base.saturating_add(SECOND));
    true
}

/// Sound in the file: 48 kHz stereo, AAC at 128 kbit/s.
const RATE: u32 = 48_000;
/// The sound written trails the clock by this much, so late packets still land in place.
const LAG: f64 = 0.15;
/// Pictures kept for the encoder, which may still be reading earlier ones.
const RING: usize = 8;

fn queue_capacity(fps: u32) -> usize {
    fps.div_ceil(4) as usize + 1
}

static ACTIVE: AtomicBool = AtomicBool::new(false);
static STOP: AtomicBool = AtomicBool::new(false);
static PAUSED: AtomicBool = AtomicBool::new(false);
/// Recorded time so far (pauses left out), for the bar.
static ELAPSED_MS: AtomicU64 = AtomicU64::new(0);
/// Seconds left before the recording starts (倒计时), for the bar; 0 once it runs.
static COUNTDOWN: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

pub fn active() -> bool {
    ACTIVE.load(Ordering::Relaxed)
}

/// Ends the recording; the file is finished by `record`.
pub fn stop() {
    STOP.store(true, Ordering::Relaxed);
}

fn toggle_pause() {
    PAUSED.fetch_xor(true, Ordering::Relaxed);
}

/// The output picture: the area scaled down to fit the preset, even sides (NV12 needs them).
fn fit(w: u32, h: u32, p: &Preset) -> (u32, u32) {
    let (long, short) = (w.max(h) as f64, w.min(h) as f64);
    let k = (p.long as f64 / long).min(p.short as f64 / short).min(1.0);
    let even = |v: f64| ((v.round() as u32) & !1).max(16);
    (even(w as f64 * k), even(h as f64 * k))
}

/// The preset's bitrate for a smaller picture: in proportion to its pixels, but at least 30%
/// (small pictures need relatively more).
fn bitrate(w: u32, h: u32, p: &Preset) -> u32 {
    let share = (w as f64 * h as f64) / (p.long as f64 * p.short as f64);
    (p.bps as f64 * share.clamp(0.3, 1.0)) as u32
}

// Timestamp names have one-second precision. Never overwrite a previous recording
// or delete it when a new capture fails to start.
fn reserve_recording(path: &Path) -> Result<PathBuf, String> {
    let mut candidate = path.to_owned();
    let mut n = 1;
    loop {
        match std::fs::File::create_new(&candidate) {
            Ok(_) => return Ok(candidate),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
                n += 1;
                let stem = path.file_stem().unwrap_or_default().to_string_lossy();
                candidate = path.with_file_name(format!("{stem}-{n}.mp4"));
            }
            Err(e) => return Err(format!("无法创建录屏文件，请检查保存位置（{e}）")),
        }
    }
}

/// Records until `stop` (blocking) and finishes the file. On failure the file is removed.
pub fn record(source: Source, path: &Path, opts: Options) -> Result<Finished, String> {
    if ACTIVE.swap(true, Ordering::Relaxed) {
        return Err("已经在录屏了".into());
    }
    STOP.store(false, Ordering::Relaxed);
    PAUSED.store(false, Ordering::Relaxed);
    ELAPSED_MS.store(0, Ordering::Relaxed);
    // 倒计时: 完成 on the bar (取消 then) or R in the overlay calls it off.
    for left in (1..=opts.countdown).rev() {
        COUNTDOWN.store(left, Ordering::Relaxed);
        for _ in 0..20 {
            if STOP.load(Ordering::Relaxed) {
                COUNTDOWN.store(0, Ordering::Relaxed);
                ACTIVE.store(false, Ordering::Relaxed);
                return Err("已取消录屏".into());
            }
            std::thread::sleep(Duration::from_millis(50));
        }
    }
    COUNTDOWN.store(0, Ordering::Relaxed);
    let result = reserve_recording(path).and_then(|path| unsafe {
        SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        // Frames on time even when the computer is busy (the work itself is small).
        let _ = SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_ABOVE_NORMAL);
        let r = media_session(|| capture(source, &path, opts));
        let _ = SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_NORMAL);
        if r.is_err() { let _ = std::fs::remove_file(&path); }
        r
    });
    ACTIVE.store(false, Ordering::Relaxed);
    result
}

fn media_session<T>(run: impl FnOnce() -> Result<T, String>) -> Result<T, String> {
    unsafe {
        use windows::Win32::System::WinRT::{RoInitialize, RoUninitialize, RO_INIT_MULTITHREADED};
        RoInitialize(RO_INIT_MULTITHREADED).map_err(fail("录制线程"))?;
        let result = match MFStartup(MF_VERSION, MFSTARTUP_NOSOCKET) {
            Ok(()) => {
                let result = run();
                let _ = MFShutdown();
                result
            }
            Err(_) => Err("Windows 缺少媒体功能，请先安装媒体功能包。".into()),
        };
        RoUninitialize();
        result
    }
}

/// The display uses exactly the same fallback map as capture, without changing saved choices.
pub fn encoder_support() -> Result<(bool, Vec<u8>), String> {
    media_session(|| unsafe {
        let soft = software_only();
        let effective = (0..PRESETS.len()).map(|i| effective_quality(i as u8, soft)).collect();
        Ok((!soft && hardware_encoder(MFVideoFormat_HEVC), effective))
    })
}

unsafe fn software_only() -> bool {
    std::env::var_os("CATHIDE_TEST_SOFT_ENCODER").is_some() || !hardware_encoder(MFVideoFormat_H264)
}

fn fail(what: &'static str) -> impl Fn(windows::core::Error) -> String {
    move |e| format!("录屏失败：{what}（{:#010X}）", e.code().0)
}

/// A D3D11 device that can run the video processor, on the graphics card showing `monitor`
/// when it can (the picture then never crosses cards).
unsafe fn device_for(monitor: Option<HMONITOR>, window: bool) -> Option<(ID3D11Device, ID3D11DeviceContext, bool)> {
    let factory: IDXGIFactory1 = CreateDXGIFactory1().ok()?;
    let mut adapters: Vec<IDXGIAdapter1> = Vec::new();
    while let Ok(a) = factory.EnumAdapters1(adapters.len() as u32) {
        adapters.push(a);
    }
    let shows = |a: &IDXGIAdapter1| {
        let mut i = 0;
        while let Ok(o) = a.EnumOutputs(i) {
            if o.GetDesc().is_ok_and(|d| Some(d.Monitor) == monitor) {
                return true;
            }
            i += 1;
        }
        false
    };
    adapters.sort_by_key(|a| !shows(a));
    for a in adapters {
        let (mut device, mut context) = (None, None);
        let compat = a.GetDesc1().is_ok_and(|d| compat::avoid_video_processor(window, d.VendorId, d.DeviceId));
        let mut flags = D3D11_CREATE_DEVICE_BGRA_SUPPORT;
        if !compat { flags |= D3D11_CREATE_DEVICE_VIDEO_SUPPORT; }
        if D3D11CreateDevice(&a, D3D_DRIVER_TYPE_UNKNOWN, HMODULE::default(), flags, None, D3D11_SDK_VERSION, Some(&mut device), None, Some(&mut context)).is_ok() {
            if let (Some(d), Some(c)) = (device, context) {
                if compat || d.cast::<ID3D11VideoDevice>().is_ok() {
                    return Some((d, c, compat));
                }
            }
        }
    }
    None
}

unsafe fn texture(device: &ID3D11Device, w: u32, h: u32, format: windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT, bind: u32) -> Result<ID3D11Texture2D, String> {
    let desc = D3D11_TEXTURE2D_DESC {
        Width: w,
        Height: h,
        MipLevels: 1,
        ArraySize: 1,
        Format: format,
        SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
        Usage: D3D11_USAGE_DEFAULT,
        BindFlags: bind,
        CPUAccessFlags: 0,
        MiscFlags: 0,
    };
    let mut t = None;
    device.CreateTexture2D(&desc, None, Some(&mut t)).map_err(fail("显存"))?;
    t.ok_or_else(|| "录屏失败：显存".to_string())
}

fn pack(a: u32, b: u32) -> u64 {
    (a as u64) << 32 | b as u64
}

unsafe fn media_type(major: &windows::core::GUID, sub: &windows::core::GUID) -> Result<IMFMediaType, String> {
    let t = MFCreateMediaType().map_err(fail("编码器"))?;
    t.SetGUID(&MF_MT_MAJOR_TYPE, major).map_err(fail("编码器"))?;
    t.SetGUID(&MF_MT_SUBTYPE, sub).map_err(fail("编码器"))?;
    Ok(t)
}

fn source_rect(area: Option<RECT>, width: i32, height: i32) -> Option<RECT> {
    let full = RECT { left: 0, top: 0, right: width, bottom: height };
    let r = area.unwrap_or(full);
    let crop = RECT { left: r.left.max(0), top: r.top.max(0), right: r.right.min(width), bottom: r.bottom.min(height) };
    (crop.right.saturating_sub(crop.left) >= 16 && crop.bottom.saturating_sub(crop.top) >= 16).then_some(crop)
}

/// WGC clips large content, but smaller content can be read directly from
/// the existing allocation. Keep that capacity through a shrink/restore.
/// Allow a little growth room for a live drag, bounded for large displays.
fn grow_pool(old: SizeInt32, size: SizeInt32) -> Option<SizeInt32> {
    if size.Width <= old.Width && size.Height <= old.Height { return None; }
    let expand = |prev: i32, new: i32| {
        if new <= prev { prev } else { new.saturating_add((prev / 4).min(256)).min(16_384).max(new) }
    };
    let grown = SizeInt32 { Width: expand(old.Width, size.Width), Height: expand(old.Height, size.Height) };
    let pixels = |s: SizeInt32| s.Width as i64 * s.Height as i64;
    // Rotation should not reserve a square the size of the longer side.
    Some(if pixels(grown) - pixels(size) > 4 * 1024 * 1024 { size } else { grown })
}

// Windows can deliver desktop updates outside the selected area, or
// several updates for a single refresh. Never read screen pixels back to
// the CPU. No change metadata (older Windows) means normal FIFO delivery.
fn damage(frame: &windows::Graphics::Capture::Direct3D11CaptureFrame, crop: RECT) -> Option<u64> {
    let regions = frame.DirtyRegions().ok()?;
    let count = regions.Size().ok()?;
    if !(1..=64).contains(&count) { return None; }
    let mut pixels = 0u64;
    for i in 0..count {
        let r = regions.GetAt(i).ok()?;
        let w = r.X.saturating_add(r.Width).min(crop.right).saturating_sub(r.X.max(crop.left));
        let h = r.Y.saturating_add(r.Height).min(crop.bottom).saturating_sub(r.Y.max(crop.top));
        if w > 0 && h > 0 { pixels = pixels.saturating_add(w as u64 * h as u64); }
    }
    Some(pixels)
}

// A small change (e.g. a clock or cursor) can also be a real frame. Only
// fold it into a much larger, still-pending repaint within one tick. Two
// equally significant repaints may share a timestamp on WebView2.
fn minor_update(previous: Option<(i64, u64)>, next: Option<(i64, u64)>, fps: u32) -> bool {
    let Some(((start, before), (end, after))) = previous.zip(next) else { return false };
    let elapsed = end.saturating_sub(start);
    elapsed >= 0 && elapsed <= 10_500_000 / fps as i64 && before > after.saturating_mul(16)
}

unsafe fn capture(source: Source, path: &Path, opts: Options) -> Result<Finished, String> {
    // A failed shader or encoder setup can fall back before the first frame.
    // Drop all resources before retrying. Never restart a recording in progress.
    let mut retry = false;
    let result = capture_once(source, path, opts, false, &mut retry);
    if retry && result.is_err() && !STOP.load(Ordering::Relaxed) {
        return capture_once(source, path, opts, true, &mut retry);
    }
    result
}

unsafe fn capture_once(source: Source, path: &Path, opts: Options, cpu_retry: bool, retry: &mut bool) -> Result<Finished, String> {
    let interop = windows::core::factory::<GraphicsCaptureItem, IGraphicsCaptureItemInterop>().map_err(|_| "这个版本的 Windows 不支持录屏（需要 Windows 10 1903 或更新）。".to_string())?;
    // What to record and which part of it.
    let window = match source {
        Source::Window(h) => Some(h),
        Source::Area(_) => None,
    };
    if window.is_some_and(|h| IsIconic(h).as_bool()) {
        return Err("这个窗口最小化了，先把它打开再录。".into());
    }
    let (item, monitor, area): (GraphicsCaptureItem, Option<HMONITOR>, Option<RECT>) = match source {
        Source::Area(a) => {
            let monitor = MonitorFromPoint(POINT { x: (a.left + a.right) / 2, y: (a.top + a.bottom) / 2 }, MONITOR_DEFAULTTONEAREST);
            let mut info = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
            let _ = GetMonitorInfoW(monitor, &mut info);
            let m = info.rcMonitor;
            let r = RECT { left: a.left.max(m.left) - m.left, top: a.top.max(m.top) - m.top, right: a.right.min(m.right) - m.left, bottom: a.bottom.min(m.bottom) - m.top };
            (interop.CreateForMonitor(monitor).map_err(fail("屏幕"))?, Some(monitor), Some(r))
        }
        Source::Window(hwnd) => (interop.CreateForWindow(hwnd).map_err(fail("窗口"))?, Some(MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST)), None),
    };
    let Some((device, context, compat)) = device_for(monitor, window.is_some()) else {
        return Err("录屏失败：没有找到能用的显卡。".into());
    };
    let soft = cpu_retry || software_only();
    let cpu = cpu_retry || (compat && soft);
    let shader = compat && !cpu;
    let quality = effective_quality(opts.quality, soft);
    let lowered = quality != quality_index(opts.quality);
    let preset = &PRESETS[quality as usize];
    // 120 frames a second only on a screen that shows that many.
    // (59 or 119 Hz screens count as 60 and 120.)
    let (fps, in_order) = capture_rate(monitor.and_then(|m| refresh_rate(m)), preset.fps);
    let size = item.Size().map_err(fail("屏幕"))?;
    let crop = source_rect(area, size.Width, size.Height).ok_or("选区太小，没法录屏。")?;
    let (cw, ch) = ((crop.right - crop.left) as u32, (crop.bottom - crop.top) as u32);
    let (ow, oh) = fit(cw, ch, preset);
    // Fewer frames than the preset (a slower screen): fewer bits, though not in proportion.
    let bps = (bitrate(ow, oh, preset) as f64 * (fps as f64 / preset.fps as f64).sqrt()) as u32;

    if !shader {
        if let Ok(mt) = context.cast::<ID3D11Multithread>().or_else(|_| device.cast()) {
            let _ = mt.SetMultithreadProtected(true);
        }
    }

    let wrap = |dev: &ID3D11Device| -> windows::core::Result<IDirect3DDevice> {
        let dxgi: IDXGIDevice = dev.cast()?;
        CreateDirect3D11DeviceFromDXGIDevice(&dxgi)?.cast()
    };
    let rt = wrap(&device).map_err(fail("显卡"))?;
    // No yellow border around the area (Windows 11; ignored where unsupported).
    if let Ok(op) = GraphicsCaptureAccess::RequestAccessAsync(GraphicsCaptureAccessKind::Borderless) {
        let _ = op.join();
    }
    let format = DirectXPixelFormat::B8G8R8A8UIntNormalized;
    // Leave room for restoring a normal window or maximising it, without
    // repeatedly replacing live WGC surfaces during a drag.
    let mut pool_size = if compat { compat::reserve(size, monitor) } else { size };
    let buffers = capture_buffers(pool_size.Width, pool_size.Height, fps);
    let pool = Direct3D11CaptureFramePool::CreateFreeThreaded(&rt, format, buffers, pool_size)
        .map_err(fail("屏幕"))?;
    let session = pool.CreateCaptureSession(&item).map_err(fail("屏幕"))?;
    let _ = session.SetIsBorderRequired(false);
    let _ = session.SetIsCursorCaptureEnabled(opts.cursor);
    // A second clock in WGC filters out early presents, including a 60 fps
    // window on a 120 Hz display. Sample at the requested rate in one place.
    let _ = session.SetMinUpdateInterval(TimeSpan { Duration: 0 });

    let encoding_device = (!cpu).then(|| device.clone());
    let mut pipeline = if shader {
        *retry = true;
        let renderer = window::Renderer::new(&device, &context, pool_size, (ow, oh), fps)?;
        *retry = false;
        Pipeline::Shader(renderer)
    } else if cpu {
        Pipeline::Cpu(compat::Readback::new(&device, pool_size)?)
    } else {
        let vdev = device.cast().map_err(fail("显卡"))?;
        let vctx = context.cast().map_err(fail("显卡"))?;
        let stage = Stage::new(&device, &vdev, &vctx, crop, (ow, oh), fps)?;
        Pipeline::Gpu { vdev, vctx, stage }
    };

    // The sound, opened before the file so the file knows whether it has any.
    let mut sound: Vec<AudioIn> = Vec::new();
    let mut missing = None;
    for (wanted, flow, name) in [(opts.system_audio, eRender, "系统声音"), (opts.mic, eCapture, "麦克风")] {
        if wanted {
            match AudioIn::open(flow) {
                Some(a) => sound.push(a),
                None => missing = Some(if missing.is_some() { "声音" } else { name }),
            }
        }
    }

    let mut previous_crop = crop;
    let mut last_change = None;
    let mut next = None;
    let convert = move |pool: &Direct3D11CaptureFramePool, paused: bool| -> Result<Option<Captured>, String> {
        let Ok(frame) = pool.TryGetNextFrame() else { return Ok(None) };
        if paused {
            next = None;
            last_change = None;
            let _ = frame.Close();
            return Ok(None);
        }
        // Keep the last complete picture while minimised or resizing. Never mix pixels
        // from the old allocation with a partial frame from the new one.
        let time = frame.SystemRelativeTime().ok().map(|t| t.Duration);
        let Ok(c) = frame.ContentSize() else { return Ok(None) };
        let Some(crop) = source_rect(area, c.Width, c.Height) else {
            let _ = frame.Close();
            return Ok(None);
        };
        if let Some(cap) = grow_pool(pool_size, c) {
            // This frame is clipped. Return it before replacing any WGC
            // buffers. Only grow the video processor if its input grows.
            frame.Close().map_err(fail("释放画面"))?;
            drop(frame);
            let larger = source_rect(area, cap.Width, cap.Height).ok_or("选区太小，没法录屏。")?;
            let buffers = capture_buffers(cap.Width, cap.Height, fps);
            let rt = wrap(&device).map_err(fail("显卡"))?;
            context.Flush();
            pool.Recreate(&rt, format, buffers, cap).map_err(fail("调整录屏尺寸"))?;
            match &mut pipeline {
                Pipeline::Shader(renderer) => renderer.grow(&device, cap)?,
                Pipeline::Cpu(reader) => *reader = compat::Readback::new(&device, cap)?,
                Pipeline::Gpu { vdev, vctx, stage } => {
                    if larger.right > stage.capacity.right || larger.bottom > stage.capacity.bottom {
                        *stage = Stage::new(&device, vdev, vctx, larger, (ow, oh), fps)?;
                    }
                }
            }
            next = None;
            last_change = None;
            pool_size = cap;
            return Ok(None);
        }
        if crop != previous_crop {
            previous_crop = crop;
            // A live drag can change the crop on every 120 Hz refresh.
            // Keep sampling at the selected output rate during a resize.
            if !compat { next = None; }
            last_change = None;
        }
        let changed = if area.is_some() { damage(&frame, crop) } else { None };
        let change = time.zip(changed);
        let revision = in_order && minor_update(last_change, change, fps);
        let outside = changed == Some(0) && last_change.is_some() && !opts.cursor;
        if outside || (!in_order && !sample_due(&mut next, time, fps)) {
            let _ = frame.Close();
            return Ok(None);
        }
        let tex: Option<ID3D11Texture2D> = frame.Surface().ok().and_then(|s| s.cast::<IDirect3DDxgiInterfaceAccess>().ok()).and_then(|a| a.GetInterface().ok());
        let Some(tex) = tex else { return Ok(None) };
        let mut desc = D3D11_TEXTURE2D_DESC::default();
        tex.GetDesc(&mut desc);
        let (right, bottom) = (crop.right as u32, crop.bottom as u32);
        if right > desc.Width || bottom > desc.Height {
            return Ok(None);
        }
        let (vdev, vctx, st) = match &mut pipeline {
            Pipeline::Gpu { vdev, vctx, stage } => (vdev, vctx, stage),
            Pipeline::Shader(renderer) => {
                let region = D3D11_BOX { left: 0, top: 0, front: 0, right, bottom, back: 1 };
                context.CopySubresourceRegion(&renderer.input, 0, 0, 0, 0, &tex, 0, Some(&region));
                let _ = frame.Close();
                drop(tex);
                return renderer.capture(&device, &context, crop, fps, time);
            }
            Pipeline::Cpu(reader) => {
                // Map only our private staging texture, after returning the WGC frame.
                reader.copy(&context, &tex, crop);
                let _ = frame.Close();
                drop(tex);
                let picture = reader.read(&context, crop, (ow, oh))?;
                return Ok(Some(Captured { picture: Picture::Cpu(picture), time, revision: false, idle: None }));
            }
        };
        if crop != st.crop { st.resize(&context, vctx, crop, ow, oh); }
        let bx = D3D11_BOX { left: crop.left as u32, top: crop.top as u32, front: 0, right, bottom, back: 1 };
        context.CopySubresourceRegion(&st.tex, 0, 0, 0, 0, &tex, 0, Some(&bx));
        let _ = frame.Close();
        let Some((picture, view)) = st.output(&device, vdev, ow, oh, fps)? else { return Ok(None) };
        let streams = [D3D11_VIDEO_PROCESSOR_STREAM { Enable: true.into(), pInputSurface: std::mem::ManuallyDrop::new(Some(st.input.clone())), ..Default::default() }];
        let result = vctx.VideoProcessorBlt(&st.vp, &view, 0, &streams);
        let [mut s] = streams;
        std::mem::ManuallyDrop::drop(&mut s.pInputSurface);
        result.map_err(fail("转换录屏画面"))?;
        if !revision { last_change = change; }
        Ok(Some(Captured { picture: Picture::Gpu(picture), time, revision, idle: None }))
    };
    let mut frames = subscribe(pool, session, fps, convert)?;
    let with_audio = !sound.is_empty();
    let prefer_hevc = opts.hevc && !soft && hardware_encoder(MFVideoFormat_HEVC);
    *retry = shader;
    let result = frame_pipe(fps, move |tx| {
        *retry = false;
        frames.session.StartCapture().map_err(fail("屏幕"))?;
        // Give a desktop surface up to one refresh to collect cursor and
        // compositor updates. Start both media clocks after this short preroll.
        let mut prime = window.is_none() && in_order;
        let mut waited = Instant::now();
        let first = loop {
            if STOP.load(Ordering::Relaxed) || window.is_some_and(|h| !IsWindow(Some(h)).as_bool()) {
                return Err("已取消录屏".into());
            }
            // Pausing during startup suppresses WGC delivery, not a capture timeout.
            if PAUSED.load(Ordering::Relaxed) {
                frames.take(0)?;
                waited = Instant::now();
                std::thread::sleep(Duration::from_millis(30));
                continue;
            }
            if prime && !frames.pending().pending.is_empty() {
                prime = false;
                std::thread::sleep(frame_due(1, fps));
                continue;
            }
            if let Some(frame) = frames.take(BURST)? { break frame; }
            if waited.elapsed() > Duration::from_secs(3) {
                return Err(if window.is_some() { "录屏失败：没有拿到这个窗口的画面（有些程序不允许录制）。".into() } else { "录屏失败：没有拿到屏幕画面。".into() });
            }
            std::thread::sleep(Duration::from_millis(5));
        };
        for s in &sound { let _ = s.client.Start(); }
        let result = capture_clock(fps, window, first, &mut frames, &mut sound, &tx);
        for s in &sound { let _ = s.client.Stop(); }
        // Stop WGC before dropping the sender, while the encoder is still alive.
        drop(frames);
        result
    }, |rx, ready| {
        CoInitializeEx(None, COINIT_MULTITHREADED).ok().map_err(fail("编码线程"))?;
        let _ = SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_ABOVE_NORMAL);
        let encoded = encode_frames(encoding_device.as_ref(), path, (ow, oh), fps, bps, soft, with_audio, prefer_hevc, rx, ready);
        CoUninitialize();
        encoded
    });
    let ((index, dropped), hevc) = result?;
    if index < 3 {
        return Err("录制时间太短，没有保存。".into());
    }
    let bytes = std::fs::metadata(path).map(|m| m.len()).unwrap_or(0);
    Ok(Finished { path: path.to_path_buf(), seconds: index as f64 / fps as f64, bytes, size: (ow, oh), fps, missing, lowered, hevc, dropped })
}

type Surface = Arc<ID3D11Texture2D>;

enum Pipeline {
    Shader(window::Renderer),
    Gpu { vdev: ID3D11VideoDevice, vctx: ID3D11VideoContext, stage: Stage },
    Cpu(compat::Readback),
}

#[derive(Clone)]
enum Picture {
    Gpu(Surface),
    Cpu(Arc<Vec<u8>>),
}

struct Captured {
    picture: Picture,
    time: Option<i64>,
    revision: bool,
    idle: Option<Surface>,
}

/// Additional pictures WGC can deliver together, without building up drift.
const BURST: usize = 3;

/// Keep up to 150 ms of early or delayed pictures at the target frame rate.
fn capture_backlog(fps: u32) -> u64 {
    (fps * 3).div_ceil(20) as u64
}

struct Inbox<T> {
    pending: VecDeque<T>,
    error: Option<String>,
}

impl<T> Inbox<T> {
    fn push(&mut self, value: Result<T, String>, limit: usize) {
        match value {
            Ok(v) => {
                if self.pending.len() == limit { self.pending.pop_front(); }
                self.pending.push_back(v);
            }
            Err(e) => self.error = Some(e),
        }
    }

    fn take(&mut self, keep: usize) -> Result<Option<T>, String> {
        if let Some(error) = self.error.take() { return Err(error); }
        // Keep a small delivery burst, not accumulating latency when the
        // display runs slightly faster than its nominal refresh rate.
        self.pending.drain(..self.pending.len().saturating_sub(keep));
        Ok(self.pending.pop_front())
    }

    /// WGC can give two distinct pictures the same timestamp, then jump two
    /// ticks. Reserve one slot per queued picture before holding a still.
    /// Count them under the same lock as the pop so a burst cannot race it.
    fn take_due(&mut self, overdue: u64) -> Result<Option<(T, u64)>, String> {
        let picture = self.take(overdue as usize + BURST)?;
        let vacant = overdue.saturating_sub(self.pending.len() as u64);
        Ok(picture.map(|p| (p, vacant)))
    }
}

type Converter = dyn FnMut(&Direct3D11CaptureFramePool, bool) -> Result<Option<Captured>, String> + Send;

struct Frames {
    resume_at: Option<i64>,
    conversion: Arc<Mutex<Option<Box<Converter>>>>,
    pool: Direct3D11CaptureFramePool,
    session: windows::Graphics::Capture::GraphicsCaptureSession,
    token: i64,
    inbox: Arc<Mutex<Inbox<Captured>>>,
}

impl Frames {
    fn pending(&self) -> std::sync::MutexGuard<'_, Inbox<Captured>> {
        let mut inbox = self.inbox.lock().unwrap_or_else(|e| e.into_inner());
        discard_before(&mut inbox.pending, self.resume_at, |frame| frame.time);
        inbox
    }

    fn take(&self, keep: usize) -> Result<Option<Captured>, String> {
        self.pending().take(keep)
    }

    unsafe fn resume(&mut self, timer: Option<HANDLE>, fps: u32) -> Result<(), String> {
        self.take(0)?;
        self.resume_at = capture_timestamp();
        // As on startup, let the first new picture anchor the video and sound
        // clocks. A static or minimised source must not delay resume indefinitely.
        let until = Instant::now() + frame_due(1, fps) + Duration::from_millis(5);
        while Instant::now() < until && !PAUSED.load(Ordering::Relaxed) && !STOP.load(Ordering::Relaxed) {
            {
                let inbox = self.pending();
                if !inbox.pending.is_empty() || inbox.error.is_some() { break; }
            }
            wait(timer, Duration::from_millis(1));
        }
        Ok(())
    }
}

// WGC uses QPC time in units of 100 ns. A frame captured during a pause
// can still be in transit when the callback observes the new state.
unsafe fn capture_timestamp() -> Option<i64> {
    use windows::Win32::System::Performance::{QueryPerformanceCounter, QueryPerformanceFrequency};
    let (mut ticks, mut hz) = (0, 0);
    QueryPerformanceFrequency(&mut hz).ok()?;
    QueryPerformanceCounter(&mut ticks).ok()?;
    (hz > 0).then(|| (ticks as i128 * 10_000_000 / hz as i128) as i64)
}

fn discard_before<T>(queue: &mut VecDeque<T>, cutoff: Option<i64>, time: impl Fn(&T) -> Option<i64>) {
    let Some(start) = cutoff else { return };
    while queue.front().and_then(&time).is_some_and(|t| t < start) {
        queue.pop_front();
    }
}

impl Drop for Frames {
    fn drop(&mut self) {
        // An event already dispatched may run after revocation. Wait for an
        // active conversion and disarm queued callbacks before closing WGC.
        let stage = self.conversion.lock().unwrap_or_else(|e| e.into_inner()).take();
        let _ = self.pool.RemoveFrameArrived(self.token);
        let _ = self.session.Close();
        let _ = self.pool.Close();
        drop(stage);
    }
}

/// WGC delivers bursts on its own thread. Release desktop-sized BGRA frames
/// promptly. A brief backlog uses only the NV12 slots we need, at output size.
fn subscribe(
    pool: Direct3D11CaptureFramePool, session: windows::Graphics::Capture::GraphicsCaptureSession, fps: u32,
    convert: impl FnMut(&Direct3D11CaptureFramePool, bool) -> Result<Option<Captured>, String> + Send + 'static,
) -> Result<Frames, String> {
    use windows::Foundation::TypedEventHandler;
    let limit = capture_backlog(fps) as usize + BURST;
    let inbox = Arc::new(Mutex::new(Inbox::<Captured> { pending: VecDeque::with_capacity(limit), error: None }));
    let queue = inbox.clone();
    let conversion = Arc::new(Mutex::new(Some(Box::new(convert) as Box<Converter>)));
    let active = conversion.clone();
    let handler = TypedEventHandler::<Direct3D11CaptureFramePool, windows_core::IInspectable>::new(move |sender, _| {
        let Some(sender) = sender.as_ref() else { return Ok(()) };
        let mut guard = active.lock().unwrap_or_else(|e| e.into_inner());
        let Some(convert) = guard.as_mut() else { return Ok(()) };
        let suspended = || PAUSED.load(Ordering::Relaxed) || STOP.load(Ordering::Relaxed);
        let skip = suspended();
        if let Some(frame) = convert(sender, skip).transpose() {
            if !skip && !suspended() {
                let mut inbox = queue.lock().unwrap_or_else(|e| e.into_inner());
                match (frame, inbox.pending.back_mut()) {
                    // Preserve the timestamp of the main repaint. When it
                    // was already sent, keep even the small update on its own.
                    (Ok(f), Some(last)) if f.revision => last.picture = f.picture,
                    (other, _) => inbox.push(other, limit),
                }
            }
        }
        Ok(())
    });
    let token = pool.FrameArrived(&handler).map_err(fail("屏幕"))?;
    Ok(Frames { pool, session, token, inbox, conversion, resume_at: None })
}

/// Preserve true stills, but don't insert duplicates before pictures WGC
/// delivered late. Source timestamps and the media clock both use 100 ns.
fn vacant_slots(start: Option<i64>, sample: Option<i64>, distance: u64, fps: u32, overdue: u64) -> u64 {
    let Some((start, sample)) = start.zip(sample) else { return 0 };
    let elapsed = sample.saturating_sub(start).max(0) as u64;
    let position = (elapsed.saturating_mul(fps as u64).saturating_add(5_000_000)) / 10_000_000;
    position.saturating_sub(distance).min(overdue)
}

/// The next slot can be partially elapsed when the user presses Stop.
/// Finish only whole overdue slots, without appending a duplicate at the end.
fn held_slots(elapsed: Duration, fps: u32, index: u64) -> u64 {
    let complete = (elapsed.as_nanos() * fps as u128 / 1_000_000_000) as u64;
    complete.saturating_sub(index).min(capture_backlog(fps))
}

// A writer can retain a buffer even after WriteSample returns. Attach an
// owner to each DXGI buffer so the GPU cannot paint over queued encoder input.
#[windows_core::implement(windows::Win32::System::Com::IAgileObject)]
struct PictureLease {
    _picture: Surface,
}

impl windows::Win32::System::Com::IAgileObject_Impl for PictureLease_Impl {}

struct Frame {
    video: Option<(u64, Picture)>,
    audio: Option<AudioPacket>,
}

/// WriteSample may wait for hardware or disk. Keep it off both the capture
/// callback and audio clock. A quarter second of pictures plus a handoff slot
/// absorbs short stalls. Longer overload applies backpressure, never disk spill.
fn frame_pipe<T: Send, R, W: Send>(
    fps: u32,
    capture: impl FnOnce(mpsc::SyncSender<T>) -> Result<R, String>,
    encode: impl FnOnce(mpsc::Receiver<T>, mpsc::Sender<()>) -> Result<W, String> + Send,
) -> Result<(R, W), String> {
    let (tx, rx) = mpsc::sync_channel(queue_capacity(fps));
    let (ready, started) = mpsc::channel();
    std::thread::scope(|scope| {
        let worker = std::thread::Builder::new().name("encode".into())
            .spawn_scoped(scope, move || encode(rx, ready)).map_err(|_| "无法启动编码线程。")?;
        // Start only after the encoder (including any fallback) is ready.
        // Drop the sender before joining, even if capture never starts.
        let recorded = started.recv().map_err(|_| "编码器未启动。".to_string())
            .and_then(move |_| capture(tx));
        let encoded = worker.join().map_err(|_| "编码线程意外退出。")??;
        Ok((recorded?, encoded))
    })
}

#[allow(clippy::too_many_arguments)]
unsafe fn encode_frames(
    device: Option<&ID3D11Device>, path: &Path, (ow, oh): (u32, u32), fps: u32, bps: u32, soft: bool,
    with_audio: bool, prefer_hevc: bool, rx: mpsc::Receiver<Frame>, ready: mpsc::Sender<()>,
) -> Result<bool, String> {
    let mut attrs = None;
    MFCreateAttributes(&mut attrs, 3).map_err(fail("编码器"))?;
    let attrs = attrs.ok_or("录屏失败：编码器")?;
    attrs.SetUINT32(&MF_READWRITE_ENABLE_HARDWARE_TRANSFORMS, (!soft) as u32).map_err(fail("编码器"))?;
    if let Some(device) = device {
        let mut token = 0u32;
        let mut manager = None;
        MFCreateDXGIDeviceManager(&mut token, &mut manager).map_err(fail("编码器"))?;
        let manager = manager.ok_or("录屏失败：编码器")?;
        manager.ResetDevice(device, token).map_err(fail("编码器"))?;
        attrs.SetUnknown(&MF_SINK_WRITER_D3D_MANAGER, &manager).map_err(fail("编码器"))?;
    }
    attrs.SetGUID(&MF_TRANSCODE_CONTAINERTYPE, &MFTranscodeContainerType_MPEG4).map_err(fail("编码器"))?;
    // Some drivers advertise HEVC but reject the requested size or frame rate.
    // Retry only before capture starts, with a fresh writer and the H.264 bitrate.
    let open = |hevc| open_writer(path, &attrs, (ow, oh), fps, bps, soft, with_audio, hevc);
    let (writer, video, audio, hevc) = match open(prefer_hevc) {
        Err(_) if prefer_hevc => open(false)?,
        result => result?,
    };

    ready.send(()).map_err(|_| "录屏已停止。")?;
    // Besides queued pictures, keep the encoder's recent surfaces alive.
    let mut submitted = VecDeque::with_capacity(RING);
    let mut wrote_video = false;
    let encoded = rx.into_iter().try_for_each(|frame| -> Result<(), String> {
        if let Some((index, picture)) = frame.video {
            write_video(&writer, video, fps, index, &picture).map_err(fail("视频编码"))?;
            wrote_video = true;
            if let Picture::Gpu(surface) = picture {
                submitted.push_back(surface);
                if submitted.len() == RING { submitted.pop_front(); }
            }
        }
        if let (Some(stream), Some(packet)) = (audio, frame.audio) {
            write_sound(&writer, stream, packet).map_err(fail("声音编码"))?;
        }
        Ok(())
    });
    let saved = writer.Finalize();
    encoded?;
    if wrote_video { saved.map_err(fail("保存文件"))?; }
    Ok(hevc)
}

fn frame_ticks(index: u64, fps: u32) -> i64 {
    (index * 10_000_000 / fps as u64) as i64
}

fn frame_due(index: u64, fps: u32) -> Duration {
    Duration::from_nanos(frame_ticks(index, fps) as u64 * 100)
}

/// Bound the first retry to the first half of this slot.
fn frame_grace(fps: u32, late: Duration) -> Duration {
    Duration::from_nanos(500_000_000 / fps as u64).saturating_sub(late)
}

unsafe fn write_video(writer: &IMFSinkWriter, video: u32, fps: u32, index: u64, picture: &Picture) -> windows::core::Result<()> {
    let buffer = match picture {
        Picture::Gpu(picture) => {
            const LEASE: windows_core::GUID = windows_core::GUID::from_u128(0x68ea0ec0_2320_48c1_8831_a76f73cb54bf);
            let buffer = MFCreateDXGISurfaceBuffer(&ID3D11Texture2D::IID, picture.as_ref(), 0, false)?;
            let lease: windows::Win32::System::Com::IAgileObject = PictureLease { _picture: picture.clone() }.into();
            buffer.cast::<IMFDXGIBuffer>()?.SetUnknown(&LEASE, &lease)?;
            let len = buffer.cast::<IMF2DBuffer>()?.GetContiguousLength()?;
            buffer.SetCurrentLength(len)?;
            buffer
        }
        Picture::Cpu(pixels) => compat::memory_buffer(pixels)?,
    };
    let s = MFCreateSample()?;
    s.AddBuffer(&buffer)?;
    let pts = frame_ticks(index, fps);
    s.SetSampleTime(pts)?;
    s.SetSampleDuration(frame_ticks(index + 1, fps) - pts)?;
    writer.WriteSample(video, &s)
}

unsafe fn capture_clock(
    fps: u32, window: Option<HWND>, first: Captured,
    frames: &mut Frames, sound: &mut [AudioIn], tx: &mpsc::SyncSender<Frame>,
) -> Result<(u64, u64), String> {
    use windows::Win32::System::Threading::{AvRevertMmThreadCharacteristics, AvSetMmThreadCharacteristicsW};
    // Prioritise time-sensitive work only while capturing. Keep the ordinary
    // thread priority fallback if the multimedia scheduler is unavailable.
    let task = AvSetMmThreadCharacteristicsW(w!("Capture"), &mut 0).ok();
    let mut written = 0;
    let timer = CreateWaitableTimerExW(None, PCWSTR::null(), CREATE_WAITABLE_TIMER_HIGH_RESOLUTION, TIMER_ALL_ACCESS.0).ok();
    let start = Instant::now();
    let mut paused_total = Duration::ZERO;
    let mut paused = false;
    let mut index = 0u64;
    let mut dropped = 0u64;
    let mut last_time = first.time;
    let mut last_index = 0;
    let mut current = first.picture;
    let mut idle = first.idle;
    let limit = capture_backlog(fps);
    let mut moving = false;
    let fill = |index: &mut u64, picture: &Picture, count: u64| -> Result<(), String> {
        for _ in 0..count {
            tx.send(Frame { video: Some((*index, picture.clone())), audio: None })
                .map_err(|_| "视频编码已停止。")?;
            *index += 1;
        }
        Ok(())
    };
    let mut run = || loop {
        // The recorded window was closed: the recording ends with it.
        if window.is_some_and(|h| !IsWindow(Some(h)).as_bool()) {
            STOP.store(true, Ordering::Relaxed);
        }
        let stopping = STOP.load(Ordering::Relaxed);
        let pausing = PAUSED.load(Ordering::Relaxed);
        let now = Instant::now();
        if (stopping || pausing) && !paused && index != 0 {
            // A stop can arrive during a stall. Use pictures already captured
            // before the boundary, then hold only a genuinely static tail.
            let end = index + held_slots(now - start - paused_total, fps, index);
            while index < end {
                let left = end - index;
                let Some((sample, vacant)) = frames.pending().take_due(left - 1)? else {
                    fill(&mut index, &current, left)?;
                    break;
                };
                let gap = vacant_slots(last_time, sample.time, index - last_index, fps, vacant);
                fill(&mut index, &current, gap)?;
                last_time = sample.time;
                last_index = index;
                current = sample.picture;
                fill(&mut index, &current, 1)?;
            }
            // Close each active span at the same media position for both tracks.
            // Never carry leftover samples from before the break into the next span.
            let target = index * RATE as u64 / fps as u64;
            if let Some(audio) = mix_sound(sound, &mut written, target, true) {
                tx.send(Frame { video: None, audio: Some(audio) }).map_err(|_| "视频编码已停止。")?;
            }
            for s in &mut *sound { s.fifo.clear(); }
        }
        if stopping { return Ok((index, dropped)); }
        if pausing {
            paused = true;
            idle = None;
            // Discard paused frames. Never use a private, paused picture on resume.
            frames.take(0)?;
            for s in &mut *sound { s.pump(false); }
            // Detect a failed encoder even if the user stays paused.
            if let Err(mpsc::TrySendError::Disconnected(_)) = tx.try_send(Frame { video: None, audio: None }) {
                return Err("视频编码已停止。".into());
            }
            ELAPSED_MS.store(frame_due(index, fps).as_millis() as u64, Ordering::Relaxed);
            std::thread::sleep(Duration::from_millis(30));
            continue;
        }
        if paused {
            frames.resume(timer, fps)?;
            for s in &mut *sound { s.pump(false); }
            if PAUSED.load(Ordering::Relaxed) || STOP.load(Ordering::Relaxed) { continue; }
            // Resume at the next output slot. The button may have been pressed
            // between ticks and a partly elapsed slot was never written.
            paused_total = start.elapsed().saturating_sub(frame_due(index, fps));
            paused = false;
            last_time = None;
            // Give the first post-pause picture the same delivery grace as
            // motion. Never immediately repeat the pre-pause picture here.
            moving = true;
        }
        let now = start.elapsed() - paused_total;
        ELAPSED_MS.store(now.as_millis() as u64, Ordering::Relaxed);
        let due = frame_due(index, fps);
        if now < due {
            wait(timer, due - now);
            continue;
        }
        // If the machine stalled longer than the inbox can cover, keep
        // every recoverable picture. Account only for the excess as lost.
        let late = ((now - due).as_secs_f64() * fps as f64) as u64;
        let behind = late.min(limit);
        if late > behind {
            last_time = None;
            moving = false;
            index += late - behind;
            dropped += late - behind;
        }
        // One bounded retry during motion. A static desktop does not need extra wakeups.
        let mut fresh = if index == 0 { None } else { frames.pending().take_due(behind)? };
        if fresh.is_none() && moving && behind == 0 {
            let retry = frame_grace(fps, start.elapsed() - paused_total - due);
            if !retry.is_zero() {
                wait(timer, retry);
                fresh = frames.pending().take_due(behind)?;
            }
        }
        if PAUSED.load(Ordering::Relaxed) { continue; }
        if moving && fresh.is_none() && behind < limit {
            // Hold the empty slot for a bounded time. Keep servicing audio
            // and controls while the compositor catches up.
            for s in &mut *sound { s.pump(true); }
            wait(timer, Duration::from_nanos(500_000_000 / fps as u64));
            continue;
        }
        moving = index == 0 || fresh.is_some();
        if let Some((sample, vacant)) = fresh {
            if vacant > 0 {
                let gap = vacant_slots(last_time, sample.time, index - last_index, fps, vacant);
                fill(&mut index, &current, gap)?;
            }
            last_time = sample.time;
            last_index = index;
            current = sample.picture;
            idle = sample.idle;
        } else if !moving {
            // No redraw arrived during the bounded wait. A still window
            // must not stay cropped until the next mouse movement.
            if let Some(full) = idle.take() { current = Picture::Gpu(full); }
        }
        let target = ((now.as_secs_f64() - LAG).max(0.0) * RATE as f64) as u64;
        let audio = mix_sound(sound, &mut written, target, false);
        tx.send(Frame { video: Some((index, current.clone())), audio })
            .map_err(|_| "视频编码已停止。")?;
        index += 1;
    };
    let result = run();
    if let Some(t) = timer { let _ = CloseHandle(t); }
    if let Some(task) = task { let _ = AvRevertMmThreadCharacteristics(task); }
    result
}

#[allow(clippy::too_many_arguments)]
unsafe fn open_writer(
    path: &Path, attrs: &IMFAttributes, (ow, oh): (u32, u32), fps: u32, bps: u32, soft: bool, with_audio: bool, hevc: bool,
) -> Result<(IMFSinkWriter, u32, Option<u32>, bool), String> {
    let writer = MFCreateSinkWriterFromURL(&HSTRING::from(path.as_os_str()), None::<&IMFByteStream>, attrs).map_err(fail("创建文件"))?;

    let (format, profile) = if hevc {
        (MFVideoFormat_HEVC, eAVEncH265VProfile_Main_420_8.0)
    } else {
        (MFVideoFormat_H264, eAVEncH264VProfile_High.0)
    };
    let bps = codec_bitrate(bps, hevc);
    let out = media_type(&MFMediaType_Video, &format)?;
    let input_type = media_type(&MFMediaType_Video, &MFVideoFormat_NV12)?;
    for t in [&out, &input_type] {
        let _ = t.SetUINT32(&MF_MT_INTERLACE_MODE, MFVideoInterlace_Progressive.0 as u32);
        let _ = t.SetUINT64(&MF_MT_FRAME_SIZE, pack(ow, oh));
        let _ = t.SetUINT64(&MF_MT_FRAME_RATE, pack(fps, 1));
        let _ = t.SetUINT64(&MF_MT_PIXEL_ASPECT_RATIO, pack(1, 1));
        let _ = t.SetUINT32(&MF_MT_VIDEO_PRIMARIES, MFVideoPrimaries_BT709.0 as u32);
        let _ = t.SetUINT32(&MF_MT_TRANSFER_FUNCTION, MFVideoTransFunc_709.0 as u32);
        let _ = t.SetUINT32(&MF_MT_YUV_MATRIX, MFVideoTransferMatrix_BT709.0 as u32);
        let _ = t.SetUINT32(&MF_MT_VIDEO_NOMINAL_RANGE, MFNominalRange_16_235.0 as u32);
    }
    let _ = out.SetUINT32(&MF_MT_AVG_BITRATE, bps);
    let _ = out.SetUINT32(&MF_MT_VIDEO_PROFILE, profile as u32);
    let video = writer.AddStream(&out).map_err(fail("视频编码器"))?;
    // Variable bitrate around the target (a still screen takes far less), a key frame every 2 s.
    let mut params = None;
    MFCreateAttributes(&mut params, 3).map_err(fail("编码器"))?;
    let params = params.ok_or("录屏失败：编码器")?;
    let _ = params.SetUINT32(&CODECAPI_AVEncCommonRateControlMode, eAVEncCommonRateControlMode_UnconstrainedVBR.0 as u32);
    let _ = params.SetUINT32(&CODECAPI_AVEncCommonMeanBitRate, bps);
    let _ = params.SetUINT32(&CODECAPI_AVEncMPVGOPSize, fps * 2);
    if soft {
        // Faster over smaller for the processor's encoder (0 fastest … 100 best).
        let _ = params.SetUINT32(&CODECAPI_AVEncCommonQualityVsSpeed, 33);
    }
    if writer.SetInputMediaType(video, &input_type, &params).is_err() {
        writer.SetInputMediaType(video, &input_type, None::<&IMFAttributes>).map_err(fail("视频编码器"))?;
    }
    let audio = if !with_audio {
        None
    } else {
        let aac = media_type(&MFMediaType_Audio, &MFAudioFormat_AAC)?;
        let pcm = media_type(&MFMediaType_Audio, &MFAudioFormat_PCM)?;
        for t in [&aac, &pcm] {
            let _ = t.SetUINT32(&MF_MT_AUDIO_BITS_PER_SAMPLE, 16);
            let _ = t.SetUINT32(&MF_MT_AUDIO_SAMPLES_PER_SECOND, RATE);
            let _ = t.SetUINT32(&MF_MT_AUDIO_NUM_CHANNELS, 2);
        }
        let _ = aac.SetUINT32(&MF_MT_AUDIO_AVG_BYTES_PER_SECOND, AAC_BYTES_PER_SEC);
        let _ = pcm.SetUINT32(&MF_MT_AUDIO_BLOCK_ALIGNMENT, 4);
        let _ = pcm.SetUINT32(&MF_MT_AUDIO_AVG_BYTES_PER_SECOND, RATE * 4);
        let stream = writer.AddStream(&aac).map_err(fail("声音编码器"))?;
        writer.SetInputMediaType(stream, &pcm, None::<&IMFAttributes>).map_err(fail("声音编码器"))?;
        Some(stream)
    };
    writer.BeginWriting().map_err(fail("编码器"))?;
    Ok((writer, video, audio, hevc))
}

unsafe fn hardware_encoder(format: windows::core::GUID) -> bool {
    let input = MFT_REGISTER_TYPE_INFO { guidMajorType: MFMediaType_Video, guidSubtype: MFVideoFormat_NV12 };
    let output = MFT_REGISTER_TYPE_INFO { guidMajorType: MFMediaType_Video, guidSubtype: format };
    let mut list: *mut Option<IMFActivate> = std::ptr::null_mut();
    let mut count = 0u32;
    if MFTEnumEx(MFT_CATEGORY_VIDEO_ENCODER, MFT_ENUM_FLAG_HARDWARE | MFT_ENUM_FLAG_SORTANDFILTER, Some(&input), Some(&output), &mut list, &mut count).is_err() {
        return false;
    }
    if !list.is_null() {
        for i in 0..count as usize {
            drop(std::ptr::read(list.add(i)));
        }
        CoTaskMemFree(Some(list as *const _));
    }
    count > 0
}

/// The GPU steps for one input size: the area copied out of the captured texture, then scaled
/// (fitted, with black bars when the shape differs) and turned into NV12 by the video processor.
struct Stage {
    capacity: RECT,
    crop: RECT,
    clear: ID3D11RenderTargetView,
    tex: ID3D11Texture2D,
    input: ID3D11VideoProcessorInputView,
    vp: ID3D11VideoProcessor,
    venum: ID3D11VideoProcessorEnumerator,
    output: SurfacePool<ID3D11VideoProcessorOutputView>,
}

// Both hardware paths obey the same encoder leases and memory bounds.
struct SurfacePool<V> {
    outs: Vec<(Surface, V)>,
    trim_wait: u32,
}

/// Only the pool owns an idle surface. Trim at most one per turn so a
/// burst of deferred 2K releases never blocks a single capture tick.
fn reusable_slot<T, V>(slots: &mut Vec<(Arc<T>, V)>, trim: bool) -> Option<usize> {
    let slot = slots.iter().position(|(t, _)| Arc::strong_count(t) == 1)?;
    if trim && slot < RING && slots.len() > RING && slots.last().is_some_and(|(t, _)| Arc::strong_count(t) == 1) {
        slots.pop();
    }
    Some(slot)
}

impl Stage {
    unsafe fn new(device: &ID3D11Device, vdev: &ID3D11VideoDevice, vctx: &ID3D11VideoContext, crop: RECT, (ow, oh): (u32, u32), fps: u32) -> Result<Stage, String> {
        let (cw, ch) = ((crop.right - crop.left) as u32, (crop.bottom - crop.top) as u32);
        let tex = texture(device, cw, ch, DXGI_FORMAT_B8G8R8A8_UNORM, (D3D11_BIND_RENDER_TARGET.0 | D3D11_BIND_SHADER_RESOURCE.0) as u32)?;
        let rate = DXGI_RATIONAL { Numerator: fps, Denominator: 1 };
        let content = D3D11_VIDEO_PROCESSOR_CONTENT_DESC {
            InputFrameFormat: D3D11_VIDEO_FRAME_FORMAT_PROGRESSIVE,
            InputFrameRate: rate,
            InputWidth: cw,
            InputHeight: ch,
            OutputFrameRate: rate,
            OutputWidth: ow,
            OutputHeight: oh,
            Usage: D3D11_VIDEO_USAGE_OPTIMAL_QUALITY,
        };
        let venum = vdev.CreateVideoProcessorEnumerator(&content).map_err(fail("显卡视频处理"))?;
        let vp = vdev.CreateVideoProcessor(&venum, 0).map_err(fail("显卡视频处理"))?;
        let in_desc = D3D11_VIDEO_PROCESSOR_INPUT_VIEW_DESC {
            FourCC: 0,
            ViewDimension: D3D11_VPIV_DIMENSION_TEXTURE2D,
            Anonymous: D3D11_VIDEO_PROCESSOR_INPUT_VIEW_DESC_0 { Texture2D: D3D11_TEX2D_VPIV { MipSlice: 0, ArraySlice: 0 } },
        };
        let mut input = None;
        vdev.CreateVideoProcessorInputView(&tex, &venum, &in_desc, Some(&mut input)).map_err(fail("显卡视频处理"))?;
        let input = input.ok_or("录屏失败：显卡视频处理")?;
        // Full-range RGB in, BT.709 limited range out (what players assume for HD video).
        vctx.VideoProcessorSetStreamColorSpace(&vp, 0, &D3D11_VIDEO_PROCESSOR_COLOR_SPACE { _bitfield: 0 });
        vctx.VideoProcessorSetOutputColorSpace(&vp, &D3D11_VIDEO_PROCESSOR_COLOR_SPACE { _bitfield: (1 << 2) | (1 << 4) });
        vctx.VideoProcessorSetStreamFrameFormat(&vp, 0, D3D11_VIDEO_FRAME_FORMAT_PROGRESSIVE);
        vctx.VideoProcessorSetStreamAutoProcessingMode(&vp, 0, false);
        let black = D3D11_VIDEO_COLOR { Anonymous: D3D11_VIDEO_COLOR_0 { YCbCr: D3D11_VIDEO_COLOR_YCbCrA { Y: 16.0 / 255.0, Cb: 0.5, Cr: 0.5, A: 1.0 } } };
        vctx.VideoProcessorSetOutputBackgroundColor(&vp, true, &black);
        let mut clear = None;
        device.CreateRenderTargetView(&tex, None, Some(&mut clear)).map_err(fail("显卡视频处理"))?;
        let clear = clear.ok_or("录屏失败：显卡视频处理")?;
        let target = RECT { left: 0, top: 0, right: ow as i32, bottom: oh as i32 };
        vctx.VideoProcessorSetOutputTargetRect(&vp, true, Some(&target));
        let stage = Stage { crop, capacity: crop, clear, tex, input, vp, venum, output: SurfacePool::new() };
        stage.viewport(vctx, ow, oh);
        Ok(stage)
    }

    // Changing geometry must not tear down resources still feeding an
    // asynchronous encoder. Clear the old margins only when they shrink.
    unsafe fn resize(&mut self, ctx: &ID3D11DeviceContext, vctx: &ID3D11VideoContext, crop: RECT, ow: u32, oh: u32) {
        debug_assert!(crop.right <= self.capacity.right && crop.bottom <= self.capacity.bottom);
        if crop.right < self.crop.right || crop.bottom < self.crop.bottom {
            ctx.ClearRenderTargetView(&self.clear, &[0.0, 0.0, 0.0, 1.0]);
        }
        self.crop = crop;
        self.viewport(vctx, ow, oh);
    }

    unsafe fn viewport(&self, vctx: &ID3D11VideoContext, ow: u32, oh: u32) {
        let (w, h) = (self.crop.right - self.crop.left, self.crop.bottom - self.crop.top);
        let src = RECT { left: 0, top: 0, right: w, bottom: h };
        let dst = letterbox(w as u32, h as u32, ow, oh);
        vctx.VideoProcessorSetStreamSourceRect(&self.vp, 0, true, Some(&src));
        vctx.VideoProcessorSetStreamDestRect(&self.vp, 0, true, Some(&dst));
    }

    unsafe fn output(&mut self, device: &ID3D11Device, vdev: &ID3D11VideoDevice, ow: u32, oh: u32, fps: u32)
        -> Result<Option<(Surface, ID3D11VideoProcessorOutputView)>, String>
    {
        self.output.acquire(device, (ow, oh), fps, |picture| {
            let out_desc = D3D11_VIDEO_PROCESSOR_OUTPUT_VIEW_DESC {
                ViewDimension: D3D11_VPOV_DIMENSION_TEXTURE2D,
                Anonymous: D3D11_VIDEO_PROCESSOR_OUTPUT_VIEW_DESC_0 { Texture2D: D3D11_TEX2D_VPOV { MipSlice: 0 } },
            };
            let mut view = None;
            vdev.CreateVideoProcessorOutputView(picture, &self.venum, &out_desc, Some(&mut view)).map_err(fail("显卡视频处理"))?;
            view.ok_or_else(|| "录屏失败：显卡视频处理".to_string())
        })
    }
}

impl<V: Clone> SurfacePool<V> {
    fn new() -> Self {
        Self { outs: Vec::with_capacity(RING), trim_wait: 0 }
    }

    unsafe fn acquire(&mut self, device: &ID3D11Device, (ow, oh): (u32, u32), fps: u32,
        views: impl FnOnce(&ID3D11Texture2D) -> Result<V, String>) -> Result<Option<(Surface, V)>, String>
    {
        if let Some(slot) = reusable_slot(&mut self.outs, self.trim_wait == 0) {
            self.trim_wait = self.trim_wait.saturating_sub(1);
            return Ok(Some(self.outs[slot].clone()));
        }
        // Keep spare surfaces across adjacent bursts instead of repeatedly
        // allocating and freeing them while the encoder catches up.
        self.trim_wait = fps.div_ceil(4);
        // A driver may retain more samples than the writer queue holds.
        // Bound that case too. On VRAM pressure keep the last complete frame.
        if self.outs.len() >= queue_capacity(fps) + 2 * RING { return Ok(None); }
        let picture = match texture(device, ow, oh, DXGI_FORMAT_NV12, D3D11_BIND_RENDER_TARGET.0 as u32) {
            Ok(t) => Arc::new(t),
            Err(_) if self.outs.len() >= RING => return Ok(None),
            Err(e) => return Err(e),
        };
        let view = views(&picture)?;
        let pair = (picture, view);
        self.outs.push(pair.clone());
        Ok(Some(pair))
    }
}

/// Where a `w`×`h` picture goes in an `ow`×`oh` video: as large as fits, centred; the whole
/// video when the shapes (nearly) match.
fn letterbox(w: u32, h: u32, ow: u32, oh: u32) -> RECT {
    let k = (ow as f64 / w as f64).min(oh as f64 / h as f64);
    let (dw, dh) = (((w as f64 * k).round() as u32).min(ow), ((h as f64 * k).round() as u32).min(oh));
    if ow - dw <= 2 && oh - dh <= 2 {
        return RECT { left: 0, top: 0, right: ow as i32, bottom: oh as i32 };
    }
    // Align all four edges to the NV12 chroma grid, even for odd window sizes.
    let (dw, dh) = ((dw & !1).max(2), (dh & !1).max(2));
    let (x, y) = (((ow - dw) / 2) & !1, ((oh - dh) / 2) & !1);
    RECT { left: x as i32, top: y as i32, right: (x + dw) as i32, bottom: (y + dh) as i32 }
}

unsafe fn wait(timer: Option<HANDLE>, d: Duration) {
    match timer {
        Some(t) => {
            let due = -((d.as_nanos() / 100).max(1) as i64);
            if SetWaitableTimer(t, &due, 0, None, None, false).is_ok() {
                WaitForSingleObject(t, INFINITE);
                return;
            }
            std::thread::sleep(d);
        }
        None => std::thread::sleep(d),
    }
}

struct AudioPacket {
    start: u64,
    samples: Vec<f32>,
}

/// Pump on the capture clock, including while the encoder is blocked. Silence
/// fills missing input. Discard only surplus samples from device clock drift.
unsafe fn mix_sound(sound: &mut [AudioIn], written: &mut u64, target: u64, last: bool) -> Option<AudioPacket> {
    for s in &mut *sound { s.pump(true); }
    if sound.is_empty() || target <= *written { return None; }
    let n = (target - *written) as usize;
    let mut mix = vec![0f32; n * 2];
    for s in sound.iter_mut() {
        let take = (n * 2).min(s.fifo.len());
        for (m, v) in mix.iter_mut().zip(s.fifo.drain(..take)) {
            *m += v;
        }
        let keep = (RATE as usize * 3 / 10) * 2; // 0.3 s
        if !last && s.fifo.len() > keep {
            let extra = s.fifo.len() - keep;
            s.fifo.drain(..extra & !1);
        }
    }
    let start = *written;
    *written = target;
    Some(AudioPacket { start, samples: mix })
}

unsafe fn write_sound(writer: &IMFSinkWriter, stream: u32, packet: AudioPacket) -> windows::core::Result<()> {
    let n = packet.samples.len() / 2;
    let bytes = (n * 4) as u32;
    let buffer = MFCreateMemoryBuffer(bytes)?;
    let mut p = std::ptr::null_mut();
    buffer.Lock(&mut p, None, None)?;
    let out = std::slice::from_raw_parts_mut(p as *mut i16, n * 2);
    for (o, v) in out.iter_mut().zip(&packet.samples) {
        *o = (v.clamp(-1.0, 1.0) * 32767.0) as i16;
    }
    buffer.Unlock()?;
    buffer.SetCurrentLength(bytes)?;
    let s = MFCreateSample()?;
    s.AddBuffer(&buffer)?;
    s.SetSampleTime((packet.start as i128 * 10_000_000 / RATE as i128) as i64)?;
    s.SetSampleDuration((n as i128 * 10_000_000 / RATE as i128) as i64)?;
    writer.WriteSample(stream, &s)
}

#[derive(Clone, Copy)]
enum SampleKind {
    F32,
    I16,
    I24,
    I32,
}

/// One sound source (the speakers' loopback or the microphone), its sound turned into 48 kHz
/// stereo floats waiting in `fifo`.
struct AudioIn {
    client: IAudioClient,
    capture: IAudioCaptureClient,
    channels: usize,
    block: usize,
    kind: SampleKind,
    resample: Resampler,
    fifo: VecDeque<f32>,
    dead: bool,
}

impl AudioIn {
    unsafe fn open(flow: EDataFlow) -> Option<AudioIn> {
        let devices: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL).ok()?;
        let device = devices.GetDefaultAudioEndpoint(flow, eConsole).ok()?;
        let client: IAudioClient = device.Activate(CLSCTX_ALL, None).ok()?;
        let format = client.GetMixFormat().ok()?;
        let f = std::ptr::read_unaligned(format);
        let float = f.wFormatTag == 3 || (f.wFormatTag == 0xFFFE && std::ptr::read_unaligned(std::ptr::addr_of!((*(format as *const WAVEFORMATEXTENSIBLE)).SubFormat)).data1 == 3);
        let kind = match (float, f.wBitsPerSample) {
            (true, 32) => Some(SampleKind::F32),
            (false, 16) => Some(SampleKind::I16),
            (false, 24) => Some(SampleKind::I24),
            (false, 32) => Some(SampleKind::I32),
            _ => None,
        };
        let flags = if flow == eRender { AUDCLNT_STREAMFLAGS_LOOPBACK } else { 0 };
        let ok = kind.is_some() && client.Initialize(AUDCLNT_SHAREMODE_SHARED, flags, 2_000_000, 0, format, None).is_ok();
        CoTaskMemFree(Some(format as *const _));
        if !ok {
            return None;
        }
        let capture: IAudioCaptureClient = client.GetService().ok()?;
        Some(AudioIn {
            client,
            capture,
            channels: f.nChannels.max(1) as usize,
            block: f.nBlockAlign as usize,
            kind: kind?,
            resample: Resampler::new(f.nSamplesPerSec),
            fifo: VecDeque::new(),
            dead: false,
        })
    }

    unsafe fn value(&self, p: *const u8, channel: usize) -> f32 {
        match self.kind {
            SampleKind::F32 => std::ptr::read_unaligned(p.add(channel * 4) as *const f32),
            SampleKind::I16 => std::ptr::read_unaligned(p.add(channel * 2) as *const i16) as f32 / 32768.0,
            SampleKind::I24 => {
                let b = std::slice::from_raw_parts(p.add(channel * 3), 3);
                (i32::from_le_bytes([0, b[0], b[1], b[2]]) >> 8) as f32 / 8_388_608.0
            }
            SampleKind::I32 => std::ptr::read_unaligned(p.add(channel * 4) as *const i32) as f32 / 2_147_483_648.0,
        }
    }

    /// Reads what has arrived; `keep` false drops it (paused).
    unsafe fn pump(&mut self, keep: bool) {
        while !self.dead {
            let Ok(size) = self.capture.GetNextPacketSize() else {
                self.dead = true; // the device went away: silence from now on
                return;
            };
            if size == 0 {
                return;
            }
            let (mut data, mut frames, mut flags) = (std::ptr::null_mut(), 0u32, 0u32);
            if self.capture.GetBuffer(&mut data, &mut frames, &mut flags, None, None).is_err() {
                self.dead = true;
                return;
            }
            if keep {
                let silent = data.is_null() || flags & AUDCLNT_BUFFERFLAGS_SILENT.0 as u32 != 0;
                let mut stereo = Vec::with_capacity(frames as usize);
                for i in 0..frames as usize {
                    if silent {
                        stereo.push([0.0, 0.0]);
                        continue;
                    }
                    let p = data.add(i * self.block) as *const u8;
                    let left = self.value(p, 0);
                    let right = if self.channels > 1 { self.value(p, 1) } else { left };
                    // Surround: the centre channel (speech) into both sides.
                    let centre = if self.channels > 2 { self.value(p, 2) * 0.7 } else { 0.0 };
                    stereo.push([left + centre, right + centre]);
                }
                self.resample.push(&stereo, &mut self.fifo);
            }
            let _ = self.capture.ReleaseBuffer(frames);
        }
    }
}

/// Linear resampling to 48 kHz (sound cards may run at 44.1, 96 or 192 kHz).
struct Resampler {
    step: f64,
    pos: f64,
    prev: [f32; 2],
}

impl Resampler {
    fn new(rate: u32) -> Self {
        Resampler { step: rate.max(1) as f64 / RATE as f64, pos: 0.0, prev: [0.0; 2] }
    }

    fn push(&mut self, input: &[[f32; 2]], out: &mut VecDeque<f32>) {
        if input.is_empty() {
            return;
        }
        if self.step == 1.0 {
            out.extend(input.iter().flatten());
            return;
        }
        let n = input.len();
        let at = |i: isize| if i < 0 { self.prev } else { input[i as usize] };
        while self.pos <= (n - 1) as f64 {
            let i = self.pos.floor();
            let f = (self.pos - i) as f32;
            let a = at(i as isize);
            let b = if f == 0.0 { a } else { at(i as isize + 1) };
            out.push_back(a[0] + (b[0] - a[0]) * f);
            out.push_back(a[1] + (b[1] - a[1]) * f);
            self.pos += self.step;
        }
        self.pos -= n as f64;
        self.prev = input[n - 1];
    }
}

// ---------------------------------------------------------------------------------------------
// The bar under the area (time, 暂停, 完成) and a thin red frame around it, both left out of the
// recording. Glass like the 长截图 bar.

static BAR: AtomicIsize = AtomicIsize::new(0);
/// What the bar showed last (seconds, paused, countdown), so the timer redraws only on a change.
static BAR_SHOWN: AtomicU64 = AtomicU64::new(u64::MAX);
const WM_APP_DONE: u32 = WM_APP + 1;
const WM_APP_CLICK: u32 = WM_APP + 2;

/// How the bar goes with the recording.
#[derive(Clone, Copy, Default)]
pub struct BarOptions {
    /// The recorded window (its handle): the frame follows it, and hides while it is minimized.
    pub follow: Option<isize>,
    /// 点击效果: a ring wherever the mouse is pressed, recorded with the screen.
    pub clicks: bool,
}
/// What the bar says when the recording is over, and the file (a click shows it in Explorer).
static OUTCOME: std::sync::Mutex<Option<(String, Option<PathBuf>)>> = std::sync::Mutex::new(None);

struct BarState {
    w: i32,
    h: i32,
    pad: i32,
    scale: f32,
    frame: Vec<HWND>,
    backdrop: Option<crate::bar::Backdrop>,
    /// The frame's width, and the area it is around now.
    t: i32,
    area: RECT,
    follow: Option<HWND>,
    /// The frame is hidden (the window is minimized).
    hidden: bool,
    done: Option<(String, Option<PathBuf>)>,
}

thread_local! {
    static STATE: std::cell::RefCell<Option<BarState>> = const { std::cell::RefCell::new(None) };
}

/// Where 暂停 and 完成 are on the panel (panel coordinates).
fn buttons(w: i32, h: i32, s: f32) -> (RECT, RECT) {
    let (bw, bh, gap, edge) = ((60.0 * s) as i32, (26.0 * s) as i32, (6.0 * s) as i32, (7.0 * s) as i32);
    let top = (h - bh) / 2;
    let stop = RECT { left: w - edge - bw, top, right: w - edge, bottom: top + bh };
    let pause = RECT { left: stop.left - gap - bw, top, right: stop.left - gap, bottom: top + bh };
    (pause, stop)
}

/// Shows the bar and frame for `area` (virtual-screen pixels) on a thread of their own.
pub fn show_bar(area: RECT, opts: BarOptions) {
    *OUTCOME.lock().unwrap() = None;
    let (tx, rx) = std::sync::mpsc::channel::<()>();
    std::thread::spawn(move || unsafe { run_bar(area, opts, tx) });
    let _ = rx.recv_timeout(Duration::from_secs(2));
}

/// The four thin strips just outside `a`, `t` wide.
fn strips(a: RECT, t: i32) -> [(i32, i32, i32, i32); 4] {
    let (l, tp, r, b) = (a.left, a.top, a.right, a.bottom);
    [(l - t, tp - t, r - l + 2 * t, t), (l - t, b, r - l + 2 * t, t), (l - t, tp, t, b - tp), (r, tp, t, b - tp)]
}

/// Where the bar (`bw`×`bh`) goes for `a`: under it if there is room, else above it, else
/// inside at the bottom.
unsafe fn bar_spot(a: RECT, bw: i32, bh: i32, t: i32, s: f32) -> (i32, i32) {
    let monitor = MonitorFromPoint(POINT { x: (a.left + a.right) / 2, y: (a.top + a.bottom) / 2 }, MONITOR_DEFAULTTONEAREST);
    let mut info = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
    let _ = GetMonitorInfoW(monitor, &mut info);
    let work = info.rcWork;
    let gap = (10.0 * s) as i32;
    let x = ((a.left + a.right) / 2 - bw / 2).clamp(work.left, (work.right - bw).max(work.left));
    let y = if a.bottom + t + gap + bh <= work.bottom {
        a.bottom + t + gap
    } else if a.top - t - gap - bh >= work.top {
        a.top - t - gap - bh
    } else {
        (a.bottom - gap - bh).clamp(work.top, (work.bottom - bh).max(work.top))
    };
    (x, y)
}

/// A window's place on the screen, without the invisible resize borders.
unsafe fn window_rect(h: HWND) -> Option<RECT> {
    let mut r = RECT::default();
    DwmGetWindowAttribute(h, DWMWA_EXTENDED_FRAME_BOUNDS, &mut r as *mut RECT as *mut _, std::mem::size_of::<RECT>() as u32).ok()?;
    (r.right > r.left && r.bottom > r.top).then_some(r)
}

/// Recording a window: the frame and bar go where it went, and the frame hides while the window
/// is minimized (the video keeps its last picture then).
unsafe fn follow_window(bar: HWND) {
    STATE.with(|st| {
        let mut st = st.borrow_mut();
        let Some(b) = st.as_mut() else { return };
        let Some(win) = b.follow else { return };
        if b.done.is_some() {
            return;
        }
        if IsIconic(win).as_bool() || !IsWindowVisible(win).as_bool() {
            if !b.hidden {
                for e in &b.frame {
                    let _ = ShowWindow(*e, SW_HIDE);
                }
                b.hidden = true;
            }
            return;
        }
        let Some(r) = window_rect(win) else { return };
        if r == b.area && !b.hidden {
            return;
        }
        b.area = r;
        b.hidden = false;
        for (e, (x, y, w, h)) in b.frame.iter().zip(strips(r, b.t)) {
            let _ = SetWindowPos(*e, Some(HWND_TOPMOST), x, y, w, h, SWP_NOACTIVATE | SWP_SHOWWINDOW);
        }
        let (x, y) = bar_spot(r, b.w, b.h, b.t, b.scale);
        let _ = SetWindowPos(bar, Some(HWND_TOPMOST), x - b.pad, y - b.pad, 0, 0, SWP_NOSIZE | SWP_NOACTIVATE);
    });
}

/// The recording is over: the bar says `text` for a few seconds (a click opens `file` in
/// Explorer), then goes.
pub fn bar_done(text: String, file: Option<PathBuf>) {
    *OUTCOME.lock().unwrap() = Some((text, file));
    let bar = BAR.load(Ordering::Relaxed);
    if bar != 0 {
        unsafe {
            let _ = PostMessageW(Some(HWND(bar as *mut _)), WM_APP_DONE, WPARAM(0), LPARAM(0));
        }
    }
}

unsafe fn run_bar(area: RECT, opts: BarOptions, tx: std::sync::mpsc::Sender<()>) {
    SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    let instance = GetModuleHandleW(None).unwrap_or_default();
    let edge_class = WNDCLASSEXW {
        cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
        lpfnWndProc: Some(crate::elevate::plain_proc),
        hInstance: instance.into(),
        hbrBackground: CreateSolidBrush(COLORREF(0x00303BFF)), // #FF3B30 (BGR)
        lpszClassName: w!("CatHideRecordFrame"),
        ..Default::default()
    };
    if RegisterClassExW(&edge_class) == 0 {
        // On later recordings this class already owns its first brush.
        let _ = windows::Win32::Graphics::Gdi::DeleteObject(edge_class.hbrBackground.into());
    }
    let follow = opts.follow.map(|h| HWND(h as *mut _));
    // A window that moved since it was picked: its place now.
    let area = follow.and_then(|h| window_rect(h)).unwrap_or(area);
    let monitor = MonitorFromPoint(POINT { x: (area.left + area.right) / 2, y: (area.top + area.bottom) / 2 }, MONITOR_DEFAULTTONEAREST);
    let mut dpi = (96u32, 96u32);
    let _ = GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut dpi.0, &mut dpi.1);
    let s = dpi.0 as f32 / 96.0;
    // The frame: four thin red strips just outside the area.
    let t = (2.0 * s).round().max(2.0) as i32;
    let mut frame = Vec::new();
    for (x, y, w, h) in strips(area, t) {
        if let Ok(e) = CreateWindowExW(
            WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
            w!("CatHideRecordFrame"),
            PCWSTR::null(),
            WS_POPUP,
            x,
            y,
            w,
            h,
            None,
            None,
            Some(instance.into()),
            None,
        ) {
            let _ = SetLayeredWindowAttributes(e, COLORREF(0), 220, LWA_ALPHA);
            let _ = SetWindowDisplayAffinity(e, WDA_EXCLUDEFROMCAPTURE);
            let _ = ShowWindow(e, SW_SHOWNOACTIVATE);
            frame.push(e);
        }
    }
    let (bw, bh, pad) = ((250.0 * s) as i32, (40.0 * s) as i32, (12.0 * s) as i32);
    let (x, y) = bar_spot(area, bw, bh, t, s);
    STATE.with(|st| *st.borrow_mut() = Some(BarState { w: bw, h: bh, pad, scale: s, frame, backdrop: None, t, area, follow, hidden: false, done: None }));
    let Ok(hwnd) = crate::bar::create(w!("CatHideRecordBar"), w!("录屏"), Some(bar_proc),
        POINT { x: x - pad, y: y - pad }, SIZE { cx: bw + pad * 2, cy: bh + pad * 2 }) else {
        let _ = tx.send(());
        return;
    };
    BAR.store(hwnd.0 as isize, Ordering::Relaxed);
    render(hwnd);
    SetTimer(Some(hwnd), 1, 250, None);
    if follow.is_some() {
        SetTimer(Some(hwnd), 3, 50, None);
    }
    let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
    let _ = tx.send(());
    // 点击效果 on a thread of its own, so the mouse never waits for the bar's glass.
    let clicks = opts.clicks.then(|| {
        let (tx, rx) = std::sync::mpsc::channel::<u32>();
        std::thread::spawn(move || run_clicks(area, s, tx));
        rx.recv_timeout(Duration::from_secs(2)).unwrap_or(0)
    });
    crate::snip::window_loop();
    if let Some(tid) = clicks.filter(|t| *t != 0) {
        let _ = PostThreadMessageW(tid, WM_QUIT, WPARAM(0), LPARAM(0));
    }
    BAR.store(0, Ordering::Relaxed);
    STATE.with(|st| {
        if let Some(state) = st.borrow_mut().take() {
            for e in state.frame {
                let _ = DestroyWindow(e);
            }
        }
    });
}

// ---------------------------------------------------------------------------------------------
// 点击效果: a grey disc with a light ring that grows and fades where the mouse is pressed, in a
// window the recording sees (unlike the bar).

/// The area being recorded, for the clicks thread: clicks elsewhere show nothing.
static CLICK_AREA: std::sync::Mutex<RECT> = std::sync::Mutex::new(RECT { left: 0, top: 0, right: 0, bottom: 0 });
static CLICK_THREAD: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
const RIPPLE: Duration = Duration::from_millis(420);

unsafe extern "system" fn mouse_hook(code: i32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if code >= 0 && (wp.0 as u32 == WM_LBUTTONDOWN || wp.0 as u32 == WM_RBUTTONDOWN) {
        let info = &*(lp.0 as *const MSLLHOOKSTRUCT);
        let tid = CLICK_THREAD.load(Ordering::Relaxed);
        if tid != 0 {
            let _ = PostThreadMessageW(tid, WM_APP_CLICK, WPARAM(info.pt.x as isize as usize), LPARAM(info.pt.y as isize));
        }
    }
    CallNextHookEx(None, code, wp, lp)
}

/// Whether a press at `p` gets a ring: while really recording, inside the area, not on the bar.
unsafe fn shows_click(p: POINT) -> bool {
    if !ACTIVE.load(Ordering::Relaxed) || PAUSED.load(Ordering::Relaxed) || COUNTDOWN.load(Ordering::Relaxed) > 0 {
        return false;
    }
    let a = *CLICK_AREA.lock().unwrap();
    let inside = |r: &RECT| p.x >= r.left && p.x < r.right && p.y >= r.top && p.y < r.bottom;
    if !inside(&a) {
        return false;
    }
    let bar = BAR.load(Ordering::Relaxed);
    let mut br = RECT::default();
    !(bar != 0 && GetWindowRect(HWND(bar as *mut _), &mut br).is_ok() && inside(&br))
}

unsafe fn run_clicks(area: RECT, s: f32, tx: std::sync::mpsc::Sender<u32>) {
    SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    let instance = GetModuleHandleW(None).unwrap_or_default();
    let class = WNDCLASSEXW {
        cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
        lpfnWndProc: Some(crate::elevate::plain_proc),
        hInstance: instance.into(),
        lpszClassName: w!("CatHideRecordClick"),
        ..Default::default()
    };
    RegisterClassExW(&class);
    *CLICK_AREA.lock().unwrap() = area;
    // The thread's queue exists before anyone posts to it.
    let mut msg = MSG::default();
    let _ = PeekMessageW(&mut msg, None, 0, 0, PM_NOREMOVE);
    let tid = GetCurrentThreadId();
    CLICK_THREAD.store(tid, Ordering::Relaxed);
    let hook = SetWindowsHookExW(WH_MOUSE_LL, Some(mouse_hook), Some(instance.into()), 0).ok();
    let _ = tx.send(tid);
    let size = (48.0 * s).round() as i32;
    let mut ripples: Vec<(HWND, Instant, POINT)> = Vec::new();
    let mut timer = 0usize;
    while GetMessageW(&mut msg, None, 0, 0).0 > 0 {
        match msg.message {
            WM_APP_CLICK => {
                let p = POINT { x: msg.wParam.0 as isize as i32, y: msg.lParam.0 as i32 };
                if !shows_click(p) {
                    continue;
                }
                if let Ok(h) = CreateWindowExW(
                    WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
                    w!("CatHideRecordClick"),
                    PCWSTR::null(),
                    WS_POPUP,
                    p.x - size / 2,
                    p.y - size / 2,
                    size,
                    size,
                    None,
                    None,
                    Some(instance.into()),
                    None,
                ) {
                    draw_ripple(h, p, size, s, 0.0);
                    let _ = ShowWindow(h, SW_SHOWNOACTIVATE);
                    ripples.push((h, Instant::now(), p));
                    if timer == 0 {
                        timer = SetTimer(None, 0, 15, None);
                    }
                }
            }
            WM_TIMER if msg.hwnd.is_invalid() => {
                ripples.retain(|(h, at, p)| {
                    let t = at.elapsed().as_secs_f32() / RIPPLE.as_secs_f32();
                    if t >= 1.0 {
                        let _ = DestroyWindow(*h);
                        false
                    } else {
                        draw_ripple(*h, *p, size, s, t);
                        true
                    }
                });
                if ripples.is_empty() && timer != 0 {
                    let _ = KillTimer(None, timer);
                    timer = 0;
                }
            }
            _ => {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
    }
    CLICK_THREAD.store(0, Ordering::Relaxed);
    if let Some(h) = hook {
        let _ = UnhookWindowsHookEx(h);
    }
    for (h, _, _) in ripples {
        let _ = DestroyWindow(h);
    }
}

/// One step (`t` 0–1) of the ring at `p`.
unsafe fn draw_ripple(hwnd: HWND, p: POINT, size: i32, s: f32, t: f32) {
    let Some(mut surface) = crate::snip::Surface::new(size, size) else { return };
    ripple_pixels(surface.pixels_mut(), size, s, t);
    surface.present(hwnd, POINT { x: p.x - size / 2, y: p.y - size / 2 }, 255);
}

/// Premultiplied BGRA ring at step t, drawn straight into the window bitmap.
fn ripple_pixels(px: &mut [u8], size: i32, s: f32, t: f32) {
    let grow = 1.0 - (1.0 - t).powi(3);
    let fade = if t < 0.35 { 1.0 } else { (1.0 - t) / 0.65 };
    let c = size as f32 / 2.0;
    let ring = (2.0 * s).max(2.0);
    let r = (c - ring) * (0.35 + 0.65 * grow);
    for y in 0..size {
        for x in 0..size {
            let d = ((x as f32 + 0.5 - c).powi(2) + (y as f32 + 0.5 - c).powi(2)).sqrt();
            let fill = (r - d + 0.5).clamp(0.0, 1.0) * 0.32 * fade;
            let edge = (ring / 2.0 - (d - r).abs() + 0.5).clamp(0.0, 1.0) * 0.9 * fade;
            // A light ring over a dark disc: seen on light and dark pages alike (premultiplied).
            let a = edge + fill * (1.0 - edge);
            let v = (edge * 255.0) as u8;
            let i = ((y * size + x) * 4) as usize;
            px[i..i + 4].copy_from_slice(&[v, v, v, (a * 255.0) as u8]);
        }
    }
}

/// Test builds: the bar alone for `area` (nothing recorded), saved while recording, paused and
/// done to `TEST_OUT` + "-rec.png" / "-paused.png" / "-done.png", then closed.
pub const TEST_OUT: &str = "record-bar";
static TEST_DUMP: std::sync::Mutex<Option<&'static str>> = std::sync::Mutex::new(None);

pub fn test_bar(area: RECT) {
    std::thread::spawn(move || {
        ELAPSED_MS.store(83_000, Ordering::Relaxed);
        PAUSED.store(false, Ordering::Relaxed);
        show_bar(area, BarOptions::default());
        let bar = HWND(BAR.load(Ordering::Relaxed) as *mut _);
        let step = |name: &'static str| unsafe {
            *TEST_DUMP.lock().unwrap() = Some(name);
            let _ = PostMessageW(Some(bar), WM_TIMER, WPARAM(1), LPARAM(0));
            std::thread::sleep(Duration::from_millis(700));
        };
        std::thread::sleep(Duration::from_millis(500));
        step("rec");
        PAUSED.store(true, Ordering::Relaxed);
        step("paused");
        PAUSED.store(false, Ordering::Relaxed);
        COUNTDOWN.store(3, Ordering::Relaxed);
        step("count");
        COUNTDOWN.store(0, Ordering::Relaxed);
        // 点击效果 at a few steps, side by side.
        let size = 96;
        let steps = [0.0f32, 0.25, 0.5, 0.75];
        let mut strip = vec![0u8; (size * size * 4) as usize * steps.len()];
        let mut px = vec![0u8; (size * size * 4) as usize];
        for (k, t) in steps.iter().enumerate() {
            ripple_pixels(&mut px, size, 2.0, *t);
            for y in 0..size as usize {
                let row = (size * 4) as usize;
                let dst = (y * steps.len() + k) * row;
                strip[dst..dst + row].copy_from_slice(&px[y * row..(y + 1) * row]);
            }
        }
        if let Ok(png) = crate::encode_png((size as usize * steps.len()) as u32, size as u32, &crate::glass::over_grey(&strip)) {
            crate::test_png(&format!("{TEST_OUT}-clicks.png"), png);
        }
        bar_done("已保存并复制，可直接粘贴发送（12.3 MB）· 点这里查看".into(), None);
        std::thread::sleep(Duration::from_millis(400));
        step("done");
        unsafe {
            let _ = PostMessageW(Some(bar), WM_CLOSE, WPARAM(0), LPARAM(0));
        }
    });
}

unsafe fn render(hwnd: HWND) {
    let Some((bw, bh, pad, s, done, mut backdrop)) = STATE.with(|st| {
        st.borrow_mut().as_mut().map(|b| (b.w, b.h, b.pad, b.scale, b.done.clone(), b.backdrop.take()))
    }) else { return };
    let dump = TEST_DUMP.lock().unwrap().take().map(|name| format!("{TEST_OUT}-{name}.png"));
    crate::bar::paint(hwnd, (bw, bh), pad, s, &mut backdrop, dump.as_deref(), |g, r, dark| {
        let ink = if dark { 0xF5FF_FFFF } else { 0xF01C_1C1E };
        let w = (r.right - r.left) as f32;
        let h = (r.bottom - r.top) as f32;
        let (x0, y0) = (r.left as f32, r.top as f32);
        if let Some((text, _)) = &done {
            let box_ = gp::RectF { X: x0 + 10.0 * s, Y: y0, Width: w - 20.0 * s, Height: h };
            crate::bar::bar_text(g, text, box_, h * 0.33, ink, true);
            return;
        }
        let (pause, stop) = buttons(bw, bh, s);
        let pill_at = |rect: RECT| gp::RectF { X: x0 + rect.left as f32, Y: y0 + rect.top as f32, Width: (rect.right - rect.left) as f32, Height: (rect.bottom - rect.top) as f32 };
        // 倒计时: the seconds left and 取消.
        let left = COUNTDOWN.load(Ordering::Relaxed);
        if left > 0 {
            let text_box = gp::RectF { X: x0 + 16.0 * s, Y: y0, Width: stop.left as f32 - 20.0 * s, Height: h };
            crate::bar::bar_text(g, &format!("{left} 秒后开始录屏"), text_box, h * 0.36, ink, false);
            let rf = pill_at(stop);
            crate::bar::pill(g, rf, if dark { 0x33FF_FFFF } else { 0x1A00_0000 });
            crate::bar::bar_text(g, "取消", rf, rf.Height * 0.5, ink, true);
            return;
        }
        let paused = PAUSED.load(Ordering::Relaxed);
        let secs = ELAPSED_MS.load(Ordering::Relaxed) / 1000;
        // The red dot (grey while paused) and the time.
        let d = 10.0 * s;
        let mut brush = std::ptr::null_mut();
        gp::GdipCreateSolidFill(if paused { 0xFF8E8E93 } else { 0xFFFF3B30 }, &mut brush);
        gp::GdipFillEllipse(g, brush as *mut gp::GpBrush, x0 + 14.0 * s, y0 + (h - d) / 2.0, d, d);
        gp::GdipDeleteBrush(brush as *mut gp::GpBrush);
        let time = format!("{}{}:{:02}", if paused { "已暂停 " } else { "" }, secs / 60, secs % 60);
        let text_box = gp::RectF { X: x0 + 14.0 * s + d + 8.0 * s, Y: y0, Width: pause.left as f32 - (14.0 * s + d + 8.0 * s), Height: h };
        crate::bar::bar_text(g, &time, text_box, h * 0.36, ink, false);
        for (rect, label, fill, color) in [
            (pause, if paused { "继续" } else { "暂停" }, if dark { 0x33FF_FFFF } else { 0x1A00_0000 }, ink),
            (stop, "完成", 0xFFFF_3B30, 0xFFFF_FFFF),
        ] {
            let rf = pill_at(rect);
            crate::bar::pill(g, rf, fill);
            crate::bar::bar_text(g, label, rf, rf.Height * 0.5, color, true);
        }
    });
    STATE.with(|st| {
        if let Some(b) = st.borrow_mut().as_mut() { b.backdrop = backdrop; }
    });
}

unsafe extern "system" fn bar_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_TIMER => {
            match wp.0 {
                2 => {
                    let _ = DestroyWindow(hwnd);
                }
                3 => follow_window(hwnd),
                // Only repaint the text when the displayed time or state changes.
                _ => {
                    let shown = (ELAPSED_MS.load(Ordering::Relaxed) / 1000) << 8 | (PAUSED.load(Ordering::Relaxed) as u64) << 7 | COUNTDOWN.load(Ordering::Relaxed) as u64;
                    if BAR_SHOWN.swap(shown, Ordering::Relaxed) != shown || TEST_DUMP.lock().unwrap().is_some() {
                        render(hwnd);
                    }
                }
            }
            LRESULT(0)
        }
        WM_APP_DONE => {
            let outcome = OUTCOME.lock().unwrap().take();
            STATE.with(|st| {
                if let Some(state) = st.borrow_mut().as_mut() {
                    for e in state.frame.drain(..) {
                        let _ = DestroyWindow(e);
                    }
                    state.done = outcome;
                    // Wider for the message, around the same middle.
                    let wide = (420.0 * state.scale) as i32;
                    let mut wr = RECT::default();
                    let _ = GetWindowRect(hwnd, &mut wr);
                    let x = (wr.left + wr.right) / 2 - wide / 2 - state.pad;
                    state.w = wide;
                    let _ = SetWindowPos(hwnd, None, x, wr.top, wide + state.pad * 2, wr.bottom - wr.top, SWP_NOZORDER | SWP_NOACTIVATE);
                }
            });
            let _ = KillTimer(Some(hwnd), 1);
            let _ = KillTimer(Some(hwnd), 3);
            render(hwnd);
            SetTimer(Some(hwnd), 2, 4000, None);
            LRESULT(0)
        }
        WM_LBUTTONDOWN => {
            let (x, y) = ((lp.0 & 0xFFFF) as i16 as i32, ((lp.0 >> 16) & 0xFFFF) as i16 as i32);
            let Some((bw, bh, pad, s, done)) = STATE.with(|st| st.borrow().as_ref().map(|b| (b.w, b.h, b.pad, b.scale, b.done.clone()))) else { return LRESULT(0) };
            if let Some((_, file)) = done {
                if let Some(file) = file {
                    let _ = std::process::Command::new("explorer").arg(format!("/select,{}", file.display())).spawn();
                }
                let _ = DestroyWindow(hwnd);
                return LRESULT(0);
            }
            let p = POINT { x: x - pad, y: y - pad };
            let (pause, finish) = buttons(bw, bh, s);
            let inside = |r: &RECT| p.x >= r.left && p.x < r.right && p.y >= r.top && p.y < r.bottom;
            if COUNTDOWN.load(Ordering::Relaxed) > 0 {
                if inside(&finish) {
                    stop();
                }
            } else if inside(&pause) {
                toggle_pause();
                render(hwnd);
            } else if inside(&finish) {
                stop();
            }
            LRESULT(0)
        }
        _ => crate::bar::default_proc(hwnd, msg, wp, lp),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn capture_buffers_scale_with_frame_rate_and_source_size() {
        assert_eq!(capture_buffers(1280, 720, 30), 3);
        assert_eq!(capture_buffers(1920, 1080, 60), 4);
        assert_eq!(capture_buffers(2560, 1440, 120), 6);
        assert_eq!(capture_buffers(3840, 2160, 120), 4);
        assert_eq!(capture_buffers(4320, 7680, 120), 2);
        assert_eq!(capture_buffers(i32::MAX, i32::MAX, 120), 2);
    }

    #[test]
    fn follow_refresh_in_order_but_decimate_a_faster_source() {
        for (hz, wanted, rate, ordered) in [
            (119, 120, 120, true), (120, 120, 120, true), (144, 120, 120, false),
            (120, 60, 60, false), (120, 30, 30, false), (75, 120, 75, true),
            (60, 120, 60, true), (59, 60, 60, true), (60, 30, 30, false),
        ] {
            assert_eq!(capture_rate(Some(hz), wanted), (rate, ordered));
        }
        for (hz, fps) in [(120, 60), (120, 30), (144, 120), (165, 60), (240, 120), (240, 30), (360, 120)] {
            let mut next = None;
            let kept: Vec<_> = (0..hz * 10).filter(|i| {
                sample_due(&mut next, Some(i * 10_000_000 / hz), fps)
            }).collect();
            assert_eq!(kept.len(), fps as usize * 10);
            let period = hz / fps as i64;
            let ceil = (hz + fps as i64 - 1) / fps as i64;
            assert!(kept.windows(2).all(|w| (period..=ceil).contains(&(w[1] - w[0]))));
        }
        let mut next = None;
        for (time, expected) in [(0, true), (80_000, false), (166_000, true),
            (30_000_000, true), (30_083_333, false), (30_166_667, true)] {
            assert_eq!(sample_due(&mut next, Some(time), 60), expected);
        }
        assert!(sample_due(&mut next, None, 60));
        assert!(sample_due(&mut next, Some(0), 60));
    }

    #[test]
    fn delayed_pause_pictures_cannot_cross_the_resume_boundary() {
        let mut q = VecDeque::from([120, 133, 141, 150]);
        discard_before(&mut q, None, |x| Some(*x));
        assert_eq!(q.len(), 4);
        discard_before(&mut q, Some(141), |x| Some(*x));
        assert_eq!(q, [141, 150]);
        discard_before(&mut q, Some(151), |x| Some(*x));
        assert!(q.is_empty());
    }

    #[test]
    fn capture_queue_is_bounded_and_forgets_paused_frames() {
        let mut queue = Inbox { pending: VecDeque::new(), error: None };
        for i in 0..9 { queue.push(Ok(i), 5); }
        assert_eq!(queue.pending.len(), 5);
        assert_eq!(queue.take(5), Ok(Some(4)));
        assert_eq!(queue.take(3), Ok(Some(6)));
        assert_eq!(queue.take(3), Ok(Some(7)));
        assert_eq!(queue.take(0), Ok(None));
        assert_eq!(queue.take(3), Ok(None));
        queue.push(Err("capture failed".into()), 5);
        assert_eq!(queue.take(0), Err("capture failed".into()));
    }

    #[test]
    fn desktop_repaints_respect_real_presents_and_idle_updates() {
        let first = Some((100_000, 3_000_000));
        assert!(minor_update(first, Some((100_000, 400)), 120));
        assert!(minor_update(first, Some((183_334, 400)), 120));
        assert!(!minor_update(first, Some((100_000, 2_800_000)), 120));
        assert!(!minor_update(first, Some((200_000, 400)), 120));
        assert!(!minor_update(None, first, 60));
        assert!(!minor_update(first, None, 60));
    }

    #[test]
    fn coalesced_timestamps_never_displace_queued_pictures() {
        // Twelve distinct frames after a 100 ms scheduling stall. A pair
        // shares each timestamp. Even the first jump must not insert a hold.
        let mut q = Inbox { pending: VecDeque::new(), error: None };
        for i in 1u64..=12 { q.push(Ok((i, frame_ticks(i.next_multiple_of(2), 120))), 16); }
        let mut last = 0;
        for i in 1..=12 {
            let ((id, time), vacant) = q.take_due(12 - i).unwrap().unwrap();
            assert_eq!(id, i);
            assert_eq!(vacant_slots(Some(last), Some(time), 1, 120, vacant), 0);
            last = time;
        }
        // Two delivered updates at 30 fps still leave six holds at 120 fps.
        q.push(Ok((13, frame_ticks(16, 120))), 16);
        q.push(Ok((14, frame_ticks(20, 120))), 16);
        for overdue in [7, 3] {
            let ((_, time), vacant) = q.take_due(overdue).unwrap().unwrap();
            assert_eq!(vacant_slots(Some(last), Some(time), 1, 120, vacant), 3);
            last = time;
        }
        assert_eq!(q.take_due(0), Ok(None));
    }

    #[test]
    fn distinguish_late_delivery_from_stills_and_lower_source_rates() {
        let slots = |t, distance, overdue| vacant_slots(Some(0), Some(t), distance, 120, overdue);
        assert_eq!(slots(83_300, 1, 15), 0);
        assert_eq!(slots(166_666, 1, 2), 1);
        assert_eq!(slots(333_333, 1, 3), 3);
        assert_eq!(slots(333_333, 4, 3), 0);
        assert_eq!(slots(20_000_000, 1, 16), 16);
        assert_eq!(slots(-1, 1, 15), 0);
        assert_eq!(vacant_slots(None, Some(360_000), 1, 120, 5), 0);
        for fps in [30, 60, 120] {
            assert_eq!(held_slots(Duration::from_millis(1007), fps, fps as u64), 0);
            assert_eq!(held_slots(Duration::from_secs(1), fps, fps as u64 - 2), 2);
            assert_eq!(held_slots(Duration::from_secs(2), fps, 0), capture_backlog(fps));
        }
    }

    #[test]
    fn capture_grace_never_pushes_back_the_next_slot() {
        for fps in [24, 30, 59, 60, 75, 90, 119, 120] {
            let slot = Duration::from_nanos(1_000_000_000 / fps as u64);
            assert_eq!(frame_grace(fps, Duration::ZERO), slot / 2);
            assert_eq!(frame_grace(fps, slot / 4), slot / 2 - slot / 4);
            assert_eq!(frame_grace(fps, slot), Duration::ZERO);
            assert_eq!(frame_ticks(fps as u64, fps), 10_000_000);
            let resume = frame_due(fps as u64 + 1, fps);
            assert_eq!(resume - Duration::from_secs(1), frame_due(1, fps));
        }
    }

    #[test]
    fn blocked_writer_keeps_distinct_frames_in_order_and_limits_backlog() {
        let (full, resume) = mpsc::channel();
        let (_, received) = frame_pipe(120, |tx| {
            for id in 0..31 {
                tx.try_send(id).unwrap();
            }
            assert!(matches!(tx.try_send(31), Err(mpsc::TrySendError::Full(31))));
            full.send(()).unwrap();
            tx.send(31).unwrap();
            Ok(())
        }, move |rx, ready| {
            ready.send(()).unwrap();
            resume.recv_timeout(Duration::from_secs(3)).unwrap();
            Ok(rx.into_iter().collect::<Vec<_>>())
        }).unwrap();
        assert_eq!(received, (0..32).collect::<Vec<_>>());
    }

    #[test]
    fn surfaces_stay_reserved_until_both_owners_release_them() {
        let mut slots = (0..RING + 3).map(|n| (Arc::new(n), ())).collect::<Vec<_>>();
        let mut pending: Vec<_> = slots.iter().map(|(t, _)| t.clone()).collect();
        let held_by_encoder = pending[0].clone();
        pending.remove(0);
        assert_eq!(reusable_slot(&mut slots, true), None);
        drop(held_by_encoder);
        assert_eq!(reusable_slot(&mut slots, true), Some(0));
        assert_eq!(slots.len(), RING + 3);
        drop(pending);
        assert_eq!(reusable_slot(&mut slots, false), Some(0));
        assert_eq!(slots.len(), RING + 3);
        for count in [RING + 2, RING + 1, RING, RING] {
            assert_eq!(reusable_slot(&mut slots, true), Some(0));
            assert_eq!(slots.len(), count);
        }
    }

    #[test]
    fn recording_errors_stop_both_threads_and_keep_the_cause() {
        let failed = frame_pipe(30, |tx| {
            while tx.send(1).is_ok() {}
            Ok(())
        }, |rx, ready| {
            ready.send(()).unwrap();
            rx.recv().unwrap();
            Err::<(), _>("write failed".into())
        });
        assert_eq!(failed, Err("write failed".into()));
        let failed = frame_pipe::<(), (), ()>(60, |_| Err("capture failed".into()), |rx, ready| {
            ready.send(()).unwrap();
            assert!(rx.recv().is_err());
            Ok::<(), String>(())
        });
        assert_eq!(failed, Err("capture failed".into()));
        let failed = frame_pipe::<(), (), ()>(120, |_| panic!("not ready"), |_, _| Err("open failed".into()));
        assert_eq!(failed, Err("open failed".into()));
    }

    #[test]
    fn same_second_recordings_do_not_replace_earlier_files() {
        let dir = std::env::temp_dir().join(format!("cathide-reserve-{}", std::process::id()));
        std::fs::create_dir(&dir).unwrap();
        let original = dir.join("录屏.mp4");
        std::fs::write(&original, b"first").unwrap();
        for n in 2..=3 {
            let other = reserve_recording(&original).unwrap();
            assert_eq!(other, dir.join(format!("录屏-{n}.mp4")));
        }
        assert_eq!(std::fs::read(&original).unwrap(), b"first");
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn menu_profiles_follow_encoder_order_and_include_one_mixed_audio_track() {
        assert_eq!(&profiles(false).map(|(h, f, mb, _)| (h, f, mb))[..5],
            &[(720, 30, 8), (1080, 30, 19), (1080, 60, 38), (1440, 60, 60), (1440, 120, 90)]);
        assert_eq!(profiles(true).map(|(_, _, mb, _)| mb), [8, 20, 38, 61, 91, 16, 23, 57, 31]);
        for (off, on) in profiles(false).into_iter().zip(profiles(true)) {
            assert!(off.3 < off.2 && on.3 < on.2);
            assert!((off.2..=off.2 + 1).contains(&on.2));
            assert!((off.3..=off.3 + 1).contains(&on.3));
        }
    }

    #[test]
    fn independent_frame_and_size_choices_always_resolve_to_one_preset() {
        for h in [720, 1080, 1440] {
            for rate in [30, 60, 120] {
                let mut choices = PRESETS.iter().enumerate().filter(|(_, p)| p.short == h && p.fps == rate);
                let (id, p) = choices.next().unwrap();
                assert!(choices.next().is_none());
                assert_eq!(fit(3840, 2160, p), (h * 16 / 9, h));
                assert_eq!(effective_quality(id as u8, false), id as u8);
                let soft = &PRESETS[effective_quality(id as u8, true) as usize];
                assert_eq!((soft.short, soft.fps), (h.min(1080), 30));
            }
        }
        assert_eq!(quality_index(255), 1);
    }

    #[test]
    fn resize_retains_capacity_until_the_frame_would_be_clipped() {
        let size = |w, h| SizeInt32 { Width: w, Height: h };
        let old = size(2560, 1440);
        assert!(grow_pool(old, size(1536, 1440)).is_none());
        assert!(grow_pool(old, old).is_none());
        let bigger = grow_pool(old, size(2561, 1439)).unwrap();
        assert!(grow_pool(bigger, size(2700, 1440)).is_none());
        assert_eq!(grow_pool(size(7680, 4320), size(4320, 7680)), Some(size(4320, 7680)));
        assert_eq!(grow_pool(size(16000, 1200), size(16380, 1200)).unwrap().Width, 16384);
    }

    #[test]
    fn resized_nv12_viewports_have_even_edges_and_stay_in_bounds() {
        for (ow, oh) in [(2560, 1440), (854, 480), (16, 1024)] {
            for (w, h) in [(1535, 1437), (345, 1800), (5100, 16), (16, 8000), (1983, 870)] {
                let r = letterbox(w, h, ow, oh);
                assert_eq!((r.left | r.right | r.top | r.bottom) & 1, 0);
                assert!(0 <= r.left && r.left < r.right && r.right <= ow as i32);
                assert!(0 <= r.top && r.top < r.bottom && r.bottom <= oh as i32);
            }
        }
    }

    #[test]
    fn resize_preserves_region_and_rejects_minimised_frames() {
        assert!(source_rect(None, 0, 0).is_none());
        assert!(source_rect(None, 15, 960).is_none());
        let area = Some(RECT { left: 48, top: 50, right: 1900, bottom: 1050 });
        assert!(source_rect(area, 50, 80).is_none());
        let smaller = source_rect(area, 1280, 720).unwrap();
        assert_eq!((smaller.left, smaller.top, smaller.right, smaller.bottom), (48, 50, 1280, 720));
        assert_eq!(source_rect(area, 3840, 2160), area);
        assert_eq!(source_rect(None, 640, 480).unwrap().bottom, 480);
    }

    #[test]
    fn sizes() {
        assert_eq!(fit(3840, 2160, &PRESETS[1]), (1920, 1080));
        assert_eq!(fit(3840, 2160, &PRESETS[0]), (1280, 720));
        assert_eq!(fit(801, 601, &PRESETS[1]), (800, 600));
        // Portrait (a phone-shaped area): long side 1920, like a phone's own video.
        assert_eq!(fit(1200, 2400, &PRESETS[1]), (960, 1920));
        assert_eq!(bitrate(1920, 1080, &PRESETS[1]), 2_500_000);
        assert_eq!(bitrate(320, 240, &PRESETS[1]), 750_000);
        // 2K: a 3072×1920 laptop screen.
        assert_eq!(fit(3072, 1920, &PRESETS[3]), (2304, 1440));
        assert_eq!(fit(2560, 1440, &PRESETS[4]), (2560, 1440));
        // A window made narrower while recording: bars left and right.
        let r = letterbox(800, 1000, 1600, 1000);
        assert_eq!((r.left, r.right, r.top, r.bottom), (400, 1200, 0, 1000));
        assert_eq!(letterbox(1599, 1000, 1600, 1000).right, 1600);
    }

    #[test]
    fn resamples() {
        let mut out = VecDeque::new();
        let mut r = Resampler::new(96_000);
        let input: Vec<[f32; 2]> = (0..960).map(|i| [i as f32, -(i as f32)]).collect();
        r.push(&input, &mut out);
        r.push(&input, &mut out);
        assert_eq!(out.len(), 960 * 2); // half as many frames, both channels
        assert_eq!(out[2], 2.0);
        let mut same = VecDeque::new();
        Resampler::new(48_000).push(&input, &mut same);
        assert_eq!(same.len(), 1920);
    }
}
