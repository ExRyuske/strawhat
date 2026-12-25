use super::*;
use crate::ai::{AiToMain, MainToAi};
use crate::ui::assistant::{render_ai_overlay, render_ai_prompt_bar, AiPromptHit};
use crate::wayland::virtual_input::parse_button;

impl AppState {
    pub(super) fn sync_ai_surfaces(&mut self, qh: &QueueHandle<Self>, eq: &mut EventQueue<Self>) {
        // Auto-expire finished response message
        if let Some(exp) = self.ai.hud.response_expires_at {
            if Instant::now() >= exp && !self.ai.hud.busy && !self.ai.hud.wake_active {
                self.ai.hud.response_expires_at = None;
                self.ai.hud.response_text.clear();
                self.ai.hud.status_line.clear();
                self.ai_overlay_dirty = true;
            }
        }

        let need_overlay = self.ai.hud.has_overlay_visuals();
        if !need_overlay {
            if let Some(surf) = self.ai_overlay_surf.take() {
                surf.destroy();
            }
        } else if self.ai_overlay_surf.is_none() {
            if let (Some(compositor), Some(layer_shell)) =
                (self.compositor.clone(), self.layer_shell.clone())
            {
                let out_idx = self.active_output_index();
                let wl_out = out_idx.map(|i| self.outputs[i].output.clone());
                let initial_scale = self.effective_output_scale(out_idx);
                let (fw, fh) = out_idx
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
                // ALWAYS click-through (empty input region) & KeyboardInteractivity::None -> 0 input lag!
                self.ai_overlay_surf = Some(LayerSurfaceBuf::create(
                    &compositor,
                    &layer_shell,
                    self.viewporter.as_ref(),
                    self.frac_scale_mgr.as_ref(),
                    Some(FracScaleTarget::AiOverlay),
                    wl_out.as_ref(),
                    zwlr_layer_shell_v1::Layer::Overlay,
                    "strawhat-ai-overlay",
                    Anchor::Top | Anchor::Bottom | Anchor::Left | Anchor::Right,
                    -1,
                    zwlr_layer_surface_v1::KeyboardInteractivity::None,
                    (0, 0),
                    None,
                    true,
                    fw,
                    fh,
                    initial_scale,
                    qh,
                ));
                let deadline = Instant::now() + Duration::from_millis(120);
                while Instant::now() < deadline {
                    let _ = eq.roundtrip(self);
                    if self
                        .ai_overlay_surf
                        .as_ref()
                        .map(|s| s.configured || s.closed_by_compositor)
                        .unwrap_or(true)
                    {
                        break;
                    }
                }
                self.ai_overlay_dirty = true;
            }
        }

        let need_prompt = self.ai.hud.prompt_open;
        if !need_prompt {
            if let Some(surf) = self.ai_prompt_surf.take() {
                surf.destroy();
            }
            if self.pointer_surface == PointerSurface::AiPrompt {
                self.pointer_surface = PointerSurface::None;
            }
            self.ai_prompt_hits.clear();
        } else if self.ai_prompt_surf.is_none() {
            if let (Some(compositor), Some(layer_shell)) =
                (self.compositor.clone(), self.layer_shell.clone())
            {
                let out_idx = self.active_output_index();
                let wl_out = out_idx.map(|i| self.outputs[i].output.clone());
                let initial_scale = self.effective_output_scale(out_idx);
                let out_w = out_idx
                    .map(|i| (self.outputs[i].width / self.outputs[i].scale.max(1)).max(320) as u32)
                    .unwrap_or(1280);
                let bar_w = 380u32.min(out_w.saturating_sub(28)).max(280);
                let bar_h = 40u32;
                use zwlr_layer_surface_v1::Anchor;
                self.ai_prompt_surf = Some(LayerSurfaceBuf::create(
                    &compositor,
                    &layer_shell,
                    self.viewporter.as_ref(),
                    self.frac_scale_mgr.as_ref(),
                    Some(FracScaleTarget::AiPrompt),
                    wl_out.as_ref(),
                    zwlr_layer_shell_v1::Layer::Overlay,
                    "strawhat-ai-prompt",
                    Anchor::Top | Anchor::Right,
                    -1,
                    zwlr_layer_surface_v1::KeyboardInteractivity::Exclusive,
                    (bar_w, bar_h),
                    Some((12, 14, 0, 0)),
                    false,
                    bar_w,
                    bar_h,
                    initial_scale,
                    qh,
                ));
                let deadline = Instant::now() + Duration::from_millis(120);
                while Instant::now() < deadline {
                    let _ = eq.roundtrip(self);
                    if self
                        .ai_prompt_surf
                        .as_ref()
                        .map(|s| s.configured || s.closed_by_compositor)
                        .unwrap_or(true)
                    {
                        break;
                    }
                }
                self.ai_overlay_dirty = true;
            }
        }

        if self.ai_overlay_dirty {
            self.ai_overlay_dirty = false;
            self.render_ai_surfaces(qh);
        }
    }

    pub(super) fn render_ai_surfaces(&mut self, qh: &QueueHandle<Self>) {
        let Some(shm) = self.shm.clone() else {
            return;
        };
        if let Some(surf) = self.ai_overlay_surf.as_mut() {
            if surf.configured && !surf.closed_by_compositor {
                let (pw, ph) = surf.physical_size();
                let scale = surf.scale_num.max(1.0);
                if let Some(mut pm) = surf.take_scratch(pw, ph) {
                    render_ai_overlay(
                        &mut pm,
                        scale,
                        &mut self.text,
                        &self.ai.hud,
                        self.config.ai.hud_text_enabled,
                    );
                    surf.commit_pixmap(&shm, qh, &pm, BufferSlot::AiOverlay, None);
                    surf.scratch = Some(pm);
                }
            }
        }
        if let Some(surf) = self.ai_prompt_surf.as_mut() {
            if surf.configured && !surf.closed_by_compositor {
                let (pw, ph) = surf.physical_size();
                let scale = surf.scale_num.max(1.0);
                if let Some(mut pm) = surf.take_scratch(pw, ph) {
                    self.ai_prompt_hits = render_ai_prompt_bar(
                        &mut pm,
                        scale,
                        &mut self.text,
                        &self.ai.hud,
                        self.ai_prompt_hover,
                    );
                    surf.commit_pixmap(&shm, qh, &pm, BufferSlot::AiPrompt, None);
                    surf.scratch = Some(pm);
                }
            }
        }
    }

    pub(super) fn toggle_ai_prompt(&mut self) {
        self.ai.hud.prompt_open = !self.ai.hud.prompt_open;
        if self.ai.hud.prompt_open {
            self.ai.hud.caret_visible = true;
            self.last_caret_toggle = Instant::now();
        }
        self.ai_overlay_dirty = true;
    }

    pub(super) fn handle_ai_prompt_motion(&mut self, sx: f32, sy: f32) {
        let scale = self
            .ai_prompt_surf
            .as_ref()
            .map(|p| p.scale_num.max(1.0))
            .unwrap_or(1.0);
        let px = sx * scale;
        let py = sy * scale;
        let hit = self
            .ai_prompt_hits
            .iter()
            .rev()
            .find(|(r, _)| r.contains(px, py))
            .map(|(_, h)| *h);
        if self.ai_prompt_hover != hit {
            self.ai_prompt_hover = hit;
            self.ai_overlay_dirty = true;
        }
        let shape = match hit {
            Some(AiPromptHit::Input) => wp_cursor_shape_device_v1::Shape::Text,
            Some(_) => wp_cursor_shape_device_v1::Shape::Pointer,
            None => wp_cursor_shape_device_v1::Shape::Default,
        };
        self.set_cursor_shape(shape);
    }

    pub(super) fn handle_ai_prompt_button(&mut self, button: u32, pressed: bool) {
        if !pressed || button != 272 {
            return;
        }
        let scale = self
            .ai_prompt_surf
            .as_ref()
            .map(|p| p.scale_num.max(1.0))
            .unwrap_or(1.0);
        let px = self.pointer_x * scale;
        let py = self.pointer_y * scale;
        let hit = self
            .ai_prompt_hits
            .iter()
            .rev()
            .find(|(r, _)| r.contains(px, py))
            .map(|(_, h)| *h);
        match hit {
            Some(AiPromptHit::Close) => {
                self.ai.hud.prompt_open = false;
                self.ai_overlay_dirty = true;
            }
            Some(AiPromptHit::Clear) => {
                self.ai.hud.clear_visuals();
                self.ai_overlay_dirty = true;
            }
            Some(AiPromptHit::Mic) => {
                if self.ai.is_voice_running() {
                    self.ai.stop_voice();
                } else {
                    self.ai.start_voice(self.config.ai.clone());
                }
                self.ai_overlay_dirty = true;
            }
            Some(AiPromptHit::Stop) => {
                self.ai.stop_agent();
                self.ai.hud.status_line = crate::i18n::tr("Остановлено", "Stopped").to_string();
                self.ai.hud.response_expires_at = Some(Instant::now() + Duration::from_secs(4));
                self.ai_overlay_dirty = true;
            }
            Some(AiPromptHit::Send) => {
                let prompt = std::mem::take(&mut self.ai.hud.prompt_text);
                self.ai.hud.prompt_all_selected = false;
                if !prompt.trim().is_empty() {
                    self.ai.hud.prompt_open = false;
                    self.ai.start_task(self.config.ai.clone(), prompt);
                }
                self.ai_overlay_dirty = true;
            }
            Some(AiPromptHit::Input) | None => {}
        }
    }

    pub(super) fn handle_ai_prompt_key(&mut self, action: KeyAction) {
        match action {
            KeyAction::Escape => {
                if self.ai.hud.busy {
                    self.ai.stop_agent();
                }
                self.ai.hud.prompt_open = false;
                self.ai_overlay_dirty = true;
            }
            KeyAction::Enter => {
                let prompt = std::mem::take(&mut self.ai.hud.prompt_text);
                self.ai.hud.prompt_all_selected = false;
                if !prompt.trim().is_empty() {
                    self.ai.hud.prompt_open = false;
                    self.ai.start_task(self.config.ai.clone(), prompt);
                }
                self.ai_overlay_dirty = true;
            }
            KeyAction::SelectAll => {
                if !self.ai.hud.prompt_text.is_empty() {
                    self.ai.hud.prompt_all_selected = true;
                    self.ai_overlay_dirty = true;
                }
            }
            KeyAction::Backspace => {
                if self.ai.hud.prompt_all_selected {
                    self.ai.hud.prompt_text.clear();
                    self.ai.hud.prompt_all_selected = false;
                } else {
                    self.ai.hud.prompt_text.pop();
                }
                self.ai_overlay_dirty = true;
            }
            KeyAction::ClearLine => {
                self.ai.hud.prompt_text.clear();
                self.ai.hud.prompt_all_selected = false;
                self.ai_overlay_dirty = true;
            }
            KeyAction::DeleteWord => {
                let trimmed = self.ai.hud.prompt_text.trim_end().to_string();
                if let Some(pos) = trimmed.rfind(char::is_whitespace) {
                    self.ai.hud.prompt_text = trimmed[..pos + 1].to_string();
                } else {
                    self.ai.hud.prompt_text.clear();
                }
                self.ai_overlay_dirty = true;
            }
            KeyAction::Paste => {
                if let Some(pasted) = crate::wayland::clipboard::read_clipboard_text() {
                    if self.ai.hud.prompt_all_selected {
                        self.ai.hud.prompt_text.clear();
                        self.ai.hud.prompt_all_selected = false;
                    }
                    self.ai.hud.prompt_text.push_str(&pasted);
                    self.ai.hud.caret_visible = true;
                    self.last_caret_toggle = Instant::now();
                    self.ai_overlay_dirty = true;
                }
            }
            KeyAction::Char(s) => {
                if self.ai.hud.prompt_all_selected {
                    self.ai.hud.prompt_text.clear();
                    self.ai.hud.prompt_all_selected = false;
                }
                self.ai.hud.prompt_text.push_str(&s);
                self.ai.hud.caret_visible = true;
                self.last_caret_toggle = Instant::now();
                self.ai_overlay_dirty = true;
            }
            _ => {}
        }
    }

    fn current_output_extent(&self) -> (u32, u32) {
        self.active_output_index()
            .map(|i| {
                let o = &self.outputs[i];
                let sc = o.scale.max(1);
                (
                    (o.width / sc).max(320) as u32,
                    (o.height / sc).max(200) as u32,
                )
            })
            .unwrap_or((1280, 800))
    }

    pub(super) fn drain_ai_events(&mut self, qh: &QueueHandle<Self>, eq: &mut EventQueue<Self>) {
        self.ai.drain_wakeup();
        let mut events = Vec::new();
        while let Ok(ev) = self.ai.to_main_rx.try_recv() {
            events.push(ev);
        }
        if events.is_empty() {
            return;
        }
        let (ext_w, ext_h) = self.current_output_extent();
        for ev in events {
            match ev {
                AiToMain::NeedScreenshot => {
                    // Temporarily hide AI overlay/prompt only? Actually keep annotations visible? Better hide prompt only.
                    let had_ov = self.ai_overlay_surf.take();
                    if let Some(s) = had_ov {
                        s.destroy();
                    }
                    let _ = eq.roundtrip(self);
                    let pm_opt = self.capture_active_output(qh, eq, 650);
                    self.ai_overlay_dirty = true;
                    if let (Some(tx), Some(pixmap)) = (self.ai.to_ai_tx.clone(), pm_opt) {
                        let (w, h) = (pixmap.width(), pixmap.height());
                        let _ = tx.send(MainToAi::Screenshot {
                            pixmap,
                            width: w,
                            height: h,
                        });
                    }
                }
                AiToMain::DrawAnnotations(items) => {
                    self.ai.hud.annotations.extend(items);
                    self.ai_overlay_dirty = true;
                }
                AiToMain::ClearAnnotations => {
                    self.ai.hud.annotations.clear();
                    self.ai_overlay_dirty = true;
                }
                AiToMain::SetCursor {
                    x,
                    y,
                    clicking,
                    label,
                } => {
                    self.ai.hud.ai_cursor.visible = true;
                    self.ai.hud.ai_cursor.x = x;
                    self.ai.hud.ai_cursor.y = y;
                    self.ai.hud.ai_cursor.clicking = clicking;
                    self.ai.hud.ai_cursor.label = label;
                    if clicking {
                        self.ai.hud.ai_cursor.last_click = Some(Instant::now());
                    }
                    self.ai_overlay_dirty = true;
                }
                AiToMain::HideCursor => {
                    self.ai.hud.ai_cursor.visible = false;
                    self.ai.hud.ai_cursor.clicking = false;
                    self.ai_overlay_dirty = true;
                }
                AiToMain::PointerMove { x, y } => {
                    self.virtual_input.ensure_wayland(
                        self.vp_mgr.as_ref(),
                        self.vk_mgr.as_ref(),
                        self.seat.as_ref(),
                        qh,
                    );
                    let res = self.virtual_input.move_abs(x, y, ext_w, ext_h);
                    let msg = match res {
                        Ok(()) => format!("moved to {x},{y}"),
                        Err(e) => e,
                    };
                    if let Some(tx) = &self.ai.to_ai_tx {
                        let _ = tx.send(MainToAi::ActionResult(msg));
                    }
                }
                AiToMain::PointerClick {
                    x,
                    y,
                    button,
                    double,
                } => {
                    self.virtual_input.ensure_wayland(
                        self.vp_mgr.as_ref(),
                        self.vk_mgr.as_ref(),
                        self.seat.as_ref(),
                        qh,
                    );
                    let restore = if self.config.ai.restore_cursor {
                        self.compositor_backend.cursor_pos()
                    } else {
                        None
                    };
                    let btn = parse_button(&button);
                    let res = if double {
                        self.virtual_input
                            .double_click_at(x, y, ext_w, ext_h, restore)
                    } else {
                        self.virtual_input
                            .click_at(x, y, ext_w, ext_h, btn, restore)
                    };
                    if let Some(c) = &self.conn {
                        let _ = c.flush();
                    }
                    let msg = match res {
                        Ok(()) => format!("clicked {x},{y} ({button})"),
                        Err(e) => e,
                    };
                    if let Some(tx) = &self.ai.to_ai_tx {
                        let _ = tx.send(MainToAi::ActionResult(msg));
                    }
                }
                AiToMain::PointerDrag { x1, y1, x2, y2 } => {
                    self.virtual_input.ensure_wayland(
                        self.vp_mgr.as_ref(),
                        self.vk_mgr.as_ref(),
                        self.seat.as_ref(),
                        qh,
                    );
                    let restore = if self.config.ai.restore_cursor {
                        self.compositor_backend.cursor_pos()
                    } else {
                        None
                    };
                    let res = self
                        .virtual_input
                        .drag(x1, y1, x2, y2, ext_w, ext_h, restore);
                    let msg = match res {
                        Ok(()) => format!("dragged {x1},{y1}->{x2},{y2}"),
                        Err(e) => e,
                    };
                    if let Some(tx) = &self.ai.to_ai_tx {
                        let _ = tx.send(MainToAi::ActionResult(msg));
                    }
                }
                AiToMain::PointerScroll { x, y, dy } => {
                    self.virtual_input.ensure_wayland(
                        self.vp_mgr.as_ref(),
                        self.vk_mgr.as_ref(),
                        self.seat.as_ref(),
                        qh,
                    );
                    let restore = if self.config.ai.restore_cursor {
                        self.compositor_backend.cursor_pos()
                    } else {
                        None
                    };
                    let res = self
                        .virtual_input
                        .scroll_at(x, y, ext_w, ext_h, dy, restore);
                    let msg = match res {
                        Ok(()) => format!("scrolled {dy}"),
                        Err(e) => e,
                    };
                    if let Some(tx) = &self.ai.to_ai_tx {
                        let _ = tx.send(MainToAi::ActionResult(msg));
                    }
                }
                AiToMain::TypeText(text) => {
                    self.virtual_input.ensure_wayland(
                        self.vp_mgr.as_ref(),
                        self.vk_mgr.as_ref(),
                        self.seat.as_ref(),
                        qh,
                    );
                    let res = if text.is_ascii() && text.len() <= 80 {
                        self.virtual_input.type_ascii(&text)
                    } else {
                        // Full Unicode/Cyrillic support via Wayland clipboard + Ctrl+V
                        match self.copy_text_to_clipboard(text.clone(), qh) {
                            Ok(_) => {
                                if let Some(c) = &self.conn {
                                    let _ = c.flush();
                                }
                                let active_app = self
                                    .compositor_backend
                                    .active_window()
                                    .map(|w| w.app_id.to_ascii_lowercase())
                                    .unwrap_or_default();
                                let is_term = active_app.contains("alacritty")
                                    || active_app.contains("kitty")
                                    || active_app.contains("foot")
                                    || active_app.contains("konsole")
                                    || active_app.contains("ghostty")
                                    || active_app.contains("terminal");
                                let combo = if is_term { "Ctrl+Shift+V" } else { "Ctrl+V" };
                                self.virtual_input.key_combo(combo)
                            }
                            Err(e) => Err(e),
                        }
                    };
                    let msg = match res {
                        Ok(()) => format!("typed {} chars", text.chars().count()),
                        Err(e) => e,
                    };
                    if let Some(tx) = &self.ai.to_ai_tx {
                        let _ = tx.send(MainToAi::ActionResult(msg));
                    }
                }
                AiToMain::KeyPress(combo) => {
                    self.virtual_input.ensure_wayland(
                        self.vp_mgr.as_ref(),
                        self.vk_mgr.as_ref(),
                        self.seat.as_ref(),
                        qh,
                    );
                    let res = self.virtual_input.key_combo(&combo);
                    let msg = match res {
                        Ok(()) => format!("pressed {combo}"),
                        Err(e) => e,
                    };
                    if let Some(tx) = &self.ai.to_ai_tx {
                        let _ = tx.send(MainToAi::ActionResult(msg));
                    }
                }
                AiToMain::FocusWindow(query) => {
                    let ql = query.to_ascii_lowercase();
                    let found = self.current_windows().into_iter().find(|w| {
                        w.id.eq_ignore_ascii_case(&query)
                            || w.title.to_ascii_lowercase().contains(&ql)
                            || w.app_id.to_ascii_lowercase().contains(&ql)
                    });
                    let msg = if let Some(w) = found {
                        match self.focus_window(&w) {
                            Ok(()) => format!("focused {}", w.title),
                            Err(e) => e,
                        }
                    } else {
                        format!("window matching '{query}' not found")
                    };
                    if let Some(tx) = &self.ai.to_ai_tx {
                        let _ = tx.send(MainToAi::ActionResult(msg));
                    }
                }
                AiToMain::LaunchApp(name) => {
                    let nl = name.to_ascii_lowercase();
                    let app = self
                        .apps
                        .find_by_id(&name)
                        .or_else(|| {
                            self.apps
                                .apps()
                                .iter()
                                .find(|a| a.name.to_ascii_lowercase().contains(&nl))
                        })
                        .cloned();
                    let msg = if let Some(a) = app {
                        match launch_app(&a) {
                            Ok(()) => format!("launched {}", a.name),
                            Err(e) => e,
                        }
                    } else {
                        format!("app '{name}' not found")
                    };
                    if let Some(tx) = &self.ai.to_ai_tx {
                        let _ = tx.send(MainToAi::ActionResult(msg));
                    }
                }
                AiToMain::Status(s) => {
                    self.ai.hud.status_line = s;
                    self.ai_overlay_dirty = true;
                }
                AiToMain::Message(m) => {
                    self.ai.hud.response_text = m;
                    self.ai_overlay_dirty = true;
                }
                AiToMain::Finished(m) => {
                    self.ai.hud.busy = false;
                    self.ai.hud.ai_cursor.visible = false;
                    self.ai.hud.ai_cursor.clicking = false;
                    self.ai.to_ai_tx = None;
                    if !m.trim().is_empty() {
                        self.ai.hud.response_text = m;
                    }
                    self.ai.hud.status_line = crate::i18n::tr("Готово", "Done").to_string();
                    self.ai.hud.response_expires_at =
                        Some(Instant::now() + Duration::from_secs(12));
                    self.ai_overlay_dirty = true;
                }
                AiToMain::Error(e) => {
                    self.ai.hud.busy = false;
                    self.ai.hud.ai_cursor.visible = false;
                    self.ai.to_ai_tx = None;
                    self.ai.hud.status_line = crate::i18n::tr("Ошибка ИИ", "AI Error").to_string();
                    self.ai.hud.response_text = e;
                    self.ai.hud.response_expires_at =
                        Some(Instant::now() + Duration::from_secs(10));
                    self.ai_overlay_dirty = true;
                }
                AiToMain::VoiceWake => {
                    self.ai.hud.wake_active = true;
                    self.ai.hud.status_line = crate::i18n::tr("Слушаю…", "Listening…").to_string();
                    self.ai_overlay_dirty = true;
                }
                AiToMain::VoiceCommand(cmd) => {
                    self.ai.hud.wake_active = false;
                    self.ai.start_task(self.config.ai.clone(), cmd);
                    self.ai_overlay_dirty = true;
                }
                AiToMain::VoiceStatus(s) => {
                    self.ai.hud.status_line = s;
                    self.ai_overlay_dirty = true;
                }
            }
        }
    }

    pub(super) fn apply_wpe_config_now(&mut self) {
        if !self.config.wallpaper_engine.enabled || self.config.wallpaper_engine.bg.is_empty() {
            let _ = crate::wallpaper_engine::stop_wallpaper();
            return;
        }
        let bg = self.config.wallpaper_engine.bg.clone();
        let mons: Vec<String> = self
            .outputs
            .iter()
            .map(|o| o.name.clone())
            .filter(|n| !n.is_empty())
            .collect();
        let props = self
            .config
            .wallpaper_engine
            .properties
            .get(&bg)
            .cloned()
            .unwrap_or_default();
        match crate::wallpaper_engine::apply_wallpaper_plan(
            &bg,
            &mons,
            &self.config.wallpaper_engine.monitors,
            self.config.wallpaper_engine.fps,
            self.config.wallpaper_engine.volume,
            self.config.wallpaper_engine.silent,
            &self.config.wallpaper_engine.scaling,
            self.config.wallpaper_engine.pause_on_fullscreen,
            &props,
            &self.config.wallpaper_engine.extra_args,
        ) {
            Ok(_pid) => {
                if let Some(item) = crate::wallpaper_engine::find_item(&bg) {
                    std::thread::spawn(move || {
                        let _ = crate::wallpaper_engine::extract_hd_frame_if_video(&item);
                    });
                }
            }
            Err(err) => {
                eprintln!("strawhat: wallpaper apply failed: {err}");
            }
        }
    }

    pub(super) fn sync_from_steam_wpe_now(&mut self) -> Result<String, String> {
        let install = crate::wallpaper_engine::find_steam_wpe_install_dir().ok_or_else(|| {
            crate::i18n::tr(
                "Steam Wallpaper Engine не найден",
                "Steam Wallpaper Engine not found",
            )
            .to_string()
        })?;
        let cfg_path = install.join("config.json");
        self.wpe_steam_config_path = cfg_path.is_file().then_some(cfg_path.clone());
        let st = crate::wallpaper_engine::parse_steam_wpe_config(&cfg_path, &install).ok_or_else(
            || {
                crate::i18n::tr(
                    "Не удалось прочитать config.json Wallpaper Engine",
                    "Failed to read Wallpaper Engine config.json",
                )
                .to_string()
            },
        )?;
        self.apply_steam_wpe_state(st);
        let msg = if self.config.wallpaper_engine.enabled
            && !self.config.wallpaper_engine.bg.is_empty()
        {
            format!(
                "{}: {}",
                crate::i18n::tr("Синхронизировано", "Synced"),
                self.config.wallpaper_engine.bg
            )
        } else {
            crate::i18n::tr(
                "Настройки Wallpaper Engine обновлены",
                "Wallpaper Engine settings synced",
            )
            .to_string()
        };
        Ok(msg)
    }

    fn apply_steam_wpe_state(&mut self, st: crate::wallpaper_engine::SteamWpeState) {
        if let Some(bg) = st.selected_bg {
            self.config.wallpaper_engine.bg = bg;
            self.config.wallpaper_engine.enabled = true;
        } else {
            self.config.wallpaper_engine.enabled = false;
        }
        if !st.monitors.is_empty() {
            self.config.wallpaper_engine.monitors = st.monitors;
        }
        if let Some(fps) = st.fps {
            self.config.wallpaper_engine.fps = fps;
        }
        if let Some(vol) = st.volume {
            self.config.wallpaper_engine.volume = vol;
        }
        if let Some(silent) = st.silent {
            self.config.wallpaper_engine.silent = silent;
        }
        if let Some(pfs) = st.pause_on_fullscreen {
            self.config.wallpaper_engine.pause_on_fullscreen = pfs;
        }
        if let Some(scaling) = st.scaling {
            self.config.wallpaper_engine.scaling = scaling;
        }
        for (k, v) in st.properties {
            self.config.wallpaper_engine.properties.insert(k, v);
        }
        let _ = self.config.save();
        self.apply_wpe_config_now();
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
    }

    pub(super) fn check_wpe_steam_sync(&mut self) {
        if !self.config.wallpaper_engine.sync_steam_ui {
            return;
        }
        if self
            .last_wpe_check
            .map(|t| t.elapsed() < Duration::from_secs(1))
            .unwrap_or(false)
        {
            return;
        }
        self.last_wpe_check = Some(Instant::now());
        let Some(cfg_path) = self.wpe_steam_config_path.clone() else {
            return;
        };
        let Ok(mtime) = std::fs::metadata(&cfg_path).and_then(|m| m.modified()) else {
            return;
        };
        if self.wpe_cfg_mtime == Some(mtime) {
            return;
        }
        self.wpe_cfg_mtime = Some(mtime);
        let Some(install) = cfg_path.parent() else {
            return;
        };
        if let Some(st) = crate::wallpaper_engine::parse_steam_wpe_config(&cfg_path, install) {
            self.apply_steam_wpe_state(st.clone());
            if let ActiveMode::Settings(s) = &mut self.active_mode {
                s.wpe_steam_state = Some(st);
                if s.tab == SettingsTab::Wallpapers {
                    self.needs_redraw = true;
                }
            }
        }
    }
}
