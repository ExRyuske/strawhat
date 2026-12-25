pub mod capture;
pub mod clipboard;
pub mod keyboard;
pub mod shm;
pub mod virtual_input;

mod ai_ctrl;
mod capture_ctrl;
mod dispatch;
mod dock_ctrl;
mod surface;

use surface::{
    ActiveMode, CallbackKind, ExtCapJob, ExtToplevelEntry, ExtWorkspaceEntry, FracScaleTarget,
    LayerSurfaceBuf, MagnifierState, OutputEntry, PendingClipSource, PointerSurface, WlrCapJob,
    WlrToplevelEntry,
};

use crate::apps::icons::{IconCache, PrewarmedIcons};
use crate::apps::{launch_app, AppRegistry, DesktopApp};
use crate::compositor::{
    detect_backend, CompositorBackend, MonitorInfo, WindowInfo, WorkspaceInfo,
};
use crate::config::{Config, SwitcherHoldMod};
use crate::ipc::{
    bind_listener, read_command, write_response, IpcCommand, IpcResponse, WindowAction,
};
use crate::ocr::{notify_ocr, run_ocr};
use crate::ui::dock::{DockHit, DockItem, DockState};
use crate::ui::draw::{fill_rect, render_snap_preview, TextRenderer};
use crate::ui::overview::{
    build_overview_bg_pixmap, ease_out_cubic, ease_out_quart, ease_out_quint, DraggedWindow,
    HitTarget, OverlayViewMode, OverviewState, OverviewWindow, RectF,
};
use crate::ui::screenshot::{ScreenshotState, ScreenshotTool, ToolbarHit};
use crate::ui::settings::{
    is_known_default_model, provider_default_model, visible_ai_fields, SettingsDropdown,
    SettingsHit, SettingsState, SettingsTab, SettingsTextField,
};
use crate::ui::switcher::{SwitcherHit, SwitcherState, SwitcherWindow};
use crate::ui::wallpaper::{PrewarmedWallpaper, WallpaperCache};
use crate::wayland::capture::{
    convert_shm_to_pixmap, crop_pixmap, encode_png_opaque, notify_screenshot,
    pick_preferred_shm_format, save_screenshot_file,
};
use crate::wayland::clipboard::{fallback_wl_copy, fallback_wl_copy_text, ClipboardData};
use crate::wayland::keyboard::{KeyAction, KeyboardState};
use crate::wayland::shm::{BufferSlot, DoubleBuffer, ShmBuffer};
use crate::windows::{
    compute_target_geom, detect_edge_snap_zone, work_area_for_window, SnapState, WindowManagerState,
};
use crate::zoom::ZoomController;

use rustix::event::{poll, PollFd, PollFlags};
use rustix::fd::BorrowedFd;
use serde_json::json;
use std::collections::HashMap;
use std::io::{ErrorKind, Read};
use std::os::unix::io::AsRawFd;
use std::os::unix::net::{UnixListener, UnixStream};
use std::time::{Duration, Instant};
use tiny_skia::{Color, FilterQuality, Pixmap, PixmapPaint, Transform};

use wayland_client::protocol::{
    wl_buffer, wl_callback, wl_compositor, wl_keyboard, wl_output, wl_pointer, wl_region,
    wl_registry, wl_seat, wl_shm, wl_shm_pool, wl_surface,
};
use wayland_client::{delegate_noop, Connection, Dispatch, EventQueue, Proxy, QueueHandle, WEnum};

use wayland_protocols::ext::data_control::v1::client::{
    ext_data_control_device_v1, ext_data_control_manager_v1, ext_data_control_offer_v1,
    ext_data_control_source_v1,
};
use wayland_protocols::ext::foreign_toplevel_list::v1::client::{
    ext_foreign_toplevel_handle_v1, ext_foreign_toplevel_list_v1,
};
use wayland_protocols::ext::image_capture_source::v1::client::{
    ext_foreign_toplevel_image_capture_source_manager_v1, ext_image_capture_source_v1,
    ext_output_image_capture_source_manager_v1,
};
use wayland_protocols::ext::image_copy_capture::v1::client::{
    ext_image_copy_capture_frame_v1, ext_image_copy_capture_manager_v1,
    ext_image_copy_capture_session_v1,
};
use wayland_protocols::ext::workspace::v1::client::{
    ext_workspace_group_handle_v1, ext_workspace_handle_v1, ext_workspace_manager_v1,
};
use wayland_protocols::wp::cursor_shape::v1::client::{
    wp_cursor_shape_device_v1, wp_cursor_shape_manager_v1,
};
use wayland_protocols::wp::fractional_scale::v1::client::{
    wp_fractional_scale_manager_v1, wp_fractional_scale_v1,
};
use wayland_protocols::wp::viewporter::client::{wp_viewport, wp_viewporter};
use wayland_protocols_wlr::data_control::v1::client::{
    zwlr_data_control_device_v1, zwlr_data_control_manager_v1, zwlr_data_control_offer_v1,
    zwlr_data_control_source_v1,
};
use wayland_protocols_wlr::foreign_toplevel::v1::client::{
    zwlr_foreign_toplevel_handle_v1, zwlr_foreign_toplevel_manager_v1,
};
use wayland_protocols_wlr::layer_shell::v1::client::{zwlr_layer_shell_v1, zwlr_layer_surface_v1};
use wayland_protocols_wlr::screencopy::v1::client::{
    zwlr_screencopy_frame_v1, zwlr_screencopy_manager_v1,
};

type CachedOverviewBg = (u32, u32, crate::ui::theme::SystemPalette, u64, Pixmap);

struct PrewarmResult {
    wallpaper: Option<PrewarmedWallpaper>,
    icons: PrewarmedIcons,
}

struct AppState {
    config: Config,
    compositor_backend: Box<dyn CompositorBackend>,
    wm: WindowManagerState,
    zoom: ZoomController,
    apps: AppRegistry,
    icons: IconCache,
    wallpaper_cache: WallpaperCache,
    text: TextRenderer,

    // Wayland globals
    conn: Option<Connection>,
    compositor: Option<wl_compositor::WlCompositor>,
    shm: Option<wl_shm::WlShm>,
    seat: Option<wl_seat::WlSeat>,
    pointer: Option<wl_pointer::WlPointer>,
    keyboard_obj: Option<wl_keyboard::WlKeyboard>,
    layer_shell: Option<zwlr_layer_shell_v1::ZwlrLayerShellV1>,
    cursor_shape_mgr: Option<wp_cursor_shape_manager_v1::WpCursorShapeManagerV1>,
    cursor_shape_dev: Option<wp_cursor_shape_device_v1::WpCursorShapeDeviceV1>,
    viewporter: Option<wp_viewporter::WpViewporter>,
    frac_scale_mgr: Option<wp_fractional_scale_manager_v1::WpFractionalScaleManagerV1>,

    ext_toplevel_list: Option<ext_foreign_toplevel_list_v1::ExtForeignToplevelListV1>,
    wlr_toplevel_mgr: Option<zwlr_foreign_toplevel_manager_v1::ZwlrForeignToplevelManagerV1>,
    ext_workspace_mgr: Option<ext_workspace_manager_v1::ExtWorkspaceManagerV1>,

    ext_copy_mgr: Option<ext_image_copy_capture_manager_v1::ExtImageCopyCaptureManagerV1>,
    ext_out_src_mgr:
        Option<ext_output_image_capture_source_manager_v1::ExtOutputImageCaptureSourceManagerV1>,
    ext_top_src_mgr: Option<
        ext_foreign_toplevel_image_capture_source_manager_v1::ExtForeignToplevelImageCaptureSourceManagerV1,
    >,
    wlr_screencopy_mgr: Option<zwlr_screencopy_manager_v1::ZwlrScreencopyManagerV1>,

    ext_data_mgr: Option<ext_data_control_manager_v1::ExtDataControlManagerV1>,
    ext_data_dev: Option<ext_data_control_device_v1::ExtDataControlDeviceV1>,
    wlr_data_mgr: Option<zwlr_data_control_manager_v1::ZwlrDataControlManagerV1>,
    wlr_data_dev: Option<zwlr_data_control_device_v1::ZwlrDataControlDeviceV1>,
    vp_mgr: Option<wayland_protocols_wlr::virtual_pointer::v1::client::zwlr_virtual_pointer_manager_v1::ZwlrVirtualPointerManagerV1>,
    vk_mgr: Option<wayland_protocols_misc::zwp_virtual_keyboard_v1::client::zwp_virtual_keyboard_manager_v1::ZwpVirtualKeyboardManagerV1>,
    virtual_input: virtual_input::VirtualInput,

    // Tracked protocol state
    outputs: Vec<OutputEntry>,
    ext_toplevels: Vec<ExtToplevelEntry>,
    wlr_toplevels: Vec<WlrToplevelEntry>,
    ext_workspaces: Vec<ExtWorkspaceEntry>,
    ext_caps: HashMap<u64, ExtCapJob>,
    wlr_caps: HashMap<u64, WlrCapJob>,
    next_cap_id: u64,
    thumb_cache: HashMap<String, Pixmap>,
    async_cap_map: HashMap<u64, String>,
    async_cap_deadline: Option<Instant>,

    // Input & clipboard
    kb: KeyboardState,
    pointer_x: f32,
    pointer_y: f32,
    pointer_enter_serial: u32,
    pointer_active: bool,
    clipboard: ClipboardData,
    clip_source: PendingClipSource,

    // Active overlay & animation state
    overlay: Option<LayerSurfaceBuf>,
    active_mode: ActiveMode,
    pointer_surface: PointerSurface,
    snap_preview: Option<LayerSurfaceBuf>,
    dock_surf: Option<LayerSurfaceBuf>,
    dock_state: DockState,
    dock_dirty: bool,
    dock_cycle_idx: HashMap<String, usize>,
    dock_progress: f32,
    dock_anim_from: f32,
    dock_target: f32,
    dock_anim_start: Option<Instant>,
    dock_hide_at: Option<Instant>,
    dock_hovered: bool,
    dock_needs_render: bool,
    dock_drag_suppressed: bool,
    external_drag_zone: Option<SnapState>,
    pending_open_apps: bool,
    pending_open_settings: bool,
    hypr_events: Option<UnixStream>,
    hypr_event_buf: String,
    last_active_hypr_addr: Option<String>,
    reusable_overlay_buffers: Option<DoubleBuffer>,
    reusable_overlay_scratch: Option<Pixmap>,
    reusable_overview_bg: Option<CachedOverviewBg>,
    reusable_overview_stage: Option<Pixmap>,
    prewarm_rx: Option<std::sync::mpsc::Receiver<PrewarmResult>>,
    needs_redraw: bool,
    anim_start: Option<Instant>,
    ws_anim_start: Option<Instant>,
    last_ws_wheel: Option<Instant>,
    last_caret_toggle: Instant,
    last_super_dedup: Option<Instant>,
    last_switcher_commit: Option<Instant>,
    pending_activate: Option<(WindowInfo, String)>,
    pending_actions: Vec<KeyAction>,
    ai: crate::ai::AiRuntime,
    ai_overlay_surf: Option<LayerSurfaceBuf>,
    ai_prompt_surf: Option<LayerSurfaceBuf>,
    ai_overlay_dirty: bool,
    ai_prompt_hits: Vec<(RectF, crate::ui::assistant::AiPromptHit)>,
    ai_prompt_hover: Option<crate::ui::assistant::AiPromptHit>,
    wpe_steam_config_path: Option<std::path::PathBuf>,
    wpe_cfg_mtime: Option<std::time::SystemTime>,
    last_wpe_check: Option<Instant>,
    quit_requested: bool,
}

impl AppState {
    fn new(mut config: Config) -> Self {
        crate::i18n::set_language(&config.language);
        let compositor_backend = detect_backend();
        let wm = WindowManagerState::new(config.snap_gap);
        let mut zoom = ZoomController::new(config.zoom_step, config.zoom_max);
        zoom.sync_from(compositor_backend.as_ref());
        let apps = AppRegistry::new();
        if !config.dock_pinned_initialized && config.pinned_apps.is_empty() {
            let candidates = [
                "Alacritty",
                "kitty",
                "foot",
                "konsole",
                "org.kde.dolphin",
                "thunar",
                "nautilus",
                "firefox",
                "brave-browser",
                "chromium",
                "org.cachyos.hello",
            ];
            for cand in candidates {
                if config.pinned_apps.len() >= 4 {
                    break;
                }
                if let Some(app) = apps.find_by_id(cand) {
                    if !config.is_pinned(&app.desktop_id) {
                        config.pinned_apps.push(app.desktop_id.clone());
                    }
                }
            }
        }
        let initial_dock = if config.dock_autohide { 0.0 } else { 1.0 };
        let wallpaper_cache = WallpaperCache::new(config.wallpaper_path.clone());
        Self {
            config,
            compositor_backend,
            wm,
            zoom,
            apps,
            icons: IconCache::new(),
            wallpaper_cache,
            text: TextRenderer::new(),
            conn: None,
            compositor: None,
            shm: None,
            seat: None,
            pointer: None,
            keyboard_obj: None,
            layer_shell: None,
            cursor_shape_mgr: None,
            cursor_shape_dev: None,
            viewporter: None,
            frac_scale_mgr: None,
            ext_toplevel_list: None,
            wlr_toplevel_mgr: None,
            ext_workspace_mgr: None,
            ext_copy_mgr: None,
            ext_out_src_mgr: None,
            ext_top_src_mgr: None,
            wlr_screencopy_mgr: None,
            ext_data_mgr: None,
            ext_data_dev: None,
            wlr_data_mgr: None,
            wlr_data_dev: None,
            vp_mgr: None,
            vk_mgr: None,
            virtual_input: virtual_input::VirtualInput::new(),
            outputs: Vec::new(),
            ext_toplevels: Vec::new(),
            wlr_toplevels: Vec::new(),
            ext_workspaces: Vec::new(),
            ext_caps: HashMap::new(),
            wlr_caps: HashMap::new(),
            next_cap_id: 1,
            thumb_cache: HashMap::new(),
            async_cap_map: HashMap::new(),
            async_cap_deadline: None,
            kb: KeyboardState::new(),
            pointer_x: 0.0,
            pointer_y: 0.0,
            pointer_enter_serial: 0,
            pointer_active: false,
            clipboard: ClipboardData::default(),
            clip_source: PendingClipSource {
                ext: None,
                wlr: None,
            },
            overlay: None,
            active_mode: ActiveMode::None,
            pointer_surface: PointerSurface::None,
            snap_preview: None,
            dock_surf: None,
            dock_state: DockState::new(),
            dock_dirty: true,
            dock_cycle_idx: HashMap::new(),
            dock_progress: initial_dock,
            dock_anim_from: initial_dock,
            dock_target: initial_dock,
            dock_anim_start: None,
            dock_hide_at: None,
            dock_hovered: false,
            dock_needs_render: false,
            dock_drag_suppressed: false,
            external_drag_zone: None,
            pending_open_apps: false,
            pending_open_settings: false,
            hypr_events: open_hypr_socket2(),
            hypr_event_buf: String::new(),
            last_active_hypr_addr: None,
            reusable_overlay_buffers: None,
            reusable_overlay_scratch: None,
            reusable_overview_bg: None,
            reusable_overview_stage: None,
            prewarm_rx: None,
            needs_redraw: false,
            anim_start: None,
            ws_anim_start: None,
            last_ws_wheel: None,
            last_caret_toggle: Instant::now(),
            last_super_dedup: None,
            last_switcher_commit: None,
            pending_activate: None,
            pending_actions: Vec::new(),
            ai: crate::ai::AiRuntime::new(),
            ai_overlay_surf: None,
            ai_prompt_surf: None,
            ai_overlay_dirty: false,
            ai_prompt_hits: Vec::new(),
            ai_prompt_hover: None,
            wpe_steam_config_path: crate::wallpaper_engine::steam_wpe_config_path(),
            wpe_cfg_mtime: None,
            last_wpe_check: None,
            quit_requested: false,
        }
    }

    fn mode_name(&self) -> &'static str {
        match &self.active_mode {
            ActiveMode::None => "idle",
            ActiveMode::Overview(o) => match o.mode {
                OverlayViewMode::Overview => "overview",
                OverlayViewMode::AppGrid => "apps",
            },
            ActiveMode::Switcher(_) => "switcher",
            ActiveMode::Settings(_) => "settings",
            ActiveMode::Screenshot(_) => "screenshot",
            ActiveMode::Magnifier(_) => "magnifier",
        }
    }

    fn ensure_data_devices(&mut self, qh: &QueueHandle<Self>) {
        if let (Some(mgr), Some(seat)) = (&self.ext_data_mgr, &self.seat) {
            if self.ext_data_dev.is_none() {
                self.ext_data_dev = Some(mgr.get_data_device(seat, qh, ()));
            }
        }
        if let (Some(mgr), Some(seat)) = (&self.wlr_data_mgr, &self.seat) {
            if self.wlr_data_dev.is_none() {
                self.wlr_data_dev = Some(mgr.get_data_device(seat, qh, ()));
            }
        }
    }

    fn active_output_index(&self) -> Option<usize> {
        if self.outputs.is_empty() {
            return None;
        }
        if self.outputs.len() == 1 {
            return Some(0);
        }
        let monitors = self.compositor_backend.monitors();
        if let Some(focused) = monitors.iter().find(|m| m.focused) {
            if let Some(idx) = self.outputs.iter().position(|o| o.name == focused.name) {
                return Some(idx);
            }
        }
        Some(0)
    }

    fn current_windows(&self) -> Vec<WindowInfo> {
        if self.compositor_backend.name() != "wayland"
            && self.compositor_backend.name() != "kde"
            && self.compositor_backend.name() != "gnome"
        {
            return self.compositor_backend.windows();
        }
        // Generic Wayland fallback via zwlr_foreign_toplevel_management or ext_foreign_toplevel_list
        if !self.wlr_toplevels.is_empty() {
            return self
                .wlr_toplevels
                .iter()
                .enumerate()
                .filter(|(_, t)| !t.closed)
                .map(|(i, t)| WindowInfo {
                    id: format!("wlr:{i}"),
                    stable_id: None,
                    title: if t.title.is_empty() {
                        t.app_id.clone()
                    } else {
                        t.title.clone()
                    },
                    app_id: t.app_id.clone(),
                    workspace_id: "0".to_string(),
                    workspace_name: "1".to_string(),
                    monitor: String::new(),
                    x: 0,
                    y: 0,
                    width: 1280,
                    height: 800,
                    floating: false,
                    focused: t.activated,
                    minimized: false,
                    fullscreen: false,
                    pid: 0,
                })
                .collect();
        }
        self.ext_toplevels
            .iter()
            .filter(|t| !t.closed)
            .map(|t| WindowInfo {
                id: format!("ext:{}", t.identifier),
                stable_id: Some(t.identifier.clone()),
                title: if t.title.is_empty() {
                    t.app_id.clone()
                } else {
                    t.title.clone()
                },
                app_id: t.app_id.clone(),
                workspace_id: "0".to_string(),
                workspace_name: "1".to_string(),
                monitor: String::new(),
                x: 0,
                y: 0,
                width: 1280,
                height: 800,
                floating: false,
                focused: false,
                minimized: false,
                fullscreen: false,
                pid: 0,
            })
            .collect()
    }

    fn current_workspaces(&self, windows: &[WindowInfo]) -> Vec<WorkspaceInfo> {
        if self.compositor_backend.name() != "wayland"
            && self.compositor_backend.name() != "kde"
            && self.compositor_backend.name() != "gnome"
        {
            return self.compositor_backend.workspaces();
        }
        if !self.ext_workspaces.is_empty() {
            return self
                .ext_workspaces
                .iter()
                .filter(|w| !w.removed)
                .map(|w| WorkspaceInfo {
                    id: w.id.clone(),
                    name: if w.name.is_empty() {
                        w.id.clone()
                    } else {
                        w.name.clone()
                    },
                    monitor: String::new(),
                    active: w.active,
                    window_count: windows
                        .iter()
                        .filter(|win| win.workspace_id == w.id)
                        .count(),
                })
                .collect();
        }
        Vec::new()
    }

    fn focus_window(&self, win: &WindowInfo) -> Result<(), String> {
        if let Some(rest) = win.id.strip_prefix("wlr:") {
            if let Ok(idx) = rest.parse::<usize>() {
                if let (Some(entry), Some(seat)) = (self.wlr_toplevels.get(idx), &self.seat) {
                    entry.handle.activate(seat);
                    return Ok(());
                }
            }
            return Err("foreign toplevel handle not found".to_string());
        }
        self.compositor_backend.focus_window(&win.id)
    }

    fn close_window(&self, win: &WindowInfo) -> Result<(), String> {
        if let Some(rest) = win.id.strip_prefix("wlr:") {
            if let Ok(idx) = rest.parse::<usize>() {
                if let Some(entry) = self.wlr_toplevels.get(idx) {
                    entry.handle.close();
                    return Ok(());
                }
            }
            return Err("foreign toplevel handle not found".to_string());
        }
        self.compositor_backend.close_window(&win.id)
    }

    fn switch_workspace(&self, ws_id: &str) -> Result<(), String> {
        if !self.ext_workspaces.is_empty()
            && matches!(self.compositor_backend.name(), "wayland" | "kde" | "gnome")
        {
            if let Some(ws) = self
                .ext_workspaces
                .iter()
                .find(|w| w.id == ws_id && !w.removed)
            {
                ws.handle.activate();
                if let Some(mgr) = &self.ext_workspace_mgr {
                    mgr.commit();
                }
                return Ok(());
            }
        }
        self.compositor_backend.switch_workspace(ws_id)
    }

    fn set_cursor_shape(&self, shape: wp_cursor_shape_device_v1::Shape) {
        if self.pointer_active {
            if let Some(dev) = &self.cursor_shape_dev {
                dev.set_shape(self.pointer_enter_serial, shape);
            }
        }
    }

    fn close_overlay(&mut self) {
        self.cancel_async_toplevel_captures();
        self.kb.clear_held();
        let prev_mode = std::mem::replace(&mut self.active_mode, ActiveMode::None);
        if let ActiveMode::Overview(mut ov) = prev_mode {
            let (bg, stage) = ov.take_reusable_caches();
            if let Some(bg_pm) = bg {
                self.reusable_overview_bg = Some((
                    bg_pm.width(),
                    bg_pm.height(),
                    crate::ui::theme::current(),
                    self.wallpaper_cache.generation(),
                    bg_pm,
                ));
            }
            if stage.is_some() {
                self.reusable_overview_stage = stage;
            }
        }
        self.anim_start = None;
        self.ws_anim_start = None;
        self.needs_redraw = false;
        if let Some(ov) = self.overlay.take() {
            let (bufs, scratch) = ov.into_reusable();
            self.reusable_overlay_buffers = Some(bufs);
            self.reusable_overlay_scratch = scratch;
        }
        self.pointer_surface = PointerSurface::None;
        self.dock_dirty = true;
    }

    fn has_fullscreen_on_active_ws(&self) -> bool {
        let wins = self.current_windows();
        let workspaces = self.current_workspaces(&wins);
        let active_ws_ids: Vec<String> = workspaces
            .iter()
            .filter(|w| w.active)
            .map(|w| w.id.clone())
            .collect();
        wins.iter().any(|w| {
            w.fullscreen
                && !w.minimized
                && (active_ws_ids.is_empty() || active_ws_ids.contains(&w.workspace_id))
        })
    }

    fn poll_hypr_events(&mut self) {
        let Some(stream) = self.hypr_events.as_mut() else {
            return;
        };
        let mut buf = [0u8; 4096];
        let mut closed_ids: Vec<String> = Vec::new();
        let mut urgent_addrs: Vec<String> = Vec::new();
        let mut activated_addr: Option<Option<String>> = None;
        loop {
            match stream.read(&mut buf) {
                Ok(0) => {
                    self.hypr_events = None;
                    break;
                }
                Ok(n) => {
                    self.hypr_event_buf
                        .push_str(&String::from_utf8_lossy(&buf[..n]));
                    while let Some(pos) = self.hypr_event_buf.find('\n') {
                        let line = self.hypr_event_buf[..pos].to_string();
                        self.hypr_event_buf.drain(..=pos);
                        if let Some(raw_addr) = line.strip_prefix("closewindow>>") {
                            let addr = raw_addr.trim();
                            if !addr.is_empty() {
                                let norm = if addr.starts_with("0x") {
                                    addr.to_string()
                                } else {
                                    format!("0x{addr}")
                                };
                                closed_ids.push(norm);
                            }
                        }
                        if let Some(raw_addr) = line.strip_prefix("urgent>>") {
                            let addr = raw_addr.trim();
                            if !addr.is_empty() {
                                let norm = if addr.starts_with("0x") {
                                    addr.to_string()
                                } else {
                                    format!("0x{addr}")
                                };
                                urgent_addrs.push(norm);
                            }
                        }
                        if let Some(raw_addr) = line.strip_prefix("activewindowv2>>") {
                            let addr = raw_addr.trim();
                            if addr.is_empty() {
                                activated_addr = Some(None);
                            } else {
                                let norm = if addr.starts_with("0x") {
                                    addr.to_string()
                                } else {
                                    format!("0x{addr}")
                                };
                                activated_addr = Some(Some(norm));
                            }
                        }
                        if line.starts_with("configreloaded>>") {
                            crate::ui::theme::invalidate_theme_cache();
                        }
                        if is_dock_sync_event(&line) {
                            self.dock_dirty = true;
                        }
                    }
                }
                Err(e) if e.kind() == ErrorKind::WouldBlock => break,
                Err(_) => {
                    self.hypr_events = None;
                    break;
                }
            }
        }
        for id in closed_ids {
            self.on_window_closed_external(&id);
        }
        if self.config.focus_on_activate
            && !urgent_addrs.is_empty()
            && matches!(self.active_mode, ActiveMode::None)
        {
            let wins = self.current_windows();
            let active_ws = self
                .current_workspaces(&wins)
                .into_iter()
                .find(|w| w.active)
                .map(|w| w.id)
                .unwrap_or_else(|| "1".to_string());
            for addr in urgent_addrs {
                if let Some(win) = wins.iter().find(|w| w.id.eq_ignore_ascii_case(&addr)) {
                    if win.minimized {
                        let fallback_ws = self
                            .wm
                            .origin_workspace(&win.id)
                            .map(String::from)
                            .unwrap_or_else(|| active_ws.clone());
                        let _ = self.wm.restore_if_minimized(
                            self.compositor_backend.as_ref(),
                            win,
                            &fallback_ws,
                        );
                    } else {
                        let _ = self.compositor_backend.focus_window(&win.id);
                    }
                    self.last_active_hypr_addr = Some(win.id.clone());
                }
            }
        }
        match activated_addr {
            Some(Some(addr)) => {
                let changed = self.last_active_hypr_addr.as_deref() != Some(addr.as_str());
                self.last_active_hypr_addr = Some(addr.clone());
                if changed
                    && self.config.focus_on_activate
                    && self.config.window_mode == "floating"
                    && matches!(self.active_mode, ActiveMode::None)
                {
                    if let Some(w) = self
                        .compositor_backend
                        .windows()
                        .into_iter()
                        .find(|w| w.id.eq_ignore_ascii_case(&addr))
                    {
                        if w.floating && !w.fullscreen {
                            let _ = self.compositor_backend.bring_window_to_top(&addr);
                        }
                    }
                }
            }
            Some(None) => {
                self.last_active_hypr_addr = None;
            }
            None => {}
        }
    }

    fn open_overlay_surface(
        &mut self,
        qh: &QueueHandle<Self>,
        eq: &mut EventQueue<Self>,
        namespace: &str,
        interactivity: zwlr_layer_surface_v1::KeyboardInteractivity,
    ) -> Result<(), String> {
        if let Some(ov) = self.overlay.take() {
            ov.destroy();
        }
        let compositor = self
            .compositor
            .as_ref()
            .ok_or("wl_compositor unavailable")?
            .clone();
        let layer_shell = self
            .layer_shell
            .as_ref()
            .ok_or("zwlr_layer_shell_v1 unavailable on this compositor")?
            .clone();
        let out_idx = self.active_output_index();
        let wl_out = out_idx.map(|i| self.outputs[i].output.clone());
        let initial_scale = self.effective_output_scale(out_idx);
        let (fallback_w, fallback_h) = out_idx
            .map(|i| {
                let o = &self.outputs[i];
                let sc = o.scale.max(1);
                (
                    (o.width / sc).max(320) as u32,
                    (o.height / sc).max(200) as u32,
                )
            })
            .unwrap_or((1280, 800));
        use zwlr_layer_surface_v1::Anchor;
        let mut surf = LayerSurfaceBuf::create(
            &compositor,
            &layer_shell,
            self.viewporter.as_ref(),
            self.frac_scale_mgr.as_ref(),
            Some(FracScaleTarget::Overlay),
            wl_out.as_ref(),
            zwlr_layer_shell_v1::Layer::Overlay,
            namespace,
            Anchor::Top | Anchor::Bottom | Anchor::Left | Anchor::Right,
            -1,
            interactivity,
            (0, 0),
            None,
            false,
            fallback_w,
            fallback_h,
            initial_scale,
            qh,
        );
        if let Some(bufs) = self.reusable_overlay_buffers.take() {
            surf.attach_reusable(bufs, self.reusable_overlay_scratch.take());
        } else if self.reusable_overlay_scratch.is_some() {
            surf.scratch = self.reusable_overlay_scratch.take();
        }
        self.overlay = Some(surf);
        let deadline = Instant::now() + Duration::from_millis(500);
        while Instant::now() < deadline {
            let _ = eq.roundtrip(self);
            if self
                .overlay
                .as_ref()
                .map(|o| o.configured || o.closed_by_compositor)
                .unwrap_or(true)
            {
                break;
            }
        }
        Ok(())
    }

    fn open_overview_or_apps(
        &mut self,
        mode: OverlayViewMode,
        qh: &QueueHandle<Self>,
        eq: &mut EventQueue<Self>,
    ) -> Result<(), String> {
        crate::ui::theme::refresh_system_theme(self.config.follow_system_theme);
        self.apps.refresh_if_needed();

        if let ActiveMode::Overview(ov) = &mut self.active_mode {
            if ov.mode != mode {
                ov.mode = mode;
                ov.selected_index = 0;
                ov.scroll_y = 0.0;
                ov.anim_progress = 0.35;
                self.anim_start = Some(
                    Instant::now() - Duration::from_millis((self.config.animation_ms / 3).max(1)),
                );
                self.needs_redraw = true;
            }
            return Ok(());
        }

        let monitor_aspect = if self.outputs.len() == 1 {
            let o = &self.outputs[0];
            o.width.max(1) as f32 / o.height.max(1) as f32
        } else {
            self.compositor_backend
                .monitors()
                .into_iter()
                .find(|m| m.focused)
                .or_else(|| self.compositor_backend.monitors().into_iter().next())
                .map(|m| m.width.max(1) as f32 / m.height.max(1) as f32)
                .or_else(|| {
                    self.active_output_index().map(|i| {
                        let o = &self.outputs[i];
                        o.width.max(1) as f32 / o.height.max(1) as f32
                    })
                })
                .unwrap_or(16.0 / 10.0)
        };

        let raw_windows = self.current_windows();
        let workspaces = self.current_workspaces(&raw_windows);
        let fallback_ws_id = workspaces
            .iter()
            .find(|w| w.active)
            .or_else(|| workspaces.first())
            .map(|w| w.id.clone())
            .unwrap_or_else(|| "1".to_string());
        let has_async_ext = self.ext_copy_mgr.is_some() && self.ext_top_src_mgr.is_some();
        let (overview_windows, blurred_bg, wall_center, wall_dim) = if has_async_ext {
            let (blur, wc, wd) = self.wallpaper_cache.get_overview_assets(monitor_aspect);
            let wins: Vec<OverviewWindow> = raw_windows
                .into_iter()
                .map(|win| {
                    let thumb = win
                        .stable_id
                        .as_deref()
                        .and_then(|sid| self.thumb_cache.get(sid).cloned())
                        .or_else(|| self.thumb_cache.get(&win.id).cloned());
                    let display_ws_id = if win.minimized {
                        self.wm
                            .origin_workspace(&win.id)
                            .map(String::from)
                            .unwrap_or_else(|| fallback_ws_id.clone())
                    } else if !win.workspace_id.is_empty() {
                        win.workspace_id.clone()
                    } else {
                        fallback_ws_id.clone()
                    };
                    let icon_name = self
                        .apps
                        .icon_name_for_window(&win.app_id)
                        .map(String::from);
                    OverviewWindow {
                        info: win,
                        thumbnail: thumb,
                        icon_name,
                        display_ws_id,
                    }
                })
                .collect();
            (wins, blur, wc, wd)
        } else {
            let backdrop = self.capture_active_output(qh, eq, 300);
            let snapshots = self.collect_window_snapshots(
                mode == OverlayViewMode::Overview,
                backdrop.as_ref(),
                &workspaces,
                raw_windows,
                qh,
                eq,
            );
            let wins: Vec<OverviewWindow> = snapshots
                .into_iter()
                .map(|s| OverviewWindow {
                    info: s.info,
                    thumbnail: s.thumbnail,
                    icon_name: s.icon_name,
                    display_ws_id: s.display_ws_id,
                })
                .collect();
            let (blur, wc, wd) = self.wallpaper_cache.get_overview_assets(monitor_aspect);
            (
                wins,
                blur.or_else(|| {
                    backdrop.and_then(|bg| crate::ui::draw::downscale_blur_pixmap(&bg, 14))
                }),
                wc,
                wd,
            )
        };

        self.hide_snap_preview();
        self.hide_dock();
        self.open_overlay_surface(
            qh,
            eq,
            "strawhat-overview",
            zwlr_layer_surface_v1::KeyboardInteractivity::Exclusive,
        )?;
        self.set_cursor_shape(wp_cursor_shape_device_v1::Shape::Default);
        let mut ov_state = OverviewState::new_with_precomputed(
            mode,
            blurred_bg,
            wall_center,
            wall_dim,
            overview_windows,
            workspaces,
            monitor_aspect,
        );
        let (ov_pw, ov_ph) = self
            .overlay
            .as_ref()
            .map(|o| o.physical_size())
            .unwrap_or((0, 0));
        let cur_pal = crate::ui::theme::current();
        let cur_wgen = self.wallpaper_cache.generation();
        let reusable_bg = self.reusable_overview_bg.take().and_then(|entry| {
            if entry.0 == ov_pw && entry.1 == ov_ph && entry.2 == cur_pal && entry.3 == cur_wgen {
                Some(entry.4)
            } else {
                None
            }
        });
        let reusable_stage = self.reusable_overview_stage.take();
        ov_state.install_reusable_caches(reusable_bg, reusable_stage);
        ov_state.hidden_apps = self.config.hidden_apps.clone();
        let raw_wins_for_dock: Vec<WindowInfo> =
            ov_state.windows.iter().map(|w| w.info.clone()).collect();
        ov_state
            .dock
            .rebuild(&self.config.pinned_apps, &raw_wins_for_dock, &self.apps);
        self.active_mode = ActiveMode::Overview(ov_state);
        self.anim_start = Some(Instant::now());
        self.ws_anim_start = None;
        self.last_caret_toggle = Instant::now();
        self.needs_redraw = true;
        if has_async_ext && mode == OverlayViewMode::Overview {
            self.start_async_toplevel_captures(qh);
        }
        Ok(())
    }

    fn open_settings(
        &mut self,
        tab: Option<&str>,
        qh: &QueueHandle<Self>,
        eq: &mut EventQueue<Self>,
    ) -> Result<(), String> {
        crate::ui::theme::refresh_system_theme(self.config.follow_system_theme);
        self.hide_snap_preview();
        self.hide_dock();
        self.cancel_async_toplevel_captures();
        self.open_overlay_surface(
            qh,
            eq,
            "strawhat-settings",
            zwlr_layer_surface_v1::KeyboardInteractivity::Exclusive,
        )?;
        self.set_cursor_shape(wp_cursor_shape_device_v1::Shape::Default);
        let mut st = SettingsState::new();
        if let Some(t) = tab {
            let target = match t.trim().to_ascii_lowercase().as_str() {
                "shortcuts" | "keys" | "hotkeys" => SettingsTab::Shortcuts,
                "wallpapers" | "wallpaper" | "we" | "wpe" => SettingsTab::Wallpapers,
                "ai" | "assistant" => SettingsTab::Assistant,
                _ => SettingsTab::General,
            };
            st.set_tab(target);
        }
        self.active_mode = ActiveMode::Settings(st);
        self.anim_start = Some(Instant::now());
        self.ws_anim_start = None;
        self.needs_redraw = true;
        Ok(())
    }

    pub(super) fn apply_recorded_shortcut(&mut self, id: &str, binding: String) {
        if self.config.shortcuts.set_by_id(id, binding.clone()) {
            let save_res = self.config.save();
            let apply_res = crate::setup::apply_and_reload_config(&self.config);
            if let ActiveMode::Settings(st) = &mut self.active_mode {
                st.cancel_recording();
                match (save_res, apply_res) {
                    (Ok(()), Ok(())) => st.set_status(
                        format!("{}: {binding}", crate::i18n::tr("Сохранено", "Saved")),
                        false,
                    ),
                    (Err(e), _) | (_, Err(e)) => {
                        st.set_status(format!("{}: {e}", crate::i18n::tr("Ошибка", "Error")), true)
                    }
                }
            }
            self.needs_redraw = true;
        }
    }

    fn apply_toggle_setting(&mut self, id: &str) {
        let Some(new_val) = self.config.toggle_by_id(id) else {
            return;
        };
        let save_res = self.config.save();
        let mut apply_res: Result<(), String> = Ok(());
        match id {
            "floating_mode" | "window_titlebar" | "opaque_windows" | "focus_on_activate" => {
                apply_res = crate::setup::apply_and_reload_config(&self.config);
                self.dock_dirty = true;
            }
            "dock_enabled" => {
                self.dock_dirty = true;
            }
            "dock_autohide" => {
                let target = if new_val { 0.0 } else { 1.0 };
                self.dock_anim_start = None;
                self.dock_progress = target;
                self.dock_target = target;
                self.dock_hide_at = None;
                self.dock_dirty = true;
                self.dock_needs_render = true;
            }
            "follow_system_theme" => {
                crate::ui::theme::invalidate_theme_cache();
                crate::ui::theme::refresh_system_theme(new_val);
                self.reusable_overview_bg = None;
                self.dock_dirty = true;
                apply_res = crate::setup::apply_and_reload_config(&self.config);
            }
            "show_notifications" => {}
            _ => {}
        }
        if let ActiveMode::Settings(st) = &mut self.active_mode {
            match (save_res, apply_res) {
                (Ok(()), Ok(())) => {
                    st.set_status(crate::i18n::tr("Сохранено", "Saved"), false);
                }
                (Err(e), _) | (_, Err(e)) => {
                    st.set_status(format!("{}: {e}", crate::i18n::tr("Ошибка", "Error")), true);
                }
            }
        }
        self.needs_redraw = true;
    }

    fn reset_general_to_default(&mut self) {
        self.config.reset_general_defaults();
        crate::i18n::set_language(&self.config.language);
        self.apps.set_lang(crate::i18n::app_lang_code());
        crate::ui::theme::invalidate_theme_cache();
        crate::ui::theme::refresh_system_theme(self.config.follow_system_theme);
        self.reusable_overview_bg = None;
        let target = if self.config.dock_autohide { 0.0 } else { 1.0 };
        self.dock_anim_start = None;
        self.dock_progress = target;
        self.dock_target = target;
        self.dock_hide_at = None;
        self.dock_dirty = true;
        let save_res = self.config.save();
        let apply_res = crate::setup::apply_and_reload_config(&self.config);
        if let ActiveMode::Settings(st) = &mut self.active_mode {
            match (save_res, apply_res) {
                (Ok(()), Ok(())) => st.set_status(
                    crate::i18n::tr("Сброшено по умолчанию", "Reset to defaults"),
                    false,
                ),
                (Err(e), _) | (_, Err(e)) => {
                    st.set_status(format!("{}: {e}", crate::i18n::tr("Ошибка", "Error")), true)
                }
            }
        }
        self.needs_redraw = true;
    }

    fn stop_wpe_wallpaper(&mut self) {
        self.config.wallpaper_engine.enabled = false;
        let _ = self.config.save();
        let _ = crate::wallpaper_engine::stop_wallpaper();
        self.wallpaper_cache.set_wpe_bg(None);
        self.wallpaper_cache.invalidate();
        self.reusable_overview_bg = None;
        if let ActiveMode::Settings(st) = &mut self.active_mode {
            st.set_status(
                crate::i18n::tr("Обои остановлены", "Wallpaper stopped"),
                false,
            );
        }
        self.needs_redraw = true;
    }

    fn reset_shortcuts_to_default(&mut self) {
        self.config.shortcuts = crate::config::ShortcutsConfig::default();
        let save_res = self.config.save();
        let apply_res = crate::setup::apply_and_reload_config(&self.config);
        if let ActiveMode::Settings(st) = &mut self.active_mode {
            st.cancel_recording();
            match (save_res, apply_res) {
                (Ok(()), Ok(())) => st.set_status(
                    crate::i18n::tr("Сброшено по умолчанию", "Reset to defaults"),
                    false,
                ),
                (Err(e), _) | (_, Err(e)) => {
                    st.set_status(format!("{}: {e}", crate::i18n::tr("Ошибка", "Error")), true)
                }
            }
        }
        self.needs_redraw = true;
    }

    fn close_selected_in_overlay(&mut self) -> Option<&'static str> {
        match &mut self.active_mode {
            ActiveMode::Switcher(sw) => {
                let win = sw.selected_window()?.info.clone();
                sw.remove_window_by_id(&win.id);
                let empty = sw.windows.is_empty();
                let _ = self.close_window(&win);
                if empty {
                    self.close_overlay();
                } else {
                    self.needs_redraw = true;
                }
                self.dock_dirty = true;
                Some("switcher-closed")
            }
            ActiveMode::Overview(ov)
                if ov.mode == OverlayViewMode::Overview && ov.search_query.trim().is_empty() =>
            {
                let indices = ov.windows_in_workspace(ov.selected_ws_idx);
                if indices.is_empty() {
                    return None;
                }
                let sel = ov.selected_index.min(indices.len() - 1);
                let win = ov.windows[indices[sel]].info.clone();
                ov.remove_window_by_id(&win.id);
                let _ = self.close_window(&win);
                self.needs_redraw = true;
                self.dock_dirty = true;
                Some("overview-closed")
            }
            _ => None,
        }
    }

    pub(super) fn on_window_closed_external(&mut self, id: &str) {
        self.thumb_cache.remove(id);
        let mut close_empty_sw = false;
        match &mut self.active_mode {
            ActiveMode::Switcher(sw) => {
                if sw.remove_window_by_id(id) {
                    if sw.windows.is_empty() {
                        close_empty_sw = true;
                    } else {
                        self.needs_redraw = true;
                    }
                }
            }
            ActiveMode::Overview(ov) => {
                let before = ov.windows.len();
                ov.remove_window_by_id(id);
                if ov.windows.len() != before {
                    self.needs_redraw = true;
                }
            }
            _ => {}
        }
        if close_empty_sw {
            self.close_overlay();
        }
    }

    fn activate_or_launch_app(&mut self, app: &DesktopApp, force_new: bool) {
        if !force_new {
            let did_low = app.desktop_id.to_ascii_lowercase();
            let name_low = app.name.to_ascii_lowercase();
            let bin_low = app.exec_bin.to_ascii_lowercase();
            let all_wins = self.current_windows();
            let mut matches: Vec<WindowInfo> = all_wins
                .into_iter()
                .filter(|w| {
                    if let Some(matched) = self.apps.find_for_window(&w.app_id) {
                        if matched.desktop_id.eq_ignore_ascii_case(&app.desktop_id) {
                            return true;
                        }
                    }
                    let aid = w.app_id.to_ascii_lowercase();
                    !aid.is_empty()
                        && (aid == did_low
                            || aid == name_low
                            || (!bin_low.is_empty() && aid == bin_low))
                })
                .collect();
            if !matches.is_empty() {
                matches.sort_by_key(|w| (w.minimized, !w.focused));
                let win = matches.remove(0);
                let fallback_ws = if win.minimized {
                    self.wm
                        .origin_workspace(&win.id)
                        .map(String::from)
                        .unwrap_or_else(|| "1".to_string())
                } else if !win.workspace_id.is_empty() {
                    win.workspace_id.clone()
                } else {
                    "1".to_string()
                };
                self.close_overlay();
                self.pending_activate = Some((win, fallback_ws));
                return;
            }
        }
        self.close_overlay();
        let _ = launch_app(app);
    }

    fn open_switcher(
        &mut self,
        reverse: bool,
        hold: bool,
        same_app: bool,
        qh: &QueueHandle<Self>,
        eq: &mut EventQueue<Self>,
    ) -> Result<(), String> {
        crate::ui::theme::refresh_system_theme(self.config.follow_system_theme);
        self.apps.refresh_if_needed();

        if let ActiveMode::Switcher(sw) = &mut self.active_mode {
            if sw.same_app == same_app {
                sw.step(reverse);
                self.needs_redraw = true;
                return Ok(());
            }
            self.close_overlay();
        }

        let mut raw_windows = self.current_windows();
        if raw_windows.is_empty() {
            return Ok(());
        }
        if same_app {
            let active = raw_windows
                .iter()
                .find(|w| w.focused && !w.minimized)
                .unwrap_or(&raw_windows[0]);
            let target_desktop = self
                .apps
                .find_for_window(&active.app_id)
                .map(|a| a.desktop_id.to_ascii_lowercase());
            let target_class = active.app_id.to_ascii_lowercase();
            raw_windows.retain(|w| {
                if let Some(ref td) = target_desktop {
                    if let Some(app) = self.apps.find_for_window(&w.app_id) {
                        return app.desktop_id.eq_ignore_ascii_case(td);
                    }
                }
                !target_class.is_empty() && w.app_id.eq_ignore_ascii_case(&target_class)
            });
            if raw_windows.len() <= 1 {
                return Ok(());
            }
        }
        let workspaces = self.current_workspaces(&raw_windows);
        let fallback_ws_id = workspaces
            .iter()
            .find(|w| w.active)
            .or_else(|| workspaces.first())
            .map(|w| w.id.clone())
            .unwrap_or_else(|| "1".to_string());
        let has_async_ext = self.ext_copy_mgr.is_some() && self.ext_top_src_mgr.is_some();
        let sw_windows: Vec<SwitcherWindow> = if has_async_ext {
            raw_windows
                .into_iter()
                .map(|win| {
                    let thumb = win
                        .stable_id
                        .as_deref()
                        .and_then(|sid| self.thumb_cache.get(sid).cloned())
                        .or_else(|| self.thumb_cache.get(&win.id).cloned());
                    let display_ws_id = if win.minimized {
                        self.wm
                            .origin_workspace(&win.id)
                            .map(String::from)
                            .unwrap_or_else(|| fallback_ws_id.clone())
                    } else if !win.workspace_id.is_empty() {
                        win.workspace_id.clone()
                    } else {
                        fallback_ws_id.clone()
                    };
                    let icon_name = self
                        .apps
                        .icon_name_for_window(&win.app_id)
                        .map(String::from);
                    SwitcherWindow {
                        info: win,
                        thumbnail: thumb,
                        icon_name,
                        display_ws_id,
                    }
                })
                .collect()
        } else {
            let backdrop = self.capture_active_output(qh, eq, 220);
            let snapshots = self.collect_window_snapshots(
                true,
                backdrop.as_ref(),
                &workspaces,
                raw_windows,
                qh,
                eq,
            );
            snapshots
                .into_iter()
                .map(|s| SwitcherWindow {
                    info: s.info,
                    thumbnail: s.thumbnail,
                    icon_name: s.icon_name,
                    display_ws_id: s.display_ws_id,
                })
                .collect()
        };

        let hold_mod = if same_app {
            self.config.shortcuts.app_switcher_hold_mod()
        } else {
            self.config.shortcuts.switcher_hold_mod()
        };
        self.hide_snap_preview();
        self.hide_dock();
        self.open_overlay_surface(
            qh,
            eq,
            "strawhat-switcher",
            zwlr_layer_surface_v1::KeyboardInteractivity::Exclusive,
        )?;
        self.set_cursor_shape(wp_cursor_shape_device_v1::Shape::Default);
        self.active_mode = ActiveMode::Switcher(SwitcherState::new(
            sw_windows, reverse, hold, hold_mod, same_app,
        ));
        self.anim_start = Some(Instant::now());
        self.ws_anim_start = None;
        self.needs_redraw = true;
        if has_async_ext {
            self.start_async_toplevel_captures(qh);
        }
        Ok(())
    }

    fn close_switcher_window_at(&mut self, idx: usize) {
        let win = {
            let ActiveMode::Switcher(sw) = &mut self.active_mode else {
                return;
            };
            let Some(w) = sw.windows.get(idx).map(|w| w.info.clone()) else {
                return;
            };
            sw.remove_window_by_id(&w.id);
            w
        };
        let empty = matches!(&self.active_mode, ActiveMode::Switcher(sw) if sw.windows.is_empty());
        let _ = self.close_window(&win);
        if empty {
            self.last_switcher_commit = Some(Instant::now());
            self.close_overlay();
        } else {
            self.needs_redraw = true;
        }
        self.dock_dirty = true;
    }

    fn handle_switcher_click(&mut self) -> bool {
        let ActiveMode::Switcher(sw) = &self.active_mode else {
            return false;
        };
        let buf_scale = self.overlay.as_ref().map(|o| o.scale_num).unwrap_or(1.0);
        let pos = if self.pointer_surface == PointerSurface::Overlay {
            Some((self.pointer_x * buf_scale, self.pointer_y * buf_scale))
        } else if let Some((cx, cy)) = self.compositor_backend.cursor_pos() {
            let mons = self.compositor_backend.monitors();
            let mon = self
                .active_output_index()
                .and_then(|i| {
                    let name = &self.outputs[i].name;
                    mons.iter().find(|m| !name.is_empty() && m.name == *name)
                })
                .or_else(|| mons.iter().find(|m| m.focused))
                .or_else(|| mons.first());
            let (ox, oy) = mon.map(|m| (m.x, m.y)).unwrap_or((0, 0));
            Some(((cx - ox) as f32 * buf_scale, (cy - oy) as f32 * buf_scale))
        } else {
            None
        };
        let hit = pos.and_then(|(px, py)| sw.hit_test(px, py)).or(sw.hover);
        let panel_rect = sw.panel_rect;
        match hit {
            Some(SwitcherHit::Close(idx)) => {
                self.close_switcher_window_at(idx);
                return true;
            }
            Some(SwitcherHit::Card(idx)) => {
                if let ActiveMode::Switcher(sw) = &mut self.active_mode {
                    sw.selected = idx;
                }
                self.commit_switcher();
                return true;
            }
            None => {}
        }
        if let (Some((px, py)), Some(panel)) = (pos, panel_rect) {
            if !panel.contains(px, py) {
                self.last_switcher_commit = Some(Instant::now());
                self.close_overlay();
                return true;
            }
        }
        false
    }

    fn commit_switcher(&mut self) {
        let target = if let ActiveMode::Switcher(sw) = &self.active_mode {
            sw.selected_window()
                .map(|w| (w.info.clone(), w.display_ws_id.clone()))
        } else {
            None
        };
        self.last_switcher_commit = Some(Instant::now());
        self.close_overlay();
        if let Some((win, fallback_ws)) = target {
            self.pending_activate = Some((win, fallback_ws));
        }
    }

    fn open_screenshot_with_tool(
        &mut self,
        initial_tool: ScreenshotTool,
        qh: &QueueHandle<Self>,
        eq: &mut EventQueue<Self>,
    ) -> Result<(), String> {
        crate::ui::theme::refresh_system_theme(self.config.follow_system_theme);
        // Only hide an existing screenshot overlay; when launched from Overview/AppGrid/Magnifier,
        // capture the active output FIRST so the screenshot captures Overview itself!
        if matches!(self.active_mode, ActiveMode::Screenshot(_)) {
            self.close_overlay();
            let _ = eq.roundtrip(self);
        }
        self.hide_snap_preview();

        let frozen = self
            .capture_active_output(qh, eq, 650)
            .ok_or("failed to capture screen for screenshot")?;
        self.hide_dock();
        self.anim_start = None;
        self.ws_anim_start = None;
        self.open_overlay_surface(
            qh,
            eq,
            "strawhat-screenshot",
            zwlr_layer_surface_v1::KeyboardInteractivity::Exclusive,
        )?;
        self.set_cursor_shape(wp_cursor_shape_device_v1::Shape::Crosshair);
        self.active_mode = ActiveMode::Screenshot(ScreenshotState::new(frozen, initial_tool));
        self.needs_redraw = true;
        Ok(())
    }

    fn handle_super_tap(
        &mut self,
        qh: &QueueHandle<Self>,
        eq: &mut EventQueue<Self>,
    ) -> Result<&'static str, String> {
        let now = Instant::now();
        if matches!(self.active_mode, ActiveMode::Switcher(_)) {
            self.commit_switcher();
            return Ok(self.mode_name());
        }
        if let Some(prev_sw) = self.last_switcher_commit {
            if now.duration_since(prev_sw) < Duration::from_millis(450) {
                return Ok(self.mode_name());
            }
        }
        if let Some(prev) = self.last_super_dedup {
            if now.duration_since(prev) < Duration::from_millis(80) {
                return Ok(self.mode_name());
            }
        }
        self.last_super_dedup = Some(now);

        match &self.active_mode {
            ActiveMode::None => {
                self.open_overview_or_apps(OverlayViewMode::Overview, qh, eq)?;
            }
            ActiveMode::Overview(ov) => {
                if ov.mode == OverlayViewMode::Overview {
                    self.open_overview_or_apps(OverlayViewMode::AppGrid, qh, eq)?;
                } else {
                    self.close_overlay();
                }
            }
            ActiveMode::Screenshot(_)
            | ActiveMode::Magnifier(_)
            | ActiveMode::Switcher(_)
            | ActiveMode::Settings(_) => {
                self.close_overlay();
            }
        }
        Ok(self.mode_name())
    }

    fn apply_zoom(
        &mut self,
        factor: f64,
        qh: &QueueHandle<Self>,
        eq: &mut EventQueue<Self>,
    ) -> Result<bool, String> {
        if self.compositor_backend.set_zoom(factor)? {
            return Ok(true);
        }
        // Fallback Wayland magnifier for compositors without native zoom (e.g. Sway, Niri)
        if factor <= 1.01 {
            if matches!(self.active_mode, ActiveMode::Magnifier(_)) {
                self.close_overlay();
            }
            return Ok(false);
        }
        if let ActiveMode::Magnifier(mag) = &mut self.active_mode {
            mag.factor = factor;
            self.needs_redraw = true;
            return Ok(false);
        }
        let frozen = self
            .capture_active_output(qh, eq, 450)
            .ok_or("failed to capture screen for magnifier fallback")?;
        self.open_overlay_surface(
            qh,
            eq,
            "strawhat-magnifier",
            zwlr_layer_surface_v1::KeyboardInteractivity::OnDemand,
        )?;
        self.active_mode = ActiveMode::Magnifier(MagnifierState {
            frozen,
            factor,
            pointer_x: self.pointer_x,
            pointer_y: self.pointer_y,
        });
        self.needs_redraw = true;
        Ok(false)
    }

    fn handle_key_action(
        &mut self,
        action: KeyAction,
        qh: &QueueHandle<Self>,
        eq: &mut EventQueue<Self>,
    ) {
        if action == KeyAction::SuperTap {
            let _ = self.handle_super_tap(qh, eq);
            return;
        }
        if action == KeyAction::ScreenshotRegion {
            let _ = self.open_screenshot_with_tool(ScreenshotTool::Select, qh, eq);
            return;
        }
        if action == KeyAction::ScreenshotOcr {
            let _ = self.open_screenshot_with_tool(ScreenshotTool::Ocr, qh, eq);
            return;
        }

        match &mut self.active_mode {
            ActiveMode::None => {}
            ActiveMode::Switcher(sw) => match action {
                KeyAction::Tab | KeyAction::Right | KeyAction::Grave => {
                    sw.step(false);
                    self.needs_redraw = true;
                }
                KeyAction::ShiftTab | KeyAction::Left | KeyAction::ShiftGrave => {
                    sw.step(true);
                    self.needs_redraw = true;
                }
                KeyAction::Down => {
                    sw.step_row(true);
                    self.needs_redraw = true;
                }
                KeyAction::Up => {
                    sw.step_row(false);
                    self.needs_redraw = true;
                }
                KeyAction::SuperReleased => {
                    if sw.hold_mod == SwitcherHoldMod::Super {
                        self.commit_switcher();
                    }
                }
                KeyAction::AltReleased => {
                    if sw.hold_mod == SwitcherHoldMod::Alt {
                        self.commit_switcher();
                    }
                }
                KeyAction::CtrlReleased => {
                    if sw.hold_mod == SwitcherHoldMod::Ctrl {
                        self.commit_switcher();
                    }
                }
                KeyAction::Enter | KeyAction::SuperTap => {
                    self.commit_switcher();
                }
                KeyAction::CloseSelected => {
                    let _ = self.close_selected_in_overlay();
                }
                KeyAction::Char(s) if matches!(s.as_str(), "q" | "Q" | "й" | "Й") => {
                    let _ = self.close_selected_in_overlay();
                }
                KeyAction::Escape => {
                    self.last_switcher_commit = Some(Instant::now());
                    self.close_overlay();
                }
                _ => {}
            },
            ActiveMode::Settings(st) => {
                if st.open_dropdown.is_some() {
                    if matches!(action, KeyAction::Escape | KeyAction::Enter) {
                        st.open_dropdown = None;
                        self.needs_redraw = true;
                    }
                    return;
                }
                if let Some(field) = st.focused_field {
                    let get_mut =
                        |ai: &mut crate::config::AiConfig, f: SettingsTextField| -> String {
                            match f {
                                SettingsTextField::AiModel => ai.model.clone(),
                                SettingsTextField::AiBaseUrl => ai.base_url.clone(),
                                SettingsTextField::AiApiKey => ai.api_key.clone(),
                                SettingsTextField::AiCustomCli => ai.custom_cli_cmd.clone(),
                                SettingsTextField::AiWakeWords => ai.wake_words.join(", "),
                            }
                        };
                    let set_val =
                        |ai: &mut crate::config::AiConfig, f: SettingsTextField, val: String| {
                            match f {
                                SettingsTextField::AiModel => ai.model = val,
                                SettingsTextField::AiBaseUrl => ai.base_url = val,
                                SettingsTextField::AiApiKey => ai.api_key = val,
                                SettingsTextField::AiCustomCli => ai.custom_cli_cmd = val,
                                SettingsTextField::AiWakeWords => {
                                    ai.wake_words = val
                                        .split(',')
                                        .map(str::trim)
                                        .filter(|s| !s.is_empty())
                                        .map(String::from)
                                        .collect();
                                }
                            }
                        };
                    match action {
                        KeyAction::Escape | KeyAction::Enter => {
                            st.focused_field = None;
                            st.field_all_selected = false;
                            let _ = self.config.save();
                            st.set_status(crate::i18n::tr("Сохранено", "Saved"), false);
                            self.needs_redraw = true;
                        }
                        KeyAction::Tab | KeyAction::ShiftTab => {
                            let fields = visible_ai_fields(&self.config.ai.provider);
                            if let Some(pos) = fields.iter().position(|f| *f == field) {
                                let next_pos = if action == KeyAction::Tab {
                                    (pos + 1) % fields.len()
                                } else {
                                    (pos + fields.len() - 1) % fields.len()
                                };
                                st.focused_field = Some(fields[next_pos]);
                                st.field_all_selected = false;
                                st.caret_visible = true;
                                self.last_caret_toggle = Instant::now();
                                self.needs_redraw = true;
                            }
                        }
                        KeyAction::SelectAll => {
                            st.field_all_selected = true;
                            self.needs_redraw = true;
                        }
                        KeyAction::Backspace => {
                            let mut val = get_mut(&mut self.config.ai, field);
                            if st.field_all_selected {
                                val.clear();
                                st.field_all_selected = false;
                            } else {
                                val.pop();
                            }
                            set_val(&mut self.config.ai, field, val);
                            let _ = self.config.save();
                            st.caret_visible = true;
                            self.last_caret_toggle = Instant::now();
                            self.needs_redraw = true;
                        }
                        KeyAction::DeleteWord => {
                            let mut val = get_mut(&mut self.config.ai, field);
                            if st.field_all_selected {
                                val.clear();
                                st.field_all_selected = false;
                            } else {
                                let trimmed = val.trim_end().to_string();
                                if let Some(pos) = trimmed
                                    .rfind(|c: char| c.is_whitespace() || c == '/' || c == ',')
                                {
                                    val = trimmed[..pos].to_string();
                                } else {
                                    val.clear();
                                }
                            }
                            set_val(&mut self.config.ai, field, val);
                            let _ = self.config.save();
                            self.needs_redraw = true;
                        }
                        KeyAction::ClearLine => {
                            set_val(&mut self.config.ai, field, String::new());
                            st.field_all_selected = false;
                            let _ = self.config.save();
                            self.needs_redraw = true;
                        }
                        KeyAction::Paste => {
                            if let Some(pasted) = crate::wayland::clipboard::read_clipboard_text() {
                                let mut val = get_mut(&mut self.config.ai, field);
                                if st.field_all_selected {
                                    val.clear();
                                    st.field_all_selected = false;
                                }
                                val.push_str(&pasted);
                                set_val(&mut self.config.ai, field, val);
                                let _ = self.config.save();
                                st.caret_visible = true;
                                self.last_caret_toggle = Instant::now();
                                self.needs_redraw = true;
                            }
                        }
                        KeyAction::Char(s) => {
                            let mut val = get_mut(&mut self.config.ai, field);
                            if st.field_all_selected {
                                val.clear();
                                st.field_all_selected = false;
                            }
                            val.push_str(&s);
                            set_val(&mut self.config.ai, field, val);
                            let _ = self.config.save();
                            st.caret_visible = true;
                            self.last_caret_toggle = Instant::now();
                            self.needs_redraw = true;
                        }
                        _ => {}
                    }
                    return;
                }
                match action {
                    KeyAction::Escape => {
                        if !st.cancel_recording() {
                            self.close_overlay();
                        } else {
                            self.needs_redraw = true;
                        }
                    }
                    KeyAction::Tab | KeyAction::ShiftTab => {
                        let forward = action == KeyAction::Tab;
                        let next = match (st.tab, forward) {
                            (SettingsTab::General, true) => SettingsTab::Shortcuts,
                            (SettingsTab::Shortcuts, true) => SettingsTab::Wallpapers,
                            (SettingsTab::Wallpapers, true) => SettingsTab::Assistant,
                            (SettingsTab::Assistant, true) => SettingsTab::General,
                            (SettingsTab::General, false) => SettingsTab::Assistant,
                            (SettingsTab::Shortcuts, false) => SettingsTab::General,
                            (SettingsTab::Wallpapers, false) => SettingsTab::Shortcuts,
                            (SettingsTab::Assistant, false) => SettingsTab::Wallpapers,
                        };
                        st.set_tab(next);
                        self.needs_redraw = true;
                    }
                    KeyAction::Left | KeyAction::Right => {
                        if st.tab == SettingsTab::General && st.selected_idx == 0 {
                            let order = ["auto", "en", "ru"];
                            let cur =
                                match self.config.language.trim().to_ascii_lowercase().as_str() {
                                    "ru" | "rus" | "russian" => 2usize,
                                    "en" | "eng" | "english" => 1usize,
                                    _ => 0usize,
                                };
                            let next_idx = if action == KeyAction::Right {
                                (cur + 1) % order.len()
                            } else {
                                (cur + order.len() - 1) % order.len()
                            };
                            self.config.language = order[next_idx].to_string();
                            let _ = self.config.save();
                            crate::i18n::set_language(&self.config.language);
                            self.apps.set_lang(crate::i18n::app_lang_code());
                            st.set_status(
                                crate::i18n::tr("Язык обновлён", "Language updated"),
                                false,
                            );
                            self.dock_dirty = true;
                        } else {
                            let forward = action == KeyAction::Right;
                            let next = match (st.tab, forward) {
                                (SettingsTab::General, true) => SettingsTab::Shortcuts,
                                (SettingsTab::Shortcuts, true) => SettingsTab::Wallpapers,
                                (SettingsTab::Wallpapers, true) => SettingsTab::Assistant,
                                (SettingsTab::Assistant, true) => SettingsTab::General,
                                (SettingsTab::General, false) => SettingsTab::Assistant,
                                (SettingsTab::Shortcuts, false) => SettingsTab::General,
                                (SettingsTab::Wallpapers, false) => SettingsTab::Shortcuts,
                                (SettingsTab::Assistant, false) => SettingsTab::Wallpapers,
                            };
                            st.set_tab(next);
                        }
                        self.needs_redraw = true;
                    }
                    KeyAction::Down => {
                        let count = match st.tab {
                            SettingsTab::General => 1 + self.config.toggle_items().len(),
                            SettingsTab::Shortcuts => self.config.shortcuts.entries().len(),
                            SettingsTab::Wallpapers | SettingsTab::Assistant => 0,
                        };
                        if count > 0 {
                            st.selected_idx = (st.selected_idx + 1).min(count - 1);
                            self.needs_redraw = true;
                        }
                    }
                    KeyAction::Up => {
                        st.selected_idx = st.selected_idx.saturating_sub(1);
                        self.needs_redraw = true;
                    }
                    KeyAction::Enter => match st.tab {
                        SettingsTab::General => {
                            let sel = st.selected_idx;
                            if sel == 0 {
                                let order = ["auto", "en", "ru"];
                                let cur =
                                    match self.config.language.trim().to_ascii_lowercase().as_str()
                                    {
                                        "ru" | "rus" | "russian" => 2usize,
                                        "en" | "eng" | "english" => 1usize,
                                        _ => 0usize,
                                    };
                                self.config.language = order[(cur + 1) % order.len()].to_string();
                                let _ = self.config.save();
                                crate::i18n::set_language(&self.config.language);
                                self.apps.set_lang(crate::i18n::app_lang_code());
                                st.set_status(
                                    crate::i18n::tr("Язык обновлён", "Language updated"),
                                    false,
                                );
                                self.dock_dirty = true;
                                self.needs_redraw = true;
                            } else {
                                let items = self.config.toggle_items();
                                if let Some((id, _, _)) = items.get(sel - 1) {
                                    let id_owned = (*id).to_string();
                                    self.apply_toggle_setting(&id_owned);
                                }
                            }
                        }
                        SettingsTab::Shortcuts => {
                            let entries = self.config.shortcuts.entries();
                            if let Some((id, _, _)) = entries.get(st.selected_idx) {
                                st.start_recording((*id).to_string());
                                self.needs_redraw = true;
                            }
                        }
                        SettingsTab::Wallpapers | SettingsTab::Assistant => {}
                    },
                    _ => {}
                }
            }
            ActiveMode::Magnifier(_) => {
                if action == KeyAction::Escape {
                    self.zoom.reset();
                    self.close_overlay();
                }
            }
            ActiveMode::Screenshot(ss) => match action {
                KeyAction::Escape => self.close_overlay(),
                KeyAction::Enter => {
                    if ss.tool == ScreenshotTool::Ocr {
                        let full = ss.frozen.clone();
                        self.close_overlay();
                        if let Some(c) = &self.conn {
                            let _ = c.flush();
                        }
                        let _ = self.run_ocr_on_pixmap(&full, qh);
                    } else {
                        let full = ss.composite_annotated();
                        self.close_overlay();
                        let _ = self.save_and_copy_screenshot(&full, qh);
                    }
                }
                KeyAction::Undo => {
                    ss.undo();
                    self.needs_redraw = true;
                }
                KeyAction::Char(s) => {
                    match s.to_lowercase().as_str() {
                        "1" => ss.tool = ScreenshotTool::Select,
                        "2" => ss.tool = ScreenshotTool::Pen,
                        "3" => ss.tool = ScreenshotTool::Arrow,
                        "4" => ss.tool = ScreenshotTool::Rect,
                        "5" => ss.tool = ScreenshotTool::Highlighter,
                        "t" | "е" => ss.tool = ScreenshotTool::Ocr,
                        _ => return,
                    }
                    ss.start = None;
                    ss.current = None;
                    ss.dragging = false;
                    self.needs_redraw = true;
                }
                _ => {}
            },
            ActiveMode::Overview(ov) => match action {
                KeyAction::Escape => {
                    if ov.close_app_menu() || ov.dock.close_context_menu() {
                        self.needs_redraw = true;
                    } else if !ov.search_query.is_empty() {
                        ov.search_query.clear();
                        ov.search_all_selected = false;
                        ov.selected_index = 0;
                        self.needs_redraw = true;
                    } else if ov.viewing_hidden_folder {
                        ov.viewing_hidden_folder = false;
                        ov.selected_index = 0;
                        ov.scroll_y = 0.0;
                        self.needs_redraw = true;
                    } else {
                        self.close_overlay();
                    }
                }
                KeyAction::SelectAll => {
                    if !ov.search_query.is_empty() {
                        ov.search_all_selected = true;
                        self.needs_redraw = true;
                    }
                }
                KeyAction::Backspace => {
                    if ov.search_all_selected {
                        ov.search_query.clear();
                        ov.search_all_selected = false;
                    } else {
                        ov.search_query.pop();
                    }
                    ov.selected_index = 0;
                    ov.caret_visible = true;
                    self.last_caret_toggle = Instant::now();
                    self.needs_redraw = true;
                }
                KeyAction::DeleteWord => {
                    if ov.search_all_selected {
                        ov.search_query.clear();
                        ov.search_all_selected = false;
                    } else {
                        let trimmed = ov.search_query.trim_end().to_string();
                        if let Some(pos) = trimmed.rfind(char::is_whitespace) {
                            ov.search_query = trimmed[..pos + 1].to_string();
                        } else {
                            ov.search_query.clear();
                        }
                    }
                    ov.selected_index = 0;
                    self.needs_redraw = true;
                }
                KeyAction::ClearLine => {
                    ov.search_query.clear();
                    ov.search_all_selected = false;
                    ov.selected_index = 0;
                    self.needs_redraw = true;
                }
                KeyAction::Paste => {
                    if let Some(pasted) = crate::wayland::clipboard::read_clipboard_text() {
                        if ov.search_all_selected {
                            ov.search_query.clear();
                            ov.search_all_selected = false;
                        }
                        ov.search_query.push_str(&pasted);
                        ov.selected_index = 0;
                        ov.caret_visible = true;
                        self.last_caret_toggle = Instant::now();
                        self.needs_redraw = true;
                    }
                }
                KeyAction::Char(s) => {
                    if ov.search_all_selected {
                        ov.search_query.clear();
                        ov.search_all_selected = false;
                    }
                    ov.search_query.push_str(&s);
                    ov.selected_index = 0;
                    ov.caret_visible = true;
                    self.last_caret_toggle = Instant::now();
                    self.needs_redraw = true;
                }
                KeyAction::Tab => {
                    if ov.search_query.is_empty() {
                        ov.mode = match ov.mode {
                            OverlayViewMode::Overview => OverlayViewMode::AppGrid,
                            OverlayViewMode::AppGrid => OverlayViewMode::Overview,
                        };
                        ov.selected_index = 0;
                        ov.scroll_y = 0.0;
                    } else {
                        let (win_hits, app_hits) = ov.search_results(&self.apps);
                        let total = win_hits.len().min(5) + app_hits.len();
                        if total > 0 {
                            ov.selected_index = (ov.selected_index + 1).min(total - 1);
                        }
                    }
                    self.needs_redraw = true;
                }
                KeyAction::ShiftTab => {
                    if !ov.search_query.is_empty() {
                        ov.selected_index = ov.selected_index.saturating_sub(1);
                        self.needs_redraw = true;
                    }
                }
                KeyAction::Right => {
                    ov.search_all_selected = false;
                    if !ov.search_query.is_empty() {
                        let (win_hits, app_hits) = ov.search_results(&self.apps);
                        let total = win_hits.len().min(5) + app_hits.len();
                        if total > 0 {
                            ov.selected_index = (ov.selected_index + 1).min(total - 1);
                        }
                    } else if ov.mode == OverlayViewMode::AppGrid {
                        ov.move_app_grid_selection(1, 0, &self.apps);
                    } else {
                        let count = ov.windows_in_workspace(ov.selected_ws_idx).len();
                        if count > 0 && ov.selected_index + 1 < count {
                            ov.selected_index += 1;
                        } else if ov.select_workspace(ov.selected_ws_idx.saturating_add(1)) {
                            self.ws_anim_start = Some(Instant::now());
                        }
                    }
                    self.needs_redraw = true;
                }
                KeyAction::Down => {
                    ov.search_all_selected = false;
                    if !ov.search_query.is_empty() {
                        let (win_hits, app_hits) = ov.search_results(&self.apps);
                        let total = win_hits.len().min(5) + app_hits.len();
                        if total > 0 {
                            ov.selected_index = (ov.selected_index + 1).min(total - 1);
                        }
                    } else if ov.mode == OverlayViewMode::AppGrid {
                        ov.move_app_grid_selection(0, 1, &self.apps);
                    } else {
                        let count = ov.windows_in_workspace(ov.selected_ws_idx).len();
                        let cols = match count {
                            1 => 1,
                            2 => 2,
                            3..=6 => 3,
                            7..=12 => 4,
                            _ => 5,
                        };
                        if count > 0 {
                            let cur = ov.selected_index.min(count - 1);
                            ov.selected_index = if cur + cols < count {
                                cur + cols
                            } else if cur / cols < (count - 1) / cols {
                                count - 1
                            } else {
                                cur
                            };
                        }
                    }
                    self.needs_redraw = true;
                }
                KeyAction::Left => {
                    ov.search_all_selected = false;
                    if !ov.search_query.is_empty() {
                        ov.selected_index = ov.selected_index.saturating_sub(1);
                    } else if ov.mode == OverlayViewMode::AppGrid {
                        ov.move_app_grid_selection(-1, 0, &self.apps);
                    } else if ov.selected_index > 0 {
                        ov.selected_index -= 1;
                    } else if ov.selected_ws_idx > 0 && ov.select_workspace(ov.selected_ws_idx - 1)
                    {
                        self.ws_anim_start = Some(Instant::now());
                    }
                    self.needs_redraw = true;
                }
                KeyAction::Up => {
                    ov.search_all_selected = false;
                    if !ov.search_query.is_empty() {
                        ov.selected_index = ov.selected_index.saturating_sub(1);
                    } else if ov.mode == OverlayViewMode::AppGrid {
                        ov.move_app_grid_selection(0, -1, &self.apps);
                    } else {
                        let count = ov.windows_in_workspace(ov.selected_ws_idx).len();
                        let cols = match count {
                            1 => 1,
                            2 => 2,
                            3..=6 => 3,
                            7..=12 => 4,
                            _ => 5,
                        };
                        if count > 0 {
                            let cur = ov.selected_index.min(count - 1);
                            if cur >= cols {
                                ov.selected_index = cur - cols;
                            }
                        }
                    }
                    self.needs_redraw = true;
                }
                KeyAction::PageDown => {
                    if ov.mode == OverlayViewMode::AppGrid && ov.search_query.is_empty() {
                        let page_rows = (ov.app_grid_view_h / ov.app_grid_row_step.max(1.0))
                            .floor()
                            .max(1.0) as isize;
                        ov.move_app_grid_selection(0, page_rows, &self.apps);
                    } else if ov.select_workspace(ov.selected_ws_idx.saturating_add(1)) {
                        self.ws_anim_start = Some(Instant::now());
                    }
                    self.needs_redraw = true;
                }
                KeyAction::PageUp => {
                    if ov.mode == OverlayViewMode::AppGrid && ov.search_query.is_empty() {
                        let page_rows = (ov.app_grid_view_h / ov.app_grid_row_step.max(1.0))
                            .floor()
                            .max(1.0) as isize;
                        ov.move_app_grid_selection(0, -page_rows, &self.apps);
                    } else if ov.selected_ws_idx > 0 && ov.select_workspace(ov.selected_ws_idx - 1)
                    {
                        self.ws_anim_start = Some(Instant::now());
                    }
                    self.needs_redraw = true;
                }
                KeyAction::Home => {
                    ov.search_all_selected = false;
                    ov.selected_index = 0;
                    ov.scroll_y = 0.0;
                    self.needs_redraw = true;
                }
                KeyAction::End => {
                    ov.search_all_selected = false;
                    if ov.mode == OverlayViewMode::AppGrid && ov.search_query.is_empty() {
                        ov.select_app_grid_end(&self.apps);
                    } else {
                        ov.scroll_y = ov.max_scroll_y;
                    }
                    self.needs_redraw = true;
                }
                KeyAction::Enter => {
                    self.activate_selected_overview_item();
                }
                KeyAction::CloseSelected => {
                    let _ = self.close_selected_in_overlay();
                }
                KeyAction::SuperTap
                | KeyAction::SuperReleased
                | KeyAction::AltReleased
                | KeyAction::CtrlReleased
                | KeyAction::Undo
                | KeyAction::ScreenshotRegion
                | KeyAction::ScreenshotOcr
                | KeyAction::Grave
                | KeyAction::ShiftGrave => {}
            },
        }
    }

    fn activate_selected_overview_item(&mut self) {
        let ActiveMode::Overview(ov) = &self.active_mode else {
            return;
        };
        if !ov.search_query.trim().is_empty() {
            let (win_hits, app_hits) = ov.search_results(&self.apps);
            let win_shown = win_hits.len().min(5);
            let total = win_shown + app_hits.len();
            if total == 0 {
                return;
            }
            let sel = ov.selected_index.min(total - 1);
            if sel < win_shown {
                let target_win = ov.windows[win_hits[sel]].clone();
                let fallback_ws = target_win.display_ws_id.clone();
                self.close_overlay();
                self.pending_activate = Some((target_win.info, fallback_ws));
            } else {
                let app = app_hits[sel - win_shown].clone();
                self.activate_or_launch_app(&app, false);
            }
            return;
        }
        match ov.mode {
            OverlayViewMode::Overview => {
                let indices = ov.windows_in_workspace(ov.selected_ws_idx);
                if indices.is_empty() {
                    if let Some(ws) = ov.selected_workspace().cloned() {
                        self.close_overlay();
                        let _ = self.switch_workspace(&ws.id);
                    }
                    return;
                }
                let sel = ov.selected_index.min(indices.len() - 1);
                let target_win = ov.windows[indices[sel]].clone();
                let fallback_ws = target_win.display_ws_id.clone();
                self.close_overlay();
                self.pending_activate = Some((target_win.info, fallback_ws));
            }
            OverlayViewMode::AppGrid => {
                let in_hidden = ov.viewing_hidden_folder;
                let sel_idx = ov.selected_index;
                if in_hidden {
                    let list = ov.hidden_app_entries(&self.apps);
                    if list.is_empty() {
                        return;
                    }
                    let sel = sel_idx.min(list.len() - 1);
                    let app = list[sel].1.clone();
                    self.activate_or_launch_app(&app, false);
                } else {
                    let list = ov.visible_apps(&self.apps);
                    let has_hidden = !ov.hidden_app_entries(&self.apps).is_empty();
                    if has_hidden && sel_idx >= list.len() {
                        if let ActiveMode::Overview(ov_mut) = &mut self.active_mode {
                            ov_mut.viewing_hidden_folder = true;
                            ov_mut.selected_index = 0;
                            ov_mut.scroll_y = 0.0;
                        }
                        self.needs_redraw = true;
                        return;
                    }
                    if list.is_empty() {
                        return;
                    }
                    let sel = sel_idx.min(list.len() - 1);
                    let app = list[sel].1.clone();
                    self.activate_or_launch_app(&app, false);
                }
            }
        }
    }

    fn activate_window_info(&mut self, win: &WindowInfo, fallback_ws: &str) {
        if win.id.starts_with("wlr:") || win.id.starts_with("ext:") {
            let _ = self.focus_window(win);
        } else if win.minimized {
            let _ =
                self.wm
                    .restore_if_minimized(self.compositor_backend.as_ref(), win, fallback_ws);
        } else {
            if !win.workspace_id.is_empty() {
                let ws_list = self.compositor_backend.workspaces();
                if ws_list
                    .iter()
                    .any(|w| w.id == win.workspace_id && !w.active)
                {
                    let _ = self.compositor_backend.switch_workspace(&win.workspace_id);
                }
            }
            let _ = self.compositor_backend.focus_window(&win.id);
        }
        self.dock_dirty = true;
    }

    fn handle_pointer_click(&mut self, button: u32, pressed: bool, qh: &QueueHandle<Self>) {
        const BTN_LEFT: u32 = 272;
        const BTN_RIGHT: u32 = 273;

        if button == BTN_RIGHT && pressed {
            if matches!(
                self.active_mode,
                ActiveMode::Screenshot(_) | ActiveMode::Magnifier(_) | ActiveMode::Switcher(_)
            ) {
                if matches!(self.active_mode, ActiveMode::Magnifier(_)) {
                    self.zoom.reset();
                }
                if matches!(self.active_mode, ActiveMode::Switcher(_)) {
                    self.last_switcher_commit = Some(Instant::now());
                }
                self.close_overlay();
                return;
            }
            if let ActiveMode::Overview(ov) = &mut self.active_mode {
                let scale = self.overlay.as_ref().map(|o| o.scale_num).unwrap_or(1.0);
                let px = self.pointer_x * scale;
                let py = self.pointer_y * scale;
                match ov.hit_test(px, py) {
                    HitTarget::Dock(DockHit::App(idx)) => {
                        ov.dock.open_context_menu(idx);
                        self.needs_redraw = true;
                    }
                    HitTarget::AppTile(idx) => {
                        if let Some(app) = self.apps.apps().get(idx).cloned() {
                            let is_hidden = ov.is_app_hidden(&app.desktop_id);
                            ov.dock.close_context_menu();
                            ov.open_app_menu(app.desktop_id, is_hidden, px, py);
                            self.needs_redraw = true;
                        }
                    }
                    _ => {
                        let c1 = ov.dock.close_context_menu();
                        let c2 = ov.close_app_menu();
                        if c1 || c2 {
                            self.needs_redraw = true;
                        }
                    }
                }
            }
            return;
        }

        if button != BTN_LEFT {
            return;
        }

        let scale = self.overlay.as_ref().map(|o| o.scale_num).unwrap_or(1.0);
        let px = self.pointer_x * scale;
        let py = self.pointer_y * scale;

        match &mut self.active_mode {
            ActiveMode::None | ActiveMode::Magnifier(_) => {}
            ActiveMode::Switcher(sw) => {
                if pressed {
                    match sw.hit_test(px, py) {
                        Some(SwitcherHit::Close(idx)) => {
                            self.close_switcher_window_at(idx);
                        }
                        Some(SwitcherHit::Card(idx)) => {
                            sw.selected = idx;
                            self.commit_switcher();
                        }
                        None => {
                            self.last_switcher_commit = Some(Instant::now());
                            self.close_overlay();
                        }
                    }
                }
            }
            ActiveMode::Settings(st) => {
                if pressed {
                    match st.hit_test(px, py) {
                        Some(SettingsHit::Close) | Some(SettingsHit::Done) => {
                            self.close_overlay();
                        }
                        Some(SettingsHit::Tab(tab)) => {
                            st.set_tab(tab);
                            self.needs_redraw = true;
                        }
                        Some(SettingsHit::Language(code)) => {
                            st.selected_idx = 0;
                            self.config.language = code;
                            let _ = self.config.save();
                            crate::i18n::set_language(&self.config.language);
                            self.apps.set_lang(crate::i18n::app_lang_code());
                            st.set_status(
                                crate::i18n::tr("Язык обновлён", "Language updated"),
                                false,
                            );
                            self.dock_dirty = true;
                            self.needs_redraw = true;
                        }
                        Some(SettingsHit::Toggle(id)) => {
                            if let Some(pos) = self
                                .config
                                .toggle_items()
                                .iter()
                                .position(|(eid, _, _)| *eid == id)
                            {
                                st.selected_idx = pos + 1;
                            }
                            self.apply_toggle_setting(&id);
                        }
                        Some(SettingsHit::ShortcutRow(id)) => {
                            if let Some(pos) = self
                                .config
                                .shortcuts
                                .entries()
                                .iter()
                                .position(|(eid, _, _)| *eid == id)
                            {
                                st.selected_idx = pos;
                            }
                            st.start_recording(id);
                            self.needs_redraw = true;
                        }
                        Some(SettingsHit::WpeLaunchSteamUi) => {
                            st.open_dropdown = None;
                            match crate::wallpaper_engine::launch_steam_wpe_ui() {
                                Ok(()) => st.set_status(
                                    crate::i18n::tr(
                                        "Wallpaper Engine запущен",
                                        "Wallpaper Engine launched",
                                    ),
                                    false,
                                ),
                                Err(e) => st.set_status(e, true),
                            }
                            self.needs_redraw = true;
                        }
                        Some(SettingsHit::WpeSyncNow) => {
                            st.open_dropdown = None;
                            let res = self.sync_from_steam_wpe_now();
                            if let ActiveMode::Settings(s) = &mut self.active_mode {
                                s.refresh_wpe();
                                match res {
                                    Ok(msg) => s.set_status(msg, false),
                                    Err(e) => s.set_status(e, true),
                                }
                            }
                            self.needs_redraw = true;
                        }
                        Some(SettingsHit::WpeStop) => {
                            st.open_dropdown = None;
                            self.stop_wpe_wallpaper();
                        }
                        Some(SettingsHit::WpeToggleSteamSync) => {
                            st.open_dropdown = None;
                            self.config.wallpaper_engine.sync_steam_ui =
                                !self.config.wallpaper_engine.sync_steam_ui;
                            self.wpe_steam_config_path =
                                crate::wallpaper_engine::steam_wpe_config_path();
                            let _ = self.config.save();
                            if self.config.wallpaper_engine.sync_steam_ui {
                                self.wpe_cfg_mtime = None;
                                let _ = self.sync_from_steam_wpe_now();
                            }
                            if let ActiveMode::Settings(s) = &mut self.active_mode {
                                s.refresh_wpe();
                                s.set_status(crate::i18n::tr("Сохранено", "Saved"), false);
                            }
                            self.needs_redraw = true;
                        }
                        Some(SettingsHit::AiProviderDropdown) => {
                            st.focused_field = None;
                            st.open_dropdown =
                                if st.open_dropdown == Some(SettingsDropdown::AiProvider) {
                                    None
                                } else {
                                    Some(SettingsDropdown::AiProvider)
                                };
                            self.needs_redraw = true;
                        }
                        Some(SettingsHit::AiSelectProvider(id)) => {
                            st.open_dropdown = None;
                            let prev_model = self.config.ai.model.clone();
                            self.config.ai.provider = id.clone();
                            if is_known_default_model(&prev_model) {
                                self.config.ai.model = provider_default_model(&id).to_string();
                            }
                            let _ = self.config.save();
                            st.set_status(
                                format!("{}: {id}", crate::i18n::tr("Провайдер", "Provider")),
                                false,
                            );
                            self.needs_redraw = true;
                        }
                        Some(SettingsHit::AiTextField(field)) => {
                            st.open_dropdown = None;
                            st.focused_field = Some(field);
                            st.field_all_selected = false;
                            st.caret_visible = true;
                            self.last_caret_toggle = Instant::now();
                            self.needs_redraw = true;
                        }
                        Some(SettingsHit::AiToggleApiKeyVisibility) => {
                            st.api_key_visible = !st.api_key_visible;
                            self.needs_redraw = true;
                        }
                        Some(SettingsHit::AiToggle(id)) => {
                            st.open_dropdown = None;
                            st.focused_field = None;
                            match id.as_str() {
                                "computer_use_enabled" => {
                                    self.config.ai.computer_use_enabled =
                                        !self.config.ai.computer_use_enabled;
                                }
                                "restore_cursor" => {
                                    self.config.ai.restore_cursor = !self.config.ai.restore_cursor;
                                }
                                "hud_text_enabled" => {
                                    self.config.ai.hud_text_enabled =
                                        !self.config.ai.hud_text_enabled;
                                    self.ai_overlay_dirty = true;
                                }
                                "voice_enabled" => {
                                    self.config.ai.voice_enabled = !self.config.ai.voice_enabled;
                                    if self.config.ai.voice_enabled {
                                        self.ai.start_voice(self.config.ai.clone());
                                    } else {
                                        self.ai.stop_voice();
                                    }
                                    self.ai_overlay_dirty = true;
                                }
                                "wake_word_enabled" => {
                                    self.config.ai.wake_word_enabled =
                                        !self.config.ai.wake_word_enabled;
                                }
                                "allow_shell_tool" => {
                                    self.config.ai.allow_shell_tool =
                                        !self.config.ai.allow_shell_tool;
                                }
                                _ => {}
                            }
                            let _ = self.config.save();
                            st.set_status(crate::i18n::tr("Сохранено", "Saved"), false);
                            self.needs_redraw = true;
                        }
                        Some(SettingsHit::AiOpenPrompt) => {
                            self.close_overlay();
                            self.ai.hud.prompt_open = true;
                            self.ai.hud.caret_visible = true;
                            self.ai_overlay_dirty = true;
                        }
                        Some(SettingsHit::AiInstallGigaAm) => {
                            std::thread::spawn(|| {
                                let _ = crate::ai::voice::install_gigaam_v4();
                            });
                            st.set_status(
                                crate::i18n::tr(
                                    "Установка GigaAM v4 запущена в фоне…",
                                    "Installing GigaAM v4 in background…",
                                ),
                                false,
                            );
                            self.needs_redraw = true;
                        }
                        Some(SettingsHit::AiClearScreen) => {
                            self.ai.hud.clear_visuals();
                            self.ai_overlay_dirty = true;
                            st.set_status(crate::i18n::tr("Экран очищен", "Cleared"), false);
                            self.needs_redraw = true;
                        }
                        Some(SettingsHit::ResetDefaults) => match st.tab {
                            SettingsTab::General => self.reset_general_to_default(),
                            SettingsTab::Shortcuts => self.reset_shortcuts_to_default(),
                            SettingsTab::Wallpapers => {
                                self.config.wallpaper_engine =
                                    crate::config::WallpaperEngineConfig::default();
                                let _ = self.config.save();
                                let _ = crate::wallpaper_engine::stop_wallpaper();
                                self.wpe_cfg_mtime = None;
                                self.wallpaper_cache.set_wpe_bg(None);
                                self.reusable_overview_bg = None;
                                st.refresh_wpe();
                                st.set_status(
                                    crate::i18n::tr("Сброшено по умолчанию", "Reset to defaults"),
                                    false,
                                );
                                self.needs_redraw = true;
                            }
                            SettingsTab::Assistant => {
                                self.ai.stop_agent();
                                self.ai.stop_voice();
                                self.config.ai = crate::config::AiConfig::default();
                                st.open_dropdown = None;
                                st.focused_field = None;
                                st.field_all_selected = false;
                                let _ = self.config.save();
                                st.set_status(
                                    crate::i18n::tr("Сброшено по умолчанию", "Reset to defaults"),
                                    false,
                                );
                                self.needs_redraw = true;
                            }
                        },
                        None => {
                            if st.open_dropdown.is_some() {
                                st.open_dropdown = None;
                                self.needs_redraw = true;
                            } else if st.focused_field.is_some() {
                                st.focused_field = None;
                                st.field_all_selected = false;
                                let _ = self.config.save();
                                self.needs_redraw = true;
                            } else {
                                let inside =
                                    st.panel_rect.map(|r| r.contains(px, py)).unwrap_or(false);
                                if !inside {
                                    self.close_overlay();
                                } else if st.cancel_recording() {
                                    self.needs_redraw = true;
                                }
                            }
                        }
                    }
                }
            }
            ActiveMode::Screenshot(ss) => {
                let (fw, fh) = (ss.frozen.width(), ss.frozen.height());
                let (ov_w, ov_h) = self
                    .overlay
                    .as_ref()
                    .map(|o| o.physical_size())
                    .unwrap_or((fw, fh));

                if pressed {
                    if let Some(hit) = ss.hit_test_toolbar(px, py) {
                        match hit {
                            ToolbarHit::DragHandle => {
                                ss.begin_toolbar_drag(px, py);
                                self.set_cursor_shape(wp_cursor_shape_device_v1::Shape::Grabbing);
                                self.needs_redraw = true;
                                return;
                            }
                            ToolbarHit::Tool(t) => {
                                ss.tool = t;
                                ss.start = None;
                                ss.current = None;
                                ss.dragging = false;
                            }
                            ToolbarHit::Color(idx) => {
                                ss.color_idx = idx;
                            }
                            ToolbarHit::Undo => ss.undo(),
                            ToolbarHit::Clear => ss.clear_annotations(),
                        }
                        self.needs_redraw = true;
                        return;
                    }
                    if ss.is_over_toolbar(px, py) {
                        ss.begin_toolbar_drag(px, py);
                        self.set_cursor_shape(wp_cursor_shape_device_v1::Shape::Grabbing);
                        self.needs_redraw = true;
                        return;
                    }
                    match ss.tool {
                        ScreenshotTool::Select | ScreenshotTool::Ocr => {
                            ss.dragging = true;
                            ss.start = Some((px, py));
                            ss.current = Some((px, py));
                            self.needs_redraw = true;
                        }
                        ScreenshotTool::Pen
                        | ScreenshotTool::Arrow
                        | ScreenshotTool::Rect
                        | ScreenshotTool::Highlighter => {
                            ss.begin_draw(px, py, ov_w, ov_h);
                            self.needs_redraw = true;
                        }
                    }
                } else if ss.dragging_toolbar {
                    ss.finish_toolbar_drag();
                    self.set_cursor_shape(wp_cursor_shape_device_v1::Shape::Grab);
                    self.needs_redraw = true;
                } else if ss.dragging {
                    match ss.tool {
                        ScreenshotTool::Select | ScreenshotTool::Ocr => {
                            let is_ocr = ss.tool == ScreenshotTool::Ocr;
                            ss.dragging = false;
                            ss.current = Some((px, py));
                            if let Some((sx, sy, sw, sh)) = ss.selection_rect_px(ov_w, ov_h) {
                                if sw >= 4 && sh >= 4 {
                                    let rx = ((sx as f32) * fw as f32 / ov_w.max(1) as f32).round()
                                        as i32;
                                    let ry = ((sy as f32) * fh as f32 / ov_h.max(1) as f32).round()
                                        as i32;
                                    let rw = ((sw as f32) * fw as f32 / ov_w.max(1) as f32)
                                        .round()
                                        .max(1.0)
                                        as u32;
                                    let rh = ((sh as f32) * fh as f32 / ov_h.max(1) as f32)
                                        .round()
                                        .max(1.0)
                                        as u32;
                                    if is_ocr {
                                        if let Some(cropped) =
                                            crop_pixmap(&ss.frozen, rx, ry, rw, rh)
                                        {
                                            self.close_overlay();
                                            if let Some(c) = &self.conn {
                                                let _ = c.flush();
                                            }
                                            let _ = self.run_ocr_on_pixmap(&cropped, qh);
                                            return;
                                        }
                                    } else {
                                        let annotated = ss.composite_annotated();
                                        if let Some(cropped) =
                                            crop_pixmap(&annotated, rx, ry, rw, rh)
                                        {
                                            self.close_overlay();
                                            let _ = self.save_and_copy_screenshot(&cropped, qh);
                                            return;
                                        }
                                    }
                                    self.close_overlay();
                                    return;
                                }
                            }
                            ss.start = None;
                            ss.current = None;
                            self.needs_redraw = true;
                        }
                        ScreenshotTool::Pen
                        | ScreenshotTool::Arrow
                        | ScreenshotTool::Rect
                        | ScreenshotTool::Highlighter => {
                            ss.finish_draw();
                            self.needs_redraw = true;
                        }
                    }
                }
            }
            ActiveMode::Overview(ov) => {
                if !pressed {
                    if let Some((from_idx, to_idx, was_active)) = ov.dock.finish_drag() {
                        if was_active {
                            let items = ov.dock.items.clone();
                            let pinned_n = ov.dock.pinned_count();
                            let wins: Vec<WindowInfo> =
                                ov.windows.iter().map(|w| w.info.clone()).collect();
                            self.commit_dock_reorder(&items, from_idx, to_idx, pinned_n);
                            if let ActiveMode::Overview(ov) = &mut self.active_mode {
                                ov.dock.rebuild(&self.config.pinned_apps, &wins, &self.apps);
                            }
                            self.dock_dirty = true;
                            self.needs_redraw = true;
                        } else if let Some(item) = ov.dock.items.get(from_idx).cloned() {
                            self.close_overlay();
                            self.activate_dock_item(
                                &item.key,
                                item.desktop_id.as_deref(),
                                &item.window_ids,
                                false,
                            );
                        }
                        return;
                    }
                    if let Some(drag) = ov.drag_window.take() {
                        if drag.active {
                            if let Some(target_ws_idx) = ov.hit_test_workspace(px, py) {
                                if let (Some(win), Some(target_ws)) = (
                                    ov.windows.get(drag.win_idx).cloned(),
                                    ov.workspaces.get(target_ws_idx).cloned(),
                                ) {
                                    if target_ws.id != win.display_ws_id {
                                        if win.info.minimized {
                                            self.wm.record_minimized_origin(
                                                win.info.id.clone(),
                                                target_ws.id.clone(),
                                            );
                                        } else {
                                            let _ =
                                                self.compositor_backend.move_window_to_workspace(
                                                    &win.info.id,
                                                    &target_ws.id,
                                                    true,
                                                );
                                        }
                                        ov.move_window_local(drag.win_idx, target_ws_idx);
                                    }
                                }
                            }
                            self.needs_redraw = true;
                        } else if let Some(win) = ov.windows.get(drag.win_idx).cloned() {
                            let fallback_ws = win.display_ws_id.clone();
                            self.close_overlay();
                            self.pending_activate = Some((win.info, fallback_ws));
                        }
                    }
                    return;
                }
                let target = ov.hit_test(px, py);
                if !matches!(
                    target,
                    HitTarget::AppMenuPin(_)
                        | HitTarget::AppMenuNewWindow(_)
                        | HitTarget::AppMenuToggleHide(_)
                ) {
                    ov.close_app_menu();
                }
                match target {
                    HitTarget::HiddenFolder => {
                        ov.viewing_hidden_folder = true;
                        ov.selected_index = 0;
                        ov.scroll_y = 0.0;
                        self.needs_redraw = true;
                    }
                    HitTarget::HiddenBack => {
                        ov.viewing_hidden_folder = false;
                        ov.selected_index = 0;
                        ov.scroll_y = 0.0;
                        self.needs_redraw = true;
                    }
                    HitTarget::AppMenuPin(did) => {
                        self.config.toggle_pin(&did);
                        ov.close_app_menu();
                        let wins: Vec<WindowInfo> =
                            ov.windows.iter().map(|w| w.info.clone()).collect();
                        ov.dock.rebuild(&self.config.pinned_apps, &wins, &self.apps);
                        self.dock_dirty = true;
                        self.needs_redraw = true;
                    }
                    HitTarget::AppMenuNewWindow(did) => {
                        if let Some(app) = self.apps.find_by_id(&did).cloned() {
                            self.activate_or_launch_app(&app, true);
                        }
                    }
                    HitTarget::AppMenuToggleHide(did) => {
                        self.config.toggle_hidden(&did);
                        ov.hidden_apps = self.config.hidden_apps.clone();
                        ov.close_app_menu();
                        ov.selected_index = 0;
                        self.needs_redraw = true;
                    }
                    HitTarget::WindowCard(idx) => {
                        ov.drag_window = Some(DraggedWindow {
                            win_idx: idx,
                            start_x: px,
                            start_y: py,
                            cur_x: px,
                            cur_y: py,
                            active: false,
                        });
                    }
                    HitTarget::WindowClose(idx) => {
                        if let Some(win) = ov.windows.get(idx).map(|w| w.info.clone()) {
                            ov.remove_window_by_id(&win.id);
                            self.needs_redraw = true;
                            let _ = self.close_window(&win);
                        }
                    }
                    HitTarget::WorkspaceThumb(ws_idx) | HitTarget::WorkspaceCard(ws_idx) => {
                        if ws_idx == ov.selected_ws_idx {
                            if let Some(ws) = ov.workspaces.get(ws_idx).cloned() {
                                self.close_overlay();
                                let _ = self.switch_workspace(&ws.id);
                            }
                        } else if ov.select_workspace(ws_idx) {
                            self.ws_anim_start = Some(Instant::now());
                            self.needs_redraw = true;
                        }
                    }
                    HitTarget::AppTile(idx) => {
                        if let Some(app) = self.apps.apps().get(idx).cloned() {
                            self.activate_or_launch_app(&app, false);
                        }
                    }
                    HitTarget::SearchWindowRow(rank) => {
                        let (win_hits, _) = ov.search_results(&self.apps);
                        if let Some(&widx) = win_hits.get(rank) {
                            let win = ov.windows[widx].clone();
                            let fallback_ws = win.display_ws_id.clone();
                            self.close_overlay();
                            self.pending_activate = Some((win.info, fallback_ws));
                        }
                    }
                    HitTarget::SearchAppRow(rank) => {
                        let (_, app_hits) = ov.search_results(&self.apps);
                        if let Some(app) = app_hits.get(rank).cloned() {
                            let owned = app.clone();
                            self.activate_or_launch_app(&owned, false);
                        }
                    }
                    HitTarget::SearchClear => {
                        ov.search_query.clear();
                        ov.search_all_selected = false;
                        ov.selected_index = 0;
                        self.needs_redraw = true;
                    }
                    HitTarget::SearchBar => {}
                    HitTarget::Dock(dhit) => match dhit {
                        DockHit::App(idx) => {
                            ov.dock.begin_drag(idx, px);
                        }
                        DockHit::AppsLauncher => {
                            ov.dock.close_context_menu();
                            if ov.mode == OverlayViewMode::AppGrid && ov.opened_directly_to_apps {
                                self.close_overlay();
                            } else {
                                ov.mode = match ov.mode {
                                    OverlayViewMode::Overview => OverlayViewMode::AppGrid,
                                    OverlayViewMode::AppGrid => OverlayViewMode::Overview,
                                };
                                ov.viewing_hidden_folder = false;
                                ov.search_query.clear();
                                ov.selected_index = 0;
                                ov.scroll_y = 0.0;
                                self.needs_redraw = true;
                            }
                        }
                        DockHit::Settings => {
                            self.pending_open_settings = true;
                        }
                        DockHit::MenuPin(idx) => {
                            if let Some(item) = ov.dock.items.get(idx).cloned() {
                                let pin_key = item.desktop_id.unwrap_or(item.key);
                                self.config.toggle_pin(&pin_key);
                            }
                            ov.dock.close_context_menu();
                            let wins: Vec<WindowInfo> =
                                ov.windows.iter().map(|w| w.info.clone()).collect();
                            ov.dock.rebuild(&self.config.pinned_apps, &wins, &self.apps);
                            self.dock_dirty = true;
                            self.needs_redraw = true;
                        }
                        DockHit::MenuNewWindow(idx) => {
                            if let Some(item) = ov.dock.items.get(idx).cloned() {
                                if let Some(did) = item.desktop_id {
                                    self.close_overlay();
                                    self.launch_desktop_id(&did);
                                }
                            }
                        }
                        DockHit::MenuClose(idx) => {
                            if let Some(item) = ov.dock.items.get(idx).cloned() {
                                for wid in &item.window_ids {
                                    ov.remove_window_by_id(wid);
                                    let _ = self.compositor_backend.close_window(wid);
                                }
                            }
                            ov.dock.close_context_menu();
                            let wins: Vec<WindowInfo> =
                                ov.windows.iter().map(|w| w.info.clone()).collect();
                            ov.dock.rebuild(&self.config.pinned_apps, &wins, &self.apps);
                            self.dock_dirty = true;
                            self.needs_redraw = true;
                        }
                    },
                    HitTarget::Background => {
                        let c1 = ov.dock.close_context_menu();
                        let c2 = ov.close_app_menu();
                        if c1 || c2 {
                            self.needs_redraw = true;
                        } else if ov.viewing_hidden_folder {
                            ov.viewing_hidden_folder = false;
                            ov.selected_index = 0;
                            ov.scroll_y = 0.0;
                            self.needs_redraw = true;
                        } else {
                            self.close_overlay();
                        }
                    }
                }
            }
        }
    }

    fn render_if_needed(&mut self, qh: &QueueHandle<Self>) {
        if !self.needs_redraw {
            return;
        }
        let Some(shm) = self.shm.clone() else {
            return;
        };
        let Some(ov) = self.overlay.as_mut() else {
            return;
        };
        if !ov.configured || ov.closed_by_compositor {
            return;
        }

        // Update animations (overview open + workspace carousel slide + switcher pop-in)
        match &mut self.active_mode {
            ActiveMode::Overview(state) => {
                if let Some(start) = self.anim_start {
                    let dur = self.config.animation_ms.max(1) as f32;
                    let t = (start.elapsed().as_secs_f32() * 1000.0) / dur;
                    state.anim_progress = t.clamp(0.0, 1.0);
                    if t >= 1.0 {
                        self.anim_start = None;
                    }
                } else {
                    state.anim_progress = 1.0;
                }
                if let Some(ws_start) = self.ws_anim_start {
                    let dur = 135.0f32;
                    let t = (ws_start.elapsed().as_secs_f32() * 1000.0) / dur;
                    let e = ease_out_quint(t.clamp(0.0, 1.0));
                    state.carousel_pos =
                        state.carousel_from + (state.carousel_target - state.carousel_from) * e;
                    if t >= 1.0 {
                        state.carousel_pos = state.carousel_target;
                        self.ws_anim_start = None;
                    }
                } else {
                    state.carousel_pos = state.carousel_target;
                }
            }
            ActiveMode::Switcher(sw) => {
                if let Some(start) = self.anim_start {
                    let t = (start.elapsed().as_secs_f32() * 1000.0) / 90.0;
                    sw.anim_progress = t.clamp(0.0, 1.0);
                    if t >= 1.0 {
                        self.anim_start = None;
                    }
                } else {
                    sw.anim_progress = 1.0;
                }
            }
            ActiveMode::Settings(st) => {
                if let Some(start) = self.anim_start {
                    let t = (start.elapsed().as_secs_f32() * 1000.0) / 90.0;
                    st.anim_progress = t.clamp(0.0, 1.0);
                    if t >= 1.0 {
                        self.anim_start = None;
                    }
                } else {
                    st.anim_progress = 1.0;
                }
            }
            _ => {}
        }

        let (pw, ph) = ov.physical_size();
        let buf_scale = ov.scale_num;
        let density = Self::compute_ui_density(ov.logical_h, self.config.ui_scale);
        let ui_scale = buf_scale * density;
        let Some(mut pixmap) = ov.take_scratch(pw, ph) else {
            return;
        };

        match &mut self.active_mode {
            ActiveMode::None => {
                ov.scratch = Some(pixmap);
                return;
            }
            ActiveMode::Overview(state) => {
                state.render(
                    &mut pixmap,
                    ui_scale,
                    &mut self.text,
                    &mut self.icons,
                    &self.apps,
                );
            }
            ActiveMode::Switcher(state) => {
                state.render(&mut pixmap, ui_scale, &mut self.text, &mut self.icons);
            }
            ActiveMode::Settings(state) => {
                state.render(&mut pixmap, ui_scale, &mut self.text, &self.config);
            }
            ActiveMode::Screenshot(state) => {
                state.render(&mut pixmap, ui_scale, &mut self.text);
            }
            ActiveMode::Magnifier(state) => {
                render_magnifier(&mut pixmap, state);
            }
        }

        let ok = ov.commit_pixmap(
            &shm,
            qh,
            &pixmap,
            BufferSlot::Overlay,
            Some(CallbackKind::OverlayFrame),
        );
        ov.scratch = Some(pixmap);
        if !ok {
            return;
        }
        self.needs_redraw = false;
    }

    fn handle_ipc(
        &mut self,
        cmd: IpcCommand,
        qh: &QueueHandle<Self>,
        eq: &mut EventQueue<Self>,
    ) -> IpcResponse {
        match cmd {
            IpcCommand::SuperTap => match self.handle_super_tap(qh, eq) {
                Ok(mode) => IpcResponse::ok_data(json!({ "mode": mode })),
                Err(e) => IpcResponse::err(e),
            },
            IpcCommand::OpenOverview => {
                match self.open_overview_or_apps(OverlayViewMode::Overview, qh, eq) {
                    Ok(()) => IpcResponse::ok_data(json!({ "mode": self.mode_name() })),
                    Err(e) => IpcResponse::err(e),
                }
            }
            IpcCommand::OverviewWorkspace { index } => {
                if !matches!(self.active_mode, ActiveMode::Overview(_)) {
                    if let Err(e) = self.open_overview_or_apps(OverlayViewMode::Overview, qh, eq) {
                        return IpcResponse::err(e);
                    }
                }
                if let ActiveMode::Overview(ov) = &mut self.active_mode {
                    ov.mode = OverlayViewMode::Overview;
                    ov.search_query.clear();
                    ov.select_workspace(index);
                    ov.carousel_pos = ov.carousel_target;
                    ov.carousel_from = ov.carousel_target;
                    ov.anim_progress = 1.0;
                    self.anim_start = None;
                    self.ws_anim_start = None;
                    self.needs_redraw = true;
                }
                IpcResponse::ok_data(json!({ "mode": self.mode_name(), "workspace_idx": index }))
            }
            IpcCommand::Window { action } => {
                if matches!(action, WindowAction::Close) {
                    if let Some(res) = self.close_selected_in_overlay() {
                        return IpcResponse::ok_data(json!({ "result": res }));
                    }
                }
                if matches!(action, WindowAction::SnapAtCursor) {
                    if matches!(self.active_mode, ActiveMode::Switcher(_)) {
                        self.handle_switcher_click();
                        return IpcResponse::ok_data(json!({ "result": "switcher-click" }));
                    }
                    if self
                        .last_switcher_commit
                        .map(|t| t.elapsed() < Duration::from_millis(400))
                        .unwrap_or(false)
                    {
                        return IpcResponse::ok_data(json!({ "result": "switcher-suppressed" }));
                    }
                }
                let res = self.wm.perform(self.compositor_backend.as_ref(), action);
                self.dock_dirty = true;
                match res {
                    Ok(result) => IpcResponse::ok_data(json!({ "result": result })),
                    Err(e) => IpcResponse::err(e),
                }
            }
            IpcCommand::DragUpdate { x, y } => {
                if matches!(self.active_mode, ActiveMode::Switcher(_))
                    || self
                        .last_switcher_commit
                        .map(|t| t.elapsed() < Duration::from_millis(400))
                        .unwrap_or(false)
                {
                    return IpcResponse::ok_data(json!({ "zone": serde_json::Value::Null }));
                }
                if !self.dock_drag_suppressed {
                    self.dock_drag_suppressed = true;
                    self.dock_hide_at = None;
                    self.dock_state.close_context_menu();
                    if self.config.dock_autohide {
                        self.dock_anim_start = None;
                        self.dock_progress = 0.0;
                        self.dock_target = 0.0;
                    }
                    self.render_dock(qh);
                }
                if let Some(win) = self.compositor_backend.active_window() {
                    if win.floating && !win.fullscreen && !win.minimized {
                        let wa = work_area_for_window(self.compositor_backend.as_ref(), &win);
                        let zone = detect_edge_snap_zone(x, y, wa, 20, 96);
                        if zone != self.external_drag_zone {
                            self.external_drag_zone = zone;
                            match zone {
                                Some(z) => self.show_or_update_snap_preview(qh, eq, z, wa),
                                None => self.hide_snap_preview(),
                            }
                            if let Some(c) = &self.conn {
                                let _ = c.flush();
                            }
                        }
                    }
                }
                IpcResponse::ok_data(json!({ "zone": self.external_drag_zone.map(|z| z.label()) }))
            }
            IpcCommand::DragEnd => {
                if matches!(self.active_mode, ActiveMode::Switcher(_))
                    || self
                        .last_switcher_commit
                        .map(|t| t.elapsed() < Duration::from_millis(400))
                        .unwrap_or(false)
                {
                    return IpcResponse::ok_data(json!({ "result": "switcher-suppressed" }));
                }
                if self.dock_drag_suppressed {
                    self.dock_drag_suppressed = false;
                    self.dock_needs_render = true;
                }
                let zone = self.external_drag_zone.take();
                self.hide_snap_preview();
                if let Some(c) = &self.conn {
                    let _ = c.flush();
                }
                let mut result = "none".to_string();
                if let Some(win) = self.compositor_backend.active_window() {
                    if win.floating && !win.fullscreen && !win.minimized {
                        let target = zone.or_else(|| {
                            let (cx, cy) = self.compositor_backend.cursor_pos()?;
                            let wa = work_area_for_window(self.compositor_backend.as_ref(), &win);
                            detect_edge_snap_zone(cx, cy, wa, 20, 96)
                        });
                        if let Some(z) = target {
                            if let Ok(lbl) = self.wm.snap_window_to_zone(
                                self.compositor_backend.as_ref(),
                                &win,
                                z,
                            ) {
                                result = lbl;
                            }
                        }
                    }
                }
                self.dock_dirty = true;
                IpcResponse::ok_data(json!({ "result": result }))
            }
            IpcCommand::OpenApps => {
                match self.open_overview_or_apps(OverlayViewMode::AppGrid, qh, eq) {
                    Ok(()) => IpcResponse::ok_data(json!({ "mode": self.mode_name() })),
                    Err(e) => IpcResponse::err(e),
                }
            }
            IpcCommand::OpenSettings { tab } => match self.open_settings(tab.as_deref(), qh, eq) {
                Ok(()) => IpcResponse::ok_data(json!({ "mode": self.mode_name() })),
                Err(e) => IpcResponse::err(e),
            },
            IpcCommand::Switcher {
                reverse,
                hold,
                same_app,
            } => match self.open_switcher(reverse, hold, same_app, qh, eq) {
                Ok(()) => IpcResponse::ok_data(json!({ "mode": self.mode_name() })),
                Err(e) => IpcResponse::err(e),
            },
            IpcCommand::SwitcherClick => {
                let handled = self.handle_switcher_click();
                IpcResponse::ok_data(json!({ "handled": handled, "mode": self.mode_name() }))
            }
            IpcCommand::Close => {
                self.close_overlay();
                IpcResponse::ok_data(json!({ "mode": "idle" }))
            }
            IpcCommand::Search { query } => {
                if !matches!(self.active_mode, ActiveMode::Overview(_)) {
                    if let Err(e) = self.open_overview_or_apps(OverlayViewMode::Overview, qh, eq) {
                        return IpcResponse::err(e);
                    }
                }
                if let ActiveMode::Overview(ov) = &mut self.active_mode {
                    ov.search_query = query;
                    ov.selected_index = 0;
                    ov.anim_progress = 1.0;
                    self.anim_start = None;
                    self.needs_redraw = true;
                }
                IpcResponse::ok_data(json!({ "mode": self.mode_name() }))
            }
            IpcCommand::ZoomIn => {
                if self.compositor_backend.name() == "hyprland" {
                    self.zoom.sync_from(self.compositor_backend.as_ref());
                }
                let next = self.zoom.next_in();
                match self.apply_zoom(next, qh, eq) {
                    Ok(native) => IpcResponse::ok_data(json!({ "zoom": next, "native": native })),
                    Err(e) => IpcResponse::err(e),
                }
            }
            IpcCommand::ZoomOut => {
                if self.compositor_backend.name() == "hyprland" {
                    self.zoom.sync_from(self.compositor_backend.as_ref());
                }
                let next = self.zoom.next_out();
                match self.apply_zoom(next, qh, eq) {
                    Ok(native) => IpcResponse::ok_data(json!({ "zoom": next, "native": native })),
                    Err(e) => IpcResponse::err(e),
                }
            }
            IpcCommand::ZoomReset => {
                let next = self.zoom.reset();
                match self.apply_zoom(next, qh, eq) {
                    Ok(native) => IpcResponse::ok_data(json!({ "zoom": next, "native": native })),
                    Err(e) => IpcResponse::err(e),
                }
            }
            IpcCommand::ScreenshotRegion => {
                match self.open_screenshot_with_tool(ScreenshotTool::Select, qh, eq) {
                    Ok(()) => IpcResponse::ok_data(json!({ "mode": "screenshot" })),
                    Err(e) => IpcResponse::err(e),
                }
            }
            IpcCommand::ScreenshotOcr => {
                match self.open_screenshot_with_tool(ScreenshotTool::Ocr, qh, eq) {
                    Ok(()) => IpcResponse::ok_data(json!({ "mode": "screenshot-ocr" })),
                    Err(e) => IpcResponse::err(e),
                }
            }
            IpcCommand::OcrFull => {
                let was_open = !matches!(self.active_mode, ActiveMode::None);
                if was_open {
                    self.close_overlay();
                }
                self.hide_snap_preview();
                let _ = eq.roundtrip(self);
                let Some(pm) = self.capture_active_output(qh, eq, 650) else {
                    return IpcResponse::err("failed to capture output");
                };
                match self.run_ocr_on_pixmap(&pm, qh) {
                    Ok((text, clip)) => IpcResponse::ok_data(json!({
                        "text": text,
                        "clipboard": clip
                    })),
                    Err(e) => IpcResponse::err(e),
                }
            }
            IpcCommand::ScreenshotFull => {
                let was_open = !matches!(self.active_mode, ActiveMode::None);
                if was_open {
                    self.close_overlay();
                    let _ = eq.roundtrip(self);
                }
                let Some(pm) = self.capture_active_output(qh, eq, 650) else {
                    return IpcResponse::err("failed to capture output");
                };
                match self.save_and_copy_screenshot(&pm, qh) {
                    Ok((path, bytes, clip)) => IpcResponse::ok_data(json!({
                        "path": path,
                        "bytes": bytes,
                        "clipboard": clip
                    })),
                    Err(e) => IpcResponse::err(e),
                }
            }
            IpcCommand::WallpaperReload => {
                let fresh = Config::load();
                self.config.wallpaper_engine = fresh.wallpaper_engine;
                let hint = if self.config.wallpaper_engine.enabled
                    && !self.config.wallpaper_engine.bg.is_empty()
                {
                    Some(self.config.wallpaper_engine.bg.clone())
                } else {
                    None
                };
                self.wallpaper_cache.set_wpe_bg(hint);
                self.wallpaper_cache.invalidate();
                self.reusable_overview_bg = None;
                self.apply_wpe_config_now();
                IpcResponse::ok_msg("wallpaper reloaded")
            }
            IpcCommand::AiToggle => {
                self.toggle_ai_prompt();
                self.sync_ai_surfaces(qh, eq);
                IpcResponse::ok_data(json!({ "prompt_open": self.ai.hud.prompt_open }))
            }
            IpcCommand::AiAsk { prompt } => {
                self.ai.hud.prompt_open = false;
                self.ai.start_task(self.config.ai.clone(), prompt);
                self.ai_overlay_dirty = true;
                self.sync_ai_surfaces(qh, eq);
                IpcResponse::ok_data(json!({ "busy": self.ai.hud.busy }))
            }
            IpcCommand::AiStop => {
                self.ai.stop_agent();
                self.ai_overlay_dirty = true;
                self.sync_ai_surfaces(qh, eq);
                IpcResponse::ok_msg("ai stopped")
            }
            IpcCommand::AiClear => {
                self.ai.hud.clear_visuals();
                self.ai_overlay_dirty = true;
                self.sync_ai_surfaces(qh, eq);
                IpcResponse::ok_msg("ai overlay cleared")
            }
            IpcCommand::AiListen { mode } => {
                match mode.to_ascii_lowercase().as_str() {
                    "on" | "start" => self.ai.start_voice(self.config.ai.clone()),
                    "off" | "stop" => self.ai.stop_voice(),
                    _ => {
                        if self.ai.is_voice_running() {
                            self.ai.stop_voice();
                        } else {
                            self.ai.start_voice(self.config.ai.clone());
                        }
                    }
                }
                self.ai_overlay_dirty = true;
                self.sync_ai_surfaces(qh, eq);
                IpcResponse::ok_data(json!({ "listening": self.ai.is_voice_running() }))
            }
            IpcCommand::AiAnnotate { json } => {
                match crate::ai::annotations::parse_annotations_json(&json) {
                    Ok(items) => {
                        let count = items.len();
                        self.ai.hud.annotations.extend(items);
                        self.ai_overlay_dirty = true;
                        self.sync_ai_surfaces(qh, eq);
                        IpcResponse::ok_data(
                            json!({ "added": count, "total": self.ai.hud.annotations.len() }),
                        )
                    }
                    Err(e) => IpcResponse::err(e),
                }
            }
            IpcCommand::AiStatus => {
                let virtual_input = match (self.vp_mgr.is_some(), self.vk_mgr.is_some()) {
                    (true, true) => "wlr-virtual-input",
                    (true, false) => "wlr-virtual-pointer",
                    (false, true) => "zwp-virtual-keyboard",
                    (false, false) => self.virtual_input.backend_name(),
                };
                IpcResponse::ok_data(json!({
                    "provider": self.config.ai.provider,
                    "model": self.config.ai.model,
                    "busy": self.ai.hud.busy,
                    "prompt_open": self.ai.hud.prompt_open,
                    "listening": self.ai.is_voice_running(),
                    "annotations": self.ai.hud.annotations.len(),
                    "virtual_input": virtual_input,
                    "gigaam_installed": crate::ai::voice::is_gigaam_installed(),
                }))
            }
            IpcCommand::Status => {
                let win_count = self.current_windows().len();
                IpcResponse::ok_data(json!({
                    "compositor": self.compositor_backend.name(),
                    "mode": self.mode_name(),
                    "zoom": self.compositor_backend.get_zoom().unwrap_or_else(|| self.zoom.current()),
                    "windows": win_count,
                    "apps": self.apps.apps().len(),
                    "pid": std::process::id(),
                    "protocols": {
                        "layer_shell": self.layer_shell.is_some(),
                        "ext_image_copy_capture": self.ext_copy_mgr.is_some() && self.ext_out_src_mgr.is_some(),
                        "ext_toplevel_capture": self.ext_copy_mgr.is_some() && self.ext_top_src_mgr.is_some(),
                        "wlr_screencopy": self.wlr_screencopy_mgr.is_some(),
                        "ext_data_control": self.ext_data_mgr.is_some(),
                        "wlr_data_control": self.wlr_data_mgr.is_some(),
                        "ext_foreign_toplevel_list": self.ext_toplevel_list.is_some(),
                        "wlr_foreign_toplevel": self.wlr_toplevel_mgr.is_some(),
                        "ext_workspace": self.ext_workspace_mgr.is_some(),
                        "virtual_pointer": self.vp_mgr.is_some(),
                        "virtual_keyboard": self.vk_mgr.is_some(),
                    }
                }))
            }
            IpcCommand::Quit => {
                self.close_overlay();
                self.quit_requested = true;
                IpcResponse::ok_msg("shutting down")
            }
        }
    }
}

fn render_magnifier(pixmap: &mut Pixmap, mag: &MagnifierState) {
    let w = pixmap.width() as f32;
    let h = pixmap.height() as f32;
    let fw = mag.frozen.width() as f32;
    let fh = mag.frozen.height() as f32;
    let z = mag.factor as f32;
    let nx = (mag.pointer_x / w.max(1.0)).clamp(0.0, 1.0);
    let ny = (mag.pointer_y / h.max(1.0)).clamp(0.0, 1.0);
    let sx = (w / fw.max(1.0)) * z;
    let sy = (h / fh.max(1.0)) * z;
    // Smooth proportional camera panning across the entire output (KDE/macOS style).
    let tx = -nx * (fw * sx - w).max(0.0);
    let ty = -ny * (fh * sy - h).max(0.0);
    fill_rect(pixmap, 0.0, 0.0, w, h, Color::BLACK);
    let paint = PixmapPaint {
        quality: FilterQuality::Bilinear,
        ..PixmapPaint::default()
    };
    pixmap.draw_pixmap(
        0,
        0,
        mag.frozen.as_ref(),
        &paint,
        Transform::from_scale(sx, sy).post_translate(tx, ty),
        None,
    );
}

pub fn run_daemon(config: Config) -> Result<(), String> {
    let (listener, sock_path) = bind_listener()?;
    let conn = Connection::connect_to_env()
        .map_err(|e| format!("failed to connect to Wayland display: {e}"))?;
    let display = conn.display();
    let mut eq: EventQueue<AppState> = conn.new_event_queue();
    let qh = eq.handle();

    let mut state = AppState::new(config);
    crate::ui::theme::refresh_system_theme(state.config.follow_system_theme);
    state.conn = Some(conn.clone());
    display.get_registry(&qh, ());
    // Two roundtrips ensure registry globals AND initial output/seat/toplevel events arrive.
    eq.roundtrip(&mut state)
        .map_err(|e| format!("wayland roundtrip 1 failed: {e}"))?;
    state.ensure_data_devices(&qh);
    eq.roundtrip(&mut state)
        .map_err(|e| format!("wayland roundtrip 2 failed: {e}"))?;

    // Prewarm overlay SHM buffer + scratch pixmap for the active output so first open has zero mmap stalls.
    let prewarm_aspect =
        if let (Some(shm), Some(out_idx)) = (state.shm.clone(), state.active_output_index()) {
            let o = &state.outputs[out_idx];
            let pw = o.width.max(320) as u32;
            let ph = o.height.max(200) as u32;
            let mut bufs = DoubleBuffer::new();
            bufs.prewarm_slot0(&shm, &qh, pw, ph, BufferSlot::Overlay(0));
            state.reusable_overlay_buffers = Some(bufs);
            state.reusable_overlay_scratch = Pixmap::new(pw, ph);
            pw as f32 / ph as f32
        } else {
            16.0 / 10.0
        };

    // Launch configured Wallpaper Engine background if enabled and not already running.
    if state.config.wallpaper_engine.enabled && !state.config.wallpaper_engine.bg.is_empty() {
        let wpe_bg = state.config.wallpaper_engine.bg.clone();
        state.wallpaper_cache.set_wpe_bg(Some(wpe_bg));
        if crate::wallpaper_engine::detect_running_bg(None).is_none() {
            state.apply_wpe_config_now();
        }
    }
    if state.config.ai.voice_enabled {
        state.ai.start_voice(state.config.ai.clone());
    }

    // Prewarm wallpaper derivatives and app icons on a background thread.
    let wall_cfg = state.config.wallpaper_path.clone();
    let wpe_hint =
        if state.config.wallpaper_engine.enabled && !state.config.wallpaper_engine.bg.is_empty() {
            Some(state.config.wallpaper_engine.bg.clone())
        } else {
            None
        };
    let icon_names: Vec<String> = state
        .apps
        .apps()
        .iter()
        .filter_map(|a| a.icon.clone().or_else(|| Some(a.name.clone())))
        .collect();
    let (tx, rx) = std::sync::mpsc::channel();
    state.prewarm_rx = Some(rx);
    std::thread::spawn(move || {
        let wallpaper = WallpaperCache::prewarm_assets(wall_cfg, wpe_hint, prewarm_aspect);
        let icons = IconCache::prewarm_for_icons(icon_names, 64);
        let _ = tx.send(PrewarmResult { wallpaper, icons });
    });

    eprintln!(
        "strawhat daemon ready: compositor={} outputs={} apps={} sock={}",
        state.compositor_backend.name(),
        state.outputs.len(),
        state.apps.apps().len(),
        sock_path.display()
    );

    let res = event_loop(&mut state, &conn, &mut eq, &qh, &listener);
    let _ = std::fs::remove_file(&sock_path);
    res
}

fn event_loop(
    state: &mut AppState,
    conn: &Connection,
    eq: &mut EventQueue<AppState>,
    qh: &QueueHandle<AppState>,
    listener: &UnixListener,
) -> Result<(), String> {
    while !state.quit_requested {
        eq.dispatch_pending(state)
            .map_err(|e| format!("wayland dispatch error: {e}"))?;

        // Process queued keyboard actions
        while !state.pending_actions.is_empty() {
            let acts = std::mem::take(&mut state.pending_actions);
            for act in acts {
                state.handle_key_action(act, qh, eq);
            }
        }

        // Check client-side key repeat
        if let Some(act) = state.kb.poll_repeat() {
            state.handle_key_action(act, qh, eq);
        }

        // Flush and roundtrip overlay destroy BEFORE focusing/raising the chosen window so
        // layer-unmap refocus never steals focus or resets z-order.
        if let Some((win, fallback_ws)) = state.pending_activate.take() {
            let _ = conn.flush();
            let _ = eq.roundtrip(state);
            state.activate_window_info(&win, &fallback_ws);
        }

        // Blink search/settings/AI caret gently when an input is focused
        if let ActiveMode::Overview(ov) = &mut state.active_mode {
            if state.last_caret_toggle.elapsed() >= Duration::from_millis(530) {
                ov.caret_visible = !ov.caret_visible;
                state.last_caret_toggle = Instant::now();
                state.needs_redraw = true;
            }
        } else if let ActiveMode::Settings(st) = &mut state.active_mode {
            if st.focused_field.is_some()
                && state.last_caret_toggle.elapsed() >= Duration::from_millis(530)
            {
                st.caret_visible = !st.caret_visible;
                state.last_caret_toggle = Instant::now();
                state.needs_redraw = true;
            }
        } else if state.ai.hud.prompt_open
            && state.last_caret_toggle.elapsed() >= Duration::from_millis(530)
        {
            state.ai.hud.caret_visible = !state.ai.hud.caret_visible;
            state.last_caret_toggle = Instant::now();
            state.ai_overlay_dirty = true;
        }

        // Close if compositor forcefully closed the layer surface
        if state
            .overlay
            .as_ref()
            .map(|o| o.closed_by_compositor)
            .unwrap_or(false)
        {
            state.close_overlay();
        }

        // Drain Hyprland socket2 events (if connected) & AI/Voice events
        state.poll_hypr_events();
        state.drain_ai_events(qh, eq);
        state.check_wpe_steam_sync();
        state.sync_ai_surfaces(qh, eq);

        // Collect background prewarm results non-blockingly when ready
        if let Some(rx) = state.prewarm_rx.take() {
            match rx.try_recv() {
                Ok(res) => {
                    if let Some(wp) = res.wallpaper {
                        state.wallpaper_cache.apply_prewarmed(wp);
                    }
                    state.icons.merge_prewarmed(res.icons);
                    if state.reusable_overview_bg.is_none() {
                        if let Some(out_idx) = state.active_output_index() {
                            let o = &state.outputs[out_idx];
                            let pw = o.width.max(320) as u32;
                            let ph = o.height.max(200) as u32;
                            let ar = pw as f32 / ph as f32;
                            let (blur, _, _) = state.wallpaper_cache.get_overview_assets(ar);
                            if let Some(bg_pm) = build_overview_bg_pixmap(pw, ph, blur.as_ref()) {
                                state.reusable_overview_bg = Some((
                                    pw,
                                    ph,
                                    crate::ui::theme::current(),
                                    state.wallpaper_cache.generation(),
                                    bg_pm,
                                ));
                            }
                        }
                    }
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => {
                    state.prewarm_rx = Some(rx);
                }
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {}
            }
        }

        if state.pending_open_apps {
            state.pending_open_apps = false;
            let _ = state.open_overview_or_apps(OverlayViewMode::AppGrid, qh, eq);
        }
        if state.pending_open_settings {
            state.pending_open_settings = false;
            let _ = state.open_settings(None, qh, eq);
        }
        state.poll_async_toplevel_captures(qh);

        // Sync desktop dock cleanly whenever compositor state changes
        if state.dock_dirty {
            state.dock_dirty = false;
            state.sync_dock(qh, eq);
        }

        // Advance dock auto-hide timer & animation
        if let Some(hide_at) = state.dock_hide_at {
            if Instant::now() >= hide_at {
                state.dock_hide_at = None;
                if !state.dock_hovered && state.config.dock_autohide {
                    state.dock_state.close_context_menu();
                    state.dock_state.set_hover(None);
                    state.dock_start_anim(0.0);
                }
            }
        }
        if let Some(start) = state.dock_anim_start {
            let dur_ms = if state.dock_target > 0.5 {
                105.0
            } else {
                110.0
            };
            let t = (start.elapsed().as_secs_f32() * 1000.0 / dur_ms).clamp(0.0, 1.0);
            let eased = if state.dock_target > 0.5 {
                ease_out_quart(t)
            } else {
                ease_out_cubic(t)
            };
            state.dock_progress =
                state.dock_anim_from + (state.dock_target - state.dock_anim_from) * eased;
            state.dock_needs_render = true;
            if t >= 1.0 {
                state.dock_progress = state.dock_target;
                state.dock_anim_start = None;
            }
        }
        if state.dock_needs_render {
            let wait_dock_frame = state.dock_anim_start.is_some()
                && state
                    .dock_surf
                    .as_ref()
                    .map(|d| d.frame_pending)
                    .unwrap_or(false);
            if !wait_dock_frame {
                state.render_dock(qh);
            }
        }

        // Render if dirty, always paced to display vsync (with 35ms safety cap)
        let mut waiting_overlay_frame = false;
        if state.needs_redraw {
            let wait_frame = state
                .overlay
                .as_ref()
                .map(|o| o.frame_pending && o.last_commit.elapsed() < Duration::from_millis(35))
                .unwrap_or(false);
            if wait_frame {
                waiting_overlay_frame = true;
            } else {
                state.render_if_needed(qh);
            }
        }

        let _ = conn.flush();

        // Compute minimal sleep deadline (None = infinite sleep at 0.0% CPU when idle!)
        let mut timeout_ms: Option<i64> = None;
        let mut bump = |ms: i64| {
            let clamped = ms.max(1);
            timeout_ms = Some(match timeout_ms {
                Some(cur) => cur.min(clamped),
                None => clamped,
            });
        };
        if let Some(rep) = state.kb.next_repeat_deadline() {
            let d = rep.saturating_duration_since(Instant::now());
            bump(d.as_millis() as i64);
        }
        let settings_field_focused = matches!(
            &state.active_mode,
            ActiveMode::Settings(st) if st.focused_field.is_some()
        );
        if matches!(state.active_mode, ActiveMode::Overview(_))
            || settings_field_focused
            || state.ai.hud.prompt_open
        {
            let next_caret =
                Duration::from_millis(530).saturating_sub(state.last_caret_toggle.elapsed());
            bump(next_caret.as_millis() as i64);
        }
        if let Some(exp) = state.ai.hud.response_expires_at {
            let d = exp.saturating_duration_since(Instant::now());
            bump(d.as_millis() as i64);
        }
        if state.config.wallpaper_engine.sync_steam_ui && state.wpe_steam_config_path.is_some() {
            bump(1000);
        }
        if state.anim_start.is_some() || state.ws_anim_start.is_some() {
            bump(8);
        } else if waiting_overlay_frame {
            if let Some(ov) = &state.overlay {
                let rem = Duration::from_millis(35).saturating_sub(ov.last_commit.elapsed());
                bump(rem.as_millis() as i64);
            }
        }
        if let Some(hide_at) = state.dock_hide_at {
            let d = hide_at.saturating_duration_since(Instant::now());
            bump(d.as_millis() as i64);
        }
        if state.dock_anim_start.is_some() {
            bump(8);
        }
        if !state.async_cap_map.is_empty() {
            bump(16);
        }
        if state.prewarm_rx.is_some() {
            bump(100);
        }

        let ipc_fd = unsafe { BorrowedFd::borrow_raw(listener.as_raw_fd()) };
        let ai_fd = unsafe { BorrowedFd::borrow_raw(state.ai.wakeup_raw_fd()) };
        if let Some(guard) = eq.prepare_read() {
            let wl_fd = guard.connection_fd();
            let ts = timeout_ms.map(|ms| rustix::event::Timespec {
                tv_sec: ms / 1000,
                tv_nsec: (ms % 1000) * 1_000_000,
            });
            let (wl_ready, ipc_ready, ai_ready, hypr_ready) =
                if let Some(hstream) = &state.hypr_events {
                    let hfd = unsafe { BorrowedFd::borrow_raw(hstream.as_raw_fd()) };
                    let mut fds = [
                        PollFd::new(&wl_fd, PollFlags::IN),
                        PollFd::new(&ipc_fd, PollFlags::IN),
                        PollFd::new(&ai_fd, PollFlags::IN),
                        PollFd::new(&hfd, PollFlags::IN),
                    ];
                    let _ = poll(&mut fds, ts.as_ref());
                    (
                        fds[0].revents().contains(PollFlags::IN),
                        fds[1].revents().contains(PollFlags::IN),
                        fds[2].revents().contains(PollFlags::IN),
                        fds[3].revents().contains(PollFlags::IN),
                    )
                } else {
                    let mut fds = [
                        PollFd::new(&wl_fd, PollFlags::IN),
                        PollFd::new(&ipc_fd, PollFlags::IN),
                        PollFd::new(&ai_fd, PollFlags::IN),
                    ];
                    let _ = poll(&mut fds, ts.as_ref());
                    (
                        fds[0].revents().contains(PollFlags::IN),
                        fds[1].revents().contains(PollFlags::IN),
                        fds[2].revents().contains(PollFlags::IN),
                        false,
                    )
                };
            if wl_ready {
                let _ = guard.read();
            } else {
                drop(guard);
            }
            if hypr_ready {
                state.poll_hypr_events();
            }
            if ai_ready {
                state.drain_ai_events(qh, eq);
            }
            if ipc_ready {
                accept_ipc_requests(listener, state, qh, eq);
            }
        } else {
            // Wayland queue already has pending events; still drain IPC non-blockingly
            accept_ipc_requests(listener, state, qh, eq);
        }
    }
    Ok(())
}

fn open_hypr_socket2() -> Option<UnixStream> {
    let runtime = std::env::var("XDG_RUNTIME_DIR").ok()?;
    let hypr_dir = std::path::PathBuf::from(&runtime).join("hypr");
    let sig = std::env::var("HYPRLAND_INSTANCE_SIGNATURE").ok()?;
    if sig.is_empty() {
        return None;
    }
    let path = hypr_dir.join(sig).join(".socket2.sock");
    if !path.exists() {
        return None;
    }
    let stream = UnixStream::connect(path).ok()?;
    let _ = stream.set_nonblocking(true);
    Some(stream)
}

fn is_dock_sync_event(line: &str) -> bool {
    const PREFIXES: &[&str] = &[
        "activewindowv2>>",
        "openwindow>>",
        "closewindow>>",
        "movewindow>>",
        "movewindowv2>>",
        "changefloatingmode>>",
        "fullscreen>>",
        "workspace>>",
        "workspacev2>>",
        "windowtitlev2>>",
        "configreloaded>>",
    ];
    PREFIXES.iter().any(|p| line.starts_with(p))
}

fn accept_ipc_requests(
    listener: &UnixListener,
    state: &mut AppState,
    qh: &QueueHandle<AppState>,
    eq: &mut EventQueue<AppState>,
) {
    loop {
        match listener.accept() {
            Ok((mut stream, _)) => {
                if let Some(cmd) = read_command(&mut stream) {
                    let resp = state.handle_ipc(cmd, qh, eq);
                    if state.needs_redraw {
                        state.render_if_needed(qh);
                        if let Some(conn) = &state.conn {
                            let _ = conn.flush();
                        }
                    }
                    write_response(&mut stream, &resp);
                } else {
                    write_response(&mut stream, &IpcResponse::err("invalid command"));
                }
            }
            Err(e) if e.kind() == ErrorKind::WouldBlock => break,
            Err(_) => break,
        }
    }
}

// ============================================================
// Wayland Dispatch Implementations
// ============================================================
