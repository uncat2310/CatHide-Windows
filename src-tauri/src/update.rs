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
    let parts = |v: &str| v.trim_start_matches('v').split('.').map(|p| p.parse::<u64>().unwrap_or(0)).collect::<Vec<_>>();
    let (a, b) = (parts(a), parts(b));
    for i in 0..a.len().max(b.len()) {
        let (x, y) = (a.get(i).copied().unwrap_or(0), b.get(i).copied().unwrap_or(0));
        if x != y {
            return x > y;
        }
    }
    false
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

/// Where the running exe is, and whether its folder takes new files (Program Files does not).
pub fn exe_writable() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    let probe = exe.with_file_name(".cathide-update-probe");
    std::fs::write(&probe, b"").ok()?;
    let _ = std::fs::remove_file(probe);
    Some(exe)
}

/// Downloads the release's CatHide.exe next to this exe, checks size and SHA-256, then swaps it
/// in. `progress(done, total)` as bytes arrive. Afterwards the caller restarts (`restart`).
pub fn install(release: &Release, progress: impl Fn(u64, u64)) -> Result<(), String> {
    use sha2::{Digest, Sha256};
    use std::io::Write;
    use windows::core::HSTRING;
    use windows::Foundation::Uri;
    use windows::Storage::Streams::{Buffer, DataReader, InputStreamOptions};
    let exe = exe_writable().ok_or("NO_WRITE")?;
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

    let part = exe.with_file_name(".CatHide-update.part");
    let mut file = std::fs::File::create(&part).map_err(|_| "NO_WRITE".to_string())?;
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
    if let Err(e) = result {
        let _ = std::fs::remove_file(&part);
        return Err(e);
    }
    if done != total || digest != expected {
        let _ = std::fs::remove_file(&part);
        return Err("下载的文件校验失败（不完整或被改动），没有替换，请重试".into());
    }
    // Swap: the running exe can be renamed but not replaced.
    let old = old_path(&exe);
    let _ = std::fs::remove_file(&old);
    std::fs::rename(&exe, &old).map_err(|e| format!("无法替换旧版本：{e}"))?;
    if let Err(e) = std::fs::rename(&part, &exe) {
        let _ = std::fs::rename(&old, &exe);
        let _ = std::fs::remove_file(&part);
        return Err(format!("无法放入新版本：{e}"));
    }
    Ok(())
}

fn old_path(exe: &Path) -> PathBuf {
    let mut name = exe.file_name().unwrap_or_default().to_os_string();
    name.push(".old");
    exe.with_file_name(name)
}

/// Starts the (new) exe, which waits for this process to end before taking over.
pub fn restart(tray: bool) -> Result<(), String> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let mut cmd = std::process::Command::new(exe);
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
