use crate::apps::icons::IconCache;
use crate::compositor::WindowInfo;
use crate::config::SwitcherHoldMod;
use crate::ui::draw::{
    downscale_to_max_dim, draw_close_icon, draw_icon_or_badge, draw_pixmap_contain_rounded,
    draw_shadow_rounded_rect, fill_rounded_rect, stroke_rounded_rect, theme, TextRenderer,
};
use crate::ui::overview::{ease_out_quart, RectF};
use std::time::Instant;
use tiny_skia::{Color, Pixmap};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SwitcherHit {
    Card(usize),
    Close(usize),
}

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
    pub hover: Option<SwitcherHit>,
    pub hit_regions: Vec<(RectF, SwitcherHit)>,
    pub panel_rect: Option<RectF>,
    pub hold_mode: bool,
    pub hold_mod: SwitcherHoldMod,
    pub same_app: bool,
    pub saw_hold_held: bool,
    pub got_initial_mods: bool,
    pub opened_at: Instant,
    pub anim_progress: f32,
    pub last_cols: usize,
    multi_workspace: bool,
}

impl SwitcherState {
    pub fn new(
        mut windows: Vec<SwitcherWindow>,
        reverse: bool,
        hold_mode: bool,
        hold_mod: SwitcherHoldMod,
        same_app: bool,
    ) -> Self {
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
            hover: None,
            hit_regions: Vec::new(),
            panel_rect: None,
            hold_mode,
            hold_mod,
            same_app,
            saw_hold_held: false,
            got_initial_mods: false,
            opened_at: Instant::now(),
            anim_progress: 0.0,
            last_cols: 1,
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

    pub fn step_row(&mut self, down: bool) {
        let len = self.windows.len();
        if len <= 1 {
            self.selected = 0;
            return;
        }
        let cols = self.last_cols.max(1);
        if down {
            self.selected = (self.selected + cols) % len;
        } else {
            let back = cols % len;
            self.selected = (self.selected + len - back) % len;
        }
    }

    pub fn selected_window(&self) -> Option<&SwitcherWindow> {
        self.windows.get(self.selected)
    }

    pub fn remove_window_by_id(&mut self, id: &str) -> bool {
        let before = self.windows.len();
        self.windows
            .retain(|w| w.info.id != id && w.info.stable_id.as_deref() != Some(id));
        if self.windows.len() == before {
            return false;
        }
        if self.windows.is_empty() {
            self.selected = 0;
        } else if self.selected >= self.windows.len() {
            self.selected = self.windows.len() - 1;
        }
        self.hover = None;
        true
    }

    pub fn hit_test(&self, px: f32, py: f32) -> Option<SwitcherHit> {
        for (rect, hit) in self.hit_regions.iter().rev() {
            if rect.contains(px, py) {
                return Some(*hit);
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
        let ease = ease_out_quart(self.anim_progress.clamp(0.0, 1.0));
        let pop = 0.96 + 0.04 * ease;

        let pad_x = 24.0 * s;
        let pad_top = 14.0 * s;
        let header_h = 28.0 * s;
        let pad_bot = 16.0 * s;
        let gap_x = 16.0 * s;
        let gap_y = 16.0 * s;
        let avail_w = (sw - 80.0 * s).max(280.0 * s);
        let avail_h = (sh - 80.0 * s).max(220.0 * s);

        let max_cols =
            (((avail_w - pad_x * 2.0 + gap_x) / (210.0 * s + gap_x)).floor() as usize).clamp(1, 6);
        let cols = total.min(max_cols).max(1);
        self.last_cols = cols;
        let total_rows = total.div_ceil(cols);

        let mut card_w = ((avail_w - pad_x * 2.0 - gap_x * (cols - 1) as f32) / cols as f32)
            .clamp(156.0 * s, 248.0 * s);
        let cap_h = 24.0 * s;
        let mut thumb_h = (card_w * 0.62).round();
        let mut card_h = thumb_h + cap_h + 7.0 * s;

        let full_h = pad_top
            + header_h
            + total_rows as f32 * card_h
            + total_rows.saturating_sub(1) as f32 * gap_y
            + pad_bot;
        if full_h > avail_h && total_rows <= 4 {
            let max_card_h = ((avail_h
                - pad_top
                - header_h
                - pad_bot
                - total_rows.saturating_sub(1) as f32 * gap_y)
                / total_rows as f32)
                .max(100.0 * s);
            let target_w = ((max_card_h - cap_h - 7.0 * s) / 0.62).clamp(140.0 * s, card_w);
            card_w = target_w;
            thumb_h = (card_w * 0.62).round();
            card_h = thumb_h + cap_h + 7.0 * s;
        }

        let max_vis_rows = (((avail_h - pad_top - header_h - pad_bot + gap_y) / (card_h + gap_y))
            .floor() as usize)
            .max(1);
        let vis_rows = total_rows.min(max_vis_rows);
        let sel_row = self.selected / cols;
        let start_row = if total_rows <= vis_rows {
            0
        } else {
            sel_row
                .saturating_sub(vis_rows / 2)
                .min(total_rows - vis_rows)
        };
        let end_row = (start_row + vis_rows).min(total_rows);

        let base_panel_w =
            cols as f32 * card_w + cols.saturating_sub(1) as f32 * gap_x + pad_x * 2.0;
        let base_panel_h = pad_top
            + header_h
            + vis_rows as f32 * card_h
            + vis_rows.saturating_sub(1) as f32 * gap_y
            + pad_bot;

        let panel_w = base_panel_w * pop;
        let panel_h = base_panel_h * pop;
        let panel_x = (sw - panel_w) * 0.5;
        let panel_y = (sh - panel_h) * 0.5;
        let ps = s * pop;
        let panel_r = 18.0 * ps;
        let panel = RectF {
            x: panel_x,
            y: panel_y,
            w: panel_w,
            h: panel_h,
        };
        self.panel_rect = Some(panel);

        let sc_pad_x = pad_x * pop;
        let sc_pad_top = pad_top * pop;
        let sc_header_h = header_h * pop;
        let sc_gap_x = gap_x * pop;
        let sc_gap_y = gap_y * pop;
        let sc_card_w = card_w * pop;
        let sc_card_h = card_h * pop;
        let sc_thumb_h = thumb_h * pop;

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
            1.2 * ps,
            theme::border(),
        );

        // Selected window title header
        if let Some(sel_win) = self.windows.get(self.selected) {
            let header_text = if self.same_app {
                let app_label = if sel_win.info.app_id.is_empty() {
                    "App"
                } else {
                    &sel_win.info.app_id
                };
                format!(
                    "{app_label} ({}/{}) — {}",
                    self.selected + 1,
                    total,
                    sel_win.info.title
                )
            } else if self.multi_workspace && !sel_win.display_ws_id.is_empty() {
                format!("{}  •  {}", sel_win.info.title, sel_win.display_ws_id)
            } else {
                sel_win.info.title.clone()
            };
            let title = text.ellipsize(&header_text, panel_w - sc_pad_x * 2.0, 15.0 * ps, true);
            text.draw_centered(
                pixmap,
                &title,
                panel_x + panel_w * 0.5,
                panel_y + sc_pad_top + 13.0 * ps,
                15.0 * ps,
                theme::text(),
                true,
            );
        }

        // Subtle overflow arrows when rows scroll
        if start_row > 0 {
            text.draw_centered(
                pixmap,
                "▲",
                panel_x + panel_w * 0.5,
                panel_y + sc_pad_top + sc_header_h - 4.0 * ps,
                11.0 * ps,
                theme::text_muted(),
                true,
            );
        }
        if end_row < total_rows {
            text.draw_centered(
                pixmap,
                "▼",
                panel_x + panel_w * 0.5,
                panel_y + panel_h - 7.0 * ps,
                11.0 * ps,
                theme::text_muted(),
                true,
            );
        }

        for row_idx in start_row..end_row {
            let start = row_idx * cols;
            let end = (start + cols).min(total);
            let row_count = end - start;
            let row_w =
                row_count as f32 * sc_card_w + row_count.saturating_sub(1) as f32 * sc_gap_x;
            let row_x = panel_x + (panel_w - row_w) * 0.5;
            let row_y = panel_y
                + sc_pad_top
                + sc_header_h
                + (row_idx - start_row) as f32 * (sc_card_h + sc_gap_y);

            for (col_slot, idx) in (start..end).enumerate() {
                let win = &self.windows[idx];
                let cx = row_x + col_slot as f32 * (sc_card_w + sc_gap_x);
                let card = RectF {
                    x: cx,
                    y: row_y,
                    w: sc_card_w,
                    h: sc_card_h,
                };
                let is_sel = idx == self.selected;
                let is_card_hov = matches!(
                    self.hover,
                    Some(SwitcherHit::Card(i)) | Some(SwitcherHit::Close(i)) if i == idx
                );
                let cr = 12.0 * ps;

                fill_rounded_rect(
                    pixmap,
                    card.x,
                    card.y,
                    card.w,
                    card.h,
                    cr,
                    if is_sel {
                        theme::accent_alpha(48)
                    } else if is_card_hov {
                        theme::hover_overlay()
                    } else {
                        theme::surface()
                    },
                );

                let pad_in = 7.0 * ps;
                let thumb = RectF {
                    x: card.x + pad_in,
                    y: card.y + pad_in,
                    w: card.w - pad_in * 2.0,
                    h: sc_thumb_h - pad_in,
                };
                fill_rounded_rect(
                    pixmap,
                    thumb.x,
                    thumb.y,
                    thumb.w,
                    thumb.h,
                    8.0 * ps,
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
                        8.0 * ps,
                    );
                } else {
                    let isz = (thumb.w.min(thumb.h) * 0.52).clamp(28.0 * ps, 58.0 * ps);
                    let ix = thumb.x + (thumb.w - isz) * 0.5;
                    let iy = thumb.y + (thumb.h - isz) * 0.5;
                    draw_icon_or_badge(
                        pixmap,
                        icons,
                        text,
                        win.icon_name.as_deref(),
                        &win.info.app_id,
                        ix,
                        iy,
                        isz,
                        (isz.ceil() as u32).clamp(32, 128),
                    );
                }

                // Icon + short label below thumbnail (tight symmetric spacing)
                let cap_y = thumb.y + thumb.h + 6.0 * ps;
                let isz = 18.0 * ps;
                draw_icon_or_badge(
                    pixmap,
                    icons,
                    text,
                    win.icon_name.as_deref(),
                    &win.info.app_id,
                    thumb.x + 1.0 * ps,
                    cap_y,
                    isz,
                    (isz.ceil() as u32).clamp(24, 64),
                );
                let lbl_max = (thumb.w - isz - 8.0 * ps).max(20.0);
                let lbl = text.ellipsize(&win.info.title, lbl_max, 12.5 * ps, is_sel);
                text.draw(
                    pixmap,
                    &lbl,
                    thumb.x + isz + 6.0 * ps,
                    cap_y + isz * 0.74,
                    12.5 * ps,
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
                    if is_sel { 2.4 * ps } else { 1.0 * ps },
                    if is_sel {
                        theme::accent()
                    } else {
                        theme::border_subtle()
                    },
                );

                self.hit_regions.push((card, SwitcherHit::Card(idx)));

                // Close button (×) on selected or hovered card
                if is_sel || is_card_hov {
                    let close_r = 10.5 * ps;
                    let ccx = thumb.x + thumb.w - close_r - 5.0 * ps;
                    let ccy = thumb.y + close_r + 5.0 * ps;
                    let crect = RectF {
                        x: ccx - close_r,
                        y: ccy - close_r,
                        w: close_r * 2.0,
                        h: close_r * 2.0,
                    };
                    let close_hov = self.hover == Some(SwitcherHit::Close(idx));
                    fill_rounded_rect(
                        pixmap,
                        crect.x,
                        crect.y,
                        crect.w,
                        crect.h,
                        close_r,
                        if close_hov {
                            theme::danger()
                        } else {
                            theme::dock_bg()
                        },
                    );
                    stroke_rounded_rect(
                        pixmap,
                        crect.x,
                        crect.y,
                        crect.w,
                        crect.h,
                        close_r,
                        1.0 * ps,
                        theme::border(),
                    );
                    draw_close_icon(
                        pixmap,
                        ccx,
                        ccy,
                        3.8 * ps,
                        1.6 * ps,
                        if close_hov {
                            theme::danger_fg()
                        } else {
                            theme::text()
                        },
                    );
                    self.hit_regions.push((crect, SwitcherHit::Close(idx)));
                }
            }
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
        let mut sw = SwitcherState::new(
            vec![dummy_win(0), dummy_win(1), dummy_win(2)],
            false,
            true,
            SwitcherHoldMod::Alt,
            false,
        );
        assert_eq!(sw.selected, 1);
        sw.step(false);
        assert_eq!(sw.selected, 2);
        sw.step(false);
        assert_eq!(sw.selected, 0);
        sw.step(true);
        assert_eq!(sw.selected, 2);

        let sw_rev = SwitcherState::new(
            vec![dummy_win(0), dummy_win(1), dummy_win(2)],
            true,
            true,
            SwitcherHoldMod::Alt,
            false,
        );
        assert_eq!(sw_rev.selected, 2);
    }

    #[test]
    fn switcher_remove_window_adjusts_selection() {
        let mut sw = SwitcherState::new(
            vec![dummy_win(0), dummy_win(1), dummy_win(2)],
            false,
            true,
            SwitcherHoldMod::Alt,
            false,
        );
        sw.selected = 2;
        assert!(sw.remove_window_by_id("0x2"));
        assert_eq!(sw.windows.len(), 2);
        assert_eq!(sw.selected, 1);
        assert!(!sw.remove_window_by_id("0x999"));
        assert!(sw.remove_window_by_id("0x0"));
        assert_eq!(sw.selected, 0);
        assert!(sw.remove_window_by_id("0x1"));
        assert!(sw.windows.is_empty());
        assert_eq!(sw.selected, 0);
    }

    #[test]
    fn switcher_wraps_many_windows_into_multiple_rows_and_exposes_close_button() {
        let wins: Vec<SwitcherWindow> = (0..10).map(dummy_win).collect();
        let mut sw = SwitcherState::new(wins, false, true, SwitcherHoldMod::Alt, false);
        sw.anim_progress = 1.0;
        let mut canvas = Pixmap::new(1280, 800).unwrap();
        let mut text = TextRenderer::new();
        let mut icons = IconCache::new();
        sw.render(&mut canvas, 1.0, &mut text, &mut icons);
        let cards: Vec<RectF> = sw
            .hit_regions
            .iter()
            .filter_map(|(r, h)| matches!(h, SwitcherHit::Card(_)).then_some(*r))
            .collect();
        assert_eq!(cards.len(), 10);
        let close_hit = sw
            .hit_regions
            .iter()
            .find(|(_, h)| *h == SwitcherHit::Close(sw.selected))
            .map(|(r, _)| *r)
            .expect("selected card must have a close button");
        assert_eq!(
            sw.hit_test(
                close_hit.x + close_hit.w * 0.5,
                close_hit.y + close_hit.h * 0.5
            ),
            Some(SwitcherHit::Close(sw.selected))
        );
        let first_y = cards[0].y;
        assert!(
            cards.iter().any(|r| (r.y - first_y).abs() > 20.0),
            "expected multi-row layout for 10 windows"
        );
        let start = sw.selected;
        sw.step_row(true);
        assert_eq!(sw.selected, (start + sw.last_cols) % 10);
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
        let mut sw = SwitcherState::new(wins, false, true, SwitcherHoldMod::Alt, false);
        let mut canvas = Pixmap::new(3440, 1440).unwrap();
        let mut text = TextRenderer::new();
        let mut icons = IconCache::new();
        sw.render(&mut canvas, 1.0, &mut text, &mut icons);
        let card_count = sw
            .hit_regions
            .iter()
            .filter(|(_, h)| matches!(h, SwitcherHit::Card(_)))
            .count();
        assert_eq!(card_count, 5);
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
