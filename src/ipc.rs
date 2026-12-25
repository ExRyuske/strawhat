use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::env;
use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::PathBuf;
use std::time::Duration;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum SnapZoneArg {
    Left,
    Right,
    Top,
    Bottom,
    TopLeft,
    TopRight,
    BottomLeft,
    BottomRight,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", tag = "type")]
pub enum WindowAction {
    Maximize,
    RestoreOrMinimize,
    MinimizeActive,
    MinimizeId { id: String },
    CloseId { id: String },
    MaximizeId { id: String },
    SnapLeft,
    SnapRight,
    SnapZone { zone: SnapZoneArg },
    SnapAtCursor,
    Center,
    Cycle,
    Close,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "cmd", rename_all = "snake_case")]
pub enum IpcCommand {
    SuperTap,
    OpenOverview,
    OverviewWorkspace {
        index: usize,
    },
    OpenApps,
    OpenSettings {
        #[serde(default)]
        tab: Option<String>,
    },
    Switcher {
        reverse: bool,
        hold: bool,
        #[serde(default)]
        same_app: bool,
    },
    SwitcherClick,
    Close,
    Search {
        query: String,
    },
    Window {
        action: WindowAction,
    },
    ZoomIn,
    ZoomOut,
    ZoomReset,
    ScreenshotRegion,
    ScreenshotOcr,
    ScreenshotFull,
    OcrFull,
    DragUpdate {
        x: i32,
        y: i32,
    },
    DragEnd,
    WallpaperReload,
    AiToggle,
    AiAsk {
        prompt: String,
    },
    AiStop,
    AiClear,
    AiListen {
        mode: String,
    },
    AiAnnotate {
        json: String,
    },
    AiStatus,
    Status,
    Quit,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct IpcResponse {
    pub ok: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub data: Option<Value>,
}

impl IpcResponse {
    pub fn ok_msg(msg: impl Into<String>) -> Self {
        Self {
            ok: true,
            message: Some(msg.into()),
            data: None,
        }
    }

    pub fn ok_data(data: Value) -> Self {
        Self {
            ok: true,
            message: None,
            data: Some(data),
        }
    }

    pub fn err(msg: impl Into<String>) -> Self {
        Self {
            ok: false,
            message: Some(msg.into()),
            data: None,
        }
    }
}

pub fn socket_path() -> PathBuf {
    if let Ok(xdg) = env::var("XDG_RUNTIME_DIR") {
        if !xdg.is_empty() {
            return PathBuf::from(xdg).join("strawhat.sock");
        }
    }
    let uid = rustix::process::getuid().as_raw();
    PathBuf::from(format!("/tmp/strawhat-{uid}.sock"))
}

pub fn bind_listener() -> Result<(UnixListener, PathBuf), String> {
    let path = socket_path();
    if path.exists() {
        match UnixStream::connect(&path) {
            Ok(_) => {
                return Err(format!(
                    "strawhat daemon already running on {}",
                    path.display()
                ));
            }
            Err(_) => {
                let _ = fs::remove_file(&path);
            }
        }
    }
    if let Some(parent) = path.parent() {
        let _ = fs::create_dir_all(parent);
    }
    let listener = UnixListener::bind(&path)
        .map_err(|e| format!("failed to bind IPC socket {}: {e}", path.display()))?;
    listener
        .set_nonblocking(true)
        .map_err(|e| format!("failed to set IPC socket nonblocking: {e}"))?;
    Ok((listener, path))
}

pub fn send_command(cmd: &IpcCommand) -> Result<IpcResponse, String> {
    let path = socket_path();
    let mut stream = UnixStream::connect(&path).map_err(|e| {
        format!(
            "failed to connect to strawhat daemon ({}): {e}",
            path.display()
        )
    })?;
    let _ = stream.set_read_timeout(Some(Duration::from_secs(30)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(5)));

    let mut payload = serde_json::to_vec(cmd).map_err(|e| format!("serialize command: {e}"))?;
    payload.push(b'\n');
    stream
        .write_all(&payload)
        .map_err(|e| format!("write IPC command: {e}"))?;
    let _ = stream.flush();

    let mut reader = BufReader::new(stream);
    let mut line = String::new();
    let n = reader
        .read_line(&mut line)
        .map_err(|e| format!("read IPC response: {e}"))?;
    if n == 0 {
        return Err("IPC daemon closed connection without response".to_string());
    }
    serde_json::from_str(line.trim()).map_err(|e| format!("invalid IPC response: {e}"))
}

pub fn read_command(stream: &mut UnixStream) -> Option<IpcCommand> {
    let _ = stream.set_read_timeout(Some(Duration::from_millis(250)));
    let _ = stream.set_write_timeout(Some(Duration::from_millis(500)));
    let mut reader = BufReader::new(stream);
    let mut line = String::new();
    let n = reader.read_line(&mut line).ok()?;
    if n == 0 {
        return None;
    }
    serde_json::from_str(line.trim()).ok()
}

pub fn write_response(stream: &mut UnixStream, resp: &IpcResponse) {
    if let Ok(mut buf) = serde_json::to_vec(resp) {
        buf.push(b'\n');
        let _ = stream.write_all(&buf);
        let _ = stream.flush();
    }
}
