use super::{CompositorBackend, MonitorInfo, WindowInfo, WorkspaceInfo};
use serde_json::Value;
use std::env;
use std::io::{Read, Write};
use std::os::unix::net::UnixStream;
use std::path::PathBuf;
use std::time::Duration;

const I3_IPC_MAGIC: &[u8; 6] = b"i3-ipc";
const MSG_RUN_COMMAND: u32 = 0;
const MSG_GET_WORKSPACES: u32 = 1;
const MSG_GET_OUTPUTS: u32 = 3;
const MSG_GET_TREE: u32 = 4;

pub struct SwayBackend {
    socket_path: PathBuf,
}

impl SwayBackend {
    pub fn detect() -> Option<Self> {
        let sock = env::var("SWAYSOCK").ok()?;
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

    fn ipc_call(&self, msg_type: u32, payload: &str) -> Result<String, String> {
        let mut stream = UnixStream::connect(&self.socket_path)
            .map_err(|e| format!("connect SWAYSOCK {}: {e}", self.socket_path.display()))?;
        let _ = stream.set_read_timeout(Some(Duration::from_millis(800)));
        let _ = stream.set_write_timeout(Some(Duration::from_millis(400)));

        let bytes = payload.as_bytes();
        let mut header = [0u8; 14];
        header[..6].copy_from_slice(I3_IPC_MAGIC);
        header[6..10].copy_from_slice(&(bytes.len() as u32).to_ne_bytes());
        header[10..14].copy_from_slice(&msg_type.to_ne_bytes());
        stream.write_all(&header).map_err(|e| e.to_string())?;
        if !bytes.is_empty() {
            stream.write_all(bytes).map_err(|e| e.to_string())?;
        }
        let _ = stream.flush();

        let mut resp_header = [0u8; 14];
        stream
            .read_exact(&mut resp_header)
            .map_err(|e| format!("read sway header: {e}"))?;
        if &resp_header[..6] != I3_IPC_MAGIC {
            return Err("invalid sway IPC magic".to_string());
        }
        let len = u32::from_ne_bytes(resp_header[6..10].try_into().unwrap()) as usize;
        let mut body = vec![0u8; len];
        stream
            .read_exact(&mut body)
            .map_err(|e| format!("read sway body: {e}"))?;
        String::from_utf8(body).map_err(|e| e.to_string())
    }

    fn collect_windows(
        node: &Value,
        current_ws: &str,
        current_mon: &str,
        out: &mut Vec<WindowInfo>,
    ) {
        let node_type = node.get("type").and_then(Value::as_str).unwrap_or("");
        let mon = if node_type == "output" {
            node.get("name")
                .and_then(Value::as_str)
                .unwrap_or(current_mon)
        } else {
            current_mon
        };
        let ws = if node_type == "workspace" {
            node.get("name")
                .and_then(Value::as_str)
                .unwrap_or(current_ws)
        } else {
            current_ws
        };

        let is_con = node_type == "con" || node_type == "floating_con";
        let has_children = node
            .get("nodes")
            .and_then(Value::as_array)
            .map(|a| !a.is_empty())
            .unwrap_or(false)
            || node
                .get("floating_nodes")
                .and_then(Value::as_array)
                .map(|a| !a.is_empty())
                .unwrap_or(false);

        if is_con && !has_children && !ws.starts_with("__i3") {
            let id = node.get("id").and_then(Value::as_i64).unwrap_or(0);
            if id != 0 && (node.get("pid").is_some() || node.get("app_id").is_some()) {
                let name = node.get("name").and_then(Value::as_str).unwrap_or("");
                let app_id = node
                    .get("app_id")
                    .and_then(Value::as_str)
                    .filter(|s| !s.is_empty())
                    .or_else(|| {
                        node.get("window_properties")
                            .and_then(|wp| wp.get("class"))
                            .and_then(Value::as_str)
                    })
                    .unwrap_or("");
                let rect = node.get("rect");
                let x = rect
                    .and_then(|r| r.get("x"))
                    .and_then(Value::as_i64)
                    .unwrap_or(0) as i32;
                let y = rect
                    .and_then(|r| r.get("y"))
                    .and_then(Value::as_i64)
                    .unwrap_or(0) as i32;
                let w = rect
                    .and_then(|r| r.get("width"))
                    .and_then(Value::as_i64)
                    .unwrap_or(0) as i32;
                let h = rect
                    .and_then(|r| r.get("height"))
                    .and_then(Value::as_i64)
                    .unwrap_or(0) as i32;
                let focused = node
                    .get("focused")
                    .and_then(Value::as_bool)
                    .unwrap_or(false);

                out.push(WindowInfo {
                    id: id.to_string(),
                    stable_id: None,
                    title: if name.is_empty() {
                        app_id.to_string()
                    } else {
                        name.to_string()
                    },
                    app_id: app_id.to_string(),
                    workspace_id: ws.to_string(),
                    workspace_name: ws.to_string(),
                    monitor: mon.to_string(),
                    x,
                    y,
                    width: w,
                    height: h,
                    floating: node_type == "floating_con",
                    focused,
                    minimized: ws == "__i3_scratch",
                    fullscreen: false,
                    pid: node.get("pid").and_then(Value::as_i64).unwrap_or(0) as i32,
                });
            }
        }

        if let Some(arr) = node.get("nodes").and_then(Value::as_array) {
            for child in arr {
                Self::collect_windows(child, ws, mon, out);
            }
        }
        if let Some(arr) = node.get("floating_nodes").and_then(Value::as_array) {
            for child in arr {
                Self::collect_windows(child, ws, mon, out);
            }
        }
    }
}

impl CompositorBackend for SwayBackend {
    fn name(&self) -> &'static str {
        "sway"
    }

    fn has_native_titlebars(&self) -> bool {
        true
    }

    fn monitors(&self) -> Vec<MonitorInfo> {
        let Ok(raw) = self.ipc_call(MSG_GET_OUTPUTS, "") else {
            return Vec::new();
        };
        let Ok(arr) = serde_json::from_str::<Vec<Value>>(&raw) else {
            return Vec::new();
        };
        arr.into_iter()
            .filter(|o| o.get("active").and_then(Value::as_bool).unwrap_or(false))
            .map(|o| {
                let rect = o.get("rect");
                MonitorInfo {
                    name: o
                        .get("name")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_string(),
                    x: rect
                        .and_then(|r| r.get("x"))
                        .and_then(Value::as_i64)
                        .unwrap_or(0) as i32,
                    y: rect
                        .and_then(|r| r.get("y"))
                        .and_then(Value::as_i64)
                        .unwrap_or(0) as i32,
                    width: rect
                        .and_then(|r| r.get("width"))
                        .and_then(Value::as_i64)
                        .unwrap_or(0) as i32,
                    height: rect
                        .and_then(|r| r.get("height"))
                        .and_then(Value::as_i64)
                        .unwrap_or(0) as i32,
                    reserved: [0; 4],
                    scale: o.get("scale").and_then(Value::as_f64).unwrap_or(1.0),
                    focused: o.get("focused").and_then(Value::as_bool).unwrap_or(false),
                }
            })
            .collect()
    }

    fn workspaces(&self) -> Vec<WorkspaceInfo> {
        let windows = self.windows();
        let Ok(raw) = self.ipc_call(MSG_GET_WORKSPACES, "") else {
            return Vec::new();
        };
        let Ok(arr) = serde_json::from_str::<Vec<Value>>(&raw) else {
            return Vec::new();
        };
        arr.into_iter()
            .map(|w| {
                let name = w
                    .get("name")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string();
                let count = windows
                    .iter()
                    .filter(|win| win.workspace_name == name)
                    .count();
                WorkspaceInfo {
                    id: name.clone(),
                    name,
                    monitor: w
                        .get("output")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_string(),
                    active: w.get("focused").and_then(Value::as_bool).unwrap_or(false)
                        || w.get("visible").and_then(Value::as_bool).unwrap_or(false),
                    window_count: count,
                }
            })
            .collect()
    }

    fn windows(&self) -> Vec<WindowInfo> {
        let Ok(raw) = self.ipc_call(MSG_GET_TREE, "") else {
            return Vec::new();
        };
        let Ok(tree) = serde_json::from_str::<Value>(&raw) else {
            return Vec::new();
        };
        let mut out = Vec::new();
        Self::collect_windows(&tree, "", "", &mut out);
        out.sort_by_key(|w| !w.focused);
        out
    }

    fn focus_window(&self, id: &str) -> Result<(), String> {
        self.ipc_call(MSG_RUN_COMMAND, &format!("[con_id={id}] focus"))?;
        Ok(())
    }

    fn close_window(&self, id: &str) -> Result<(), String> {
        self.ipc_call(MSG_RUN_COMMAND, &format!("[con_id={id}] kill"))?;
        Ok(())
    }

    fn switch_workspace(&self, id: &str) -> Result<(), String> {
        let escaped = id.replace('"', "\\\"");
        self.ipc_call(MSG_RUN_COMMAND, &format!("workspace \"{escaped}\""))?;
        Ok(())
    }

    fn move_window_to_workspace(
        &self,
        id: &str,
        workspace: &str,
        _silent: bool,
    ) -> Result<(), String> {
        let escaped = workspace.replace('"', "\\\"");
        if workspace.contains("minimized") {
            self.ipc_call(MSG_RUN_COMMAND, &format!("[con_id={id}] move scratchpad"))?;
        } else {
            self.ipc_call(
                MSG_RUN_COMMAND,
                &format!("[con_id={id}] move container to workspace \"{escaped}\""),
            )?;
        }
        Ok(())
    }

    fn set_window_floating(&self, id: &str, floating: bool) -> Result<(), String> {
        let state = if floating { "enable" } else { "disable" };
        self.ipc_call(MSG_RUN_COMMAND, &format!("[con_id={id}] floating {state}"))?;
        Ok(())
    }

    fn set_window_geometry(&self, id: &str, x: i32, y: i32, w: i32, h: i32) -> Result<(), String> {
        self.ipc_call(
            MSG_RUN_COMMAND,
            &format!(
                "[con_id={id}] resize set {} px {} px, move position {x} px {y} px",
                w.max(120),
                h.max(80)
            ),
        )?;
        Ok(())
    }

    fn get_zoom(&self) -> Option<f64> {
        None
    }

    fn set_zoom(&self, _factor: f64) -> Result<bool, String> {
        Ok(false)
    }
}
