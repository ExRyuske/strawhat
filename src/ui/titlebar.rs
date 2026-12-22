use crate::apps::icons::IconCache;
use crate::compositor::WindowInfo;
use crate::ui::draw::{
    draw_close_icon, draw_shadow_rounded_rect, fill_rect, fill_rounded_rect, stroke_rounded_rect,
    theme, TextRenderer,
};
use crate::ui::overview::RectF;
use std::collections::HashMap;
use std::fs;
use std::time::Instant;
use tiny_skia::{Color, LineCap, Paint, PathBuilder, Pixmap, Stroke, Transform};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TitlebarHit {
    DragArea,
    Minimize,
    Maximize,
    Close,
}

/// Uncached version of `window_has_csd` for one-shot geometry/inset queries.
pub fn window_has_csd_uncached(win: &WindowInfo) -> bool {
    let mut cache = HashMap::new();
    window_has_csd(win, &mut cache)
}

/// Detects whether a window already draws its own client-side decorations (CSD)
/// with native titlebar buttons (GTK3/4, libadwaita, Firefox, Chromium, Electron, etc.).
pub fn window_has_csd(win: &WindowInfo, cache: &mut HashMap<i32, bool>) -> bool {
    let app = win.app_id.to_ascii_lowercase();
    if app == "com.obsproject.studio"
        || app == "obs"
        || app == "opencode"
        || app.starts_with("ai.opencode.")
    {
        return false;
    }

    if win.pid > 0 {
        if let Some(&cached) = cache.get(&win.pid) {
            return cached;
        }
        let maps_path = format!("/proc/{}/maps", win.pid);
        if let Ok(maps) = fs::read_to_string(&maps_path) {
            let lower = maps.to_ascii_lowercase();
            let has_qt = lower.contains("libqt5") || lower.contains("libqt6");
            let has_strict_csd = lower.contains("libadwaita")
                || lower.contains("libhandy")
                || lower.contains("libxul")
                || lower.contains("/brave")
                || lower.contains("/chrome")
                || lower.contains("/vivaldi")
                || lower.contains("/opera")
                || lower.contains("/msedge");
            let has_electron = lower.contains("chromium") || lower.contains("electron");
            let has_csd_lib = has_strict_csd || (has_electron && !has_qt);
            cache.insert(win.pid, has_csd_lib);
            if has_csd_lib {
                return true;
            }
        }
    }

    const CSD_EXACT: &[&str] = &[
        "code",
        "code-oss",
        "code-insiders",
        "code-url-handler",
        "vscodium",
        "codium",
        "zen",
        "zen-browser",
        "app.zen_browser.zen",
        "zed",
        "dev.zed.zed",
        "steam",
        "lutris",
        "heroic",
        "nautilus",
        "gedit",
        "bottles",
        "flatseal",
        "loupe",
        "evince",
        "papers",
        "obsidian",
        "slack",
        "element",
        "signal",
        "discord",
        "vesktop",
        "armcord",
        "webcord",
        "linux-wallpaperengine",
    ];
    if CSD_EXACT.contains(&app.as_str()) {
        return true;
    }

    const CSD_SUBSTR: &[&str] = &[
        "org.cachyos.",
        "org.gnome.",
        "gnome-",
        "firefox",
        "librewolf",
        "floorp",
        "waterfox",
        "chromium",
        "brave",
        "google-chrome",
        "vivaldi",
        "opera",
        "microsoft-edge",
        "msedge",
        "cursor",
        "windsurf",
        "org.telegram.",
        "spotify",
    ];
    CSD_SUBSTR.iter().any(|p| app.contains(p))
}

pub struct TitlebarState {
    pub window: WindowInfo,
    #[allow(dead_code)]
    pub icon_name: Option<String>,
    pub is_maximized: bool,
    pub hover: Option<TitlebarHit>,
    pub margin_left: i32,
    pub margin_top: i32,
    pub width: u32,
    pub height: u32,
    pub last_drag_click: Option<Instant>,
    hit_regions: Vec<(RectF, TitlebarHit)>,
}

impl TitlebarState {
    /// Always embeds the compact control capsule inside the top-right corner of the window,
    /// never floating as a detached bar above the window border.
    pub fn compute_layout(
        win: &WindowInfo,
        work_area: (i32, i32, i32, i32),
        _is_maximized: bool,
    ) -> (i32, i32, u32, u32, bool) {
        let (wx, wy, ww, _wh) = work_area;
        let compact_w = 96i32;
        let compact_h = 24i32;
        let w = compact_w.min(win.width.max(compact_w)) as u32;
        let x = (win.x + win.width - w as i32 - 6).clamp(wx, (wx + ww - w as i32).max(wx));
        let y = (win.y + 4).max(wy + 2);
        (x, y, w, compact_h as u32, true)
    }

    pub fn new(
        window: WindowInfo,
        icon_name: Option<String>,
        work_area: (i32, i32, i32, i32),
        is_maximized: bool,
    ) -> Self {
        let (margin_left, margin_top, width, height, _compact) =
            Self::compute_layout(&window, work_area, is_maximized);
        Self {
            window,
            icon_name,
            is_maximized,
            hover: None,
            margin_left,
            margin_top,
            width,
            height,
            last_drag_click: None,
            hit_regions: Vec::new(),
        }
    }

    pub fn hit_test(&self, px: f32, py: f32) -> TitlebarHit {
        for (rect, target) in self.hit_regions.iter().rev() {
            if rect.contains(px, py) {
                return *target;
            }
        }
        TitlebarHit::DragArea
    }

    pub fn render(
        &mut self,
        pixmap: &mut Pixmap,
        scale: f32,
        _text: &mut TextRenderer,
        _icons: &mut IconCache,
    ) {
        self.hit_regions.clear();
        pixmap.fill(Color::TRANSPARENT);
        let w = pixmap.width() as f32;
        let h = pixmap.height() as f32;
        let s = scale.max(1.0);
        let r = h * 0.5;

        // Sleek translucent pill tucked directly inside the window's top-right corner
        fill_rounded_rect(pixmap, 0.0, 0.0, w, h, r, theme::dock_bg());
        stroke_rounded_rect(
            pixmap,
            0.5,
            0.5,
            (w - 1.0).max(1.0),
            (h - 1.0).max(1.0),
            r,
            1.0 * s,
            theme::border_subtle(),
        );
        draw_grip_dots(
            pixmap,
            10.5 * s,
            h * 0.5,
            3.4 * s,
            1.15 * s,
            theme::text_muted(),
        );
        let drag_rect = RectF {
            x: 0.0,
            y: 0.0,
            w: 20.0 * s,
            h,
        };
        self.hit_regions.push((drag_rect, TitlebarHit::DragArea));
        self.draw_buttons(pixmap, w - 5.0 * s, h * 0.5, s, 23.0 * s, 9.5 * s);
    }

    fn draw_buttons(
        &mut self,
        pixmap: &mut Pixmap,
        right_edge: f32,
        cy: f32,
        s: f32,
        slot_w: f32,
        btn_r: f32,
    ) {
        let items = [
            (TitlebarHit::Close, right_edge - slot_w * 0.5),
            (TitlebarHit::Maximize, right_edge - slot_w * 1.5),
            (TitlebarHit::Minimize, right_edge - slot_w * 2.5),
        ];

        for (hit, cx) in items {
            let rect = RectF {
                x: cx - btn_r,
                y: cy - btn_r,
                w: btn_r * 2.0,
                h: btn_r * 2.0,
            };
            let hovered = self.hover == Some(hit);
            let bg = match (hit, hovered) {
                (TitlebarHit::Close, true) => theme::danger(),
                (_, true) => theme::hover_overlay(),
                _ => Color::TRANSPARENT,
            };
            if hovered {
                fill_rounded_rect(pixmap, rect.x, rect.y, rect.w, rect.h, btn_r, bg);
            }
            let fg = if hovered && hit == TitlebarHit::Close {
                theme::danger_fg()
            } else if hovered {
                theme::text()
            } else {
                theme::text_muted()
            };
            match hit {
                TitlebarHit::Minimize => {
                    fill_rect(pixmap, cx - 3.8 * s, cy - 0.8 * s, 7.6 * s, 1.6 * s, fg);
                }
                TitlebarHit::Maximize => {
                    if self.is_maximized {
                        stroke_rounded_rect(
                            pixmap,
                            cx - 2.3 * s,
                            cy - 4.4 * s,
                            6.2 * s,
                            6.2 * s,
                            1.0 * s,
                            1.15 * s,
                            fg,
                        );
                        fill_rounded_rect(
                            pixmap,
                            cx - 4.0 * s,
                            cy - 2.1 * s,
                            6.2 * s,
                            6.2 * s,
                            1.0 * s,
                            theme::surface(),
                        );
                        stroke_rounded_rect(
                            pixmap,
                            cx - 4.0 * s,
                            cy - 2.1 * s,
                            6.2 * s,
                            6.2 * s,
                            1.0 * s,
                            1.25 * s,
                            fg,
                        );
                    } else {
                        stroke_rounded_rect(
                            pixmap,
                            cx - 3.8 * s,
                            cy - 3.8 * s,
                            7.6 * s,
                            7.6 * s,
                            1.1 * s,
                            1.35 * s,
                            fg,
                        );
                    }
                }
                TitlebarHit::Close => {
                    draw_close_icon(pixmap, cx, cy, 3.6 * s, 1.55 * s, fg);
                }
                TitlebarHit::DragArea => {}
            }
            self.hit_regions.push((rect, hit));
        }
    }
}

fn draw_grip_dots(pixmap: &mut Pixmap, cx: f32, cy: f32, spacing: f32, r: f32, color: Color) {
    let mut paint = Paint::default();
    paint.set_color(color);
    paint.anti_alias = true;
    for ry in -1..=1 {
        for rx in [-0.5f32, 0.5f32] {
            let mut pb = PathBuilder::new();
            pb.push_circle(cx + rx * spacing, cy + ry as f32 * spacing, r);
            if let Some(path) = pb.finish() {
                pixmap.fill_path(
                    &path,
                    &paint,
                    tiny_skia::FillRule::Winding,
                    Transform::identity(),
                    None,
                );
            }
        }
    }
}

pub fn render_snap_preview(pixmap: &mut Pixmap, rect: RectF, scale: f32) {
    pixmap.fill(Color::TRANSPARENT);
    let s = scale.max(1.0);
    let r = 12.0 * s;
    draw_shadow_rounded_rect(pixmap, rect.x, rect.y, rect.w, rect.h, r, 4);
    fill_rounded_rect(
        pixmap,
        rect.x,
        rect.y,
        rect.w,
        rect.h,
        r,
        theme::accent_alpha(56),
    );
    stroke_rounded_rect(
        pixmap,
        rect.x,
        rect.y,
        rect.w,
        rect.h,
        r,
        2.2 * s,
        theme::accent(),
    );
    let mut pb = PathBuilder::new();
    pb.move_to(rect.x + r, rect.y + 2.5 * s);
    pb.line_to(rect.x + rect.w - r, rect.y + 2.5 * s);
    if let Some(path) = pb.finish() {
        let mut paint = Paint::default();
        paint.set_color(Color::from_rgba8(220, 236, 255, 110));
        paint.anti_alias = true;
        let stroke = Stroke {
            width: 1.0 * s,
            line_cap: LineCap::Round,
            ..Stroke::default()
        };
        pixmap.stroke_path(&path, &paint, &stroke, Transform::identity(), None);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mk(app_id: &str) -> WindowInfo {
        WindowInfo {
            id: "0x1".into(),
            stable_id: None,
            title: app_id.into(),
            app_id: app_id.into(),
            workspace_id: "1".into(),
            workspace_name: "1".into(),
            monitor: "DP-1".into(),
            x: 0,
            y: 0,
            width: 800,
            height: 600,
            floating: true,
            focused: true,
            minimized: false,
            fullscreen: false,
            pid: 0,
        }
    }

    #[test]
    fn csd_detection_keeps_faugus_and_standard_gtk_with_titlebar() {
        let mut cache = HashMap::new();
        assert!(!window_has_csd(&mk("faugus-launcher"), &mut cache));
        assert!(!window_has_csd(
            &mk("io.github.Faugus.faugus-launcher"),
            &mut cache
        ));
        assert!(!window_has_csd(&mk("pavucontrol"), &mut cache));
        assert!(!window_has_csd(&mk("thunar"), &mut cache));
        assert!(!window_has_csd(&mk("com.obsproject.Studio"), &mut cache));
        assert!(!window_has_csd(&mk("obs"), &mut cache));
        assert!(!window_has_csd(&mk("OpenCode"), &mut cache));
        assert!(!window_has_csd(&mk("opencode"), &mut cache));
        assert!(!window_has_csd(&mk("ai.opencode.desktop"), &mut cache));
        assert!(window_has_csd(&mk("code"), &mut cache));
        assert!(window_has_csd(&mk("Code"), &mut cache));
        assert!(window_has_csd(&mk("brave-browser"), &mut cache));
        assert!(window_has_csd(&mk("brave-origin-bin"), &mut cache));
        assert!(window_has_csd(&mk("discord"), &mut cache));
        assert!(window_has_csd(&mk("firefox"), &mut cache));
        assert!(window_has_csd(&mk("org.gnome.Nautilus"), &mut cache));
    }
}
