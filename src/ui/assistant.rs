use crate::ai::annotations::{parse_hex_color, AiHudState, AnnotationItem};
use crate::i18n::tr;
use crate::ui::draw::{
    draw_close_icon, draw_shadow_rounded_rect, fill_rounded_rect, stroke_rounded_rect, theme,
    TextRenderer,
};
use crate::ui::overview::RectF;
use tiny_skia::{
    Color, FillRule, LineCap, LineJoin, Paint, PathBuilder, Pixmap, Stroke, Transform,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AiPromptHit {
    Input,
    Send,
    Mic,
    Clear,
    Stop,
    Close,
}

/// Renders the 100% click-through full-screen AI overlay (drawings, SkyDive cursor, response HUD).
pub fn render_ai_overlay(
    pixmap: &mut Pixmap,
    scale: f32,
    text: &mut TextRenderer,
    hud: &AiHudState,
    hud_text_enabled: bool,
) {
    pixmap.fill(Color::TRANSPARENT);
    let s = scale.max(1.0);
    let sw = pixmap.width() as f32;
    let default_col = theme::accent();

    for item in &hud.annotations {
        match item {
            AnnotationItem::Highlight {
                x,
                y,
                w,
                h,
                color,
                label,
            } => {
                let col = parse_hex_color(color.as_deref(), default_col);
                let fill = Color::from_rgba8(
                    (col.red() * 255.0) as u8,
                    (col.green() * 255.0) as u8,
                    (col.blue() * 255.0) as u8,
                    48,
                );
                let rx = *x * s;
                let ry = *y * s;
                let rw = (*w * s).max(4.0);
                let rh = (*h * s).max(4.0);
                fill_rounded_rect(pixmap, rx, ry, rw, rh, 10.0 * s, fill);
                stroke_rounded_rect(pixmap, rx, ry, rw, rh, 10.0 * s, 2.8 * s, col);
                if let Some(lbl) = label.as_deref().filter(|l| !l.trim().is_empty()) {
                    draw_label_pill(pixmap, text, lbl, rx, (ry - 26.0 * s).max(6.0 * s), s, col);
                }
            }
            AnnotationItem::Underline {
                x1,
                y1,
                x2,
                y2,
                color,
                thickness,
            } => {
                let col = parse_hex_color(color.as_deref(), Color::from_rgba8(255, 204, 62, 255));
                draw_line(
                    pixmap,
                    *x1 * s,
                    *y1 * s,
                    *x2 * s,
                    *y2 * s,
                    (*thickness * s).max(2.0),
                    col,
                );
            }
            AnnotationItem::Arrow {
                x1,
                y1,
                x2,
                y2,
                color,
                label,
            } => {
                let col = parse_hex_color(color.as_deref(), default_col);
                let (ax, ay, bx, by) = (*x1 * s, *y1 * s, *x2 * s, *y2 * s);
                draw_line(pixmap, ax, ay, bx, by, 3.2 * s, col);
                let ang = (by - ay).atan2(bx - ax);
                let head = 13.0 * s;
                let mut pb = PathBuilder::new();
                pb.move_to(bx, by);
                pb.line_to(
                    bx - head * (ang - 0.45).cos(),
                    by - head * (ang - 0.45).sin(),
                );
                pb.line_to(
                    bx - head * (ang + 0.45).cos(),
                    by - head * (ang + 0.45).sin(),
                );
                pb.close();
                if let Some(path) = pb.finish() {
                    let mut paint = Paint::default();
                    paint.set_color(col);
                    paint.anti_alias = true;
                    pixmap.fill_path(
                        &path,
                        &paint,
                        FillRule::Winding,
                        Transform::identity(),
                        None,
                    );
                }
                if let Some(lbl) = label.as_deref().filter(|l| !l.trim().is_empty()) {
                    draw_label_pill(pixmap, text, lbl, ax, (ay - 26.0 * s).max(6.0 * s), s, col);
                }
            }
            AnnotationItem::Circle {
                cx,
                cy,
                r,
                color,
                label,
            } => {
                let col = parse_hex_color(color.as_deref(), default_col);
                let mut pb = PathBuilder::new();
                pb.push_circle(*cx * s, *cy * s, (*r * s).max(6.0));
                if let Some(path) = pb.finish() {
                    let mut paint = Paint::default();
                    paint.set_color(Color::from_rgba8(
                        (col.red() * 255.0) as u8,
                        (col.green() * 255.0) as u8,
                        (col.blue() * 255.0) as u8,
                        38,
                    ));
                    paint.anti_alias = true;
                    pixmap.fill_path(
                        &path,
                        &paint,
                        FillRule::Winding,
                        Transform::identity(),
                        None,
                    );
                    paint.set_color(col);
                    let stroke = Stroke {
                        width: 3.0 * s,
                        ..Stroke::default()
                    };
                    pixmap.stroke_path(&path, &paint, &stroke, Transform::identity(), None);
                }
                if let Some(lbl) = label.as_deref().filter(|l| !l.trim().is_empty()) {
                    draw_label_pill(
                        pixmap,
                        text,
                        lbl,
                        (*cx - *r) * s,
                        ((*cy - *r) * s - 28.0 * s).max(6.0 * s),
                        s,
                        col,
                    );
                }
            }
            AnnotationItem::Path {
                points,
                color,
                thickness,
            } => {
                if points.len() >= 2 {
                    let col = parse_hex_color(color.as_deref(), default_col);
                    let mut pb = PathBuilder::new();
                    pb.move_to(points[0].0 * s, points[0].1 * s);
                    for p in &points[1..] {
                        pb.line_to(p.0 * s, p.1 * s);
                    }
                    if let Some(path) = pb.finish() {
                        let mut paint = Paint::default();
                        paint.set_color(col);
                        paint.anti_alias = true;
                        let stroke = Stroke {
                            width: (*thickness * s).max(2.0),
                            line_cap: LineCap::Round,
                            line_join: LineJoin::Round,
                            ..Stroke::default()
                        };
                        pixmap.stroke_path(&path, &paint, &stroke, Transform::identity(), None);
                    }
                }
            }
            AnnotationItem::Text {
                x,
                y,
                text: note,
                color,
                size,
            } => {
                let col = parse_hex_color(color.as_deref(), theme::text());
                let fs = (*size * s).clamp(11.0 * s, 32.0 * s);
                let pad_x = 12.0 * s;
                let pad_y = 7.0 * s;
                let tw = text.measure(note, fs, true);
                let rx = *x * s;
                let ry = *y * s;
                let rw = tw + pad_x * 2.0;
                let rh = fs + pad_y * 2.0;
                draw_shadow_rounded_rect(pixmap, rx, ry, rw, rh, 10.0 * s, 3);
                fill_rounded_rect(pixmap, rx, ry, rw, rh, 10.0 * s, theme::dock_bg());
                stroke_rounded_rect(pixmap, rx, ry, rw, rh, 10.0 * s, 1.3 * s, col);
                text.draw(
                    pixmap,
                    note,
                    rx + pad_x,
                    ry + pad_y + fs * 0.84,
                    fs,
                    col,
                    true,
                );
            }
        }
    }

    // Compact top-right response / status HUD card (unobtrusive, replaces TTS)
    if hud_text_enabled
        && (!hud.response_text.trim().is_empty()
            || !hud.status_line.trim().is_empty()
            || hud.busy
            || hud.wake_active)
    {
        let has_response = !hud.response_text.trim().is_empty();
        let card_y = if hud.prompt_open { 58.0 * s } else { 14.0 * s };
        let margin_r = 14.0 * s;

        if !has_response {
            let st_txt = if hud.wake_active {
                tr("Слушаю…", "Listening…")
            } else if !hud.status_line.trim().is_empty() {
                hud.status_line.trim()
            } else if hud.listening {
                tr("Микрофон активен", "Mic listening")
            } else {
                "AI…"
            };
            let fs = 11.2 * s;
            let disp = text.ellipsize(st_txt, 210.0 * s, fs, true);
            let tw = text.measure(&disp, fs, true);
            let pill_w = (tw + 38.0 * s).clamp(110.0 * s, 260.0 * s);
            let pill_h = 30.0 * s;
            let pill_x = sw - pill_w - margin_r;
            draw_shadow_rounded_rect(pixmap, pill_x, card_y, pill_w, pill_h, pill_h * 0.5, 3);
            fill_rounded_rect(
                pixmap,
                pill_x,
                card_y,
                pill_w,
                pill_h,
                pill_h * 0.5,
                theme::dock_bg(),
            );
            stroke_rounded_rect(
                pixmap,
                pill_x,
                card_y,
                pill_w,
                pill_h,
                pill_h * 0.5,
                1.2 * s,
                if hud.busy || hud.wake_active {
                    theme::accent()
                } else {
                    theme::border()
                },
            );
            let dot_col = if hud.wake_active {
                Color::from_rgba8(64, 212, 134, 255)
            } else {
                theme::accent()
            };
            let mut pb = PathBuilder::new();
            pb.push_circle(pill_x + 14.0 * s, card_y + pill_h * 0.5, 4.0 * s);
            if let Some(path) = pb.finish() {
                let mut paint = Paint::default();
                paint.set_color(dot_col);
                paint.anti_alias = true;
                pixmap.fill_path(
                    &path,
                    &paint,
                    FillRule::Winding,
                    Transform::identity(),
                    None,
                );
            }
            text.draw(
                pixmap,
                &disp,
                pill_x + 25.0 * s,
                card_y + pill_h * 0.5 + 3.8 * s,
                fs,
                theme::text(),
                true,
            );
        } else {
            let card_w = (330.0 * s).min(sw - 28.0 * s);
            let card_x = sw - card_w - margin_r;
            let body = hud.response_text.trim();
            let fs = 11.8 * s;
            let lines = wrap_text(text, body, card_w - 28.0 * s, fs, 5);
            let line_h = 16.5 * s;
            let hdr_h = if hud.busy || hud.listening {
                18.0 * s
            } else {
                0.0
            };
            let card_h = (16.0 * s + hdr_h + (lines.len().max(1) as f32) * line_h).max(36.0 * s);

            draw_shadow_rounded_rect(pixmap, card_x, card_y, card_w, card_h, 11.0 * s, 3);
            fill_rounded_rect(
                pixmap,
                card_x,
                card_y,
                card_w,
                card_h,
                11.0 * s,
                theme::dock_bg(),
            );
            stroke_rounded_rect(
                pixmap,
                card_x,
                card_y,
                card_w,
                card_h,
                11.0 * s,
                1.2 * s,
                if hud.busy || hud.wake_active {
                    theme::accent()
                } else {
                    theme::border()
                },
            );

            let mut ty = card_y + 9.0 * s;
            if hdr_h > 0.0 {
                let dot_col = if hud.wake_active {
                    Color::from_rgba8(64, 212, 134, 255)
                } else {
                    theme::accent()
                };
                let mut pb = PathBuilder::new();
                pb.push_circle(card_x + 14.0 * s, ty + 6.0 * s, 3.8 * s);
                if let Some(path) = pb.finish() {
                    let mut paint = Paint::default();
                    paint.set_color(dot_col);
                    paint.anti_alias = true;
                    pixmap.fill_path(
                        &path,
                        &paint,
                        FillRule::Winding,
                        Transform::identity(),
                        None,
                    );
                }
                let st_txt = if !hud.status_line.is_empty() {
                    hud.status_line.as_str()
                } else if hud.listening {
                    tr("Микрофон активен", "Mic listening")
                } else {
                    "Strawhat AI"
                };
                let st_disp = text.ellipsize(st_txt, card_w - 38.0 * s, 10.5 * s, true);
                text.draw(
                    pixmap,
                    &st_disp,
                    card_x + 24.0 * s,
                    ty + 9.6 * s,
                    10.5 * s,
                    theme::text_muted(),
                    true,
                );
                ty += hdr_h;
            }
            for line in lines {
                text.draw(
                    pixmap,
                    &line,
                    card_x + 13.0 * s,
                    ty + 11.8 * s,
                    fs,
                    theme::text(),
                    false,
                );
                ty += line_h;
            }
        }
    }

    // Distinct SkyDive-style AI cursor indicator + click ripple
    if hud.ai_cursor.visible {
        let cx = hud.ai_cursor.x * s;
        let cy = hud.ai_cursor.y * s;
        let col = theme::accent();
        if hud.ai_cursor.clicking {
            let mut pb = PathBuilder::new();
            pb.push_circle(cx, cy, 18.0 * s);
            if let Some(path) = pb.finish() {
                let mut paint = Paint::default();
                paint.set_color(theme::accent_alpha(70));
                paint.anti_alias = true;
                pixmap.fill_path(
                    &path,
                    &paint,
                    FillRule::Winding,
                    Transform::identity(),
                    None,
                );
                paint.set_color(col);
                let stroke = Stroke {
                    width: 2.0 * s,
                    ..Stroke::default()
                };
                pixmap.stroke_path(&path, &paint, &stroke, Transform::identity(), None);
            }
        }
        let mut pb = PathBuilder::new();
        pb.move_to(cx, cy);
        pb.line_to(cx, cy + 20.0 * s);
        pb.line_to(cx + 6.0 * s, cy + 15.0 * s);
        pb.line_to(cx + 14.0 * s, cy + 14.0 * s);
        pb.close();
        if let Some(path) = pb.finish() {
            let mut paint = Paint::default();
            paint.set_color(col);
            paint.anti_alias = true;
            pixmap.fill_path(
                &path,
                &paint,
                FillRule::Winding,
                Transform::identity(),
                None,
            );
            paint.set_color(Color::WHITE);
            let stroke = Stroke {
                width: 1.5 * s,
                ..Stroke::default()
            };
            pixmap.stroke_path(&path, &paint, &stroke, Transform::identity(), None);
        }
        let tag = if hud.ai_cursor.label.is_empty() {
            "AI"
        } else {
            &hud.ai_cursor.label
        };
        draw_label_pill(
            pixmap,
            text,
            tag,
            cx + 16.0 * s,
            cy + 12.0 * s,
            s * 0.85,
            col,
        );
    }
}

/// Renders the compact top-right AI prompt pill (interactive only while open).
pub fn render_ai_prompt_bar(
    pixmap: &mut Pixmap,
    scale: f32,
    text: &mut TextRenderer,
    hud: &AiHudState,
    hover: Option<AiPromptHit>,
) -> Vec<(RectF, AiPromptHit)> {
    let mut hits = Vec::new();
    pixmap.fill(Color::TRANSPARENT);
    let s = scale.max(1.0);
    let w = pixmap.width() as f32;
    let h = pixmap.height() as f32;
    let pad = 4.0 * s;
    let r = (h - pad * 2.0) * 0.5;

    draw_shadow_rounded_rect(pixmap, pad, pad, w - pad * 2.0, h - pad * 2.0, r, 3);
    fill_rounded_rect(
        pixmap,
        pad,
        pad,
        w - pad * 2.0,
        h - pad * 2.0,
        r,
        theme::dock_bg(),
    );
    stroke_rounded_rect(
        pixmap,
        pad,
        pad,
        w - pad * 2.0,
        h - pad * 2.0,
        r,
        1.3 * s,
        theme::accent(),
    );

    let btn_h = 24.0 * s;
    let by = (h - btn_h) * 0.5;
    let mut rx = w - pad - 5.0 * s;

    // Close
    rx -= btn_h;
    let close_r = RectF {
        x: rx,
        y: by,
        w: btn_h,
        h: btn_h,
    };
    fill_rounded_rect(
        pixmap,
        close_r.x,
        close_r.y,
        close_r.w,
        close_r.h,
        btn_h * 0.5,
        if hover == Some(AiPromptHit::Close) {
            theme::danger()
        } else {
            theme::surface()
        },
    );
    draw_close_icon(
        pixmap,
        close_r.x + btn_h * 0.5,
        close_r.y + btn_h * 0.5,
        3.6 * s,
        1.5 * s,
        if hover == Some(AiPromptHit::Close) {
            theme::danger_fg()
        } else {
            theme::text()
        },
    );
    hits.push((close_r, AiPromptHit::Close));

    // Clear drawings
    let clr_w = 28.0 * s;
    rx -= clr_w + 4.0 * s;
    let clr_r = RectF {
        x: rx,
        y: by,
        w: clr_w,
        h: btn_h,
    };
    fill_rounded_rect(
        pixmap,
        clr_r.x,
        clr_r.y,
        clr_r.w,
        clr_r.h,
        btn_h * 0.5,
        if hover == Some(AiPromptHit::Clear) {
            theme::surface_hover()
        } else {
            theme::surface()
        },
    );
    text.draw_centered(
        pixmap,
        "CLR",
        clr_r.x + clr_w * 0.5,
        clr_r.y + btn_h * 0.5 + 3.0 * s,
        8.0 * s,
        theme::text_muted(),
        true,
    );
    hits.push((clr_r, AiPromptHit::Clear));

    // Mic toggle
    let mic_w = 28.0 * s;
    rx -= mic_w + 4.0 * s;
    let mic_r = RectF {
        x: rx,
        y: by,
        w: mic_w,
        h: btn_h,
    };
    fill_rounded_rect(
        pixmap,
        mic_r.x,
        mic_r.y,
        mic_r.w,
        mic_r.h,
        btn_h * 0.5,
        if hud.listening {
            Color::from_rgba8(64, 212, 134, 210)
        } else if hover == Some(AiPromptHit::Mic) {
            theme::surface_hover()
        } else {
            theme::surface()
        },
    );
    text.draw_centered(
        pixmap,
        "MIC",
        mic_r.x + mic_w * 0.5,
        mic_r.y + btn_h * 0.5 + 3.0 * s,
        8.0 * s,
        if hud.listening {
            Color::from_rgba8(12, 24, 18, 255)
        } else {
            theme::text()
        },
        true,
    );
    hits.push((mic_r, AiPromptHit::Mic));

    // Send / Stop
    let send_w = 40.0 * s;
    rx -= send_w + 4.0 * s;
    let send_r = RectF {
        x: rx,
        y: by,
        w: send_w,
        h: btn_h,
    };
    let (btn_lbl, btn_hit, btn_bg) = if hud.busy {
        (tr("Стоп", "Stop"), AiPromptHit::Stop, theme::danger())
    } else {
        (tr("Пуск", "Go"), AiPromptHit::Send, theme::accent())
    };
    fill_rounded_rect(
        pixmap,
        send_r.x,
        send_r.y,
        send_r.w,
        send_r.h,
        btn_h * 0.5,
        btn_bg,
    );
    text.draw_centered(
        pixmap,
        btn_lbl,
        send_r.x + send_r.w * 0.5,
        send_r.y + send_r.h * 0.5 + 3.4 * s,
        10.0 * s,
        if hud.busy {
            theme::danger_fg()
        } else {
            theme::accent_fg()
        },
        true,
    );
    hits.push((send_r, btn_hit));

    // Input area
    let ix = pad + 14.0 * s;
    let iw = (rx - ix - 8.0 * s).max(40.0);
    let irec = RectF {
        x: ix,
        y: pad,
        w: iw,
        h: h - pad * 2.0,
    };
    let fs = 12.0 * s;
    if hud.prompt_text.is_empty() {
        let ph = tr("Спросите ИИ…", "Ask AI…");
        let disp = text.ellipsize(ph, iw, fs, false);
        text.draw(
            pixmap,
            &disp,
            ix,
            h * 0.5 + 4.2 * s,
            fs,
            theme::text_muted(),
            false,
        );
    } else {
        let disp = text.ellipsize(&hud.prompt_text, iw - 6.0 * s, fs, false);
        if hud.prompt_all_selected {
            let tw = text.measure(&disp, fs, false);
            fill_rounded_rect(
                pixmap,
                ix - 2.0 * s,
                h * 0.5 - 8.5 * s,
                (tw + 4.0 * s).min(iw),
                17.0 * s,
                3.0 * s,
                theme::accent_alpha(95),
            );
        }
        text.draw(
            pixmap,
            &disp,
            ix,
            h * 0.5 + 4.2 * s,
            fs,
            theme::text(),
            false,
        );
        if hud.caret_visible {
            let cx = ix + text.measure(&disp, fs, false) + 2.0 * s;
            fill_rounded_rect(
                pixmap,
                cx,
                h * 0.5 - 7.5 * s,
                1.6 * s,
                15.0 * s,
                1.0,
                theme::accent(),
            );
        }
    }
    hits.push((irec, AiPromptHit::Input));

    hits
}

fn draw_line(pixmap: &mut Pixmap, x1: f32, y1: f32, x2: f32, y2: f32, width: f32, color: Color) {
    let mut pb = PathBuilder::new();
    pb.move_to(x1, y1);
    pb.line_to(x2, y2);
    if let Some(path) = pb.finish() {
        let mut paint = Paint::default();
        paint.set_color(color);
        paint.anti_alias = true;
        let stroke = Stroke {
            width,
            line_cap: LineCap::Round,
            ..Stroke::default()
        };
        pixmap.stroke_path(&path, &paint, &stroke, Transform::identity(), None);
    }
}

fn draw_label_pill(
    pixmap: &mut Pixmap,
    text: &mut TextRenderer,
    label: &str,
    x: f32,
    y: f32,
    s: f32,
    color: Color,
) {
    let fs = 11.5 * s;
    let pw = text.measure(label, fs, true) + 14.0 * s;
    let ph = 20.0 * s;
    fill_rounded_rect(pixmap, x, y, pw, ph, ph * 0.5, color);
    text.draw_centered(
        pixmap,
        label,
        x + pw * 0.5,
        y + ph * 0.5 + 3.8 * s,
        fs,
        Color::from_rgba8(14, 18, 24, 255),
        true,
    );
}

fn wrap_text(
    text: &mut TextRenderer,
    input: &str,
    max_w: f32,
    size: f32,
    max_lines: usize,
) -> Vec<String> {
    let mut lines = Vec::new();
    for para in input.lines() {
        let mut cur = String::new();
        for word in para.split_whitespace() {
            let cand = if cur.is_empty() {
                word.to_string()
            } else {
                format!("{cur} {word}")
            };
            if text.measure(&cand, size, false) <= max_w {
                cur = cand;
            } else {
                if !cur.is_empty() {
                    lines.push(cur);
                    if lines.len() >= max_lines {
                        return lines;
                    }
                }
                cur = word.to_string();
            }
        }
        if !cur.is_empty() {
            lines.push(cur);
            if lines.len() >= max_lines {
                return lines;
            }
        }
    }
    if lines.is_empty() {
        lines.push(String::new());
    }
    lines
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ai::annotations::AnnotationItem;

    #[test]
    fn renders_ai_overlay_and_prompt_bar_cleanly() {
        let mut hud = AiHudState {
            prompt_open: true,
            prompt_text: "Найди настройки".to_string(),
            status_line: "Вижу экран…".to_string(),
            response_text: "Вот кнопка настроек справа внизу.".to_string(),
            busy: true,
            listening: true,
            caret_visible: true,
            ..Default::default()
        };
        hud.annotations.push(AnnotationItem::Highlight {
            x: 100.0,
            y: 100.0,
            w: 180.0,
            h: 60.0,
            color: Some("cyan".into()),
            label: Some("Settings".into()),
        });
        hud.annotations.push(AnnotationItem::Arrow {
            x1: 50.0,
            y1: 50.0,
            x2: 120.0,
            y2: 110.0,
            color: Some("yellow".into()),
            label: None,
        });
        hud.ai_cursor.visible = true;
        hud.ai_cursor.x = 140.0;
        hud.ai_cursor.y = 130.0;
        hud.ai_cursor.clicking = true;

        let mut text = TextRenderer::new();
        let mut ov = Pixmap::new(1280, 800).unwrap();
        render_ai_overlay(&mut ov, 1.0, &mut text, &hud, true);
        assert!(ov.data().iter().any(|&b| b > 0));

        let mut bar = Pixmap::new(380, 40).unwrap();
        let hits = render_ai_prompt_bar(&mut bar, 1.0, &mut text, &hud, None);
        assert!(hits.iter().any(|(_, h)| *h == AiPromptHit::Stop));
        assert!(hits.iter().any(|(_, h)| *h == AiPromptHit::Mic));
        assert!(hits.iter().any(|(_, h)| *h == AiPromptHit::Close));
    }
}
