//! Keep a resumable, non-executable file next to the program for the final rename.
use super::{client, get_text, net, verify, Release, EXE_ASSET};
use sha2::{Digest, Sha256};
use std::fs::{self, File, OpenOptions};
use std::io::{Read, Write};
use std::os::windows::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard};
use windows::core::HSTRING;
use windows::Foundation::Uri;
use windows::Storage::Streams::{Buffer, DataReader, InputStreamOptions};
use windows::Web::Http::{HttpClient, HttpCompletionOption};

static INSTALL: Mutex<()> = Mutex::new(());
const INVALID: &str = "更新文件与发布信息不符，请重新检查更新";
const CHUNK: usize = 256 * 1024;

pub struct Package {
    _lock: MutexGuard<'static, ()>,
    _verified: File,
    exe: PathBuf,
    part: PathBuf,
}

impl Package {
    pub fn install(self, tray: bool) -> Result<(), String> {
        super::replace_and_launch(&self.exe, &self.part, || super::restart(&self.exe, tray))
    }
}

fn digest_ok(s: &str) -> bool {
    s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit())
}

fn checksum(sums: &str) -> Result<String, String> {
    sums.lines()
        .find_map(|line| {
            let mut fields = line.split_whitespace();
            let hash = fields.next()?;
            (fields.next()?.trim_start_matches('*') == EXE_ASSET && digest_ok(hash))
                .then(|| hash.to_ascii_lowercase())
        })
        .ok_or_else(|| "校验文件里没有有效的 CatHide.exe 摘要".into())
}

fn prefix(exe: &Path) -> String {
    let hash = Sha256::digest(exe.file_name().unwrap_or_default().as_encoded_bytes());
    format!(
        ".CatHide-{:x}-",
        u64::from_le_bytes(hash[..8].try_into().unwrap())
    )
}

fn partials(exe: &Path) -> impl Iterator<Item = PathBuf> {
    let prefix = prefix(exe);
    exe.parent()
        .and_then(|p| fs::read_dir(p).ok())
        .into_iter()
        .flatten()
        .filter_map(Result::ok)
        .filter(move |entry| {
            entry
                .file_name()
                .to_str()
                .and_then(|s| s.strip_prefix(&prefix)?.strip_suffix(".part"))
                .is_some_and(digest_ok)
        })
        .map(|e| e.path())
}

pub fn has_pending() -> bool {
    std::env::current_exe().is_ok_and(|exe| partials(&exe).next().is_some())
}

fn offset(status: i32, range: &str, start: u64, total: u64) -> Result<u64, String> {
    match status {
        200 => Ok(0), // A server may ignore Range. Never append the full response.
        206 if start < total
            && range.eq_ignore_ascii_case(&format!("bytes {start}-{}/{total}", total - 1)) =>
        {
            Ok(start)
        }
        206 | 416 => Err(INVALID.into()),
        _ => Err(format!("下载更新失败（HTTP {status}）")),
    }
}

// Check the same handle we will use. In particular, never append to another
// file through a hard link or a reparse point in a writable download folder.
fn cached_file(part: &Path, length: u64, append: bool) -> Result<File, String> {
    use std::os::windows::io::AsRawHandle;
    use windows::Win32::Foundation::HANDLE;
    use windows::Win32::Storage::FileSystem::{
        GetFileInformationByHandle, BY_HANDLE_FILE_INFORMATION, FILE_ATTRIBUTE_REPARSE_POINT,
        FILE_FLAG_OPEN_REPARSE_POINT, FILE_SHARE_DELETE, FILE_SHARE_READ,
    };
    let file = OpenOptions::new()
        .read(true)
        .append(append)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT.0)
        .share_mode(if append {
            0
        } else {
            (FILE_SHARE_READ | FILE_SHARE_DELETE).0
        })
        .open(part)
        .map_err(|_| "NO_WRITE")?;
    let mut info = BY_HANDLE_FILE_INFORMATION::default();
    unsafe { GetFileInformationByHandle(HANDLE(file.as_raw_handle()), &mut info) }
        .map_err(|_| "NO_WRITE")?;
    if info.nNumberOfLinks != 1
        || info.dwFileAttributes & FILE_ATTRIBUTE_REPARSE_POINT.0 != 0
        || ((u64::from(info.nFileSizeHigh) << 32) | u64::from(info.nFileSizeLow)) != length
    {
        return Err(INVALID.into());
    }
    Ok(file)
}

fn transfer(
    client: &HttpClient,
    release: &Release,
    part: &Path,
    start: u64,
    progress: &impl Fn(u64, u64) -> bool,
) -> Result<(), String> {
    let total = release.exe_size;
    let uri = Uri::CreateUri(&HSTRING::from(&release.exe_url)).map_err(net)?;
    if start > 0 {
        let added = client
            .DefaultRequestHeaders()
            .map_err(net)?
            .TryAppendWithoutValidation(
                &HSTRING::from("Range"),
                &HSTRING::from(format!("bytes={start}-")),
            )
            .map_err(net)?;
        if !added {
            return Err(INVALID.into());
        }
    }
    let response = client
        .GetWithOptionAsync(&uri, HttpCompletionOption::ResponseHeadersRead)
        .map_err(net)?
        .join()
        .map_err(net)?;
    let status = response.StatusCode().map_err(net)?.0;
    let content = response.Content().map_err(net)?;
    let range = content
        .Headers()
        .and_then(|h| h.Lookup(&HSTRING::from("Content-Range")))
        .unwrap_or_default();
    let mut done = offset(status, &range.to_string(), start, total)?;
    let input = content
        .ReadAsInputStreamAsync()
        .map_err(net)?
        .join()
        .map_err(net)?;
    let mut file = if done == 0 {
        if part.exists() {
            fs::remove_file(part).map_err(|_| "NO_WRITE")?;
        }
        File::create_new(part).map_err(|_| "NO_WRITE")?
    } else {
        cached_file(part, done, true)?
    };
    if !progress(done, total) { return Err("更新已暂停".into()); }
    let mut reported = done;
    let mut bytes = vec![0; CHUNK];
    let buf = Buffer::Create(CHUNK as u32).map_err(net)?;
    loop {
        let got = input
            .ReadAsync(&buf, CHUNK as u32, InputStreamOptions::Partial)
            .map_err(net)?
            .join()
            .map_err(net)?;
        let n = got.Length().map_err(net)? as usize;
        if n == 0 {
            break;
        }
        if n as u64 > total - done {
            return Err(INVALID.into());
        }
        DataReader::FromBuffer(&got)
            .map_err(net)?
            .ReadBytes(&mut bytes[..n])
            .map_err(net)?;
        file.write_all(&bytes[..n]).map_err(|e| e.to_string())?;
        done += n as u64;
        if done - reported >= 2 * CHUNK as u64 || done == total {
            reported = done;
            if !progress(done, total) { return Err("更新已暂停".into()); }
        }
    }
    if done != total {
        return Err("更新下载中断，请重试".into());
    }
    Ok(())
}

// Check the PE resource before relaunch. A valid checksum for a mislabeled
// build must not put the updater into a reinstall loop.
fn file_version(path: &Path) -> Option<[u16; 4]> {
    use windows::core::w;
    use windows::Win32::Storage::FileSystem::{
        GetFileVersionInfoSizeW, GetFileVersionInfoW, VerQueryValueW, VS_FIXEDFILEINFO,
    };
    let path = HSTRING::from(path.as_os_str());
    let size = unsafe { GetFileVersionInfoSizeW(&path, None) };
    if !(1..=1_048_576).contains(&size) {
        return None;
    }
    let mut data = vec![0u8; size as usize];
    let mut ptr = std::ptr::null_mut();
    let mut len = 0;
    // The root value is a fixed-size record inside the buffer owned by data.
    let info = unsafe {
        GetFileVersionInfoW(&path, None, size, data.as_mut_ptr().cast()).ok()?;
        if !VerQueryValueW(data.as_ptr().cast(), w!("\\"), &mut ptr, &mut len).as_bool()
            || ptr.is_null() || (len as usize) < size_of::<VS_FIXEDFILEINFO>()
        {
            return None;
        }
        ptr.cast::<VS_FIXEDFILEINFO>().read_unaligned()
    };
    let (hi, lo) = (info.dwFileVersionMS, info.dwFileVersionLS);
    (info.dwSignature == 0xfeef04bd).then_some([(hi >> 16) as u16, hi as u16, (lo >> 16) as u16, lo as u16])
}

// Re-read the complete file (including the cached prefix) on every install attempt.
// Allow renaming but deny other writers until the new process has started.
fn verified_file(part: &Path, total: u64, expected: &str) -> Result<File, String> {
    let mut file = cached_file(part, total, false)?;
    let mut read = 0;
    let mut hash = Sha256::new();
    let mut buf = vec![0; CHUNK];
    loop {
        let n = file.read(&mut buf).map_err(|e| e.to_string())?;
        if n == 0 {
            break;
        }
        read += n as u64;
        hash.update(&buf[..n]);
    }
    verify(read, total, &format!("{:x}", hash.finalize()), expected)
        .map_err(|_| INVALID.to_owned())?;
    Ok(file)
}

pub fn prepare(release: &Release, progress: impl Fn(u64, u64) -> bool) -> Result<Package, String> {
    let lock = INSTALL.try_lock().map_err(|_| "正在更新，请稍候")?;
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let total = release.exe_size;
    if total == 0 {
        return Err(INVALID.into());
    }
    // This value comes only from the release's checksum URL, never from a local filename.
    if release.checksum.get().is_none() {
        let sum = checksum(&get_text(&client()?, &release.sums_url)?)?;
        let _ = release.checksum.set(sum);
    }
    let expected = release.checksum.get().unwrap();
    let part = exe.with_file_name(format!("{}{expected}.part", prefix(&exe)));
    for stale in partials(&exe).filter(|p| p != &part) {
        let _ = fs::remove_file(stale);
    }
    let mut start = fs::symlink_metadata(&part).map(|m| m.len()).unwrap_or(0);
    if start > total {
        start = 0;
    }
    let result: Result<File, String> = (|| {
        if start < total {
            transfer(&client()?, release, &part, start, &progress)?;
        }
        let file = verified_file(&part, total, expected)?;
        let target = super::release_number(&release.version).ok_or(INVALID)?;
        if file_version(&part) != Some(target) {
            return Err(INVALID.into());
        }
        Ok(file)
    })();
    if matches!(&result, Err(e) if e == INVALID) {
        let _ = fs::remove_file(&part);
    }
    let verified = result?;
    if !progress(total, total) { return Err("更新已暂停".into()); }
    Ok(Package {
        _lock: lock,
        _verified: verified,
        exe,
        part,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn range_must_match_cached_prefix_and_file_size() {
        assert_eq!(offset(206, "bytes 4-9/10", 4, 10).unwrap(), 4);
        assert_eq!(offset(200, "", 4, 10).unwrap(), 0);
        for range in [
            "",
            "bytes 0-9/10",
            "bytes 4-8/10",
            "bytes 4-9/11",
            "bytes 4-9/*",
        ] {
            assert!(offset(206, range, 4, 10).is_err());
        }
        assert_eq!(offset(416, "", 4, 10).unwrap_err(), INVALID);
        assert_ne!(offset(503, "", 4, 10).unwrap_err(), INVALID);
    }

    #[test]
    fn only_valid_executable_checksum_is_accepted() {
        let hash = "AB".repeat(32);
        assert_eq!(
            checksum(&format!("bad other.zip\n{hash} *CatHide.exe")).unwrap(),
            hash.to_ascii_lowercase()
        );
        for sum in ["../other", "zz", "", &"g".repeat(64)] {
            assert!(checksum(&format!("{sum} CatHide.exe")).is_err());
        }
        assert!(checksum(&format!("{hash} Other.exe")).is_err());
    }

    #[test]
    fn resume_does_not_write_through_links() {
        let dir = std::env::temp_dir().join(format!("cathide-links-{}", std::process::id()));
        fs::create_dir(&dir).unwrap();
        let source = dir.join("source");
        let part = dir.join("cache.part");
        fs::write(&source, b"content").unwrap();
        fs::hard_link(&source, &part).unwrap();
        assert!(cached_file(&part, 7, true).is_err());
        assert!(cached_file(&part, 7, false).is_err());
        fs::remove_file(&part).unwrap();
        assert_eq!(fs::read(&source).unwrap(), b"content");
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn reusable_package_is_checked_before_each_swap() {
        let dir = std::env::temp_dir().join(format!("cathide-stage-{}", std::process::id()));
        fs::create_dir(&dir).unwrap();
        let exe = dir.join("猫猫藏藏.exe");
        let other = dir.join("Other.exe");
        let hash = format!("{:x}", Sha256::digest(b"abcdef"));
        let part = exe.with_file_name(format!("{}{hash}.part", prefix(&exe)));
        fs::write(&exe, b"old").unwrap();
        fs::write(&part, b"abcdef").unwrap();
        assert_eq!(partials(&exe).next().unwrap(), part);
        assert!(partials(&other).next().is_none());
        assert!(verified_file(&part, 7, &hash).is_err());
        drop(verified_file(&part, 6, &hash).unwrap());
        fs::write(&part, b"abcdeg").unwrap();
        assert!(verified_file(&part, 6, &hash).is_err());
        fs::write(&part, b"abcdef").unwrap();
        let verified = verified_file(&part, 6, &hash).unwrap();
        assert!(OpenOptions::new().write(true).open(&part).is_err());
        super::super::replace_and_launch(&exe, &part, || Err("test".into())).unwrap_err();
        assert_eq!(fs::read(&exe).unwrap(), b"old");
        super::super::replace_and_launch(&exe, &part, || Ok(())).unwrap();
        assert_eq!(fs::read(&exe).unwrap(), b"abcdef");
        drop(verified);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn retries_back_off_then_reset() {
        let mut retry = super::super::Backoff::default();
        for expected in [5, 15, 30, 60, 120, 300, 300] {
            assert_eq!(retry.next_delay(), expected);
            assert!(retry.waiting());
        }
        retry.reset();
        assert!(!retry.waiting());
        assert_eq!(retry.next_delay(), 5);
    }
}
