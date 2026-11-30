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
    /// Custom service: base URL ("https://api.deepseek.com", ".../v1") or the full
    /// ".../chat/completions" address.
    pub base_url: String,
    pub model: String,
    /// Language to translate into: "zh", "en", "ja" or "ko".
    pub target: String,
    /// Let a reasoning model think first (slower; off unless the user turns it on).
    pub thinking: bool,
}

impl Default for Config {
    fn default() -> Self {
        Config { provider: "bilibili".into(), base_url: String::new(), model: String::new(), target: "zh".into(), thinking: false }
    }
}

static CONFIG: RwLock<Option<Config>> = RwLock::new(None);
/// The 增强识别 add-on folder: when it is installed, text is read with PaddleOCR (detect.rs).
static ADDON: RwLock<Option<std::path::PathBuf>> = RwLock::new(None);

pub fn set_addon_dir(dir: Option<std::path::PathBuf>) {
    *ADDON.write().unwrap() = dir;
}

/// The add-on folder, if the add-on is installed now.
pub fn addon() -> Option<std::path::PathBuf> {
    ADDON.read().unwrap().clone().filter(|d| crate::paddle::installed(d))
}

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
    /// "简体中文", "英语", "日语" or "韩语" ("" for 识别文字).
    pub target: &'static str,
    /// Shown under the result: "哔哩哔哩 Index-Translate" or the custom model's name.
    pub provider: String,
}

fn is_cjk(c: char) -> bool {
    matches!(c as u32, 0x3400..=0x4DBF | 0x4E00..=0x9FFF | 0xF900..=0xFAFF | 0x3040..=0x30FF | 0xAC00..=0xD7AF | 0x3000..=0x303F | 0xFF00..=0xFFEF)
}

/// Language names as the prompt says them.
fn language_name(code: &str) -> &'static str {
    match code {
        "en" => "英语",
        "ja" => "日语",
        "ko" => "韩语",
        _ => "简体中文",
    }
}

/// The text's own language, by script: kana → Japanese, hangul → Korean, mostly Han → Chinese.
fn source_of(text: &str) -> &'static str {
    let count = |f: fn(u32) -> bool| text.chars().filter(|&c| f(c as u32)).count();
    let kana = count(|c| matches!(c, 0x3040..=0x30FF));
    let hangul = count(|c| matches!(c, 0xAC00..=0xD7AF | 0x1100..=0x11FF));
    let han = count(|c| matches!(c, 0x3400..=0x4DBF | 0x4E00..=0x9FFF));
    let letters = text.chars().filter(|c| c.is_alphabetic()).count().max(1);
    if kana * 20 >= letters { "ja" } else if hangul * 10 >= letters { "ko" } else if han * 10 >= letters * 3 { "zh" } else { "en" }
}

/// Into the chosen language; text already in it goes to English (or, for English, to Chinese).
fn target_for(text: &str, chosen: &str) -> &'static str {
    let chosen = match chosen {
        "en" => "en",
        "ja" => "ja",
        "ko" => "ko",
        _ => "zh",
    };
    if source_of(text) != chosen {
        chosen
    } else if chosen == "en" {
        "zh"
    } else {
        "en"
    }
}

/// The chat-completions address for whatever the user typed: "api.deepseek.com",
/// "https://host/v1/", or the full ".../chat/completions".
pub fn endpoint(base: &str, path: &str) -> Result<String, String> {
    let mut b = base.trim().trim_end_matches('/').to_string();
    if b.is_empty() {
        return Err("请先填好接口地址".into());
    }
    if !b.contains("://") {
        let local = b.starts_with("localhost") || b.starts_with("127.") || b.starts_with("192.168.") || b.starts_with("10.");
        b = format!("{}{b}", if local { "http://" } else { "https://" });
    }
    if !(b.starts_with("https://") || b.starts_with("http://")) {
        return Err("接口地址要以 https:// 或 http:// 开头".into());
    }
    for tail in ["/chat/completions", "/completions", "/models"] {
        if let Some(stripped) = b.strip_suffix(tail) {
            b = stripped.to_string();
        }
    }
    Ok(format!("{}/{path}", b.trim_end_matches('/')))
}

/// Fields that switch a reasoning model's thinking on or off, in the dialect of the service.
fn thinking_fields(url: &str, on: bool) -> serde_json::Value {
    let host = url.split("://").nth(1).unwrap_or(url).split('/').next().unwrap_or("").to_ascii_lowercase();
    let typed = serde_json::json!({ "thinking": { "type": if on { "enabled" } else { "disabled" } } });
    if host.contains("deepseek.com") || host.contains("bigmodel.cn") || host.contains("z.ai") || host.contains("volces.com") || host.contains("moonshot") {
        typed
    } else if host.contains("openrouter.ai") {
        serde_json::json!({ "reasoning": { "enabled": on } })
    } else if host.contains("openai.com") {
        // Only reasoning models take this; leave other models alone unless asked.
        if on { serde_json::json!({ "reasoning_effort": "medium" }) } else { serde_json::json!({}) }
    } else if host.starts_with("localhost:11434") || host.starts_with("127.0.0.1:11434") {
        serde_json::json!({ "think": on })
    } else {
        // Qwen (DashScope), SiliconFlow, vLLM / SGLang servers and most others.
        serde_json::json!({ "enable_thinking": on })
    }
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
            let space = match w.space_before {
                Some(known) => known && !s.is_empty(),
                None => latin && !split_number,
            };
            if space {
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

/// Translates `text` with the configured service. Call from a thread of its own (WinRT waits).
pub fn translate(text: &str) -> Result<Translated, String> {
    translate_streaming(text, &|_| {})
}

/// Like `translate`, calling `partial` with the translation so far as it streams in, so the panel
/// can show the first sentence long before a large model has finished.
pub fn translate_streaming(text: &str, partial: &dyn Fn(&str)) -> Result<Translated, String> {
    let text = text.trim();
    if text.is_empty() {
        return Err("没有识别到文字".into());
    }
    let cfg = config();
    let target = language_name(target_for(text, &cfg.target));
    let custom = cfg.provider == "custom";
    let (url, model, provider) = if custom {
        if cfg.model.trim().is_empty() {
            return Err("请先在设置 →「翻译」里填好模型".into());
        }
        (endpoint(&cfg.base_url, "chat/completions")?, cfg.model.trim().to_string(), cfg.model.trim().to_string())
    } else {
        (format!("{BILIBILI_URL}/chat/completions"), BILIBILI_MODEL.to_string(), "哔哩哔哩 Index-Translate".to_string())
    };
    let mut body = if custom {
        serde_json::json!({
            "model": model,
            "stream": true,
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
            "stream": true,
            "enable_thinking": false,
            "messages": [{ "role": "user", "content": format!("请将以下文本翻译为{target}，直接输出翻译结果，不要进行任何解释。\n\n{text}") }],
        })
    };
    let thinking = custom.then(|| thinking_fields(&url, cfg.thinking)).filter(|f| f.as_object().is_some_and(|o| !o.is_empty()));
    if custom && !cfg.thinking {
        body["temperature"] = 0.into();
    }
    let key = if custom { load_key().filter(|k| !k.is_empty()) } else { None };
    let timeout = if custom && cfg.thinking { Duration::from_secs(120) } else { TIMEOUT };
    let mut with = body.clone();
    if let Some(f) = &thinking {
        for (k, v) in f.as_object().unwrap() {
            with[k] = v.clone();
        }
    }
    // Shows the text so far, minus a reasoning model's <think>…</think> preamble.
    let show = |so_far: &str| {
        let t = so_far.trim_start();
        let visible = if t.starts_with("<think>") { t.find("</think>").map(|e| &t[e + "</think>".len()..]) } else { Some(t) };
        if let Some(v) = visible.map(str::trim_start).filter(|v| !v.is_empty()) {
            partial(v);
        }
    };
    let json = match request("POST", &url, Some(&with), key.as_deref(), timeout, Some(&show)) {
        // A service that doesn't know the thinking switch: once more without it.
        Err(Failure::Status(400, _)) if thinking.is_some() => request("POST", &url, Some(&body), key.as_deref(), timeout, Some(&show)),
        r => r,
    }
    .map_err(|f| f.message(timeout))?;
    let mut out = match &json["choices"][0]["message"]["content"] {
        serde_json::Value::String(s) => s.clone(),
        // Some services send content as a list of parts.
        serde_json::Value::Array(parts) => parts.iter().filter_map(|p| p["text"].as_str()).collect(),
        _ => String::new(),
    };
    // Reasoning models may wrap their thinking in <think> (DeepSeek-R1 through Ollama, Qwen3…).
    if let Some(end) = out.find("</think>") {
        out = out[end + "</think>".len()..].to_string();
    }
    let out = out.trim().to_string();
    if out.is_empty() {
        return Err("翻译服务没有返回译文（可能是模型只输出了思考过程，可以关掉思考模式再试）".into());
    }
    Ok(Translated { original: text.to_string(), text: out, target, provider })
}

/// The models a custom service offers (GET /models), for the settings' picker.
pub fn models(base_url: &str) -> Result<Vec<String>, String> {
    let url = endpoint(base_url, "models")?;
    let key = load_key().filter(|k| !k.is_empty());
    let json = request("GET", &url, None, key.as_deref(), TIMEOUT, None).map_err(|f| f.message(TIMEOUT))?;
    let mut ids: Vec<String> = json["data"].as_array().or(json["models"].as_array()).map(|a| a.iter().filter_map(|m| m["id"].as_str().or(m["name"].as_str()).map(String::from)).collect()).unwrap_or_default();
    ids.sort();
    ids.dedup();
    if ids.is_empty() {
        return Err("这个服务没有返回模型列表，请手动填写模型名".into());
    }
    Ok(ids)
}

enum Failure {
    Net(String),
    Timeout,
    Status(u16, String),
    Garbled,
}

impl Failure {
    fn message(self, timeout: Duration) -> String {
        match self {
            Failure::Net(m) => format!("连接翻译服务失败（{m}）"),
            Failure::Timeout => format!("翻译服务超过 {} 秒没有回应，请稍后再试（开着思考模式时会慢很多）", timeout.as_secs()),
            Failure::Garbled => "翻译服务返回的内容看不懂，请检查接口地址".into(),
            Failure::Status(status, msg) => match status {
                401 | 403 => format!("翻译服务拒绝了请求（{status}），请检查 API Key：{msg}"),
                402 => format!("账户余额不足（402）：{msg}"),
                404 => format!("找不到接口或模型（404），请检查接口地址和模型名：{msg}"),
                429 => "请求太频繁或额度用完了（429），请稍后再试".into(),
                _ => format!("翻译服务出错（{status}）：{msg}"),
            },
        }
    }
}

/// One HTTP client for every request, so a second translation reuses the open connection
/// instead of a fresh TLS handshake.
fn client() -> Result<windows::Web::Http::HttpClient, windows::core::Error> {
    static CLIENT: std::sync::OnceLock<windows::Web::Http::HttpClient> = std::sync::OnceLock::new();
    if let Some(c) = CLIENT.get() {
        return Ok(c.clone());
    }
    let c = windows::Web::Http::HttpClient::new()?;
    Ok(CLIENT.get_or_init(|| c).clone())
}

/// Waits for a WinRT operation, giving up after `timeout` (HttpClient has no timeout of its own).
fn wait<T: windows::core::RuntimeType + 'static, P: windows::core::RuntimeType + 'static>(op: &windows_future::IAsyncOperationWithProgress<T, P>, timeout: Duration) -> Result<T, Failure> {
    use windows_future::AsyncStatus;
    let net = |e: windows::core::Error| Failure::Net(e.message().to_string());
    let start = Instant::now();
    loop {
        match op.Status().map_err(net)? {
            AsyncStatus::Started if start.elapsed() < timeout => std::thread::sleep(Duration::from_millis(15)),
            AsyncStatus::Started => {
                let _ = op.Cancel();
                return Err(Failure::Timeout);
            }
            _ => return op.GetResults().map_err(net),
        }
    }
}

/// Sends one request. With `partial`, a streamed ("text/event-stream") answer is read as it
/// comes and `partial` gets the content so far; the result is then put together as if it had
/// arrived whole. A plain JSON answer works either way.
fn request(method: &str, url: &str, body: Option<&serde_json::Value>, key: Option<&str>, timeout: Duration, partial: Option<&dyn Fn(&str)>) -> Result<serde_json::Value, Failure> {
    use windows::core::HSTRING;
    use windows::Foundation::Uri;
    use windows::Storage::Streams::{Buffer, DataReader, InputStreamOptions};
    use windows::Web::Http::Headers::HttpCredentialsHeaderValue;
    use windows::Web::Http::{HttpCompletionOption, HttpMethod, HttpRequestMessage, HttpStringContent};
    let net = |e: windows::core::Error| Failure::Net(e.message().to_string());
    unsafe {
        let _ = windows::Win32::System::WinRT::RoInitialize(windows::Win32::System::WinRT::RO_INIT_MULTITHREADED);
    }
    let client = client().map_err(net)?;
    let verb = if method == "GET" { HttpMethod::Get() } else { HttpMethod::Post() }.map_err(net)?;
    let uri = Uri::CreateUri(&HSTRING::from(url)).map_err(|_| Failure::Net("接口地址格式不对".into()))?;
    let req = HttpRequestMessage::Create(&verb, &uri).map_err(net)?;
    if let Some(body) = body {
        let content = HttpStringContent::CreateFromStringWithEncodingAndMediaType(&HSTRING::from(body.to_string()), windows::Storage::Streams::UnicodeEncoding::Utf8, &HSTRING::from("application/json")).map_err(net)?;
        req.SetContent(&content).map_err(net)?;
    }
    let headers = req.Headers().map_err(net)?;
    headers.UserAgent().map_err(net)?.TryParseAdd(&HSTRING::from("CatHide-Windows")).map_err(net)?;
    if let Some(key) = key {
        // "Bearer sk-…" pasted whole works too.
        let key = key.trim().trim_start_matches("Bearer ").trim();
        headers.SetAuthorization(&HttpCredentialsHeaderValue::CreateFromSchemeWithToken(&HSTRING::from("Bearer"), &HSTRING::from(key)).map_err(net)?).map_err(net)?;
    }
    // Headers first: the body may be a stream that takes a while.
    let resp = wait(&client.SendRequestWithOptionAsync(&req, HttpCompletionOption::ResponseHeadersRead).map_err(net)?, timeout)?;
    let status = resp.StatusCode().map_err(net)?.0 as u16;
    let input = wait(&resp.Content().map_err(net)?.ReadAsInputStreamAsync().map_err(net)?, timeout)?;
    let mut bytes = Vec::new();
    let mut pending = String::new(); // a stream's unfinished line
    let mut content = String::new();
    let mut streamed = false;
    let mut last_partial = Instant::now();
    loop {
        let buf = Buffer::Create(16 * 1024).map_err(net)?;
        let got = wait(&input.ReadAsync(&buf, 16 * 1024, InputStreamOptions::Partial).map_err(net)?, timeout)?;
        let n = got.Length().map_err(net)? as usize;
        if n == 0 {
            break;
        }
        let mut chunk = vec![0u8; n];
        DataReader::FromBuffer(&got).map_err(net)?.ReadBytes(&mut chunk).map_err(net)?;
        bytes.extend_from_slice(&chunk);
        // Server-sent events: "data: {json}" lines, then "data: [DONE]".
        if (200..300).contains(&status) && (streamed || bytes.starts_with(b"data:") || bytes.starts_with(b": ") || bytes.starts_with(b"event:")) {
            streamed = true;
            pending.push_str(&String::from_utf8_lossy(&chunk));
            while let Some(end) = pending.find('\n') {
                let line = pending[..end].trim().to_string();
                pending.drain(..=end);
                let Some(data) = line.strip_prefix("data:").map(str::trim) else { continue };
                if data == "[DONE]" {
                    continue;
                }
                if let Ok(v) = serde_json::from_str::<serde_json::Value>(data) {
                    if let Some(msg) = v["error"]["message"].as_str() {
                        return Err(Failure::Status(500, msg.to_string()));
                    }
                    if let Some(d) = v["choices"][0]["delta"]["content"].as_str() {
                        content.push_str(d);
                    }
                }
            }
            if let Some(p) = partial {
                // A few updates a second are plenty for the panel.
                if last_partial.elapsed() > Duration::from_millis(80) && !content.is_empty() {
                    last_partial = Instant::now();
                    p(&content);
                }
            }
        }
    }
    if streamed {
        return Ok(serde_json::json!({ "choices": [{ "message": { "content": content } }] }));
    }
    let raw = String::from_utf8_lossy(&bytes).to_string();
    if !(200..300).contains(&status) {
        let v = serde_json::from_str::<serde_json::Value>(&raw).ok();
        let msg = v
            .as_ref()
            .and_then(|v| v["error"]["message"].as_str().or(v["error"].as_str()).or(v["message"].as_str()).map(String::from))
            .unwrap_or_else(|| raw.chars().take(160).collect());
        return Err(Failure::Status(status, msg));
    }
    serde_json::from_str(&raw).map_err(|_| Failure::Garbled)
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
