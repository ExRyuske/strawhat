use crate::apps::icons::IconCache;
use crate::compositor::WindowInfo;
use crate::ui::draw::{
    downscale_to_max_dim, draw_pixmap_contain_rounded, draw_pixmap_fit, draw_shadow_rounded_rect,
    fill_rounded_rect, stroke_rounded_rect, theme, TextRenderer,
};
use crate::ui::overview::RectF;
use std::time::Instant;
use tiny_skia::{Color, Pixmap};

#[derive(Clone)]
pub struct SwitcherWindow {
    pub info: WindowInfo,
    pub thumbnail: Option<Pixmap>,
    pub icon_name: Option<String>,
    pub display_ws_id: String,
}

pub struct SwitcherState {
    pub windows: Vec<SwitcherWindow>,
    pub selected: usize,
    pub hover_idx: Option<usize>,
    pub hit_regions: Vec<(RectF, usize)>,
    pub panel_rect: Option<RectF>,
    pub hold_mode: bool,
    pub saw_super_held: bool,
    pub got_initial_mods: bool,
    pub opened_at: Instant,
    multi_workspace: bool,
}

impl SwitcherState {
    pub fn new(mut windows: Vec<SwitcherWindow>, reverse: bool, hold_mode: bool) -> Self {
        for win in &mut windows {
            if let Some(pm) = win.thumbnail.take() {
                win.thumbnail = Some(downscale_to_max_dim(&pm, 480, 320));
            }
        }
        let len = windows.len();
        let selected = if len <= 1 {
            0
        } else if reverse {
            len - 1
        } else {
            1
        };
        let multi_workspace = windows
            .first()
            .map(|first| {
                windows
                    .iter()
                    .any(|w| w.display_ws_id != first.display_ws_id)
            })
            .unwrap_or(false);
        Self {
            windows,
            selected,
            hover_idx: None,
            hit_regions: Vec::new(),
            panel_rect: None,
            hold_mode,
            saw_super_held: false,
            got_initial_mods: false,
            opened_at: Instant::now(),
            multi_workspace,
        }
    }

    pub fn step(&mut self, reverse: bool) {
        let len = self.windows.len();
        if len <= 1 {
            self.selected = 0;
            return;
        }
        if reverse {
            self.selected = (self.selected + len - 1) % len;
        } else {
            self.selected = (self.selected + 1) % len;
        }
    }

    pub fn selected_window(&self) -> Option<&SwitcherWindow> {
        self.windows.get(self.selected)
    }

    pub fn hit_test(&self, px: f32, py: f32) -> Option<usize> {
        for (rect, idx) in self.hit_regions.iter().rev() {
            if rect.contains(px, py) {
                return Some(*idx);
            }
        }
        None
    }

    pub fn render(
        &mut self,
        pixmap: &mut Pixmap,
        scale: f32,
        text: &mut TextRenderer,
        icons: &mut IconCache,
    ) {
        pixmap.fill(Color::TRANSPARENT);
        self.hit_regions.clear();
        self.panel_rect = None;
        if self.windows.is_empty() {
            return;
        }

        let s = scale.max(1.0);
        let sw = pixmap.width() as f32;
        let sh = pixmap.height() as f32;
        let total = self.windows.len();
        let max_vis = 7usize;
        let vis_count = total.min(max_vis);

        // Keep the selected card centered inside the visible slice when > 7 windows exist.
        let start = if total <= max_vis {
            0
        } else {
            let half = max_vis / 2;
            self.selected.saturating_sub(half).min(total - max_vis)
        };
        let end = (start + vis_count).min(total);

        let pad_x = 22.0 * s;
        let pad_top = 18.0 * s;
        let header_h = 30.0 * s;
        let pad_bot = 18.0 * s;
        let gap = 14.0 * s;
        let avail_w = (sw - 96.0 * s).max(240.0 * s);
        let card_w = ((avail_w - pad_x * 2.0 - gap * (vis_count.saturating_sub(1)) as f32)
            / vis_count as f32)
            .clamp(124.0 * s, 212.0 * s);
        let thumb_h = (card_w * 0.62).round();
        let cap_h = 28.0 * s;
        let card_h = thumb_h + cap_h + 14.0 * s;

        let panel_w =
            vis_count as f32 * card_w + vis_count.saturating_sub(1) as f32 * gap + pad_x * 2.0;
        let panel_h = pad_top + header_h + card_h + pad_bot;
        let panel_x = (sw - panel_w) * 0.5;
        let panel_y = (sh - panel_h) * 0.5;
        let panel_r = 18.0 * s;
        let panel = RectF {
            x: panel_x,
            y: panel_y,
            w: panel_w,
            h: panel_h,
        };
        self.panel_rect = Some(panel);

        draw_shadow_rounded_rect(pixmap, panel_x, panel_y, panel_w, panel_h, panel_r, 5);
        fill_rounded_rect(
            pixmap,
            panel_x,
            panel_y,
            panel_w,
            panel_h,
            panel_r,
            theme::dock_bg(),
        );
        stroke_rounded_rect(
            pixmap,
            panel_x,
            panel_y,
            panel_w,
            panel_h,
            panel_r,
            1.2 * s,
            theme::border(),
        );

        // Selected window title header
        if let Some(sel_win) = self.windows.get(self.selected) {
            let header_text = if self.multi_workspace && !sel_win.display_ws_id.is_empty() {
                format!("{}  •  {}", sel_win.info.title, sel_win.display_ws_id)
            } else {
                sel_win.info.title.clone()
            };
            let title = text.ellipsize(&header_text, panel_w - pad_x * 2.0, 14.0 * s, true);
            text.draw_centered(
                pixmap,
                &title,
                panel_x + panel_w * 0.5,
                panel_y + pad_top + 13.0 * s,
                14.0 * s,
                theme::text(),
                true,
            );
        }

        // Subtle overflow arrows when more than 7 windows exist
        if start > 0 {
            text.draw_centered(
                pixmap,
                "‹",
                panel_x + 11.0 * s,
                panel_y + pad_top + header_h + card_h * 0.5,
                18.0 * s,
                theme::text_muted(),
                true,
            );
        }
        if end < total {
            text.draw_centered(
                pixmap,
                "›",
                panel_x + panel_w - 11.0 * s,
                panel_y + pad_top + header_h + card_h * 0.5,
                18.0 * s,
                theme::text_muted(),
                true,
            );
        }

        let row_y = panel_y + pad_top + header_h;
        for (slot, idx) in (start..end).enumerate() {
            let win = &self.windows[idx];
            let cx = panel_x + pad_x + slot as f32 * (card_w + gap);
            let card = RectF {
                x: cx,
                y: row_y,
                w: card_w,
                h: card_h,
            };
            let is_sel = idx == self.selected;
            let is_hov = self.hover_idx == Some(idx);
            let cr = 12.0 * s;

            fill_rounded_rect(
                pixmap,
                card.x,
                card.y,
                card.w,
                card.h,
                cr,
                if is_sel {
                    theme::accent_alpha(44)
                } else if is_hov {
                    theme::hover_overlay()
                } else {
                    theme::surface()
                },
            );

            let pad_in = 7.0 * s;
            let thumb = RectF {
                x: card.x + pad_in,
                y: card.y + pad_in,
                w: card.w - pad_in * 2.0,
                h: thumb_h - pad_in,
            };
            fill_rounded_rect(
                pixmap,
                thumb.x,
                thumb.y,
                thumb.w,
                thumb.h,
                8.0 * s,
                theme::card_bg(),
            );
            if let Some(pm) = &win.thumbnail {
                draw_pixmap_contain_rounded(
                    pixmap,
                    pm,
                    thumb.x,
                    thumb.y,
                    thumb.w,
                    thumb.h,
                    8.0 * s,
                );
            } else {
                let isz = (thumb.w.min(thumb.h) * 0.52).clamp(28.0 * s, 56.0 * s);
                let ix = thumb.x + (thumb.w - isz) * 0.5;
                let iy = thumb.y + (thumb.h - isz) * 0.5;
                if let Some(icon_name) = &win.icon_name {
                    if let Some(pm) = icons.get(icon_name, (isz.ceil() as u32).clamp(32, 128)) {
                        draw_pixmap_fit(pixmap, pm, ix, iy, isz, isz);
                    } else {
                        text.draw_fallback_badge(pixmap, ix, iy, isz, &win.info.app_id);
                    }
                } else {
                    text.draw_fallback_badge(pixmap, ix, iy, isz, &win.info.app_id);
                }
            }

            // Icon + short label below thumbnail
            let cap_y = thumb.y + thumb.h + 7.0 * s;
            let isz = 16.0 * s;
            if let Some(icon_name) = &win.icon_name {
                if let Some(pm) = icons.get(icon_name, (isz.ceil() as u32).clamp(24, 64)) {
                    draw_pixmap_fit(pixmap, pm, thumb.x + 1.0 * s, cap_y, isz, isz);
                } else {
                    text.draw_fallback_badge(
                        pixmap,
                        thumb.x + 1.0 * s,
                        cap_y,
                        isz,
                        &win.info.app_id,
                    );
                }
            } else {
                text.draw_fallback_badge(pixmap, thumb.x + 1.0 * s, cap_y, isz, &win.info.app_id);
            }
            let lbl_max = (thumb.w - isz - 8.0 * s).max(20.0);
            let lbl = text.ellipsize(&win.info.title, lbl_max, 11.5 * s, is_sel);
            text.draw(
                pixmap,
                &lbl,
                thumb.x + isz + 6.0 * s,
                cap_y + isz * 0.74,
                11.5 * s,
                if is_sel {
                    theme::text()
                } else {
                    theme::text_muted()
                },
                is_sel,
            );

            stroke_rounded_rect(
                pixmap,
                card.x,
                card.y,
                card.w,
                card.h,
                cr,
                if is_sel { 2.4 * s } else { 1.0 * s },
                if is_sel {
                    theme::accent()
                } else {
                    theme::border_subtle()
                },
            );
            self.hit_regions.push((card, idx));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dummy_win(i: usize) -> SwitcherWindow {
        SwitcherWindow {
            info: WindowInfo {
                id: format!("0x{i}"),
                stable_id: None,
                title: format!("App Window {i}"),
                app_id: "Alacritty".into(),
                workspace_id: "1".into(),
                workspace_name: "1".into(),
                monitor: "DP-1".into(),
                x: 0,
                y: 0,
                width: 1200,
                height: 800,
                floating: true,
                focused: i == 0,
                minimized: false,
                fullscreen: false,
                pid: 0,
            },
            thumbnail: None,
            icon_name: None,
            display_ws_id: "1".into(),
        }
    }

    #[test]
    fn switcher_mru_selection_and_wraparound() {
        let mut sw =
            SwitcherState::new(vec![dummy_win(0), dummy_win(1), dummy_win(2)], false, true);
        assert_eq!(sw.selected, 1);
        sw.step(false);
        assert_eq!(sw.selected, 2);
        sw.step(false);
        assert_eq!(sw.selected, 0);
        sw.step(true);
        assert_eq!(sw.selected, 2);

        let sw_rev = SwitcherState::new(vec![dummy_win(0), dummy_win(1), dummy_win(2)], true, true);
        assert_eq!(sw_rev.selected, 2);
    }

    #[test]
    fn ultrawide_3440x1440_switcher_render_timing() {
        let wins: Vec<SwitcherWindow> = (0..5)
            .map(|i| {
                let mut w = dummy_win(i);
                let mut pm = Pixmap::new(640, 400).unwrap();
                pm.fill(Color::from_rgba8(48, 56, 76, 255));
                w.thumbnail = Some(pm);
                w
            })
            .collect();
        let mut sw = SwitcherState::new(wins, false, true);
        let mut canvas = Pixmap::new(3440, 1440).unwrap();
        let mut text = TextRenderer::new();
        let mut icons = IconCache::new();
        sw.render(&mut canvas, 1.0, &mut text, &mut icons);
        assert_eq!(sw.hit_regions.len(), 5);
        assert!(sw.panel_rect.is_some());
        let t0 = Instant::now();
        for _ in 0..5 {
            sw.render(&mut canvas, 1.0, &mut text, &mut icons);
        }
        let per_frame_ms = t0.elapsed().as_secs_f64() * 1000.0 / 5.0;
        eprintln!("3440x1440 switcher render: {per_frame_ms:.2} ms/frame");
        #[cfg(not(debug_assertions))]
        assert!(
            per_frame_ms < 15.0,
            "switcher render too slow: {per_frame_ms:.2} ms"
        );
    }
}
