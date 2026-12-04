//! 「在管理员窗口里也能用快捷键」: while a window that runs as administrator (Task Manager,
//! an elevated installer or console…) is in front, Windows does not hand a hotkey with no Ctrl /
//! Alt / Win (F1, Shift+F1…) to a normal program, so it can't be used to snoop on what is typed
//! there. CatHide itself stays a normal program (dragging files in from Explorer keeps working);
//! a small copy of it started as administrator only holds the hotkeys and passes each press on.
//!
//! The helper is `cathide.exe --hotkey-helper`, started through a scheduled task that runs with
//! the highest privileges: creating the task asks for administrator rights once, starting it
//! later does not. The helper only serves a CatHide started from the same exe file, and quits a
//! little after that CatHide does.

use windows::core::{w, HSTRING, PCWSTR, PWSTR};
use windows::Win32::Foundation::{CloseHandle, GetLastError, ERROR_ALREADY_EXISTS, ERROR_CANCELLED, HANDLE, HWND, LPARAM, LRESULT, WAIT_OBJECT_0, WPARAM};
use windows::Win32::System::Threading::{CreateMutexW, GetExitCodeProcess, OpenProcess, QueryFullProcessImageNameW, WaitForSingleObject, INFINITE, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SYNCHRONIZE};
use windows::Win32::UI::Input::KeyboardAndMouse::{RegisterHotKey, UnregisterHotKey, HOT_KEY_MODIFIERS, MOD_NOREPEAT};
use windows::Win32::UI::Shell::{ShellExecuteExW, SEE_MASK_NOASYNC, SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW};
use windows::Win32::UI::WindowsAndMessaging::*;

/// The scheduled task that starts the helper.
pub const TASK: &str = "CatHide Hotkeys";
/// Command-line switch: run as the helper instead of the app.
pub const ARG: &str = "--hotkey-helper";
/// CatHide's message-only window on its hotkey thread, where the helper sends what it gets.
pub const SINK_CLASS: PCWSTR = w!("CatHideHotkeySink");
const HELPER_CLASS: PCWSTR = w!("CatHideHotkeyHelper");

/// Helper → CatHide: the helper is up (`lParam`: its window).
pub const WM_HELPER_READY: u32 = WM_APP + 20;
/// Helper → CatHide: hotkey `wParam` (1 screenshot, 2 划词翻译) was pressed.
pub const WM_HELPER_HOTKEY: u32 = WM_APP + 21;
/// Helper → CatHide: hotkey `wParam` is registered (`lParam` 1) or not (0).
pub const WM_HELPER_REG: u32 = WM_APP + 22;
/// CatHide → helper: hotkey `wParam` is now `lParam` (`pack`); vk 0 = none.
pub const WM_HELPER_SET: u32 = WM_APP + 30;
/// CatHide → helper: stop.
pub const WM_HELPER_QUIT: u32 = WM_APP + 31;

/// Modifier bits and virtual key in one message parameter.
pub fn pack(mods: u32, vk: u32) -> u32 {
    (mods & 0xffff) << 16 | (vk & 0xffff)
}

fn unpack(v: u32) -> (u32, u32) {
    (v >> 16, v & 0xffff)
}

/// The exe file a process runs, lower-case, for comparing.
pub fn exe_of(pid: u32) -> Option<String> {
    unsafe {
        let p = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let mut buf = [0u16; 1024];
        let mut n = buf.len() as u32;
        let ok = QueryFullProcessImageNameW(p, PROCESS_NAME_WIN32, PWSTR(buf.as_mut_ptr()), &mut n).is_ok();
        let _ = CloseHandle(p);
        ok.then(|| String::from_utf16_lossy(&buf[..n as usize]).to_lowercase())
    }
}

pub fn own_exe() -> Option<String> {
    std::env::current_exe().ok().map(|p| p.to_string_lossy().to_lowercase())
}

/// Whether `hwnd` belongs to a process running this same exe file.
pub fn same_exe(hwnd: HWND) -> bool {
    let mut pid = 0;
    unsafe { GetWindowThreadProcessId(hwnd, Some(&mut pid)) };
    pid != 0 && exe_of(pid).is_some_and(|e| Some(e) == own_exe())
}

/// This process's account as DOMAIN\name (from its token; %USERDOMAIN% can be wrong).
pub fn current_user() -> Option<String> {
    use windows::Win32::Security::{GetTokenInformation, LookupAccountSidW, TokenUser, SID_NAME_USE, TOKEN_QUERY, TOKEN_USER};
    use windows::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};
    unsafe {
        let mut token = HANDLE::default();
        OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token).ok()?;
        let mut buf = vec![0u8; 256];
        let mut n = 0;
        let ok = GetTokenInformation(token, TokenUser, Some(buf.as_mut_ptr() as *mut _), buf.len() as u32, &mut n).is_ok();
        let _ = CloseHandle(token);
        if !ok {
            return None;
        }
        let sid = (*(buf.as_ptr() as *const TOKEN_USER)).User.Sid;
        let (mut name, mut domain) = ([0u16; 256], [0u16; 256]);
        let (mut nn, mut dn) = (name.len() as u32, domain.len() as u32);
        let mut kind = SID_NAME_USE::default();
        LookupAccountSidW(PCWSTR::null(), sid, Some(PWSTR(name.as_mut_ptr())), &mut nn, Some(PWSTR(domain.as_mut_ptr())), &mut dn, &mut kind).ok()?;
        Some(format!("{}\\{}", String::from_utf16_lossy(&domain[..dn as usize]), String::from_utf16_lossy(&name[..nn as usize])))
    }
}

fn xml_escape(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

/// The scheduled task: runs the helper with the user's highest rights, only on demand.
fn task_xml(exe: &str, user: &str) -> String {
    format!(
        r#"<?xml version="1.0" encoding="UTF-16"?>
<Task version="1.2" xmlns="http://schemas.microsoft.com/windows/2004/02/mit/task">
  <RegistrationInfo><Description>猫猫藏藏：在以管理员身份运行的窗口里也能用截图 / 录屏快捷键。猫猫藏藏打开时由它启动，退出后自动结束。</Description></RegistrationInfo>
  <Principals><Principal id="Author"><UserId>{}</UserId><LogonType>InteractiveToken</LogonType><RunLevel>HighestAvailable</RunLevel></Principal></Principals>
  <Settings>
    <MultipleInstancesPolicy>IgnoreNew</MultipleInstancesPolicy>
    <DisallowStartIfOnBatteries>false</DisallowStartIfOnBatteries>
    <StopIfGoingOnBatteries>false</StopIfGoingOnBatteries>
    <AllowHardTerminate>true</AllowHardTerminate>
    <AllowStartOnDemand>true</AllowStartOnDemand>
    <Enabled>true</Enabled>
    <ExecutionTimeLimit>PT0S</ExecutionTimeLimit>
    <Priority>4</Priority>
  </Settings>
  <Actions Context="Author"><Exec><Command>{}</Command><Arguments>{ARG}</Arguments></Exec></Actions>
</Task>
"#,
        xml_escape(user),
        xml_escape(exe)
    )
}

/// Creates (or updates) the scheduled task, asking for administrator rights. Blocks until the
/// user has answered. `owner`: the window the prompt belongs to.
pub fn install(owner: Option<HWND>) -> Result<(), String> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let user = current_user().ok_or("读不到当前用户名")?;
    let xml = task_xml(&exe.to_string_lossy(), &user);
    let file = std::env::temp_dir().join("cathide-hotkeys-task.xml");
    let bytes: Vec<u8> = [0xFEFFu16].into_iter().chain(xml.encode_utf16()).flat_map(|u| u.to_le_bytes()).collect();
    std::fs::write(&file, bytes).map_err(|e| e.to_string())?;
    let params = HSTRING::from(format!("/create /f /tn \"{TASK}\" /xml \"{}\"", file.display()));
    let mut info = SHELLEXECUTEINFOW {
        cbSize: std::mem::size_of::<SHELLEXECUTEINFOW>() as u32,
        fMask: SEE_MASK_NOCLOSEPROCESS | SEE_MASK_NOASYNC,
        hwnd: owner.unwrap_or_default(),
        lpVerb: w!("runas"),
        lpFile: w!("schtasks.exe"),
        lpParameters: PCWSTR(params.as_ptr()),
        nShow: SW_HIDE.0,
        ..Default::default()
    };
    let result = unsafe { ShellExecuteExW(&mut info) };
    let outcome = match result {
        Err(e) if e.code() == ERROR_CANCELLED.to_hresult() => Err("没有获得管理员授权，未开启。".to_string()),
        Err(e) => Err(e.message()),
        Ok(()) if info.hProcess.is_invalid() => Err("没能创建计划任务。".into()),
        Ok(()) => unsafe {
            let _ = WaitForSingleObject(info.hProcess, 30_000);
            let mut code = 1;
            let _ = GetExitCodeProcess(info.hProcess, &mut code);
            let _ = CloseHandle(info.hProcess);
            if code == 0 { Ok(()) } else { Err(format!("没能创建计划任务（错误 {code}）。")) }
        },
    };
    let _ = std::fs::remove_file(&file);
    outcome
}

/// Starts the helper through the task (no prompt). Does nothing when it is already running.
pub fn launch() -> bool {
    use std::os::windows::process::CommandExt;
    std::process::Command::new("schtasks.exe")
        .args(["/run", "/tn", TASK])
        .creation_flags(0x0800_0000) // CREATE_NO_WINDOW
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .is_ok_and(|s| s.success())
}

/// Window procedure of the message-only windows (theirs and CatHide's): nothing of its own.
pub unsafe extern "system" fn plain_proc(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    DefWindowProcW(h, m, w, l)
}

// ---- the helper process ----

/// CatHide's sink window, from a process running the same exe as this helper.
unsafe fn find_sink() -> Option<(HWND, u32)> {
    let mut after: Option<HWND> = None;
    while let Ok(h) = FindWindowExW(Some(HWND_MESSAGE), after, SINK_CLASS, PCWSTR::null()) {
        if h.is_invalid() {
            break;
        }
        let mut pid = 0;
        GetWindowThreadProcessId(h, Some(&mut pid));
        if same_exe(h) {
            return Some((h, pid));
        }
        after = Some(h);
    }
    None
}

/// Waits up to `secs` for CatHide's sink window.
unsafe fn wait_for_sink(secs: u64) -> Option<(HWND, u32)> {
    let end = std::time::Instant::now() + std::time::Duration::from_secs(secs);
    loop {
        if let Some(s) = find_sink() {
            return Some(s);
        }
        if std::time::Instant::now() > end {
            return None;
        }
        std::thread::sleep(std::time::Duration::from_millis(250));
    }
}

/// The helper's whole life: hold the hotkeys CatHide asks for and pass presses on to it.
pub fn helper_main() {
    unsafe {
        let _one = match CreateMutexW(None, false, w!("Local\\CatHideHotkeyHelper")) {
            Ok(m) if GetLastError() != ERROR_ALREADY_EXISTS => m,
            _ => return,
        };
        let Ok(instance) = windows::Win32::System::LibraryLoader::GetModuleHandleW(None) else { return };
        let class = WNDCLASSEXW { cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32, lpfnWndProc: Some(plain_proc), hInstance: instance.into(), lpszClassName: HELPER_CLASS, ..Default::default() };
        RegisterClassExW(&class);
        let Ok(me) = CreateWindowExW(WINDOW_EX_STYLE(0), HELPER_CLASS, PCWSTR::null(), WINDOW_STYLE(0), 0, 0, 0, 0, Some(HWND_MESSAGE), None, Some(instance.into()), None) else { return };
        // CatHide runs as a normal program: let its two kinds of message through to this window.
        for m in [WM_HELPER_SET, WM_HELPER_QUIT] {
            let _ = ChangeWindowMessageFilterEx(me, m, MSGFLT_ALLOW, None);
        }
        // Waits longer the first time (the task is just starting); after CatHide quits, only
        // long enough for an update's restart.
        let mut wait = 30;
        'serve: while let Some((sink, pid)) = wait_for_sink(wait) {
            wait = 15;
            let Ok(process) = OpenProcess(PROCESS_SYNCHRONIZE, false, pid) else { break };
            let _ = PostMessageW(Some(sink), WM_HELPER_READY, WPARAM(0), LPARAM(me.0 as isize));
            let mut quit = false;
            loop {
                let handles: [HANDLE; 1] = [process];
                let r = MsgWaitForMultipleObjects(Some(&handles), false, INFINITE, QS_ALLINPUT);
                if r == WAIT_OBJECT_0 {
                    break; // CatHide quit
                }
                let mut msg = MSG::default();
                while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                    match msg.message {
                        WM_HOTKEY => {
                            // This process got the key press, so it may let CatHide come to the front.
                            let _ = AllowSetForegroundWindow(pid);
                            let _ = PostMessageW(Some(sink), WM_HELPER_HOTKEY, msg.wParam, LPARAM(0));
                        }
                        WM_HELPER_SET if msg.hwnd == me && matches!(msg.wParam.0, 1 | 2) => {
                            let id = msg.wParam.0 as i32;
                            let (mods, vk) = unpack(msg.lParam.0 as u32);
                            let _ = UnregisterHotKey(None, id);
                            let ok = vk != 0 && RegisterHotKey(None, id, HOT_KEY_MODIFIERS(mods) | MOD_NOREPEAT, vk).is_ok();
                            let _ = PostMessageW(Some(sink), WM_HELPER_REG, msg.wParam, LPARAM(ok as isize));
                        }
                        WM_HELPER_QUIT if msg.hwnd == me => quit = true,
                        _ => {
                            let _ = TranslateMessage(&msg);
                            DispatchMessageW(&msg);
                        }
                    }
                }
                if quit {
                    break;
                }
            }
            let _ = UnregisterHotKey(None, 1);
            let _ = UnregisterHotKey(None, 2);
            let _ = CloseHandle(process);
            if quit {
                break 'serve;
            }
        }
        let _ = DestroyWindow(me);
    }
}

#[cfg(test)]
mod tests {
    /// Writes the task definition where the Windows test can check it with schtasks.
    #[test]
    fn task_definition() {
        let xml = super::task_xml(r"C:\A & B\cathide.exe", "PC\\user");
        assert!(xml.contains("<Command>C:\\A &amp; B\\cathide.exe</Command>"));
        if let Ok(dir) = std::env::var("CATHIDE_TASK_XML") {
            let exe = std::env::var("CATHIDE_TASK_EXE").unwrap();
            let user = super::current_user().unwrap();
            println!("user: {user}");
            let bytes: Vec<u8> = [0xFEFFu16].into_iter().chain(super::task_xml(&exe, &user).encode_utf16()).flat_map(|u| u.to_le_bytes()).collect();
            std::fs::write(std::path::Path::new(&dir).join("task.xml"), bytes).unwrap();
        }
    }
}
