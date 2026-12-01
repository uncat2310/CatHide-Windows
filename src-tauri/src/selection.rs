//! 划词翻译: the text selected in whatever app is in front. First through UI Automation (browsers,
//! Word, Notepad… report their selection without touching the clipboard); otherwise the app is
//! sent Ctrl+C and the clipboard is put back as it was afterwards.

use std::time::{Duration, Instant};
use windows::Win32::Foundation::{HANDLE, HGLOBAL};
use windows::Win32::System::DataExchange::*;
use windows::Win32::System::Memory::{GlobalAlloc, GlobalLock, GlobalSize, GlobalUnlock, GMEM_MOVEABLE};
use windows::Win32::UI::Input::KeyboardAndMouse::*;

const CF_UNICODETEXT: u32 = 13;

/// The selected text, if any. Call right after the hotkey: waits for its keys to be let go.
pub fn selected_text() -> Option<String> {
    if let Some(t) = by_automation().filter(|t| !t.trim().is_empty()) {
        return Some(t);
    }
    by_copy()
}

/// UI Automation's text selection of the focused element, on a thread of its own with a time
/// limit (a hung app must not hang us).
fn by_automation() -> Option<String> {
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let _ = tx.send(unsafe { automation_selection() });
    });
    rx.recv_timeout(Duration::from_millis(700)).ok().flatten()
}

unsafe fn automation_selection() -> Option<String> {
    use windows::Win32::System::Com::{CoCreateInstance, CoInitializeEx, CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED};
    use windows::Win32::UI::Accessibility::{CUIAutomation, IUIAutomation, IUIAutomationTextPattern, UIA_TextPatternId};
    let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
    let uia: IUIAutomation = CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER).ok()?;
    let focused = uia.GetFocusedElement().ok()?;
    let pattern: IUIAutomationTextPattern = focused.GetCurrentPatternAs(UIA_TextPatternId).ok()?;
    let ranges = pattern.GetSelection().ok()?;
    let mut out = String::new();
    for i in 0..ranges.Length().ok()? {
        let text = ranges.GetElement(i).ok()?.GetText(-1).ok()?.to_string();
        if !out.is_empty() && !text.is_empty() {
            out.push('\n');
        }
        out.push_str(&text);
    }
    Some(out)
}

/// Waits (up to a second) until no modifier is held: Ctrl+C sent while Alt is still down from the
/// hotkey would be Ctrl+Alt+C.
fn wait_for_keys_up() {
    let start = Instant::now();
    let held = || [VK_MENU, VK_CONTROL, VK_SHIFT, VK_LWIN, VK_RWIN].iter().any(|k| unsafe { GetAsyncKeyState(k.0 as i32) } as u16 & 0x8000 != 0);
    while held() && start.elapsed() < Duration::from_secs(1) {
        std::thread::sleep(Duration::from_millis(15));
    }
}

fn open_clipboard() -> bool {
    for _ in 0..20 {
        if unsafe { OpenClipboard(None) }.is_ok() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    false
}

/// Everything on the clipboard that is plain memory (text, HTML, pictures as DIB, files…).
fn save_clipboard() -> Vec<(u32, Vec<u8>)> {
    let mut saved = Vec::new();
    if !open_clipboard() {
        return saved;
    }
    unsafe {
        let mut format = EnumClipboardFormats(0);
        while format != 0 {
            // GDI handles (bitmaps, metafiles, palettes) aren't memory; Windows makes them again
            // from the DIB / text that is.
            if ![2u32, 3, 9, 14, 0x82, 0x83, 0x8E].contains(&format) {
                if let Ok(h) = GetClipboardData(format) {
                    let g = HGLOBAL(h.0);
                    let size = GlobalSize(g);
                    let p = GlobalLock(g);
                    if !p.is_null() && size > 0 {
                        saved.push((format, std::slice::from_raw_parts(p as *const u8, size).to_vec()));
                    }
                    if !p.is_null() {
                        let _ = GlobalUnlock(g);
                    }
                }
            }
            format = EnumClipboardFormats(format);
        }
        let _ = CloseClipboard();
    }
    saved
}

fn restore_clipboard(saved: &[(u32, Vec<u8>)]) {
    if !open_clipboard() {
        return;
    }
    unsafe {
        let _ = EmptyClipboard();
        for (format, bytes) in saved {
            let Ok(g) = GlobalAlloc(GMEM_MOVEABLE, bytes.len()) else { continue };
            let p = GlobalLock(g);
            if p.is_null() {
                continue;
            }
            std::ptr::copy_nonoverlapping(bytes.as_ptr(), p as *mut u8, bytes.len());
            let _ = GlobalUnlock(g);
            let _ = SetClipboardData(*format, Some(HANDLE(g.0)));
        }
        let _ = CloseClipboard();
    }
}

fn clipboard_text() -> Option<String> {
    if !open_clipboard() {
        return None;
    }
    let text = unsafe {
        GetClipboardData(CF_UNICODETEXT).ok().and_then(|h| {
            let g = HGLOBAL(h.0);
            let p = GlobalLock(g) as *const u16;
            if p.is_null() {
                return None;
            }
            let mut n = 0usize;
            while *p.add(n) != 0 {
                n += 1;
            }
            let s = String::from_utf16_lossy(std::slice::from_raw_parts(p, n));
            let _ = GlobalUnlock(g);
            Some(s)
        })
    };
    unsafe {
        let _ = CloseClipboard();
    }
    text
}

fn send_ctrl_c() {
    let key = |vk: VIRTUAL_KEY, up: bool| INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 { ki: KEYBDINPUT { wVk: vk, dwFlags: if up { KEYEVENTF_KEYUP } else { KEYBD_EVENT_FLAGS(0) }, ..Default::default() } },
    };
    let inputs = [key(VK_CONTROL, false), key(VK_C, false), key(VK_C, true), key(VK_CONTROL, true)];
    unsafe {
        SendInput(&inputs, std::mem::size_of::<INPUT>() as i32);
    }
}

/// Ctrl+C to the app in front; the clipboard as it was is put back afterwards.
fn by_copy() -> Option<String> {
    wait_for_keys_up();
    let before = unsafe { GetClipboardSequenceNumber() };
    let saved = save_clipboard();
    send_ctrl_c();
    let start = Instant::now();
    let mut copied = false;
    while start.elapsed() < Duration::from_millis(500) {
        std::thread::sleep(Duration::from_millis(20));
        if unsafe { GetClipboardSequenceNumber() } != before {
            copied = true;
            // Let the app finish putting all its formats there.
            std::thread::sleep(Duration::from_millis(40));
            break;
        }
    }
    if !copied {
        return None;
    }
    let text = clipboard_text();
    restore_clipboard(&saved);
    text.filter(|t| !t.trim().is_empty())
}
