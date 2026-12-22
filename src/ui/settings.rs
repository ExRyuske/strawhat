use crate::config::Config;
use crate::i18n::tr;
use crate::ui::draw::{
    draw_close_icon, draw_gear_icon, draw_shadow_rounded_rect, fill_rounded_rect,
    stroke_rounded_rect, theme, TextRenderer,
};
use crate::ui::overview::{ease_out_quart, RectF};
use tiny_skia::{Color, FillRule, Paint, PathBuilder, Pixmap, Transform};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SettingsTab {
    General,
    Shortcuts,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SettingsHit {
    Close,
    Tab(SettingsTab),
    Language(String),
    Toggle(String),
    ShortcutRow(String),
    ResetDefaults,
    Done,
}

pub struct SettingsState {
    pub tab: SettingsTab,
    pub selected_idx: usize,
    pub recording_id: Option<String>,
    pub hover: Option<SettingsHit>,
    pub scroll_y: f32,
    pub max_scroll_y: f32,
    pub status_msg: Option<(String, bool)>,
    pub anim_progress: f32,
    pub panel_rect: Option<RectF>,
    pub hit_regions: Vec<(RectF, SettingsHit)>,
}

impl SettingsState {
    pub fn new() -> Self {
        Self {
            tab: SettingsTab::General,
            selected_idx: 0,
            recording_id: None,
            hover: None,
            scroll_y: 0.0,
            max_scroll_y: 0.0,
            status_msg: None,
            anim_progress: 0.0,
            panel_rect: None,
            hit_regions: Vec::new(),
        }
    }

    pub fn set_tab(&mut self, tab: SettingsTab) {
        if self.tab != tab {
            self.tab = tab;
            self.recording_id = None;
            self.selected_idx = 0;
            self.scroll_y = 0.0;
            self.status_msg = None;
        }
    }

    #[cfg(test)]
    pub fn is_recording(&self) -> bool {
        self.recording_id.is_some()
    }

    pub fn start_recording(&mut self, id: String) {
        self.recording_id = Some(id);
        self.status_msg = None;
    }

    pub fn cancel_recording(&mut self) -> bool {
        self.recording_id.take().is_some()
    }

    pub fn scroll_by(&mut self, dy: f32) {
        self.scroll_y = (self.scroll_y + dy).clamp(0.0, self.max_scroll_y);
    }

    pub fn set_status(&mut self, msg: impl Into<String>, is_err: bool) {
        self.status_msg = Some((msg.into(), is_err));
    }

    pub fn hit_test(&self, px: f32, py: f32) -> Option<SettingsHit> {
        for (rect, hit) in self.hit_regions.iter().rev() {
            if rect.contains(px, py) {
                return Some(hit.clone());
            }
        }
        None
    }

    pub fn render(
        &mut self,
        pixmap: &mut Pixmap,
        scale: f32,
        text: &mut TextRenderer,
        config: &Config,
    ) {
        self.hit_regions.clear();
        let sw = pixmap.width() as f32;
        let sh = pixmap.height() as f32;
        let s = scale.max(1.0);
        let ease = ease_out_quart(self.anim_progress.clamp(0.0, 1.0));
        let pop = 0.96 + 0.04 * ease;

        // Soft dimmed modal backdrop
        pixmap.fill(Color::from_rgba8(8, 10, 15, (150.0 * ease).round() as u8));

        let base_w = (sw * 0.62).clamp(520.0 * s, 720.0 * s).min(sw - 40.0 * s);
        let base_h = (sh * 0.78).clamp(420.0 * s, 660.0 * s).min(sh - 40.0 * s);
        let pw = base_w * pop;
        let ph = base_h * pop;
        let px = (sw - pw) * 0.5;
        let py = (sh - ph) * 0.5;
        let ps = s * pop;
        let pr = 18.0 * ps;
        self.panel_rect = Some(RectF {
            x: px,
            y: py,
            w: pw,
            h: ph,
        });

        draw_shadow_rounded_rect(pixmap, px, py, pw, ph, pr, 5);
        fill_rounded_rect(pixmap, px, py, pw, ph, pr, theme::dock_bg());
        stroke_rounded_rect(pixmap, px, py, pw, ph, pr, 1.2 * ps, theme::border());

        // Header (title + close button)
        let pad_x = 24.0 * ps;
        let hdr_h = 62.0 * ps;
        draw_gear_icon(
            pixmap,
            px + pad_x + 10.0 * ps,
            py + hdr_h * 0.5,
            9.5 * ps,
            theme::accent(),
        );
        text.draw(
            pixmap,
            tr("Настройки", "Settings"),
            px + pad_x + 28.0 * ps,
            py + hdr_h * 0.5 + 6.0 * ps,
            18.0 * ps,
            theme::text(),
            true,
        );

        // Close button
        let cr = 14.0 * ps;
        let ccx = px + pw - pad_x - cr;
        let ccy = py + hdr_h * 0.5;
        let crect = RectF {
            x: ccx - cr,
            y: ccy - cr,
            w: cr * 2.0,
            h: cr * 2.0,
        };
        let close_hov = matches!(self.hover, Some(SettingsHit::Close));
        fill_rounded_rect(
            pixmap,
            crect.x,
            crect.y,
            crect.w,
            crect.h,
            cr,
            if close_hov {
                theme::danger()
            } else {
                theme::surface_hover()
            },
        );
        draw_close_icon(
            pixmap,
            ccx,
            ccy,
            4.5 * ps,
            1.7 * ps,
            if close_hov {
                theme::danger_fg()
            } else {
                theme::text()
            },
        );
        self.hit_regions.push((crect, SettingsHit::Close));

        // Tab bar (General | Shortcuts)
        let tab_y = py + hdr_h;
        let tab_h = 30.0 * ps;
        let tabs = [
            (SettingsTab::General, tr("Общие", "General")),
            (SettingsTab::Shortcuts, tr("Горячие клавиши", "Shortcuts")),
        ];
        let mut tx = px + pad_x;
        for (tab_kind, tab_lbl) in tabs {
            let active = self.tab == tab_kind;
            let hov = matches!(self.hover, Some(SettingsHit::Tab(t)) if t == tab_kind);
            let tab_w = text.measure(tab_lbl, 12.5 * ps, active) + 26.0 * ps;
            let trect = RectF {
                x: tx,
                y: tab_y,
                w: tab_w,
                h: tab_h,
            };
            fill_rounded_rect(
                pixmap,
                trect.x,
                trect.y,
                trect.w,
                trect.h,
                tab_h * 0.5,
                if active {
                    theme::accent_soft()
                } else if hov {
                    theme::surface_hover()
                } else {
                    theme::surface()
                },
            );
            stroke_rounded_rect(
                pixmap,
                trect.x,
                trect.y,
                trect.w,
                trect.h,
                tab_h * 0.5,
                if active { 1.2 * ps } else { 1.0 * ps },
                if active {
                    theme::accent()
                } else {
                    theme::border_subtle()
                },
            );
            text.draw_centered(
                pixmap,
                tab_lbl,
                trect.x + trect.w * 0.5,
                trect.y + trect.h * 0.5 + 4.3 * ps,
                12.5 * ps,
                if active {
                    theme::accent()
                } else {
                    theme::text_muted()
                },
                active,
            );
            self.hit_regions.push((trect, SettingsHit::Tab(tab_kind)));
            tx += tab_w + 10.0 * ps;
        }

        let hint = match self.tab {
            SettingsTab::General => tr("Изменения применяются сразу", "Changes apply immediately"),
            SettingsTab::Shortcuts => tr(
                "Кликните по клавише, чтобы перезаписать (Esc — отмена)",
                "Click a shortcut to rebind (Esc to cancel)",
            ),
        };
        let hint_x = tx + 4.0 * ps;
        let hint_max = px + pw - pad_x - hint_x;
        if hint_max >= 80.0 * ps {
            let hint_disp = text.ellipsize(hint, hint_max, 11.5 * ps, false);
            text.draw(
                pixmap,
                &hint_disp,
                hint_x,
                tab_y + tab_h * 0.5 + 4.0 * ps,
                11.5 * ps,
                theme::text_muted(),
                false,
            );
        }

        // Scrollable content area
        let list_top = tab_y + tab_h + 14.0 * ps;
        let footer_h = 64.0 * ps;
        let list_h = (py + ph - footer_h - list_top).max(80.0 * ps);
        let list_w = pw - pad_x * 2.0;
        let row_h = 46.0 * ps;
        let row_gap = 8.0 * ps;

        let total_rows = match self.tab {
            SettingsTab::General => 1 + config.toggle_items().len(),
            SettingsTab::Shortcuts => config.shortcuts.entries().len(),
        };
        let total_h = total_rows as f32 * row_h + total_rows.saturating_sub(1) as f32 * row_gap;
        self.max_scroll_y = (total_h - list_h).max(0.0);
        self.scroll_y = self.scroll_y.clamp(0.0, self.max_scroll_y);

        let list_right_pad = if self.max_scroll_y > 1.0 {
            12.0 * ps
        } else {
            0.0
        };
        let eff_w = list_w - list_right_pad;

        match self.tab {
            SettingsTab::General => {
                // Row 0: Interface language selector
                let ry0 = list_top - self.scroll_y;
                if ry0 + row_h >= list_top && ry0 <= list_top + list_h {
                    let rrect = RectF {
                        x: px + pad_x,
                        y: ry0,
                        w: eff_w,
                        h: row_h,
                    };
                    let is_sel = self.selected_idx == 0;
                    fill_rounded_rect(
                        pixmap,
                        rrect.x,
                        rrect.y,
                        rrect.w,
                        rrect.h,
                        11.0 * ps,
                        theme::surface(),
                    );
                    stroke_rounded_rect(
                        pixmap,
                        rrect.x,
                        rrect.y,
                        rrect.w,
                        rrect.h,
                        11.0 * ps,
                        if is_sel { 1.6 * ps } else { 1.0 * ps },
                        if is_sel {
                            theme::accent()
                        } else {
                            theme::border_subtle()
                        },
                    );

                    let norm_lang = match config.language.trim().to_ascii_lowercase().as_str() {
                        "ru" | "rus" | "russian" => "ru",
                        "en" | "eng" | "english" => "en",
                        _ => "auto",
                    };
                    let langs = [("auto", tr("Авто", "Auto")), ("en", "EN"), ("ru", "RU")];
                    let seg_fs = 11.5 * ps;
                    let seg_h = 24.0 * ps;
                    let seg_pad = 3.0 * ps;
                    let seg_ws: Vec<f32> = langs
                        .iter()
                        .map(|(_, lbl)| {
                            (text.measure(lbl, seg_fs, true) + 18.0 * ps).max(40.0 * ps)
                        })
                        .collect();
                    let pill_w = seg_ws.iter().sum::<f32>() + seg_pad * 2.0;
                    let pill_h = seg_h + seg_pad * 2.0;
                    let pill_x = rrect.x + rrect.w - pill_w - 10.0 * ps;
                    let pill_y = rrect.y + (rrect.h - pill_h) * 0.5;

                    let lbl_max = (pill_x - rrect.x - 24.0 * ps).max(60.0);
                    let lbl_disp = text.ellipsize(
                        tr("Язык интерфейса", "Interface language"),
                        lbl_max,
                        13.5 * ps,
                        false,
                    );
                    text.draw(
                        pixmap,
                        &lbl_disp,
                        rrect.x + 14.0 * ps,
                        rrect.y + rrect.h * 0.5 + 4.8 * ps,
                        13.5 * ps,
                        theme::text(),
                        false,
                    );

                    fill_rounded_rect(
                        pixmap,
                        pill_x,
                        pill_y,
                        pill_w,
                        pill_h,
                        pill_h * 0.5,
                        theme::card_bg(),
                    );
                    stroke_rounded_rect(
                        pixmap,
                        pill_x,
                        pill_y,
                        pill_w,
                        pill_h,
                        pill_h * 0.5,
                        1.0 * ps,
                        theme::border(),
                    );
                    let cy0 = ry0.max(list_top);
                    let cy1 = (ry0 + row_h).min(list_top + list_h);
                    let mut sx = pill_x + seg_pad;
                    for ((code, lbl), sw_i) in langs.iter().zip(seg_ws.iter()) {
                        let srect = RectF {
                            x: sx,
                            y: pill_y + seg_pad,
                            w: *sw_i,
                            h: seg_h,
                        };
                        let active = norm_lang == *code;
                        let hov =
                            matches!(&self.hover, Some(SettingsHit::Language(h)) if h == code);
                        if active || hov {
                            fill_rounded_rect(
                                pixmap,
                                srect.x,
                                srect.y,
                                srect.w,
                                srect.h,
                                seg_h * 0.5,
                                if active {
                                    theme::accent()
                                } else {
                                    theme::surface_hover()
                                },
                            );
                        }
                        text.draw_centered(
                            pixmap,
                            lbl,
                            srect.x + srect.w * 0.5,
                            srect.y + srect.h * 0.5 + 3.9 * ps,
                            seg_fs,
                            if active {
                                theme::accent_fg()
                            } else {
                                theme::text()
                            },
                            active,
                        );
                        let h_y0 = srect.y.max(cy0);
                        let h_y1 = (srect.y + srect.h).min(cy1);
                        if h_y1 > h_y0 {
                            self.hit_regions.push((
                                RectF {
                                    x: srect.x,
                                    y: h_y0,
                                    w: srect.w,
                                    h: h_y1 - h_y0,
                                },
                                SettingsHit::Language((*code).to_string()),
                            ));
                        }
                        sx += *sw_i;
                    }
                }

                // Rows 1..=N: Toggle switches
                let toggles = config.toggle_items();
                for (ti, (id, label, enabled)) in toggles.iter().enumerate() {
                    let row_idx = ti + 1;
                    let ry = list_top + row_idx as f32 * (row_h + row_gap) - self.scroll_y;
                    if ry + row_h < list_top || ry > list_top + list_h {
                        continue;
                    }
                    let rrect = RectF {
                        x: px + pad_x,
                        y: ry,
                        w: eff_w,
                        h: row_h,
                    };
                    let is_sel = row_idx == self.selected_idx;
                    let is_hov = matches!(&self.hover, Some(SettingsHit::Toggle(h)) if h == id);
                    fill_rounded_rect(
                        pixmap,
                        rrect.x,
                        rrect.y,
                        rrect.w,
                        rrect.h,
                        11.0 * ps,
                        if is_hov {
                            theme::surface_hover()
                        } else {
                            theme::surface()
                        },
                    );
                    stroke_rounded_rect(
                        pixmap,
                        rrect.x,
                        rrect.y,
                        rrect.w,
                        rrect.h,
                        11.0 * ps,
                        if is_sel { 1.6 * ps } else { 1.0 * ps },
                        if is_sel {
                            theme::accent()
                        } else {
                            theme::border_subtle()
                        },
                    );

                    let sw_w = 42.0 * ps;
                    let sw_h = 24.0 * ps;
                    let sw_x = rrect.x + rrect.w - sw_w - 12.0 * ps;
                    let sw_y = rrect.y + (rrect.h - sw_h) * 0.5;

                    let lbl_max = (sw_x - rrect.x - 24.0 * ps).max(60.0);
                    let lbl_disp = text.ellipsize(label, lbl_max, 13.5 * ps, false);
                    text.draw(
                        pixmap,
                        &lbl_disp,
                        rrect.x + 14.0 * ps,
                        rrect.y + rrect.h * 0.5 + 4.8 * ps,
                        13.5 * ps,
                        theme::text(),
                        false,
                    );

                    fill_rounded_rect(
                        pixmap,
                        sw_x,
                        sw_y,
                        sw_w,
                        sw_h,
                        sw_h * 0.5,
                        if *enabled {
                            theme::accent()
                        } else {
                            theme::card_bg()
                        },
                    );
                    if !*enabled {
                        stroke_rounded_rect(
                            pixmap,
                            sw_x,
                            sw_y,
                            sw_w,
                            sw_h,
                            sw_h * 0.5,
                            1.0 * ps,
                            theme::border(),
                        );
                    }
                    let knob_r = 8.5 * ps;
                    let kx = if *enabled {
                        sw_x + sw_w - sw_h * 0.5
                    } else {
                        sw_x + sw_h * 0.5
                    };
                    let ky = sw_y + sw_h * 0.5;
                    let mut pb = PathBuilder::new();
                    pb.push_circle(kx, ky, knob_r);
                    if let Some(p) = pb.finish() {
                        let mut paint = Paint::default();
                        paint.set_color(if *enabled {
                            theme::accent_fg()
                        } else {
                            theme::text_muted()
                        });
                        paint.anti_alias = true;
                        pixmap.fill_path(
                            &p,
                            &paint,
                            FillRule::Winding,
                            Transform::identity(),
                            None,
                        );
                    }

                    let cy0 = ry.max(list_top);
                    let cy1 = (ry + row_h).min(list_top + list_h);
                    self.hit_regions.push((
                        RectF {
                            x: rrect.x,
                            y: cy0,
                            w: rrect.w,
                            h: (cy1 - cy0).max(1.0),
                        },
                        SettingsHit::Toggle((*id).to_string()),
                    ));
                }
            }
            SettingsTab::Shortcuts => {
                let entries = config.shortcuts.entries();
                for (i, (id, label, binding)) in entries.iter().enumerate() {
                    let ry = list_top + i as f32 * (row_h + row_gap) - self.scroll_y;
                    if ry + row_h < list_top || ry > list_top + list_h {
                        continue;
                    }
                    let rrect = RectF {
                        x: px + pad_x,
                        y: ry,
                        w: eff_w,
                        h: row_h,
                    };
                    let is_rec = self.recording_id.as_deref() == Some(*id);
                    let is_sel = i == self.selected_idx;
                    let is_hov =
                        matches!(&self.hover, Some(SettingsHit::ShortcutRow(h)) if h == id);

                    fill_rounded_rect(
                        pixmap,
                        rrect.x,
                        rrect.y,
                        rrect.w,
                        rrect.h,
                        11.0 * ps,
                        if is_rec {
                            theme::accent_alpha(48)
                        } else if is_hov {
                            theme::surface_hover()
                        } else {
                            theme::surface()
                        },
                    );
                    stroke_rounded_rect(
                        pixmap,
                        rrect.x,
                        rrect.y,
                        rrect.w,
                        rrect.h,
                        11.0 * ps,
                        if is_rec || is_sel { 1.6 * ps } else { 1.0 * ps },
                        if is_rec || is_sel {
                            theme::accent()
                        } else {
                            theme::border_subtle()
                        },
                    );

                    let key_label = if is_rec {
                        tr("Нажмите клавиши…", "Press keys…").to_string()
                    } else {
                        (*binding).to_string()
                    };
                    let key_fs = 12.0 * ps;
                    let pill_w = (text.measure(&key_label, key_fs, true) + 24.0 * ps)
                        .clamp(92.0 * ps, eff_w * 0.50);
                    let pill_h = 28.0 * ps;
                    let pill_x = rrect.x + rrect.w - pill_w - 10.0 * ps;
                    let pill_y = rrect.y + (rrect.h - pill_h) * 0.5;

                    let lbl_max = (pill_x - rrect.x - 24.0 * ps).max(60.0);
                    let lbl_disp = text.ellipsize(label, lbl_max, 13.5 * ps, false);
                    text.draw(
                        pixmap,
                        &lbl_disp,
                        rrect.x + 14.0 * ps,
                        rrect.y + rrect.h * 0.5 + 4.8 * ps,
                        13.5 * ps,
                        theme::text(),
                        false,
                    );

                    fill_rounded_rect(
                        pixmap,
                        pill_x,
                        pill_y,
                        pill_w,
                        pill_h,
                        8.0 * ps,
                        if is_rec {
                            theme::accent()
                        } else {
                            theme::card_bg()
                        },
                    );
                    stroke_rounded_rect(
                        pixmap,
                        pill_x,
                        pill_y,
                        pill_w,
                        pill_h,
                        8.0 * ps,
                        1.0 * ps,
                        if is_rec {
                            theme::accent()
                        } else {
                            theme::border()
                        },
                    );
                    let key_disp = text.ellipsize(&key_label, pill_w - 14.0 * ps, key_fs, true);
                    text.draw_centered(
                        pixmap,
                        &key_disp,
                        pill_x + pill_w * 0.5,
                        pill_y + pill_h * 0.5 + 4.1 * ps,
                        key_fs,
                        if is_rec {
                            theme::accent_fg()
                        } else {
                            theme::text()
                        },
                        true,
                    );

                    let cy0 = ry.max(list_top);
                    let cy1 = (ry + row_h).min(list_top + list_h);
                    self.hit_regions.push((
                        RectF {
                            x: rrect.x,
                            y: cy0,
                            w: rrect.w,
                            h: (cy1 - cy0).max(1.0),
                        },
                        SettingsHit::ShortcutRow((*id).to_string()),
                    ));
                }
            }
        }

        // Scrollbar
        if self.max_scroll_y > 1.0 {
            let track_x = px + pw - pad_x - 5.0 * ps;
            let track_w = 5.0 * ps;
            let thumb_h = ((list_h / total_h) * list_h).clamp(28.0 * ps, list_h * 0.8);
            let thumb_y = list_top + (self.scroll_y / self.max_scroll_y) * (list_h - thumb_h);
            fill_rounded_rect(
                pixmap,
                track_x,
                list_top,
                track_w,
                list_h,
                track_w * 0.5,
                Color::from_rgba8(255, 255, 255, 20),
            );
            fill_rounded_rect(
                pixmap,
                track_x,
                thumb_y,
                track_w,
                thumb_h,
                track_w * 0.5,
                theme::text_muted(),
            );
        }

        // Footer buttons & status message
        let foot_y = py + ph - footer_h;
        let btn_h = 34.0 * ps;
        let btn_y = foot_y + (footer_h - btn_h) * 0.5;
        let reset_lbl = tr("Сбросить по умолчанию", "Reset to defaults");
        let reset_w = text.measure(reset_lbl, 12.5 * ps, false) + 28.0 * ps;
        let reset_rect = RectF {
            x: px + pad_x,
            y: btn_y,
            w: reset_w,
            h: btn_h,
        };
        let reset_hov = matches!(self.hover, Some(SettingsHit::ResetDefaults));
        fill_rounded_rect(
            pixmap,
            reset_rect.x,
            reset_rect.y,
            reset_rect.w,
            reset_rect.h,
            9.0 * ps,
            if reset_hov {
                theme::surface_hover()
            } else {
                theme::surface()
            },
        );
        stroke_rounded_rect(
            pixmap,
            reset_rect.x,
            reset_rect.y,
            reset_rect.w,
            reset_rect.h,
            9.0 * ps,
            1.0 * ps,
            theme::border(),
        );
        text.draw_centered(
            pixmap,
            reset_lbl,
            reset_rect.x + reset_rect.w * 0.5,
            reset_rect.y + reset_rect.h * 0.5 + 4.3 * ps,
            12.5 * ps,
            theme::text(),
            false,
        );
        self.hit_regions
            .push((reset_rect, SettingsHit::ResetDefaults));

        let done_lbl = tr("Готово", "Done");
        let done_w = (text.measure(done_lbl, 13.0 * ps, true) + 34.0 * ps).max(96.0 * ps);
        let done_rect = RectF {
            x: px + pw - pad_x - done_w,
            y: btn_y,
            w: done_w,
            h: btn_h,
        };
        let done_hov = matches!(self.hover, Some(SettingsHit::Done));
        fill_rounded_rect(
            pixmap,
            done_rect.x,
            done_rect.y,
            done_rect.w,
            done_rect.h,
            9.0 * ps,
            if done_hov {
                theme::accent_alpha(225)
            } else {
                theme::accent()
            },
        );
        text.draw_centered(
            pixmap,
            done_lbl,
            done_rect.x + done_rect.w * 0.5,
            done_rect.y + done_rect.h * 0.5 + 4.5 * ps,
            13.0 * ps,
            theme::accent_fg(),
            true,
        );
        self.hit_regions.push((done_rect, SettingsHit::Done));

        if let Some((msg, is_err)) = &self.status_msg {
            let sx = reset_rect.x + reset_rect.w + 14.0 * ps;
            let smax = (done_rect.x - sx - 14.0 * ps).max(40.0);
            let mdisp = text.ellipsize(msg, smax, 12.0 * ps, false);
            text.draw_centered(
                pixmap,
                &mdisp,
                sx + smax * 0.5,
                btn_y + btn_h * 0.5 + 4.2 * ps,
                12.0 * ps,
                if *is_err {
                    theme::danger()
                } else {
                    theme::accent()
                },
                false,
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_renders_general_and_shortcuts_tabs() {
        let mut st = SettingsState::new();
        st.anim_progress = 1.0;
        let cfg = Config::default();
        let mut pm = Pixmap::new(1280, 800).unwrap();
        let mut text = TextRenderer::new();

        // General tab (default)
        st.render(&mut pm, 1.0, &mut text, &cfg);
        assert!(st.panel_rect.is_some());
        assert!(st
            .hit_regions
            .iter()
            .any(|(_, h)| matches!(h, SettingsHit::Tab(SettingsTab::Shortcuts))));
        assert!(st
            .hit_regions
            .iter()
            .any(|(_, h)| matches!(h, SettingsHit::Language(code) if code == "en")));
        assert!(st
            .hit_regions
            .iter()
            .any(|(_, h)| matches!(h, SettingsHit::Toggle(id) if id == "opaque_windows")));
        assert!(st
            .hit_regions
            .iter()
            .any(|(_, h)| matches!(h, SettingsHit::Toggle(id) if id == "focus_on_activate")));
        assert!(st
            .hit_regions
            .iter()
            .any(|(_, h)| matches!(h, SettingsHit::Toggle(id) if id == "floating_mode")));
        assert!(st
            .hit_regions
            .iter()
            .any(|(_, h)| matches!(h, SettingsHit::ResetDefaults)));
        assert!(st
            .hit_regions
            .iter()
            .any(|(_, h)| matches!(h, SettingsHit::Done)));

        // Switch to Shortcuts tab
        st.set_tab(SettingsTab::Shortcuts);
        st.render(&mut pm, 1.0, &mut text, &cfg);
        assert!(st
            .hit_regions
            .iter()
            .any(|(_, h)| matches!(h, SettingsHit::ShortcutRow(id) if id == "switcher_next")));

        st.start_recording("switcher_next".to_string());
        assert!(st.is_recording());
        assert!(st.cancel_recording());
        assert!(!st.is_recording());
    }
}
