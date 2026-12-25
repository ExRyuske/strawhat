use super::*;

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
                "zwlr_virtual_pointer_manager_v1" => {
                    state.vp_mgr = Some(registry.bind(name, version.min(2), qh, ()));
                }
                "zwp_virtual_keyboard_manager_v1" => {
                    state.vk_mgr = Some(registry.bind(name, version.min(1), qh, ()));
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
                BufferSlot::AiOverlay(idx) => {
                    if let Some(a) = &mut state.ai_overlay_surf {
                        a.buffers.release(idx);
                    }
                }
                BufferSlot::AiPrompt(idx) => {
                    if let Some(a) = &mut state.ai_prompt_surf {
                        a.buffers.release(idx);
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
                    .ai_prompt_surf
                    .as_ref()
                    .map(|p| p.surface == surface)
                    .unwrap_or(false)
                {
                    state.pointer_surface = PointerSurface::AiPrompt;
                    state.set_cursor_shape(wp_cursor_shape_device_v1::Shape::Default);
                } else if state
                    .overlay
                    .as_ref()
                    .map(|o| o.surface == surface)
                    .unwrap_or(false)
                {
                    state.pointer_surface = PointerSurface::Overlay;
                    let shape = match &mut state.active_mode {
                        ActiveMode::Screenshot(_) => wp_cursor_shape_device_v1::Shape::Crosshair,
                        ActiveMode::Switcher(sw) => {
                            let scale = state.overlay.as_ref().map(|o| o.scale_num).unwrap_or(1.0);
                            let hov = sw.hit_test(state.pointer_x * scale, state.pointer_y * scale);
                            if sw.hover != hov {
                                sw.hover = hov;
                                state.needs_redraw = true;
                            }
                            if hov.is_some() {
                                wp_cursor_shape_device_v1::Shape::Pointer
                            } else {
                                wp_cursor_shape_device_v1::Shape::Default
                            }
                        }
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
                if state.pointer_surface == PointerSurface::Dock {
                    state.dock_hovered = false;
                    if state.dock_state.set_hover(None) {
                        state.render_dock(qh);
                    }
                    state.dock_schedule_hide();
                }
                state.pointer_surface = PointerSurface::None;
            }
            wl_pointer::Event::Motion {
                surface_x,
                surface_y,
                ..
            } => {
                state.pointer_x = surface_x as f32;
                state.pointer_y = surface_y as f32;
                if state.pointer_surface == PointerSurface::AiPrompt {
                    state.handle_ai_prompt_motion(surface_x as f32, surface_y as f32);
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
                                | HitTarget::AppMenuNewWindow(_)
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
                        if sw.hover != hov {
                            sw.hover = hov;
                            state.needs_redraw = true;
                        }
                        let shape = if hov.is_some() {
                            wp_cursor_shape_device_v1::Shape::Pointer
                        } else {
                            wp_cursor_shape_device_v1::Shape::Default
                        };
                        state.set_cursor_shape(shape);
                    }
                    ActiveMode::Settings(st) => {
                        let hov = st.hit_test(px, py);
                        if st.hover != hov {
                            st.hover = hov.clone();
                            state.needs_redraw = true;
                        }
                        let shape = match hov {
                            Some(SettingsHit::AiTextField(_)) => {
                                wp_cursor_shape_device_v1::Shape::Text
                            }
                            Some(_) => wp_cursor_shape_device_v1::Shape::Pointer,
                            None => wp_cursor_shape_device_v1::Shape::Default,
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
                if state.pointer_surface == PointerSurface::AiPrompt {
                    state.handle_ai_prompt_button(button, pressed);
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
                if let ActiveMode::Settings(st) = &mut state.active_mode {
                    if axis == wl_pointer::Axis::VerticalScroll {
                        st.open_dropdown = None;
                        let ov_scale = state.overlay.as_ref().map(|o| o.scale_num).unwrap_or(1.0);
                        st.scroll_by((value as f32) * 2.5 * ov_scale);
                        state.needs_redraw = true;
                    }
                } else if let ActiveMode::Overview(ov) = &mut state.active_mode {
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
                            .map(|t| t.elapsed() >= Duration::from_millis(100))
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
                    if state.kb.is_hold_mod_down(sw.hold_mod) {
                        sw.saw_hold_held = true;
                    } else if sw.saw_hold_held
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
                let recording_id = match &state.active_mode {
                    ActiveMode::Settings(st) => st.recording_id.clone(),
                    _ => None,
                };
                if let Some(id) = recording_id {
                    if let Some(res) = state.kb.record_shortcut(key, pressed) {
                        match res {
                            Ok(binding) => {
                                state.apply_recorded_shortcut(&id, binding);
                            }
                            Err(()) => {
                                if let ActiveMode::Settings(st) = &mut state.active_mode {
                                    st.cancel_recording();
                                    st.set_status(crate::i18n::tr("Отменено", "Cancelled"), false);
                                    state.needs_redraw = true;
                                }
                            }
                        }
                    }
                    return;
                }
                if state.ai.hud.prompt_open && matches!(state.active_mode, ActiveMode::None) {
                    if let Some(action) = state.kb.on_key(key, pressed) {
                        state.handle_ai_prompt_key(action);
                    }
                    return;
                }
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
                } else if state
                    .ai_overlay_surf
                    .as_ref()
                    .map(|a| &a.layer == surface)
                    .unwrap_or(false)
                {
                    if let Some(a) = &mut state.ai_overlay_surf {
                        if width > 0 {
                            a.logical_w = width;
                        }
                        if height > 0 {
                            a.logical_h = height;
                        }
                        a.configured = true;
                    }
                    state.ai_overlay_dirty = true;
                } else if state
                    .ai_prompt_surf
                    .as_ref()
                    .map(|a| &a.layer == surface)
                    .unwrap_or(false)
                {
                    if let Some(a) = &mut state.ai_prompt_surf {
                        if width > 0 {
                            a.logical_w = width;
                        }
                        if height > 0 {
                            a.logical_h = height;
                        }
                        a.configured = true;
                    }
                    state.ai_overlay_dirty = true;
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
                } else if state
                    .ai_overlay_surf
                    .as_ref()
                    .map(|a| &a.layer == surface)
                    .unwrap_or(false)
                {
                    if let Some(a) = &mut state.ai_overlay_surf {
                        a.closed_by_compositor = true;
                    }
                } else if state
                    .ai_prompt_surf
                    .as_ref()
                    .map(|a| &a.layer == surface)
                    .unwrap_or(false)
                {
                    state.ai.hud.prompt_open = false;
                    state.ai_prompt_surf = None;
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
            let s = (scale as f32 / 120.0).clamp(1.0, 4.0);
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
                FracScaleTarget::AiOverlay => {
                    if let Some(a) = &mut state.ai_overlay_surf {
                        if (a.scale_num - s).abs() > 0.01 {
                            a.scale_num = s;
                            state.ai_overlay_dirty = true;
                        }
                    }
                }
                FracScaleTarget::AiPrompt => {
                    if let Some(a) = &mut state.ai_prompt_surf {
                        if (a.scale_num - s).abs() > 0.01 {
                            a.scale_num = s;
                            state.ai_overlay_dirty = true;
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
                let closed_id = entry.identifier.clone();
                entry.closed = true;
                entry.handle.destroy();
                if !closed_id.is_empty() {
                    state.on_window_closed_external(&closed_id);
                }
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
delegate_noop!(AppState: ignore wayland_protocols_wlr::virtual_pointer::v1::client::zwlr_virtual_pointer_manager_v1::ZwlrVirtualPointerManagerV1);
delegate_noop!(AppState: ignore wayland_protocols_wlr::virtual_pointer::v1::client::zwlr_virtual_pointer_v1::ZwlrVirtualPointerV1);
delegate_noop!(AppState: ignore wayland_protocols_misc::zwp_virtual_keyboard_v1::client::zwp_virtual_keyboard_manager_v1::ZwpVirtualKeyboardManagerV1);
delegate_noop!(AppState: ignore wayland_protocols_misc::zwp_virtual_keyboard_v1::client::zwp_virtual_keyboard_v1::ZwpVirtualKeyboardV1);
