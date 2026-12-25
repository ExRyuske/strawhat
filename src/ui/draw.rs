use crate::apps::icons::IconCache;
use fontdue::{Font, FontSettings, Metrics};
use std::collections::HashMap;
use tiny_skia::{
    Color, FillRule, FilterQuality, LineCap, Mask, Paint, Path, PathBuilder, Pixmap, PixmapPaint,
    Rect, Stroke, Transform,
};

const FONT_REGULAR: &[u8] = include_bytes!("../../assets/fonts/DejaVuSans.ttf");
const FONT_BOLD: &[u8] = include_bytes!("../../assets/fonts/DejaVuSans-Bold.ttf");

pub mod theme {
    use crate::ui::theme as sys;
    use tiny_skia::Color;

    fn c((r, g, b): (u8, u8, u8), a: u8) -> Color {
        Color::from_rgba8(r, g, b, a)
    }

    #[allow(dead_code)]
    pub fn is_light() -> bool {
        sys::current().is_light
    }
    pub fn canvas_bg() -> Color {
        c(sys::current().bg, 255)
    }
    pub fn backdrop_tint() -> Color {
        let p = sys::current();
        c(p.bg, if p.is_light { 180 } else { 195 })
    }
    pub fn dock_bg() -> Color {
        c(sys::current().surface, 232)
    }
    pub fn tray_bg() -> Color {
        let p = sys::current();
        if p.is_light {
            c(p.bg, 150)
        } else {
            Color::from_rgba8(14, 15, 20, 120)
        }
    }
    pub fn card_bg() -> Color {
        c(sys::current().bg, 255)
    }
    pub fn caption_pill_bg() -> Color {
        if sys::current().is_light {
            Color::from_rgba8(246, 247, 250, 224)
        } else {
            Color::from_rgba8(14, 16, 22, 208)
        }
    }
    pub fn surface() -> Color {
        c(sys::current().surface, 240)
    }
    pub fn surface_hover() -> Color {
        c(sys::current().surface_hover, 248)
    }
    pub fn surface_selected() -> Color {
        c(sys::current().surface_selected, 245)
    }
    pub fn hover_overlay() -> Color {
        if sys::current().is_light {
            Color::from_rgba8(0, 0, 0, 22)
        } else {
            Color::from_rgba8(255, 255, 255, 28)
        }
    }
    pub fn border() -> Color {
        c(sys::current().border, 230)
    }
    pub fn border_subtle() -> Color {
        if sys::current().is_light {
            Color::from_rgba8(0, 0, 0, 36)
        } else {
            Color::from_rgba8(255, 255, 255, 42)
        }
    }
    pub fn accent() -> Color {
        c(sys::current().accent, 255)
    }
    pub fn accent_fg() -> Color {
        c(sys::current().accent_fg, 255)
    }
    pub fn accent_alpha(a: u8) -> Color {
        c(sys::current().accent, a)
    }
    pub fn accent_soft() -> Color {
        c(sys::current().accent, 46)
    }
    pub fn text() -> Color {
        c(sys::current().text, 255)
    }
    pub fn text_muted() -> Color {
        c(sys::current().text_muted, 255)
    }
    pub fn danger() -> Color {
        c(sys::current().danger, 240)
    }
    pub fn danger_fg() -> Color {
        c(sys::current().danger_fg, 255)
    }
}

pub struct TextRenderer {
    regular: Font,
    bold: Font,
    cache: HashMap<(char, u32, bool), (Metrics, Vec<u8>)>,
}

impl TextRenderer {
    pub fn new() -> Self {
        let regular = Font::from_bytes(FONT_REGULAR, FontSettings::default())
            .expect("embedded DejaVuSans.ttf must parse");
        let bold = Font::from_bytes(FONT_BOLD, FontSettings::default())
            .expect("embedded DejaVuSans-Bold.ttf must parse");
        Self {
            regular,
            bold,
            cache: HashMap::new(),
        }
    }

    fn glyph(&mut self, ch: char, px_size: f32, bold: bool) -> &(Metrics, Vec<u8>) {
        let key_size = (px_size * 2.0).round() as u32;
        let key = (ch, key_size, bold);
        if !self.cache.contains_key(&key) {
            let font = if bold { &self.bold } else { &self.regular };
            let raster = font.rasterize(ch, px_size);
            self.cache.insert(key, raster);
        }
        self.cache.get(&key).unwrap()
    }

    pub fn measure(&mut self, text: &str, px_size: f32, bold: bool) -> f32 {
        let mut w = 0.0f32;
        for ch in text.chars() {
            let (m, _) = self.glyph(ch, px_size, bold);
            w += m.advance_width;
        }
        w
    }

    pub fn ellipsize(&mut self, text: &str, max_width: f32, px_size: f32, bold: bool) -> String {
        if self.measure(text, px_size, bold) <= max_width {
            return text.to_string();
        }
        let ell = "…";
        let ell_w = self.measure(ell, px_size, bold);
        if ell_w >= max_width {
            return ell.to_string();
        }
        let mut out = String::new();
        let mut w = 0.0f32;
        for ch in text.chars() {
            let cw = self.glyph(ch, px_size, bold).0.advance_width;
            if w + cw + ell_w > max_width {
                break;
            }
            out.push(ch);
            w += cw;
        }
        out.trim_end().to_string() + ell
    }

    pub fn wrap_two_lines(
        &mut self,
        text: &str,
        max_width: f32,
        px_size: f32,
        bold: bool,
    ) -> Vec<String> {
        if self.measure(text, px_size, bold) <= max_width {
            return vec![text.to_string()];
        }
        let words: Vec<&str> = text.split_whitespace().collect();
        if words.len() <= 1 {
            return vec![self.ellipsize(text, max_width, px_size, bold)];
        }
        let mut line1 = String::new();
        let mut split_idx = 0usize;
        for (i, word) in words.iter().enumerate() {
            let cand = if line1.is_empty() {
                (*word).to_string()
            } else {
                format!("{line1} {word}")
            };
            if self.measure(&cand, px_size, bold) <= max_width {
                line1 = cand;
                split_idx = i + 1;
            } else {
                break;
            }
        }
        if split_idx == 0 {
            return vec![self.ellipsize(text, max_width, px_size, bold)];
        }
        let rest = words[split_idx..].join(" ");
        if rest.is_empty() {
            vec![line1]
        } else {
            vec![line1, self.ellipsize(&rest, max_width, px_size, bold)]
        }
    }

    /// Draws text where `baseline_y` is the typographic baseline.
    #[allow(clippy::too_many_arguments)]
    pub fn draw(
        &mut self,
        pixmap: &mut Pixmap,
        text: &str,
        x: f32,
        baseline_y: f32,
        px_size: f32,
        color: Color,
        bold: bool,
    ) {
        let cr = (color.red() * 255.0).round() as u32;
        let cg = (color.green() * 255.0).round() as u32;
        let cb = (color.blue() * 255.0).round() as u32;
        let ca = color.alpha();

        let pw = pixmap.width() as i32;
        let ph = pixmap.height() as i32;
        let mut cursor_x = x;

        for ch in text.chars() {
            let (metrics, bitmap) = self.glyph(ch, px_size, bold);
            let gx = (cursor_x + metrics.xmin as f32).round() as i32;
            let gy = (baseline_y - metrics.height as f32 - metrics.ymin as f32).round() as i32;
            let gw = metrics.width as i32;
            let gh = metrics.height as i32;

            let data = pixmap.data_mut();
            for row in 0..gh {
                let dy = gy + row;
                if dy < 0 || dy >= ph {
                    continue;
                }
                let src_row = (row * gw) as usize;
                let dst_row = (dy * pw) as usize;
                for col in 0..gw {
                    let dx = gx + col;
                    if dx < 0 || dx >= pw {
                        continue;
                    }
                    let cov = bitmap[src_row + col as usize];
                    if cov == 0 {
                        continue;
                    }
                    let a = ((cov as f32 / 255.0) * ca).clamp(0.0, 1.0);
                    let di = (dst_row + dx as usize) * 4;
                    blend_premul_pixel(&mut data[di..di + 4], cr, cg, cb, a);
                }
            }
            cursor_x += metrics.advance_width;
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub fn draw_centered(
        &mut self,
        pixmap: &mut Pixmap,
        text: &str,
        center_x: f32,
        baseline_y: f32,
        px_size: f32,
        color: Color,
        bold: bool,
    ) {
        let w = self.measure(text, px_size, bold);
        self.draw(
            pixmap,
            text,
            center_x - w * 0.5,
            baseline_y,
            px_size,
            color,
            bold,
        );
    }

    pub fn draw_fallback_badge(
        &mut self,
        pixmap: &mut Pixmap,
        x: f32,
        y: f32,
        size: f32,
        label: &str,
    ) {
        let (c1, c2) = badge_palette(label);
        let radius = size * 0.24;
        fill_rounded_rect(pixmap, x, y, size, size, radius, c1);
        // Subtle lower-half depth band
        let inset = size * 0.08;
        fill_rounded_rect(
            pixmap,
            x + inset,
            y + size * 0.5,
            size - inset * 2.0,
            size * 0.42,
            radius * 0.7,
            c2,
        );
        let initial: String = label
            .chars()
            .filter(|c| c.is_alphanumeric())
            .take(1)
            .collect::<String>()
            .to_uppercase();
        let letter = if initial.is_empty() { "?" } else { &initial };
        let font_px = size * 0.46;
        let baseline = y + size * 0.5 + font_px * 0.35;
        self.draw_centered(
            pixmap,
            letter,
            x + size * 0.5,
            baseline,
            font_px,
            Color::WHITE,
            true,
        );
    }
}

#[inline]
fn blend_premul_pixel(dst: &mut [u8], sr: u32, sg: u32, sb: u32, sa: f32) {
    let inv = 1.0 - sa;
    let r = (sr as f32 * sa + dst[0] as f32 * inv)
        .round()
        .clamp(0.0, 255.0) as u8;
    let g = (sg as f32 * sa + dst[1] as f32 * inv)
        .round()
        .clamp(0.0, 255.0) as u8;
    let b = (sb as f32 * sa + dst[2] as f32 * inv)
        .round()
        .clamp(0.0, 255.0) as u8;
    let a = (255.0 * sa + dst[3] as f32 * inv).round().clamp(0.0, 255.0) as u8;
    dst[0] = r;
    dst[1] = g;
    dst[2] = b;
    dst[3] = a;
}

fn badge_palette(name: &str) -> (Color, Color) {
    let palettes: &[(Color, Color)] = &[
        (
            Color::from_rgba8(64, 118, 214, 255),
            Color::from_rgba8(48, 92, 178, 120),
        ),
        (
            Color::from_rgba8(54, 158, 138, 255),
            Color::from_rgba8(35, 124, 108, 120),
        ),
        (
            Color::from_rgba8(130, 96, 206, 255),
            Color::from_rgba8(98, 70, 168, 120),
        ),
        (
            Color::from_rgba8(204, 114, 68, 255),
            Color::from_rgba8(168, 88, 48, 120),
        ),
        (
            Color::from_rgba8(190, 82, 114, 255),
            Color::from_rgba8(152, 58, 88, 120),
        ),
        (
            Color::from_rgba8(74, 146, 198, 255),
            Color::from_rgba8(52, 116, 164, 120),
        ),
    ];
    let hash = name.bytes().fold(2166136261u32, |acc, b| {
        acc.wrapping_mul(16777619) ^ b as u32
    });
    palettes[(hash as usize) % palettes.len()]
}

pub fn rounded_rect_path(x: f32, y: f32, w: f32, h: f32, r: f32) -> Option<Path> {
    if w <= 0.0 || h <= 0.0 {
        return None;
    }
    let r = r.min(w * 0.5).min(h * 0.5).max(0.0);
    if r <= 0.1 {
        let mut pb = PathBuilder::new();
        pb.push_rect(Rect::from_xywh(x, y, w, h)?);
        return pb.finish();
    }
    let k = 0.552_284_8 * r;
    let mut pb = PathBuilder::new();
    pb.move_to(x + r, y);
    pb.line_to(x + w - r, y);
    pb.cubic_to(x + w - r + k, y, x + w, y + r - k, x + w, y + r);
    pb.line_to(x + w, y + h - r);
    pb.cubic_to(x + w, y + h - r + k, x + w - r + k, y + h, x + w - r, y + h);
    pb.line_to(x + r, y + h);
    pb.cubic_to(x + r - k, y + h, x, y + h - r + k, x, y + h - r);
    pb.line_to(x, y + r);
    pb.cubic_to(x, y + r - k, x + r - k, y, x + r, y);
    pb.close();
    pb.finish()
}

pub fn fill_rect(pixmap: &mut Pixmap, x: f32, y: f32, w: f32, h: f32, color: Color) {
    let Some(rect) = Rect::from_xywh(x, y, w, h) else {
        return;
    };
    let mut paint = Paint::default();
    paint.set_color(color);
    paint.anti_alias = true;
    pixmap.fill_rect(rect, &paint, Transform::identity(), None);
}

pub fn fill_rounded_rect(
    pixmap: &mut Pixmap,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    r: f32,
    color: Color,
) {
    let Some(path) = rounded_rect_path(x, y, w, h, r) else {
        return;
    };
    let mut paint = Paint::default();
    paint.set_color(color);
    paint.anti_alias = true;
    pixmap.fill_path(
        &path,
        &paint,
        FillRule::Winding,
        Transform::identity(),
        None,
    );
}

#[allow(clippy::too_many_arguments)]
pub fn stroke_rounded_rect(
    pixmap: &mut Pixmap,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    r: f32,
    stroke_w: f32,
    color: Color,
) {
    let Some(path) = rounded_rect_path(x, y, w, h, r) else {
        return;
    };
    let mut paint = Paint::default();
    paint.set_color(color);
    paint.anti_alias = true;
    let stroke = Stroke {
        width: stroke_w,
        ..Stroke::default()
    };
    pixmap.stroke_path(&path, &paint, &stroke, Transform::identity(), None);
}

pub fn draw_shadow_rounded_rect(
    pixmap: &mut Pixmap,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    r: f32,
    layers: u32,
) {
    let stroke_w = 3.2_f32;
    for i in (1..=layers).rev() {
        let expand = (i as f32 - 0.5) * 2.6 + 0.5;
        let dy = (i as f32) * 1.4;
        let alpha = (30u32 / i.max(1)).min(255) as u8;
        stroke_rounded_rect(
            pixmap,
            x - expand,
            y - expand,
            w + expand * 2.0,
            h + expand * 2.0 + dy,
            r + expand,
            stroke_w,
            Color::from_rgba8(0, 0, 0, alpha),
        );
    }
}

pub fn crop_and_tint_wallpaper(
    src: &Pixmap,
    target_aspect: f32,
    max_w: u32,
    max_h: u32,
    tint_rgba: (u8, u8, u8, u8),
) -> Pixmap {
    let ar = target_aspect.clamp(0.5, 4.0);
    let mw = max_w.max(8) as f32;
    let mh = max_h.max(8) as f32;
    let mut dw = mw;
    let mut dh = dw / ar;
    if dh > mh {
        dh = mh;
        dw = dh * ar;
    }
    let out_w = (dw.round() as u32).max(8);
    let out_h = (dh.round() as u32).max(8);
    let Some(mut dst) = Pixmap::new(out_w, out_h) else {
        return src.clone();
    };
    let sw = src.width().max(1) as f32;
    let sh = src.height().max(1) as f32;
    let scale = (out_w as f32 / sw).max(out_h as f32 / sh);
    let draw_w = sw * scale;
    let draw_h = sh * scale;
    let tx = (out_w as f32 - draw_w) * 0.5;
    let ty = (out_h as f32 - draw_h) * 0.5;
    let paint = PixmapPaint {
        quality: FilterQuality::Bilinear,
        ..PixmapPaint::default()
    };
    dst.draw_pixmap(
        0,
        0,
        src.as_ref(),
        &paint,
        Transform::from_scale(scale, scale).post_translate(tx, ty),
        None,
    );
    if tint_rgba.3 > 0 {
        fill_rect(
            &mut dst,
            0.0,
            0.0,
            out_w as f32,
            out_h as f32,
            Color::from_rgba8(tint_rgba.0, tint_rgba.1, tint_rgba.2, tint_rgba.3),
        );
    }
    dst
}

pub fn downscale_blur_pixmap(src: &Pixmap, factor: u32) -> Option<Pixmap> {
    let f = factor.max(2);
    // Two-stage bilinear downscale produces a smooth frosted blur without aliasing.
    let mid_f = ((f as f32).sqrt().round() as u32).max(2);
    let mid_w = (src.width() / mid_f).max(8);
    let mid_h = (src.height() / mid_f).max(8);
    let mut mid = Pixmap::new(mid_w, mid_h)?;
    let paint = PixmapPaint {
        quality: FilterQuality::Bilinear,
        ..PixmapPaint::default()
    };
    mid.draw_pixmap(
        0,
        0,
        src.as_ref(),
        &paint,
        Transform::from_scale(
            mid_w as f32 / src.width().max(1) as f32,
            mid_h as f32 / src.height().max(1) as f32,
        ),
        None,
    );
    let dst_w = (src.width() / f).max(8);
    let dst_h = (src.height() / f).max(8);
    let mut dst = Pixmap::new(dst_w, dst_h)?;
    dst.draw_pixmap(
        0,
        0,
        mid.as_ref(),
        &paint,
        Transform::from_scale(dst_w as f32 / mid_w as f32, dst_h as f32 / mid_h as f32),
        None,
    );
    Some(dst)
}

pub fn downscale_to_max_dim(src: &Pixmap, max_w: u32, max_h: u32) -> Pixmap {
    let sw = src.width().max(1);
    let sh = src.height().max(1);
    if sw <= max_w && sh <= max_h {
        return src.clone();
    }
    let scale = (max_w.max(1) as f32 / sw as f32).min(max_h.max(1) as f32 / sh as f32);
    let dw = ((sw as f32 * scale).round() as u32).max(1);
    let dh = ((sh as f32 * scale).round() as u32).max(1);
    let Some(mut dst) = Pixmap::new(dw, dh) else {
        return src.clone();
    };
    blit_pixmap_nearest(&mut dst, src, 0.0, 0.0, dw as f32, dh as f32);
    dst
}

#[allow(clippy::too_many_arguments)]
fn draw_pixmap_rounded_mode(
    dst: &mut Pixmap,
    src: &Pixmap,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    r: f32,
    cover: bool,
    quality: FilterQuality,
) {
    if w <= 1.0 || h <= 1.0 || src.width() == 0 || src.height() == 0 {
        return;
    }
    let dw = dst.width() as i32;
    let dh = dst.height() as i32;
    let rx0 = x.floor() as i32;
    let ry0 = y.floor() as i32;
    let rx1 = (x + w).ceil() as i32;
    let ry1 = (y + h).ceil() as i32;
    let bx0 = rx0.max(0);
    let by0 = ry0.max(0);
    let bx1 = rx1.min(dw);
    let by1 = ry1.min(dh);
    if bx1 <= bx0 || by1 <= by0 {
        return;
    }

    let sw = src.width() as f32;
    let sh = src.height() as f32;
    let scale = if cover {
        (w / sw).max(h / sh)
    } else {
        (w / sw).min(h / sh)
    };
    let draw_w = sw * scale;
    let draw_h = sh * scale;
    let near_exact_cover =
        cover && ((w / sw) - (h / sh)).abs() / (w / sw).max(h / sh).max(1e-6) <= 0.03;
    let fits_inside = !cover || near_exact_cover || (draw_w <= w + 1.5 && draw_h <= h + 1.5);

    if fits_inside {
        let (dest_x, dest_y, dest_w, dest_h) = if near_exact_cover {
            (x, y, w, h)
        } else {
            (
                x + (w - draw_w) * 0.5,
                y + (h - draw_h) * 0.5,
                draw_w,
                draw_h,
            )
        };
        let transform = if near_exact_cover {
            Transform::from_scale(w / sw, h / sh).post_translate(x, y)
        } else {
            Transform::from_scale(scale, scale).post_translate(dest_x, dest_y)
        };
        let cr = r.min(w * 0.5).min(h * 0.5);
        let save_corners = cr > 0.5;

        struct CornerPatch {
            x0: i32,
            y0: i32,
            x1: i32,
            y1: i32,
            cx: f32,
            cy: f32,
            left: bool,
            top: bool,
            saved: Vec<u8>,
        }

        let mut corners = Vec::with_capacity(4);
        if save_corners {
            let pad = (cr.ceil() as i32) + 1;
            let specs = [
                (rx0, ry0, rx0 + pad, ry0 + pad, x + cr, y + cr, true, true),
                (
                    rx1 - pad,
                    ry0,
                    rx1,
                    ry0 + pad,
                    x + w - cr,
                    y + cr,
                    false,
                    true,
                ),
                (
                    rx0,
                    ry1 - pad,
                    rx0 + pad,
                    ry1,
                    x + cr,
                    y + h - cr,
                    true,
                    false,
                ),
                (
                    rx1 - pad,
                    ry1 - pad,
                    rx1,
                    ry1,
                    x + w - cr,
                    y + h - cr,
                    false,
                    false,
                ),
            ];
            let stride = dw as usize * 4;
            let data = dst.data();
            for (sx0, sy0, sx1, sy1, cx, cy, left, top) in specs {
                let x0 = sx0.clamp(bx0, bx1);
                let y0 = sy0.clamp(by0, by1);
                let x1 = sx1.clamp(bx0, bx1);
                let y1 = sy1.clamp(by0, by1);
                if x1 <= x0 || y1 <= y0 {
                    continue;
                }
                let row_bytes = (x1 - x0) as usize * 4;
                let mut saved = Vec::with_capacity((y1 - y0) as usize * row_bytes);
                for py in y0..y1 {
                    let off = py as usize * stride + x0 as usize * 4;
                    saved.extend_from_slice(&data[off..off + row_bytes]);
                }
                corners.push(CornerPatch {
                    x0,
                    y0,
                    x1,
                    y1,
                    cx,
                    cy,
                    left,
                    top,
                    saved,
                });
            }
        }

        if quality == FilterQuality::Nearest {
            blit_pixmap_nearest(dst, src, dest_x, dest_y, dest_w, dest_h);
        } else {
            let paint = PixmapPaint {
                quality,
                ..PixmapPaint::default()
            };
            dst.draw_pixmap(0, 0, src.as_ref(), &paint, transform, None);
        }

        if save_corners {
            let stride = dw as usize * 4;
            let data = dst.data_mut();
            for patch in &corners {
                let row_w = (patch.x1 - patch.x0) as usize;
                for py in patch.y0..patch.y1 {
                    let py_c = py as f32 + 0.5;
                    if patch.top {
                        if py_c >= patch.cy {
                            continue;
                        }
                    } else if py_c <= patch.cy {
                        continue;
                    }
                    let dy = py_c - patch.cy;
                    let saved_row = (py - patch.y0) as usize * row_w * 4;
                    let dst_row = py as usize * stride + patch.x0 as usize * 4;
                    for px in patch.x0..patch.x1 {
                        let px_c = px as f32 + 0.5;
                        if patch.left {
                            if px_c >= patch.cx {
                                continue;
                            }
                        } else if px_c <= patch.cx {
                            continue;
                        }
                        let dist = (px_c - patch.cx).hypot(dy);
                        let cov = (cr + 0.5 - dist).clamp(0.0, 1.0);
                        if cov >= 1.0 {
                            continue;
                        }
                        let col = (px - patch.x0) as usize * 4;
                        let di = dst_row + col;
                        let si = saved_row + col;
                        if cov <= 0.0 {
                            data[di..di + 4].copy_from_slice(&patch.saved[si..si + 4]);
                        } else {
                            let inv = 1.0 - cov;
                            for c in 0..4 {
                                data[di + c] = ((data[di + c] as f32 * cov
                                    + patch.saved[si + c] as f32 * inv)
                                    + 0.5) as u8;
                            }
                        }
                    }
                }
            }
        }
        return;
    }

    // Fallback for mismatched-aspect cover crops: clip to visible intersection with dst.
    let bw = (bx1 - bx0) as u32;
    let bh = (by1 - by0) as u32;
    let (Some(mut local_pm), Some(mut local_mask)) = (Pixmap::new(bw, bh), Mask::new(bw, bh))
    else {
        return;
    };
    let lx = x - bx0 as f32;
    let ly = y - by0 as f32;
    let Some(path) = rounded_rect_path(lx, ly, w, h, r) else {
        return;
    };
    local_mask.fill_path(&path, FillRule::Winding, true, Transform::identity());

    let tx = lx + (w - draw_w) * 0.5;
    let ty = ly + (h - draw_h) * 0.5;
    let paint = PixmapPaint {
        quality,
        ..PixmapPaint::default()
    };
    local_pm.draw_pixmap(
        0,
        0,
        src.as_ref(),
        &paint,
        Transform::from_scale(scale, scale).post_translate(tx, ty),
        Some(&local_mask),
    );
    dst.draw_pixmap(
        bx0,
        by0,
        local_pm.as_ref(),
        &PixmapPaint::default(),
        Transform::identity(),
        None,
    );
}

#[allow(clippy::too_many_arguments)]
fn blit_pixmap_nearest(dst: &mut Pixmap, src: &Pixmap, tx: f32, ty: f32, dw_f: f32, dh_f: f32) {
    let dst_w = dst.width() as i32;
    let dst_h = dst.height() as i32;
    let src_w = src.width() as usize;
    let src_h = src.height() as usize;
    if dst_w <= 0 || dst_h <= 0 || src_w == 0 || src_h == 0 || dw_f <= 0.5 || dh_f <= 0.5 {
        return;
    }
    let x0 = (tx.floor() as i32).max(0);
    let y0 = (ty.floor() as i32).max(0);
    let x1 = ((tx + dw_f).ceil() as i32).min(dst_w);
    let y1 = ((ty + dh_f).ceil() as i32).min(dst_h);
    if x1 <= x0 || y1 <= y0 {
        return;
    }

    let step_x = (((src_w as f64) * 65536.0) / dw_f as f64).round() as u64;
    let step_y = (((src_h as f64) * 65536.0) / dh_f as f64).round() as u64;
    let base_sx = (((x0 as f32 + 0.5 - tx).max(0.0) as f64) * (step_x as f64)) as u64;
    let x_map: Vec<usize> = (0..(x1 - x0) as usize)
        .map(|i| (((base_sx + i as u64 * step_x) >> 16) as usize).min(src_w - 1))
        .collect();

    let src_px = src.pixels();
    let dst_stride = dst_w as usize;
    let x0_u = x0 as usize;
    let span = x_map.len();
    let dst_px = dst.pixels_mut();

    for py in y0..y1 {
        let sy_fp = (((py as f32 + 0.5 - ty).max(0.0) as f64) * (step_y as f64)) as u64;
        let sy = ((sy_fp >> 16) as usize).min(src_h - 1);
        let srow = &src_px[sy * src_w..(sy + 1) * src_w];
        let drow =
            &mut dst_px[py as usize * dst_stride + x0_u..py as usize * dst_stride + x0_u + span];
        for (dp, &sx) in drow.iter_mut().zip(&x_map) {
            let sp = srow[sx];
            let a = sp.alpha() as u32;
            if a == 255 {
                *dp = sp;
            } else if a > 0 {
                let inv = 255 - a;
                let out_a = (a + (dp.alpha() as u32 * inv + 127) / 255).min(255) as u8;
                let r =
                    (sp.red() as u32 + (dp.red() as u32 * inv + 127) / 255).min(out_a as u32) as u8;
                let g = (sp.green() as u32 + (dp.green() as u32 * inv + 127) / 255)
                    .min(out_a as u32) as u8;
                let b = (sp.blue() as u32 + (dp.blue() as u32 * inv + 127) / 255).min(out_a as u32)
                    as u8;
                if let Some(blended) = tiny_skia::PremultipliedColorU8::from_rgba(r, g, b, out_a) {
                    *dp = blended;
                }
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
pub fn draw_pixmap_cover_rounded(
    dst: &mut Pixmap,
    src: &Pixmap,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    r: f32,
) {
    draw_pixmap_rounded_mode(dst, src, x, y, w, h, r, true, FilterQuality::Bilinear);
}

#[allow(clippy::too_many_arguments)]
pub fn draw_pixmap_cover_rounded_fast(
    dst: &mut Pixmap,
    src: &Pixmap,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    r: f32,
) {
    draw_pixmap_rounded_mode(dst, src, x, y, w, h, r, true, FilterQuality::Nearest);
}

#[allow(clippy::too_many_arguments)]
pub fn draw_pixmap_contain_rounded(
    dst: &mut Pixmap,
    src: &Pixmap,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    r: f32,
) {
    draw_pixmap_rounded_mode(dst, src, x, y, w, h, r, false, FilterQuality::Bilinear);
}

#[allow(clippy::too_many_arguments)]
pub fn draw_pixmap_contain_rounded_fast(
    dst: &mut Pixmap,
    src: &Pixmap,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    r: f32,
) {
    draw_pixmap_rounded_mode(dst, src, x, y, w, h, r, false, FilterQuality::Nearest);
}

pub fn draw_pixmap_fit(dst: &mut Pixmap, src: &Pixmap, x: f32, y: f32, w: f32, h: f32) {
    if w <= 1.0 || h <= 1.0 || src.width() == 0 || src.height() == 0 {
        return;
    }
    let scale = (w / src.width() as f32).min(h / src.height() as f32);
    let dw = src.width() as f32 * scale;
    let dh = src.height() as f32 * scale;
    let tx = x + (w - dw) * 0.5;
    let ty = y + (h - dh) * 0.5;
    let paint = PixmapPaint {
        quality: FilterQuality::Bilinear,
        ..PixmapPaint::default()
    };
    dst.draw_pixmap(
        0,
        0,
        src.as_ref(),
        &paint,
        Transform::from_scale(scale, scale).post_translate(tx, ty),
        None,
    );
}

pub fn draw_gear_icon(pixmap: &mut Pixmap, cx: f32, cy: f32, r: f32, color: Color) {
    let row_step = r * 0.766;
    let half_w = r * 0.86;
    let bar_w = (r * 0.19).max(1.6);
    let knob_r = (r * 0.255).max(2.1);

    let rows = [
        (cy - row_step, cx - r * 0.32),
        (cy, cx + r * 0.32),
        (cy + row_step, cx - r * 0.18),
    ];

    let mut track_paint = Paint::default();
    let track_color = Color::from_rgba(
        color.red(),
        color.green(),
        color.blue(),
        color.alpha() * 0.58,
    )
    .unwrap_or(color);
    track_paint.set_color(track_color);
    track_paint.anti_alias = true;
    let track_stroke = Stroke {
        width: bar_w,
        line_cap: LineCap::Round,
        ..Stroke::default()
    };

    let mut knob_paint = Paint::default();
    knob_paint.set_color(color);
    knob_paint.anti_alias = true;

    for &(ry, kx) in &rows {
        let mut line = PathBuilder::new();
        line.move_to(cx - half_w, ry);
        line.line_to(cx + half_w, ry);
        if let Some(p) = line.finish() {
            pixmap.stroke_path(&p, &track_paint, &track_stroke, Transform::identity(), None);
        }
        let mut knob = PathBuilder::new();
        knob.push_circle(kx, ry, knob_r);
        if let Some(p) = knob.finish() {
            pixmap.fill_path(
                &p,
                &knob_paint,
                FillRule::Winding,
                Transform::identity(),
                None,
            );
        }
    }
}

pub fn draw_search_icon(pixmap: &mut Pixmap, cx: f32, cy: f32, r: f32, color: Color) {
    let mut pb = PathBuilder::new();
    pb.push_circle(cx - r * 0.15, cy - r * 0.15, r * 0.65);
    if let Some(circle) = pb.finish() {
        let mut paint = Paint::default();
        paint.set_color(color);
        paint.anti_alias = true;
        let stroke = Stroke {
            width: (r * 0.22).max(1.6),
            line_cap: LineCap::Round,
            ..Stroke::default()
        };
        pixmap.stroke_path(&circle, &paint, &stroke, Transform::identity(), None);
        let mut handle = PathBuilder::new();
        handle.move_to(cx + r * 0.32, cy + r * 0.32);
        handle.line_to(cx + r * 0.85, cy + r * 0.85);
        if let Some(hpath) = handle.finish() {
            pixmap.stroke_path(&hpath, &paint, &stroke, Transform::identity(), None);
        }
    }
}

pub fn draw_close_icon(
    pixmap: &mut Pixmap,
    cx: f32,
    cy: f32,
    half: f32,
    stroke_w: f32,
    color: Color,
) {
    let mut pb = PathBuilder::new();
    pb.move_to(cx - half, cy - half);
    pb.line_to(cx + half, cy + half);
    pb.move_to(cx + half, cy - half);
    pb.line_to(cx - half, cy + half);
    if let Some(path) = pb.finish() {
        let mut paint = Paint::default();
        paint.set_color(color);
        paint.anti_alias = true;
        let stroke = Stroke {
            width: stroke_w,
            line_cap: LineCap::Round,
            ..Stroke::default()
        };
        pixmap.stroke_path(&path, &paint, &stroke, Transform::identity(), None);
    }
}

pub fn draw_grid_dots_icon(
    pixmap: &mut Pixmap,
    cx: f32,
    cy: f32,
    spacing: f32,
    dot_r: f32,
    color: Color,
) {
    let mut paint = Paint::default();
    paint.set_color(color);
    paint.anti_alias = true;
    for ry in -1..=1 {
        for rx in -1..=1 {
            let mut pb = PathBuilder::new();
            pb.push_circle(cx + rx as f32 * spacing, cy + ry as f32 * spacing, dot_r);
            if let Some(path) = pb.finish() {
                pixmap.fill_path(
                    &path,
                    &paint,
                    FillRule::Winding,
                    Transform::identity(),
                    None,
                );
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
pub fn draw_icon_or_badge(
    pixmap: &mut Pixmap,
    icons: &mut IconCache,
    text: &mut TextRenderer,
    icon_name: Option<&str>,
    fallback_label: &str,
    x: f32,
    y: f32,
    size: f32,
    icon_req: u32,
) {
    if let Some(name) = icon_name {
        if let Some(pm) = icons.get(name, icon_req) {
            draw_pixmap_fit(pixmap, pm, x, y, size, size);
            return;
        }
    }
    if !fallback_label.trim().is_empty() {
        if let Some(pm) = icons.get(fallback_label, icon_req) {
            draw_pixmap_fit(pixmap, pm, x, y, size, size);
            return;
        }
        let lower = fallback_label.trim().to_ascii_lowercase();
        if lower != fallback_label {
            if let Some(pm) = icons.get(&lower, icon_req) {
                draw_pixmap_fit(pixmap, pm, x, y, size, size);
                return;
            }
        }
    }
    text.draw_fallback_badge(pixmap, x, y, size, fallback_label);
}

pub fn draw_context_menu_box(pixmap: &mut Pixmap, mx: f32, my: f32, mw: f32, mh: f32, s: f32) {
    draw_shadow_rounded_rect(pixmap, mx, my, mw, mh, 12.0 * s, 4);
    fill_rounded_rect(pixmap, mx, my, mw, mh, 12.0 * s, theme::dock_bg());
    stroke_rounded_rect(pixmap, mx, my, mw, mh, 12.0 * s, 1.0 * s, theme::border());
}

#[allow(clippy::too_many_arguments)]
pub fn draw_tooltip_pill(
    pixmap: &mut Pixmap,
    text: &mut TextRenderer,
    anchor_x: f32,
    bar_y: f32,
    bar_h: f32,
    screen_w: f32,
    screen_h: f32,
    s: f32,
    label: &str,
    prefer_below: bool,
) {
    let fs = 11.5 * s;
    let tw = text.measure(label, fs, false) + 22.0 * s;
    let th = 25.0 * s;
    let tx = (anchor_x - tw * 0.5)
        .max(6.0 * s)
        .min((screen_w - tw - 6.0 * s).max(6.0 * s));
    let below = prefer_below && bar_y + bar_h + 44.0 * s <= screen_h;
    let ty = if below {
        bar_y + bar_h + 10.0 * s
    } else {
        (bar_y - th - 10.0 * s).max(4.0 * s)
    };
    let tri_x = anchor_x.clamp(tx + 10.0 * s, tx + tw - 10.0 * s);

    draw_shadow_rounded_rect(pixmap, tx, ty, tw, th, 8.0 * s, 2);
    fill_rounded_rect(pixmap, tx, ty, tw, th, 8.0 * s, theme::surface());
    stroke_rounded_rect(pixmap, tx, ty, tw, th, 8.0 * s, 1.0 * s, theme::border());

    let mut tri = PathBuilder::new();
    if below {
        tri.move_to(tri_x, ty - 5.5 * s);
        tri.line_to(tri_x - 5.2 * s, ty + 0.5 * s);
        tri.line_to(tri_x + 5.2 * s, ty + 0.5 * s);
    } else {
        tri.move_to(tri_x, ty + th + 5.0 * s);
        tri.line_to(tri_x - 5.0 * s, ty + th - 0.5 * s);
        tri.line_to(tri_x + 5.0 * s, ty + th - 0.5 * s);
    }
    tri.close();
    if let Some(p) = tri.finish() {
        let mut paint = Paint::default();
        paint.set_color(theme::surface());
        paint.anti_alias = true;
        pixmap.fill_path(&p, &paint, FillRule::Winding, Transform::identity(), None);
    }
    text.draw_centered(
        pixmap,
        label,
        tx + tw * 0.5,
        ty + th * 0.5 + fs * 0.35,
        fs,
        theme::text(),
        false,
    );
}

pub fn render_snap_preview(pixmap: &mut Pixmap, rect: crate::ui::overview::RectF, scale: f32) {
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
