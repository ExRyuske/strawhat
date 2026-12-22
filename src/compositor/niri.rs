use super::{CompositorBackend, MonitorInfo, WindowInfo, WorkspaceInfo};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::env;
use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::UnixStream;
use std::path::PathBuf;
use std::time::Duration;

pub struct NiriBackend {
    socket_path: PathBuf,
}

impl NiriBackend {
    pub fn detect() -> Option<Self> {
        let sock = env::var("NIRI_SOCKET").ok()?;
        if sock.is_empty() {
            return None;
        }
        let path = PathBuf::from(sock);
        if path.exists() {
            Some(Self { socket_path: path })
        } else {
            None
        }
    }

    fn niri_call(&self, request: &Value) -> Result<Value, String> {
        let mut stream = UnixStream::connect(&self.socket_path)
            .map_err(|e| format!("connect NIRI_SOCKET {}: {e}", self.socket_path.display()))?;
        let _ = stream.set_read_timeout(Some(Duration::from_millis(800)));
        let _ = stream.set_write_timeout(Some(Duration::from_millis(400)));
        let mut bytes = serde_json::to_vec(request).map_err(|e| e.to_string())?;
        bytes.push(b'\n');
        stream.write_all(&bytes).map_err(|e| e.to_string())?;
        let _ = stream.flush();

        let mut reader = BufReader::new(stream);
        let mut line = String::new();
        reader.read_line(&mut line).map_err(|e| e.to_string())?;
        let parsed: Value = serde_json::from_str(line.trim()).map_err(|e| e.to_string())?;
        if let Some(err) = parsed.get("Err") {
            return Err(err.to_string());
        }
        Ok(parsed.get("Ok").cloned().unwrap_or(Value::Null))
    }
}

impl CompositorBackend for NiriBackend {
    fn name(&self) -> &'static str {
        "niri"
    }

    fn monitors(&self) -> Vec<MonitorInfo> {
        let Ok(ok) = self.niri_call(&json!("Outputs")) else {
            return Vec::new();
        };
        let Some(outputs) = ok.get("Outputs").and_then(Value::as_object) else {
            return Vec::new();
        };
        outputs
            .iter()
            .map(|(name, o)| {
                let logical = o.get("logical");
                MonitorInfo {
                    name: name.clone(),
                    x: logical
                        .and_then(|l| l.get("x"))
                        .and_then(Value::as_i64)
                        .unwrap_or(0) as i32,
                    y: logical
                        .and_then(|l| l.get("y"))
                        .and_then(Value::as_i64)
                        .unwrap_or(0) as i32,
                    width: logical
                        .and_then(|l| l.get("width"))
                        .and_then(Value::as_i64)
                        .unwrap_or(0) as i32,
                    height: logical
                        .and_then(|l| l.get("height"))
                        .and_then(Value::as_i64)
                        .unwrap_or(0) as i32,
                    reserved: [0; 4],
                    scale: logical
                        .and_then(|l| l.get("scale"))
                        .and_then(Value::as_f64)
                        .unwrap_or(1.0),
                    focused: false,
                }
            })
            .collect()
    }

    fn workspaces(&self) -> Vec<WorkspaceInfo> {
        let windows = self.windows();
        let Ok(ok) = self.niri_call(&json!("Workspaces")) else {
            return Vec::new();
        };
        let Some(arr) = ok.get("Workspaces").and_then(Value::as_array) else {
            return Vec::new();
        };
        arr.iter()
            .map(|w| {
                let id = w.get("id").and_then(Value::as_u64).unwrap_or(0).to_string();
                let name = w
                    .get("name")
                    .and_then(Value::as_str)
                    .map(String::from)
                    .unwrap_or_else(|| {
                        w.get("idx")
                            .and_then(Value::as_u64)
                            .map(|i| i.to_string())
                            .unwrap_or_else(|| id.clone())
                    });
                let count = windows.iter().filter(|win| win.workspace_id == id).count();
                WorkspaceInfo {
                    id,
                    name,
                    monitor: w
                        .get("output")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_string(),
                    active: w.get("is_active").and_then(Value::as_bool).unwrap_or(false),
                    window_count: count,
                }
            })
            .collect()
    }

    fn windows(&self) -> Vec<WindowInfo> {
        let ws_map: HashMap<u64, (String, String)> = self
            .niri_call(&json!("Workspaces"))
            .ok()
            .and_then(|ok| ok.get("Workspaces").and_then(Value::as_array).cloned())
            .map(|arr| {
                arr.into_iter()
                    .filter_map(|w| {
                        let id = w.get("id").and_then(Value::as_u64)?;
                        let name = w
                            .get("name")
                            .and_then(Value::as_str)
                            .map(String::from)
                            .unwrap_or_else(|| {
                                w.get("idx")
                                    .and_then(Value::as_u64)
                                    .map(|i| i.to_string())
                                    .unwrap_or_else(|| id.to_string())
                            });
                        let mon = w
                            .get("output")
                            .and_then(Value::as_str)
                            .unwrap_or("")
                            .to_string();
                        Some((id, (name, mon)))
                    })
                    .collect()
            })
            .unwrap_or_default();

        let Ok(ok) = self.niri_call(&json!("Windows")) else {
            return Vec::new();
        };
        let Some(arr) = ok.get("Windows").and_then(Value::as_array) else {
            return Vec::new();
        };
        let mut out: Vec<WindowInfo> = arr
            .iter()
            .map(|w| {
                let id = w.get("id").and_then(Value::as_u64).unwrap_or(0);
                let ws_id = w.get("workspace_id").and_then(Value::as_u64).unwrap_or(0);
                let (ws_name, mon) = ws_map
                    .get(&ws_id)
                    .cloned()
                    .unwrap_or_else(|| (ws_id.to_string(), String::new()));
                let app_id = w
                    .get("app_id")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string();
                let title = w
                    .get("title")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string();
                let size = w.get("layout").and_then(|l| l.get("window_size"));
                let width = size
                    .and_then(|s| s.get(0))
                    .and_then(Value::as_i64)
                    .unwrap_or(800) as i32;
                let height = size
                    .and_then(|s| s.get(1))
                    .and_then(Value::as_i64)
                    .unwrap_or(600) as i32;
                WindowInfo {
                    id: id.to_string(),
                    stable_id: None,
                    title: if title.is_empty() {
                        app_id.clone()
                    } else {
                        title
                    },
                    app_id,
                    workspace_id: ws_id.to_string(),
                    workspace_name: ws_name,
                    monitor: mon,
                    x: 0,
                    y: 0,
                    width,
                    height,
                    floating: w
                        .get("is_floating")
                        .and_then(Value::as_bool)
                        .unwrap_or(false),
                    focused: w
                        .get("is_focused")
                        .and_then(Value::as_bool)
                        .unwrap_or(false),
                    minimized: false,
                    fullscreen: false,
                    pid: w.get("pid").and_then(Value::as_i64).unwrap_or(0) as i32,
                }
            })
            .collect();
        out.sort_by_key(|w| !w.focused);
        out
    }

    fn focus_window(&self, id: &str) -> Result<(), String> {
        let num: u64 = id
            .parse()
            .map_err(|_| format!("invalid niri window id: {id}"))?;
        self.niri_call(&json!({"Action": {"FocusWindow": {"id": num}}}))?;
        Ok(())
    }

    fn close_window(&self, id: &str) -> Result<(), String> {
        let num: u64 = id
            .parse()
            .map_err(|_| format!("invalid niri window id: {id}"))?;
        self.niri_call(&json!({"Action": {"CloseWindow": {"id": num}}}))?;
        Ok(())
    }

    fn switch_workspace(&self, id: &str) -> Result<(), String> {
        let num: u64 = id
            .parse()
            .map_err(|_| format!("invalid niri workspace id: {id}"))?;
        self.niri_call(&json!({"Action": {"FocusWorkspace": {"reference": {"Id": num}}}}))?;
        Ok(())
    }

    fn get_zoom(&self) -> Option<f64> {
        None
    }

    fn set_zoom(&self, _factor: f64) -> Result<bool, String> {
        Ok(false)
    }
}
