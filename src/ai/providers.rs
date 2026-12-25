use crate::config::AiConfig;
use image::codecs::jpeg::JpegEncoder;
use image::ExtendedColorType;
use serde_json::{json, Value};
use std::env;
use std::fs;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::Arc;
use tiny_skia::{FilterQuality, Pixmap, PixmapPaint, Transform};

static TMP_REQ_SEQ: AtomicU64 = AtomicU64::new(1);

#[derive(Debug, Clone)]
pub struct ToolCall {
    pub id: String,
    pub name: String,
    pub args: Value,
}

#[derive(Debug, Clone, Default)]
pub struct ProviderTurn {
    pub text: String,
    pub tool_calls: Vec<ToolCall>,
}

#[derive(Debug, Clone)]
pub struct ChatMessage {
    pub role: String, // "user" | "assistant" | "tool"
    pub text: String,
    pub image_b64: Option<String>,
    pub tool_calls: Vec<ToolCall>,
    pub tool_call_id: Option<String>,
    pub tool_name: Option<String>,
}

impl ChatMessage {
    pub fn user(text: String, image_b64: Option<String>) -> Self {
        Self {
            role: "user".to_string(),
            text,
            image_b64,
            tool_calls: Vec::new(),
            tool_call_id: None,
            tool_name: None,
        }
    }

    pub fn assistant(text: String, tool_calls: Vec<ToolCall>) -> Self {
        Self {
            role: "assistant".to_string(),
            text,
            image_b64: None,
            tool_calls,
            tool_call_id: None,
            tool_name: None,
        }
    }

    pub fn tool_result(
        id: String,
        name: String,
        output: String,
        image_b64: Option<String>,
    ) -> Self {
        Self {
            role: "tool".to_string(),
            text: output,
            image_b64,
            tool_calls: Vec::new(),
            tool_call_id: Some(id),
            tool_name: Some(name),
        }
    }
}

pub fn base64_encode(input: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(input.len().div_ceil(3) * 4);
    for chunk in input.chunks(3) {
        let b0 = chunk[0] as u32;
        let b1 = if chunk.len() > 1 { chunk[1] as u32 } else { 0 };
        let b2 = if chunk.len() > 2 { chunk[2] as u32 } else { 0 };
        let n = (b0 << 16) | (b1 << 8) | b2;
        out.push(TABLE[((n >> 18) & 63) as usize] as char);
        out.push(TABLE[((n >> 12) & 63) as usize] as char);
        if chunk.len() > 1 {
            out.push(TABLE[((n >> 6) & 63) as usize] as char);
        } else {
            out.push('=');
        }
        if chunk.len() > 2 {
            out.push(TABLE[(n & 63) as usize] as char);
        } else {
            out.push('=');
        }
    }
    out
}

pub fn encode_jpeg_scaled(pixmap: &Pixmap, max_w: u32, quality: u8) -> Result<Vec<u8>, String> {
    let sw = pixmap.width().max(1);
    let sh = pixmap.height().max(1);
    let target = if sw > max_w && max_w >= 320 {
        let scale = max_w as f32 / sw as f32;
        let dw = max_w;
        let dh = ((sh as f32) * scale).round().max(1.0) as u32;
        let mut dst = Pixmap::new(dw, dh).ok_or("failed to allocate scaled screenshot")?;
        let paint = PixmapPaint {
            quality: FilterQuality::Bilinear,
            ..PixmapPaint::default()
        };
        dst.draw_pixmap(
            0,
            0,
            pixmap.as_ref(),
            &paint,
            Transform::from_scale(scale, scale),
            None,
        );
        dst
    } else {
        pixmap.clone()
    };

    let mut rgb = Vec::with_capacity((target.width() * target.height() * 3) as usize);
    for px in target.data().as_chunks::<4>().0 {
        rgb.push(px[0]);
        rgb.push(px[1]);
        rgb.push(px[2]);
    }
    let mut out = Vec::new();
    let mut enc = JpegEncoder::new_with_quality(&mut out, quality.clamp(35, 95));
    enc.encode(
        &rgb,
        target.width(),
        target.height(),
        ExtendedColorType::Rgb8,
    )
    .map_err(|e| format!("jpeg encode failed: {e}"))?;
    Ok(out)
}

pub fn resolve_api_key(cfg: &AiConfig) -> String {
    if !cfg.api_key.trim().is_empty() {
        return cfg.api_key.trim().to_string();
    }
    if let Ok(v) = env::var("STRAWHAT_AI_API_KEY") {
        if !v.trim().is_empty() {
            return v.trim().to_string();
        }
    }
    let var = match cfg.provider.to_ascii_lowercase().as_str() {
        "anthropic" => "ANTHROPIC_API_KEY",
        "gemini" => "GEMINI_API_KEY",
        "openai-compat" => {
            if let Ok(v) = env::var("OPENROUTER_API_KEY") {
                if !v.trim().is_empty() {
                    return v.trim().to_string();
                }
            }
            "OPENAI_API_KEY"
        }
        _ => "OPENAI_API_KEY",
    };
    env::var(var).unwrap_or_default().trim().to_string()
}

pub fn is_cli_provider(provider: &str) -> bool {
    matches!(
        provider.to_ascii_lowercase().as_str(),
        "codex-cli" | "claude-cli" | "gemini-cli" | "custom-cli"
    )
}

pub fn call_provider(
    cfg: &AiConfig,
    system_prompt: &str,
    history: &[ChatMessage],
    tools: &[Value],
    latest_jpg: Option<&[u8]>,
    cancel: &Arc<AtomicBool>,
    active_pid: &Arc<AtomicU32>,
) -> Result<ProviderTurn, String> {
    if cancel.load(Ordering::Relaxed) {
        return Err("cancelled".to_string());
    }
    match cfg.provider.to_ascii_lowercase().as_str() {
        "anthropic" => call_anthropic(cfg, system_prompt, history, tools, active_pid),
        "gemini" => call_gemini(cfg, system_prompt, history, tools, active_pid),
        "ollama" => call_ollama(cfg, system_prompt, history, tools, active_pid),
        "codex-cli" | "claude-cli" | "gemini-cli" | "custom-cli" => {
            call_cli_provider(cfg, system_prompt, history, tools, latest_jpg, active_pid)
        }
        _ => call_openai_compat(cfg, system_prompt, history, tools, active_pid),
    }
}

fn post_json_curl(
    url: &str,
    headers: &[(&str, String)],
    body: &Value,
    active_pid: &Arc<AtomicU32>,
) -> Result<String, String> {
    let run_dir = env::var_os("XDG_RUNTIME_DIR")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("/tmp"));
    let seq = TMP_REQ_SEQ.fetch_add(1, Ordering::Relaxed);
    let tmp = run_dir.join(format!("strawhat-ai-req-{}-{seq}.json", std::process::id()));
    let payload = serde_json::to_vec(body).map_err(|e| format!("serialize request: {e}"))?;
    fs::write(&tmp, payload).map_err(|e| format!("write tmp request: {e}"))?;

    let mut cmd = Command::new("curl");
    cmd.args(["-sS", "--max-time", "90", "-X", "POST", url])
        .args(["-H", "Content-Type: application/json"]);
    for (k, v) in headers {
        cmd.args(["-H", &format!("{k}: {v}")]);
    }
    cmd.arg("-d")
        .arg(format!("@{}", tmp.display()))
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());

    let child = cmd.spawn().map_err(|e| {
        let _ = fs::remove_file(&tmp);
        format!("curl spawn failed: {e}")
    })?;
    active_pid.store(child.id(), Ordering::Relaxed);
    let out = child.wait_with_output();
    active_pid.store(0, Ordering::Relaxed);
    let _ = fs::remove_file(&tmp);

    let out = out.map_err(|e| format!("curl wait failed: {e}"))?;
    if !out.status.success() {
        let stderr = String::from_utf8_lossy(&out.stderr);
        return Err(format!("HTTP error: {}", stderr.trim()));
    }
    Ok(String::from_utf8_lossy(&out.stdout).to_string())
}

fn call_openai_compat(
    cfg: &AiConfig,
    system_prompt: &str,
    history: &[ChatMessage],
    tools: &[Value],
    active_pid: &Arc<AtomicU32>,
) -> Result<ProviderTurn, String> {
    let base = if cfg.base_url.trim().is_empty() {
        "https://api.openai.com/v1"
    } else {
        cfg.base_url.trim().trim_end_matches('/')
    };
    let url = if base.ends_with("/chat/completions") {
        base.to_string()
    } else {
        format!("{base}/chat/completions")
    };
    let mut messages = vec![json!({"role": "system", "content": system_prompt})];
    for m in history {
        match m.role.as_str() {
            "user" => {
                if let Some(b64) = &m.image_b64 {
                    messages.push(json!({
                        "role": "user",
                        "content": [
                            { "type": "text", "text": m.text },
                            { "type": "image_url", "image_url": { "url": format!("data:image/jpeg;base64,{b64}") } }
                        ]
                    }));
                } else {
                    messages.push(json!({ "role": "user", "content": m.text }));
                }
            }
            "assistant" => {
                let mut obj = json!({ "role": "assistant", "content": m.text });
                if !m.tool_calls.is_empty() {
                    let tcs: Vec<Value> = m
                        .tool_calls
                        .iter()
                        .map(|tc| {
                            json!({
                                "id": tc.id,
                                "type": "function",
                                "function": {
                                    "name": tc.name,
                                    "arguments": serde_json::to_string(&tc.args).unwrap_or_else(|_| "{}".into())
                                }
                            })
                        })
                        .collect();
                    obj["tool_calls"] = Value::Array(tcs);
                }
                messages.push(obj);
            }
            "tool" => {
                messages.push(json!({
                    "role": "tool",
                    "tool_call_id": m.tool_call_id.clone().unwrap_or_default(),
                    "content": m.text
                }));
                if let Some(b64) = &m.image_b64 {
                    messages.push(json!({
                        "role": "user",
                        "content": [
                            { "type": "text", "text": "Updated screenshot:" },
                            { "type": "image_url", "image_url": { "url": format!("data:image/jpeg;base64,{b64}") } }
                        ]
                    }));
                }
            }
            _ => {}
        }
    }
    let oai_tools: Vec<Value> = tools
        .iter()
        .map(|t| {
            json!({
                "type": "function",
                "function": {
                    "name": t["name"],
                    "description": t["description"],
                    "parameters": t["parameters"]
                }
            })
        })
        .collect();
    let body = json!({
        "model": cfg.model,
        "messages": messages,
        "tools": oai_tools,
        "tool_choice": "auto"
    });
    let key = resolve_api_key(cfg);
    let mut headers = Vec::new();
    if !key.is_empty() {
        headers.push(("Authorization", format!("Bearer {key}")));
    }
    let raw = post_json_curl(&url, &headers, &body, active_pid)?;
    parse_openai_response(&raw)
}

pub fn parse_openai_response(raw: &str) -> Result<ProviderTurn, String> {
    let v: Value = serde_json::from_str(raw).map_err(|e| format!("openai json: {e}"))?;
    if let Some(err) = v
        .get("error")
        .and_then(|e| e.get("message"))
        .and_then(Value::as_str)
    {
        return Err(err.to_string());
    }
    let msg = v
        .get("choices")
        .and_then(Value::as_array)
        .and_then(|a| a.first())
        .and_then(|c| c.get("message"))
        .ok_or("openai response missing choices[0].message")?;
    let text = msg
        .get("content")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let mut tool_calls = Vec::new();
    if let Some(arr) = msg.get("tool_calls").and_then(Value::as_array) {
        for (idx, tc) in arr.iter().enumerate() {
            let id = tc
                .get("id")
                .and_then(Value::as_str)
                .map(String::from)
                .unwrap_or_else(|| format!("call_{idx}"));
            let name = tc
                .get("function")
                .and_then(|f| f.get("name"))
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            let args_raw = tc
                .get("function")
                .and_then(|f| f.get("arguments"))
                .cloned()
                .unwrap_or(Value::Object(Default::default()));
            let args = match args_raw {
                Value::String(s) => serde_json::from_str(&s).unwrap_or(json!({})),
                other => other,
            };
            if !name.is_empty() {
                tool_calls.push(ToolCall { id, name, args });
            }
        }
    }
    Ok(ProviderTurn { text, tool_calls })
}

fn call_anthropic(
    cfg: &AiConfig,
    system_prompt: &str,
    history: &[ChatMessage],
    tools: &[Value],
    active_pid: &Arc<AtomicU32>,
) -> Result<ProviderTurn, String> {
    let base = if cfg.base_url.trim().is_empty() {
        "https://api.anthropic.com"
    } else {
        cfg.base_url.trim().trim_end_matches('/')
    };
    let url = format!("{base}/v1/messages");
    let mut messages = Vec::new();
    for m in history {
        match m.role.as_str() {
            "user" => {
                let mut content = vec![json!({"type":"text","text": m.text})];
                if let Some(b64) = &m.image_b64 {
                    content.push(json!({
                        "type": "image",
                        "source": { "type": "base64", "media_type": "image/jpeg", "data": b64 }
                    }));
                }
                messages.push(json!({"role":"user","content": content}));
            }
            "assistant" => {
                let mut content = Vec::new();
                if !m.text.is_empty() {
                    content.push(json!({"type":"text","text": m.text}));
                }
                for tc in &m.tool_calls {
                    content.push(json!({
                        "type": "tool_use",
                        "id": tc.id,
                        "name": tc.name,
                        "input": tc.args
                    }));
                }
                messages.push(json!({"role":"assistant","content": content}));
            }
            "tool" => {
                let mut content = vec![json!({
                    "type": "tool_result",
                    "tool_use_id": m.tool_call_id.clone().unwrap_or_default(),
                    "content": m.text
                })];
                if let Some(b64) = &m.image_b64 {
                    content.push(json!({
                        "type": "image",
                        "source": { "type": "base64", "media_type": "image/jpeg", "data": b64 }
                    }));
                }
                messages.push(json!({"role":"user","content": content}));
            }
            _ => {}
        }
    }
    let ant_tools: Vec<Value> = tools
        .iter()
        .map(|t| {
            json!({
                "name": t["name"],
                "description": t["description"],
                "input_schema": t["parameters"]
            })
        })
        .collect();
    let body = json!({
        "model": cfg.model,
        "max_tokens": 1024,
        "system": system_prompt,
        "messages": messages,
        "tools": ant_tools
    });
    let key = resolve_api_key(cfg);
    let headers = vec![
        ("x-api-key", key),
        ("anthropic-version", "2023-06-01".to_string()),
    ];
    let raw = post_json_curl(&url, &headers, &body, active_pid)?;
    parse_anthropic_response(&raw)
}

pub fn parse_anthropic_response(raw: &str) -> Result<ProviderTurn, String> {
    let v: Value = serde_json::from_str(raw).map_err(|e| format!("anthropic json: {e}"))?;
    if let Some(err) = v
        .get("error")
        .and_then(|e| e.get("message"))
        .and_then(Value::as_str)
    {
        return Err(err.to_string());
    }
    let mut text = String::new();
    let mut tool_calls = Vec::new();
    if let Some(arr) = v.get("content").and_then(Value::as_array) {
        for (idx, block) in arr.iter().enumerate() {
            match block.get("type").and_then(Value::as_str).unwrap_or("") {
                "text" => {
                    if let Some(t) = block.get("text").and_then(Value::as_str) {
                        if !text.is_empty() {
                            text.push('\n');
                        }
                        text.push_str(t);
                    }
                }
                "tool_use" => {
                    let id = block
                        .get("id")
                        .and_then(Value::as_str)
                        .map(String::from)
                        .unwrap_or_else(|| format!("tu_{idx}"));
                    let name = block
                        .get("name")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_string();
                    let args = block.get("input").cloned().unwrap_or(json!({}));
                    if !name.is_empty() {
                        tool_calls.push(ToolCall { id, name, args });
                    }
                }
                _ => {}
            }
        }
    }
    Ok(ProviderTurn { text, tool_calls })
}

fn call_gemini(
    cfg: &AiConfig,
    system_prompt: &str,
    history: &[ChatMessage],
    tools: &[Value],
    active_pid: &Arc<AtomicU32>,
) -> Result<ProviderTurn, String> {
    let key = resolve_api_key(cfg);
    let url = format!(
        "https://generativelanguage.googleapis.com/v1beta/models/{}:generateContent?key={key}",
        cfg.model
    );
    let mut contents = Vec::new();
    for m in history {
        match m.role.as_str() {
            "user" => {
                let mut parts = vec![json!({"text": m.text})];
                if let Some(b64) = &m.image_b64 {
                    parts.push(json!({
                        "inlineData": { "mimeType": "image/jpeg", "data": b64 }
                    }));
                }
                contents.push(json!({"role":"user","parts": parts}));
            }
            "assistant" => {
                let mut parts = Vec::new();
                if !m.text.is_empty() {
                    parts.push(json!({"text": m.text}));
                }
                for tc in &m.tool_calls {
                    parts.push(json!({
                        "functionCall": { "name": tc.name, "args": tc.args }
                    }));
                }
                contents.push(json!({"role":"model","parts": parts}));
            }
            "tool" => {
                let mut parts = vec![json!({
                    "functionResponse": {
                        "name": m.tool_name.clone().unwrap_or_default(),
                        "response": { "result": m.text }
                    }
                })];
                if let Some(b64) = &m.image_b64 {
                    parts.push(json!({
                        "inlineData": { "mimeType": "image/jpeg", "data": b64 }
                    }));
                }
                contents.push(json!({"role":"user","parts": parts}));
            }
            _ => {}
        }
    }
    let body = json!({
        "systemInstruction": { "parts": [{ "text": system_prompt }] },
        "contents": contents,
        "tools": [{ "functionDeclarations": tools }]
    });
    let raw = post_json_curl(&url, &[], &body, active_pid)?;
    parse_gemini_response(&raw)
}

pub fn parse_gemini_response(raw: &str) -> Result<ProviderTurn, String> {
    let v: Value = serde_json::from_str(raw).map_err(|e| format!("gemini json: {e}"))?;
    if let Some(err) = v
        .get("error")
        .and_then(|e| e.get("message"))
        .and_then(Value::as_str)
    {
        return Err(err.to_string());
    }
    let parts = v
        .get("candidates")
        .and_then(Value::as_array)
        .and_then(|a| a.first())
        .and_then(|c| c.get("content"))
        .and_then(|c| c.get("parts"))
        .and_then(Value::as_array)
        .ok_or("gemini response missing candidates[0].content.parts")?;
    let mut text = String::new();
    let mut tool_calls = Vec::new();
    for (idx, p) in parts.iter().enumerate() {
        if let Some(t) = p.get("text").and_then(Value::as_str) {
            if !text.is_empty() {
                text.push('\n');
            }
            text.push_str(t);
        }
        if let Some(fc) = p.get("functionCall") {
            let name = fc
                .get("name")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            let args = fc.get("args").cloned().unwrap_or(json!({}));
            if !name.is_empty() {
                tool_calls.push(ToolCall {
                    id: format!("gc_{idx}"),
                    name,
                    args,
                });
            }
        }
    }
    Ok(ProviderTurn { text, tool_calls })
}

fn call_ollama(
    cfg: &AiConfig,
    system_prompt: &str,
    history: &[ChatMessage],
    tools: &[Value],
    active_pid: &Arc<AtomicU32>,
) -> Result<ProviderTurn, String> {
    let base = if cfg.base_url.trim().is_empty() {
        "http://127.0.0.1:11434"
    } else {
        cfg.base_url.trim().trim_end_matches('/')
    };
    let url = format!("{base}/api/chat");
    let mut messages = vec![json!({"role":"system","content": system_prompt})];
    for m in history {
        let mut msg = json!({"role": m.role, "content": m.text});
        if let Some(b64) = &m.image_b64 {
            msg["images"] = json!([b64]);
        }
        messages.push(msg);
    }
    let oai_tools: Vec<Value> = tools
        .iter()
        .map(|t| {
            json!({
                "type": "function",
                "function": {
                    "name": t["name"],
                    "description": t["description"],
                    "parameters": t["parameters"]
                }
            })
        })
        .collect();
    let body = json!({
        "model": cfg.model,
        "stream": false,
        "messages": messages,
        "tools": oai_tools
    });
    let raw = post_json_curl(&url, &[], &body, active_pid)?;
    parse_ollama_response(&raw)
}

pub fn parse_ollama_response(raw: &str) -> Result<ProviderTurn, String> {
    let v: Value = serde_json::from_str(raw).map_err(|e| format!("ollama json: {e}"))?;
    let msg = v.get("message").ok_or("ollama response missing message")?;
    let text = msg
        .get("content")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let mut tool_calls = Vec::new();
    if let Some(arr) = msg.get("tool_calls").and_then(Value::as_array) {
        for (idx, tc) in arr.iter().enumerate() {
            let name = tc
                .get("function")
                .and_then(|f| f.get("name"))
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            let args = tc
                .get("function")
                .and_then(|f| f.get("arguments"))
                .cloned()
                .unwrap_or(json!({}));
            if !name.is_empty() {
                tool_calls.push(ToolCall {
                    id: format!("ol_{idx}"),
                    name,
                    args,
                });
            }
        }
    }
    Ok(ProviderTurn { text, tool_calls })
}

pub fn parse_cli_json_envelope(raw: &str) -> Result<ProviderTurn, String> {
    let trimmed = raw.trim();
    let json_slice = if let Some(start) = trimmed.find('{') {
        if let Some(end) = trimmed.rfind('}') {
            &trimmed[start..=end]
        } else {
            trimmed
        }
    } else {
        return Ok(ProviderTurn {
            text: trimmed.to_string(),
            tool_calls: Vec::new(),
        });
    };
    let Ok(v) = serde_json::from_str::<Value>(json_slice) else {
        return Ok(ProviderTurn {
            text: trimmed.to_string(),
            tool_calls: Vec::new(),
        });
    };
    let text = v
        .get("message")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let mut tool_calls = Vec::new();
    if let Some(arr) = v.get("tool_calls").and_then(Value::as_array) {
        for (idx, tc) in arr.iter().enumerate() {
            let name = tc
                .get("name")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            let args = tc.get("args").cloned().unwrap_or(json!({}));
            if !name.is_empty() {
                tool_calls.push(ToolCall {
                    id: format!("cli_{idx}"),
                    name,
                    args,
                });
            }
        }
    }
    Ok(ProviderTurn { text, tool_calls })
}

fn call_cli_provider(
    cfg: &AiConfig,
    system_prompt: &str,
    history: &[ChatMessage],
    tools: &[Value],
    latest_jpg: Option<&[u8]>,
    active_pid: &Arc<AtomicU32>,
) -> Result<ProviderTurn, String> {
    let run_dir = env::var_os("XDG_RUNTIME_DIR")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("/tmp"));
    let seq = TMP_REQ_SEQ.fetch_add(1, Ordering::Relaxed);
    let img_path = run_dir.join(format!("strawhat-ai-img-{}-{seq}.jpg", std::process::id()));
    let has_img = if let Some(jpg) = latest_jpg {
        fs::write(&img_path, jpg).is_ok()
    } else {
        false
    };

    let mut prompt = format!(
        "{system_prompt}\n\nAvailable tools:\n{}\n\nConversation:\n",
        serde_json::to_string(tools).unwrap_or_default()
    );
    for m in history {
        prompt.push_str(&format!("[{}] {}\n", m.role, m.text));
    }
    if has_img {
        prompt.push_str(&format!(
            "\nCurrent screenshot file: {}\n",
            img_path.display()
        ));
    }

    let mut cmd = match cfg.provider.to_ascii_lowercase().as_str() {
        "codex-cli" => {
            let mut c = Command::new("codex");
            c.arg("exec");
            if has_img {
                c.arg("-i").arg(&img_path);
            }
            c.arg(&prompt);
            c
        }
        "claude-cli" => {
            let mut c = Command::new("claude");
            c.args(["-p", "--output-format", "text"]).arg(&prompt);
            c
        }
        "gemini-cli" => {
            let mut c = Command::new("gemini");
            c.arg("-p").arg(&prompt);
            c
        }
        _ => {
            let tpl = cfg.custom_cli_cmd.trim();
            if tpl.is_empty() {
                let _ = fs::remove_file(&img_path);
                return Err("custom_cli_cmd is empty".to_string());
            }
            let escaped_p = prompt.replace('\'', "'\\''");
            let escaped_i = img_path.to_string_lossy().replace('\'', "'\\''");
            let full = tpl
                .replace("{prompt}", &format!("'{escaped_p}'"))
                .replace("{image}", &format!("'{escaped_i}'"));
            let mut c = Command::new("sh");
            c.args(["-c", &full]);
            c
        }
    };

    cmd.stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let child = cmd.spawn().map_err(|e| {
        let _ = fs::remove_file(&img_path);
        format!("CLI provider '{}' failed to spawn: {e}", cfg.provider)
    })?;
    active_pid.store(child.id(), Ordering::Relaxed);
    let out = child.wait_with_output();
    active_pid.store(0, Ordering::Relaxed);
    if has_img {
        let _ = fs::remove_file(&img_path);
    }
    let out = out.map_err(|e| format!("CLI provider wait failed: {e}"))?;
    if !out.status.success() {
        return Err(String::from_utf8_lossy(&out.stderr).trim().to_string());
    }
    let stdout = String::from_utf8_lossy(&out.stdout);
    parse_cli_json_envelope(&stdout)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base64_encodes_correctly() {
        assert_eq!(base64_encode(b""), "");
        assert_eq!(base64_encode(b"f"), "Zg==");
        assert_eq!(base64_encode(b"fo"), "Zm8=");
        assert_eq!(base64_encode(b"foo"), "Zm9v");
        assert_eq!(base64_encode(b"strawhat"), "c3RyYXdoYXQ=");
    }

    #[test]
    fn parses_all_provider_tool_formats() {
        let oai = r#"{"choices":[{"message":{"content":"Clicking","tool_calls":[{"id":"c1","function":{"name":"mouse_click","arguments":"{\"x\":100,\"y\":200}"}}]}}]}"#;
        let t1 = parse_openai_response(oai).unwrap();
        assert_eq!(t1.text, "Clicking");
        assert_eq!(t1.tool_calls[0].name, "mouse_click");
        assert_eq!(t1.tool_calls[0].args["x"], 100);

        let ant = r#"{"content":[{"type":"text","text":"Hi"},{"type":"tool_use","id":"u1","name":"draw_circle","input":{"cx":50,"cy":60,"r":20}}]}"#;
        let t2 = parse_anthropic_response(ant).unwrap();
        assert_eq!(t2.tool_calls[0].name, "draw_circle");
        assert_eq!(t2.tool_calls[0].args["r"], 20);

        let gem = r#"{"candidates":[{"content":{"parts":[{"text":"Ok"},{"functionCall":{"name":"finish","args":{"message":"Done"}}}]}}]}"#;
        let t3 = parse_gemini_response(gem).unwrap();
        assert_eq!(t3.tool_calls[0].name, "finish");

        let cli = "Sure!\n```json\n{\"message\":\"Checking\",\"tool_calls\":[{\"name\":\"draw_arrow\",\"args\":{\"x1\":1,\"y1\":2,\"x2\":3,\"y2\":4}}]}\n```";
        let t4 = parse_cli_json_envelope(cli).unwrap();
        assert_eq!(t4.text, "Checking");
        assert_eq!(t4.tool_calls[0].name, "draw_arrow");
    }
}
