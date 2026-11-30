//! 截图翻译: text read by Windows' built-in OCR (on this computer) is sent to a translation service
//! that speaks the OpenAI chat-completions API: bilibili's free Index-Translate by default (no
//! key), or any compatible service the user sets up (DeepSeek, Qwen, OpenAI, a local Ollama…).
//! Only the recognised text is sent, never the picture. The API key lives in Windows' Credential
//! Manager, not in a file.

use std::sync::RwLock;
use std::time::{Duration, Instant};

pub const BILIBILI_URL: &str = "https://index-translate.bilibili.com/v1";
pub const BILIBILI_MODEL: &str = "Index-Translate-35B-A3B";
const KEY_TARGET: &str = "CatHide/translate-api-key";
const TIMEOUT: Duration = Duration::from_secs(40);

#[derive(serde::Serialize, serde::Deserialize, Clone, PartialEq)]
#[serde(default)]
pub struct Config {
    /// "bilibili" or "custom".
    pub provider: String,
    /// Custom service: base URL (".../v1") or the full ".../chat/completions" address.
    pub base_url: String,
    pub model: String,
}

impl Default for Config {
    fn default() -> Self {
        Config { provider: "bilibili".into(), base_url: String::new(), model: String::new() }
    }
}

static CONFIG: RwLock<Option<Config>> = RwLock::new(None);

pub fn set_config(c: Config) {
    *CONFIG.write().unwrap() = Some(c);
}

pub fn config() -> Config {
    CONFIG.read().unwrap().clone().unwrap_or_default()
}

#[derive(serde::Serialize, Clone)]
pub struct Translated {
    pub original: String,
    pub text: String,
    /// "英语" / "简体中文".
    pub target: &'static str,
    /// Shown under the result: "哔哩哔哩 Index-Translate" or the custom model's name.
    pub provider: String,
}

fn is_cjk(c: char) -> bool {
    matches!(c as u32, 0x3400..=0x4DBF | 0x4E00..=0x9FFF | 0xF900..=0xFAFF | 0x3040..=0x30FF | 0xAC00..=0xD7AF | 0x3000..=0x303F | 0xFF00..=0xFFEF)
}

/// Chinese text goes to English; everything else (English, Japanese, Korean…) to Chinese.
fn target_for(text: &str) -> &'static str {
    let han = text.chars().filter(|&c| matches!(c as u32, 0x3400..=0x4DBF | 0x4E00..=0x9FFF)).count();
    let kana_hangul = text.chars().filter(|&c| matches!(c as u32, 0x3040..=0x30FF | 0xAC00..=0xD7AF)).count();
    let letters = text.chars().filter(|c| c.is_alphabetic()).count().max(1);
    if kana_hangul == 0 && han * 10 >= letters * 3 { "英语" } else { "简体中文" }
}

/// OCR lines as text, lines on lines of their own, in reading order. Words get a space between
/// them only when both sides are Latin script / digits (Windows OCR splits Chinese into single
/// characters), and pieces of one number ("1" "88") are joined back together.
pub fn text_of(lines: &[crate::detect::Line]) -> String {
    let mut out: Vec<(f32, f32, String)> = Vec::new();
    for line in lines {
        let mut s = String::new();
        let mut prev: Option<&crate::detect::Word> = None;
        for w in &line.words {
            let latin = s.chars().last().is_some_and(|a| !is_cjk(a)) && w.text.chars().next().is_some_and(|b| !is_cjk(b));
            // Pieces of one number sit close together (a "1" has a narrow box, so up to ~0.4 of
            // the digit height); a real space between numbers is wider. Words always get one.
            let digits = |t: &str| !t.is_empty() && t.chars().all(|c| c.is_ascii_digit());
            let split_number = prev.is_some_and(|p| digits(&p.text) && digits(&w.text) && w.rect.x - (p.rect.x + p.rect.w) < p.rect.h.max(w.rect.h) * 0.42);
            if latin && !split_number {
                s.push(' ');
            }
            s.push_str(&w.text);
            prev = Some(w);
        }
        let first = &line.words[0].rect;
        // Big images are read in overlapping tiles: skip a line already read from the overlap.
        if !s.is_empty() && !out.iter().any(|(x, y, t)| *t == s && (x - first.x).abs() < 8.0 && (y - first.y).abs() < 8.0) {
            out.push((first.x, first.y, s));
        }
    }
    out.into_iter().map(|(_, _, s)| s).collect::<Vec<_>>().join("\n")
}

fn net(e: windows::core::Error) -> String {
    format!("连接翻译服务失败（{}）", e.message())
}

/// Translates `text` with the configured service. Call from a thread of its own (WinRT waits).
pub fn translate(text: &str) -> Result<Translated, String> {
    use windows::core::HSTRING;
    use windows::Foundation::Uri;
    use windows::Web::Http::Headers::HttpCredentialsHeaderValue;
    use windows::Web::Http::{HttpClient, HttpMethod, HttpRequestMessage, HttpStringContent};
    let text = text.trim();
    if text.is_empty() {
        return Err("没有识别到文字".into());
    }
    unsafe {
        let _ = windows::Win32::System::WinRT::RoInitialize(windows::Win32::System::WinRT::RO_INIT_MULTITHREADED);
    }
    let cfg = config();
    let target = target_for(text);
    let custom = cfg.provider == "custom";
    let (url, model, provider) = if custom {
        let base = cfg.base_url.trim().trim_end_matches('/');
        if base.is_empty() || cfg.model.trim().is_empty() {
            return Err("请先在设置 →「翻译」里填好接口地址和模型".into());
        }
        let url = if base.ends_with("/chat/completions") { base.to_string() } else { format!("{base}/chat/completions") };
        (url, cfg.model.trim().to_string(), cfg.model.trim().to_string())
    } else {
        (format!("{BILIBILI_URL}/chat/completions"), BILIBILI_MODEL.to_string(), "哔哩哔哩 Index-Translate".to_string())
    };
    if !(url.starts_with("https://") || url.starts_with("http://")) {
        return Err("接口地址要以 https:// 或 http:// 开头".into());
    }
    let body = if custom {
        serde_json::json!({
            "model": model,
            "temperature": 0,
            "stream": false,
            "messages": [
                { "role": "system", "content": format!("你是专业翻译。把用户发来的文本翻译成{target}，保留原有换行，只输出译文，不要解释，不要加引号。") },
                { "role": "user", "content": text },
            ],
        })
    } else {
        // Index-Translate's own prompt (README); thinking off, or it explains instead of translating.
        serde_json::json!({
            "model": model,
            "temperature": 0,
            "max_tokens": 2048,
            "enable_thinking": false,
            "messages": [{ "role": "user", "content": format!("请将以下文本翻译为{target}，直接输出翻译结果，不要进行任何解释。\n\n{text}") }],
        })
    };

    let client = HttpClient::new().map_err(net)?;
    let req = HttpRequestMessage::Create(&HttpMethod::Post().map_err(net)?, &Uri::CreateUri(&HSTRING::from(url.as_str())).map_err(|_| "接口地址格式不对".to_string())?).map_err(net)?;
    let content = HttpStringContent::CreateFromStringWithEncodingAndMediaType(&HSTRING::from(body.to_string()), windows::Storage::Streams::UnicodeEncoding::Utf8, &HSTRING::from("application/json")).map_err(net)?;
    req.SetContent(&content).map_err(net)?;
    let headers = req.Headers().map_err(net)?;
    headers.UserAgent().map_err(net)?.TryParseAdd(&HSTRING::from("CatHide-Windows")).map_err(net)?;
    if custom {
        if let Some(key) = load_key().filter(|k| !k.is_empty()) {
            headers.SetAuthorization(&HttpCredentialsHeaderValue::CreateFromSchemeWithToken(&HSTRING::from("Bearer"), &HSTRING::from(key)).map_err(net)?).map_err(net)?;
        }
    }
    // WinRT's HttpClient has no timeout of its own: poll, and give up after TIMEOUT.
    let op = client.SendRequestAsync(&req).map_err(net)?;
    let start = Instant::now();
    loop {
        use windows_future::AsyncStatus;
        match op.Status().map_err(net)? {
            AsyncStatus::Started if start.elapsed() < TIMEOUT => std::thread::sleep(Duration::from_millis(40)),
            AsyncStatus::Started => {
                let _ = op.Cancel();
                return Err("翻译服务超过 40 秒没有回应，请稍后再试".into());
            }
            _ => break,
        }
    }
    let resp = op.GetResults().map_err(net)?;
    let status = resp.StatusCode().map_err(net)?.0;
    let raw = resp.Content().map_err(net)?.ReadAsStringAsync().map_err(net)?.join().map_err(net)?.to_string();
    if !(200..300).contains(&status) {
        let msg = serde_json::from_str::<serde_json::Value>(&raw).ok().and_then(|v| v["error"]["message"].as_str().map(String::from)).unwrap_or_else(|| raw.chars().take(160).collect());
        return Err(match status {
            401 | 403 => format!("翻译服务拒绝了请求（{status}），请检查 API Key：{msg}"),
            404 => format!("找不到接口或模型（404），请检查接口地址和模型名：{msg}"),
            429 => "请求太频繁或额度用完了（429），请稍后再试".into(),
            _ => format!("翻译服务出错（{status}）：{msg}"),
        });
    }
    let json: serde_json::Value = serde_json::from_str(&raw).map_err(|_| "翻译服务返回的内容看不懂".to_string())?;
    let mut out = json["choices"][0]["message"]["content"].as_str().unwrap_or_default().to_string();
    // Reasoning models (e.g. deepseek-r1 through Ollama) may wrap their thinking in <think>.
    if let Some(end) = out.find("</think>") {
        out = out[end + "</think>".len()..].to_string();
    }
    let out = out.trim().to_string();
    if out.is_empty() {
        return Err("翻译服务没有返回译文".into());
    }
    Ok(Translated { original: text.to_string(), text: out, target, provider })
}

// ----- API key in Windows' Credential Manager (per user, never in a file)

pub fn load_key() -> Option<String> {
    use windows::core::HSTRING;
    use windows::Win32::Security::Credentials::{CredFree, CredReadW, CREDENTIALW, CRED_TYPE_GENERIC};
    unsafe {
        let mut p: *mut CREDENTIALW = std::ptr::null_mut();
        CredReadW(&HSTRING::from(KEY_TARGET), CRED_TYPE_GENERIC, None, &mut p).ok()?;
        let c = &*p;
        let bytes = std::slice::from_raw_parts(c.CredentialBlob, c.CredentialBlobSize as usize);
        let wide: Vec<u16> = bytes.chunks_exact(2).map(|b| u16::from_le_bytes([b[0], b[1]])).collect();
        CredFree(p as *const _);
        String::from_utf16(&wide).ok()
    }
}

/// Saves the key; an empty one deletes it.
pub fn save_key(key: &str) -> Result<(), String> {
    use windows::core::{HSTRING, PWSTR};
    use windows::Win32::Security::Credentials::{CredDeleteW, CredWriteW, CREDENTIALW, CRED_FLAGS, CRED_PERSIST_LOCAL_MACHINE, CRED_TYPE_GENERIC};
    unsafe {
        if key.is_empty() {
            let _ = CredDeleteW(&HSTRING::from(KEY_TARGET), CRED_TYPE_GENERIC, None);
            return Ok(());
        }
        let mut target: Vec<u16> = KEY_TARGET.encode_utf16().chain([0]).collect();
        let mut user: Vec<u16> = "CatHide".encode_utf16().chain([0]).collect();
        let mut blob: Vec<u8> = key.encode_utf16().flat_map(|c| c.to_le_bytes()).collect();
        let cred = CREDENTIALW {
            Flags: CRED_FLAGS(0),
            Type: CRED_TYPE_GENERIC,
            TargetName: PWSTR(target.as_mut_ptr()),
            CredentialBlobSize: blob.len() as u32,
            CredentialBlob: blob.as_mut_ptr(),
            Persist: CRED_PERSIST_LOCAL_MACHINE,
            UserName: PWSTR(user.as_mut_ptr()),
            ..Default::default()
        };
        let r = CredWriteW(&cred, 0).map_err(|e| format!("无法保存 API Key：{}", e.message()));
        blob.iter_mut().for_each(|b| *b = 0);
        r
    }
}
