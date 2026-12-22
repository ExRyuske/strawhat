use crate::compositor::{CompositorBackend, MonitorInfo, WindowInfo};
use crate::ipc::{SnapZoneArg, WindowAction};
use std::collections::HashMap;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SnapState {
    Normal,
    Maximized,
    Left,
    Right,
    Bottom,
    TopLeft,
    TopRight,
    BottomLeft,
    BottomRight,
}

impl SnapState {
    pub fn from_arg(arg: SnapZoneArg) -> Self {
        match arg {
            SnapZoneArg::Left => Self::Left,
            SnapZoneArg::Right => Self::Right,
            SnapZoneArg::Top => Self::Maximized,
            SnapZoneArg::Bottom => Self::Bottom,
            SnapZoneArg::TopLeft => Self::TopLeft,
            SnapZoneArg::TopRight => Self::TopRight,
            SnapZoneArg::BottomLeft => Self::BottomLeft,
            SnapZoneArg::BottomRight => Self::BottomRight,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Normal => "restored",
            Self::Maximized => "maximized",
            Self::Left => "snapped-left",
            Self::Right => "snapped-right",
            Self::Bottom => "snapped-bottom",
            Self::TopLeft => "snapped-top-left",
            Self::TopRight => "snapped-top-right",
            Self::BottomLeft => "snapped-bottom-left",
            Self::BottomRight => "snapped-bottom-right",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WindowGeom {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}

pub struct WindowManagerState {
    saved_geom: HashMap<String, WindowGeom>,
    snap_state: HashMap<String, SnapState>,
    minimized_origin_ws: HashMap<String, String>,
    snap_gap: i32,
}

impl WindowManagerState {
    pub fn new(snap_gap: i32) -> Self {
        Self {
            saved_geom: HashMap::new(),
            snap_state: HashMap::new(),
            minimized_origin_ws: HashMap::new(),
            snap_gap: snap_gap.clamp(0, 32),
        }
    }

    pub fn snap_gap(&self) -> i32 {
        self.snap_gap
    }

    pub fn is_maximized(&self, window_id: &str) -> bool {
        self.snap_state.get(window_id).copied() == Some(SnapState::Maximized)
    }

    pub fn origin_workspace(&self, window_id: &str) -> Option<&str> {
        self.minimized_origin_ws.get(window_id).map(String::as_str)
    }

    pub fn record_minimized_origin(&mut self, window_id: String, workspace_id: String) {
        self.minimized_origin_ws.insert(window_id, workspace_id);
    }

    pub fn snap_window_to_zone(
        &mut self,
        backend: &dyn CompositorBackend,
        win: &WindowInfo,
        zone: SnapState,
    ) -> Result<String, String> {
        let wa = work_area_for_window(backend, win);
        let top_inset = backend.titlebar_inset_for_window(win);
        let cur = self
            .snap_state
            .get(&win.id)
            .copied()
            .unwrap_or(SnapState::Normal);
        if cur == SnapState::Normal {
            self.save_normal_geom(win);
        }
        let g = compute_target_geom_with_inset(wa, zone, self.snap_gap, top_inset);
        apply_floating_geom(backend, &win.id, g)?;
        self.snap_state.insert(win.id.clone(), zone);
        Ok(zone.label().to_string())
    }

    pub fn tear_off_if_snapped(
        &mut self,
        backend: &dyn CompositorBackend,
        win: &WindowInfo,
        cursor_x: i32,
        cursor_y: i32,
    ) -> Option<WindowGeom> {
        let cur = self
            .snap_state
            .get(&win.id)
            .copied()
            .unwrap_or(SnapState::Normal);
        if cur == SnapState::Normal {
            return None;
        }
        let wa = work_area_for_window(backend, win);
        let restored = self
            .saved_geom
            .remove(&win.id)
            .unwrap_or_else(|| centered_default_geom(wa));
        let new_x = (cursor_x - restored.w / 2).clamp(wa.0, (wa.0 + wa.2 - restored.w).max(wa.0));
        let new_y = cursor_y.max(wa.1);
        let g = WindowGeom {
            x: new_x,
            y: new_y,
            w: restored.w,
            h: restored.h,
        };
        let _ = apply_floating_geom(backend, &win.id, g);
        self.snap_state.insert(win.id.clone(), SnapState::Normal);
        Some(g)
    }

    pub fn minimize_window_by_id(
        &mut self,
        backend: &dyn CompositorBackend,
        id: &str,
    ) -> Result<String, String> {
        let win = backend.windows().into_iter().find(|w| w.id == id);
        if win.as_ref().map(|w| w.minimized).unwrap_or(false) {
            backend.hide_special_minimized();
            return Ok("already-minimized".to_string());
        }
        let origin = win
            .as_ref()
            .filter(|w| !w.workspace_id.is_empty() && !w.minimized)
            .map(|w| w.workspace_id.clone())
            .unwrap_or_else(|| "1".to_string());
        self.minimized_origin_ws.insert(id.to_string(), origin);
        backend.move_window_to_workspace(id, "special:minimized", true)?;
        backend.hide_special_minimized();
        Ok("minimized".to_string())
    }

    pub fn perform(
        &mut self,
        backend: &dyn CompositorBackend,
        action: WindowAction,
    ) -> Result<String, String> {
        match action {
            WindowAction::Cycle => self.cycle(backend),
            WindowAction::Close => {
                let win = backend.active_window().ok_or("no active window to close")?;
                backend.close_window(&win.id)?;
                Ok("closed".to_string())
            }
            WindowAction::CloseId { id } => {
                backend.close_window(&id)?;
                Ok("closed".to_string())
            }
            WindowAction::MaximizeId { id } => {
                let win = backend
                    .windows()
                    .into_iter()
                    .find(|w| w.id == id)
                    .ok_or_else(|| format!("window not found: {id}"))?;
                let _ = backend.focus_window(&win.id);
                self.toggle_maximize_window(backend, &win)
            }
            WindowAction::Maximize => {
                let win = backend
                    .active_window()
                    .ok_or("no active window to maximize")?;
                self.toggle_maximize_window(backend, &win)
            }
            WindowAction::RestoreOrMinimize => {
                let win = backend
                    .active_window()
                    .ok_or("no active window to restore/minimize")?;
                let wa = work_area_for_window(backend, &win);
                let top_inset = backend.titlebar_inset_for_window(&win);
                let cur = self
                    .snap_state
                    .get(&win.id)
                    .copied()
                    .unwrap_or(SnapState::Normal);
                if cur != SnapState::Normal {
                    let mut g = self
                        .saved_geom
                        .remove(&win.id)
                        .unwrap_or_else(|| centered_default_geom(wa));
                    g.y = g.y.max(wa.1 + top_inset);
                    apply_floating_geom(backend, &win.id, g)?;
                    self.snap_state.insert(win.id, SnapState::Normal);
                    Ok("restored".to_string())
                } else {
                    self.minimize_window_by_id(backend, &win.id)
                }
            }
            WindowAction::MinimizeActive => {
                let win = backend
                    .active_window()
                    .ok_or("no active window to minimize")?;
                self.minimize_window_by_id(backend, &win.id)
            }
            WindowAction::MinimizeId { id } => self.minimize_window_by_id(backend, &id),
            WindowAction::SnapLeft => self.snap_side(backend, SnapState::Left, SnapState::Right),
            WindowAction::SnapRight => self.snap_side(backend, SnapState::Right, SnapState::Left),
            WindowAction::SnapZone { zone } => {
                let win = backend.active_window().ok_or("no active window to snap")?;
                self.snap_window_to_zone(backend, &win, SnapState::from_arg(zone))
            }
            WindowAction::SnapAtCursor => {
                let Some(win) = backend.active_window() else {
                    return Ok("no-window".to_string());
                };
                if !win.floating {
                    return Ok("not-floating".to_string());
                }
                let Some((cx, cy)) = backend.cursor_pos() else {
                    return Ok("no-cursor".to_string());
                };
                let wa = work_area_for_window(backend, &win);
                if let Some(zone) = detect_edge_snap_zone(cx, cy, wa, 18, 96) {
                    self.snap_window_to_zone(backend, &win, zone)
                } else {
                    Ok("none".to_string())
                }
            }
            WindowAction::Center => {
                let win = backend
                    .active_window()
                    .ok_or("no active window to center")?;
                let wa = work_area_for_window(backend, &win);
                let top_inset = backend.titlebar_inset_for_window(&win);
                let w = win.width.clamp(320, (wa.2 * 9) / 10);
                let h = win.height.clamp(240, (wa.3 * 9) / 10);
                let g = WindowGeom {
                    x: wa.0 + (wa.2 - w) / 2,
                    y: (wa.1 + (wa.3 - h) / 2).max(wa.1 + top_inset),
                    w,
                    h,
                };
                apply_floating_geom(backend, &win.id, g)?;
                self.snap_state.insert(win.id, SnapState::Normal);
                Ok("centered".to_string())
            }
        }
    }

    pub fn restore_if_minimized(
        &mut self,
        backend: &dyn CompositorBackend,
        win: &WindowInfo,
        fallback_ws_id: &str,
    ) -> Result<(), String> {
        if win.minimized {
            let target = self
                .minimized_origin_ws
                .remove(&win.id)
                .filter(|w| !w.is_empty())
                .unwrap_or_else(|| fallback_ws_id.to_string());
            backend.restore_minimized_window(&win.id, &target)?;
        } else {
            backend.focus_window(&win.id)?;
        }
        Ok(())
    }

    fn toggle_maximize_window(
        &mut self,
        backend: &dyn CompositorBackend,
        win: &WindowInfo,
    ) -> Result<String, String> {
        let wa = work_area_for_window(backend, win);
        let top_inset = backend.titlebar_inset_for_window(win);
        let cur = self
            .snap_state
            .get(&win.id)
            .copied()
            .unwrap_or(SnapState::Normal);
        let looks_max = cur == SnapState::Maximized
            || (win.width >= wa.2 - self.snap_gap * 2 - 20
                && win.height >= wa.3 - top_inset - self.snap_gap * 2 - 20);
        if looks_max {
            let mut g = self
                .saved_geom
                .remove(&win.id)
                .unwrap_or_else(|| centered_default_geom(wa));
            g.y = g.y.max(wa.1 + top_inset);
            apply_floating_geom(backend, &win.id, g)?;
            self.snap_state.insert(win.id.clone(), SnapState::Normal);
            Ok("restored".to_string())
        } else {
            if cur == SnapState::Normal {
                self.save_normal_geom(win);
            }
            let g =
                compute_target_geom_with_inset(wa, SnapState::Maximized, self.snap_gap, top_inset);
            apply_floating_geom(backend, &win.id, g)?;
            self.snap_state.insert(win.id.clone(), SnapState::Maximized);
            Ok("maximized".to_string())
        }
    }

    fn snap_side(
        &mut self,
        backend: &dyn CompositorBackend,
        target: SnapState,
        opposite: SnapState,
    ) -> Result<String, String> {
        let win = backend.active_window().ok_or("no active window to snap")?;
        let wa = work_area_for_window(backend, &win);
        let cur = self
            .snap_state
            .get(&win.id)
            .copied()
            .unwrap_or(SnapState::Normal);
        if cur == opposite {
            let g = self
                .saved_geom
                .remove(&win.id)
                .unwrap_or_else(|| centered_default_geom(wa));
            apply_floating_geom(backend, &win.id, g)?;
            self.snap_state.insert(win.id, SnapState::Normal);
            return Ok("restored".to_string());
        }
        self.snap_window_to_zone(backend, &win, target)
    }

    fn cycle(&self, backend: &dyn CompositorBackend) -> Result<String, String> {
        let workspaces = backend.workspaces();
        let active_ws = workspaces.iter().find(|w| w.active).map(|w| w.id.as_str());
        let mut wins: Vec<WindowInfo> = backend
            .windows()
            .into_iter()
            .filter(|w| !w.minimized && active_ws.map(|id| w.workspace_id == id).unwrap_or(true))
            .collect();
        if wins.is_empty() {
            return Err("no windows on active workspace".to_string());
        }
        if wins.len() == 1 {
            backend.focus_window(&wins[0].id)?;
            return Ok("focused".to_string());
        }
        let cur_id = wins.iter().find(|w| w.focused).map(|w| w.id.clone());
        wins.sort_by(|a, b| a.id.cmp(&b.id));
        let next_idx = cur_id
            .and_then(|cid| wins.iter().position(|w| w.id == cid))
            .map(|i| (i + 1) % wins.len())
            .unwrap_or(0);
        let next = &wins[next_idx];
        backend.focus_window(&next.id)?;
        Ok(next.title.clone())
    }

    fn save_normal_geom(&mut self, win: &WindowInfo) {
        if win.width >= 120 && win.height >= 80 {
            self.saved_geom.insert(
                win.id.clone(),
                WindowGeom {
                    x: win.x,
                    y: win.y,
                    w: win.width,
                    h: win.height,
                },
            );
        }
    }
}

fn apply_floating_geom(
    backend: &dyn CompositorBackend,
    id: &str,
    g: WindowGeom,
) -> Result<(), String> {
    let _ = backend.set_window_floating(id, true);
    backend.set_window_geometry(id, g.x, g.y, g.w, g.h)?;
    let _ = backend.bring_window_to_top(id);
    Ok(())
}

pub fn work_area_for_window(
    backend: &dyn CompositorBackend,
    win: &WindowInfo,
) -> (i32, i32, i32, i32) {
    let monitors: Vec<MonitorInfo> = backend.monitors();
    monitors
        .iter()
        .find(|m| !win.monitor.is_empty() && m.name == win.monitor)
        .or_else(|| monitors.iter().find(|m| m.focused))
        .or_else(|| monitors.first())
        .map(MonitorInfo::work_area)
        .unwrap_or((0, 0, 1280, 800))
}

pub fn centered_default_geom(wa: (i32, i32, i32, i32)) -> WindowGeom {
    let w = ((wa.2 as f32 * 0.68).round() as i32).max(400);
    let h = ((wa.3 as f32 * 0.72).round() as i32).max(300);
    WindowGeom {
        x: wa.0 + (wa.2 - w) / 2,
        y: wa.1 + (wa.3 - h) / 2,
        w,
        h,
    }
}

pub fn detect_edge_snap_zone(
    cx: i32,
    cy: i32,
    wa: (i32, i32, i32, i32),
    edge_px: i32,
    corner_px: i32,
) -> Option<SnapState> {
    let (wx, wy, ww, wh) = wa;
    let right = wx + ww;
    let bottom = wy + wh;

    if cx <= wx + edge_px {
        if cy <= wy + corner_px {
            return Some(SnapState::TopLeft);
        } else if cy >= bottom - corner_px {
            return Some(SnapState::BottomLeft);
        }
        return Some(SnapState::Left);
    }
    if cx >= right - edge_px {
        if cy <= wy + corner_px {
            return Some(SnapState::TopRight);
        } else if cy >= bottom - corner_px {
            return Some(SnapState::BottomRight);
        }
        return Some(SnapState::Right);
    }
    if cy <= wy + edge_px {
        if cx <= wx + corner_px {
            return Some(SnapState::TopLeft);
        } else if cx >= right - corner_px {
            return Some(SnapState::TopRight);
        }
        return Some(SnapState::Maximized);
    }
    if cy >= bottom - edge_px {
        if cx <= wx + corner_px {
            return Some(SnapState::BottomLeft);
        } else if cx >= right - corner_px {
            return Some(SnapState::BottomRight);
        }
        return Some(SnapState::Bottom);
    }
    None
}

pub fn compute_target_geom_with_inset(
    wa: (i32, i32, i32, i32),
    state: SnapState,
    gap: i32,
    top_inset: i32,
) -> WindowGeom {
    let mut g = compute_target_geom(wa, state, gap);
    let inset = top_inset.max(0);
    if inset > 0 && state != SnapState::Normal {
        g.y += inset;
        g.h = (g.h - inset).max(80);
    }
    g
}

pub fn compute_target_geom(wa: (i32, i32, i32, i32), state: SnapState, gap: i32) -> WindowGeom {
    let (wx, wy, ww, wh) = wa;
    let g = gap.max(0);
    let left_w = ((ww - g * 3) / 2).max(200);
    let right_w = (ww - g * 3 - left_w).max(200);
    let top_h = ((wh - g * 3) / 2).max(150);
    let bot_h = (wh - g * 3 - top_h).max(150);

    match state {
        SnapState::Maximized => WindowGeom {
            x: wx + g,
            y: wy + g,
            w: (ww - g * 2).max(200),
            h: (wh - g * 2).max(150),
        },
        SnapState::Left => WindowGeom {
            x: wx + g,
            y: wy + g,
            w: left_w,
            h: (wh - g * 2).max(150),
        },
        SnapState::Right => WindowGeom {
            x: wx + g * 2 + left_w,
            y: wy + g,
            w: right_w,
            h: (wh - g * 2).max(150),
        },
        SnapState::Bottom => WindowGeom {
            x: wx + g,
            y: wy + g * 2 + top_h,
            w: (ww - g * 2).max(200),
            h: bot_h,
        },
        SnapState::TopLeft => WindowGeom {
            x: wx + g,
            y: wy + g,
            w: left_w,
            h: top_h,
        },
        SnapState::TopRight => WindowGeom {
            x: wx + g * 2 + left_w,
            y: wy + g,
            w: right_w,
            h: top_h,
        },
        SnapState::BottomLeft => WindowGeom {
            x: wx + g,
            y: wy + g * 2 + top_h,
            w: left_w,
            h: bot_h,
        },
        SnapState::BottomRight => WindowGeom {
            x: wx + g * 2 + left_w,
            y: wy + g * 2 + top_h,
            w: right_w,
            h: bot_h,
        },
        SnapState::Normal => centered_default_geom(wa),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn computes_all_eight_snap_zones_with_reserved_top_bar() {
        let mon = MonitorInfo {
            name: "Virtual-1".into(),
            x: 0,
            y: 0,
            width: 1280,
            height: 800,
            reserved: [0, 35, 0, 0],
            scale: 1.0,
            focused: true,
        };
        let wa = mon.work_area();
        assert_eq!(wa, (0, 35, 1280, 765));

        assert_eq!(
            compute_target_geom(wa, SnapState::Maximized, 4),
            WindowGeom {
                x: 4,
                y: 39,
                w: 1272,
                h: 757
            }
        );
        assert_eq!(
            compute_target_geom(wa, SnapState::Left, 4),
            WindowGeom {
                x: 4,
                y: 39,
                w: 634,
                h: 757
            }
        );
        assert_eq!(
            compute_target_geom(wa, SnapState::Right, 4),
            WindowGeom {
                x: 642,
                y: 39,
                w: 634,
                h: 757
            }
        );

        let tl = compute_target_geom(wa, SnapState::TopLeft, 4);
        let tr = compute_target_geom(wa, SnapState::TopRight, 4);
        let bl = compute_target_geom(wa, SnapState::BottomLeft, 4);
        let br = compute_target_geom(wa, SnapState::BottomRight, 4);
        let bot = compute_target_geom(wa, SnapState::Bottom, 4);

        assert_eq!(tl.x, 4);
        assert_eq!(tl.y, 39);
        assert_eq!(tr.x, 642);
        assert_eq!(tr.y, 39);
        assert_eq!(bl.x, 4);
        assert_eq!(bl.y, tl.y + tl.h + 4);
        assert_eq!(br.x, 642);
        assert_eq!(br.y, bl.y);
        assert_eq!(tl.h + bl.h + 12, 765);
        assert_eq!(bot.y, bl.y);
        assert_eq!(bot.w, 1272);
    }

    #[test]
    fn detects_all_edges_corners_and_center() {
        let wa = (0, 35, 1280, 765);
        assert_eq!(detect_edge_snap_zone(640, 400, wa, 18, 96), None);
        assert_eq!(
            detect_edge_snap_zone(4, 400, wa, 18, 96),
            Some(SnapState::Left)
        );
        assert_eq!(
            detect_edge_snap_zone(1276, 400, wa, 18, 96),
            Some(SnapState::Right)
        );
        assert_eq!(
            detect_edge_snap_zone(640, 40, wa, 18, 96),
            Some(SnapState::Maximized)
        );
        assert_eq!(
            detect_edge_snap_zone(640, 795, wa, 18, 96),
            Some(SnapState::Bottom)
        );
        assert_eq!(
            detect_edge_snap_zone(5, 50, wa, 18, 96),
            Some(SnapState::TopLeft)
        );
        assert_eq!(
            detect_edge_snap_zone(1275, 50, wa, 18, 96),
            Some(SnapState::TopRight)
        );
        assert_eq!(
            detect_edge_snap_zone(5, 790, wa, 18, 96),
            Some(SnapState::BottomLeft)
        );
        assert_eq!(
            detect_edge_snap_zone(1275, 790, wa, 18, 96),
            Some(SnapState::BottomRight)
        );
    }

    #[test]
    fn target_geom_with_titlebar_inset_keeps_bar_below_top_panel() {
        let wa = (0, 35, 1280, 765);
        let max_g = compute_target_geom_with_inset(wa, SnapState::Maximized, 4, 28);
        assert_eq!(
            max_g,
            WindowGeom {
                x: 4,
                y: 67,
                w: 1272,
                h: 729
            }
        );
        // Titlebar of height 28px sits visually at y = 39..67 (below reserved 35px panel).
        assert_eq!(max_g.y - 28, 39);
        assert_eq!(max_g.y + max_g.h, 796);
    }
}
