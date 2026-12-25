use super::{CompositorBackend, MonitorInfo, WindowInfo, WorkspaceInfo};
use serde::Deserialize;
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::env;
use std::fs;
use std::io::{Read, Write};
use std::net::Shutdown;
use std::os::unix::net::UnixStream;
use std::path::PathBuf;
use std::time::{Duration, Instant};

pub struct HyprlandBackend {
    socket_path: PathBuf,
    lua_mode: Cell<Option<bool>>,
    monitors_cache: RefCell<Option<(Instant, Vec<HyprMonitor>)>>,
}

#[derive(Debug, Clone, Deserialize)]
struct HyprMonitor {
    #[serde(default)]
    id: i64,
    name: String,
    #[serde(default)]
    x: i32,
    #[serde(default)]
    y: i32,
    #[serde(default)]
    width: i32,
    #[serde(default)]
    height: i32,
    #[serde(default)]
    reserved: [i32; 4],
    #[serde(default = "default_scale")]
    scale: f64,
    #[serde(default)]
    focused: bool,
    #[serde(default, rename = "activeWorkspace")]
    active_workspace: Option<HyprWsRef>,
}

fn default_scale() -> f64 {
    1.0
}

#[derive(Debug, Clone, Deserialize)]
struct HyprWsRef {
    #[serde(default)]
    id: Option<i64>,
    #[serde(default)]
    name: String,
}

#[derive(Debug, Deserialize)]
struct HyprWorkspace {
    #[serde(default)]
    id: Option<i64>,
    #[serde(default, rename = "type")]
    ws_type: String,
    name: String,
    #[serde(default)]
    monitor: String,
    #[serde(default)]
    windows: usize,
}

#[derive(Debug, Deserialize)]
struct HyprClient {
    address: String,
    #[serde(default)]
    mapped: bool,
    #[serde(default)]
    hidden: bool,
    #[serde(default)]
    at: [i32; 2],
    #[serde(default)]
    size: [i32; 2],
    #[serde(default)]
    workspace: Option<HyprWsRef>,
    #[serde(default)]
    monitor: i64,
    #[serde(default)]
    floating: bool,
    #[serde(default)]
    fullscreen: i64,
    #[serde(default)]
    pid: i32,
    #[serde(default)]
    class: String,
    #[serde(default)]
    title: String,
    #[serde(default, rename = "focusHistoryID")]
    focus_history_id: i64,
    #[serde(default, rename = "stableId")]
    stable_id: String,
}

#[derive(Debug, Deserialize)]
struct HyprOption {
    #[serde(default)]
    float: f64,
}

#[derive(Debug, Deserialize)]
struct HyprCursorPos {
    #[serde(default)]
    x: i32,
    #[serde(default)]
    y: i32,
}

impl HyprlandBackend {
    pub fn detect() -> Option<Self> {
        let runtime = env::var("XDG_RUNTIME_DIR").ok()?;
        let hypr_dir = PathBuf::from(&runtime).join("hypr");
        if let Ok(sig) = env::var("HYPRLAND_INSTANCE_SIGNATURE") {
            if !sig.is_empty() {
                let candidate = hypr_dir.join(&sig).join(".socket.sock");
                if candidate.exists() {
                    return Some(Self {
                        socket_path: candidate,
                        lua_mode: Cell::new(None),
                        monitors_cache: RefCell::new(None),
                    });
                }
            }
        }
        // Fallback: pick the most recently modified instance socket if env var was omitted
        let entries = fs::read_dir(&hypr_dir).ok()?;
        let mut best: Option<(std::time::SystemTime, PathBuf)> = None;
        for entry in entries.flatten() {
            let sock = entry.path().join(".socket.sock");
            if sock.exists() {
                if let Ok(meta) = entry.metadata() {
                    let mtime = meta.modified().unwrap_or(std::time::SystemTime::UNIX_EPOCH);
                    if best.as_ref().map(|(t, _)| mtime > *t).unwrap_or(true) {
                        best = Some((mtime, sock));
                    }
                }
            }
        }
        best.map(|(_, socket_path)| Self {
            socket_path,
            lua_mode: Cell::new(None),
            monitors_cache: RefCell::new(None),
        })
    }

    fn hypr_cmd(&self, cmd: &str) -> Result<String, String> {
        let mut stream = UnixStream::connect(&self.socket_path).map_err(|e| {
            format!(
                "connect Hyprland socket {}: {e}",
                self.socket_path.display()
            )
        })?;
        let _ = stream.set_read_timeout(Some(Duration::from_millis(800)));
        let _ = stream.set_write_timeout(Some(Duration::from_millis(400)));
        stream
            .write_all(cmd.as_bytes())
            .map_err(|e| format!("write Hyprland cmd: {e}"))?;
        let _ = stream.shutdown(Shutdown::Write);
        let mut out = String::new();
        stream
            .read_to_string(&mut out)
            .map_err(|e| format!("read Hyprland response: {e}"))?;
        Ok(out)
    }

    fn exec_lua_or_legacy(&self, lua_code: &str, legacy_cmd: &str) -> Result<(), String> {
        if self.lua_mode.get() != Some(false) {
            let res = self.hypr_cmd(&format!("eval {lua_code}"))?;
            let trimmed = res.trim();
            if trimmed == "ok" || trimmed.is_empty() {
                self.lua_mode.set(Some(true));
                return Ok(());
            }
            if !trimmed.to_ascii_lowercase().contains("unknown request") {
                self.lua_mode.set(Some(true));
                return Err(trimmed.to_string());
            }
            self.lua_mode.set(Some(false));
        }
        let res = self.hypr_cmd(legacy_cmd)?;
        let trimmed = res.trim();
        if trimmed == "ok" || trimmed.is_empty() {
            Ok(())
        } else {
            Err(trimmed.to_string())
        }
    }

    fn cached_monitors_raw(&self) -> Vec<HyprMonitor> {
        if let Some((when, ref cached)) = *self.monitors_cache.borrow() {
            if when.elapsed() < Duration::from_millis(150) {
                return cached.clone();
            }
        }
        let Ok(raw) = self.hypr_cmd("j/monitors") else {
            return Vec::new();
        };
        let Ok(list) = serde_json::from_str::<Vec<HyprMonitor>>(&raw) else {
            return Vec::new();
        };
        *self.monitors_cache.borrow_mut() = Some((Instant::now(), list.clone()));
        list
    }

    fn monitor_names_by_id(&self) -> HashMap<i64, String> {
        self.cached_monitors_raw()
            .into_iter()
            .map(|m| (m.id, m.name))
            .collect()
    }
}

impl HyprlandBackend {
    fn has_hyprbars_loaded(&self) -> bool {
        if let Ok(raw) = self.hypr_cmd("j/plugins") {
            if raw.to_ascii_lowercase().contains("hyprbars") {
                return true;
            }
        }
        if let Ok(raw) = self.hypr_cmd("plugins list") {
            if raw.to_ascii_lowercase().contains("hyprbars") {
                return true;
            }
        }
        false
    }
}

impl CompositorBackend for HyprlandBackend {
    fn name(&self) -> &'static str {
        "hyprland"
    }

    fn titlebar_inset_for_window(&self, _win: &WindowInfo) -> i32 {
        if !self.has_hyprbars_loaded() {
            return 0;
        }
        if let Ok(raw) = self.hypr_cmd("j/getoption plugin:hyprbars:bar_height") {
            if let Ok(val) = serde_json::from_str::<serde_json::Value>(&raw) {
                if let Some(h) = val.get("int").and_then(serde_json::Value::as_i64) {
                    if h > 0 {
                        return h as i32;
                    }
                }
            }
        }
        28
    }

    fn hide_special_minimized(&self) {
        let lua = "local sp = hl.get_active_special_workspace(); if sp and sp.name == 'special:minimized' then hl.dispatch(hl.dsp.workspace.toggle_special('minimized')) end";
        if self.lua_mode.get() != Some(false)
            && self
                .exec_lua_or_legacy(lua, "togglespecialworkspace minimized")
                .is_ok()
        {
            return;
        }
        // Legacy fallback: only toggle when special:minimized is currently active
        let is_active = self
            .hypr_cmd("j/monitors")
            .ok()
            .and_then(|raw| serde_json::from_str::<Vec<serde_json::Value>>(&raw).ok())
            .map(|ms| {
                ms.iter().any(|m| {
                    m.get("specialWorkspace")
                        .and_then(|sw| sw.get("name"))
                        .and_then(serde_json::Value::as_str)
                        == Some("special:minimized")
                })
            })
            .unwrap_or(false);
        if is_active {
            let _ = self.hypr_cmd("dispatch togglespecialworkspace minimized");
        }
    }

    fn restore_minimized_window(&self, id: &str, target_workspace: &str) -> Result<(), String> {
        self.move_window_to_workspace(id, target_workspace, true)?;
        let _ = self.switch_workspace(target_workspace);
        self.hide_special_minimized();
        self.focus_window(id)?;
        Ok(())
    }

    fn monitors(&self) -> Vec<MonitorInfo> {
        self.cached_monitors_raw()
            .into_iter()
            .map(|m| MonitorInfo {
                name: m.name,
                x: m.x,
                y: m.y,
                width: m.width,
                height: m.height,
                reserved: m.reserved,
                scale: if m.scale > 0.0 { m.scale } else { 1.0 },
                focused: m.focused,
            })
            .collect()
    }

    fn workspaces(&self) -> Vec<WorkspaceInfo> {
        let active_ids: Vec<i64> = self
            .cached_monitors_raw()
            .into_iter()
            .filter_map(|m| m.active_workspace.and_then(|w| w.id))
            .collect();

        let Ok(raw) = self.hypr_cmd("j/workspaces") else {
            return Vec::new();
        };
        let Ok(mut list) = serde_json::from_str::<Vec<HyprWorkspace>>(&raw) else {
            return Vec::new();
        };
        list.retain(|w| {
            w.ws_type != "special"
                && !w.name.starts_with("special:")
                && w.id.map(|id| id >= 0).unwrap_or(false)
        });
        list.sort_by_key(|w| (w.id.unwrap_or(i64::MAX), w.name.clone()));
        list.into_iter()
            .map(|w| {
                let id_num = w.id.unwrap_or(0);
                WorkspaceInfo {
                    id: id_num.to_string(),
                    name: w.name,
                    monitor: w.monitor,
                    active: active_ids.contains(&id_num),
                    window_count: w.windows,
                }
            })
            .collect()
    }

    fn windows(&self) -> Vec<WindowInfo> {
        let mon_map = self.monitor_names_by_id();
        let Ok(raw) = self.hypr_cmd("j/clients") else {
            return Vec::new();
        };
        let Ok(mut list) = serde_json::from_str::<Vec<HyprClient>>(&raw) else {
            return Vec::new();
        };
        list.retain(|c| {
            if !c.mapped || c.hidden || c.address.is_empty() {
                return false;
            }
            if let Some(ws) = &c.workspace {
                if ws.name.starts_with("special:") && !ws.name.contains("minimized") {
                    return false;
                }
                if ws.id.map(|id| id < 0).unwrap_or(false) && !ws.name.contains("minimized") {
                    return false;
                }
            }
            true
        });
        // Sort by focus history so most recently used windows appear first.
        list.sort_by_key(|c| c.focus_history_id);
        list.into_iter()
            .map(|c| {
                let (ws_id, ws_name, minimized) = match c.workspace {
                    Some(w) => {
                        let is_min = w.name.contains("minimized");
                        let id_str =
                            w.id.map(|id| id.to_string())
                                .unwrap_or_else(|| w.name.clone());
                        (id_str, w.name, is_min)
                    }
                    None => (String::new(), String::new(), false),
                };
                let monitor = mon_map.get(&c.monitor).cloned().unwrap_or_default();
                let stable_id = if c.stable_id.is_empty() {
                    None
                } else {
                    Some(c.stable_id)
                };
                WindowInfo {
                    id: c.address,
                    stable_id,
                    title: if c.title.is_empty() {
                        c.class.clone()
                    } else {
                        c.title
                    },
                    app_id: c.class,
                    workspace_id: ws_id,
                    workspace_name: ws_name,
                    monitor,
                    x: c.at[0],
                    y: c.at[1],
                    width: c.size[0],
                    height: c.size[1],
                    floating: c.floating,
                    focused: c.focus_history_id == 0 && !minimized,
                    minimized,
                    fullscreen: c.fullscreen != 0,
                    pid: c.pid,
                }
            })
            .collect()
    }

    fn focus_window(&self, id: &str) -> Result<(), String> {
        let esc = escape_lua_single(id);
        let lua = format!(
            "hl.dispatch(hl.dsp.focus({{ window = 'address:{esc}' }})); hl.dispatch(hl.dsp.window.alter_zorder({{ mode = 'top', window = 'address:{esc}' }})); hl.dispatch(hl.dsp.window.bring_to_top())"
        );
        let legacy = format!("dispatch focuswindow address:{id}");
        self.exec_lua_or_legacy(&lua, &legacy)?;
        if self.lua_mode.get() == Some(false) {
            let _ = self.hypr_cmd(&format!("dispatch alterzorder top,address:{id}"));
            let _ = self.hypr_cmd("dispatch bringactivetotop");
        }
        Ok(())
    }

    fn close_window(&self, id: &str) -> Result<(), String> {
        let esc = escape_lua_single(id);
        let lua = format!("hl.dispatch(hl.dsp.window.close({{ window = 'address:{esc}' }}))");
        let legacy = format!("dispatch closewindow address:{id}");
        self.exec_lua_or_legacy(&lua, &legacy)
    }

    fn switch_workspace(&self, id: &str) -> Result<(), String> {
        let target =
            if id.parse::<i64>().is_ok() || id.starts_with("name:") || id.starts_with("special") {
                id.to_string()
            } else {
                format!("name:{id}")
            };
        let esc = escape_lua_single(&target);
        let lua = format!("hl.dispatch(hl.dsp.focus({{ workspace = '{esc}' }}))");
        let legacy = format!("dispatch workspace {target}");
        self.exec_lua_or_legacy(&lua, &legacy)
    }

    fn move_window_to_workspace(
        &self,
        id: &str,
        workspace: &str,
        silent: bool,
    ) -> Result<(), String> {
        let esc_id = escape_lua_single(id);
        let target = if workspace.parse::<i64>().is_ok()
            || workspace.starts_with("name:")
            || workspace.starts_with("special")
        {
            workspace.to_string()
        } else {
            format!("name:{workspace}")
        };
        let esc_ws = escape_lua_single(&target);
        let follow = if silent { "false" } else { "true" };
        let lua = format!(
            "hl.dispatch(hl.dsp.window.move({{ workspace = '{esc_ws}', follow = {follow}, window = 'address:{esc_id}' }}))"
        );
        let legacy_verb = if silent {
            "movetoworkspacesilent"
        } else {
            "movetoworkspace"
        };
        let legacy = format!("dispatch {legacy_verb} {target},address:{id}");
        self.exec_lua_or_legacy(&lua, &legacy)
    }

    fn set_window_floating(&self, id: &str, floating: bool) -> Result<(), String> {
        let esc_id = escape_lua_single(id);
        let action = if floating { "enable" } else { "disable" };
        let lua = format!(
            "hl.dispatch(hl.dsp.window.float({{ action = '{action}', window = 'address:{esc_id}' }}))"
        );
        let legacy_verb = if floating { "setfloating" } else { "settiled" };
        let legacy = format!("dispatch {legacy_verb} address:{id}");
        self.exec_lua_or_legacy(&lua, &legacy)
    }

    fn set_window_geometry(&self, id: &str, x: i32, y: i32, w: i32, h: i32) -> Result<(), String> {
        let esc_id = escape_lua_single(id);
        let cw = w.max(120);
        let ch = h.max(80);
        let lua_resize = format!(
            "hl.dispatch(hl.dsp.window.resize({{ x = {cw}, y = {ch}, relative = false, window = 'address:{esc_id}' }}))"
        );
        let legacy_resize = format!("dispatch resizewindowpixel exact {cw} {ch},address:{id}");
        self.exec_lua_or_legacy(&lua_resize, &legacy_resize)?;

        let lua_move = format!(
            "hl.dispatch(hl.dsp.window.move({{ x = {x}, y = {y}, relative = false, window = 'address:{esc_id}' }}))"
        );
        let legacy_move = format!("dispatch movewindowpixel exact {x} {y},address:{id}");
        self.exec_lua_or_legacy(&lua_move, &legacy_move)
    }

    fn bring_window_to_top(&self, id: &str) -> Result<(), String> {
        let esc = escape_lua_single(id);
        let lua = format!(
            "hl.dispatch(hl.dsp.window.alter_zorder({{ mode = 'top', window = 'address:{esc}' }})); hl.dispatch(hl.dsp.window.bring_to_top())"
        );
        let legacy = format!("dispatch alterzorder top,address:{id}");
        let res = self.exec_lua_or_legacy(&lua, &legacy);
        if res.is_err() && self.lua_mode.get() == Some(false) {
            return self.exec_lua_or_legacy(
                "hl.dispatch(hl.dsp.window.bring_to_top())",
                "dispatch bringactivetotop",
            );
        }
        res
    }

    fn clear_window_fullscreen(&self, id: &str) -> Result<(), String> {
        let esc = escape_lua_single(id);
        let lua = format!(
            "hl.dispatch(hl.dsp.focus({{ window = 'address:{esc}' }})); hl.dispatch(hl.dsp.window.fullscreen_state({{ internal = 0, client = 0 }}))"
        );
        let legacy = format!("dispatch focuswindow address:{id}");
        let res = self.exec_lua_or_legacy(&lua, &legacy);
        if self.lua_mode.get() == Some(false) {
            let _ = self.hypr_cmd("dispatch fullscreenstate 0 0");
        }
        res
    }

    fn cursor_pos(&self) -> Option<(i32, i32)> {
        let raw = self.hypr_cmd("j/cursorpos").ok()?;
        let pos: HyprCursorPos = serde_json::from_str(&raw).ok()?;
        Some((pos.x, pos.y))
    }

    fn get_zoom(&self) -> Option<f64> {
        let raw = self.hypr_cmd("j/getoption cursor:zoom_factor").ok()?;
        let opt: HyprOption = serde_json::from_str(&raw).ok()?;
        if opt.float.is_finite() && opt.float >= 1.0 {
            Some(opt.float)
        } else {
            None
        }
    }

    fn set_zoom(&self, factor: f64) -> Result<bool, String> {
        let clamped = factor.max(1.0);
        let lua = format!("hl.config({{ cursor = {{ zoom_factor = {clamped:.4} }} }})");
        let legacy = format!("keyword cursor:zoom_factor {clamped:.4}");
        self.exec_lua_or_legacy(&lua, &legacy)?;
        Ok(true)
    }
}

fn escape_lua_single(s: &str) -> String {
    s.replace('\\', "\\\\").replace('\'', "\\'")
}
