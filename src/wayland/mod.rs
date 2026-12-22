pub mod capture;
pub mod clipboard;
pub mod keyboard;
pub mod shm;

use crate::apps::icons::IconCache;
use crate::apps::{launch_app, AppRegistry};
use crate::compositor::{
    detect_backend, CompositorBackend, MonitorInfo, WindowInfo, WorkspaceInfo,
};
use crate::config::Config;
use crate::ipc::{bind_listener, read_command, write_response, IpcCommand, IpcResponse};
use crate::ocr::{notify_ocr, run_ocr};
use crate::ui::dock::{DockHit, DockItem, DockState};
use crate::ui::draw::{fill_rect, TextRenderer};
use crate::ui::overview::{
    ease_out_cubic, DraggedWindow, HitTarget, OverlayViewMode, OverviewState, OverviewWindow, RectF,
};
use crate::ui::screenshot::{ScreenshotState, ScreenshotTool, ToolbarHit};
use crate::ui::switcher::{SwitcherState, SwitcherWindow};
use crate::ui::titlebar::{render_snap_preview, window_has_csd, TitlebarHit, TitlebarState};
use crate::ui::wallpaper::WallpaperCache;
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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CallbackKind {
    OverlayFrame,
    DockFrame,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum FracScaleTarget {
    Overlay,
    Dock,
    Titlebar,
}

struct OutputEntry {
    output: wl_output::WlOutput,
    name: String,
    scale: i32,
    width: i32,
    height: i32,
    x: i32,
    y: i32,
}

struct ExtToplevelEntry {
    handle: ext_foreign_toplevel_handle_v1::ExtForeignToplevelHandleV1,
    identifier: String,
    title: String,
    app_id: String,
    closed: bool,
}

struct WlrToplevelEntry {
    handle: zwlr_foreign_toplevel_handle_v1::ZwlrForeignToplevelHandleV1,
    title: String,
    app_id: String,
    activated: bool,
    closed: bool,
}

struct ExtWorkspaceEntry {
    handle: ext_workspace_handle_v1::ExtWorkspaceHandleV1,
    id: String,
    name: String,
    active: bool,
    removed: bool,
}

struct ExtCapJob {
    _source: ext_image_capture_source_v1::ExtImageCaptureSourceV1,
    session: ext_image_copy_capture_session_v1::ExtImageCopyCaptureSessionV1,
    frame: Option<ext_image_copy_capture_frame_v1::ExtImageCopyCaptureFrameV1>,
    width: u32,
    height: u32,
    formats: Vec<wl_shm::Format>,
    shm_buf: Option<ShmBuffer>,
    transform: wl_output::Transform,
    done_meta: bool,
    ready: bool,
    failed: bool,
    stopped: bool,
}

struct WlrCapJob {
    frame: zwlr_screencopy_frame_v1::ZwlrScreencopyFrameV1,
    width: u32,
    height: u32,
    stride: u32,
    format: Option<wl_shm::Format>,
    y_invert: bool,
    buffer_done: bool,
    shm_buf: Option<ShmBuffer>,
    ready: bool,
    failed: bool,
}

struct OverlaySurface {
    surface: wl_surface::WlSurface,
    layer: zwlr_layer_surface_v1::ZwlrLayerSurfaceV1,
    viewport: Option<wp_viewport::WpViewport>,
    frac_scale: Option<wp_fractional_scale_v1::WpFractionalScaleV1>,
    buffers: DoubleBuffer,
    scratch: Option<Pixmap>,
    logical_w: u32,
    logical_h: u32,
    scale_num: f32, // 1.0, 1.25, 1.5, 2.0 ...
    configured: bool,
    closed_by_compositor: bool,
    frame_pending: bool,
    last_commit: Instant,
}

impl OverlaySurface {
    fn physical_size(&self) -> (u32, u32) {
        let pw = ((self.logical_w as f32) * self.scale_num).round().max(1.0) as u32;
        let ph = ((self.logical_h as f32) * self.scale_num).round().max(1.0) as u32;
        (pw, ph)
    }

    fn destroy(mut self) {
        self.buffers.clear();
        if let Some(fs) = self.frac_scale.take() {
            fs.destroy();
        }
        if let Some(vp) = self.viewport.take() {
            vp.destroy();
        }
        self.layer.destroy();
        self.surface.destroy();
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PointerSurface {
    None,
    Overlay,
    Titlebar,
    Dock,
}

struct TitlebarSurface {
    surface: wl_surface::WlSurface,
    layer: zwlr_layer_surface_v1::ZwlrLayerSurfaceV1,
    viewport: Option<wp_viewport::WpViewport>,
    frac_scale: Option<wp_fractional_scale_v1::WpFractionalScaleV1>,
    buffers: DoubleBuffer,
    scratch: Option<Pixmap>,
    logical_w: u32,
    logical_h: u32,
    scale_num: f32,
    configured: bool,
    closed_by_compositor: bool,
}

impl TitlebarSurface {
    fn physical_size(&self) -> (u32, u32) {
        let pw = ((self.logical_w as f32) * self.scale_num).round().max(1.0) as u32;
        let ph = ((self.logical_h as f32) * self.scale_num).round().max(1.0) as u32;
        (pw, ph)
    }

    fn destroy(mut self) {
        self.buffers.clear();
        if let Some(fs) = self.frac_scale.take() {
            fs.destroy();
        }
        if let Some(vp) = self.viewport.take() {
            vp.destroy();
        }
        self.layer.destroy();
        self.surface.destroy();
    }
}

struct SnapPreviewSurface {
    surface: wl_surface::WlSurface,
    layer: zwlr_layer_surface_v1::ZwlrLayerSurfaceV1,
    buffers: DoubleBuffer,
    logical_w: u32,
    logical_h: u32,
    configured: bool,
}

impl SnapPreviewSurface {
    fn destroy(mut self) {
        self.buffers.clear();
        self.layer.destroy();
        self.surface.destroy();
    }
}

struct DockSurface {
    surface: wl_surface::WlSurface,
    layer: zwlr_layer_surface_v1::ZwlrLayerSurfaceV1,
    viewport: Option<wp_viewport::WpViewport>,
    frac_scale: Option<wp_fractional_scale_v1::WpFractionalScaleV1>,
    buffers: DoubleBuffer,
    scratch: Option<Pixmap>,
    logical_w: u32,
    logical_h: u32,
    scale_num: f32,
    configured: bool,
    closed_by_compositor: bool,
    frame_pending: bool,
}

impl DockSurface {
    fn physical_size(&self) -> (u32, u32) {
        let pw = ((self.logical_w as f32) * self.scale_num).round().max(1.0) as u32;
        let ph = ((self.logical_h as f32) * self.scale_num).round().max(1.0) as u32;
        (pw, ph)
    }

    fn destroy(mut self) {
        self.buffers.clear();
        if let Some(fs) = self.frac_scale.take() {
            fs.destroy();
        }
        if let Some(vp) = self.viewport.take() {
            vp.destroy();
        }
        self.layer.destroy();
        self.surface.destroy();
    }
}

struct TitlebarDrag {
    window: WindowInfo,
    grab_dx: i32,
    grab_dy: i32,
    start_gx: i32,
    start_gy: i32,
    dragging: bool,
    torn_off: bool,
    last_move: Instant,
    snap_zone: Option<SnapState>,
}

struct MagnifierState {
    frozen: Pixmap,
    factor: f64,
    pointer_x: f32,
    pointer_y: f32,
}

#[allow(clippy::large_enum_variant)]
enum ActiveMode {
    None,
    Overview(OverviewState),
    Switcher(SwitcherState),
    Screenshot(ScreenshotState),
    Magnifier(MagnifierState),
}

struct PendingClipSource {
    ext: Option<ext_data_control_source_v1::ExtDataControlSourceV1>,
    wlr: Option<zwlr_data_control_source_v1::ZwlrDataControlSourceV1>,
}

type WorkArea = (i32, i32, i32, i32);
type PendingSnapPreview = Option<(SnapState, WorkArea)>;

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

    // Tracked protocol state
    outputs: Vec<OutputEntry>,
    ext_toplevels: Vec<ExtToplevelEntry>,
    wlr_toplevels: Vec<WlrToplevelEntry>,
    ext_workspaces: Vec<ExtWorkspaceEntry>,
    ext_caps: HashMap<u64, ExtCapJob>,
    wlr_caps: HashMap<u64, WlrCapJob>,
    next_cap_id: u64,

    // Input & clipboard
    kb: KeyboardState,
    pointer_x: f32,
    pointer_y: f32,
    pointer_enter_serial: u32,
    pointer_active: bool,
    clipboard: ClipboardData,
    clip_source: PendingClipSource,

    // Active overlay & animation state
    overlay: Option<OverlaySurface>,
    active_mode: ActiveMode,
    pointer_surface: PointerSurface,
    titlebar_surf: Option<TitlebarSurface>,
    titlebar_state: Option<TitlebarState>,
    titlebar_dirty: bool,
    titlebar_drag: Option<TitlebarDrag>,
    csd_cache: HashMap<i32, bool>,
    snap_preview: Option<SnapPreviewSurface>,
    dock_surf: Option<DockSurface>,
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
    hypr_events: Option<UnixStream>,
    hypr_event_buf: String,
    pending_snap_preview: Option<PendingSnapPreview>,
    needs_redraw: bool,
    anim_start: Option<Instant>,
    ws_anim_start: Option<Instant>,
    last_ws_wheel: Option<Instant>,
    last_caret_toggle: Instant,
    last_super_tap: Option<Instant>,
    last_super_dedup: Option<Instant>,
    last_switcher_commit: Option<Instant>,
    pending_activate: Option<(WindowInfo, String)>,
    pending_actions: Vec<KeyAction>,
    quit_requested: bool,
}

impl AppState {
    fn new(mut config: Config) -> Self {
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
            outputs: Vec::new(),
            ext_toplevels: Vec::new(),
            wlr_toplevels: Vec::new(),
            ext_workspaces: Vec::new(),
            ext_caps: HashMap::new(),
            wlr_caps: HashMap::new(),
            next_cap_id: 1,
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
            titlebar_surf: None,
            titlebar_state: None,
            titlebar_dirty: true,
            titlebar_drag: None,
            csd_cache: HashMap::new(),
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
            hypr_events: open_hypr_socket2(),
            hypr_event_buf: String::new(),
            pending_snap_preview: None,
            needs_redraw: false,
            anim_start: None,
            ws_anim_start: None,
            last_ws_wheel: None,
            last_caret_toggle: Instant::now(),
            last_super_tap: None,
            last_super_dedup: None,
            last_switcher_commit: None,
            pending_activate: None,
            pending_actions: Vec::new(),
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
        self.kb.clear_held();
        self.active_mode = ActiveMode::None;
        self.anim_start = None;
        self.ws_anim_start = None;
        self.needs_redraw = false;
        if let Some(ov) = self.overlay.take() {
            ov.destroy();
        }
        self.pointer_surface = PointerSurface::None;
        self.titlebar_dirty = true;
        self.dock_dirty = true;
    }

    fn hide_dock(&mut self) {
        self.dock_state.close_context_menu();
        self.dock_hovered = false;
        self.dock_hide_at = None;
        self.dock_anim_start = None;
        self.dock_needs_render = false;
        if let Some(d) = self.dock_surf.take() {
            d.destroy();
        }
        if self.pointer_surface == PointerSurface::Dock {
            self.pointer_surface = PointerSurface::None;
        }
    }

    fn dock_start_anim(&mut self, target: f32) {
        let target = target.clamp(0.0, 1.0);
        if (self.dock_target - target).abs() < 1e-4 {
            return;
        }
        self.dock_anim_from = self.dock_progress;
        self.dock_target = target;
        self.dock_anim_start = Some(Instant::now());
        self.dock_needs_render = true;
    }

    fn dock_reveal(&mut self, qh: &QueueHandle<Self>) {
        if !self.config.dock_autohide || self.dock_drag_suppressed {
            return;
        }
        self.dock_hide_at = None;
        let was_hidden = self.dock_progress <= 0.001 && self.dock_target < 0.5;
        if self.dock_target < 0.5 || (self.dock_progress < 0.999 && self.dock_anim_start.is_none())
        {
            self.dock_start_anim(1.0);
            if was_hidden {
                self.render_dock(qh);
            }
        }
    }

    fn dock_schedule_hide(&mut self) {
        if !self.config.dock_autohide || self.dock_hovered || self.dock_state.drag.is_some() {
            return;
        }
        let delay_ms = if self.dock_state.context_menu.is_some() {
            450
        } else {
            260
        };
        self.dock_hide_at = Some(Instant::now() + Duration::from_millis(delay_ms));
    }

    fn effective_output_scale(&self, out_idx: Option<usize>) -> f32 {
        if let Some(ov_scale) = self.config.ui_scale {
            if ov_scale.is_finite() && ov_scale > 0.0 {
                return ov_scale.clamp(0.75, 3.0);
            }
        }
        let mons = self.compositor_backend.monitors();
        if let Some(idx) = out_idx {
            let name = &self.outputs[idx].name;
            if let Some(m) = mons.iter().find(|m| !name.is_empty() && m.name == *name) {
                if m.scale.is_finite() && m.scale > 0.0 {
                    return (m.scale as f32).clamp(1.0, 4.0);
                }
            }
            return self.outputs[idx].scale.max(1) as f32;
        }
        if let Some(m) = mons.iter().find(|m| m.focused).or_else(|| mons.first()) {
            if m.scale.is_finite() && m.scale > 0.0 {
                return (m.scale as f32).clamp(1.0, 4.0);
            }
        }
        1.0
    }

    fn commit_dock_reorder(
        &mut self,
        items: &[DockItem],
        from_idx: usize,
        to_idx: usize,
        pinned_count: usize,
    ) {
        if from_idx == to_idx || from_idx >= items.len() {
            return;
        }
        let dragged = &items[from_idx];
        let pin_key = dragged
            .desktop_id
            .clone()
            .unwrap_or_else(|| dragged.key.clone());
        if from_idx < pinned_count {
            let target = to_idx.min(pinned_count.saturating_sub(1));
            self.config.move_or_insert_pinned(&pin_key, target);
        } else if to_idx < pinned_count {
            self.config
                .move_or_insert_pinned(&pin_key, to_idx.min(pinned_count));
        } else {
            let mut order: Vec<String> = items
                .iter()
                .skip(pinned_count)
                .map(|it| it.key.clone())
                .collect();
            let rel_from = from_idx - pinned_count;
            let rel_to = (to_idx - pinned_count).min(order.len().saturating_sub(1));
            let moved = order.remove(rel_from);
            order.insert(rel_to, moved);
            self.dock_state.unpinned_order = order.clone();
            if let ActiveMode::Overview(ov) = &mut self.active_mode {
                ov.dock.unpinned_order = order;
            }
        }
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

    fn sync_dock(&mut self, qh: &QueueHandle<Self>, eq: &mut EventQueue<Self>) {
        if !self.config.dock_enabled
            || !matches!(self.active_mode, ActiveMode::None)
            || self.has_fullscreen_on_active_ws()
        {
            self.hide_dock();
            return;
        }
        let (Some(compositor), Some(layer_shell)) =
            (self.compositor.clone(), self.layer_shell.clone())
        else {
            return;
        };
        if crate::ui::theme::refresh_system_theme(self.config.follow_system_theme) {
            self.dock_needs_render = true;
        }
        let wins = self.current_windows();
        self.dock_state
            .rebuild(&self.config.pinned_apps, &wins, &self.apps);

        let out_idx = self.active_output_index();
        let initial_scale = self.effective_output_scale(out_idx);
        let cur_scale = self
            .dock_surf
            .as_ref()
            .map(|d| d.scale_num)
            .unwrap_or(initial_scale);
        let output_logical_w = out_idx
            .map(|i| {
                ((self.outputs[i].width as f32) / cur_scale)
                    .round()
                    .max(320.0) as u32
            })
            .unwrap_or(1280);
        let pill_w_logical = self.dock_state.compute_pill_width(1.0);
        let target_w = ((pill_w_logical + 220.0).ceil() as u32)
            .min(output_logical_w)
            .max(320);
        let target_h = 176u32;

        let needs_create = self
            .dock_surf
            .as_ref()
            .map(|d| d.closed_by_compositor)
            .unwrap_or(true);
        if needs_create {
            if let Some(old) = self.dock_surf.take() {
                old.destroy();
            }
            let wl_out = out_idx.map(|i| self.outputs[i].output.clone());
            let surface = compositor.create_surface(qh, ());
            let viewport = self
                .viewporter
                .as_ref()
                .map(|vp| vp.get_viewport(&surface, qh, ()));
            let frac_scale = self
                .frac_scale_mgr
                .as_ref()
                .map(|fm| fm.get_fractional_scale(&surface, qh, FracScaleTarget::Dock));
            let layer = layer_shell.get_layer_surface(
                &surface,
                wl_out.as_ref(),
                zwlr_layer_shell_v1::Layer::Top,
                "strawhat-dock".to_string(),
                qh,
                (),
            );
            use zwlr_layer_surface_v1::Anchor;
            layer.set_anchor(Anchor::Bottom);
            layer.set_exclusive_zone(if self.config.dock_autohide { 0 } else { 62 });
            layer.set_keyboard_interactivity(zwlr_layer_surface_v1::KeyboardInteractivity::None);
            layer.set_size(target_w, target_h);
            surface.commit();
            if self.config.dock_autohide {
                self.dock_progress = 0.0;
                self.dock_anim_from = 0.0;
                self.dock_target = 0.0;
                self.dock_anim_start = None;
                self.dock_hide_at = None;
                self.dock_hovered = false;
            }
            self.dock_surf = Some(DockSurface {
                surface,
                layer,
                viewport,
                frac_scale,
                buffers: DoubleBuffer::new(),
                scratch: None,
                logical_w: target_w,
                logical_h: target_h,
                scale_num: initial_scale,
                configured: false,
                closed_by_compositor: false,
                frame_pending: false,
            });
            let deadline = Instant::now() + Duration::from_millis(120);
            while Instant::now() < deadline {
                let _ = eq.roundtrip(self);
                if self
                    .dock_surf
                    .as_ref()
                    .map(|d| d.configured)
                    .unwrap_or(true)
                {
                    break;
                }
            }
        } else if let Some(d) = self.dock_surf.as_mut() {
            if d.logical_w != target_w || d.logical_h != target_h {
                d.logical_w = target_w;
                d.logical_h = target_h;
                d.layer.set_size(target_w, target_h);
            }
        }
        self.render_dock(qh);
    }

    fn render_dock(&mut self, qh: &QueueHandle<Self>) {
        self.dock_needs_render = false;
        let (Some(shm), Some(compositor)) = (self.shm.clone(), self.compositor.clone()) else {
            return;
        };
        let Some(d) = self.dock_surf.as_mut() else {
            return;
        };
        if d.closed_by_compositor {
            return;
        }
        let scale = d.scale_num.max(1.0);
        let (lw, lh) = (d.logical_w.max(1), d.logical_h.max(1));
        let (pw, ph) = d.physical_size();
        let reuse = d
            .scratch
            .as_ref()
            .map(|p| p.width() == pw && p.height() == ph)
            .unwrap_or(false);
        if !reuse {
            d.scratch = Pixmap::new(pw, ph);
        }
        let Some(mut pixmap) = d.scratch.take() else {
            return;
        };
        pixmap.fill(Color::TRANSPARENT);

        let progress = if self.config.dock_autohide {
            self.dock_progress.clamp(0.0, 1.0)
        } else {
            1.0
        };
        let pill_w_phys = self
            .dock_state
            .compute_pill_width(scale)
            .min((pw as f32 - 16.0 * scale).max(80.0));
        let pill_w_log = pill_w_phys / scale;
        let pill_x_log = ((lw as f32 - pill_w_log) * 0.5).max(8.0);

        let region = compositor.create_region(qh, ());
        if progress <= 0.001 {
            if self.dock_target > 0.5 {
                let land_h = 66i32.min(lh as i32);
                region.add(
                    pill_x_log.floor() as i32,
                    (lh as i32 - land_h).max(0),
                    pill_w_log.ceil().max(1.0) as i32,
                    land_h,
                );
            } else if !self.dock_drag_suppressed {
                let tw = pill_w_log.max(220.0).min(lw as f32);
                let tx = ((lw as f32 - tw) * 0.5).max(0.0);
                let th = 2i32.min(lh as i32);
                region.add(
                    tx.floor() as i32,
                    (lh as i32 - th).max(0),
                    tw.ceil().max(1.0) as i32,
                    th,
                );
            }
        } else {
            if progress >= 0.999 {
                self.dock_state
                    .render(&mut pixmap, scale, &mut self.text, &mut self.icons, false);
            } else if let Some(mut tmp) = Pixmap::new(pw, ph) {
                tmp.fill(Color::TRANSPARENT);
                self.dock_state
                    .render(&mut tmp, scale, &mut self.text, &mut self.icons, false);
                let dy = (1.0 - progress) * 68.0 * scale;
                let paint = PixmapPaint {
                    opacity: progress,
                    ..PixmapPaint::default()
                };
                pixmap.draw_pixmap(
                    0,
                    0,
                    tmp.as_ref(),
                    &paint,
                    Transform::from_translate(0.0, dy),
                    None,
                );
            }
            if !self.config.dock_autohide || self.dock_target > 0.5 {
                for rect in self.dock_state.desktop_input_rects(ph as f32) {
                    region.add(
                        (rect.x / scale).floor() as i32,
                        (rect.y / scale).floor() as i32,
                        (rect.w / scale).ceil().max(1.0) as i32,
                        (rect.h / scale).ceil().max(1.0) as i32,
                    );
                }
            } else if !self.dock_drag_suppressed {
                let tw = pill_w_log.max(220.0).min(lw as f32);
                let tx = ((lw as f32 - tw) * 0.5).max(0.0);
                let th = 2i32.min(lh as i32);
                region.add(
                    tx.floor() as i32,
                    (lh as i32 - th).max(0),
                    tw.ceil().max(1.0) as i32,
                    th,
                );
            }
        }

        d.surface.set_input_region(Some(&region));
        region.destroy();

        if let Some(vp) = &d.viewport {
            vp.set_destination(lw as i32, lh as i32);
        } else {
            d.surface.set_buffer_scale(scale.round().max(1.0) as i32);
        }

        if self.dock_anim_start.is_some() && !d.frame_pending {
            d.surface.frame(qh, CallbackKind::DockFrame);
            d.frame_pending = true;
        }

        if let Ok((_, buf)) = d.buffers.acquire_with(&shm, qh, pw, ph, BufferSlot::Dock) {
            buf.write_pixmap_argb8888(&pixmap);
            d.surface.attach(Some(&buf.buffer), 0, 0);
            d.surface.damage_buffer(0, 0, pw as i32, ph as i32);
            d.surface.commit();
        }
        d.scratch = Some(pixmap);
    }

    fn handle_dock_motion(&mut self, sx: f32, sy: f32, qh: &QueueHandle<Self>) {
        let scale = self
            .dock_surf
            .as_ref()
            .map(|d| d.scale_num.max(1.0))
            .unwrap_or(1.0);
        let px = sx * scale;
        let py = sy * scale;
        if self.dock_state.drag.is_some() {
            let changed = self.dock_state.update_drag(px, scale);
            let shape = if self
                .dock_state
                .drag
                .as_ref()
                .map(|d| d.active)
                .unwrap_or(false)
            {
                wp_cursor_shape_device_v1::Shape::Grabbing
            } else {
                wp_cursor_shape_device_v1::Shape::Pointer
            };
            self.set_cursor_shape(shape);
            if changed {
                self.render_dock(qh);
            }
            return;
        }
        let hit = self.dock_state.hit_test(px, py);
        let shape = if hit.is_some() {
            wp_cursor_shape_device_v1::Shape::Pointer
        } else {
            wp_cursor_shape_device_v1::Shape::Default
        };
        self.set_cursor_shape(shape);
        if self.dock_state.set_hover(hit) {
            self.render_dock(qh);
        }
    }

    fn launch_desktop_id(&self, desktop_id: &str) {
        if let Some(app) = self.apps.find_by_id(desktop_id) {
            let _ = launch_app(app);
        }
    }

    fn activate_dock_item(
        &mut self,
        key: &str,
        desktop_id: Option<&str>,
        window_ids: &[String],
        minimize_if_single_focused: bool,
    ) {
        if window_ids.is_empty() {
            if let Some(did) = desktop_id {
                self.launch_desktop_id(did);
            }
            return;
        }
        let all_wins = self.current_windows();
        let mut matches: Vec<WindowInfo> = all_wins
            .into_iter()
            .filter(|w| window_ids.contains(&w.id))
            .collect();
        if matches.is_empty() {
            if let Some(did) = desktop_id {
                self.launch_desktop_id(did);
            }
            return;
        }
        matches.sort_by(|a, b| a.id.cmp(&b.id));
        if minimize_if_single_focused
            && matches.len() == 1
            && matches[0].focused
            && !matches[0].minimized
        {
            let _ = self
                .wm
                .minimize_window_by_id(self.compositor_backend.as_ref(), &matches[0].id);
            self.dock_dirty = true;
            self.titlebar_dirty = true;
            return;
        }
        let target = if let Some(min_win) = matches.iter().find(|w| w.minimized) {
            min_win.clone()
        } else if matches.len() == 1 {
            matches[0].clone()
        } else {
            let cur_pos = matches.iter().position(|w| w.focused);
            let next_idx = cur_pos.map(|p| (p + 1) % matches.len()).unwrap_or_else(|| {
                self.dock_cycle_idx.get(key).copied().unwrap_or(0) % matches.len()
            });
            self.dock_cycle_idx.insert(key.to_string(), next_idx);
            matches[next_idx].clone()
        };
        let fallback_ws = self
            .wm
            .origin_workspace(&target.id)
            .map(String::from)
            .unwrap_or_else(|| "1".to_string());
        self.activate_window_info(&target, &fallback_ws);
        self.dock_dirty = true;
        self.titlebar_dirty = true;
    }

    fn handle_dock_button(&mut self, button: u32, pressed: bool, qh: &QueueHandle<Self>) {
        const BTN_LEFT: u32 = 272;
        const BTN_RIGHT: u32 = 273;
        let scale = self
            .dock_surf
            .as_ref()
            .map(|d| d.scale_num.max(1.0))
            .unwrap_or(1.0);
        let px = self.pointer_x * scale;
        let py = self.pointer_y * scale;
        if !pressed {
            if button == BTN_LEFT {
                if let Some((from_idx, to_idx, was_active)) = self.dock_state.finish_drag() {
                    if was_active {
                        let items = self.dock_state.items.clone();
                        let pinned_n = self.dock_state.pinned_count();
                        self.commit_dock_reorder(&items, from_idx, to_idx, pinned_n);
                        self.dock_dirty = true;
                        self.set_cursor_shape(wp_cursor_shape_device_v1::Shape::Pointer);
                    } else if let Some(item) = self.dock_state.items.get(from_idx).cloned() {
                        self.dock_state.close_context_menu();
                        self.activate_dock_item(
                            &item.key,
                            item.desktop_id.as_deref(),
                            &item.window_ids,
                            true,
                        );
                    }
                    if !self.dock_hovered {
                        self.dock_schedule_hide();
                    }
                }
            }
            return;
        }
        if self.config.dock_autohide && self.dock_progress < 0.35 {
            return;
        }
        let Some(hit) = self.dock_state.hit_test(px, py) else {
            if self.dock_state.close_context_menu() {
                self.render_dock(qh);
            }
            return;
        };
        if button == BTN_RIGHT {
            if let DockHit::App(idx) = hit {
                self.dock_state.open_context_menu(idx);
                self.render_dock(qh);
            }
            return;
        }
        if button != BTN_LEFT {
            return;
        }
        match hit {
            DockHit::App(idx) => {
                self.dock_state.begin_drag(idx, px);
            }
            DockHit::AppsLauncher => {
                self.dock_state.close_context_menu();
                self.pending_open_apps = true;
            }
            DockHit::MenuPin(idx) => {
                if let Some(item) = self.dock_state.items.get(idx).cloned() {
                    let pin_key = item.desktop_id.unwrap_or(item.key);
                    self.config.toggle_pin(&pin_key);
                }
                self.dock_state.close_context_menu();
                self.dock_dirty = true;
            }
            DockHit::MenuNewWindow(idx) => {
                if let Some(item) = self.dock_state.items.get(idx).cloned() {
                    if let Some(did) = item.desktop_id {
                        self.launch_desktop_id(&did);
                    }
                }
                self.dock_state.close_context_menu();
                self.render_dock(qh);
            }
            DockHit::MenuClose(idx) => {
                if let Some(item) = self.dock_state.items.get(idx).cloned() {
                    for wid in item.window_ids {
                        let _ = self.compositor_backend.close_window(&wid);
                    }
                }
                self.dock_state.close_context_menu();
                self.dock_dirty = true;
            }
        }
    }

    fn hide_titlebar(&mut self) {
        self.titlebar_drag = None;
        self.hide_snap_preview();
        self.titlebar_state = None;
        if let Some(tb) = self.titlebar_surf.take() {
            tb.destroy();
        }
        if self.pointer_surface == PointerSurface::Titlebar {
            self.pointer_surface = PointerSurface::None;
        }
    }

    fn hide_snap_preview(&mut self) {
        if let Some(sp) = self.snap_preview.take() {
            sp.destroy();
        }
    }

    fn show_or_update_snap_preview(
        &mut self,
        qh: &QueueHandle<Self>,
        eq: &mut EventQueue<Self>,
        zone: SnapState,
        wa: (i32, i32, i32, i32),
    ) {
        let g = compute_target_geom(wa, zone, self.wm.snap_gap());
        let (Some(compositor), Some(layer_shell), Some(shm)) = (
            self.compositor.clone(),
            self.layer_shell.clone(),
            self.shm.clone(),
        ) else {
            return;
        };

        if self.snap_preview.is_none() {
            let out_idx = self.active_output_index();
            let wl_out = out_idx.map(|i| self.outputs[i].output.clone());
            let (fw, fh) = out_idx
                .map(|i| {
                    (
                        self.outputs[i].width.max(320) as u32,
                        self.outputs[i].height.max(200) as u32,
                    )
                })
                .unwrap_or((1280, 800));
            let surface = compositor.create_surface(qh, ());
            // Make click-through so snap preview never steals mouse input during drag!
            let empty_region = compositor.create_region(qh, ());
            surface.set_input_region(Some(&empty_region));
            empty_region.destroy();

            let layer = layer_shell.get_layer_surface(
                &surface,
                wl_out.as_ref(),
                zwlr_layer_shell_v1::Layer::Top,
                "strawhat-snap".to_string(),
                qh,
                (),
            );
            use zwlr_layer_surface_v1::Anchor;
            layer.set_anchor(Anchor::Top | Anchor::Bottom | Anchor::Left | Anchor::Right);
            layer.set_exclusive_zone(-1);
            layer.set_keyboard_interactivity(zwlr_layer_surface_v1::KeyboardInteractivity::None);
            layer.set_size(0, 0);
            surface.commit();

            self.snap_preview = Some(SnapPreviewSurface {
                surface,
                layer,
                buffers: DoubleBuffer::new(),
                logical_w: fw,
                logical_h: fh,
                configured: false,
            });
            let deadline = Instant::now() + Duration::from_millis(120);
            while Instant::now() < deadline {
                let _ = eq.roundtrip(self);
                if self
                    .snap_preview
                    .as_ref()
                    .map(|s| s.configured)
                    .unwrap_or(true)
                {
                    break;
                }
            }
        }

        let Some(sp) = self.snap_preview.as_mut() else {
            return;
        };
        let (pw, ph) = (sp.logical_w.max(1), sp.logical_h.max(1));
        let Some(mut pixmap) = Pixmap::new(pw, ph) else {
            return;
        };
        render_snap_preview(
            &mut pixmap,
            RectF {
                x: g.x as f32,
                y: g.y as f32,
                w: g.w as f32,
                h: g.h as f32,
            },
            1.0,
        );
        if let Ok((_, buf)) = sp
            .buffers
            .acquire_with(&shm, qh, pw, ph, BufferSlot::SnapPreview)
        {
            buf.write_pixmap_argb8888(&pixmap);
            sp.surface.attach(Some(&buf.buffer), 0, 0);
            sp.surface.damage_buffer(0, 0, pw as i32, ph as i32);
            sp.surface.commit();
        }
    }

    fn sync_titlebar(&mut self, qh: &QueueHandle<Self>, eq: &mut EventQueue<Self>) {
        // Never move/destroy the titlebar while the user is actively dragging it!
        if self.titlebar_drag.is_some() {
            return;
        }
        if !self.config.window_titlebar
            || !matches!(self.active_mode, ActiveMode::None)
            || self.compositor_backend.name() != "hyprland"
            || self.compositor_backend.has_native_titlebars()
        {
            self.hide_titlebar();
            return;
        }
        let Some(win) = self.compositor_backend.active_window() else {
            self.hide_titlebar();
            return;
        };
        if !win.floating
            || win.fullscreen
            || win.minimized
            || window_has_csd(&win, &mut self.csd_cache)
        {
            self.hide_titlebar();
            return;
        }

        let wa = work_area_for_window(self.compositor_backend.as_ref(), &win);
        let is_max =
            self.wm.is_maximized(&win.id) || (win.width >= wa.2 - 20 && win.height >= wa.3 - 20);
        let icon_name = self
            .apps
            .icon_name_for_window(&win.app_id)
            .map(String::from);
        let mut st = TitlebarState::new(win, icon_name, wa, is_max);
        if let Some(prev) = &self.titlebar_state {
            if prev.window.id == st.window.id {
                st.hover = prev.hover;
                st.last_drag_click = prev.last_drag_click;
            }
        }
        let (ml, mt, tw, th) = (st.margin_left, st.margin_top, st.width, st.height);

        let (Some(compositor), Some(layer_shell)) =
            (self.compositor.clone(), self.layer_shell.clone())
        else {
            return;
        };
        let needs_create = self
            .titlebar_surf
            .as_ref()
            .map(|t| t.closed_by_compositor)
            .unwrap_or(true);
        if needs_create {
            if let Some(old) = self.titlebar_surf.take() {
                old.destroy();
            }
            let out_idx = self.active_output_index();
            let initial_scale = self.effective_output_scale(out_idx);
            let wl_out = out_idx.map(|i| self.outputs[i].output.clone());
            let surface = compositor.create_surface(qh, ());
            let viewport = self
                .viewporter
                .as_ref()
                .map(|vp| vp.get_viewport(&surface, qh, ()));
            let frac_scale = self
                .frac_scale_mgr
                .as_ref()
                .map(|fm| fm.get_fractional_scale(&surface, qh, FracScaleTarget::Titlebar));
            let layer = layer_shell.get_layer_surface(
                &surface,
                wl_out.as_ref(),
                zwlr_layer_shell_v1::Layer::Top,
                "strawhat-titlebar".to_string(),
                qh,
                (),
            );
            use zwlr_layer_surface_v1::Anchor;
            layer.set_anchor(Anchor::Top | Anchor::Left);
            layer.set_exclusive_zone(-1);
            layer.set_keyboard_interactivity(zwlr_layer_surface_v1::KeyboardInteractivity::None);
            layer.set_size(tw, th);
            layer.set_margin(mt, 0, 0, ml);
            surface.commit();
            self.titlebar_surf = Some(TitlebarSurface {
                surface,
                layer,
                viewport,
                frac_scale,
                buffers: DoubleBuffer::new(),
                scratch: None,
                logical_w: tw,
                logical_h: th,
                scale_num: initial_scale,
                configured: false,
                closed_by_compositor: false,
            });
            let deadline = Instant::now() + Duration::from_millis(120);
            while Instant::now() < deadline {
                let _ = eq.roundtrip(self);
                if self
                    .titlebar_surf
                    .as_ref()
                    .map(|t| t.configured)
                    .unwrap_or(true)
                {
                    break;
                }
            }
        } else if let Some(tb) = self.titlebar_surf.as_mut() {
            if tb.logical_w != tw || tb.logical_h != th {
                tb.logical_w = tw;
                tb.logical_h = th;
                tb.layer.set_size(tw, th);
            }
            tb.layer.set_margin(mt, 0, 0, ml);
        }

        self.titlebar_state = Some(st);
        self.render_titlebar(qh);
    }

    fn poll_hypr_events(&mut self) {
        let Some(stream) = self.hypr_events.as_mut() else {
            return;
        };
        let mut buf = [0u8; 4096];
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
                        if is_titlebar_event(&line) {
                            self.titlebar_dirty = true;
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
    }

    fn handle_titlebar_motion(&mut self, sx: f32, sy: f32, qh: &QueueHandle<Self>) {
        if let Some(drag) = self.titlebar_drag.as_mut() {
            let Some(st) = &self.titlebar_state else {
                return;
            };
            let gx = st.margin_left + sx.round() as i32;
            let gy = st.margin_top + sy.round() as i32;
            if !drag.dragging {
                if (gx - drag.start_gx).abs() > 5 || (gy - drag.start_gy).abs() > 5 {
                    drag.dragging = true;
                    if !self.dock_drag_suppressed {
                        self.dock_drag_suppressed = true;
                        self.dock_hide_at = None;
                        self.dock_state.close_context_menu();
                        if self.config.dock_autohide {
                            self.dock_anim_start = None;
                            self.dock_progress = 0.0;
                            self.dock_target = 0.0;
                        }
                        self.dock_needs_render = true;
                    }
                } else {
                    return;
                }
            }
            if !drag.torn_off {
                drag.torn_off = true;
                if let Some(g) = self.wm.tear_off_if_snapped(
                    self.compositor_backend.as_ref(),
                    &drag.window,
                    gx,
                    gy,
                ) {
                    drag.window.x = g.x;
                    drag.window.y = g.y;
                    drag.window.width = g.w;
                    drag.window.height = g.h;
                    drag.grab_dx = g.w / 2;
                    drag.grab_dy = 0;
                }
            }
            if drag.last_move.elapsed() >= Duration::from_millis(16) {
                drag.last_move = Instant::now();
                let wa = work_area_for_window(self.compositor_backend.as_ref(), &drag.window);
                let nx = gx - drag.grab_dx;
                let ny = (gy - drag.grab_dy).max(wa.1);
                let _ = self.compositor_backend.set_window_geometry(
                    &drag.window.id,
                    nx,
                    ny,
                    drag.window.width,
                    drag.window.height,
                );
                let zone = detect_edge_snap_zone(gx, gy, wa, 18, 96);
                if zone != drag.snap_zone {
                    drag.snap_zone = zone;
                    self.pending_snap_preview = Some(zone.map(|z| (z, wa)));
                }
            }
            return;
        }

        let mut hover_changed = false;
        let mut shape = wp_cursor_shape_device_v1::Shape::Default;
        let tb_scale = self
            .titlebar_surf
            .as_ref()
            .map(|t| t.scale_num.max(1.0))
            .unwrap_or(1.0);
        if let Some(st) = &mut self.titlebar_state {
            let hit = st.hit_test(sx * tb_scale, sy * tb_scale);
            shape = match hit {
                TitlebarHit::Minimize | TitlebarHit::Maximize | TitlebarHit::Close => {
                    wp_cursor_shape_device_v1::Shape::Pointer
                }
                TitlebarHit::DragArea => wp_cursor_shape_device_v1::Shape::Grab,
            };
            if st.hover != Some(hit) {
                st.hover = Some(hit);
                hover_changed = true;
            }
        }
        self.set_cursor_shape(shape);
        if hover_changed {
            self.render_titlebar(qh);
        }
    }

    fn handle_titlebar_button(&mut self, button: u32, pressed: bool, qh: &QueueHandle<Self>) {
        const BTN_LEFT: u32 = 272;
        if button != BTN_LEFT {
            return;
        }
        if !pressed {
            if let Some(drag) = self.titlebar_drag.take() {
                self.pending_snap_preview = Some(None);
                if self.dock_drag_suppressed {
                    self.dock_drag_suppressed = false;
                    self.dock_needs_render = true;
                }
                if drag.dragging {
                    if let Some(zone) = drag.snap_zone {
                        let _ = self.wm.snap_window_to_zone(
                            self.compositor_backend.as_ref(),
                            &drag.window,
                            zone,
                        );
                    }
                    self.titlebar_dirty = true;
                } else {
                    // Check double-click on titlebar to maximize/restore
                    let is_double = self
                        .titlebar_state
                        .as_mut()
                        .map(|st| {
                            let now = Instant::now();
                            let dbl = st
                                .last_drag_click
                                .map(|prev| now.duration_since(prev) <= Duration::from_millis(350))
                                .unwrap_or(false);
                            st.last_drag_click = if dbl { None } else { Some(now) };
                            dbl
                        })
                        .unwrap_or(false);
                    if is_double {
                        let _ = self.wm.perform(
                            self.compositor_backend.as_ref(),
                            crate::ipc::WindowAction::Maximize,
                        );
                        self.titlebar_dirty = true;
                    }
                }
            }
            return;
        }

        let tb_scale = self
            .titlebar_surf
            .as_ref()
            .map(|t| t.scale_num.max(1.0))
            .unwrap_or(1.0);
        let Some((hit, win, ml, mt)) = self.titlebar_state.as_ref().map(|st| {
            (
                st.hit_test(self.pointer_x * tb_scale, self.pointer_y * tb_scale),
                st.window.clone(),
                st.margin_left,
                st.margin_top,
            )
        }) else {
            return;
        };

        match hit {
            TitlebarHit::Minimize => {
                let _ = self
                    .wm
                    .minimize_window_by_id(self.compositor_backend.as_ref(), &win.id);
                self.titlebar_dirty = true;
            }
            TitlebarHit::Maximize => {
                let _ = self.compositor_backend.focus_window(&win.id);
                let _ = self.wm.perform(
                    self.compositor_backend.as_ref(),
                    crate::ipc::WindowAction::Maximize,
                );
                self.titlebar_dirty = true;
            }
            TitlebarHit::Close => {
                let _ = self.compositor_backend.close_window(&win.id);
                self.titlebar_dirty = true;
            }
            TitlebarHit::DragArea => {
                let _ = self.compositor_backend.focus_window(&win.id);
                let gx = ml + self.pointer_x.round() as i32;
                let gy = mt + self.pointer_y.round() as i32;
                self.titlebar_drag = Some(TitlebarDrag {
                    grab_dx: gx - win.x,
                    grab_dy: gy - win.y,
                    start_gx: gx,
                    start_gy: gy,
                    window: win,
                    dragging: false,
                    torn_off: false,
                    last_move: Instant::now() - Duration::from_millis(50),
                    snap_zone: None,
                });
                let _ = qh;
            }
        }
    }

    fn render_titlebar(&mut self, qh: &QueueHandle<Self>) {
        let Some(shm) = self.shm.clone() else {
            return;
        };
        let (Some(tb), Some(st)) = (self.titlebar_surf.as_mut(), self.titlebar_state.as_mut())
        else {
            return;
        };
        if tb.closed_by_compositor {
            return;
        }
        let scale = tb.scale_num.max(1.0);
        let (pw, ph) = tb.physical_size();
        let reuse = tb
            .scratch
            .as_ref()
            .map(|p| p.width() == pw && p.height() == ph)
            .unwrap_or(false);
        if !reuse {
            tb.scratch = Pixmap::new(pw, ph);
        }
        let Some(mut pixmap) = tb.scratch.take() else {
            return;
        };
        st.render(&mut pixmap, scale, &mut self.text, &mut self.icons);
        if let Some(vp) = &tb.viewport {
            vp.set_destination(tb.logical_w as i32, tb.logical_h as i32);
        } else {
            tb.surface.set_buffer_scale(scale.round().max(1.0) as i32);
        }
        if let Ok((_, buf)) = tb
            .buffers
            .acquire_with(&shm, qh, pw, ph, BufferSlot::Titlebar)
        {
            buf.write_pixmap_argb8888(&pixmap);
            tb.surface.attach(Some(&buf.buffer), 0, 0);
            tb.surface.damage_buffer(0, 0, pw as i32, ph as i32);
            tb.surface.commit();
        }
        tb.scratch = Some(pixmap);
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

        let surface = compositor.create_surface(qh, ());
        let viewport = self
            .viewporter
            .as_ref()
            .map(|vp| vp.get_viewport(&surface, qh, ()));
        let frac_scale = self
            .frac_scale_mgr
            .as_ref()
            .map(|fm| fm.get_fractional_scale(&surface, qh, FracScaleTarget::Overlay));

        let layer = layer_shell.get_layer_surface(
            &surface,
            wl_out.as_ref(),
            zwlr_layer_shell_v1::Layer::Overlay,
            namespace.to_string(),
            qh,
            (),
        );
        use zwlr_layer_surface_v1::Anchor;
        layer.set_anchor(Anchor::Top | Anchor::Bottom | Anchor::Left | Anchor::Right);
        layer.set_exclusive_zone(-1);
        layer.set_keyboard_interactivity(interactivity);
        layer.set_size(0, 0);
        surface.commit();

        self.overlay = Some(OverlaySurface {
            surface,
            layer,
            viewport,
            frac_scale,
            buffers: DoubleBuffer::new(),
            scratch: None,
            logical_w: fallback_w,
            logical_h: fallback_h,
            scale_num: initial_scale,
            configured: false,
            closed_by_compositor: false,
            frame_pending: false,
            last_commit: Instant::now() - Duration::from_millis(100),
        });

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

    fn save_and_copy_screenshot(
        &mut self,
        pixmap: &Pixmap,
        qh: &QueueHandle<Self>,
    ) -> Result<(String, usize, &'static str), String> {
        let png_bytes = encode_png_opaque(pixmap)?;
        let byte_len = png_bytes.len();
        let dir = self.config.resolved_screenshot_dir();
        let path = save_screenshot_file(&dir, &png_bytes)?;
        let clip_backend = self.copy_png_to_clipboard(png_bytes, qh)?;
        if self.config.show_notifications {
            notify_screenshot(&path);
        }
        Ok((path.display().to_string(), byte_len, clip_backend))
    }

    fn copy_png_to_clipboard(
        &mut self,
        png_bytes: Vec<u8>,
        qh: &QueueHandle<Self>,
    ) -> Result<&'static str, String> {
        self.ensure_data_devices(qh);
        let fallback_slice = png_bytes.clone();
        self.clipboard.store_png(png_bytes);

        if let (Some(mgr), Some(dev)) = (self.ext_data_mgr.clone(), self.ext_data_dev.clone()) {
            if let Some(old) = self.clip_source.ext.take() {
                old.destroy();
            }
            let src = mgr.create_data_source(qh, ());
            src.offer("image/png".to_string());
            dev.set_selection(Some(&src));
            self.clip_source.ext = Some(src);
            return Ok("ext-data-control");
        }

        if let (Some(mgr), Some(dev)) = (self.wlr_data_mgr.clone(), self.wlr_data_dev.clone()) {
            if let Some(old) = self.clip_source.wlr.take() {
                old.destroy();
            }
            let src = mgr.create_data_source(qh, ());
            src.offer("image/png".to_string());
            dev.set_selection(Some(&src));
            self.clip_source.wlr = Some(src);
            return Ok("wlr-data-control");
        }

        fallback_wl_copy(&fallback_slice)?;
        Ok("wl-copy")
    }

    fn copy_text_to_clipboard(
        &mut self,
        text: String,
        qh: &QueueHandle<Self>,
    ) -> Result<&'static str, String> {
        self.ensure_data_devices(qh);
        let fallback_text = text.clone();
        self.clipboard.store_text(text);

        if let (Some(mgr), Some(dev)) = (self.ext_data_mgr.clone(), self.ext_data_dev.clone()) {
            if let Some(old) = self.clip_source.ext.take() {
                old.destroy();
            }
            let src = mgr.create_data_source(qh, ());
            for mime in [
                "text/plain;charset=utf-8",
                "text/plain",
                "UTF8_STRING",
                "STRING",
            ] {
                src.offer(mime.to_string());
            }
            dev.set_selection(Some(&src));
            self.clip_source.ext = Some(src);
            return Ok("ext-data-control");
        }

        if let (Some(mgr), Some(dev)) = (self.wlr_data_mgr.clone(), self.wlr_data_dev.clone()) {
            if let Some(old) = self.clip_source.wlr.take() {
                old.destroy();
            }
            let src = mgr.create_data_source(qh, ());
            for mime in [
                "text/plain;charset=utf-8",
                "text/plain",
                "UTF8_STRING",
                "STRING",
            ] {
                src.offer(mime.to_string());
            }
            dev.set_selection(Some(&src));
            self.clip_source.wlr = Some(src);
            return Ok("wlr-data-control");
        }

        fallback_wl_copy_text(&fallback_text)?;
        Ok("wl-copy")
    }

    fn run_ocr_on_pixmap(
        &mut self,
        pixmap: &Pixmap,
        qh: &QueueHandle<Self>,
    ) -> Result<(String, &'static str), String> {
        let text = run_ocr(pixmap, &self.config.ocr_langs)?;
        let clip = if !text.is_empty() {
            self.copy_text_to_clipboard(text.clone(), qh)?
        } else {
            "none"
        };
        if self.config.show_notifications {
            notify_ocr(&text);
        }
        Ok((text, clip))
    }

    fn capture_active_output(
        &mut self,
        qh: &QueueHandle<Self>,
        eq: &mut EventQueue<Self>,
        timeout_ms: u64,
    ) -> Option<Pixmap> {
        let out_idx = self.active_output_index()?;
        let output = self.outputs[out_idx].output.clone();
        let shm = self.shm.clone()?;

        // Primary: ext_image_copy_capture_v1 + ext_output_image_capture_source_manager_v1
        if let (Some(copy_mgr), Some(out_src_mgr)) =
            (self.ext_copy_mgr.clone(), self.ext_out_src_mgr.clone())
        {
            let cap_id = self.next_cap_id;
            self.next_cap_id += 1;
            let source = out_src_mgr.create_source(&output, qh, ());
            let session = copy_mgr.create_session(
                &source,
                ext_image_copy_capture_manager_v1::Options::empty(),
                qh,
                cap_id,
            );
            self.ext_caps.insert(
                cap_id,
                ExtCapJob {
                    _source: source,
                    session,
                    frame: None,
                    width: 0,
                    height: 0,
                    formats: Vec::new(),
                    shm_buf: None,
                    transform: wl_output::Transform::Normal,
                    done_meta: false,
                    ready: false,
                    failed: false,
                    stopped: false,
                },
            );
            let res = self.pump_ext_captures(&shm, qh, eq, Duration::from_millis(timeout_ms));
            if let Some(pm) = res.into_iter().next().map(|(_, pm)| pm) {
                return Some(pm);
            }
        }

        // Fallback: zwlr_screencopy_manager_v1
        if let Some(sc_mgr) = self.wlr_screencopy_mgr.clone() {
            let cap_id = self.next_cap_id;
            self.next_cap_id += 1;
            let frame = sc_mgr.capture_output(0, &output, qh, cap_id);
            self.wlr_caps.insert(
                cap_id,
                WlrCapJob {
                    frame,
                    width: 0,
                    height: 0,
                    stride: 0,
                    format: None,
                    y_invert: false,
                    buffer_done: false,
                    shm_buf: None,
                    ready: false,
                    failed: false,
                },
            );
            return self.pump_wlr_capture(cap_id, &shm, qh, eq, Duration::from_millis(timeout_ms));
        }

        None
    }

    fn capture_all_toplevels(
        &mut self,
        qh: &QueueHandle<Self>,
        eq: &mut EventQueue<Self>,
    ) -> HashMap<String, Pixmap> {
        let mut results = HashMap::new();
        let (Some(copy_mgr), Some(top_src_mgr), Some(shm)) = (
            self.ext_copy_mgr.clone(),
            self.ext_top_src_mgr.clone(),
            self.shm.clone(),
        ) else {
            return results;
        };

        let mut id_map: HashMap<u64, String> = HashMap::new();
        for entry in &self.ext_toplevels {
            if entry.closed || entry.identifier.is_empty() {
                continue;
            }
            let cap_id = self.next_cap_id;
            self.next_cap_id += 1;
            let source = top_src_mgr.create_source(&entry.handle, qh, ());
            let session = copy_mgr.create_session(
                &source,
                ext_image_copy_capture_manager_v1::Options::empty(),
                qh,
                cap_id,
            );
            self.ext_caps.insert(
                cap_id,
                ExtCapJob {
                    _source: source,
                    session,
                    frame: None,
                    width: 0,
                    height: 0,
                    formats: Vec::new(),
                    shm_buf: None,
                    transform: wl_output::Transform::Normal,
                    done_meta: false,
                    ready: false,
                    failed: false,
                    stopped: false,
                },
            );
            id_map.insert(cap_id, entry.identifier.clone());
        }

        if id_map.is_empty() {
            return results;
        }
        // Wait up to 140ms for all window thumbnails in parallel!
        for (cap_id, pm) in self.pump_ext_captures(&shm, qh, eq, Duration::from_millis(140)) {
            if let Some(ident) = id_map.remove(&cap_id) {
                results.insert(ident, pm);
            }
        }
        results
    }

    fn pump_ext_captures(
        &mut self,
        shm: &wl_shm::WlShm,
        qh: &QueueHandle<Self>,
        eq: &mut EventQueue<Self>,
        budget: Duration,
    ) -> Vec<(u64, Pixmap)> {
        let deadline = Instant::now() + budget;
        let Some(conn) = self.conn.clone() else {
            return Vec::new();
        };
        while !self.ext_caps.is_empty() && Instant::now() < deadline {
            let _ = eq.dispatch_pending(self);

            // Start frame capture for any session whose metadata just completed.
            let ready_meta: Vec<u64> = self
                .ext_caps
                .iter()
                .filter(|(_, j)| j.done_meta && j.frame.is_none() && !j.stopped && !j.failed)
                .map(|(&id, _)| id)
                .collect();
            for id in ready_meta {
                if let Some(job) = self.ext_caps.get_mut(&id) {
                    if let Some(fmt) = pick_preferred_shm_format(&job.formats) {
                        if let Ok(buf) = ShmBuffer::create(
                            shm,
                            qh,
                            job.width,
                            job.height,
                            fmt,
                            BufferSlot::Capture,
                        ) {
                            let frame = job.session.create_frame(qh, id);
                            frame.attach_buffer(&buf.buffer);
                            frame.damage_buffer(0, 0, job.width as i32, job.height as i32);
                            frame.capture();
                            job.shm_buf = Some(buf);
                            job.frame = Some(frame);
                        } else {
                            job.failed = true;
                        }
                    } else {
                        job.failed = true;
                    }
                }
            }

            let all_done = self
                .ext_caps
                .values()
                .all(|j| j.ready || j.failed || j.stopped);
            if all_done {
                break;
            }

            let _ = conn.flush();
            let remain = deadline.saturating_duration_since(Instant::now());
            if remain.is_zero() {
                break;
            }
            if let Some(guard) = eq.prepare_read() {
                let fd = guard.connection_fd();
                let mut fds = [PollFd::new(&fd, PollFlags::IN)];
                let ts = rustix::event::Timespec {
                    tv_sec: remain.as_secs() as i64,
                    tv_nsec: remain.subsec_nanos() as i64,
                };
                let _ = poll(&mut fds, Some(&ts));
                if fds[0].revents().contains(PollFlags::IN) {
                    let _ = guard.read();
                } else {
                    drop(guard);
                }
            }
        }
        let _ = eq.dispatch_pending(self);

        let jobs: Vec<(u64, ExtCapJob)> = self.ext_caps.drain().collect();
        let mut out = Vec::new();
        for (id, job) in jobs {
            if job.ready {
                if let Some(buf) = &job.shm_buf {
                    if let Some(pm) = convert_shm_to_pixmap(
                        buf.data(),
                        buf.width,
                        buf.height,
                        buf.stride,
                        buf.format,
                        job.transform,
                    ) {
                        out.push((id, pm));
                    }
                }
            }
            if let Some(frame) = job.frame {
                frame.destroy();
            }
            job.session.destroy();
            job._source.destroy();
        }
        out
    }

    fn pump_wlr_capture(
        &mut self,
        cap_id: u64,
        shm: &wl_shm::WlShm,
        qh: &QueueHandle<Self>,
        eq: &mut EventQueue<Self>,
        budget: Duration,
    ) -> Option<Pixmap> {
        let deadline = Instant::now() + budget;
        let conn = self.conn.clone()?;
        while Instant::now() < deadline {
            let _ = eq.dispatch_pending(self);
            if let Some(job) = self.wlr_caps.get_mut(&cap_id) {
                if job.buffer_done && job.shm_buf.is_none() && !job.failed {
                    if let Some(fmt) = job.format {
                        if let Ok(buf) = ShmBuffer::create(
                            shm,
                            qh,
                            job.width,
                            job.height,
                            fmt,
                            BufferSlot::Capture,
                        ) {
                            job.frame.copy(&buf.buffer);
                            job.shm_buf = Some(buf);
                        } else {
                            job.failed = true;
                        }
                    } else {
                        job.failed = true;
                    }
                }
                if job.ready || job.failed {
                    break;
                }
            } else {
                break;
            }
            let _ = conn.flush();
            let remain = deadline.saturating_duration_since(Instant::now());
            if remain.is_zero() {
                break;
            }
            if let Some(guard) = eq.prepare_read() {
                let fd = guard.connection_fd();
                let mut fds = [PollFd::new(&fd, PollFlags::IN)];
                let ts = rustix::event::Timespec {
                    tv_sec: remain.as_secs() as i64,
                    tv_nsec: remain.subsec_nanos() as i64,
                };
                let _ = poll(&mut fds, Some(&ts));
                if fds[0].revents().contains(PollFlags::IN) {
                    let _ = guard.read();
                } else {
                    drop(guard);
                }
            }
        }
        let _ = eq.dispatch_pending(self);

        let job = self.wlr_caps.remove(&cap_id)?;
        let res = if job.ready {
            job.shm_buf.as_ref().and_then(|buf| {
                let transform = if job.y_invert {
                    wl_output::Transform::Flipped180
                } else {
                    wl_output::Transform::Normal
                };
                convert_shm_to_pixmap(
                    buf.data(),
                    buf.width,
                    buf.height,
                    if job.stride > 0 {
                        job.stride
                    } else {
                        buf.stride
                    },
                    buf.format,
                    transform,
                )
            })
        } else {
            None
        };
        job.frame.destroy();
        res
    }

    fn open_overview_or_apps(
        &mut self,
        mode: OverlayViewMode,
        qh: &QueueHandle<Self>,
        eq: &mut EventQueue<Self>,
    ) -> Result<(), String> {
        crate::ui::theme::refresh_system_theme(self.config.follow_system_theme);
        self.apps.refresh_if_needed();

        // If already in Overview/AppGrid, just switch mode seamlessly!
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

        // Capture backdrop + live thumbnails BEFORE mapping overlay.
        let backdrop = self.capture_active_output(qh, eq, 350);
        let mut thumbs = if mode == OverlayViewMode::Overview {
            self.capture_all_toplevels(qh, eq)
        } else {
            HashMap::new()
        };

        let raw_windows = self.current_windows();
        let workspaces = self.current_workspaces(&raw_windows);
        let active_ws_ids: Vec<String> = workspaces
            .iter()
            .filter(|w| w.active)
            .map(|w| w.id.clone())
            .collect();
        let monitors: Vec<MonitorInfo> = self.compositor_backend.monitors();
        let active_mon = monitors
            .iter()
            .find(|m| m.focused)
            .or_else(|| monitors.first());
        let monitor_aspect = active_mon
            .map(|m| m.width.max(1) as f32 / m.height.max(1) as f32)
            .or_else(|| {
                self.active_output_index().map(|i| {
                    let o = &self.outputs[i];
                    o.width.max(1) as f32 / o.height.max(1) as f32
                })
            })
            .unwrap_or(16.0 / 10.0);
        let fallback_ws_id = workspaces
            .iter()
            .find(|w| w.active)
            .or_else(|| workspaces.first())
            .map(|w| w.id.clone())
            .unwrap_or_else(|| "1".to_string());

        let mut overview_windows = Vec::with_capacity(raw_windows.len());
        for win in raw_windows {
            let mut thumb = win.stable_id.as_deref().and_then(|sid| thumbs.remove(sid));

            // Match by title/app_id against remaining ext_toplevel captures if stableId differed
            if thumb.is_none() && !thumbs.is_empty() {
                if let Some(ext) = self.ext_toplevels.iter().find(|e| {
                    !e.closed
                        && thumbs.contains_key(&e.identifier)
                        && e.app_id.eq_ignore_ascii_case(&win.app_id)
                        && e.title == win.title
                }) {
                    thumb = thumbs.remove(&ext.identifier);
                }
            }

            // Fallback: crop from live output frame for visible windows on active workspace
            if thumb.is_none()
                && !win.minimized
                && active_ws_ids.contains(&win.workspace_id)
                && win.width > 16
                && win.height > 16
            {
                if let (Some(bg), Some(mon)) = (&backdrop, active_mon) {
                    let sx = bg.width() as f32 / mon.width.max(1) as f32;
                    let sy = bg.height() as f32 / mon.height.max(1) as f32;
                    let rx = ((win.x - mon.x) as f32 * sx).round() as i32;
                    let ry = ((win.y - mon.y) as f32 * sy).round() as i32;
                    let rw = (win.width as f32 * sx).round().max(1.0) as u32;
                    let rh = (win.height as f32 * sy).round().max(1.0) as u32;
                    thumb = crop_pixmap(bg, rx, ry, rw, rh);
                }
            }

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
            overview_windows.push(OverviewWindow {
                info: win,
                thumbnail: thumb,
                icon_name,
                display_ws_id,
            });
        }

        let wallpaper = self.wallpaper_cache.get();
        self.hide_titlebar();
        self.hide_dock();

        self.open_overlay_surface(
            qh,
            eq,
            "strawhat-overview",
            zwlr_layer_surface_v1::KeyboardInteractivity::Exclusive,
        )?;
        self.set_cursor_shape(wp_cursor_shape_device_v1::Shape::Default);
        let mut ov_state = OverviewState::new(
            mode,
            backdrop,
            wallpaper,
            overview_windows,
            workspaces,
            monitor_aspect,
        );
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
        Ok(())
    }

    fn open_switcher(
        &mut self,
        reverse: bool,
        hold: bool,
        qh: &QueueHandle<Self>,
        eq: &mut EventQueue<Self>,
    ) -> Result<(), String> {
        crate::ui::theme::refresh_system_theme(self.config.follow_system_theme);
        self.apps.refresh_if_needed();

        if let ActiveMode::Switcher(sw) = &mut self.active_mode {
            sw.step(reverse);
            self.needs_redraw = true;
            return Ok(());
        }

        let raw_windows = self.current_windows();
        if raw_windows.is_empty() {
            return Ok(());
        }
        let backdrop = self.capture_active_output(qh, eq, 220);
        let mut thumbs = self.capture_all_toplevels(qh, eq);
        let workspaces = self.current_workspaces(&raw_windows);
        let active_ws_ids: Vec<String> = workspaces
            .iter()
            .filter(|w| w.active)
            .map(|w| w.id.clone())
            .collect();
        let monitors: Vec<MonitorInfo> = self.compositor_backend.monitors();
        let active_mon = monitors
            .iter()
            .find(|m| m.focused)
            .or_else(|| monitors.first());
        let fallback_ws_id = workspaces
            .iter()
            .find(|w| w.active)
            .or_else(|| workspaces.first())
            .map(|w| w.id.clone())
            .unwrap_or_else(|| "1".to_string());

        let mut sw_windows = Vec::with_capacity(raw_windows.len());
        for win in raw_windows {
            let mut thumb = win.stable_id.as_deref().and_then(|sid| thumbs.remove(sid));
            if thumb.is_none() && !thumbs.is_empty() {
                if let Some(ext) = self.ext_toplevels.iter().find(|e| {
                    !e.closed
                        && thumbs.contains_key(&e.identifier)
                        && e.app_id.eq_ignore_ascii_case(&win.app_id)
                        && e.title == win.title
                }) {
                    thumb = thumbs.remove(&ext.identifier);
                }
            }
            if thumb.is_none()
                && !win.minimized
                && active_ws_ids.contains(&win.workspace_id)
                && win.width > 16
                && win.height > 16
            {
                if let (Some(bg), Some(mon)) = (&backdrop, active_mon) {
                    let sx = bg.width() as f32 / mon.width.max(1) as f32;
                    let sy = bg.height() as f32 / mon.height.max(1) as f32;
                    let rx = ((win.x - mon.x) as f32 * sx).round() as i32;
                    let ry = ((win.y - mon.y) as f32 * sy).round() as i32;
                    let rw = (win.width as f32 * sx).round().max(1.0) as u32;
                    let rh = (win.height as f32 * sy).round().max(1.0) as u32;
                    thumb = crop_pixmap(bg, rx, ry, rw, rh);
                }
            }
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
            sw_windows.push(SwitcherWindow {
                info: win,
                thumbnail: thumb,
                icon_name,
                display_ws_id,
            });
        }

        self.hide_titlebar();
        self.hide_dock();
        self.open_overlay_surface(
            qh,
            eq,
            "strawhat-switcher",
            zwlr_layer_surface_v1::KeyboardInteractivity::Exclusive,
        )?;
        self.set_cursor_shape(wp_cursor_shape_device_v1::Shape::Default);
        self.active_mode = ActiveMode::Switcher(SwitcherState::new(sw_windows, reverse, hold));
        self.anim_start = None;
        self.ws_anim_start = None;
        self.needs_redraw = true;
        Ok(())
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
        self.hide_titlebar();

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
            if now.duration_since(prev_sw) < Duration::from_millis(300) {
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
                self.last_super_tap = Some(now);
                self.open_overview_or_apps(OverlayViewMode::Overview, qh, eq)?;
            }
            ActiveMode::Overview(ov) => {
                let within_double = self
                    .last_super_tap
                    .map(|t| {
                        now.duration_since(t) <= Duration::from_millis(self.config.double_tap_ms)
                    })
                    .unwrap_or(false);
                if ov.mode == OverlayViewMode::Overview && within_double {
                    self.last_super_tap = None;
                    self.open_overview_or_apps(OverlayViewMode::AppGrid, qh, eq)?;
                } else {
                    self.last_super_tap = None;
                    self.close_overlay();
                }
            }
            ActiveMode::Screenshot(_) | ActiveMode::Magnifier(_) | ActiveMode::Switcher(_) => {
                self.last_super_tap = None;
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
                KeyAction::Tab | KeyAction::Right | KeyAction::Down => {
                    sw.step(false);
                    self.needs_redraw = true;
                }
                KeyAction::ShiftTab | KeyAction::Left | KeyAction::Up => {
                    sw.step(true);
                    self.needs_redraw = true;
                }
                KeyAction::Enter | KeyAction::SuperReleased | KeyAction::SuperTap => {
                    self.commit_switcher();
                }
                KeyAction::Escape => {
                    self.last_switcher_commit = Some(Instant::now());
                    self.close_overlay();
                }
                _ => {}
            },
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
                        ov.selected_index = ov.selected_index.saturating_add(1);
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
                    if !ov.search_query.is_empty() || ov.mode == OverlayViewMode::AppGrid {
                        ov.selected_index = ov.selected_index.saturating_add(1);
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
                    ov.selected_index = ov.selected_index.saturating_add(1);
                    self.needs_redraw = true;
                }
                KeyAction::Left => {
                    ov.search_all_selected = false;
                    if !ov.search_query.is_empty() || ov.mode == OverlayViewMode::AppGrid {
                        ov.selected_index = ov.selected_index.saturating_sub(1);
                    } else if ov.selected_index > 0 {
                        ov.selected_index -= 1;
                    } else if ov.selected_ws_idx > 0 && ov.select_workspace(ov.selected_ws_idx - 1)
                    {
                        self.ws_anim_start = Some(Instant::now());
                    }
                    self.needs_redraw = true;
                }
                KeyAction::Up => {
                    ov.selected_index = ov.selected_index.saturating_sub(1);
                    self.needs_redraw = true;
                }
                KeyAction::PageDown => {
                    if ov.mode == OverlayViewMode::AppGrid && ov.search_query.is_empty() {
                        ov.scroll_by(240.0);
                    } else if ov.select_workspace(ov.selected_ws_idx.saturating_add(1)) {
                        self.ws_anim_start = Some(Instant::now());
                    }
                    self.needs_redraw = true;
                }
                KeyAction::PageUp => {
                    if ov.mode == OverlayViewMode::AppGrid && ov.search_query.is_empty() {
                        ov.scroll_by(-240.0);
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
                    ov.scroll_y = ov.max_scroll_y;
                    self.needs_redraw = true;
                }
                KeyAction::Enter => {
                    self.activate_selected_overview_item();
                }
                KeyAction::SuperTap
                | KeyAction::SuperReleased
                | KeyAction::Undo
                | KeyAction::ScreenshotRegion
                | KeyAction::ScreenshotOcr => {}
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
                self.close_overlay();
                let _ = launch_app(&app);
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
                let list = if ov.viewing_hidden_folder {
                    ov.hidden_app_entries(&self.apps)
                } else {
                    ov.visible_apps(&self.apps)
                };
                if list.is_empty() {
                    return;
                }
                let sel = ov.selected_index.min(list.len() - 1);
                let app = list[sel].1.clone();
                self.close_overlay();
                let _ = launch_app(&app);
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
        self.titlebar_dirty = true;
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
                    if let Some(idx) = sw.hit_test(px, py) {
                        sw.selected = idx;
                        self.commit_switcher();
                    } else {
                        self.last_switcher_commit = Some(Instant::now());
                        self.close_overlay();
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
                    HitTarget::AppMenuPin(_) | HitTarget::AppMenuToggleHide(_)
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
                            self.close_overlay();
                            let _ = launch_app(&app);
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
                            self.close_overlay();
                            let _ = launch_app(&owned);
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
                            ov.mode = match ov.mode {
                                OverlayViewMode::Overview => OverlayViewMode::AppGrid,
                                OverlayViewMode::AppGrid => OverlayViewMode::Overview,
                            };
                            ov.search_query.clear();
                            ov.selected_index = 0;
                            ov.scroll_y = 0.0;
                            self.needs_redraw = true;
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

        // Update animations (overview open + workspace carousel slide)
        if let ActiveMode::Overview(state) = &mut self.active_mode {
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
                let dur = 180.0f32;
                let t = (ws_start.elapsed().as_secs_f32() * 1000.0) / dur;
                let e = ease_out_cubic(t.clamp(0.0, 1.0));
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

        let (pw, ph) = ov.physical_size();
        let scale = ov.scale_num;
        let reuse = ov
            .scratch
            .as_ref()
            .map(|p| p.width() == pw && p.height() == ph)
            .unwrap_or(false);
        if !reuse {
            ov.scratch = Pixmap::new(pw, ph);
        }
        let Some(mut pixmap) = ov.scratch.take() else {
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
                    scale,
                    &mut self.text,
                    &mut self.icons,
                    &self.apps,
                );
            }
            ActiveMode::Switcher(state) => {
                state.render(&mut pixmap, scale, &mut self.text, &mut self.icons);
            }
            ActiveMode::Screenshot(state) => {
                state.render(&mut pixmap, scale, &mut self.text);
            }
            ActiveMode::Magnifier(state) => {
                render_magnifier(&mut pixmap, state);
            }
        }

        let Ok((_, buf)) = ov.buffers.acquire(&shm, qh, pw, ph) else {
            ov.scratch = Some(pixmap);
            return;
        };
        buf.write_pixmap_argb8888(&pixmap);
        ov.scratch = Some(pixmap);

        if let Some(vp) = &ov.viewport {
            vp.set_destination(ov.logical_w as i32, ov.logical_h as i32);
        } else {
            ov.surface.set_buffer_scale(scale.round().max(1.0) as i32);
        }
        ov.surface.attach(Some(&buf.buffer), 0, 0);
        ov.surface.damage_buffer(0, 0, pw as i32, ph as i32);

        if !ov.frame_pending {
            ov.surface.frame(qh, CallbackKind::OverlayFrame);
            ov.frame_pending = true;
            ov.last_commit = Instant::now();
        }
        ov.surface.commit();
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
                let res = self.wm.perform(self.compositor_backend.as_ref(), action);
                self.titlebar_dirty = true;
                self.dock_dirty = true;
                match res {
                    Ok(result) => IpcResponse::ok_data(json!({ "result": result })),
                    Err(e) => IpcResponse::err(e),
                }
            }
            IpcCommand::DragUpdate { x, y } => {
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
                self.titlebar_dirty = true;
                self.dock_dirty = true;
                IpcResponse::ok_data(json!({ "result": result }))
            }
            IpcCommand::OpenApps => {
                match self.open_overview_or_apps(OverlayViewMode::AppGrid, qh, eq) {
                    Ok(()) => IpcResponse::ok_data(json!({ "mode": self.mode_name() })),
                    Err(e) => IpcResponse::err(e),
                }
            }
            IpcCommand::Switcher { reverse, hold } => {
                match self.open_switcher(reverse, hold, qh, eq) {
                    Ok(()) => IpcResponse::ok_data(json!({ "mode": self.mode_name() })),
                    Err(e) => IpcResponse::err(e),
                }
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
                self.hide_titlebar();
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

        // Blink search caret gently when Overview/Search is open
        if let ActiveMode::Overview(ov) = &mut state.active_mode {
            if state.last_caret_toggle.elapsed() >= Duration::from_millis(530) {
                ov.caret_visible = !ov.caret_visible;
                state.last_caret_toggle = Instant::now();
                state.needs_redraw = true;
            }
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

        // Drain Hyprland socket2 events (if connected)
        state.poll_hypr_events();

        if state.pending_open_apps {
            state.pending_open_apps = false;
            let _ = state.open_overview_or_apps(OverlayViewMode::AppGrid, qh, eq);
        }

        // Apply pending Aero Snap preview surface updates from pointer drag
        if let Some(preview_cmd) = state.pending_snap_preview.take() {
            match preview_cmd {
                Some((zone, wa)) => state.show_or_update_snap_preview(qh, eq, zone, wa),
                None => state.hide_snap_preview(),
            }
        }

        // Sync floating window titlebar & desktop dock cleanly whenever compositor state changes
        if state.titlebar_dirty && state.titlebar_drag.is_none() {
            state.titlebar_dirty = false;
            state.sync_titlebar(qh, eq);
        }
        if state.dock_dirty && state.titlebar_drag.is_none() {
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
                140.0
            } else {
                150.0
            };
            let t = (start.elapsed().as_secs_f32() * 1000.0 / dur_ms).clamp(0.0, 1.0);
            let eased = if state.dock_target > 0.5 {
                ease_out_cubic(t)
            } else {
                t * t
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
        if matches!(state.active_mode, ActiveMode::Overview(_)) {
            let next_caret =
                Duration::from_millis(530).saturating_sub(state.last_caret_toggle.elapsed());
            bump(next_caret.as_millis() as i64);
        }
        if state.anim_start.is_some() || state.ws_anim_start.is_some() {
            bump(16);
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
            bump(16);
        }

        let ipc_fd = unsafe { BorrowedFd::borrow_raw(listener.as_raw_fd()) };
        if let Some(guard) = eq.prepare_read() {
            let wl_fd = guard.connection_fd();
            let ts = timeout_ms.map(|ms| rustix::event::Timespec {
                tv_sec: ms / 1000,
                tv_nsec: (ms % 1000) * 1_000_000,
            });
            let (wl_ready, ipc_ready, hypr_ready) = if let Some(hstream) = &state.hypr_events {
                let hfd = unsafe { BorrowedFd::borrow_raw(hstream.as_raw_fd()) };
                let mut fds = [
                    PollFd::new(&wl_fd, PollFlags::IN),
                    PollFd::new(&ipc_fd, PollFlags::IN),
                    PollFd::new(&hfd, PollFlags::IN),
                ];
                let _ = poll(&mut fds, ts.as_ref());
                (
                    fds[0].revents().contains(PollFlags::IN),
                    fds[1].revents().contains(PollFlags::IN),
                    fds[2].revents().contains(PollFlags::IN),
                )
            } else {
                let mut fds = [
                    PollFd::new(&wl_fd, PollFlags::IN),
                    PollFd::new(&ipc_fd, PollFlags::IN),
                ];
                let _ = poll(&mut fds, ts.as_ref());
                (
                    fds[0].revents().contains(PollFlags::IN),
                    fds[1].revents().contains(PollFlags::IN),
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

fn is_titlebar_event(line: &str) -> bool {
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

impl Dispatch<wl_registry::WlRegistry, ()> for AppState {
    fn event(
        state: &mut Self,
        registry: &wl_registry::WlRegistry,
        event: wl_registry::Event,
        _: &(),
        _: &Connection,
        qh: &QueueHandle<Self>,
    ) {
        if let wl_registry::Event::Global {
            name,
            interface,
            version,
        } = event
        {
            match interface.as_str() {
                "wl_compositor" => {
                    state.compositor = Some(registry.bind(name, version.min(6), qh, ()));
                }
                "wl_shm" => {
                    state.shm = Some(registry.bind(name, version.min(2), qh, ()));
                }
                "wl_output" => {
                    let output = registry.bind(name, version.min(4), qh, name);
                    state.outputs.push(OutputEntry {
                        output,
                        name: format!("output-{name}"),
                        scale: 1,
                        width: 1280,
                        height: 800,
                        x: 0,
                        y: 0,
                    });
                }
                "wl_seat" => {
                    if state.seat.is_none() {
                        state.seat = Some(registry.bind(name, version.min(9), qh, ()));
                    }
                }
                "zwlr_layer_shell_v1" => {
                    state.layer_shell = Some(registry.bind(name, version.min(5), qh, ()));
                }
                "wp_cursor_shape_manager_v1" => {
                    state.cursor_shape_mgr = Some(registry.bind(name, version.min(1), qh, ()));
                }
                "wp_viewporter" => {
                    state.viewporter = Some(registry.bind(name, version.min(1), qh, ()));
                }
                "wp_fractional_scale_manager_v1" => {
                    state.frac_scale_mgr = Some(registry.bind(name, version.min(1), qh, ()));
                }
                "ext_foreign_toplevel_list_v1" => {
                    state.ext_toplevel_list = Some(registry.bind(name, version.min(1), qh, ()));
                }
                "zwlr_foreign_toplevel_manager_v1" => {
                    state.wlr_toplevel_mgr = Some(registry.bind(name, version.min(3), qh, ()));
                }
                "ext_workspace_manager_v1" => {
                    state.ext_workspace_mgr = Some(registry.bind(name, version.min(1), qh, ()));
                }
                "ext_image_copy_capture_manager_v1" => {
                    state.ext_copy_mgr = Some(registry.bind(name, version.min(1), qh, ()));
                }
                "ext_output_image_capture_source_manager_v1" => {
                    state.ext_out_src_mgr = Some(registry.bind(name, version.min(1), qh, ()));
                }
                "ext_foreign_toplevel_image_capture_source_manager_v1" => {
                    state.ext_top_src_mgr = Some(registry.bind(name, version.min(1), qh, ()));
                }
                "zwlr_screencopy_manager_v1" => {
                    state.wlr_screencopy_mgr = Some(registry.bind(name, version.min(3), qh, ()));
                }
                "ext_data_control_manager_v1" => {
                    state.ext_data_mgr = Some(registry.bind(name, version.min(1), qh, ()));
                }
                "zwlr_data_control_manager_v1" => {
                    state.wlr_data_mgr = Some(registry.bind(name, version.min(2), qh, ()));
                }
                _ => {}
            }
        }
    }
}

impl Dispatch<wl_output::WlOutput, u32> for AppState {
    fn event(
        state: &mut Self,
        _: &wl_output::WlOutput,
        event: wl_output::Event,
        reg_name: &u32,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let Some(pos) = state.outputs.iter().position(|o| {
            o.output
                .data::<u32>()
                .map(|d| d == reg_name)
                .unwrap_or(false)
        }) {
            let out = &mut state.outputs[pos];
            match event {
                wl_output::Event::Name { name } => out.name = name,
                wl_output::Event::Geometry { x, y, .. } => {
                    out.x = x;
                    out.y = y;
                }
                wl_output::Event::Mode {
                    flags: WEnum::Value(f),
                    width,
                    height,
                    ..
                } if f.contains(wl_output::Mode::Current) => {
                    out.width = width;
                    out.height = height;
                }
                wl_output::Event::Scale { factor } => {
                    out.scale = factor.max(1);
                }
                _ => {}
            }
        }
    }
}

impl Dispatch<wl_buffer::WlBuffer, BufferSlot> for AppState {
    fn event(
        state: &mut Self,
        _: &wl_buffer::WlBuffer,
        event: wl_buffer::Event,
        slot: &BufferSlot,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let wl_buffer::Event::Release = event {
            match *slot {
                BufferSlot::Overlay(idx) => {
                    if let Some(ov) = &mut state.overlay {
                        ov.buffers.release(idx);
                    }
                }
                BufferSlot::Titlebar(idx) => {
                    if let Some(tb) = &mut state.titlebar_surf {
                        tb.buffers.release(idx);
                    }
                }
                BufferSlot::SnapPreview(idx) => {
                    if let Some(sp) = &mut state.snap_preview {
                        sp.buffers.release(idx);
                    }
                }
                BufferSlot::Dock(idx) => {
                    if let Some(d) = &mut state.dock_surf {
                        d.buffers.release(idx);
                    }
                }
                BufferSlot::Capture => {}
            }
        }
    }
}

impl Dispatch<wl_callback::WlCallback, CallbackKind> for AppState {
    fn event(
        state: &mut Self,
        _: &wl_callback::WlCallback,
        event: wl_callback::Event,
        kind: &CallbackKind,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let wl_callback::Event::Done { .. } = event {
            match kind {
                CallbackKind::OverlayFrame => {
                    if let Some(ov) = &mut state.overlay {
                        ov.frame_pending = false;
                    }
                    if state.anim_start.is_some() || state.ws_anim_start.is_some() {
                        state.needs_redraw = true;
                    }
                }
                CallbackKind::DockFrame => {
                    if let Some(d) = &mut state.dock_surf {
                        d.frame_pending = false;
                    }
                    if state.dock_anim_start.is_some() {
                        state.dock_needs_render = true;
                    }
                }
            }
        }
    }
}

impl Dispatch<wl_seat::WlSeat, ()> for AppState {
    fn event(
        state: &mut Self,
        seat: &wl_seat::WlSeat,
        event: wl_seat::Event,
        _: &(),
        _: &Connection,
        qh: &QueueHandle<Self>,
    ) {
        if let wl_seat::Event::Capabilities {
            capabilities: WEnum::Value(caps),
        } = event
        {
            if caps.contains(wl_seat::Capability::Pointer) && state.pointer.is_none() {
                let ptr = seat.get_pointer(qh, ());
                if let Some(mgr) = &state.cursor_shape_mgr {
                    state.cursor_shape_dev = Some(mgr.get_pointer(&ptr, qh, ()));
                }
                state.pointer = Some(ptr);
            }
            if caps.contains(wl_seat::Capability::Keyboard) && state.keyboard_obj.is_none() {
                state.keyboard_obj = Some(seat.get_keyboard(qh, ()));
            }
        }
    }
}

impl Dispatch<wl_pointer::WlPointer, ()> for AppState {
    fn event(
        state: &mut Self,
        _: &wl_pointer::WlPointer,
        event: wl_pointer::Event,
        _: &(),
        _: &Connection,
        qh: &QueueHandle<Self>,
    ) {
        match event {
            wl_pointer::Event::Enter {
                serial,
                surface,
                surface_x,
                surface_y,
            } => {
                state.pointer_enter_serial = serial;
                state.pointer_active = true;
                state.pointer_x = surface_x as f32;
                state.pointer_y = surface_y as f32;
                if state
                    .titlebar_surf
                    .as_ref()
                    .map(|t| t.surface == surface)
                    .unwrap_or(false)
                {
                    state.pointer_surface = PointerSurface::Titlebar;
                    state.set_cursor_shape(wp_cursor_shape_device_v1::Shape::Default);
                } else if state
                    .dock_surf
                    .as_ref()
                    .map(|d| d.surface == surface)
                    .unwrap_or(false)
                {
                    state.pointer_surface = PointerSurface::Dock;
                    state.dock_hovered = true;
                    state.dock_hide_at = None;
                    state.dock_reveal(qh);
                    if !state.config.dock_autohide || state.dock_progress > 0.5 {
                        state.handle_dock_motion(surface_x as f32, surface_y as f32, qh);
                    } else {
                        state.set_cursor_shape(wp_cursor_shape_device_v1::Shape::Default);
                    }
                } else if state
                    .overlay
                    .as_ref()
                    .map(|o| o.surface == surface)
                    .unwrap_or(false)
                {
                    state.pointer_surface = PointerSurface::Overlay;
                    let shape = match state.active_mode {
                        ActiveMode::Screenshot(_) => wp_cursor_shape_device_v1::Shape::Crosshair,
                        _ => wp_cursor_shape_device_v1::Shape::Default,
                    };
                    state.set_cursor_shape(shape);
                } else {
                    state.pointer_surface = PointerSurface::None;
                }
            }
            wl_pointer::Event::Leave { .. } => {
                state.pointer_active = false;
                if let ActiveMode::Screenshot(ss) = &mut state.active_mode {
                    if ss.set_hover(None) {
                        state.needs_redraw = true;
                    }
                }
                if state.titlebar_drag.is_none() {
                    if state.pointer_surface == PointerSurface::Titlebar {
                        if let Some(st) = &mut state.titlebar_state {
                            if st.hover.take().is_some() {
                                state.render_titlebar(qh);
                            }
                        }
                    } else if state.pointer_surface == PointerSurface::Dock {
                        state.dock_hovered = false;
                        if state.dock_state.set_hover(None) {
                            state.render_dock(qh);
                        }
                        state.dock_schedule_hide();
                    }
                    state.pointer_surface = PointerSurface::None;
                }
            }
            wl_pointer::Event::Motion {
                surface_x,
                surface_y,
                ..
            } => {
                state.pointer_x = surface_x as f32;
                state.pointer_y = surface_y as f32;
                if state.pointer_surface == PointerSurface::Titlebar
                    || state.titlebar_drag.is_some()
                {
                    state.handle_titlebar_motion(surface_x as f32, surface_y as f32, qh);
                    return;
                }
                if state.pointer_surface == PointerSurface::Dock {
                    if state.dock_hovered && state.dock_target < 0.5 {
                        state.dock_reveal(qh);
                    }
                    if !state.config.dock_autohide || state.dock_progress > 0.2 {
                        state.handle_dock_motion(surface_x as f32, surface_y as f32, qh);
                    }
                    return;
                }
                let scale = state.overlay.as_ref().map(|o| o.scale_num).unwrap_or(1.0);
                let px = state.pointer_x * scale;
                let py = state.pointer_y * scale;
                match &mut state.active_mode {
                    ActiveMode::Overview(ov) => {
                        let dock_drag_changed = if ov.dock.drag.is_some() {
                            ov.dock.update_drag(px, scale)
                        } else {
                            false
                        };
                        let dock_dragging =
                            ov.dock.drag.as_ref().map(|d| d.active).unwrap_or(false);
                        if let Some(drag) = &mut ov.drag_window {
                            drag.cur_x = px;
                            drag.cur_y = py;
                            let dx = px - drag.start_x;
                            let dy = py - drag.start_y;
                            if !drag.active && (dx * dx + dy * dy).sqrt() > 10.0 * scale {
                                drag.active = true;
                            }
                        }
                        if dock_dragging {
                            state.set_cursor_shape(wp_cursor_shape_device_v1::Shape::Grabbing);
                            if dock_drag_changed {
                                state.needs_redraw = true;
                            }
                        } else {
                            let target = ov.hit_test(px, py);
                            let hover_changed = ov.hover_target.as_ref() != Some(&target);
                            if hover_changed {
                                ov.hover_target = Some(target.clone());
                            }
                            let shape = match target {
                                HitTarget::WindowCard(_)
                                | HitTarget::WindowClose(_)
                                | HitTarget::AppTile(_)
                                | HitTarget::HiddenFolder
                                | HitTarget::HiddenBack
                                | HitTarget::AppMenuPin(_)
                                | HitTarget::AppMenuToggleHide(_)
                                | HitTarget::Dock(_)
                                | HitTarget::WorkspaceThumb(_)
                                | HitTarget::WorkspaceCard(_)
                                | HitTarget::SearchClear
                                | HitTarget::SearchWindowRow(_)
                                | HitTarget::SearchAppRow(_) => {
                                    wp_cursor_shape_device_v1::Shape::Pointer
                                }
                                HitTarget::SearchBar => wp_cursor_shape_device_v1::Shape::Text,
                                HitTarget::Background => wp_cursor_shape_device_v1::Shape::Default,
                            };
                            let should_redraw =
                                hover_changed || ov.drag_window.is_some() || dock_drag_changed;
                            state.set_cursor_shape(shape);
                            if should_redraw {
                                state.needs_redraw = true;
                            }
                        }
                    }
                    ActiveMode::Screenshot(ss) => {
                        let (ov_w, ov_h) = state
                            .overlay
                            .as_ref()
                            .map(|o| o.physical_size())
                            .unwrap_or((ss.frozen.width(), ss.frozen.height()));
                        if ss.dragging_toolbar {
                            ss.update_toolbar_drag(px, py, ov_w as f32, ov_h as f32);
                            state.set_cursor_shape(wp_cursor_shape_device_v1::Shape::Grabbing);
                            state.needs_redraw = true;
                            return;
                        }
                        let hover_hit = if ss.dragging {
                            None
                        } else {
                            ss.hit_test_toolbar(px, py)
                        };
                        if ss.set_hover(hover_hit) {
                            state.needs_redraw = true;
                        }
                        let shape = if hover_hit == Some(ToolbarHit::DragHandle)
                            || (hover_hit.is_none() && ss.is_over_toolbar(px, py))
                        {
                            wp_cursor_shape_device_v1::Shape::Grab
                        } else if hover_hit.is_some() {
                            wp_cursor_shape_device_v1::Shape::Pointer
                        } else {
                            wp_cursor_shape_device_v1::Shape::Crosshair
                        };
                        if ss.dragging {
                            match ss.tool {
                                ScreenshotTool::Select | ScreenshotTool::Ocr => {
                                    ss.current = Some((px, py));
                                }
                                ScreenshotTool::Pen
                                | ScreenshotTool::Arrow
                                | ScreenshotTool::Rect
                                | ScreenshotTool::Highlighter => {
                                    ss.update_draw(px, py, ov_w, ov_h);
                                }
                            }
                            state.needs_redraw = true;
                        }
                        state.set_cursor_shape(shape);
                    }
                    ActiveMode::Switcher(sw) => {
                        let hov = sw.hit_test(px, py);
                        if sw.hover_idx != hov {
                            sw.hover_idx = hov;
                            state.needs_redraw = true;
                        }
                        let shape = if hov.is_some() {
                            wp_cursor_shape_device_v1::Shape::Pointer
                        } else {
                            wp_cursor_shape_device_v1::Shape::Default
                        };
                        state.set_cursor_shape(shape);
                    }
                    ActiveMode::Magnifier(mag) => {
                        mag.pointer_x = px;
                        mag.pointer_y = py;
                        state.needs_redraw = true;
                    }
                    ActiveMode::None => {}
                }
            }
            wl_pointer::Event::Button {
                button,
                state: btn_state,
                ..
            } => {
                let pressed = matches!(btn_state, WEnum::Value(wl_pointer::ButtonState::Pressed));
                if state.pointer_surface == PointerSurface::Titlebar
                    || state.titlebar_drag.is_some()
                {
                    state.handle_titlebar_button(button, pressed, qh);
                    return;
                }
                if state.pointer_surface == PointerSurface::Dock {
                    state.handle_dock_button(button, pressed, qh);
                    return;
                }
                state.handle_pointer_click(button, pressed, qh);
            }
            wl_pointer::Event::Axis {
                axis: WEnum::Value(axis),
                value,
                ..
            } => {
                if let ActiveMode::Overview(ov) = &mut state.active_mode {
                    if ov.mode == OverlayViewMode::AppGrid
                        && ov.search_query.is_empty()
                        && axis == wl_pointer::Axis::VerticalScroll
                    {
                        let ov_scale = state.overlay.as_ref().map(|o| o.scale_num).unwrap_or(1.0);
                        ov.scroll_by((value as f32) * 2.5 * ov_scale);
                        state.needs_redraw = true;
                    } else if ov.mode == OverlayViewMode::Overview
                        && ov.search_query.is_empty()
                        && value.abs() > 1.0
                    {
                        let ok_cool = state
                            .last_ws_wheel
                            .map(|t| t.elapsed() >= Duration::from_millis(140))
                            .unwrap_or(true);
                        if ok_cool {
                            state.last_ws_wheel = Some(Instant::now());
                            let next = if value > 0.0 {
                                ov.selected_ws_idx.saturating_add(1)
                            } else {
                                ov.selected_ws_idx.saturating_sub(1)
                            };
                            if ov.select_workspace(next) {
                                state.ws_anim_start = Some(Instant::now());
                                state.needs_redraw = true;
                            }
                        }
                    }
                }
            }
            _ => {}
        }
    }
}

impl Dispatch<wl_keyboard::WlKeyboard, ()> for AppState {
    fn event(
        state: &mut Self,
        _: &wl_keyboard::WlKeyboard,
        event: wl_keyboard::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            wl_keyboard::Event::Keymap {
                format: WEnum::Value(wl_keyboard::KeymapFormat::XkbV1),
                fd,
                size,
            } => {
                state.kb.on_keymap(fd, size);
            }
            wl_keyboard::Event::Modifiers {
                mods_depressed,
                mods_latched,
                mods_locked,
                group,
                ..
            } => {
                state
                    .kb
                    .on_modifiers(mods_depressed, mods_latched, mods_locked, group);
                if let ActiveMode::Switcher(sw) = &mut state.active_mode {
                    if state.kb.is_super_down() {
                        sw.saw_super_held = true;
                    } else if sw.saw_super_held
                        || (sw.hold_mode
                            && !sw.got_initial_mods
                            && sw.opened_at.elapsed() < Duration::from_millis(500))
                    {
                        state.pending_actions.push(KeyAction::SuperReleased);
                    }
                    sw.got_initial_mods = true;
                }
            }
            wl_keyboard::Event::RepeatInfo { rate, delay } => {
                state.kb.on_repeat_info(rate, delay);
            }
            wl_keyboard::Event::Key {
                key,
                state: key_state,
                ..
            } => {
                let pressed = matches!(key_state, WEnum::Value(wl_keyboard::KeyState::Pressed));
                if let Some(action) = state.kb.on_key(key, pressed) {
                    state.pending_actions.push(action);
                }
            }
            wl_keyboard::Event::Leave { .. } => {
                state.kb.clear_held();
            }
            _ => {}
        }
    }
}

impl Dispatch<zwlr_layer_surface_v1::ZwlrLayerSurfaceV1, ()> for AppState {
    fn event(
        state: &mut Self,
        surface: &zwlr_layer_surface_v1::ZwlrLayerSurfaceV1,
        event: zwlr_layer_surface_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            zwlr_layer_surface_v1::Event::Configure {
                serial,
                width,
                height,
            } => {
                surface.ack_configure(serial);
                if state
                    .overlay
                    .as_ref()
                    .map(|o| &o.layer == surface)
                    .unwrap_or(false)
                {
                    if let Some(ov) = &mut state.overlay {
                        if width > 0 {
                            ov.logical_w = width;
                        }
                        if height > 0 {
                            ov.logical_h = height;
                        }
                        ov.configured = true;
                    }
                    state.needs_redraw = true;
                } else if state
                    .titlebar_surf
                    .as_ref()
                    .map(|t| &t.layer == surface)
                    .unwrap_or(false)
                {
                    if let Some(tb) = &mut state.titlebar_surf {
                        if width > 0 {
                            tb.logical_w = width;
                        }
                        if height > 0 {
                            tb.logical_h = height;
                        }
                        tb.configured = true;
                    }
                } else if state
                    .snap_preview
                    .as_ref()
                    .map(|s| &s.layer == surface)
                    .unwrap_or(false)
                {
                    if let Some(sp) = &mut state.snap_preview {
                        if width > 0 {
                            sp.logical_w = width;
                        }
                        if height > 0 {
                            sp.logical_h = height;
                        }
                        sp.configured = true;
                    }
                } else if state
                    .dock_surf
                    .as_ref()
                    .map(|d| &d.layer == surface)
                    .unwrap_or(false)
                {
                    if let Some(d) = &mut state.dock_surf {
                        if width > 0 {
                            d.logical_w = width;
                        }
                        if height > 0 {
                            d.logical_h = height;
                        }
                        d.configured = true;
                    }
                }
            }
            zwlr_layer_surface_v1::Event::Closed => {
                if state
                    .overlay
                    .as_ref()
                    .map(|o| &o.layer == surface)
                    .unwrap_or(false)
                {
                    if let Some(ov) = &mut state.overlay {
                        ov.closed_by_compositor = true;
                    }
                } else if state
                    .titlebar_surf
                    .as_ref()
                    .map(|t| &t.layer == surface)
                    .unwrap_or(false)
                {
                    if let Some(tb) = &mut state.titlebar_surf {
                        tb.closed_by_compositor = true;
                    }
                } else if state
                    .snap_preview
                    .as_ref()
                    .map(|s| &s.layer == surface)
                    .unwrap_or(false)
                {
                    state.snap_preview = None;
                } else if state
                    .dock_surf
                    .as_ref()
                    .map(|d| &d.layer == surface)
                    .unwrap_or(false)
                {
                    if let Some(d) = &mut state.dock_surf {
                        d.closed_by_compositor = true;
                    }
                }
            }
            _ => {}
        }
    }
}

impl Dispatch<wp_fractional_scale_v1::WpFractionalScaleV1, FracScaleTarget> for AppState {
    fn event(
        state: &mut Self,
        _: &wp_fractional_scale_v1::WpFractionalScaleV1,
        event: wp_fractional_scale_v1::Event,
        target: &FracScaleTarget,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let wp_fractional_scale_v1::Event::PreferredScale { scale } = event {
            let s = state
                .config
                .ui_scale
                .filter(|v| v.is_finite() && *v > 0.0)
                .map(|v| v.clamp(0.75, 3.0))
                .unwrap_or_else(|| (scale as f32 / 120.0).clamp(1.0, 4.0));
            match target {
                FracScaleTarget::Overlay => {
                    if let Some(ov) = &mut state.overlay {
                        if (ov.scale_num - s).abs() > 0.01 {
                            ov.scale_num = s;
                            state.needs_redraw = true;
                        }
                    }
                }
                FracScaleTarget::Dock => {
                    if let Some(d) = &mut state.dock_surf {
                        if (d.scale_num - s).abs() > 0.01 {
                            d.scale_num = s;
                            state.dock_needs_render = true;
                        }
                    }
                }
                FracScaleTarget::Titlebar => {
                    if let Some(tb) = &mut state.titlebar_surf {
                        if (tb.scale_num - s).abs() > 0.01 {
                            tb.scale_num = s;
                            state.titlebar_dirty = true;
                        }
                    }
                }
            }
        }
    }
}

impl Dispatch<ext_foreign_toplevel_list_v1::ExtForeignToplevelListV1, ()> for AppState {
    fn event(
        state: &mut Self,
        _: &ext_foreign_toplevel_list_v1::ExtForeignToplevelListV1,
        event: ext_foreign_toplevel_list_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let ext_foreign_toplevel_list_v1::Event::Toplevel { toplevel } = event {
            state.ext_toplevels.push(ExtToplevelEntry {
                handle: toplevel,
                identifier: String::new(),
                title: String::new(),
                app_id: String::new(),
                closed: false,
            });
        }
    }

    wayland_client::event_created_child!(AppState, ext_foreign_toplevel_list_v1::ExtForeignToplevelListV1, [
        ext_foreign_toplevel_list_v1::EVT_TOPLEVEL_OPCODE => (ext_foreign_toplevel_handle_v1::ExtForeignToplevelHandleV1, ()),
    ]);
}

impl Dispatch<ext_foreign_toplevel_handle_v1::ExtForeignToplevelHandleV1, ()> for AppState {
    fn event(
        state: &mut Self,
        proxy: &ext_foreign_toplevel_handle_v1::ExtForeignToplevelHandleV1,
        event: ext_foreign_toplevel_handle_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        let Some(entry) = state.ext_toplevels.iter_mut().find(|e| &e.handle == proxy) else {
            return;
        };
        match event {
            ext_foreign_toplevel_handle_v1::Event::Identifier { identifier } => {
                entry.identifier = identifier;
            }
            ext_foreign_toplevel_handle_v1::Event::Title { title } => {
                entry.title = title;
            }
            ext_foreign_toplevel_handle_v1::Event::AppId { app_id } => {
                entry.app_id = app_id;
            }
            ext_foreign_toplevel_handle_v1::Event::Closed => {
                entry.closed = true;
                entry.handle.destroy();
            }
            _ => {}
        }
        state.ext_toplevels.retain(|e| !e.closed);
        state.dock_dirty = true;
    }
}

impl Dispatch<zwlr_foreign_toplevel_manager_v1::ZwlrForeignToplevelManagerV1, ()> for AppState {
    fn event(
        state: &mut Self,
        _: &zwlr_foreign_toplevel_manager_v1::ZwlrForeignToplevelManagerV1,
        event: zwlr_foreign_toplevel_manager_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let zwlr_foreign_toplevel_manager_v1::Event::Toplevel { toplevel } = event {
            state.wlr_toplevels.push(WlrToplevelEntry {
                handle: toplevel,
                title: String::new(),
                app_id: String::new(),
                activated: false,
                closed: false,
            });
        }
    }

    wayland_client::event_created_child!(AppState, zwlr_foreign_toplevel_manager_v1::ZwlrForeignToplevelManagerV1, [
        zwlr_foreign_toplevel_manager_v1::EVT_TOPLEVEL_OPCODE => (zwlr_foreign_toplevel_handle_v1::ZwlrForeignToplevelHandleV1, ()),
    ]);
}

impl Dispatch<zwlr_foreign_toplevel_handle_v1::ZwlrForeignToplevelHandleV1, ()> for AppState {
    fn event(
        state: &mut Self,
        proxy: &zwlr_foreign_toplevel_handle_v1::ZwlrForeignToplevelHandleV1,
        event: zwlr_foreign_toplevel_handle_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        let Some(entry) = state.wlr_toplevels.iter_mut().find(|e| &e.handle == proxy) else {
            return;
        };
        match event {
            zwlr_foreign_toplevel_handle_v1::Event::Title { title } => entry.title = title,
            zwlr_foreign_toplevel_handle_v1::Event::AppId { app_id } => entry.app_id = app_id,
            zwlr_foreign_toplevel_handle_v1::Event::State { state: raw } => {
                // zwlr_foreign_toplevel_handle_v1::State::Activated == 2u32 LE
                entry.activated = raw
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .any(|&c| u32::from_ne_bytes(c) == 2);
            }
            zwlr_foreign_toplevel_handle_v1::Event::Closed => {
                entry.closed = true;
                entry.handle.destroy();
            }
            _ => {}
        }
        state.wlr_toplevels.retain(|e| !e.closed);
        state.dock_dirty = true;
    }
}

impl Dispatch<ext_workspace_manager_v1::ExtWorkspaceManagerV1, ()> for AppState {
    fn event(
        state: &mut Self,
        _: &ext_workspace_manager_v1::ExtWorkspaceManagerV1,
        event: ext_workspace_manager_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let ext_workspace_manager_v1::Event::Workspace { workspace } = event {
            state.ext_workspaces.push(ExtWorkspaceEntry {
                handle: workspace,
                id: String::new(),
                name: String::new(),
                active: false,
                removed: false,
            });
        }
    }

    wayland_client::event_created_child!(AppState, ext_workspace_manager_v1::ExtWorkspaceManagerV1, [
        ext_workspace_manager_v1::EVT_WORKSPACE_GROUP_OPCODE => (ext_workspace_group_handle_v1::ExtWorkspaceGroupHandleV1, ()),
        ext_workspace_manager_v1::EVT_WORKSPACE_OPCODE => (ext_workspace_handle_v1::ExtWorkspaceHandleV1, ()),
    ]);
}

impl Dispatch<ext_workspace_handle_v1::ExtWorkspaceHandleV1, ()> for AppState {
    fn event(
        state: &mut Self,
        proxy: &ext_workspace_handle_v1::ExtWorkspaceHandleV1,
        event: ext_workspace_handle_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        let Some(entry) = state.ext_workspaces.iter_mut().find(|e| &e.handle == proxy) else {
            return;
        };
        match event {
            ext_workspace_handle_v1::Event::Id { id } => entry.id = id,
            ext_workspace_handle_v1::Event::Name { name } => entry.name = name,
            ext_workspace_handle_v1::Event::State {
                state: WEnum::Value(st),
            } => {
                entry.active = st.contains(ext_workspace_handle_v1::State::Active);
            }
            ext_workspace_handle_v1::Event::Removed => {
                entry.removed = true;
                entry.handle.destroy();
            }
            _ => {}
        }
        state.ext_workspaces.retain(|e| !e.removed);
    }
}

impl Dispatch<ext_image_copy_capture_session_v1::ExtImageCopyCaptureSessionV1, u64> for AppState {
    fn event(
        state: &mut Self,
        _: &ext_image_copy_capture_session_v1::ExtImageCopyCaptureSessionV1,
        event: ext_image_copy_capture_session_v1::Event,
        cap_id: &u64,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        let Some(job) = state.ext_caps.get_mut(cap_id) else {
            return;
        };
        match event {
            ext_image_copy_capture_session_v1::Event::BufferSize { width, height } => {
                job.width = width;
                job.height = height;
            }
            ext_image_copy_capture_session_v1::Event::ShmFormat {
                format: WEnum::Value(fmt),
            } => {
                job.formats.push(fmt);
            }
            ext_image_copy_capture_session_v1::Event::Done => {
                job.done_meta = true;
            }
            ext_image_copy_capture_session_v1::Event::Stopped => {
                job.stopped = true;
            }
            _ => {}
        }
    }
}

impl Dispatch<ext_image_copy_capture_frame_v1::ExtImageCopyCaptureFrameV1, u64> for AppState {
    fn event(
        state: &mut Self,
        _: &ext_image_copy_capture_frame_v1::ExtImageCopyCaptureFrameV1,
        event: ext_image_copy_capture_frame_v1::Event,
        cap_id: &u64,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        let Some(job) = state.ext_caps.get_mut(cap_id) else {
            return;
        };
        match event {
            ext_image_copy_capture_frame_v1::Event::Transform {
                transform: WEnum::Value(t),
            } => {
                job.transform = t;
            }
            ext_image_copy_capture_frame_v1::Event::Ready => {
                job.ready = true;
            }
            ext_image_copy_capture_frame_v1::Event::Failed { .. } => {
                job.failed = true;
            }
            _ => {}
        }
    }
}

impl Dispatch<zwlr_screencopy_frame_v1::ZwlrScreencopyFrameV1, u64> for AppState {
    fn event(
        state: &mut Self,
        _: &zwlr_screencopy_frame_v1::ZwlrScreencopyFrameV1,
        event: zwlr_screencopy_frame_v1::Event,
        cap_id: &u64,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        let Some(job) = state.wlr_caps.get_mut(cap_id) else {
            return;
        };
        match event {
            zwlr_screencopy_frame_v1::Event::Buffer {
                format: WEnum::Value(fmt),
                width,
                height,
                stride,
            } => {
                if job.format.is_none()
                    || pick_preferred_shm_format(&[fmt]).is_some()
                        && matches!(fmt, wl_shm::Format::Xrgb8888 | wl_shm::Format::Argb8888)
                {
                    job.width = width;
                    job.height = height;
                    job.stride = stride;
                    job.format = Some(fmt);
                }
            }
            zwlr_screencopy_frame_v1::Event::Flags {
                flags: WEnum::Value(f),
            } => {
                job.y_invert = f.contains(zwlr_screencopy_frame_v1::Flags::YInvert);
            }
            zwlr_screencopy_frame_v1::Event::BufferDone => {
                job.buffer_done = true;
            }
            zwlr_screencopy_frame_v1::Event::Ready { .. } => {
                job.ready = true;
            }
            zwlr_screencopy_frame_v1::Event::Failed => {
                job.failed = true;
            }
            _ => {}
        }
    }
}

impl Dispatch<ext_data_control_device_v1::ExtDataControlDeviceV1, ()> for AppState {
    fn event(
        _: &mut Self,
        _: &ext_data_control_device_v1::ExtDataControlDeviceV1,
        event: ext_data_control_device_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        // Destroy incoming selection offers we don't need to prevent proxy leaks.
        match event {
            ext_data_control_device_v1::Event::Selection { id: Some(offer) }
            | ext_data_control_device_v1::Event::PrimarySelection { id: Some(offer) } => {
                offer.destroy();
            }
            _ => {}
        }
    }

    wayland_client::event_created_child!(AppState, ext_data_control_device_v1::ExtDataControlDeviceV1, [
        ext_data_control_device_v1::EVT_DATA_OFFER_OPCODE => (ext_data_control_offer_v1::ExtDataControlOfferV1, ()),
    ]);
}

impl Dispatch<ext_data_control_source_v1::ExtDataControlSourceV1, ()> for AppState {
    fn event(
        state: &mut Self,
        proxy: &ext_data_control_source_v1::ExtDataControlSourceV1,
        event: ext_data_control_source_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            ext_data_control_source_v1::Event::Send { mime_type, fd } => {
                state.clipboard.send_to_fd(&mime_type, fd);
            }
            ext_data_control_source_v1::Event::Cancelled => {
                if state.clip_source.ext.as_ref() == Some(proxy) {
                    state.clip_source.ext = None;
                    state.clipboard.clear();
                }
                proxy.destroy();
            }
            _ => {}
        }
    }
}

impl Dispatch<zwlr_data_control_device_v1::ZwlrDataControlDeviceV1, ()> for AppState {
    fn event(
        _: &mut Self,
        _: &zwlr_data_control_device_v1::ZwlrDataControlDeviceV1,
        event: zwlr_data_control_device_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            zwlr_data_control_device_v1::Event::Selection { id: Some(offer) }
            | zwlr_data_control_device_v1::Event::PrimarySelection { id: Some(offer) } => {
                offer.destroy();
            }
            _ => {}
        }
    }

    wayland_client::event_created_child!(AppState, zwlr_data_control_device_v1::ZwlrDataControlDeviceV1, [
        zwlr_data_control_device_v1::EVT_DATA_OFFER_OPCODE => (zwlr_data_control_offer_v1::ZwlrDataControlOfferV1, ()),
    ]);
}

impl Dispatch<zwlr_data_control_source_v1::ZwlrDataControlSourceV1, ()> for AppState {
    fn event(
        state: &mut Self,
        proxy: &zwlr_data_control_source_v1::ZwlrDataControlSourceV1,
        event: zwlr_data_control_source_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            zwlr_data_control_source_v1::Event::Send { mime_type, fd } => {
                state.clipboard.send_to_fd(&mime_type, fd);
            }
            zwlr_data_control_source_v1::Event::Cancelled => {
                if state.clip_source.wlr.as_ref() == Some(proxy) {
                    state.clip_source.wlr = None;
                    state.clipboard.clear();
                }
                proxy.destroy();
            }
            _ => {}
        }
    }
}

delegate_noop!(AppState: ignore wl_compositor::WlCompositor);
delegate_noop!(AppState: ignore wl_region::WlRegion);
delegate_noop!(AppState: ignore wl_shm::WlShm);
delegate_noop!(AppState: ignore wl_shm_pool::WlShmPool);
delegate_noop!(AppState: ignore wl_surface::WlSurface);
delegate_noop!(AppState: ignore zwlr_layer_shell_v1::ZwlrLayerShellV1);
delegate_noop!(AppState: ignore wp_cursor_shape_manager_v1::WpCursorShapeManagerV1);
delegate_noop!(AppState: ignore wp_cursor_shape_device_v1::WpCursorShapeDeviceV1);
delegate_noop!(AppState: ignore wp_viewporter::WpViewporter);
delegate_noop!(AppState: ignore wp_viewport::WpViewport);
delegate_noop!(AppState: ignore wp_fractional_scale_manager_v1::WpFractionalScaleManagerV1);
delegate_noop!(AppState: ignore ext_image_copy_capture_manager_v1::ExtImageCopyCaptureManagerV1);
delegate_noop!(AppState: ignore ext_output_image_capture_source_manager_v1::ExtOutputImageCaptureSourceManagerV1);
delegate_noop!(AppState: ignore ext_foreign_toplevel_image_capture_source_manager_v1::ExtForeignToplevelImageCaptureSourceManagerV1);
delegate_noop!(AppState: ignore ext_image_capture_source_v1::ExtImageCaptureSourceV1);
delegate_noop!(AppState: ignore zwlr_screencopy_manager_v1::ZwlrScreencopyManagerV1);
delegate_noop!(AppState: ignore ext_data_control_manager_v1::ExtDataControlManagerV1);
delegate_noop!(AppState: ignore ext_data_control_offer_v1::ExtDataControlOfferV1);
delegate_noop!(AppState: ignore zwlr_data_control_manager_v1::ZwlrDataControlManagerV1);
delegate_noop!(AppState: ignore zwlr_data_control_offer_v1::ZwlrDataControlOfferV1);
delegate_noop!(AppState: ignore ext_workspace_group_handle_v1::ExtWorkspaceGroupHandleV1);
