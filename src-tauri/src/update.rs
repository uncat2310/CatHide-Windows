//! 检查更新: asks GitHub for the latest CatHide-Windows release and, when it is newer, replaces
//! this exe in place. The new CatHide.exe is checked against the release's SHA256SUMS.txt before
//! it is used. Windows lets a running exe be renamed (not overwritten), so the old one moves
//! aside as `<name>.old`, the new one takes its name, and the app restarts into it; the next
//! start deletes the old file.
//!
//! Only api.github.com and github.com (plus GitHub's download host it redirects to) are
//! contacted, and nothing about the user is sent: a fixed User-Agent and the request itself.

use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock};
mod download;
mod schedule;
pub use schedule::CheckStamp;
pub use download::{has_pending, prepare};

const API: &str = "https://api.github.com/repos/uncat2310/CatHide-Windows/releases/latest";
/// Pages the app may open in the browser.
pub const PAGE_PREFIX: &str = "https://github.com/uncat2310/CatHide-Windows/";
const EXE_ASSET: &str = "CatHide.exe";
const SUMS_ASSET: &str = "SHA256SUMS.txt";
/// Restarted after an update: wait for this process (the old one) to exit first.
pub const AFTER_UPDATE: &str = "--after-update";

#[derive(serde::Serialize, Clone)]
pub struct Release {
    /// "2.3.6" (the tag without its "v").
    pub version: String,
    /// The release page.
    pub page: String,
    pub notes: String,
    #[serde(skip)]
    exe_url: String,
    pub exe_size: u64,
    #[serde(skip)]
    sums_url: String,
    #[serde(skip)]
    asset_id: u64,
    #[serde(skip)]
    checksum: Arc<OnceLock<String>>,
    #[serde(serialize_with = "serialize_stage")]
    stage: Arc<std::sync::Mutex<Stage>>,
}

/// UI state only. The installer still re-opens and verifies the file before a swap.
#[derive(serde::Serialize, Clone, Copy, Default, Debug, PartialEq)]
#[serde(rename_all = "camelCase", tag = "kind")]
pub enum Stage {
    #[default]
    Available,
    Fetching { done: u64 },
    Ready,
    Retry,
}

fn serialize_stage<S: serde::Serializer>(v: &std::sync::Mutex<Stage>, s: S) -> Result<S::Ok, S::Error> {
    serde::Serialize::serialize(&*v.lock().unwrap(), s)
}

impl Release {
    pub fn matches(&self, other: &Self) -> bool {
        self.version == other.version && self.exe_url == other.exe_url &&
            self.exe_size == other.exe_size && self.sums_url == other.sums_url &&
            self.asset_id == other.asset_id
    }

    pub fn stage(&self) -> Stage { *self.stage.lock().unwrap() }

    pub fn set_stage(&self, status: Stage) -> bool {
        std::mem::replace(&mut *self.stage.lock().unwrap(), status) != status
    }

    #[cfg(test)]
    pub fn testing() -> Self {
        Self { version: "9.0.0".into(), page: String::new(), notes: String::new(),
            exe_url: String::new(), exe_size: 128, sums_url: String::new(), asset_id: 42,
            checksum: Arc::default(), stage: Arc::default() }
    }

}

/// This build's version; `CATHIDE_FAKE_VERSION` pretends to be another one (used to test updating).
pub fn current() -> String {
    std::env::var("CATHIDE_FAKE_VERSION").ok().filter(|v| !v.is_empty()).unwrap_or_else(|| env!("CARGO_PKG_VERSION").to_string())
}

/// True when `a` is a later version than `b` ("2.10.0" > "2.9.1").
pub fn newer(a: &str, b: &str) -> bool {
    // The update feed only serves stable releases. A stable build supersedes its local beta.
    let parts = |v: &str| v.trim_start_matches('v').split(['-', '+']).next().unwrap_or_default()
        .split('.').map(|p| p.parse::<u64>().unwrap_or(0)).collect::<Vec<_>>();
    let stable_over_beta = !a.contains('-') && b.contains('-');
    let (a, b) = (parts(a), parts(b));
    for i in 0..a.len().max(b.len()) {
        let (x, y) = (a.get(i).copied().unwrap_or(0), b.get(i).copied().unwrap_or(0));
        if x != y {
            return x > y;
        }
    }
    stable_over_beta
}

fn net(e: windows::core::Error) -> String {
    format!("无法连接 GitHub，请检查网络后重试（{}）", e.message())
}

fn client() -> Result<windows::Web::Http::HttpClient, String> {
    http_client(false)
}

fn http_client(release_feed: bool) -> Result<windows::Web::Http::HttpClient, String> {
    use windows::Web::Http::HttpClient;
    use windows::Web::Http::Filters::{HttpBaseProtocolFilter, HttpCacheReadBehavior, HttpCacheWriteBehavior};
    use windows::core::HSTRING;
    unsafe {
        let _ = windows::Win32::System::WinRT::RoInitialize(windows::Win32::System::WinRT::RO_INIT_MULTITHREADED);
    }
    // Only the mutable latest URL needs revalidation. Leave versioned assets
    // and the resumable download path alone.
    let client = if release_feed {
        let filter = HttpBaseProtocolFilter::new().map_err(net)?;
        let cache = filter.CacheControl().map_err(net)?;
        cache.SetReadBehavior(HttpCacheReadBehavior::MostRecent).map_err(net)?;
        cache.SetWriteBehavior(HttpCacheWriteBehavior::NoCache).map_err(net)?;
        HttpClient::Create(&filter).map_err(net)?
    } else {
        HttpClient::new().map_err(net)?
    };
    let headers = client.DefaultRequestHeaders().map_err(net)?;
    if release_feed {
        headers.TryAppendWithoutValidation(&HSTRING::from("Cache-Control"), &HSTRING::from("no-cache")).map_err(net)?;
    }
    // GitHub's API requires a User-Agent; this one says nothing about the user.
    headers.UserAgent().map_err(net)?.TryParseAdd(&HSTRING::from("CatHide-Windows")).map_err(net)?;
    headers.Accept().map_err(net)?.TryParseAdd(&HSTRING::from("application/vnd.github+json")).map_err(net)?;
    Ok(client)
}

fn get_text(client: &windows::Web::Http::HttpClient, url: &str) -> Result<String, String> {
    use windows::core::HSTRING;
    use windows::Foundation::Uri;
    let uri = Uri::CreateUri(&HSTRING::from(url)).map_err(net)?;
    Ok(client.GetStringAsync(&uri).map_err(net)?.join().map_err(net)?.to_string())
}

/// The latest published release. Call from a thread of its own (WinRT waits; see paddle.rs).
pub fn latest() -> Result<Release, String> {
    let client = http_client(true)?;
    let json: serde_json::Value = serde_json::from_str(&get_text(&client, API)?).map_err(|_| "GitHub 返回的信息看不懂，请稍后再试".to_string())?;
    let tag = json["tag_name"].as_str().ok_or("没有找到已发布的版本")?;
    let version = tag.strip_prefix('v').unwrap_or(tag);
    if json["draft"] == true || json["prerelease"] == true ||
        version.split('.').count() != 3 || version.split('.').any(|n| n.parse::<u32>().is_err()) {
        return Err("未找到稳定版".into());
    }
    let assets = json["assets"].as_array().cloned().unwrap_or_default();
    let asset = |name: &str| assets.iter().find(|a| a["name"].as_str() == Some(name)).cloned();
    let exe = asset(EXE_ASSET).ok_or("这个版本没有 CatHide.exe")?;
    let sums = asset(SUMS_ASSET).ok_or("这个版本没有校验文件")?;
    let page = json["html_url"].as_str().unwrap_or_default().to_string();
    let url = |a: &serde_json::Value| a["browser_download_url"].as_str().unwrap_or_default().to_string();
    // Only this repository's own files.
    let (exe_url, sums_url) = (url(&exe), url(&sums));
    let prefix = format!("{PAGE_PREFIX}releases/download/{tag}/");
    if exe_url != format!("{prefix}{EXE_ASSET}") || sums_url != format!("{prefix}{SUMS_ASSET}")
        || page != format!("{PAGE_PREFIX}releases/tag/{tag}") {
        return Err("更新地址不对，已停止".into());
    }
    Ok(Release {
        version: tag.trim_start_matches('v').to_string(),
        page,
        notes: json["body"].as_str().unwrap_or_default().to_string(),
        exe_url,
        exe_size: exe["size"].as_u64().unwrap_or(0),
        sums_url,
        asset_id: exe["id"].as_u64().unwrap_or_default(),
        stage: Arc::default(),
        checksum: Arc::default(),
    })
}

#[derive(Default)]
pub struct Backoff(u8);

impl Backoff {
    pub fn next_delay(&mut self) -> u64 {
        let delay = [5, 15, 30, 60, 120, 300][self.0 as usize];
        self.0 = (self.0 + 1).min(5);
        delay
    }

    pub fn reset(&mut self) {
        self.0 = 0;
    }

    pub fn waiting(&self) -> bool {
        self.0 != 0
    }
}

pub fn sleep(seconds: u64, retry: bool) {
    use windows::Networking::Connectivity::{NetworkInformation, NetworkStatusChangedEventHandler};
    // Only subscribe while backing off. A network transition can wake us early,
    // but we still retry on a timer when Windows reports no connectivity change.
    let token = if retry {
        let worker = std::thread::current();
        let event = NetworkStatusChangedEventHandler::new(move |_| {
            worker.unpark();
            Ok(())
        });
        NetworkInformation::NetworkStatusChanged(&event).ok()
    } else { None };
    std::thread::park_timeout(std::time::Duration::from_secs(seconds));
    if let Some(t) = token { let _ = NetworkInformation::RemoveNetworkStatusChanged(t); }
}

fn verify(done: u64, total: u64, actual: &str, expected: &str) -> Result<(), String> {
    if total == 0 || done != total || expected.len() != 64 || actual != expected {
        return Err("下载的文件校验失败（不完整或被改动），没有替换，请重试".into());
    }
    Ok(())
}

fn replace_and_launch(exe: &Path, part: &Path, launch: impl FnOnce() -> Result<(), String>) -> Result<(), String> {
    let old = old_path(exe);
    if old.exists() {
        return Err("旧版本仍在使用中，请稍后重试".into());
    }
    std::fs::rename(exe, &old).map_err(|e| format!("无法替换旧版本：{e}"))?;
    let restore = |error: String| {
        std::fs::rename(&old, exe).map_err(|e| format!("{error}。还原失败：{e}，原程序保留在 {}", old.display()))?;
        Err(error)
    };
    if let Err(e) = std::fs::rename(part, exe) {
        return restore(format!("无法放入新版本：{e}"));
    }
    if let Err(e) = launch() {
        std::fs::rename(exe, part).map_err(|why| format!("{e}。不能移走新版本：{why}，原程序保留在 {}", old.display()))?;
        return restore(e);
    }
    Ok(())
}

fn old_path(exe: &Path) -> PathBuf {
    let mut name = exe.file_name().unwrap_or_default().to_os_string();
    name.push(".old");
    exe.with_file_name(name)
}

/// Starts the (new) exe, which waits for this process to end before taking over.
fn restart(exe: &Path, tray: bool) -> Result<(), String> {
    let mut cmd = std::process::Command::new(exe);
    cmd.env_remove("CATHIDE_FAKE_VERSION");
    cmd.arg(AFTER_UPDATE).arg(std::process::id().to_string());
    if tray {
        cmd.arg("--tray");
    }
    cmd.spawn().map(|_| ()).map_err(|e| format!("无法启动新版本：{e}"))
}

/// At start: if launched by `restart`, wait (up to 15 s) for the old process to exit, then remove
/// the old exe left beside this one.
pub fn finish_update() {
    let args: Vec<String> = std::env::args().collect();
    if let Some(pid) = args.iter().position(|a| a == AFTER_UPDATE).and_then(|i| args.get(i + 1)).and_then(|p| p.parse::<u32>().ok()) {
        use windows::Win32::Foundation::CloseHandle;
        use windows::Win32::System::Threading::{OpenProcess, WaitForSingleObject, PROCESS_SYNCHRONIZE};
        unsafe {
            if let Ok(h) = OpenProcess(PROCESS_SYNCHRONIZE, false, pid) {
                WaitForSingleObject(h, 15_000);
                let _ = CloseHandle(h);
            }
        }
    } else {
        return;
    }
    if let Ok(exe) = std::env::current_exe() {
        let old = old_path(&exe);
        for _ in 0..10 {
            if !old.exists() || std::fs::remove_file(&old).is_ok() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(300));
        }
    }
}

/// Opens one of this repository's pages in the default browser.
pub fn open_page(url: &str) -> Result<(), String> {
    if !url.starts_with(PAGE_PREFIX) {
        return Err("只能打开猫猫藏藏的 GitHub 页面".into());
    }
    open_url(url)
}

/// Any web address in the default browser (the caller checks it is http(s)).
pub fn open_url(url: &str) -> Result<(), String> {
    use windows::core::HSTRING;
    use windows::Win32::UI::Shell::ShellExecuteW;
    use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
    let r = unsafe { ShellExecuteW(None, &HSTRING::from("open"), &HSTRING::from(url), None, None, SW_SHOWNORMAL) };
    if r.0 as isize > 32 { Ok(()) } else { Err("无法打开浏览器".into()) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_same_download_shares_readiness() {
        let release = Release::testing();
        let mut copy = release.clone();
        assert!(release.matches(&copy));
        assert!(release.set_stage(Stage::Fetching { done: 44 }));
        let data = serde_json::to_value(&copy).unwrap();
        assert_eq!(data["stage"]["kind"], "fetching");
        assert_eq!(data["stage"]["done"], 44);
        assert!(data.get("sums_url").is_none());
        copy.set_stage(Stage::Ready);
        assert_eq!(release.stage(), Stage::Ready);
        copy.asset_id += 1;
        assert!(!release.matches(&copy));
        assert_eq!(Release::testing().stage(), Stage::Available);
    }

    #[test]
    fn verify_requires_size_and_digest() {
        let hash = "a".repeat(64);
        assert!(verify(100, 100, &hash, &hash).is_ok());
        assert!(verify(99, 100, &hash, &hash).is_err());
        assert!(verify(100, 100, &"b".repeat(64), &hash).is_err());
        assert!(verify(0, 0, "", "").is_err());
        assert!(newer("3.4.10", "3.4.9"));
        assert!(newer("v2027.1.2", "3.4.32"));
        assert!(newer("2027.10.1", "v2027.9.30"));
        assert!(newer("2028.1.1", "2027.12.31"));
        assert!(!newer("2027.1.2", "v2027.1.2"));
        assert!(newer("3.4.12", "3.4.12-beta.1"));
        assert!(!newer("3.4.11", "3.4.12-beta.1"));
        assert!(!newer("3.4.9", "3.4.10"));
    }

    #[test]
    fn rollback_keeps_the_original_name_and_bytes() {
        let dir = std::env::temp_dir().join(format!("cathide-swap-{}",std::process::id()));
        std::fs::create_dir(&dir).unwrap();
        let exe = dir.join("猫猫藏藏.exe");
        let part = dir.join("new.part");
        std::fs::write(&exe, b"old").unwrap();
        assert!(replace_and_launch(&exe, &part, || panic!()).is_err());
        assert_eq!(std::fs::read(&exe).unwrap(), b"old");
        std::fs::write(&part, b"new").unwrap();
        assert!(replace_and_launch(&exe, &part, || Err("start failed".into())).is_err());
        assert_eq!(std::fs::read(&exe).unwrap(), b"old");
        replace_and_launch(&exe, &part, || Ok(())).unwrap();
        assert_eq!(std::fs::read(&exe).unwrap(), b"new");
        assert_eq!(std::fs::read(old_path(&exe)).unwrap(), b"old");
        std::fs::remove_dir_all(dir).unwrap();
    }
}
