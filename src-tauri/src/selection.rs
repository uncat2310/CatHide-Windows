//! Prefer UI Automation. Use Ctrl+C only for controls without a text pattern,
//! and never treat a preexisting clipboard entry as selected text.
use crate::Clip;
use std::time::{Duration, Instant};
use windows::Win32::Foundation::{GetLastError, ERROR_SUCCESS, HGLOBAL, HWND};
use windows::Win32::System::DataExchange::*;
use windows::Win32::System::Memory::{GlobalLock, GlobalSize, GlobalUnlock};
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::{GetClassNameW, GetForegroundWindow, GetWindowThreadProcessId};

const CF_UNICODETEXT: u32 = 13;

pub fn selected_text(source: HWND) -> Option<String> {
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || unsafe {
        use windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_MULTITHREADED};
        if CoInitializeEx(None, COINIT_MULTITHREADED).is_ok() {
            let _ = tx.send(automation_selection());
            CoUninitialize();
        }
    });
    // A timeout, password or empty selection is not permission to send Ctrl+C.
    match rx.recv_timeout(Duration::from_millis(700)).ok()?? {
        Selection::Text(t) => Some(t),
        Selection::Legacy => by_copy(source),
    }
}

enum Selection {
    Text(String),
    Legacy,
}

unsafe fn automation_selection() -> Option<Selection> {
    use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_INPROC_SERVER};
    use windows::Win32::UI::Accessibility::{
        CUIAutomation, IUIAutomation, IUIAutomationTextPattern, UIA_EditControlTypeId, UIA_TextPatternId,
    };
    let uia: IUIAutomation = CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER).ok()?;
    let walker = uia.ControlViewWalker().ok()?;
    let mut focused = uia.GetFocusedElement().ok()?;
    // A browser may expose TextPattern on the document above a static text node.
    // Do not leave an edit control and pick up a different selection behind it.
    for _ in 0..5 {
        if focused.CurrentIsPassword().ok()?.as_bool() {
            return None;
        }
        if let Ok(pattern) = focused.GetCurrentPatternAs::<IUIAutomationTextPattern>(UIA_TextPatternId) {
            let mut out = String::new();
            let ranges = pattern.GetSelection().ok()?;
            for i in 0..ranges.Length().ok()? {
                let text = ranges.GetElement(i).ok()?.GetText(-1).ok()?.to_string();
                if !out.is_empty() && !text.is_empty() {
                    out.push('\n');
                }
                out.push_str(&text);
            }
            return (!out.trim().is_empty()).then_some(Selection::Text(out));
        }
        if focused.CurrentControlType().ok()? == UIA_EditControlTypeId {
            break;
        }
        let Ok(parent) = walker.GetParentElement(&focused) else { break };
        focused = parent;
    }
    Some(Selection::Legacy)
}

fn wait_for_keys_up() -> bool {
    let start = Instant::now();
    while [VK_MENU, VK_CONTROL, VK_SHIFT, VK_LWIN, VK_RWIN]
        .iter()
        .any(|k| unsafe { GetAsyncKeyState(k.0 as i32) } < 0)
    {
        if start.elapsed() >= Duration::from_secs(1) {
            return false;
        }
        std::thread::sleep(Duration::from_millis(15));
    }
    true
}

fn with_clipboard<T>(f: impl FnOnce() -> Option<T>) -> Option<T> {
    for _ in 0..20 {
        if unsafe { OpenClipboard(None) }.is_ok() {
            let result = f();
            unsafe {
                let _ = CloseClipboard();
            }
            return result;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    None
}

// Called with the clipboard locked. Do not displace delayed, private or
// handle-only formats that we cannot reliably reconstruct.
type Snapshot = (u32, Vec<(u32, Vec<u8>)>);
fn save_clipboard() -> Option<Snapshot> {
    with_clipboard(|| unsafe {
        let mut saved = Vec::new();
        let mut remaining = 32 * 1024 * 1024usize;
        let mut format = EnumClipboardFormats(0);
        while format != 0 {
            match format {
                // Windows regenerates these from DIB or Unicode text.
                2 if IsClipboardFormatAvailable(8).is_ok() => {}
                1 | 7 if IsClipboardFormatAvailable(CF_UNICODETEXT).is_ok() => {}
                2 | 3 | 9 | 14 | 0x82 | 0x83 | 0x8E | 0x200..=0x3ff => return None,
                _ => {
                    let g = HGLOBAL(GetClipboardData(format).ok()?.0);
                    let size = GlobalSize(g);
                    remaining = remaining.checked_sub(size)?;
                    if size == 0 {
                        return None;
                    }
                    let p = GlobalLock(g);
                    if p.is_null() {
                        return None;
                    }
                    let data = std::slice::from_raw_parts(p.cast::<u8>(), size).to_vec();
                    let _ = GlobalUnlock(g);
                    saved.push((format, data));
                }
            }
            format = EnumClipboardFormats(format);
        }
        // Zero also signals an enumeration error. A partial snapshot could
        // silently discard formats when restoring the original clipboard.
        if GetLastError() != ERROR_SUCCESS {
            return None;
        }
        let sequence = GetClipboardSequenceNumber();
        (sequence != 0).then_some((sequence, saved))
    })
}

fn process(window: HWND) -> u32 {
    let mut pid = 0;
    unsafe {
        GetWindowThreadProcessId(window, Some(&mut pid));
    }
    pid
}

fn decode_text(data: &[u16]) -> Option<String> {
    let end = data.iter().position(|v| *v == 0)?;
    let text = String::from_utf16_lossy(&data[..end]);
    (!text.trim().is_empty()).then_some(text)
}

// CF_UNICODETEXT must have its terminator within the allocated memory.
unsafe fn clipboard_text() -> Option<String> {
    let g = HGLOBAL(GetClipboardData(CF_UNICODETEXT).ok()?.0);
    let size = GlobalSize(g);
    if !(2..=4 * 1024 * 1024).contains(&size) {
        return None;
    }
    let p = GlobalLock(g);
    if p.is_null() {
        return None;
    }
    let text = decode_text(std::slice::from_raw_parts(p.cast::<u16>(), size / 2));
    let _ = GlobalUnlock(g);
    text
}

fn send_ctrl_c() -> bool {
    let key = |vk: VIRTUAL_KEY, up: bool| INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: vk,
                dwFlags: if up { KEYEVENTF_KEYUP } else { KEYBD_EVENT_FLAGS(0) },
                ..Default::default()
            },
        },
    };
    let inputs = [key(VK_CONTROL, false), key(VK_C, false), key(VK_C, true), key(VK_CONTROL, true)];
    unsafe { SendInput(&inputs, std::mem::size_of::<INPUT>() as i32) == inputs.len() as u32 }
}

fn by_copy(source: HWND) -> Option<String> {
    let mut class = [0; 128];
    let len = unsafe { GetClassNameW(source, &mut class) };
    // In a terminal, Ctrl+C can terminate a running process.
    if matches!(
        String::from_utf16_lossy(&class[..len as usize]).as_str(),
        "ConsoleWindowClass" | "CASCADIA_HOSTING_WINDOW_CLASS"
    ) {
        return None;
    }
    if !wait_for_keys_up() || unsafe { GetForegroundWindow() } != source {
        return None;
    }
    let pid = process(source);
    let (before, saved) = save_clipboard()?;
    if pid == 0 || unsafe { GetForegroundWindow() != source || GetClipboardSequenceNumber() != before } {
        return None;
    }
    if !send_ctrl_c() {
        return None;
    }
    let start = Instant::now();
    while unsafe { GetClipboardSequenceNumber() } == before {
        if start.elapsed() >= Duration::from_millis(500) {
            return None;
        }
        std::thread::sleep(Duration::from_millis(15));
    }
    let (seq, text) = with_clipboard(|| unsafe {
        if process(GetClipboardOwner().ok()?) != pid {
            return None;
        }
        let text = clipboard_text();
        Some((GetClipboardSequenceNumber(), text))
    })?;
    let items: Vec<_> = saved.iter().map(|(id, bytes)| Clip::Id(*id, bytes)).collect();
    crate::write_clipboard(&items, Some(seq)).ok()?;
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reject_unterminated_or_empty_text() {
        assert_eq!(decode_text(&[]), None);
        assert_eq!(decode_text(&[65, 66]), None);
        assert_eq!(decode_text(&[32, 10, 0]), None);
        assert_eq!(decode_text(&[0xd83d, 0xdc4b, 0, 66]).as_deref(), Some("👋"));
    }
}
