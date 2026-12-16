//! 检查更新: asks GitHub for the latest CatHide-Windows release and, when it is newer, replaces
//! this exe in place. The new CatHide.exe is checked against the release's SHA256SUMS.txt before
//! it is used. Windows lets a running exe be renamed (not overwritten), so the old one moves
//! aside as `<name>.old`, the new one takes its name, and the app restarts into it; the next
//! start deletes the old file.
//!
//! Only api.github.com and github.com (plus GitHub's download host it redirects to) are
//! contacted, and nothing about the user is sent: a fixed User-Agent and the request itself.

use std::path::{Path, PathBuf};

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
    use windows::core::HSTRING;
    unsafe {
        let _ = windows::Win32::System::WinRT::RoInitialize(windows::Win32::System::WinRT::RO_INIT_MULTITHREADED);
    }
    let client = windows::Web::Http::HttpClient::new().map_err(net)?;
    let headers = client.DefaultRequestHeaders().map_err(net)?;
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
    let client = client()?;
    let json: serde_json::Value = serde_json::from_str(&get_text(&client, API)?).map_err(|_| "GitHub 返回的信息看不懂，请稍后再试".to_string())?;
    let tag = json["tag_name"].as_str().ok_or("没有找到已发布的版本")?;
    let assets = json["assets"].as_array().cloned().unwrap_or_default();
    let asset = |name: &str| assets.iter().find(|a| a["name"].as_str() == Some(name)).cloned();
    let exe = asset(EXE_ASSET).ok_or("这个版本没有 CatHide.exe")?;
    let sums = asset(SUMS_ASSET).ok_or("这个版本没有校验文件")?;
    let page = json["html_url"].as_str().unwrap_or_default().to_string();
    let url = |a: &serde_json::Value| a["browser_download_url"].as_str().unwrap_or_default().to_string();
    // Only this repository's own files.
    let ours = |u: &str| u.starts_with(PAGE_PREFIX);
    let (exe_url, sums_url) = (url(&exe), url(&sums));
    if !ours(&exe_url) || !ours(&sums_url) || !ours(&page) {
        return Err("更新地址不对，已停止".into());
    }
    Ok(Release {
        version: tag.trim_start_matches('v').to_string(),
        page,
        notes: json["body"].as_str().unwrap_or_default().to_string(),
        exe_url,
        exe_size: exe["size"].as_u64().unwrap_or(0),
        sums_url,
    })
}

/// A failed download or a cancelled restart must not leave a partial executable around.
struct Pending(PathBuf);

impl Drop for Pending {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

fn verify(done: u64, total: u64, actual: &str, expected: &str) -> Result<(), String> {
    if total == 0 || done != total || expected.len() != 64 || actual != expected {
        return Err("下载的文件校验失败（不完整或被改动），没有替换，请重试".into());
    }
    Ok(())
}

/// Only one update per process. Keep the path captured before the running file is renamed.
pub fn install(release: &Release, progress: impl Fn(u64, u64), ready: impl FnOnce() -> Result<bool, String>) -> Result<(), String> {
    static INSTALL: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _guard = INSTALL.try_lock().map_err(|_| "正在更新，请稍候")?;
    use sha2::{Digest, Sha256};
    use std::io::Write;
    use windows::core::HSTRING;
    use windows::Foundation::Uri;
    use windows::Storage::Streams::{Buffer, DataReader, InputStreamOptions};
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let client = client()?;
    let sums = get_text(&client, &release.sums_url)?;
    let expected = sums
        .lines()
        .find_map(|l| {
            let mut it = l.split_whitespace();
            let (hash, name) = (it.next()?, it.next()?);
            (name.trim_start_matches('*') == EXE_ASSET).then(|| hash.to_ascii_lowercase())
        })
        .ok_or("校验文件里没有 CatHide.exe")?;

    let part = exe.with_file_name(format!(".CatHide-{}.part", std::process::id()));
    let file = std::fs::File::create_new(&part).map_err(|_| "NO_WRITE")?;
    let part = Pending(part);
    let mut file = file;
    let mut hash = Sha256::new();
    let total = release.exe_size;
    let (mut done, mut reported) = (0u64, 0u64);
    let input = client.GetInputStreamAsync(&Uri::CreateUri(&HSTRING::from(release.exe_url.as_str())).map_err(net)?).map_err(net)?.join().map_err(net)?;
    let result = (|| {
        loop {
            let buf = Buffer::Create(1 << 18).map_err(net)?;
            let got = input.ReadAsync(&buf, 1 << 18, InputStreamOptions::Partial).map_err(net)?.join().map_err(net)?;
            let n = got.Length().map_err(net)?;
            if n == 0 {
                break;
            }
            let mut bytes = vec![0u8; n as usize];
            DataReader::FromBuffer(&got).map_err(net)?.ReadBytes(&mut bytes).map_err(net)?;
            file.write_all(&bytes).map_err(|e| e.to_string())?;
            hash.update(&bytes);
            done += n as u64;
            if done > total {
                break; // more than the release says: fails the check below
            }
            if done >= reported + (1 << 19) || done == total {
                reported = done;
                progress(done.min(total), total);
            }
        }
        Ok::<(), String>(())
    })();
    drop(file);
    let digest: String = hash.finalize().iter().map(|b| format!("{b:02x}")).collect();
    result?;
    verify(done, total, &digest, &expected)?;
    let tray = ready()?;
    replace_and_launch(&exe, &part.0, || restart(&exe, tray))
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
    fn verify_requires_size_and_digest() {
        let hash = "a".repeat(64);
        assert!(verify(100, 100, &hash, &hash).is_ok());
        assert!(verify(99, 100, &hash, &hash).is_err());
        assert!(verify(100, 100, &"b".repeat(64), &hash).is_err());
        assert!(verify(0, 0, "", "").is_err());
        assert!(newer("3.4.10", "3.4.9"));
        assert!(newer("3.4.12", "3.4.12-beta.1"));
        assert!(!newer("3.4.11", "3.4.12-beta.1"));
        assert!(!newer("3.4.9", "3.4.10"));
    }

    #[test]
    fn rollback_keeps_the_original_name_and_bytes() {
        let dir = std::env::temp_dir().join(format!("cathide-swap-{}",std::process::id()));
        std::fs::create_dir(&dir).unwrap();
        let exe = dir.join("猫猫藏藏.exe");
        let part = Pending(dir.join("new.part"));
        std::fs::write(&exe, b"old").unwrap();
        assert!(replace_and_launch(&exe, &part.0, || panic!()).is_err());
        assert_eq!(std::fs::read(&exe).unwrap(), b"old");
        std::fs::write(&part.0, b"new").unwrap();
        assert!(replace_and_launch(&exe, &part.0, || Err("start failed".into())).is_err());
        assert_eq!(std::fs::read(&exe).unwrap(), b"old");
        replace_and_launch(&exe, &part.0, || Ok(())).unwrap();
        assert_eq!(std::fs::read(&exe).unwrap(), b"new");
        assert_eq!(std::fs::read(old_path(&exe)).unwrap(), b"old");
        std::fs::remove_dir_all(dir).unwrap();
    }
}
