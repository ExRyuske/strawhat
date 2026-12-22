use super::*;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum CallbackKind {
    OverlayFrame,
    DockFrame,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum FracScaleTarget {
    Overlay,
    Dock,
    Titlebar,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum PointerSurface {
    None,
    Overlay,
    Titlebar,
    Dock,
}

pub(super) struct OutputEntry {
    pub(super) output: wl_output::WlOutput,
    pub(super) name: String,
    pub(super) scale: i32,
    pub(super) width: i32,
    pub(super) height: i32,
    pub(super) x: i32,
    pub(super) y: i32,
}

pub(super) struct ExtToplevelEntry {
    pub(super) handle: ext_foreign_toplevel_handle_v1::ExtForeignToplevelHandleV1,
    pub(super) identifier: String,
    pub(super) title: String,
    pub(super) app_id: String,
    pub(super) closed: bool,
}

pub(super) struct WlrToplevelEntry {
    pub(super) handle: zwlr_foreign_toplevel_handle_v1::ZwlrForeignToplevelHandleV1,
    pub(super) title: String,
    pub(super) app_id: String,
    pub(super) activated: bool,
    pub(super) closed: bool,
}

pub(super) struct ExtWorkspaceEntry {
    pub(super) handle: ext_workspace_handle_v1::ExtWorkspaceHandleV1,
    pub(super) id: String,
    pub(super) name: String,
    pub(super) active: bool,
    pub(super) removed: bool,
}

pub(super) struct ExtCapJob {
    pub(super) _source: ext_image_capture_source_v1::ExtImageCaptureSourceV1,
    pub(super) session: ext_image_copy_capture_session_v1::ExtImageCopyCaptureSessionV1,
    pub(super) frame: Option<ext_image_copy_capture_frame_v1::ExtImageCopyCaptureFrameV1>,
    pub(super) width: u32,
    pub(super) height: u32,
    pub(super) formats: Vec<wl_shm::Format>,
    pub(super) shm_buf: Option<ShmBuffer>,
    pub(super) transform: wl_output::Transform,
    pub(super) done_meta: bool,
    pub(super) ready: bool,
    pub(super) failed: bool,
    pub(super) stopped: bool,
}

pub(super) struct WlrCapJob {
    pub(super) frame: zwlr_screencopy_frame_v1::ZwlrScreencopyFrameV1,
    pub(super) width: u32,
    pub(super) height: u32,
    pub(super) stride: u32,
    pub(super) format: Option<wl_shm::Format>,
    pub(super) y_invert: bool,
    pub(super) buffer_done: bool,
    pub(super) shm_buf: Option<ShmBuffer>,
    pub(super) ready: bool,
    pub(super) failed: bool,
}

pub(super) struct LayerSurfaceBuf {
    pub(super) surface: wl_surface::WlSurface,
    pub(super) layer: zwlr_layer_surface_v1::ZwlrLayerSurfaceV1,
    pub(super) viewport: Option<wp_viewport::WpViewport>,
    pub(super) frac_scale: Option<wp_fractional_scale_v1::WpFractionalScaleV1>,
    pub(super) buffers: DoubleBuffer,
    pub(super) scratch: Option<Pixmap>,
    pub(super) logical_w: u32,
    pub(super) logical_h: u32,
    pub(super) scale_num: f32,
    pub(super) configured: bool,
    pub(super) closed_by_compositor: bool,
    pub(super) frame_pending: bool,
    pub(super) last_commit: Instant,
}

impl LayerSurfaceBuf {
    #[allow(clippy::too_many_arguments)]
    pub(super) fn create(
        compositor: &wl_compositor::WlCompositor,
        layer_shell: &zwlr_layer_shell_v1::ZwlrLayerShellV1,
        viewporter: Option<&wp_viewporter::WpViewporter>,
        frac_scale_mgr: Option<&wp_fractional_scale_manager_v1::WpFractionalScaleManagerV1>,
        frac_target: Option<FracScaleTarget>,
        wl_out: Option<&wl_output::WlOutput>,
        layer_level: zwlr_layer_shell_v1::Layer,
        namespace: &str,
        anchor: zwlr_layer_surface_v1::Anchor,
        exclusive_zone: i32,
        interactivity: zwlr_layer_surface_v1::KeyboardInteractivity,
        size: (u32, u32),
        margins: Option<(i32, i32, i32, i32)>,
        click_through: bool,
        logical_w: u32,
        logical_h: u32,
        initial_scale: f32,
        qh: &QueueHandle<AppState>,
    ) -> Self {
        let surface = compositor.create_surface(qh, ());
        if click_through {
            let empty_region = compositor.create_region(qh, ());
            surface.set_input_region(Some(&empty_region));
            empty_region.destroy();
        }
        let viewport = viewporter.map(|vp| vp.get_viewport(&surface, qh, ()));
        let frac_scale = match (frac_scale_mgr, frac_target) {
            (Some(fm), Some(tgt)) => Some(fm.get_fractional_scale(&surface, qh, tgt)),
            _ => None,
        };
        let layer = layer_shell.get_layer_surface(
            &surface,
            wl_out,
            layer_level,
            namespace.to_string(),
            qh,
            (),
        );
        layer.set_anchor(anchor);
        layer.set_exclusive_zone(exclusive_zone);
        layer.set_keyboard_interactivity(interactivity);
        layer.set_size(size.0, size.1);
        if let Some((t, r, b, l)) = margins {
            layer.set_margin(t, r, b, l);
        }
        surface.commit();
        Self {
            surface,
            layer,
            viewport,
            frac_scale,
            buffers: DoubleBuffer::new(),
            scratch: None,
            logical_w,
            logical_h,
            scale_num: initial_scale,
            configured: false,
            closed_by_compositor: false,
            frame_pending: false,
            last_commit: Instant::now() - Duration::from_millis(100),
        }
    }

    pub(super) fn physical_size(&self) -> (u32, u32) {
        let pw = ((self.logical_w as f32) * self.scale_num).round().max(1.0) as u32;
        let ph = ((self.logical_h as f32) * self.scale_num).round().max(1.0) as u32;
        (pw, ph)
    }

    pub(super) fn take_scratch(&mut self, pw: u32, ph: u32) -> Option<Pixmap> {
        let reuse = self
            .scratch
            .as_ref()
            .map(|p| p.width() == pw && p.height() == ph)
            .unwrap_or(false);
        if !reuse {
            self.scratch = Pixmap::new(pw, ph);
        }
        self.scratch.take()
    }

    pub(super) fn commit_pixmap(
        &mut self,
        shm: &wl_shm::WlShm,
        qh: &QueueHandle<AppState>,
        pixmap: &Pixmap,
        slot: fn(usize) -> BufferSlot,
        frame_cb: Option<CallbackKind>,
    ) -> bool {
        let (pw, ph) = (pixmap.width(), pixmap.height());
        let Ok((_, buf)) = self.buffers.acquire_with(shm, qh, pw, ph, slot) else {
            return false;
        };
        buf.write_pixmap_argb8888(pixmap);
        if let Some(vp) = &self.viewport {
            vp.set_destination(self.logical_w as i32, self.logical_h as i32);
        } else {
            self.surface
                .set_buffer_scale(self.scale_num.round().max(1.0) as i32);
        }
        self.surface.attach(Some(&buf.buffer), 0, 0);
        self.surface.damage_buffer(0, 0, pw as i32, ph as i32);
        if let Some(kind) = frame_cb {
            if !self.frame_pending {
                self.surface.frame(qh, kind);
                self.frame_pending = true;
                self.last_commit = Instant::now();
            }
        }
        self.surface.commit();
        true
    }

    pub(super) fn attach_reusable(&mut self, buffers: DoubleBuffer, scratch: Option<Pixmap>) {
        self.buffers = buffers;
        self.scratch = scratch;
    }

    pub(super) fn into_reusable(mut self) -> (DoubleBuffer, Option<Pixmap>) {
        self.surface.attach(None, 0, 0);
        self.surface.commit();
        if let Some(fs) = self.frac_scale.take() {
            fs.destroy();
        }
        if let Some(vp) = self.viewport.take() {
            vp.destroy();
        }
        self.layer.destroy();
        self.surface.destroy();
        (self.buffers, self.scratch)
    }

    pub(super) fn destroy(mut self) {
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

pub(super) struct TitlebarDrag {
    pub(super) window: WindowInfo,
    pub(super) grab_dx: i32,
    pub(super) grab_dy: i32,
    pub(super) start_gx: i32,
    pub(super) start_gy: i32,
    pub(super) dragging: bool,
    pub(super) torn_off: bool,
    pub(super) last_move: Instant,
    pub(super) snap_zone: Option<SnapState>,
}

pub(super) struct MagnifierState {
    pub(super) frozen: Pixmap,
    pub(super) factor: f64,
    pub(super) pointer_x: f32,
    pub(super) pointer_y: f32,
}

#[allow(clippy::large_enum_variant)]
pub(super) enum ActiveMode {
    None,
    Overview(OverviewState),
    Switcher(SwitcherState),
    Settings(SettingsState),
    Screenshot(ScreenshotState),
    Magnifier(MagnifierState),
}

pub(super) struct PendingClipSource {
    pub(super) ext: Option<ext_data_control_source_v1::ExtDataControlSourceV1>,
    pub(super) wlr: Option<zwlr_data_control_source_v1::ZwlrDataControlSourceV1>,
}

pub(super) struct WindowSnapshot {
    pub(super) info: WindowInfo,
    pub(super) thumbnail: Option<Pixmap>,
    pub(super) icon_name: Option<String>,
    pub(super) display_ws_id: String,
}
