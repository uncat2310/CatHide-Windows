//! Shared by the native capture overlay and the WebView editor. A missing width
//! leaves the old image-relative editor preference intact until the first change.
use serde::{Deserialize, Serialize};
use std::sync::{Mutex, OnceLock};
use tauri::{Emitter, Manager};

#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum MaskEffect {
    Mosaic,
    #[default]
    Blur,
    Solid,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
#[serde(default)]
pub struct Settings {
    pub pen: Option<u8>,
    pub arrow: Option<u8>,
    pub curved: bool,
    pub mask: Option<u8>,
    pub eraser: Option<u8>,
    pub effect: MaskEffect,
}

impl Settings {
    fn checked(mut self) -> Self {
        self.pen = self.pen.map(|px| px.clamp(1, 32));
        self.arrow = self.arrow.map(|px| px.clamp(1, 32));
        self.eraser = self.eraser.map(|px| px.clamp(1, 120));
        self.mask = self.mask.map(|px| px.clamp(1, 120));
        self
    }
}

fn file() -> Option<std::path::PathBuf> {
    let app = crate::APP.get()?;
    if crate::test_only().is_ok() {
        return Some(std::env::temp_dir().join("cathide-test-ink.json"));
    }
    Some(app.path().app_local_data_dir().ok()?.join("ink.json"))
}

fn settings() -> std::sync::MutexGuard<'static, Settings> {
    static CACHE: OnceLock<Mutex<Settings>> = OnceLock::new();
    CACHE
        .get_or_init(|| {
            let saved = file()
                .and_then(|p| std::fs::read(p).ok())
                .and_then(|data| serde_json::from_slice::<Settings>(&data).ok());
            Mutex::new(saved.unwrap_or_default().checked())
        })
        .lock()
        .unwrap_or_else(|e| e.into_inner())
}

#[tauri::command]
pub fn get_ink() -> Settings {
    *settings()
}

// During a scrub only memory changes. Persist at pointer-up or after the last
// wheel step. Invocations carry only the changed field so other tools are safe.
#[tauri::command]
pub fn set_ink(
    pen: Option<u8>,
    arrow: Option<u8>,
    curved: Option<bool>,
    mask: Option<u8>,
    eraser: Option<u8>,
    effect: Option<MaskEffect>,
    persist: bool,
) {
    let mut current = settings();
    if let Some(px) = pen {
        current.pen = Some(px.clamp(1, 32));
    }
    if let Some(px) = arrow {
        current.arrow = Some(px.clamp(1, 32));
    }
    if let Some(on) = curved {
        current.curved = on;
    }
    if let Some(px) = mask {
        current.mask = Some(px.clamp(1, 120));
    }
    if let Some(px) = eraser {
        current.eraser = Some(px.clamp(1, 120));
    }
    if let Some(style) = effect {
        current.effect = style;
    }
    if persist {
        if let Ok(data) = serde_json::to_vec(&*current) {
            crate::save_data(file(), &data);
        }
    }
}

#[cfg(windows)]
pub fn finish_capture(before: Settings, after: Settings) {
    if before == after {
        return;
    }
    set_ink(
        after.pen.filter(|_| before.pen != after.pen),
        after.arrow.filter(|_| before.arrow != after.arrow),
        (before.curved != after.curved).then_some(after.curved),
        after.mask.filter(|_| before.mask != after.mask),
        after.eraser.filter(|_| before.eraser != after.eraser),
        (before.effect != after.effect).then_some(after.effect),
        true,
    );
    if let Some(app) = crate::APP.get() {
        let _ = app.emit("ink-changed", get_ink());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn old_preferences_upgrade_and_all_widths_round_trip() {
        let mut s: Settings = serde_json::from_str(r#"{"pen":6,"arrow":2,"curved":true}"#).unwrap();
        assert_eq!((s.mask, s.eraser, s.effect), (None, None, MaskEffect::Blur));
        s.mask = Some(150);
        s.eraser = Some(0);
        s.effect = MaskEffect::Solid;
        let checked = s.checked();
        assert_eq!(checked.mask, Some(120));
        assert_eq!(checked.eraser, Some(1));
        assert_eq!((checked.pen, checked.arrow), (Some(6), Some(2)));
        let saved = serde_json::to_string(&checked).unwrap();
        assert_eq!(serde_json::from_str::<Settings>(&saved).unwrap(), checked);
    }
}
