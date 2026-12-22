use crate::apps::icons::IconCache;
use crate::apps::{score_window, AppRegistry, DesktopApp};
use crate::compositor::{WindowInfo, WorkspaceInfo};
use crate::ui::dock::{DockHit, DockState};
#[cfg(test)]
use crate::ui::draw::{crop_and_tint_wallpaper, downscale_blur_pixmap};
use crate::ui::draw::{
    downscale_to_max_dim, draw_close_icon, draw_context_menu_box, draw_icon_or_badge,
    draw_pixmap_contain_rounded, draw_pixmap_contain_rounded_fast, draw_pixmap_cover_rounded,
    draw_pixmap_cover_rounded_fast, draw_search_icon, draw_shadow_rounded_rect, fill_rect,
    fill_rounded_rect, stroke_rounded_rect, theme, TextRenderer,
};
use tiny_skia::{Color, FilterQuality, Pixmap, PixmapPaint, Transform};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OverlayViewMode {
    Overview,
    AppGrid,
}

#[derive(Clone)]
pub struct OverviewWindow {
    pub info: WindowInfo,
    pub thumbnail: Option<Pixmap>,
    pub icon_name: Option<String>,
    pub display_ws_id: String,
}

#[derive(Debug, Clone, Copy)]
pub struct RectF {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl RectF {
    pub fn contains(&self, px: f32, py: f32) -> bool {
        px >= self.x && px <= self.x + self.w && py >= self.y && py <= self.y + self.h
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HitTarget {
    WindowCard(usize),
    WindowClose(usize),
    WorkspaceThumb(usize),
    WorkspaceCard(usize),
    AppTile(usize),
    HiddenFolder,
    HiddenBack,
    AppMenuPin(String),
    AppMenuNewWindow(String),
    AppMenuToggleHide(String),
    SearchWindowRow(usize),
    SearchAppRow(usize),
    SearchClear,
    SearchBar,
    Dock(DockHit),
    Background,
}

#[derive(Debug, Clone)]
pub struct AppTileMenu {
    pub desktop_id: String,
    pub is_hidden: bool,
    pub anchor_x: f32,
    pub anchor_y: f32,
}

#[derive(Debug, Clone)]
pub struct DraggedWindow {
    pub win_idx: usize,
    pub start_x: f32,
    pub start_y: f32,
    pub cur_x: f32,
    pub cur_y: f32,
    pub active: bool,
}

#[derive(Debug, Clone, Copy)]
#[allow(dead_code)]
pub struct CarouselSlot {
    pub ws_idx: usize,
    pub rect: RectF,
    pub scale: f32,
    pub opacity: f32,
    pub is_center: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct OverviewStageKey {
    pw: u32,
    ph: u32,
    scale_milli: u32,
    selected_ws_idx: usize,
    windows_rev: u64,
    dragged_idx: Option<usize>,
    fast: bool,
}

#[derive(Debug, Clone, Copy)]
struct CachedMinimapRing {
    ws_idx: usize,
    rect: RectF,
    radius: f32,
}

#[derive(Debug, Clone, Copy)]
struct CachedWorkspaceBorder {
    ws_idx: usize,
    rect: RectF,
    radius: f32,
    is_center: bool,
}

#[derive(Debug, Clone, Copy)]
struct CachedWindowOverlay {
    win_idx: usize,
    pos_in_ws: usize,
    rect: RectF,
    radius: f32,
    is_center: bool,
    is_dragged: bool,
}

pub struct OverviewState {
    pub mode: OverlayViewMode,
    pub backdrop: Option<Pixmap>,
    pub wall_center: Option<Pixmap>,
    pub wall_dim: Option<Pixmap>,
    pub windows: Vec<OverviewWindow>,
    pub workspaces: Vec<WorkspaceInfo>,
    pub monitor_aspect: f32,
    pub selected_ws_idx: usize,
    pub carousel_pos: f32,
    pub carousel_target: f32,
    pub carousel_from: f32,
    pub search_query: String,
    pub search_all_selected: bool,
    pub hidden_apps: Vec<String>,
    pub viewing_hidden_folder: bool,
    pub opened_directly_to_apps: bool,
    pub app_menu: Option<AppTileMenu>,
    pub selected_index: usize,
    pub hover_target: Option<HitTarget>,
    pub drag_window: Option<DraggedWindow>,
    pub scroll_y: f32,
    pub max_scroll_y: f32,
    pub app_grid_cols: usize,
    pub app_grid_tile_h: f32,
    pub app_grid_row_step: f32,
    pub app_grid_view_h: f32,
    pub anim_progress: f32,
    pub caret_visible: bool,
    pub hit_regions: Vec<(RectF, HitTarget)>,
    pub dock: DockState,
    windows_rev: u64,
    cached_bg: Option<Pixmap>,
    cached_stage: Option<Pixmap>,
    cached_stage_key: Option<OverviewStageKey>,
    cached_stage_hits: Vec<(RectF, HitTarget)>,
    cached_minimap_rings: Vec<CachedMinimapRing>,
    cached_ws_borders: Vec<CachedWorkspaceBorder>,
    cached_win_overlays: Vec<CachedWindowOverlay>,
}

impl OverviewState {
    #[cfg(test)]
    pub fn new(
        mode: OverlayViewMode,
        backdrop: Option<Pixmap>,
        wallpaper: Option<Pixmap>,
        mut windows: Vec<OverviewWindow>,
        mut workspaces: Vec<WorkspaceInfo>,
        monitor_aspect: f32,
    ) -> Self {
        for win in &mut windows {
            if let Some(pm) = win.thumbnail.take() {
                win.thumbnail = Some(downscale_to_max_dim(&pm, 960, 600));
            }
        }
        if workspaces.is_empty() {
            workspaces.push(WorkspaceInfo {
                id: "1".to_string(),
                name: "1".to_string(),
                monitor: String::new(),
                active: true,
                window_count: windows.len(),
            });
        }
        let active_idx = workspaces.iter().position(|w| w.active).unwrap_or(0);
        let ar = monitor_aspect.clamp(1.1, 2.6);
        let blurred_backdrop = backdrop.and_then(|bg| downscale_blur_pixmap(&bg, 14).or(Some(bg)));
        let desktop_wall = wallpaper.or_else(|| blurred_backdrop.clone());
        let wall_center = desktop_wall
            .as_ref()
            .map(|w| crop_and_tint_wallpaper(w, ar, 1024, 512, (14, 16, 22, 58)));
        let wall_dim = desktop_wall
            .as_ref()
            .map(|w| crop_and_tint_wallpaper(w, ar, 1024, 512, (14, 16, 22, 118)));
        Self {
            mode,
            backdrop: blurred_backdrop,
            wall_center,
            wall_dim,
            windows,
            workspaces,
            monitor_aspect: ar,
            selected_ws_idx: active_idx,
            carousel_pos: active_idx as f32,
            carousel_target: active_idx as f32,
            carousel_from: active_idx as f32,
            search_query: String::new(),
            search_all_selected: false,
            hidden_apps: Vec::new(),
            viewing_hidden_folder: false,
            opened_directly_to_apps: mode == OverlayViewMode::AppGrid,
            app_menu: None,
            selected_index: 0,
            hover_target: None,
            drag_window: None,
            scroll_y: 0.0,
            max_scroll_y: 0.0,
            app_grid_cols: 1,
            app_grid_tile_h: 118.0,
            app_grid_row_step: 136.0,
            app_grid_view_h: 400.0,
            anim_progress: 0.0,
            caret_visible: true,
            hit_regions: Vec::new(),
            dock: DockState::new(),
            windows_rev: 0,
            cached_bg: None,
            cached_stage: None,
            cached_stage_key: None,
            cached_stage_hits: Vec::new(),
            cached_minimap_rings: Vec::new(),
            cached_ws_borders: Vec::new(),
            cached_win_overlays: Vec::new(),
        }
    }

    pub fn invalidate_stage(&mut self) {
        self.windows_rev = self.windows_rev.wrapping_add(1);
        self.cached_stage = None;
        self.cached_stage_key = None;
    }

    pub fn install_reusable_caches(&mut self, bg: Option<Pixmap>, stage: Option<Pixmap>) {
        if let Some(pm) = bg {
            self.cached_bg = Some(pm);
        }
        if let Some(pm) = stage {
            self.cached_stage = Some(pm);
        }
        self.cached_stage_key = None;
    }

    pub fn take_reusable_caches(&mut self) -> (Option<Pixmap>, Option<Pixmap>) {
        self.cached_stage_key = None;
        (self.cached_bg.take(), self.cached_stage.take())
    }

    pub fn new_with_precomputed(
        mode: OverlayViewMode,
        blurred_backdrop: Option<Pixmap>,
        wall_center: Option<Pixmap>,
        wall_dim: Option<Pixmap>,
        mut windows: Vec<OverviewWindow>,
        mut workspaces: Vec<WorkspaceInfo>,
        monitor_aspect: f32,
    ) -> Self {
        for win in &mut windows {
            if let Some(pm) = win.thumbnail.take() {
                win.thumbnail = Some(if pm.width() > 640 || pm.height() > 400 {
                    downscale_to_max_dim(&pm, 640, 400)
                } else {
                    pm
                });
            }
        }
        if workspaces.is_empty() {
            workspaces.push(WorkspaceInfo {
                id: "1".to_string(),
                name: "1".to_string(),
                monitor: String::new(),
                active: true,
                window_count: windows.len(),
            });
        }
        let active_idx = workspaces.iter().position(|w| w.active).unwrap_or(0);
        let ar = monitor_aspect.clamp(1.1, 2.6);
        Self {
            mode,
            backdrop: blurred_backdrop,
            wall_center,
            wall_dim,
            windows,
            workspaces,
            monitor_aspect: ar,
            selected_ws_idx: active_idx,
            carousel_pos: active_idx as f32,
            carousel_target: active_idx as f32,
            carousel_from: active_idx as f32,
            search_query: String::new(),
            search_all_selected: false,
            hidden_apps: Vec::new(),
            viewing_hidden_folder: false,
            opened_directly_to_apps: mode == OverlayViewMode::AppGrid,
            app_menu: None,
            selected_index: 0,
            hover_target: None,
            drag_window: None,
            scroll_y: 0.0,
            max_scroll_y: 0.0,
            app_grid_cols: 1,
            app_grid_tile_h: 118.0,
            app_grid_row_step: 136.0,
            app_grid_view_h: 400.0,
            anim_progress: 0.0,
            caret_visible: true,
            hit_regions: Vec::new(),
            dock: DockState::new(),
            windows_rev: 0,
            cached_bg: None,
            cached_stage: None,
            cached_stage_key: None,
            cached_stage_hits: Vec::new(),
            cached_minimap_rings: Vec::new(),
            cached_ws_borders: Vec::new(),
            cached_win_overlays: Vec::new(),
        }
    }

    pub fn app_is_running(&self, app: &DesktopApp, apps: &AppRegistry) -> bool {
        let did_low = app.desktop_id.to_ascii_lowercase();
        let name_low = app.name.to_ascii_lowercase();
        let bin_low = app.exec_bin.to_ascii_lowercase();
        self.windows.iter().any(|w| {
            if let Some(matched) = apps.find_for_window(&w.info.app_id) {
                if matched.desktop_id.eq_ignore_ascii_case(&app.desktop_id) {
                    return true;
                }
            }
            let aid = w.info.app_id.to_ascii_lowercase();
            !aid.is_empty()
                && (aid == did_low || aid == name_low || (!bin_low.is_empty() && aid == bin_low))
        })
    }

    pub fn is_app_hidden(&self, desktop_id: &str) -> bool {
        let needle = desktop_id.trim().to_lowercase();
        !needle.is_empty()
            && self
                .hidden_apps
                .iter()
                .any(|h| h.trim().to_lowercase() == needle)
    }

    pub fn visible_apps<'a>(&self, apps: &'a AppRegistry) -> Vec<(usize, &'a DesktopApp)> {
        apps.apps()
            .iter()
            .enumerate()
            .filter(|(_, a)| !self.is_app_hidden(&a.desktop_id))
            .collect()
    }

    pub fn hidden_app_entries<'a>(&self, apps: &'a AppRegistry) -> Vec<(usize, &'a DesktopApp)> {
        apps.apps()
            .iter()
            .enumerate()
            .filter(|(_, a)| self.is_app_hidden(&a.desktop_id))
            .collect()
    }

    pub fn open_app_menu(&mut self, desktop_id: String, is_hidden: bool, x: f32, y: f32) {
        self.app_menu = Some(AppTileMenu {
            desktop_id,
            is_hidden,
            anchor_x: x,
            anchor_y: y,
        });
    }

    pub fn close_app_menu(&mut self) -> bool {
        self.app_menu.take().is_some()
    }

    pub fn select_workspace(&mut self, idx: usize) -> bool {
        if self.workspaces.is_empty() {
            return false;
        }
        let clamped = idx.min(self.workspaces.len() - 1);
        if clamped == self.selected_ws_idx && (self.carousel_target - clamped as f32).abs() < 0.001
        {
            return false;
        }
        self.carousel_from = self.carousel_pos;
        self.selected_ws_idx = clamped;
        self.carousel_target = clamped as f32;
        self.selected_index = 0;
        true
    }

    pub fn selected_workspace(&self) -> Option<&WorkspaceInfo> {
        self.workspaces.get(self.selected_ws_idx)
    }

    pub fn workspace_window_count(&self, ws_idx: usize) -> usize {
        let Some(ws) = self.workspaces.get(ws_idx) else {
            return 0;
        };
        self.windows
            .iter()
            .filter(|w| w.display_ws_id == ws.id)
            .count()
    }

    pub fn windows_in_workspace(&self, ws_idx: usize) -> Vec<usize> {
        let Some(ws) = self.workspaces.get(ws_idx) else {
            return Vec::new();
        };
        self.windows
            .iter()
            .enumerate()
            .filter(|(_, w)| w.display_ws_id == ws.id)
            .map(|(i, _)| i)
            .collect()
    }

    pub fn search_results<'a>(&self, apps: &'a AppRegistry) -> (Vec<usize>, Vec<&'a DesktopApp>) {
        let q = self.search_query.trim().to_lowercase();
        let mut win_hits: Vec<(i32, usize)> = self
            .windows
            .iter()
            .enumerate()
            .filter_map(|(i, w)| score_window(&w.info.title, &w.info.app_id, &q).map(|s| (s, i)))
            .collect();
        win_hits.sort_by_key(|a| std::cmp::Reverse(a.0));
        let win_indices = win_hits.into_iter().map(|(_, i)| i).collect();

        let app_hits = apps
            .search(&self.search_query)
            .into_iter()
            .filter(|(_, a)| {
                let hid = self.is_app_hidden(&a.desktop_id);
                if self.viewing_hidden_folder {
                    hid
                } else {
                    !hid
                }
            })
            .map(|(_, a)| a)
            .collect();
        (win_indices, app_hits)
    }

    pub fn hit_test(&self, px: f32, py: f32) -> HitTarget {
        for (rect, target) in self.hit_regions.iter().rev() {
            if rect.contains(px, py) {
                return target.clone();
            }
        }
        HitTarget::Background
    }

    pub fn hit_test_workspace(&self, px: f32, py: f32) -> Option<usize> {
        for (rect, target) in self.hit_regions.iter().rev() {
            if rect.contains(px, py) {
                match target {
                    HitTarget::WorkspaceThumb(idx) | HitTarget::WorkspaceCard(idx) => {
                        return Some(*idx);
                    }
                    _ => {}
                }
            }
        }
        None
    }

    pub fn scroll_by(&mut self, dy: f32) {
        self.scroll_y = (self.scroll_y + dy).clamp(0.0, self.max_scroll_y);
    }

    pub fn app_grid_total_tiles(&self, apps: &AppRegistry) -> usize {
        if self.viewing_hidden_folder {
            self.hidden_app_entries(apps).len()
        } else {
            self.visible_apps(apps).len() + usize::from(!self.hidden_app_entries(apps).is_empty())
        }
    }

    pub fn ensure_app_grid_selected_visible(&mut self) {
        let cols = self.app_grid_cols.max(1);
        let row = self.selected_index / cols;
        let row_top = row as f32 * self.app_grid_row_step;
        let row_bottom = row_top + self.app_grid_tile_h;
        if row_top < self.scroll_y {
            self.scroll_y = row_top;
        } else if row_bottom > self.scroll_y + self.app_grid_view_h {
            self.scroll_y = (row_bottom - self.app_grid_view_h).max(0.0);
        }
        self.scroll_y = self.scroll_y.clamp(0.0, self.max_scroll_y);
    }

    pub fn move_app_grid_selection(&mut self, dx: isize, dy: isize, apps: &AppRegistry) -> bool {
        let total = self.app_grid_total_tiles(apps);
        if total == 0 {
            return false;
        }
        let cols = self.app_grid_cols.max(1);
        let prev = self.selected_index;
        let cur = prev.min(total - 1);
        let next = step_grid_index(cur, total, cols, dx, dy);
        self.selected_index = next;
        self.ensure_app_grid_selected_visible();
        next != prev
    }

    pub fn select_app_grid_end(&mut self, apps: &AppRegistry) {
        let total = self.app_grid_total_tiles(apps);
        if total > 0 {
            self.selected_index = total - 1;
        }
        self.ensure_app_grid_selected_visible();
    }

    pub fn remove_window_by_id(&mut self, id: &str) {
        self.windows.retain(|w| w.info.id != id);
        self.recompute_workspace_counts();
        self.windows_rev = self.windows_rev.wrapping_add(1);
        self.cached_stage = None;
        self.cached_stage_key = None;
    }

    pub fn move_window_local(&mut self, win_idx: usize, target_ws_idx: usize) {
        let Some(ws) = self.workspaces.get(target_ws_idx) else {
            return;
        };
        let ws_id = ws.id.clone();
        let ws_name = ws.name.clone();
        if let Some(win) = self.windows.get_mut(win_idx) {
            win.display_ws_id = ws_id.clone();
            if !win.info.minimized {
                win.info.workspace_id = ws_id;
                win.info.workspace_name = ws_name;
            }
        }
        self.recompute_workspace_counts();
        self.windows_rev = self.windows_rev.wrapping_add(1);
        self.cached_stage = None;
        self.cached_stage_key = None;
    }

    fn recompute_workspace_counts(&mut self) {
        for ws in &mut self.workspaces {
            ws.window_count = self
                .windows
                .iter()
                .filter(|w| w.display_ws_id == ws.id)
                .count();
        }
    }

    pub fn render(
        &mut self,
        pixmap: &mut Pixmap,
        scale: f32,
        text: &mut TextRenderer,
        icons: &mut IconCache,
        apps: &AppRegistry,
    ) {
        self.hit_regions.clear();
        let w = pixmap.width() as f32;
        let h = pixmap.height() as f32;
        let s = scale.max(1.0);
        let ease = ease_out_quart(self.anim_progress.clamp(0.0, 1.0));

        // 1. Ensure cached ambient backdrop tint matches current output size
        self.ensure_bg_cache(pixmap.width(), pixmap.height());

        // Compute top search bar & body bounds upfront
        let top_pad = 14.0 * s;
        let search_w = (w * 0.36).clamp(320.0 * s, 490.0 * s);
        let search_h = 40.0 * s;
        let search_x = (w - search_w) * 0.5;
        let search_y = top_pad - (1.0 - ease) * 10.0 * s;
        let search_rect = RectF {
            x: search_x,
            y: search_y,
            w: search_w,
            h: search_h,
        };
        let settled_body_top = top_pad + search_h + 10.0 * s;
        let body_top = search_y + search_h + 10.0 * s;
        let body_bottom = h - 76.0 * s;

        // 2. Main Body (uses steady-state stage cache for Overview so hover/caret/drag & open zoom stay fast at 3440x1440)
        if !self.search_query.trim().is_empty() {
            self.copy_bg_into(pixmap);
            let area = RectF {
                x: 42.0 * s,
                y: body_top + 10.0 * s,
                w: (w - 84.0 * s).max(200.0 * s),
                h: (body_bottom - body_top - 10.0 * s).max(120.0 * s),
            };
            self.render_search_results(pixmap, area, s, text, icons, apps);
        } else {
            match self.mode {
                OverlayViewMode::Overview => {
                    let carousel_settled = (self.carousel_pos - self.carousel_target).abs() < 0.001;
                    let dragged_idx = self
                        .drag_window
                        .as_ref()
                        .filter(|d| d.active)
                        .map(|d| d.win_idx);
                    if carousel_settled {
                        let want_fast = self.anim_progress < 0.999;
                        let key = OverviewStageKey {
                            pw: pixmap.width(),
                            ph: pixmap.height(),
                            scale_milli: (s * 1000.0).round() as u32,
                            selected_ws_idx: self.selected_ws_idx,
                            windows_rev: self.windows_rev,
                            dragged_idx,
                            fast: want_fast,
                        };
                        let need_stage = self.cached_stage_key.as_ref() != Some(&key)
                            || self.cached_stage.is_none();
                        if need_stage {
                            let mut stage_pm = self.cached_stage.take().filter(|pm| {
                                pm.width() == pixmap.width() && pm.height() == pixmap.height()
                            });
                            if stage_pm.is_none() {
                                stage_pm = Pixmap::new(pixmap.width(), pixmap.height());
                            }
                            if let Some(mut stage) = stage_pm {
                                self.copy_bg_into(&mut stage);
                                let mut hits = Vec::new();
                                let mut mm_rings = Vec::new();
                                let mut ws_borders = Vec::new();
                                let mut win_overlays = Vec::new();
                                self.render_gnome_overview_stage(
                                    &mut stage,
                                    w,
                                    settled_body_top,
                                    body_bottom,
                                    s,
                                    1.0,
                                    dragged_idx,
                                    want_fast,
                                    text,
                                    icons,
                                    &mut hits,
                                    &mut mm_rings,
                                    &mut ws_borders,
                                    &mut win_overlays,
                                );
                                self.cached_stage = Some(stage);
                                self.cached_stage_key = Some(key);
                                self.cached_stage_hits = hits;
                                self.cached_minimap_rings = mm_rings;
                                self.cached_ws_borders = ws_borders;
                                self.cached_win_overlays = win_overlays;
                            }
                        }
                        if self.anim_progress >= 0.999 {
                            if let Some(stage) = &self.cached_stage {
                                pixmap.data_mut().copy_from_slice(stage.data());
                            } else {
                                self.copy_bg_into(pixmap);
                            }
                            self.hit_regions.extend_from_slice(&self.cached_stage_hits);
                            self.render_gnome_overview_dynamic(pixmap, s, true);
                        } else {
                            if let Some(stage) = &self.cached_stage {
                                let anim_scale = 0.955 + 0.045 * ease;
                                blit_scaled_center_nearest(
                                    pixmap,
                                    self.cached_bg.as_ref(),
                                    stage,
                                    anim_scale,
                                );
                            } else {
                                self.copy_bg_into(pixmap);
                            }
                            self.hit_regions.extend_from_slice(&self.cached_stage_hits);
                        }
                    } else {
                        self.copy_bg_into(pixmap);
                        let mut mm_rings = Vec::new();
                        let mut ws_borders = Vec::new();
                        let mut win_overlays = Vec::new();
                        let mut stage_hits = Vec::new();
                        self.render_gnome_overview_stage(
                            pixmap,
                            w,
                            body_top,
                            body_bottom,
                            s,
                            ease,
                            dragged_idx,
                            true,
                            text,
                            icons,
                            &mut stage_hits,
                            &mut mm_rings,
                            &mut ws_borders,
                            &mut win_overlays,
                        );
                        self.hit_regions.extend(stage_hits);
                        self.render_gnome_overview_dynamic_slices(
                            pixmap,
                            s,
                            &mm_rings,
                            &ws_borders,
                            &win_overlays,
                        );
                    }
                }
                OverlayViewMode::AppGrid => {
                    self.copy_bg_into(pixmap);
                    let area = RectF {
                        x: 42.0 * s,
                        y: body_top + 10.0 * s,
                        w: (w - 84.0 * s).max(200.0 * s),
                        h: (body_bottom - body_top - 10.0 * s).max(120.0 * s),
                    };
                    self.render_app_grid(pixmap, area, s, ease, text, icons, apps);
                }
            }
        }

        // 3. Top Search Bar (drawn after body so it stays crisp and wins hit-testing)
        self.render_search_bar(pixmap, search_rect, s, ease, text);

        // 4. Integrated Bottom macOS/GNOME Dock (drawn last so tooltips/icons stay on top)
        let dock_hover = match &self.hover_target {
            Some(HitTarget::Dock(dh)) => Some(*dh),
            _ => None,
        };
        self.dock.set_hover(dock_hover);
        let apps_grid_active = self.mode == OverlayViewMode::AppGrid;
        self.dock.render(pixmap, s, text, icons, apps_grid_active);
        for (rect, dhit) in &self.dock.hit_regions {
            self.hit_regions.push((*rect, HitTarget::Dock(*dhit)));
        }
    }

    fn ensure_bg_cache(&mut self, pw: u32, ph: u32) {
        let need_bg = self
            .cached_bg
            .as_ref()
            .map(|b| b.width() != pw || b.height() != ph)
            .unwrap_or(true);
        if !need_bg {
            return;
        }
        if let Some(bg_canvas) = build_overview_bg_pixmap(pw, ph, self.backdrop.as_ref()) {
            self.cached_bg = Some(bg_canvas);
        }
        self.cached_stage = None;
        self.cached_stage_key = None;
    }

    fn copy_bg_into(&self, pixmap: &mut Pixmap) {
        if let Some(bg) = &self.cached_bg {
            pixmap.data_mut().copy_from_slice(bg.data());
        } else {
            pixmap.fill(theme::canvas_bg());
        }
    }

    fn render_search_bar(
        &mut self,
        pixmap: &mut Pixmap,
        search_rect: RectF,
        s: f32,
        ease: f32,
        text: &mut TextRenderer,
    ) {
        let search_x = search_rect.x;
        let search_y = search_rect.y;
        let search_w = search_rect.w;
        let search_h = search_rect.h;
        let search_active = !self.search_query.is_empty();
        draw_shadow_rounded_rect(
            pixmap,
            search_x,
            search_y,
            search_w,
            search_h,
            search_h * 0.5,
            3,
        );
        fill_rounded_rect(
            pixmap,
            search_x,
            search_y,
            search_w,
            search_h,
            search_h * 0.5,
            theme::surface(),
        );
        stroke_rounded_rect(
            pixmap,
            search_x,
            search_y,
            search_w,
            search_h,
            search_h * 0.5,
            if search_active { 1.8 * s } else { 1.0 * s },
            if search_active {
                theme::accent()
            } else {
                theme::border()
            },
        );
        draw_search_icon(
            pixmap,
            search_x + 22.0 * s,
            search_y + search_h * 0.5,
            7.8 * s,
            if search_active {
                theme::accent()
            } else {
                theme::text_muted()
            },
        );

        let text_x = search_x + 40.0 * s;
        let font_sz = 14.0 * s;
        let baseline = search_y + search_h * 0.5 + font_sz * 0.34;
        if self.search_query.is_empty() {
            text.draw(
                pixmap,
                crate::i18n::tr("Поиск окон и приложений…", "Search windows and apps…"),
                text_x,
                baseline,
                font_sz,
                theme::text_muted(),
                false,
            );
            if self.caret_visible && ease > 0.85 {
                fill_rect(
                    pixmap,
                    text_x,
                    search_y + 11.0 * s,
                    1.5 * s,
                    search_h - 22.0 * s,
                    Color::from_rgba8(160, 175, 200, 140),
                );
            }
        } else {
            let max_text_w = search_w - 78.0 * s;
            let disp = text.ellipsize(&self.search_query, max_text_w, font_sz, false);
            let tw = text.measure(&disp, font_sz, false);
            if self.search_all_selected {
                fill_rounded_rect(
                    pixmap,
                    text_x - 3.0 * s,
                    search_y + 8.0 * s,
                    (tw + 6.0 * s).min(max_text_w + 6.0 * s),
                    search_h - 16.0 * s,
                    4.0 * s,
                    theme::accent_alpha(125),
                );
            }
            text.draw(
                pixmap,
                &disp,
                text_x,
                baseline,
                font_sz,
                theme::text(),
                false,
            );
            if !self.search_all_selected && self.caret_visible {
                fill_rect(
                    pixmap,
                    text_x + tw + 2.0 * s,
                    search_y + 10.0 * s,
                    2.0 * s,
                    search_h - 20.0 * s,
                    theme::accent(),
                );
            }
            let clear_r = 12.0 * s;
            let clear_cx = search_x + search_w - 21.0 * s;
            let clear_cy = search_y + search_h * 0.5;
            let clear_rect = RectF {
                x: clear_cx - clear_r,
                y: clear_cy - clear_r,
                w: clear_r * 2.0,
                h: clear_r * 2.0,
            };
            if matches!(self.hover_target, Some(HitTarget::SearchClear)) {
                fill_rounded_rect(
                    pixmap,
                    clear_rect.x,
                    clear_rect.y,
                    clear_rect.w,
                    clear_rect.h,
                    clear_r,
                    theme::hover_overlay(),
                );
            }
            draw_close_icon(
                pixmap,
                clear_cx,
                clear_cy,
                4.0 * s,
                1.7 * s,
                theme::text_muted(),
            );
            self.hit_regions.push((clear_rect, HitTarget::SearchClear));
        }
        self.hit_regions.push((search_rect, HitTarget::SearchBar));
    }

    #[allow(clippy::too_many_arguments)]
    fn render_gnome_overview_stage(
        &self,
        pixmap: &mut Pixmap,
        screen_w: f32,
        top_y: f32,
        bottom_y: f32,
        s: f32,
        ease: f32,
        dragged_idx: Option<usize>,
        fast: bool,
        text: &mut TextRenderer,
        icons: &mut IconCache,
        out_hits: &mut Vec<(RectF, HitTarget)>,
        out_minimap_rings: &mut Vec<CachedMinimapRing>,
        out_ws_borders: &mut Vec<CachedWorkspaceBorder>,
        out_win_overlays: &mut Vec<CachedWindowOverlay>,
    ) {
        // A. Top GNOME Workspace Minimap Strip (when >= 2 workspaces)
        let mut carousel_top = top_y + 4.0 * s;
        if self.workspaces.len() >= 2 {
            let strip_h = 66.0 * s;
            let thumb_h = 58.0 * s;
            let thumb_w = (thumb_h * self.monitor_aspect)
                .round()
                .clamp(88.0 * s, 168.0 * s);
            let gap = 14.0 * s;
            let n = self.workspaces.len();
            let total_w = n as f32 * thumb_w + (n - 1) as f32 * gap;
            let start_x = (screen_w - total_w) * 0.5;
            let ty = top_y + (strip_h - thumb_h) * 0.5 - (1.0 - ease) * 10.0 * s;

            // Subtle backing tray behind minimap thumbnails
            fill_rounded_rect(
                pixmap,
                start_x - 10.0 * s,
                ty - 7.0 * s,
                total_w + 20.0 * s,
                thumb_h + 14.0 * s,
                12.0 * s,
                theme::tray_bg(),
            );

            for ws_idx in 0..n {
                let tx = start_x + ws_idx as f32 * (thumb_w + gap);
                let trect = RectF {
                    x: tx,
                    y: ty,
                    w: thumb_w,
                    h: thumb_h,
                };
                let selected = ws_idx == self.selected_ws_idx;
                let wall = if selected {
                    self.wall_center.as_ref()
                } else {
                    self.wall_dim.as_ref()
                };
                if let Some(wall) = wall {
                    if fast {
                        draw_pixmap_cover_rounded_fast(
                            pixmap,
                            wall,
                            tx,
                            ty,
                            thumb_w,
                            thumb_h,
                            7.0 * s,
                        );
                    } else {
                        draw_pixmap_cover_rounded(pixmap, wall, tx, ty, thumb_w, thumb_h, 7.0 * s);
                    }
                } else {
                    fill_rounded_rect(pixmap, tx, ty, thumb_w, thumb_h, 7.0 * s, theme::card_bg());
                }

                // Mini window previews inside this minimap card
                let ws_wins = self.windows_in_workspace(ws_idx);
                if !ws_wins.is_empty() {
                    let inner = RectF {
                        x: tx + 6.0 * s,
                        y: ty + 6.0 * s,
                        w: thumb_w - 12.0 * s,
                        h: thumb_h - 12.0 * s,
                    };
                    let ratios: Vec<f32> =
                        ws_wins.iter().map(|&wi| self.window_aspect(wi)).collect();
                    let mini_rects = layout_window_grid(inner, &ratios, 4.0 * s, 4.0 * s);
                    for (&wi, mr) in ws_wins.iter().zip(mini_rects.iter()) {
                        let win = &self.windows[wi];
                        if let Some(thumb) = &win.thumbnail {
                            if !aspect_matches(thumb, mr) {
                                fill_rounded_rect(
                                    pixmap,
                                    mr.x,
                                    mr.y,
                                    mr.w,
                                    mr.h,
                                    2.5 * s,
                                    Color::from_rgba8(42, 46, 58, 240),
                                );
                            }
                            if fast {
                                draw_pixmap_contain_rounded_fast(
                                    pixmap,
                                    thumb,
                                    mr.x,
                                    mr.y,
                                    mr.w,
                                    mr.h,
                                    2.5 * s,
                                );
                            } else {
                                draw_pixmap_contain_rounded(
                                    pixmap,
                                    thumb,
                                    mr.x,
                                    mr.y,
                                    mr.w,
                                    mr.h,
                                    2.5 * s,
                                );
                            }
                        } else {
                            fill_rounded_rect(
                                pixmap,
                                mr.x,
                                mr.y,
                                mr.w,
                                mr.h,
                                2.5 * s,
                                Color::from_rgba8(42, 46, 58, 240),
                            );
                            stroke_rounded_rect(
                                pixmap,
                                mr.x,
                                mr.y,
                                mr.w,
                                mr.h,
                                2.5 * s,
                                0.8 * s,
                                Color::from_rgba8(200, 210, 230, 120),
                            );
                        }
                    }
                }

                // Small workspace index pill in bottom-right corner
                let lbl = self.workspaces[ws_idx].name.clone();
                let bw = (text.measure(&lbl, 9.5 * s, true) + 9.0 * s).max(16.0 * s);
                let bh = 14.0 * s;
                let bx = tx + thumb_w - bw - 4.0 * s;
                let by = ty + thumb_h - bh - 4.0 * s;
                fill_rounded_rect(
                    pixmap,
                    bx,
                    by,
                    bw,
                    bh,
                    bh * 0.5,
                    if selected {
                        theme::accent()
                    } else {
                        theme::surface()
                    },
                );
                text.draw_centered(
                    pixmap,
                    &lbl,
                    bx + bw * 0.5,
                    by + bh * 0.5 + 3.2 * s,
                    9.5 * s,
                    if selected {
                        theme::accent_fg()
                    } else {
                        theme::text()
                    },
                    true,
                );

                out_minimap_rings.push(CachedMinimapRing {
                    ws_idx,
                    rect: trect,
                    radius: 7.0 * s,
                });
                out_hits.push((trect, HitTarget::WorkspaceThumb(ws_idx)));
            }
            carousel_top = top_y + strip_h + 10.0 * s;
        }

        // B. Main GNOME Horizontal Workspace Carousel
        let stage = RectF {
            x: 0.0,
            y: carousel_top,
            w: screen_w,
            h: (bottom_y - carousel_top).max(160.0 * s),
        };
        let slots = layout_workspace_carousel(
            stage,
            self.workspaces.len(),
            self.carousel_pos,
            self.monitor_aspect,
            18.0 * s,
        );

        // Draw non-center peeking cards first so center card renders cleanly on top
        let mut ordered = slots;
        ordered.sort_by_key(|sl| sl.is_center);

        for slot in ordered {
            let ws_idx = slot.ws_idx;
            let anim_scale = 0.955 + 0.045 * ease;
            let cw = slot.rect.w * anim_scale;
            let ch = slot.rect.h * anim_scale;
            let card = RectF {
                x: slot.rect.x + (slot.rect.w - cw) * 0.5,
                y: slot.rect.y + (slot.rect.h - ch) * 0.5,
                w: cw,
                h: ch,
            };
            let radius = 16.0 * s * slot.scale;

            // Desktop card shadow + pre-tinted wallpaper background
            let ws_shadow_layers = if fast {
                if slot.is_center {
                    1
                } else {
                    0
                }
            } else if slot.is_center {
                3
            } else {
                2
            };
            if ws_shadow_layers > 0 {
                draw_shadow_rounded_rect(
                    pixmap,
                    card.x,
                    card.y,
                    card.w,
                    card.h,
                    radius,
                    ws_shadow_layers,
                );
            }
            let wall = if slot.is_center {
                self.wall_center.as_ref()
            } else {
                self.wall_dim.as_ref()
            };
            if let Some(wall) = wall {
                if fast {
                    draw_pixmap_cover_rounded_fast(
                        pixmap, wall, card.x, card.y, card.w, card.h, radius,
                    );
                } else {
                    draw_pixmap_cover_rounded(pixmap, wall, card.x, card.y, card.w, card.h, radius);
                }
            } else {
                fill_rounded_rect(
                    pixmap,
                    card.x,
                    card.y,
                    card.w,
                    card.h,
                    radius,
                    theme::card_bg(),
                );
            }

            // Register workspace background hit region (before window cards so windows win)
            out_hits.push((card, HitTarget::WorkspaceCard(ws_idx)));

            let ws_wins = self.windows_in_workspace(ws_idx);

            // Render windows inside this workspace card (empty workspaces show clean wallpaper only)
            if !ws_wins.is_empty() {
                let pad_x = 18.0 * s * slot.scale;
                let pad_top = 18.0 * s * slot.scale;
                let pad_bot = 36.0 * s * slot.scale;
                let inner = RectF {
                    x: card.x + pad_x,
                    y: card.y + pad_top,
                    w: (card.w - pad_x * 2.0).max(60.0),
                    h: (card.h - pad_top - pad_bot).max(50.0),
                };
                let ratios: Vec<f32> = ws_wins.iter().map(|&wi| self.window_aspect(wi)).collect();
                let rects = layout_window_grid(
                    inner,
                    &ratios,
                    16.0 * s * slot.scale,
                    36.0 * s * slot.scale,
                );

                for (pos, (&wi, wrect)) in ws_wins.iter().zip(rects.iter()).enumerate() {
                    let win = &self.windows[wi];
                    let is_dragged = dragged_idx == Some(wi);
                    let wrad = 9.0 * s * slot.scale;

                    if !is_dragged && !fast {
                        draw_shadow_rounded_rect(
                            pixmap, wrect.x, wrect.y, wrect.w, wrect.h, wrad, 2,
                        );
                    }
                    if let Some(thumb) = &win.thumbnail {
                        if !is_dragged {
                            if !aspect_matches(thumb, wrect) {
                                fill_rounded_rect(
                                    pixmap,
                                    wrect.x,
                                    wrect.y,
                                    wrect.w,
                                    wrect.h,
                                    wrad,
                                    Color::from_rgba8(30, 33, 42, 255),
                                );
                            }
                            if fast {
                                draw_pixmap_contain_rounded_fast(
                                    pixmap, thumb, wrect.x, wrect.y, wrect.w, wrect.h, wrad,
                                );
                            } else {
                                draw_pixmap_contain_rounded(
                                    pixmap, thumb, wrect.x, wrect.y, wrect.w, wrect.h, wrad,
                                );
                            }
                        } else {
                            fill_rounded_rect(
                                pixmap,
                                wrect.x,
                                wrect.y,
                                wrect.w,
                                wrect.h,
                                wrad,
                                Color::from_rgba8(30, 33, 42, 120),
                            );
                            // Ghost placeholder while dragging
                            stroke_rounded_rect(
                                pixmap,
                                wrect.x,
                                wrect.y,
                                wrect.w,
                                wrect.h,
                                wrad,
                                1.5 * s,
                                Color::from_rgba8(140, 175, 240, 140),
                            );
                        }
                    } else {
                        fill_rounded_rect(
                            pixmap,
                            wrect.x,
                            wrect.y,
                            wrect.w,
                            wrect.h,
                            wrad,
                            Color::from_rgba8(30, 33, 42, if is_dragged { 120 } else { 255 }),
                        );
                        if !is_dragged {
                            let isz = (wrect.w.min(wrect.h) * 0.34).clamp(28.0 * s, 64.0 * s);
                            let ix = wrect.x + (wrect.w - isz) * 0.5;
                            let iy = wrect.y + (wrect.h - isz) * 0.5;
                            draw_icon_or_badge(
                                pixmap,
                                icons,
                                text,
                                win.icon_name.as_deref(),
                                &win.info.app_id,
                                ix,
                                iy,
                                isz,
                                (isz.ceil() as u32).clamp(32, 192),
                            );
                        }
                    }

                    // Caption pill below window thumbnail (stays legible over any wallpaper)
                    let sc = slot.scale.max(0.84);
                    let cap_h = 26.0 * s * sc;
                    let isz = 16.0 * s * sc;
                    let cfs = 12.0 * s * slot.scale.max(0.85);
                    let pad_h = 9.0 * s * sc;
                    let max_tw = (wrect.w - isz - pad_h * 2.0 - 7.0 * s).max(24.0);
                    let disp = text.ellipsize(&win.info.title, max_tw, cfs, false);
                    let tw = text.measure(&disp, cfs, false);
                    let pill_w = (isz + 6.0 * s + tw + pad_h * 2.0).min(wrect.w);
                    let pill_x = wrect.x + (wrect.w - pill_w) * 0.5;
                    let pill_y = wrect.y + wrect.h + 5.0 * s * slot.scale;
                    fill_rounded_rect(
                        pixmap,
                        pill_x,
                        pill_y,
                        pill_w,
                        cap_h,
                        cap_h * 0.5,
                        theme::caption_pill_bg(),
                    );
                    if !fast {
                        stroke_rounded_rect(
                            pixmap,
                            pill_x,
                            pill_y,
                            pill_w,
                            cap_h,
                            cap_h * 0.5,
                            1.0 * s,
                            theme::border_subtle(),
                        );
                    }
                    let ix = pill_x + pad_h;
                    let iy = pill_y + (cap_h - isz) * 0.5;
                    draw_icon_or_badge(
                        pixmap,
                        icons,
                        text,
                        win.icon_name.as_deref(),
                        &win.info.app_id,
                        ix,
                        iy,
                        isz,
                        (isz.ceil() as u32).clamp(32, 192),
                    );
                    text.draw(
                        pixmap,
                        &disp,
                        ix + isz + 6.0 * s,
                        pill_y + cap_h * 0.5 + cfs * 0.34,
                        cfs,
                        if slot.is_center {
                            theme::text()
                        } else {
                            Color::from_rgba8(226, 230, 240, 235)
                        },
                        false,
                    );

                    // Only register clickable windows if visibly inside screen bounds
                    if wrect.x + wrect.w > 0.0 && wrect.x < screen_w {
                        out_hits.push((
                            RectF {
                                x: wrect.x,
                                y: wrect.y,
                                w: wrect.w,
                                h: wrect.h + cap_h + 7.0 * s * slot.scale,
                            },
                            HitTarget::WindowCard(wi),
                        ));
                    }

                    out_win_overlays.push(CachedWindowOverlay {
                        win_idx: wi,
                        pos_in_ws: pos,
                        rect: *wrect,
                        radius: wrad,
                        is_center: slot.is_center,
                        is_dragged,
                    });
                }
            }

            out_ws_borders.push(CachedWorkspaceBorder {
                ws_idx,
                rect: card,
                radius,
                is_center: slot.is_center,
            });
        }
    }

    fn render_gnome_overview_dynamic(&mut self, pixmap: &mut Pixmap, s: f32, use_cached: bool) {
        if use_cached {
            let mm_rings = std::mem::take(&mut self.cached_minimap_rings);
            let ws_borders = std::mem::take(&mut self.cached_ws_borders);
            let win_overlays = std::mem::take(&mut self.cached_win_overlays);
            self.render_gnome_overview_dynamic_slices(
                pixmap,
                s,
                &mm_rings,
                &ws_borders,
                &win_overlays,
            );
            self.cached_minimap_rings = mm_rings;
            self.cached_ws_borders = ws_borders;
            self.cached_win_overlays = win_overlays;
        }
    }

    fn render_gnome_overview_dynamic_slices(
        &mut self,
        pixmap: &mut Pixmap,
        s: f32,
        minimap_rings: &[CachedMinimapRing],
        ws_borders: &[CachedWorkspaceBorder],
        win_overlays: &[CachedWindowOverlay],
    ) {
        let drag_active = self.drag_window.as_ref().map(|d| d.active).unwrap_or(false);
        let drag_hover_ws = if drag_active {
            self.hover_target.as_ref().and_then(|t| match t {
                HitTarget::WorkspaceThumb(idx) | HitTarget::WorkspaceCard(idx) => Some(*idx),
                _ => None,
            })
        } else {
            None
        };

        // 1. Minimap selection / hover / drop rings
        for mr in minimap_rings {
            let selected = mr.ws_idx == self.selected_ws_idx;
            let hovered =
                matches!(self.hover_target, Some(HitTarget::WorkspaceThumb(i)) if i == mr.ws_idx);
            let is_drop = drag_hover_ws == Some(mr.ws_idx);
            let border_c = if is_drop || selected {
                theme::accent()
            } else if hovered {
                theme::text_muted()
            } else {
                theme::border_subtle()
            };
            stroke_rounded_rect(
                pixmap,
                mr.rect.x,
                mr.rect.y,
                mr.rect.w,
                mr.rect.h,
                mr.radius,
                if selected || is_drop {
                    2.4 * s
                } else {
                    1.0 * s
                },
                border_c,
            );
        }

        // 2. Desktop card outer borders
        for wb in ws_borders {
            let is_drop = drag_hover_ws == Some(wb.ws_idx);
            let card_hovered =
                matches!(self.hover_target, Some(HitTarget::WorkspaceCard(i)) if i == wb.ws_idx);
            let border_color = if is_drop {
                theme::accent()
            } else if wb.is_center {
                theme::accent_alpha(155)
            } else if card_hovered {
                theme::text_muted()
            } else {
                theme::border_subtle()
            };
            stroke_rounded_rect(
                pixmap,
                wb.rect.x,
                wb.rect.y,
                wb.rect.w,
                wb.rect.h,
                wb.radius,
                if is_drop {
                    2.8 * s
                } else if wb.is_center {
                    1.6 * s
                } else {
                    1.0 * s
                },
                border_color,
            );
        }

        // 3. Window highlight rings + hover close button (centered workspace only)
        let center_count = self.workspace_window_count(self.selected_ws_idx);
        let sel = if center_count > 0 {
            self.selected_index.min(center_count - 1)
        } else {
            0
        };
        for ov in win_overlays {
            if ov.is_dragged {
                continue;
            }
            let w_hovered = matches!(self.hover_target, Some(HitTarget::WindowCard(i)) if i == ov.win_idx)
                || matches!(self.hover_target, Some(HitTarget::WindowClose(i)) if i == ov.win_idx);
            let w_selected = ov.is_center && ov.pos_in_ws == sel && !drag_active;
            let wb = if w_hovered || w_selected {
                theme::accent()
            } else {
                theme::border_subtle()
            };
            stroke_rounded_rect(
                pixmap,
                ov.rect.x,
                ov.rect.y,
                ov.rect.w,
                ov.rect.h,
                ov.radius,
                if w_hovered || w_selected {
                    2.2 * s
                } else {
                    1.0 * s
                },
                wb,
            );

            if ov.is_center && w_hovered && !drag_active {
                let cr = 12.0 * s;
                let cx = ov.rect.x + ov.rect.w - 4.0 * s;
                let cy = ov.rect.y + 4.0 * s;
                let crect = RectF {
                    x: cx - cr,
                    y: cy - cr,
                    w: cr * 2.0,
                    h: cr * 2.0,
                };
                let close_hover =
                    matches!(self.hover_target, Some(HitTarget::WindowClose(i)) if i == ov.win_idx);
                fill_rounded_rect(
                    pixmap,
                    crect.x,
                    crect.y,
                    crect.w,
                    crect.h,
                    cr,
                    if close_hover {
                        theme::danger()
                    } else {
                        theme::surface()
                    },
                );
                stroke_rounded_rect(
                    pixmap,
                    crect.x,
                    crect.y,
                    crect.w,
                    crect.h,
                    cr,
                    1.1 * s,
                    theme::border(),
                );
                draw_close_icon(
                    pixmap,
                    cx,
                    cy,
                    4.2 * s,
                    1.7 * s,
                    if close_hover {
                        theme::danger_fg()
                    } else {
                        theme::text()
                    },
                );
                self.hit_regions
                    .push((crect, HitTarget::WindowClose(ov.win_idx)));
            }
        }

        // 4. Floating dragged window preview under cursor
        if let Some(drag) = &self.drag_window {
            if drag.active {
                if let Some(win) = self.windows.get(drag.win_idx) {
                    let ar = self.window_aspect(drag.win_idx);
                    let pw = 210.0 * s;
                    let ph = (pw / ar).clamp(110.0 * s, 180.0 * s);
                    let px = drag.cur_x - pw * 0.5;
                    let py = drag.cur_y - ph * 0.5;
                    draw_shadow_rounded_rect(pixmap, px, py, pw, ph, 10.0 * s, 5);
                    fill_rounded_rect(pixmap, px, py, pw, ph, 10.0 * s, theme::surface());
                    if let Some(thumb) = &win.thumbnail {
                        draw_pixmap_contain_rounded(pixmap, thumb, px, py, pw, ph, 10.0 * s);
                    }
                    stroke_rounded_rect(pixmap, px, py, pw, ph, 10.0 * s, 2.2 * s, theme::accent());
                }
            }
        }
    }

    fn window_aspect(&self, win_idx: usize) -> f32 {
        let w = &self.windows[win_idx];
        if let Some(thumb) = &w.thumbnail {
            if thumb.width() > 0 && thumb.height() > 0 {
                return (thumb.width() as f32 / thumb.height() as f32).clamp(0.45, 2.6);
            }
        }
        if w.info.width > 0 && w.info.height > 0 {
            (w.info.width as f32 / w.info.height as f32).clamp(0.45, 2.6)
        } else {
            16.0 / 10.0
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn render_app_grid(
        &mut self,
        pixmap: &mut Pixmap,
        mut area: RectF,
        s: f32,
        ease: f32,
        text: &mut TextRenderer,
        icons: &mut IconCache,
        apps: &AppRegistry,
    ) {
        let hidden_entries = self.hidden_app_entries(apps);
        if self.viewing_hidden_folder && hidden_entries.is_empty() {
            self.viewing_hidden_folder = false;
        }
        let entries: Vec<(usize, &DesktopApp)> = if self.viewing_hidden_folder {
            hidden_entries.clone()
        } else {
            self.visible_apps(apps)
        };
        let show_hidden_folder = !self.viewing_hidden_folder && !hidden_entries.is_empty();

        if self.viewing_hidden_folder {
            let hdr_h = 38.0 * s;
            let back_w = 104.0 * s;
            let back_rect = RectF {
                x: area.x + 12.0 * s,
                y: area.y,
                w: back_w,
                h: 30.0 * s,
            };
            let back_hov = matches!(self.hover_target, Some(HitTarget::HiddenBack));
            fill_rounded_rect(
                pixmap,
                back_rect.x,
                back_rect.y,
                back_rect.w,
                back_rect.h,
                15.0 * s,
                if back_hov {
                    theme::surface_hover()
                } else {
                    theme::surface()
                },
            );
            text.draw_centered(
                pixmap,
                crate::i18n::tr("← Назад", "← Back"),
                back_rect.x + back_rect.w * 0.5,
                back_rect.y + back_rect.h * 0.5 + 4.5 * s,
                12.5 * s,
                theme::text(),
                true,
            );
            self.hit_regions.push((back_rect, HitTarget::HiddenBack));

            let title = format!(
                "{} ({})",
                crate::i18n::tr("Скрытые приложения", "Hidden apps"),
                hidden_entries.len()
            );
            text.draw_centered(
                pixmap,
                &title,
                area.x + area.w * 0.5,
                area.y + 19.0 * s,
                14.5 * s,
                theme::text(),
                true,
            );
            area.y += hdr_h + 6.0 * s;
            area.h = (area.h - hdr_h - 6.0 * s).max(80.0 * s);
        }

        let total_tiles = entries.len() + usize::from(show_hidden_folder);
        if total_tiles == 0 {
            text.draw_centered(
                pixmap,
                crate::i18n::tr("Приложения не найдены", "No applications found"),
                area.x + area.w * 0.5,
                area.y + area.h * 0.45,
                17.0 * s,
                theme::text_muted(),
                true,
            );
            return;
        }

        let tile_w = 136.0 * s;
        let tile_h = 118.0 * s;
        let gap_x = 18.0 * s;
        let gap_y = 18.0 * s;
        let eff_w = area.w.min(1560.0 * s);
        let cols = (((eff_w + gap_x) / (tile_w + gap_x)).floor() as usize).clamp(2, 10);
        let grid_w = cols as f32 * tile_w + (cols - 1) as f32 * gap_x;
        let start_x = area.x + (area.w - grid_w) * 0.5;
        let rows = total_tiles.div_ceil(cols);
        let total_h = rows as f32 * tile_h + rows.saturating_sub(1) as f32 * gap_y;
        self.max_scroll_y = (total_h - area.h).max(0.0);
        self.scroll_y = self.scroll_y.clamp(0.0, self.max_scroll_y);
        self.app_grid_cols = cols;
        self.app_grid_tile_h = tile_h;
        self.app_grid_row_step = tile_h + gap_y;
        self.app_grid_view_h = area.h;

        let sel = self.selected_index.min(total_tiles - 1);
        let icon_sz = 56.0 * s;
        let icon_req = (icon_sz.ceil() as u32).clamp(48, 192);
        let y_slide = (1.0 - ease) * 20.0 * s;

        for (pos, &(orig_idx, app)) in entries.iter().enumerate() {
            let row = pos / cols;
            let col = pos % cols;
            let tx = start_x + col as f32 * (tile_w + gap_x);
            let ty = area.y + y_slide + row as f32 * (tile_h + gap_y) - self.scroll_y;
            if ty + tile_h < area.y - 8.0 * s || ty > area.y + area.h + 8.0 * s {
                continue;
            }
            let hovered = matches!(self.hover_target, Some(HitTarget::AppTile(i)) if i == orig_idx);
            let selected = pos == sel;
            if hovered || selected {
                fill_rounded_rect(
                    pixmap,
                    tx,
                    ty,
                    tile_w,
                    tile_h,
                    14.0 * s,
                    if selected {
                        theme::accent_soft()
                    } else {
                        theme::surface_hover()
                    },
                );
                if selected {
                    stroke_rounded_rect(
                        pixmap,
                        tx,
                        ty,
                        tile_w,
                        tile_h,
                        14.0 * s,
                        1.4 * s,
                        theme::accent(),
                    );
                }
            }

            let ix = tx + (tile_w - icon_sz) * 0.5;
            let iy = ty + 14.0 * s;
            let is_pinned =
                self.dock.items.iter().any(|it| {
                    it.pinned && it.desktop_id.as_deref() == Some(app.desktop_id.as_str())
                });
            if is_pinned {
                let px = tx + tile_w - 14.0 * s;
                let py = ty + 14.0 * s;
                let mut pb = tiny_skia::PathBuilder::new();
                pb.push_circle(px, py, 3.6 * s);
                if let Some(p) = pb.finish() {
                    let mut paint = tiny_skia::Paint::default();
                    paint.set_color(theme::accent());
                    paint.anti_alias = true;
                    pixmap.fill_path(
                        &p,
                        &paint,
                        tiny_skia::FillRule::Winding,
                        Transform::identity(),
                        None,
                    );
                }
            }
            if self.app_is_running(app, apps) {
                let rx = tx + tile_w * 0.5;
                let ry = ty + tile_h - 6.5 * s;
                fill_rounded_rect(
                    pixmap,
                    rx - 5.5 * s,
                    ry - 1.8 * s,
                    11.0 * s,
                    3.6 * s,
                    1.8 * s,
                    theme::accent(),
                );
            }
            draw_icon_or_badge(
                pixmap,
                icons,
                text,
                app.icon.as_deref(),
                &app.name,
                ix,
                iy,
                icon_sz,
                icon_req,
            );

            let lines = text.wrap_two_lines(&app.name, tile_w - 14.0 * s, 12.0 * s, false);
            for (li, line) in lines.iter().enumerate() {
                text.draw_centered(
                    pixmap,
                    line,
                    tx + tile_w * 0.5,
                    iy + icon_sz + 18.0 * s + li as f32 * 15.0 * s,
                    12.0 * s,
                    theme::text(),
                    false,
                );
            }

            if ty < area.y + area.h && ty + tile_h > area.y {
                let clipped_y = ty.max(area.y);
                let clipped_h = (ty + tile_h).min(area.y + area.h) - clipped_y;
                self.hit_regions.push((
                    RectF {
                        x: tx,
                        y: clipped_y,
                        w: tile_w,
                        h: clipped_h,
                    },
                    HitTarget::AppTile(orig_idx),
                ));
            }
        }

        if show_hidden_folder {
            let pos = entries.len();
            let row = pos / cols;
            let col = pos % cols;
            let tx = start_x + col as f32 * (tile_w + gap_x);
            let ty = area.y + y_slide + row as f32 * (tile_h + gap_y) - self.scroll_y;
            if ty + tile_h >= area.y - 8.0 * s && ty <= area.y + area.h + 8.0 * s {
                let hovered = matches!(self.hover_target, Some(HitTarget::HiddenFolder));
                let selected = pos == sel;
                if hovered || selected {
                    fill_rounded_rect(
                        pixmap,
                        tx,
                        ty,
                        tile_w,
                        tile_h,
                        14.0 * s,
                        if selected {
                            theme::accent_soft()
                        } else {
                            theme::surface_hover()
                        },
                    );
                }
                let fsz = icon_sz;
                let fx = tx + (tile_w - fsz) * 0.5;
                let fy = ty + 14.0 * s;
                fill_rounded_rect(pixmap, fx, fy, fsz, fsz, 14.0 * s, theme::surface());
                stroke_rounded_rect(pixmap, fx, fy, fsz, fsz, 14.0 * s, 1.1 * s, theme::border());
                let mini_sz = (fsz - 18.0 * s) * 0.5;
                let mini_req = (mini_sz.ceil() as u32).clamp(24, 96);
                for (mi, (_, happ)) in hidden_entries.iter().take(4).enumerate() {
                    let mx = fx + 6.0 * s + (mi % 2) as f32 * (mini_sz + 6.0 * s);
                    let my = fy + 6.0 * s + (mi / 2) as f32 * (mini_sz + 6.0 * s);
                    draw_icon_or_badge(
                        pixmap,
                        icons,
                        text,
                        happ.icon.as_deref(),
                        &happ.name,
                        mx,
                        my,
                        mini_sz,
                        mini_req,
                    );
                }
                let flbl = format!(
                    "{} ({})",
                    crate::i18n::tr("Скрытые", "Hidden"),
                    hidden_entries.len()
                );
                text.draw_centered(
                    pixmap,
                    &flbl,
                    tx + tile_w * 0.5,
                    fy + fsz + 18.0 * s,
                    12.0 * s,
                    theme::text(),
                    false,
                );
                if ty < area.y + area.h && ty + tile_h > area.y {
                    let clipped_y = ty.max(area.y);
                    let clipped_h = (ty + tile_h).min(area.y + area.h) - clipped_y;
                    self.hit_regions.push((
                        RectF {
                            x: tx,
                            y: clipped_y,
                            w: tile_w,
                            h: clipped_h,
                        },
                        HitTarget::HiddenFolder,
                    ));
                }
            }
        }

        if let Some(menu) = self.app_menu.clone() {
            let is_pinned =
                self.dock.items.iter().any(|it| {
                    it.pinned && it.desktop_id.as_deref() == Some(menu.desktop_id.as_str())
                });
            let is_running = apps
                .find_by_id(&menu.desktop_id)
                .map(|a| self.app_is_running(a, apps))
                .unwrap_or(false);
            let mut rows = vec![(
                if is_pinned {
                    crate::i18n::tr("Открепить от панели", "Unpin from dock")
                } else {
                    crate::i18n::tr("Закрепить в панели", "Pin to dock")
                },
                HitTarget::AppMenuPin(menu.desktop_id.clone()),
            )];
            if is_running {
                rows.push((
                    crate::i18n::tr("Новое окно", "New window"),
                    HitTarget::AppMenuNewWindow(menu.desktop_id.clone()),
                ));
            }
            rows.push((
                if menu.is_hidden {
                    crate::i18n::tr("Показать приложение", "Show application")
                } else {
                    crate::i18n::tr("Скрыть приложение", "Hide application")
                },
                HitTarget::AppMenuToggleHide(menu.desktop_id.clone()),
            ));
            let mw = 212.0 * s;
            let row_h = 34.0 * s;
            let pad_y = 6.0 * s;
            let mh = rows.len() as f32 * row_h + pad_y * 2.0;
            let pw = pixmap.width() as f32;
            let ph = pixmap.height() as f32;
            let mx = menu
                .anchor_x
                .clamp(8.0 * s, (pw - mw - 8.0 * s).max(8.0 * s));
            let my = menu
                .anchor_y
                .clamp(8.0 * s, (ph - mh - 8.0 * s).max(8.0 * s));
            draw_context_menu_box(pixmap, mx, my, mw, mh, s);
            let fs = 12.5 * s;
            for (ri, (lbl, target)) in rows.into_iter().enumerate() {
                let ry = my + pad_y + ri as f32 * row_h;
                let rrect = RectF {
                    x: mx + 5.0 * s,
                    y: ry,
                    w: mw - 10.0 * s,
                    h: row_h,
                };
                if self.hover_target.as_ref() == Some(&target) {
                    fill_rounded_rect(
                        pixmap,
                        rrect.x,
                        rrect.y,
                        rrect.w,
                        rrect.h,
                        8.0 * s,
                        theme::hover_overlay(),
                    );
                }
                text.draw(
                    pixmap,
                    lbl,
                    rrect.x + 12.0 * s,
                    rrect.y + rrect.h * 0.5 + fs * 0.34,
                    fs,
                    theme::text(),
                    false,
                );
                self.hit_regions.push((rrect, target));
            }
        }

        if self.max_scroll_y > 1.0 {
            let track_x = start_x + grid_w + 14.0 * s;
            let track_w = 5.0 * s;
            let thumb_h = ((area.h / total_h) * area.h).clamp(32.0 * s, area.h * 0.8);
            let thumb_y = area.y + (self.scroll_y / self.max_scroll_y) * (area.h - thumb_h);
            fill_rounded_rect(
                pixmap,
                track_x,
                area.y,
                track_w,
                area.h,
                track_w * 0.5,
                Color::from_rgba8(255, 255, 255, 18),
            );
            fill_rounded_rect(
                pixmap,
                track_x,
                thumb_y,
                track_w,
                thumb_h,
                track_w * 0.5,
                Color::from_rgba8(140, 155, 190, 140),
            );
        }
    }

    fn render_search_results(
        &mut self,
        pixmap: &mut Pixmap,
        area: RectF,
        s: f32,
        text: &mut TextRenderer,
        icons: &mut IconCache,
        apps: &AppRegistry,
    ) {
        let (win_hits, app_hits) = self.search_results(apps);
        let col_w = area.w.min(680.0 * s);
        let col_x = area.x + (area.w - col_w) * 0.5;
        let mut cy = area.y;
        let total_items = win_hits.len() + app_hits.len();
        if total_items == 0 {
            text.draw_centered(
                pixmap,
                crate::i18n::tr("Ничего не найдено", "Nothing found"),
                col_x + col_w * 0.5,
                area.y + 80.0 * s,
                16.0 * s,
                theme::text_muted(),
                true,
            );
            return;
        }
        let sel = self.selected_index.min(total_items - 1);
        let mut item_pos = 0usize;

        if !win_hits.is_empty() {
            text.draw(
                pixmap,
                crate::i18n::tr("Открытые окна", "Open windows"),
                col_x + 10.0 * s,
                cy + 14.0 * s,
                12.0 * s,
                theme::text_muted(),
                true,
            );
            cy += 26.0 * s;
            for (rank, win_idx) in win_hits.iter().take(5).enumerate() {
                let win = &self.windows[*win_idx];
                let row_h = 54.0 * s;
                if cy + row_h > area.y + area.h {
                    break;
                }
                let rect = RectF {
                    x: col_x,
                    y: cy,
                    w: col_w,
                    h: row_h,
                };
                let hovered =
                    matches!(self.hover_target, Some(HitTarget::SearchWindowRow(r)) if r == rank);
                let selected = item_pos == sel;
                fill_rounded_rect(
                    pixmap,
                    rect.x,
                    rect.y,
                    rect.w,
                    rect.h,
                    12.0 * s,
                    if selected {
                        theme::surface_selected()
                    } else if hovered {
                        theme::surface_hover()
                    } else {
                        theme::surface()
                    },
                );
                if selected {
                    stroke_rounded_rect(
                        pixmap,
                        rect.x,
                        rect.y,
                        rect.w,
                        rect.h,
                        12.0 * s,
                        1.5 * s,
                        theme::accent(),
                    );
                }
                let icon_sz = 32.0 * s;
                draw_icon_or_badge(
                    pixmap,
                    icons,
                    text,
                    win.icon_name.as_deref(),
                    &win.info.app_id,
                    rect.x + 12.0 * s,
                    rect.y + 11.0 * s,
                    icon_sz,
                    48,
                );
                let title = text.ellipsize(&win.info.title, col_w - 150.0 * s, 14.0 * s, true);
                text.draw(
                    pixmap,
                    &title,
                    rect.x + 56.0 * s,
                    rect.y + 24.0 * s,
                    14.0 * s,
                    theme::text(),
                    true,
                );
                let sub = format!(
                    "{}  •  {} {}",
                    win.info.app_id,
                    crate::i18n::tr("Стол", "Workspace"),
                    win.display_ws_id
                );
                let sub_disp = text.ellipsize(&sub, col_w - 150.0 * s, 11.5 * s, false);
                text.draw(
                    pixmap,
                    &sub_disp,
                    rect.x + 56.0 * s,
                    rect.y + 42.0 * s,
                    11.5 * s,
                    theme::text_muted(),
                    false,
                );
                self.hit_regions
                    .push((rect, HitTarget::SearchWindowRow(rank)));
                cy += row_h + 7.0 * s;
                item_pos += 1;
            }
            cy += 12.0 * s;
        }

        if !app_hits.is_empty() && cy + 40.0 * s <= area.y + area.h {
            text.draw(
                pixmap,
                crate::i18n::tr("Приложения", "Applications"),
                col_x + 10.0 * s,
                cy + 14.0 * s,
                12.0 * s,
                theme::text_muted(),
                true,
            );
            cy += 26.0 * s;
            for (rank, app) in app_hits.iter().enumerate() {
                let row_h = 54.0 * s;
                if cy + row_h > area.y + area.h {
                    break;
                }
                let rect = RectF {
                    x: col_x,
                    y: cy,
                    w: col_w,
                    h: row_h,
                };
                let hovered =
                    matches!(self.hover_target, Some(HitTarget::SearchAppRow(r)) if r == rank);
                let selected = item_pos == sel;
                fill_rounded_rect(
                    pixmap,
                    rect.x,
                    rect.y,
                    rect.w,
                    rect.h,
                    12.0 * s,
                    if selected {
                        theme::surface_selected()
                    } else if hovered {
                        theme::surface_hover()
                    } else {
                        theme::surface()
                    },
                );
                if selected {
                    stroke_rounded_rect(
                        pixmap,
                        rect.x,
                        rect.y,
                        rect.w,
                        rect.h,
                        12.0 * s,
                        1.5 * s,
                        theme::accent(),
                    );
                }
                let icon_sz = 34.0 * s;
                draw_icon_or_badge(
                    pixmap,
                    icons,
                    text,
                    app.icon.as_deref(),
                    &app.name,
                    rect.x + 12.0 * s,
                    rect.y + 10.0 * s,
                    icon_sz,
                    48,
                );
                let name = text.ellipsize(&app.name, col_w - 84.0 * s, 14.0 * s, true);
                text.draw(
                    pixmap,
                    &name,
                    rect.x + 58.0 * s,
                    rect.y + 24.0 * s,
                    14.0 * s,
                    theme::text(),
                    true,
                );
                let desc = if !app.generic_name.is_empty() {
                    &app.generic_name
                } else if !app.comment.is_empty() {
                    &app.comment
                } else {
                    &app.exec_bin
                };
                let desc_disp = text.ellipsize(desc, col_w - 84.0 * s, 11.5 * s, false);
                text.draw(
                    pixmap,
                    &desc_disp,
                    rect.x + 58.0 * s,
                    rect.y + 42.0 * s,
                    11.5 * s,
                    theme::text_muted(),
                    false,
                );
                self.hit_regions.push((rect, HitTarget::SearchAppRow(rank)));
                cy += row_h + 7.0 * s;
                item_pos += 1;
            }
        }
    }
}

pub fn layout_workspace_carousel(
    stage: RectF,
    ws_count: usize,
    carousel_pos: f32,
    monitor_aspect: f32,
    gap: f32,
) -> Vec<CarouselSlot> {
    if ws_count == 0 {
        return Vec::new();
    }
    let ar = monitor_aspect.clamp(1.1, 2.6);
    // Keep center workspace big & crisp while leaving room on BOTH sides for peeking neighbors!
    let max_h = (stage.h * 0.96).max(160.0);
    let max_w = if ws_count > 1 {
        stage.w * 0.74
    } else {
        stage.w * 0.86
    };
    let mut center_h = max_h;
    let mut center_w = center_h * ar;
    if center_w > max_w {
        center_w = max_w;
        center_h = center_w / ar;
    }

    let neighbor_scale = 0.86f32;
    let stage_cx = stage.x + stage.w * 0.5;
    let stage_cy = stage.y + stage.h * 0.5;

    let mut out = Vec::new();
    for ws_idx in 0..ws_count {
        let diff = ws_idx as f32 - carousel_pos;
        if diff.abs() > 1.85 {
            continue;
        }
        let abs_d = diff.abs().min(1.0);
        let scale = 1.0 - (1.0 - neighbor_scale) * abs_d;
        let w = center_w * scale;
        let h = center_h * scale;

        // Horizontal distance from stage center: exact edge-to-edge gap for immediate neighbors
        let unit_step = center_w * 0.5 + gap + (center_w * neighbor_scale) * 0.5;
        let cx = stage_cx + diff * unit_step;
        let x = cx - w * 0.5;
        let y = stage_cy - h * 0.5;
        let opacity = (1.0 - 0.35 * abs_d).clamp(0.4, 1.0);
        out.push(CarouselSlot {
            ws_idx,
            rect: RectF { x, y, w, h },
            scale,
            opacity,
            is_center: diff.abs() < 0.45,
        });
    }
    out
}

pub fn layout_window_grid(
    area: RectF,
    aspect_ratios: &[f32],
    gap_x: f32,
    gap_y: f32,
) -> Vec<RectF> {
    let n = aspect_ratios.len();
    if n == 0 {
        return Vec::new();
    }
    let cols = match n {
        1 => 1,
        2 => 2,
        3..=6 => 3.min(n),
        7..=12 => 4,
        _ => 5,
    };
    let rows = n.div_ceil(cols);
    let cell_w = ((area.w - gap_x * (cols - 1) as f32) / cols as f32).max(20.0);
    let cell_h = ((area.h - gap_y * (rows - 1) as f32) / rows as f32).max(16.0);

    let mut out = Vec::with_capacity(n);
    for row in 0..rows {
        let start = row * cols;
        let end = (start + cols).min(n);
        let row_count = end - start;
        let row_total_w = row_count as f32 * cell_w + (row_count - 1) as f32 * gap_x;
        let row_x = area.x + (area.w - row_total_w) * 0.5;
        let total_grid_h = rows as f32 * cell_h + (rows - 1) as f32 * gap_y;
        let grid_y = area.y + (area.h - total_grid_h) * 0.5;
        let row_y = grid_y + row as f32 * (cell_h + gap_y);

        for (c, &ratio) in aspect_ratios[start..end].iter().enumerate() {
            let max_w = if n == 1 { cell_w * 0.84 } else { cell_w };
            let max_h = if n == 1 { cell_h * 0.86 } else { cell_h };
            let mut cw = max_w;
            let mut ch = cw / ratio;
            if ch > max_h {
                ch = max_h;
                cw = ch * ratio;
            }
            let cx = row_x + c as f32 * (cell_w + gap_x) + (cell_w - cw) * 0.5;
            let cy = row_y + (cell_h - ch) * 0.5;
            out.push(RectF {
                x: cx,
                y: cy,
                w: cw,
                h: ch,
            });
        }
    }
    out
}

pub fn build_overview_bg_pixmap(pw: u32, ph: u32, backdrop: Option<&Pixmap>) -> Option<Pixmap> {
    let mut bg_canvas = Pixmap::new(pw, ph)?;
    bg_canvas.fill(theme::canvas_bg());
    if let Some(bg) = backdrop {
        let tw = bg.width().max(1);
        let th = bg.height().max(1);
        if let Some(mut tiny) = Pixmap::new(tw, th) {
            tiny.fill(theme::canvas_bg());
            let paint = PixmapPaint {
                opacity: 0.18,
                quality: FilterQuality::Nearest,
                ..PixmapPaint::default()
            };
            tiny.draw_pixmap(0, 0, bg.as_ref(), &paint, Transform::identity(), None);
            fill_rect(
                &mut tiny,
                0.0,
                0.0,
                tw as f32,
                th as f32,
                theme::backdrop_tint(),
            );
            let w = pw as f32;
            let h = ph as f32;
            let bg_scale = (w / tw as f32).max(h / th as f32);
            let dw = tw as f32 * bg_scale;
            let dh = th as f32 * bg_scale;
            let tx = (w - dw) * 0.5;
            let ty = (h - dh) * 0.5;
            let up_paint = PixmapPaint {
                quality: FilterQuality::Bilinear,
                ..PixmapPaint::default()
            };
            bg_canvas.draw_pixmap(
                0,
                0,
                tiny.as_ref(),
                &up_paint,
                Transform::from_scale(bg_scale, bg_scale).post_translate(tx, ty),
                None,
            );
        }
    }
    Some(bg_canvas)
}

pub fn step_grid_index(cur: usize, total: usize, cols: usize, dx: isize, dy: isize) -> usize {
    if total == 0 {
        return 0;
    }
    let cols = cols.max(1);
    let cur = cur.min(total - 1);
    if dx > 0 {
        (cur + dx as usize).min(total - 1)
    } else if dx < 0 {
        cur.saturating_sub((-dx) as usize)
    } else if dy > 0 {
        let step = (dy as usize).saturating_mul(cols);
        if cur + step < total {
            cur + step
        } else if cur / cols < (total - 1) / cols {
            total - 1
        } else {
            cur
        }
    } else if dy < 0 {
        let step = ((-dy) as usize).saturating_mul(cols);
        if cur >= step {
            cur - step
        } else {
            cur % cols
        }
    } else {
        cur
    }
}

pub fn ease_out_cubic(t: f32) -> f32 {
    let inv = 1.0 - t;
    1.0 - inv * inv * inv
}

pub fn ease_out_quart(t: f32) -> f32 {
    let inv = 1.0 - t;
    1.0 - inv * inv * inv * inv
}

pub fn ease_out_quint(t: f32) -> f32 {
    let inv = 1.0 - t;
    1.0 - inv * inv * inv * inv * inv
}

fn aspect_matches(pm: &Pixmap, rect: &RectF) -> bool {
    let pa = pm.width() as f32 / pm.height().max(1) as f32;
    let ra = rect.w / rect.h.max(1.0);
    (pa - ra).abs() / pa.max(ra).max(1e-6) <= 0.02
}

fn blit_scaled_center_nearest(dst: &mut Pixmap, bg: Option<&Pixmap>, src: &Pixmap, scale: f32) {
    let pw = dst.width() as usize;
    let ph = dst.height() as usize;
    if src.width() as usize != pw || src.height() as usize != ph || pw == 0 || ph == 0 {
        return;
    }
    let dw = ((pw as f32 * scale).round() as usize).clamp(1, pw);
    let dh = ((ph as f32 * scale).round() as usize).clamp(1, ph);
    let ox = (pw - dw) / 2;
    let oy = (ph - dh) / 2;
    let fallback_px = theme::canvas_bg().to_color_u8().premultiply();

    let step_x = ((pw as u64) << 16) / dw as u64;
    let step_y = ((ph as u64) << 16) / dh as u64;
    let x_map: Vec<usize> = (0..dw)
        .map(|x| (((x as u64 * step_x) >> 16) as usize).min(pw - 1))
        .collect();

    let src_px = src.pixels();
    let bg_px = bg.filter(|b| b.width() as usize == pw && b.height() as usize == ph);
    let dst_px = dst.pixels_mut();

    for y in 0..ph {
        let drow = &mut dst_px[y * pw..(y + 1) * pw];
        if y < oy || y >= oy + dh {
            if let Some(bg_pm) = bg_px {
                drow.copy_from_slice(&bg_pm.pixels()[y * pw..(y + 1) * pw]);
            } else {
                drow.fill(fallback_px);
            }
            continue;
        }
        if ox > 0 {
            if let Some(bg_pm) = bg_px {
                let brow = &bg_pm.pixels()[y * pw..(y + 1) * pw];
                drow[..ox].copy_from_slice(&brow[..ox]);
                drow[ox + dw..].copy_from_slice(&brow[ox + dw..]);
            } else {
                drow[..ox].fill(fallback_px);
                drow[ox + dw..].fill(fallback_px);
            }
        }
        let sy = (((y - oy) as u64 * step_y) >> 16).min((ph - 1) as u64) as usize;
        let srow = &src_px[sy * pw..(sy + 1) * pw];
        for (dst_p, &sx) in drow[ox..ox + dw].iter_mut().zip(&x_map) {
            *dst_p = srow[sx];
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn grid_layout_handles_various_window_counts() {
        let area = RectF {
            x: 40.0,
            y: 100.0,
            w: 1200.0,
            h: 600.0,
        };
        for count in [0, 1, 2, 3, 7, 15] {
            let ratios = vec![1.6f32; count];
            let rects = layout_window_grid(area, &ratios, 20.0, 32.0);
            assert_eq!(rects.len(), count);
            for r in &rects {
                assert!(r.x >= area.x - 1.0);
                assert!(r.y >= area.y - 1.0);
                assert!(r.x + r.w <= area.x + area.w + 1.0);
                assert!(r.y + r.h <= area.y + area.h + 1.0);
                assert!(r.w > 40.0 && r.h > 30.0);
            }
        }
    }

    #[test]
    fn carousel_layout_peeks_neighbors_without_overlap() {
        let stage = RectF {
            x: 0.0,
            y: 160.0,
            w: 1280.0,
            h: 560.0,
        };
        for ws_count in [1, 3, 5] {
            let slots = layout_workspace_carousel(
                stage,
                ws_count,
                1.0_f32.min((ws_count - 1) as f32),
                1.6,
                28.0,
            );
            assert!(!slots.is_empty());
            if ws_count == 3 {
                assert_eq!(slots.len(), 3);
                assert!(slots[0].rect.x + slots[0].rect.w < slots[1].rect.x);
                assert!(slots[1].rect.x + slots[1].rect.w < slots[2].rect.x);
                assert!(slots[0].rect.x + slots[0].rect.w > 0.0); // left neighbor peeks in!
                assert!(slots[2].rect.x < stage.w); // right neighbor peeks in!
                assert!(slots[1].is_center);
            }
        }
    }

    #[test]
    fn ultrawide_3440x1440_overview_render_timing() {
        let mut bg = Pixmap::new(3440, 1440).unwrap();
        bg.fill(Color::from_rgba8(40, 50, 70, 255));
        let mut wall = Pixmap::new(960, 400).unwrap();
        wall.fill(Color::from_rgba8(24, 30, 50, 255));
        let apps = AppRegistry::new();
        let mut wins = Vec::new();
        for i in 0..4 {
            let mut th = Pixmap::new(1600, 900).unwrap();
            th.fill(Color::from_rgba8(60, 70, 90, 255));
            wins.push(OverviewWindow {
                info: WindowInfo {
                    id: format!("0x{i}"),
                    stable_id: None,
                    title: format!("Window {i}"),
                    app_id: "Alacritty".into(),
                    workspace_id: "1".into(),
                    workspace_name: "1".into(),
                    monitor: "DP-1".into(),
                    x: 100,
                    y: 100,
                    width: 1600,
                    height: 900,
                    floating: true,
                    focused: i == 0,
                    minimized: false,
                    fullscreen: false,
                    pid: 0,
                },
                thumbnail: Some(th),
                icon_name: None,
                display_ws_id: "1".into(),
            });
        }
        let ws = vec![
            WorkspaceInfo {
                id: "1".into(),
                name: "1".into(),
                monitor: "DP-1".into(),
                active: true,
                window_count: 4,
            },
            WorkspaceInfo {
                id: "2".into(),
                name: "2".into(),
                monitor: "DP-1".into(),
                active: false,
                window_count: 0,
            },
        ];
        let mut ov = OverviewState::new(
            OverlayViewMode::Overview,
            Some(bg),
            Some(wall),
            wins,
            ws,
            3440.0 / 1440.0,
        );
        ov.anim_progress = 1.0;
        let mut canvas = Pixmap::new(3440, 1440).unwrap();
        let mut text = TextRenderer::new();
        let mut icons = IconCache::new();
        // Warm cached_bg first, then measure cold first-frame (anim_progress = 0.0) fast stage build
        ov.ensure_bg_cache(3440, 1440);
        ov.anim_progress = 0.0;
        let t_first = std::time::Instant::now();
        ov.render(&mut canvas, 1.0, &mut text, &mut icons, &apps);
        let first_ms = t_first.elapsed().as_secs_f64() * 1000.0;
        eprintln!("3440x1440 overview first-frame fast render: {first_ms:.2} ms");
        // Warm settled stage
        ov.anim_progress = 1.0;
        ov.render(&mut canvas, 1.0, &mut text, &mut icons, &apps);
        let t0 = std::time::Instant::now();
        for i in 0..10 {
            ov.caret_visible = i % 2 == 0;
            ov.hover_target = if i % 2 == 0 {
                Some(HitTarget::WindowCard(0))
            } else {
                Some(HitTarget::WindowCard(1))
            };
            ov.render(&mut canvas, 1.0, &mut text, &mut icons, &apps);
        }
        let steady_ms = t0.elapsed().as_secs_f64() * 1000.0 / 10.0;
        eprintln!("3440x1440 overview steady-state render: {steady_ms:.2} ms/frame");

        // Open zoom-in animation frame (scales cached stage with Nearest)
        ov.anim_progress = 0.5;
        let t1 = std::time::Instant::now();
        for _ in 0..5 {
            ov.render(&mut canvas, 1.0, &mut text, &mut icons, &apps);
        }
        let open_ms = t1.elapsed().as_secs_f64() * 1000.0 / 5.0;
        eprintln!("3440x1440 overview open zoom render: {open_ms:.2} ms/frame");

        // Live carousel slide animation frame (uncached fast path)
        ov.anim_progress = 1.0;
        ov.carousel_pos = 0.5;
        ov.carousel_target = 1.0;
        let t2 = std::time::Instant::now();
        for _ in 0..5 {
            ov.render(&mut canvas, 1.0, &mut text, &mut icons, &apps);
        }
        let carousel_ms = t2.elapsed().as_secs_f64() * 1000.0 / 5.0;
        eprintln!("3440x1440 overview carousel slide render: {carousel_ms:.2} ms/frame");

        #[cfg(not(debug_assertions))]
        {
            assert!(
                steady_ms < 15.0,
                "steady-state overview frame too slow: {steady_ms:.2} ms"
            );
            assert!(
                open_ms < 25.0,
                "open zoom overview frame too slow: {open_ms:.2} ms"
            );
            assert!(
                carousel_ms < 40.0,
                "carousel slide overview frame too slow: {carousel_ms:.2} ms"
            );
        }
    }

    #[test]
    fn app_grid_arrow_navigation_moves_2d_and_scrolls() {
        // 14 items, 5 cols -> rows: [0..4], [5..9], [10..13]
        assert_eq!(step_grid_index(0, 14, 5, 1, 0), 1);
        assert_eq!(step_grid_index(0, 14, 5, -1, 0), 0);
        assert_eq!(step_grid_index(13, 14, 5, 1, 0), 13);
        assert_eq!(step_grid_index(1, 14, 5, 0, 1), 6);
        assert_eq!(step_grid_index(9, 14, 5, 0, 1), 13); // partial last row clamps to total - 1
        assert_eq!(step_grid_index(13, 14, 5, 0, 1), 13);
        assert_eq!(step_grid_index(11, 14, 5, 0, -1), 6);
        assert_eq!(step_grid_index(2, 14, 5, 0, -1), 2);
        assert_eq!(step_grid_index(6, 14, 5, 0, -2), 1); // multi-row PageUp lands on row 0 same col

        let mut ov = OverviewState::new(
            OverlayViewMode::AppGrid,
            None,
            None,
            Vec::new(),
            Vec::new(),
            1.6,
        );
        ov.app_grid_cols = 4;
        ov.app_grid_tile_h = 100.0;
        ov.app_grid_row_step = 120.0;
        ov.app_grid_view_h = 250.0;
        ov.max_scroll_y = 330.0;
        ov.scroll_y = 0.0;

        // Row 2 -> bottom = 2*120 + 100 = 340 > 250 => scroll_y = 90
        ov.selected_index = 8;
        ov.ensure_app_grid_selected_visible();
        assert!((ov.scroll_y - 90.0).abs() < 0.01);

        // Move back up to row 0 -> scroll_y = 0
        ov.selected_index = 0;
        ov.ensure_app_grid_selected_visible();
        assert!((ov.scroll_y - 0.0).abs() < 0.01);

        // Row 4 (index 19 of 20) -> bottom = 4*120 + 100 = 580 => scroll_y = 330 = max_scroll_y
        ov.selected_index = 19;
        ov.ensure_app_grid_selected_visible();
        assert!((ov.scroll_y - 330.0).abs() < 0.01);
    }
}
