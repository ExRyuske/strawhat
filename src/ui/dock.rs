use crate::apps::icons::IconCache;
use crate::apps::AppRegistry;
use crate::compositor::WindowInfo;
use crate::ui::draw::{
    draw_grid_dots_icon, draw_pixmap_fit, draw_shadow_rounded_rect, fill_rect, fill_rounded_rect,
    stroke_rounded_rect, theme, TextRenderer,
};
use crate::ui::overview::RectF;
use tiny_skia::{Color, FillRule, Paint, PathBuilder, Pixmap, Transform};

#[derive(Debug, Clone)]
pub struct DockItem {
    pub key: String,
    pub desktop_id: Option<String>,
    pub name: String,
    pub icon_name: Option<String>,
    pub pinned: bool,
    pub window_ids: Vec<String>,
    pub has_focused: bool,
    pub all_minimized: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DockHit {
    App(usize),
    AppsLauncher,
    MenuPin(usize),
    MenuNewWindow(usize),
    MenuClose(usize),
}

#[derive(Debug, Clone)]
pub struct DockDrag {
    pub item_idx: usize,
    pub start_x: f32,
    pub cur_x: f32,
    pub active: bool,
    pub target_idx: usize,
}

#[derive(Debug, Clone)]
pub struct DockContextMenu {
    pub item_idx: usize,
    pub anchor_x: f32,
    pub rect: RectF,
}

pub struct DockState {
    pub items: Vec<DockItem>,
    pub hover: Option<DockHit>,
    pub pill_rect: Option<RectF>,
    pub context_menu: Option<DockContextMenu>,
    pub hit_regions: Vec<(RectF, DockHit)>,
    pub drag: Option<DockDrag>,
    pub unpinned_order: Vec<String>,
    slot_centers: Vec<f32>,
}

impl DockState {
    pub fn new() -> Self {
        Self {
            items: Vec::new(),
            hover: None,
            pill_rect: None,
            context_menu: None,
            hit_regions: Vec::new(),
            drag: None,
            unpinned_order: Vec::new(),
            slot_centers: Vec::new(),
        }
    }

    pub fn rebuild(&mut self, pinned_ids: &[String], windows: &[WindowInfo], apps: &AppRegistry) {
        let mut items: Vec<DockItem> = Vec::new();
        let mut seen_keys: Vec<String> = Vec::new();

        // 1. Pinned apps in configured order
        for pin_id in pinned_ids {
            let trimmed = pin_id.trim();
            if trimmed.is_empty() {
                continue;
            }
            let key = trimmed.to_lowercase();
            if seen_keys.contains(&key) {
                continue;
            }
            let app = apps.find_by_id(trimmed);
            let canonical_id = app
                .map(|a| a.desktop_id.clone())
                .unwrap_or_else(|| trimmed.to_string());
            let canonical_key = canonical_id.to_lowercase();
            if seen_keys.contains(&canonical_key) {
                continue;
            }
            seen_keys.push(key);
            if canonical_key != seen_keys[seen_keys.len() - 1] {
                seen_keys.push(canonical_key.clone());
            }
            let name = app
                .map(|a| a.name.clone())
                .unwrap_or_else(|| trimmed.to_string());
            let icon_name = app.and_then(|a| a.icon.clone());
            items.push(DockItem {
                key: canonical_key,
                desktop_id: app
                    .map(|a| a.desktop_id.clone())
                    .or_else(|| Some(trimmed.to_string())),
                name,
                icon_name,
                pinned: true,
                window_ids: Vec::new(),
                has_focused: false,
                all_minimized: false,
            });
        }

        // 2. Group open windows (including minimized) onto matching pinned or new running items
        for win in windows {
            let matched_app = apps.find_for_window(&win.app_id);
            let win_key = matched_app
                .map(|a| a.desktop_id.to_lowercase())
                .unwrap_or_else(|| win.app_id.to_lowercase());

            let idx = if let Some(pos) = items.iter().position(|it| it.key == win_key) {
                pos
            } else if let Some(pos) = items.iter().position(|it| {
                !win.app_id.is_empty()
                    && (it.key == win.app_id.to_lowercase()
                        || it.name.eq_ignore_ascii_case(&win.app_id))
            }) {
                pos
            } else {
                let name = matched_app
                    .map(|a| a.name.clone())
                    .filter(|n| !n.is_empty())
                    .unwrap_or_else(|| {
                        if !win.app_id.is_empty() {
                            win.app_id.clone()
                        } else {
                            win.title.clone()
                        }
                    });
                let icon_name = matched_app.and_then(|a| a.icon.clone());
                items.push(DockItem {
                    key: win_key,
                    desktop_id: matched_app.map(|a| a.desktop_id.clone()),
                    name,
                    icon_name,
                    pinned: false,
                    window_ids: Vec::new(),
                    has_focused: false,
                    all_minimized: true,
                });
                items.len() - 1
            };

            let item = &mut items[idx];
            if item.window_ids.is_empty() {
                item.all_minimized = win.minimized;
            } else {
                item.all_minimized &= win.minimized;
            }
            item.window_ids.push(win.id.clone());
            if win.focused {
                item.has_focused = true;
            }
        }

        // Ensure pinned items without windows don't show minimized state
        for item in &mut items {
            if item.window_ids.is_empty() {
                item.all_minimized = false;
                item.has_focused = false;
            }
        }

        if let Some(menu) = &self.context_menu {
            if menu.item_idx >= items.len() {
                self.context_menu = None;
            }
        }
        // Preserve user-dragged ordering among unpinned running apps.
        let pinned_split = items.iter().position(|i| !i.pinned).unwrap_or(items.len());
        if pinned_split < items.len() {
            let mut unpinned: Vec<DockItem> = items.split_off(pinned_split);
            unpinned.sort_by_key(|it| {
                self.unpinned_order
                    .iter()
                    .position(|k| k == &it.key)
                    .unwrap_or(usize::MAX)
            });
            self.unpinned_order = unpinned.iter().map(|it| it.key.clone()).collect();
            items.extend(unpinned);
        } else {
            self.unpinned_order.clear();
        }
        self.items = items;
    }

    pub fn begin_drag(&mut self, idx: usize, px: f32) {
        if idx >= self.items.len() {
            return;
        }
        self.drag = Some(DockDrag {
            item_idx: idx,
            start_x: px,
            cur_x: px,
            active: false,
            target_idx: idx,
        });
    }

    pub fn update_drag(&mut self, px: f32, scale: f32) -> bool {
        let Some(drag) = self.drag.as_mut() else {
            return false;
        };
        let prev_active = drag.active;
        let prev_target = drag.target_idx;
        let prev_x = drag.cur_x;
        drag.cur_x = px;
        if !drag.active && (px - drag.start_x).abs() > 8.0 * scale.max(1.0) {
            drag.active = true;
            self.context_menu = None;
            self.hover = None;
        }
        if drag.active && !self.slot_centers.is_empty() {
            let mut best_idx = 0usize;
            let mut best_dist = f32::MAX;
            for (i, &cx) in self.slot_centers.iter().enumerate() {
                let d = (px - cx).abs();
                if d < best_dist {
                    best_dist = d;
                    best_idx = i;
                }
            }
            drag.target_idx = best_idx.min(self.items.len().saturating_sub(1));
        }
        drag.active != prev_active
            || drag.target_idx != prev_target
            || (drag.active && (px - prev_x).abs() > 0.5)
    }

    pub fn finish_drag(&mut self) -> Option<(usize, usize, bool)> {
        let drag = self.drag.take()?;
        Some((drag.item_idx, drag.target_idx, drag.active))
    }

    pub fn pinned_count(&self) -> usize {
        self.items.iter().filter(|i| i.pinned).count()
    }

    pub fn running_unpinned_count(&self) -> usize {
        self.items.iter().filter(|i| !i.pinned).count()
    }

    pub fn compute_pill_width(&self, scale: f32) -> f32 {
        let s = scale.max(1.0);
        let slot_w = 48.0 * s;
        let gap = 4.0 * s;
        let pad_x = 10.0 * s;
        let pinned_n = self.pinned_count();
        let run_n = self.running_unpinned_count();

        let mut w = pad_x * 2.0;
        if pinned_n > 0 {
            w += pinned_n as f32 * slot_w + (pinned_n - 1) as f32 * gap;
        }
        if pinned_n > 0 && run_n > 0 {
            w += 15.0 * s; // separator
        }
        if run_n > 0 {
            w += run_n as f32 * slot_w + (run_n - 1) as f32 * gap;
        }
        if pinned_n > 0 || run_n > 0 {
            w += 15.0 * s; // separator before launcher
        }
        w += slot_w; // AppsLauncher button
        w
    }

    pub fn set_hover(&mut self, hit: Option<DockHit>) -> bool {
        if self.hover != hit {
            self.hover = hit;
            true
        } else {
            false
        }
    }

    pub fn hit_test(&self, px: f32, py: f32) -> Option<DockHit> {
        for (rect, hit) in self.hit_regions.iter().rev() {
            if rect.contains(px, py) {
                return Some(*hit);
            }
        }
        None
    }

    pub fn open_context_menu(&mut self, item_idx: usize) {
        if item_idx >= self.items.len() {
            self.context_menu = None;
            return;
        }
        if let Some(prev) = &self.context_menu {
            if prev.item_idx == item_idx {
                self.context_menu = None;
                return;
            }
        }
        let anchor_x = self
            .hit_regions
            .iter()
            .find(|(_, h)| *h == DockHit::App(item_idx))
            .map(|(r, _)| r.x + r.w * 0.5)
            .unwrap_or(120.0);
        self.context_menu = Some(DockContextMenu {
            item_idx,
            anchor_x,
            rect: RectF {
                x: 0.0,
                y: 0.0,
                w: 0.0,
                h: 0.0,
            },
        });
        self.hover = None;
    }

    pub fn close_context_menu(&mut self) -> bool {
        self.context_menu.take().is_some()
    }

    #[cfg(test)]
    pub fn input_rects(&self) -> Vec<RectF> {
        let mut rects = Vec::new();
        if let Some(p) = self.pill_rect {
            rects.push(p);
        }
        if let Some(m) = &self.context_menu {
            if m.rect.w > 0.0 && m.rect.h > 0.0 {
                rects.push(m.rect);
            }
        }
        rects
    }

    /// Input rects for the desktop dock surface: extends the pill down to the
    /// bottom screen edge and bridges the gap to an open RMB context menu so
    /// moving the pointer between them never triggers an accidental hide.
    pub fn desktop_input_rects(&self, surface_h: f32) -> Vec<RectF> {
        let mut rects = Vec::new();
        let p_top = self.pill_rect.map(|p| p.y);
        if let Some(p) = self.pill_rect {
            rects.push(RectF {
                x: p.x,
                y: p.y,
                w: p.w,
                h: (surface_h - p.y).max(p.h),
            });
        }
        if let Some(m) = &self.context_menu {
            if m.rect.w > 0.0 && m.rect.h > 0.0 {
                let h = p_top
                    .map(|py| (py - m.rect.y).max(m.rect.h))
                    .unwrap_or(m.rect.h);
                rects.push(RectF {
                    x: m.rect.x,
                    y: m.rect.y,
                    w: m.rect.w,
                    h,
                });
            }
        }
        rects
    }

    pub fn render(
        &mut self,
        pixmap: &mut Pixmap,
        scale: f32,
        text: &mut TextRenderer,
        icons: &mut IconCache,
        apps_grid_active: bool,
    ) {
        self.hit_regions.clear();
        let w = pixmap.width() as f32;
        let h = pixmap.height() as f32;
        let s = scale.max(1.0);

        let pill_h = 56.0 * s;
        let margin_bottom = 8.0 * s;
        let pill_w = self.compute_pill_width(s).min((w - 16.0 * s).max(80.0));
        let pill_x = ((w - pill_w) * 0.5).max(8.0 * s);
        let pill_y = (h - pill_h - margin_bottom).max(0.0);
        let radius = 18.0 * s;

        let pill_rect = RectF {
            x: pill_x,
            y: pill_y,
            w: pill_w,
            h: pill_h,
        };
        self.pill_rect = Some(pill_rect);

        // Frosted dark glass pill
        draw_shadow_rounded_rect(pixmap, pill_x, pill_y, pill_w, pill_h, radius, 4);
        fill_rounded_rect(
            pixmap,
            pill_x,
            pill_y,
            pill_w,
            pill_h,
            radius,
            Color::from_rgba8(24, 26, 35, 224),
        );
        stroke_rounded_rect(
            pixmap,
            pill_x,
            pill_y,
            pill_w,
            pill_h,
            radius,
            1.0 * s,
            Color::from_rgba8(255, 255, 255, 38),
        );

        let slot_w = 48.0 * s;
        let gap = 4.0 * s;
        let icon_sz = 38.0 * s;
        let pinned_n = self.pinned_count();
        let run_n = self.running_unpinned_count();

        let mut cx = pill_x + 10.0 * s;
        let mut hovered_tip: Option<(f32, String)> = None;
        let n_items = self.items.len();
        let active_drag = self
            .drag
            .as_ref()
            .filter(|d| d.active && d.item_idx < n_items)
            .cloned();
        let mut visual_order: Vec<usize> = (0..n_items).collect();
        if let Some(ref d) = active_drag {
            visual_order.remove(d.item_idx);
            let ins = d.target_idx.min(visual_order.len());
            visual_order.insert(ins, d.item_idx);
        }
        self.slot_centers.clear();
        let icon_req = (icon_sz.ceil() as u32).clamp(48, 192);

        for (slot_pos, &idx) in visual_order.iter().enumerate() {
            if slot_pos == pinned_n && pinned_n > 0 && run_n > 0 {
                cx += 3.0 * s;
                fill_rect(
                    pixmap,
                    cx,
                    pill_y + 13.0 * s,
                    1.0 * s,
                    pill_h - 26.0 * s,
                    Color::from_rgba8(255, 255, 255, 38),
                );
                cx += 8.0 * s;
            }

            let hit = DockHit::App(idx);
            let is_dragged_slot = active_drag
                .as_ref()
                .map(|d| d.item_idx == idx)
                .unwrap_or(false);
            let hovered = active_drag.is_none() && self.hover == Some(hit);
            let slot_rect = RectF {
                x: cx,
                y: pill_y + 3.0 * s,
                w: slot_w,
                h: pill_h - 6.0 * s,
            };
            self.slot_centers.push(cx + slot_w * 0.5);

            if is_dragged_slot {
                fill_rounded_rect(
                    pixmap,
                    slot_rect.x + 2.0 * s,
                    slot_rect.y + 2.0 * s,
                    slot_rect.w - 4.0 * s,
                    slot_rect.h - 4.0 * s,
                    12.0 * s,
                    Color::from_rgba8(91, 156, 246, 36),
                );
                stroke_rounded_rect(
                    pixmap,
                    slot_rect.x + 2.0 * s,
                    slot_rect.y + 2.0 * s,
                    slot_rect.w - 4.0 * s,
                    slot_rect.h - 4.0 * s,
                    12.0 * s,
                    1.2 * s,
                    Color::from_rgba8(91, 156, 246, 130),
                );
            } else {
                if hovered {
                    fill_rounded_rect(
                        pixmap,
                        slot_rect.x,
                        slot_rect.y,
                        slot_rect.w,
                        slot_rect.h,
                        12.0 * s,
                        Color::from_rgba8(255, 255, 255, 28),
                    );
                }

                let lift = if hovered { -3.0 * s } else { 0.0 };
                let ix = cx + (slot_w - icon_sz) * 0.5;
                let iy = pill_y + 6.0 * s + lift;
                let item = &self.items[idx];
                if let Some(icon_name) = &item.icon_name {
                    if let Some(pm) = icons.get(icon_name, icon_req) {
                        draw_pixmap_fit(pixmap, pm, ix, iy, icon_sz, icon_sz);
                    } else {
                        text.draw_fallback_badge(pixmap, ix, iy, icon_sz, &item.name);
                    }
                } else {
                    text.draw_fallback_badge(pixmap, ix, iy, icon_sz, &item.name);
                }

                // Running indicator dot(s) below icon
                let win_count = item.window_ids.len();
                if win_count > 0 {
                    let dy = pill_y + pill_h - 6.0 * s;
                    let scx = cx + slot_w * 0.5;
                    if item.has_focused {
                        fill_rounded_rect(
                            pixmap,
                            scx - 6.0 * s,
                            dy - 1.75 * s,
                            12.0 * s,
                            3.5 * s,
                            1.75 * s,
                            theme::accent(),
                        );
                    } else if item.all_minimized {
                        draw_dot(
                            pixmap,
                            scx,
                            dy,
                            2.3 * s,
                            Color::from_rgba8(245, 200, 110, 240),
                        );
                    } else {
                        let dots = win_count.min(3);
                        let spacing = 6.0 * s;
                        let start = scx - (dots - 1) as f32 * spacing * 0.5;
                        for d in 0..dots {
                            draw_dot(
                                pixmap,
                                start + d as f32 * spacing,
                                dy,
                                1.9 * s,
                                Color::from_rgba8(230, 236, 250, 225),
                            );
                        }
                    }
                }

                if hovered {
                    hovered_tip = Some((cx + slot_w * 0.5, item.name.clone()));
                }
                self.hit_regions.push((slot_rect, hit));
            }
            cx += slot_w;
            if slot_pos + 1 < visual_order.len() && slot_pos + 1 != pinned_n {
                cx += gap;
            }
        }

        if let Some(d) = active_drag {
            let item = &self.items[d.item_idx];
            let float_cx = d.cur_x.clamp(pill_x + 20.0 * s, pill_x + pill_w - 20.0 * s);
            let float_w = icon_sz + 8.0 * s;
            fill_rounded_rect(
                pixmap,
                float_cx - float_w * 0.5,
                pill_y - 4.0 * s,
                float_w,
                float_w,
                12.0 * s,
                Color::from_rgba8(32, 36, 48, 220),
            );
            let ix = float_cx - icon_sz * 0.5;
            let iy = pill_y;
            if let Some(icon_name) = &item.icon_name {
                if let Some(pm) = icons.get(icon_name, icon_req) {
                    draw_pixmap_fit(pixmap, pm, ix, iy, icon_sz, icon_sz);
                } else {
                    text.draw_fallback_badge(pixmap, ix, iy, icon_sz, &item.name);
                }
            } else {
                text.draw_fallback_badge(pixmap, ix, iy, icon_sz, &item.name);
            }
        }

        if pinned_n > 0 || run_n > 0 {
            cx += 7.0 * s;
            fill_rect(
                pixmap,
                cx,
                pill_y + 13.0 * s,
                1.0 * s,
                pill_h - 26.0 * s,
                Color::from_rgba8(255, 255, 255, 38),
            );
            cx += 8.0 * s;
        }

        // Apps Grid 9-dot launcher button
        let l_hit = DockHit::AppsLauncher;
        let l_hovered = self.hover == Some(l_hit);
        let l_rect = RectF {
            x: cx,
            y: pill_y + 3.0 * s,
            w: slot_w,
            h: pill_h - 6.0 * s,
        };
        if apps_grid_active || l_hovered {
            fill_rounded_rect(
                pixmap,
                l_rect.x,
                l_rect.y,
                l_rect.w,
                l_rect.h,
                12.0 * s,
                if apps_grid_active {
                    Color::from_rgba8(68, 122, 210, 235)
                } else {
                    Color::from_rgba8(255, 255, 255, 28)
                },
            );
        }
        let lift = if l_hovered { -2.0 * s } else { 0.0 };
        draw_grid_dots_icon(
            pixmap,
            l_rect.x + l_rect.w * 0.5,
            pill_y + pill_h * 0.5 + lift,
            7.2 * s,
            2.25 * s,
            if apps_grid_active || l_hovered {
                Color::WHITE
            } else {
                Color::from_rgba8(224, 230, 244, 238)
            },
        );
        if l_hovered {
            hovered_tip = Some((l_rect.x + l_rect.w * 0.5, "Приложения".to_string()));
        }
        self.hit_regions.push((l_rect, l_hit));

        // Context menu (above pill) OR hover tooltip pill (above pill)
        if let Some(menu) = self.context_menu.clone() {
            if let Some(item) = self.items.get(menu.item_idx) {
                let mut rows: Vec<(String, DockHit, bool)> = Vec::new();
                rows.push((
                    if item.pinned {
                        "Открепить от панели".to_string()
                    } else {
                        "Закрепить в панели".to_string()
                    },
                    DockHit::MenuPin(menu.item_idx),
                    false,
                ));
                if item.desktop_id.is_some() {
                    rows.push((
                        "Новое окно".to_string(),
                        DockHit::MenuNewWindow(menu.item_idx),
                        false,
                    ));
                }
                if !item.window_ids.is_empty() {
                    rows.push((
                        "Закрыть".to_string(),
                        DockHit::MenuClose(menu.item_idx),
                        true,
                    ));
                }

                let row_h = 32.0 * s;
                let pad_y = 6.0 * s;
                let mw = 196.0 * s;
                let mh = rows.len() as f32 * row_h + pad_y * 2.0;
                let mx = (menu.anchor_x - mw * 0.5)
                    .max(6.0 * s)
                    .min((w - mw - 6.0 * s).max(6.0 * s));
                let my = (pill_y - mh - 8.0 * s).max(4.0 * s);
                let mrect = RectF {
                    x: mx,
                    y: my,
                    w: mw,
                    h: mh,
                };
                if let Some(cm) = &mut self.context_menu {
                    cm.rect = mrect;
                }

                draw_shadow_rounded_rect(pixmap, mx, my, mw, mh, 12.0 * s, 4);
                fill_rounded_rect(
                    pixmap,
                    mx,
                    my,
                    mw,
                    mh,
                    12.0 * s,
                    Color::from_rgba8(28, 30, 40, 248),
                );
                stroke_rounded_rect(pixmap, mx, my, mw, mh, 12.0 * s, 1.0 * s, theme::border());

                let fs = 12.5 * s;
                for (ri, (label, hit, is_danger)) in rows.into_iter().enumerate() {
                    let ry = my + pad_y + ri as f32 * row_h;
                    let rrect = RectF {
                        x: mx + 5.0 * s,
                        y: ry,
                        w: mw - 10.0 * s,
                        h: row_h,
                    };
                    let rhov = self.hover == Some(hit);
                    if rhov {
                        fill_rounded_rect(
                            pixmap,
                            rrect.x,
                            rrect.y,
                            rrect.w,
                            rrect.h,
                            8.0 * s,
                            if is_danger {
                                theme::danger()
                            } else {
                                Color::from_rgba8(255, 255, 255, 26)
                            },
                        );
                    }
                    let fg = if rhov && is_danger {
                        Color::WHITE
                    } else if is_danger {
                        Color::from_rgba8(242, 118, 118, 255)
                    } else {
                        theme::text()
                    };
                    text.draw(
                        pixmap,
                        &label,
                        rrect.x + 12.0 * s,
                        rrect.y + rrect.h * 0.5 + fs * 0.34,
                        fs,
                        fg,
                        false,
                    );
                    self.hit_regions.push((rrect, hit));
                }
            }
        } else if let Some((anchor_x, label)) = hovered_tip {
            let fs = 11.5 * s;
            let tw = text.measure(&label, fs, false) + 20.0 * s;
            let th = 24.0 * s;
            let tx = (anchor_x - tw * 0.5)
                .max(6.0 * s)
                .min((w - tw - 6.0 * s).max(6.0 * s));
            let ty = (pill_y - th - 10.0 * s).max(4.0 * s);
            let tri_x = anchor_x.clamp(tx + 10.0 * s, tx + tw - 10.0 * s);

            draw_shadow_rounded_rect(pixmap, tx, ty, tw, th, 8.0 * s, 2);
            fill_rounded_rect(
                pixmap,
                tx,
                ty,
                tw,
                th,
                8.0 * s,
                Color::from_rgba8(20, 22, 30, 244),
            );
            stroke_rounded_rect(pixmap, tx, ty, tw, th, 8.0 * s, 1.0 * s, theme::border());

            let mut tri = PathBuilder::new();
            tri.move_to(tri_x, ty + th + 5.0 * s);
            tri.line_to(tri_x - 5.0 * s, ty + th - 0.5 * s);
            tri.line_to(tri_x + 5.0 * s, ty + th - 0.5 * s);
            tri.close();
            if let Some(p) = tri.finish() {
                let mut paint = Paint::default();
                paint.set_color(Color::from_rgba8(20, 22, 30, 244));
                paint.anti_alias = true;
                pixmap.fill_path(&p, &paint, FillRule::Winding, Transform::identity(), None);
            }
            text.draw_centered(
                pixmap,
                &label,
                tx + tw * 0.5,
                ty + th * 0.5 + fs * 0.35,
                fs,
                theme::text(),
                false,
            );
        }
    }
}

fn draw_dot(pixmap: &mut Pixmap, cx: f32, cy: f32, r: f32, color: Color) {
    let mut pb = PathBuilder::new();
    pb.push_circle(cx, cy, r);
    if let Some(p) = pb.finish() {
        let mut paint = Paint::default();
        paint.set_color(color);
        paint.anti_alias = true;
        pixmap.fill_path(&p, &paint, FillRule::Winding, Transform::identity(), None);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dummy_win(id: &str, app_id: &str, focused: bool, minimized: bool) -> WindowInfo {
        WindowInfo {
            id: id.into(),
            stable_id: None,
            title: app_id.into(),
            app_id: app_id.into(),
            workspace_id: "1".into(),
            workspace_name: "1".into(),
            monitor: "Virtual-1".into(),
            x: 0,
            y: 0,
            width: 800,
            height: 600,
            floating: true,
            focused,
            minimized,
            fullscreen: false,
            pid: 0,
        }
    }

    #[test]
    fn dock_groups_windows_and_renders_context_menu() {
        let apps = AppRegistry::new();
        let pinned = vec!["Alacritty".to_string()];
        let wins = vec![
            dummy_win("0x1", "Alacritty", true, false),
            dummy_win("0x2", "Alacritty", false, false),
            dummy_win("0x3", "org.kde.dolphin", false, true),
        ];
        let mut dock = DockState::new();
        dock.rebuild(&pinned, &wins, &apps);
        assert_eq!(dock.items.len(), 2);
        assert!(dock.items[0].pinned);
        assert_eq!(dock.items[0].window_ids.len(), 2);
        assert!(dock.items[0].has_focused);
        assert!(!dock.items[1].pinned);
        assert!(dock.items[1].all_minimized);

        let mut canvas = Pixmap::new(480, 176).unwrap();
        let mut text = TextRenderer::new();
        let mut icons = IconCache::new();
        dock.render(&mut canvas, 1.0, &mut text, &mut icons, false);
        assert!(dock.pill_rect.is_some());
        assert_eq!(dock.input_rects().len(), 1);

        dock.open_context_menu(0);
        dock.render(&mut canvas, 1.0, &mut text, &mut icons, false);
        assert_eq!(dock.input_rects().len(), 2);
        let desk_rects = dock.desktop_input_rects(176.0);
        assert_eq!(desk_rects.len(), 2);
        assert!(desk_rects[0].y + desk_rects[0].h >= 176.0);
        assert!(desk_rects[1].y + desk_rects[1].h >= desk_rects[0].y);
        assert!(dock
            .hit_regions
            .iter()
            .any(|(_, h)| *h == DockHit::MenuPin(0)));
        assert!(dock
            .hit_regions
            .iter()
            .any(|(_, h)| *h == DockHit::MenuClose(0)));

        dock.close_context_menu();
        let sc0 = dock.slot_centers[0];
        let sc1 = dock.slot_centers[1];
        dock.begin_drag(0, sc0);
        assert!(dock.update_drag(sc1, 1.0));
        dock.render(&mut canvas, 1.0, &mut text, &mut icons, false);
        assert_eq!(dock.finish_drag(), Some((0, 1, true)));
    }
}
